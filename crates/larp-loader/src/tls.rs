//! Static TLS of an executable mapped as a DLL.
//!
//! An exe always gets TLS index 0, so title code reaches its thread-local
//! block as `mov r64, gs:[0x58]` (the thread's TLS array) followed by
//! `[r64]` or `[r64 + r_idx*8]`, without needing another slot. Mapped as a
//! DLL, the image gets another index.
//!
//! When `LARP_REMONO_INLINE_TLS` is enabled (default ON), we allocate two
//! dedicated Win32 dynamic TLS slots (`slot_val`, `slot_ptr` < 64) verified
//! against the live x64 TEB layout (`gs:[0x1480 + slot * 8]`):
//! - `TEB.TlsSlots[slot_val]` holds `array[title_tls_index]` (the title's static TLS block);
//! - `TEB.TlsSlots[slot_ptr]` holds `&TEB.TlsSlots[slot_val]`.
//!
//! This eliminates 100% of out-of-line `call/ret` TLS thunks across the entire
//! title binary:
//! - Contiguous / register-separated `_tls_index` + `gs:[0x58]` + `[base + idx*8]`
//!   triples collapse into two parallel zero-dependency TEB loads (`mov r_base, gs:[ptr_off];
//!   mov r_dst, gs:[val_off]`), eliminating the `.data` load and dependent load latency.
//! - Direct `mov r, gs:[0x58]; [<indep movs>;] mov r, [r]` loads collapse into one
//!   single instruction (`mov r, gs:[val_off]`).
//! - Every remaining `mov r_base, gs:[0x58]` becomes an exact 9-byte in-place
//!   `mov r_base, gs:[ptr_off]` (0 thunks, 0 branches, same L1 TEB cache line).
//!
//! If low TEB slots (< 64) are unavailable or the live TEB canary check fails,
//! it falls back cleanly to v1 inlining (`gs:[0x58] + lea`) plus the thunk page.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use anyhow::{Result, bail};
use larp_pe::ImageInfo;
use windows_sys::Wdk::System::Threading::{NtQueryInformationThread, ThreadBasicInformation};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, INVALID_HANDLE_VALUE, SetLastError,
};
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Memory::{
    GetLargePageMinimum, MEM_COMMIT, MEM_LARGE_PAGES, MEM_RESERVE, PAGE_EXECUTE_READ,
    PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, OpenThread,
    ResumeThread, SuspendThread, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
    TLS_OUT_OF_INDEXES, TlsAlloc, TlsFree, TlsSetValue,
};

const SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const TLS64_START_ADDRESS_OF_RAW_DATA: usize = 0;
const TLS64_END_ADDRESS_OF_RAW_DATA: usize = 8;
const TLS64_ADDRESS_OF_INDEX: usize = 16;
const TLS64_SIZE_OF_ZERO_FILL: usize = 32;
/// `mov r64, gs:[0x58]` is `65 REX 8B ModRM 25 58 00 00 00`.
const LOAD_LEN: usize = 9;
const THUNK_SIZE: usize = 32;

/// Windows x64 `TEB.TlsSlots[0..64]` base offset and slot limit.
const TEB_TLS_SLOTS_OFFSET: u32 = 0x1480;
const TEB_TLS_SLOTS_COUNT: u32 = 64;
const STATUS_PENDING: i32 = 0x0000_0103;

/// Max concurrent threads supported by the lock-free manual large-page static
/// TLS slab (`16 * 64 = 1024` threads; retail game uses ~80-150 threads total).
const MANUAL_TLS_WORDS: usize = 16;
const MANUAL_TLS_SLOTS: usize = MANUAL_TLS_WORDS * 64;

/// The TLS index the OS gave the title's image (`u32::MAX`: none yet or manual TLS).
static TITLE_INDEX: AtomicU32 = AtomicU32::new(u32::MAX);
/// TEB byte offset (`0x1480 + slot_val * 8`) holding the title's static TLS block (`0` = disabled).
static FAST_VAL_OFF: AtomicU32 = AtomicU32::new(0);
/// TEB byte offset (`0x1480 + slot_ptr * 8`) holding `&TEB.TlsSlots[slot_val]` (`0` = disabled).
static FAST_PTR_OFF: AtomicU32 = AtomicU32::new(0);

/// Manual large-page static TLS slab state (used when `LARP_LARGE_IMAGE` maps
/// the main title executable without `LoadLibraryExW`).
static MANUAL_TLS_SLAB: AtomicUsize = AtomicUsize::new(0);
static MANUAL_TLS_STRIDE: AtomicUsize = AtomicUsize::new(0);
static MANUAL_TLS_RAW_SRC: AtomicUsize = AtomicUsize::new(0);
static MANUAL_TLS_RAW_LEN: AtomicUsize = AtomicUsize::new(0);
static MANUAL_TLS_ZERO_LEN: AtomicUsize = AtomicUsize::new(0);
static MANUAL_TLS_BITMAP: [AtomicU64; MANUAL_TLS_WORDS] = [const { AtomicU64::new(0) }; MANUAL_TLS_WORDS];

#[repr(C)]
struct ThreadBasicInformationData {
    exit_status: i32,
    _pad0: u32,
    teb_base_address: usize,
    client_id_unique_process: usize,
    client_id_unique_thread: usize,
    affinity_mask: usize,
    priority: i32,
    base_priority: i32,
}

/// The slot of the thread's TLS array that holds the title's static TLS
/// block (`gs:[0x58]` then `[index]`): what the title's `[gs:58h][0]`
/// reads once its loads are redirected. `None` before the image is mapped,
/// or if it has no static TLS.
pub fn title_tls_index() -> Option<u32> {
    let index = TITLE_INDEX.load(Ordering::Relaxed);
    (index != u32::MAX).then_some(index)
}

/// TEB byte offset (`0x1480 + slot * 8`) holding the thread's title static TLS
/// block pointer directly when `LARP_REMONO_INLINE_TLS` v2 TEB slots are active.
pub fn title_teb_tls_val_offset() -> Option<u32> {
    let off = FAST_VAL_OFF.load(Ordering::Relaxed);
    (off != 0).then_some(off)
}

/// TEB byte offset (`0x1480 + slot * 8`) holding `&TEB.TlsSlots[slot_val]`
/// directly when `LARP_REMONO_INLINE_TLS` v2 TEB slots are active.
pub fn title_teb_tls_ptr_offset() -> Option<u32> {
    let off = FAST_PTR_OFF.load(Ordering::Relaxed);
    (off != 0).then_some(off)
}

/// True when the title's static TLS is configured (either via OS `TITLE_INDEX`
/// or via manual `LARP_LARGE_IMAGE` TEB slots).
pub fn has_title_tls() -> bool {
    FAST_VAL_OFF.load(Ordering::Acquire) != 0 || TITLE_INDEX.load(Ordering::Acquire) != u32::MAX
}

/// Returns the calling thread's title static TLS block pointer, working across
/// both `LARP_REMONO_INLINE_TLS` / `LARP_LARGE_IMAGE` TEB slots and the legacy
/// `gs:[0x58][title_tls_index]` array path. Returns `0` if unavailable.
#[inline]
pub fn current_title_tls_block() -> usize {
    let val_off = FAST_VAL_OFF.load(Ordering::Acquire);
    if val_off != 0 {
        let block: usize;
        // SAFETY: reads our verified private Win32 TEB TLS slot on the current thread.
        unsafe {
            std::arch::asm!(
                "mov {b}, gs:[{off}]",
                b = out(reg) block,
                off = in(reg) val_off as usize,
                options(nostack, readonly, preserves_flags),
            );
        }
        return block;
    }
    let index = TITLE_INDEX.load(Ordering::Acquire);
    if index == u32::MAX {
        return 0;
    }
    let array: usize;
    // SAFETY: reads TEB.ThreadLocalStoragePointer and indexes the title's OS TLS slot.
    unsafe {
        std::arch::asm!(
            "mov {arr}, gs:[0x58]",
            arr = out(reg) array,
            options(nostack, readonly, preserves_flags),
        );
        if array == 0 {
            return 0;
        }
        ((array + (index as usize) * 8) as *const usize).read()
    }
}

/// Lock-free allocation of one initialized static TLS block from the manual
/// large-page slab. Safe inside `.CRT$XLAV` (zero locks, zero heap allocs).
fn alloc_manual_tls_slot() -> Option<usize> {
    let slab = MANUAL_TLS_SLAB.load(Ordering::Acquire);
    let stride = MANUAL_TLS_STRIDE.load(Ordering::Relaxed);
    if slab == 0 || stride == 0 {
        return None;
    }
    for (w, word) in MANUAL_TLS_BITMAP.iter().enumerate() {
        let mut cur = word.load(Ordering::Relaxed);
        while cur != u64::MAX {
            let bit = (!cur).trailing_zeros() as usize;
            let mask = 1u64 << bit;
            match word.compare_exchange_weak(cur, cur | mask, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => {
                    let idx = w * 64 + bit;
                    let dst = slab + idx * stride;
                    let raw_src = MANUAL_TLS_RAW_SRC.load(Ordering::Relaxed);
                    let raw_len = MANUAL_TLS_RAW_LEN.load(Ordering::Relaxed);
                    let zero_len = MANUAL_TLS_ZERO_LEN.load(Ordering::Relaxed);
                    // SAFETY: exclusive ownership of `[dst, dst + stride)` guaranteed by bitmap bit;
                    // `raw_src..raw_src + raw_len` lies inside the permanently mapped title image.
                    unsafe {
                        if raw_len > 0 {
                            std::ptr::copy_nonoverlapping(raw_src as *const u8, dst as *mut u8, raw_len);
                        }
                        if zero_len > 0 {
                            std::ptr::write_bytes((dst + raw_len) as *mut u8, 0, zero_len);
                        }
                    }
                    return Some(dst);
                }
                Err(actual) => cur = actual,
            }
        }
    }
    None
}

/// Lock-free release of a manual TLS block back to the slab bitmap.
fn free_manual_tls_slot(block: usize) {
    let slab = MANUAL_TLS_SLAB.load(Ordering::Acquire);
    let stride = MANUAL_TLS_STRIDE.load(Ordering::Relaxed);
    if slab == 0 || stride == 0 || block < slab {
        return;
    }
    let off = block - slab;
    if off % stride != 0 {
        return;
    }
    let idx = off / stride;
    if idx >= MANUAL_TLS_SLOTS {
        return;
    }
    MANUAL_TLS_BITMAP[idx / 64].fetch_and(!(1u64 << (idx % 64)), Ordering::Release);
}

/// `LARP_REMONO_INLINE_TLS` (default ON): eliminate out-of-line `call/ret`
/// static TLS thunks using verified x64 TEB `TlsSlots` (falling back to
/// inline `gs:[0x58] + lea` + thunk page if low TEB slots are unavailable).
fn opt_inline_tls() -> bool {
    match std::env::var("LARP_REMONO_INLINE_TLS").ok().as_deref().map(str::trim) {
        Some(v)
            if v == "0"
                || v.eq_ignore_ascii_case("false")
                || v.eq_ignore_ascii_case("off")
                || v.eq_ignore_ascii_case("no") =>
        {
            false
        }
        _ => true,
    }
}

/// Populates this thread's two dedicated TEB `TlsSlots` (`val` and `ptr`), either
/// from our lock-free manual 2 MiB TLS slab (`LARP_LARGE_IMAGE`) or from
/// `gs:[0x58][title_tls_index]`. Lock-free, allocation-free, and idempotent so it
/// is safe to invoke at the top of `.CRT$XLAV` on every `DLL_THREAD_ATTACH`.
#[inline]
pub(crate) fn init_this_thread() {
    let val_off = FAST_VAL_OFF.load(Ordering::Acquire);
    if val_off == 0 {
        return;
    }
    let ptr_off = FAST_PTR_OFF.load(Ordering::Relaxed);
    if ptr_off == 0 {
        return;
    }
    if MANUAL_TLS_SLAB.load(Ordering::Acquire) != 0 {
        // SAFETY: reads this thread's own TEB (`gs:[0x30]`) and populates our
        // two dedicated Win32 `TlsAlloc` slots once per thread.
        unsafe {
            let teb: usize;
            std::arch::asm!(
                "mov {teb}, gs:[0x30]",
                teb = out(reg) teb,
                options(nostack, readonly, preserves_flags),
            );
            if teb == 0 {
                return;
            }
            let val_slot = (teb + val_off as usize) as *mut usize;
            if val_slot.read() != 0 {
                return;
            }
            if let Some(block) = alloc_manual_tls_slot() {
                let ptr_slot = (teb + ptr_off as usize) as *mut usize;
                val_slot.write(block);
                ptr_slot.write(val_slot as usize);
            }
        }
        return;
    }
    let index = TITLE_INDEX.load(Ordering::Relaxed);
    if index == u32::MAX {
        return;
    }
    // SAFETY: reads this thread's own TEB (`gs:[0x30]` and `gs:[0x58]`) and
    // populates our two dedicated Win32 `TlsAlloc` slots verified by live canary.
    unsafe {
        let teb: usize;
        let array: usize;
        std::arch::asm!(
            "mov {teb}, gs:[0x30]",
            "mov {arr}, gs:[0x58]",
            teb = out(reg) teb,
            arr = out(reg) array,
            options(nostack, readonly, preserves_flags),
        );
        if teb == 0 || array == 0 {
            return;
        }
        let block = ((array + (index as usize) * 8) as *const usize).read();
        if block == 0 {
            return;
        }
        let val_slot = (teb + val_off as usize) as *mut usize;
        let ptr_slot = (teb + ptr_off as usize) as *mut usize;
        val_slot.write(block);
        ptr_slot.write(val_slot as usize);
    }
}

/// Releases this thread's manual TLS slot on `DLL_THREAD_DETACH` (no-op when
/// using OS-managed `LoadLibraryExW` static TLS).
#[inline]
pub(crate) fn fini_this_thread() {
    if MANUAL_TLS_SLAB.load(Ordering::Acquire) == 0 {
        return;
    }
    let val_off = FAST_VAL_OFF.load(Ordering::Acquire);
    let ptr_off = FAST_PTR_OFF.load(Ordering::Relaxed);
    if val_off == 0 || ptr_off == 0 {
        return;
    }
    // SAFETY: reads and clears our own private TEB TLS slots on thread exit.
    unsafe {
        let teb: usize;
        std::arch::asm!(
            "mov {teb}, gs:[0x30]",
            teb = out(reg) teb,
            options(nostack, readonly, preserves_flags),
        );
        if teb == 0 {
            return;
        }
        let val_slot = (teb + val_off as usize) as *mut usize;
        let ptr_slot = (teb + ptr_off as usize) as *mut usize;
        let block = val_slot.read();
        if block != 0 {
            val_slot.write(0);
            ptr_slot.write(0);
            free_manual_tls_slot(block);
        }
    }
}

/// Allocates two Win32 TLS slots (< 64) and performs a live hardware canary
/// check proving that `gs:[0x1480 + slot * 8]`, `*(teb_self + 0x1480 + slot * 8)`,
/// and `NtQueryInformationThread(ThreadBasicInformation).TebBaseAddress` all
/// agree with the Windows x64 TEB layout. Returns `(slot_val, slot_ptr, val_off, ptr_off)`.
fn try_alloc_fast_teb_slots() -> Option<(u32, u32, u32, u32)> {
    // SAFETY: allocates two process-wide dynamic TLS slots via Win32.
    let s_val = unsafe { TlsAlloc() };
    if s_val == TLS_OUT_OF_INDEXES || s_val >= TEB_TLS_SLOTS_COUNT {
        if s_val != TLS_OUT_OF_INDEXES {
            // SAFETY: freeing the slot we just allocated.
            unsafe { TlsFree(s_val) };
        }
        return None;
    }
    // SAFETY: allocates second dynamic TLS slot.
    let s_ptr = unsafe { TlsAlloc() };
    if s_ptr == TLS_OUT_OF_INDEXES || s_ptr >= TEB_TLS_SLOTS_COUNT {
        if s_ptr != TLS_OUT_OF_INDEXES {
            // SAFETY: freeing the slot we just allocated.
            unsafe { TlsFree(s_ptr) };
        }
        // SAFETY: freeing the first slot we just allocated.
        unsafe { TlsFree(s_val) };
        return None;
    }
    let val_off = TEB_TLS_SLOTS_OFFSET + s_val * 8;
    let ptr_off = TEB_TLS_SLOTS_OFFSET + s_ptr * 8;

    const CANARY_V: usize = 0x1122_3344_5566_7788;
    const CANARY_P: usize = 0x8877_6655_4433_2211;
    // SAFETY: writes and reads back canaries in our freshly allocated TLS slots
    // on the current thread, restoring both slots and last-error afterwards.
    let ok = unsafe {
        let saved_err = GetLastError();
        let set_v = TlsSetValue(s_val, std::ptr::without_provenance(CANARY_V)) != 0;
        let set_p = TlsSetValue(s_ptr, std::ptr::without_provenance(CANARY_P)) != 0;
        let mut teb: usize = 0;
        let mut got_v_gs: usize = 0;
        let mut got_p_gs: usize = 0;
        if set_v && set_p {
            std::arch::asm!(
                "mov {teb}, gs:[0x30]",
                "mov {gv}, gs:[{voff}]",
                "mov {gp}, gs:[{poff}]",
                teb = out(reg) teb,
                gv = out(reg) got_v_gs,
                gp = out(reg) got_p_gs,
                voff = in(reg) val_off as usize,
                poff = in(reg) ptr_off as usize,
                options(nostack, readonly, preserves_flags),
            );
        }
        let got_v_teb = if teb != 0 {
            ((teb + val_off as usize) as *const usize).read_volatile()
        } else {
            0
        };
        let got_p_teb = if teb != 0 {
            ((teb + ptr_off as usize) as *const usize).read_volatile()
        } else {
            0
        };
        let mut tbi: ThreadBasicInformationData = std::mem::zeroed();
        let tbi_status = NtQueryInformationThread(
            GetCurrentThread(),
            ThreadBasicInformation,
            (&raw mut tbi).cast(),
            size_of::<ThreadBasicInformationData>() as u32,
            std::ptr::null_mut(),
        );
        TlsSetValue(s_val, std::ptr::null());
        TlsSetValue(s_ptr, std::ptr::null());
        SetLastError(saved_err);
        set_v
            && set_p
            && teb != 0
            && got_v_gs == CANARY_V
            && got_p_gs == CANARY_P
            && got_v_teb == CANARY_V
            && got_p_teb == CANARY_P
            && tbi_status == 0
            && tbi.teb_base_address == teb
    };
    if !ok {
        // SAFETY: freeing our slots on canary failure.
        unsafe {
            TlsFree(s_ptr);
            TlsFree(s_val);
        }
        return None;
    }
    Some((s_val, s_ptr, val_off, ptr_off))
}

/// Initializes our two dedicated TEB `TlsSlots` on any threads that already
/// existed before `tls::redirect()` ran (such as early mod host threads).
/// While a peer thread is suspended, performs zero heap allocations and takes
/// zero locks so suspension cannot deadlock.
fn init_existing_threads(index: u32, val_off: u32, ptr_off: u32) -> usize {
    // SAFETY: plain queries of current PID/TID and ToolHelp thread snapshot.
    let (pid, me) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
    let mut tids = Vec::new();
    // SAFETY: snapshot of threads in the system, walked with a sized entry.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap != INVALID_HANDLE_VALUE {
            let mut entry = THREADENTRY32 {
                dwSize: size_of::<THREADENTRY32>() as u32,
                ..std::mem::zeroed()
            };
            let mut more = Thread32First(snap, &mut entry) != 0;
            while more {
                if entry.th32OwnerProcessID == pid && entry.th32ThreadID != me {
                    tids.push(entry.th32ThreadID);
                }
                more = Thread32Next(snap, &mut entry) != 0;
            }
            CloseHandle(snap);
        }
    }
    let mut inited = 0usize;
    for tid in tids {
        // SAFETY: opens a peer thread in our own process; suspends it briefly
        // while doing zero allocations/locks to inspect its TEB and write only
        // our two freshly allocated private TLS slots.
        unsafe {
            let h = OpenThread(THREAD_SUSPEND_RESUME | THREAD_QUERY_INFORMATION, 0, tid);
            if h.is_null() {
                continue;
            }
            if SuspendThread(h) != u32::MAX {
                let mut tbi: ThreadBasicInformationData = std::mem::zeroed();
                let status = NtQueryInformationThread(
                    h,
                    ThreadBasicInformation,
                    (&raw mut tbi).cast(),
                    size_of::<ThreadBasicInformationData>() as u32,
                    std::ptr::null_mut(),
                );
                if status == 0 && tbi.exit_status == STATUS_PENDING && tbi.teb_base_address != 0 {
                    let teb = tbi.teb_base_address;
                    let array = ((teb + 0x58) as *const usize).read_volatile();
                    if array != 0 && (array & 7) == 0 {
                        let block = ((array + (index as usize) * 8) as *const usize).read_volatile();
                        if block != 0 {
                            let val_slot = (teb + val_off as usize) as *mut usize;
                            let ptr_slot = (teb + ptr_off as usize) as *mut usize;
                            val_slot.write_volatile(block);
                            ptr_slot.write_volatile(val_slot as usize);
                            inited += 1;
                        }
                    }
                }
                ResumeThread(h);
            }
            CloseHandle(h);
        }
    }
    inited
}

/// Initializes our manual static TLS slots on any threads that already existed
/// before `redirect_manual()` ran. Allocates each candidate slot BEFORE
/// suspending the peer thread so zero locks/allocs run while suspended.
fn init_existing_threads_manual(val_off: u32, ptr_off: u32) -> usize {
    let (pid, me) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
    let mut tids = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap != INVALID_HANDLE_VALUE {
            let mut entry = THREADENTRY32 {
                dwSize: size_of::<THREADENTRY32>() as u32,
                ..std::mem::zeroed()
            };
            let mut more = Thread32First(snap, &mut entry) != 0;
            while more {
                if entry.th32OwnerProcessID == pid && entry.th32ThreadID != me {
                    tids.push(entry.th32ThreadID);
                }
                more = Thread32Next(snap, &mut entry) != 0;
            }
            CloseHandle(snap);
        }
    }
    let mut inited = 0usize;
    let mut spare: Option<usize> = None;
    for tid in tids {
        let candidate = match spare.take().or_else(alloc_manual_tls_slot) {
            Some(b) => b,
            None => break,
        };
        let mut used = false;
        unsafe {
            let h = OpenThread(THREAD_SUSPEND_RESUME | THREAD_QUERY_INFORMATION, 0, tid);
            if !h.is_null() {
                if SuspendThread(h) != u32::MAX {
                    let mut tbi: ThreadBasicInformationData = std::mem::zeroed();
                    let status = NtQueryInformationThread(
                        h,
                        ThreadBasicInformation,
                        (&raw mut tbi).cast(),
                        size_of::<ThreadBasicInformationData>() as u32,
                        std::ptr::null_mut(),
                    );
                    if status == 0 && tbi.exit_status == STATUS_PENDING && tbi.teb_base_address != 0 {
                        let teb = tbi.teb_base_address;
                        let val_slot = (teb + val_off as usize) as *mut usize;
                        if val_slot.read_volatile() == 0 {
                            let ptr_slot = (teb + ptr_off as usize) as *mut usize;
                            val_slot.write_volatile(candidate);
                            ptr_slot.write_volatile(val_slot as usize);
                            used = true;
                            inited += 1;
                        }
                    }
                    ResumeThread(h);
                }
                CloseHandle(h);
            }
        }
        if !used {
            spare = Some(candidate);
        }
    }
    if let Some(unused) = spare {
        free_manual_tls_slot(unused);
    }
    inited
}

/// Sets up lock-free 2 MiB large-page static TLS for a manually-mapped title
/// executable (`LARP_LARGE_IMAGE`) and rewrites 100% of `gs:[0x58]` loads in
/// `.text` to read our two dedicated TEB `TlsSlots` with zero thunks.
///
/// # Safety
/// `base` is a manually-mapped, relocated PE32+ image (`info`) not yet running.
pub(crate) unsafe fn redirect_manual(base: usize, info: &ImageInfo) -> Result<usize> {
    let Some(tls) = &info.tls else { return Ok(0) };
    let dir = base + tls.directory_rva as usize;
    // SAFETY: TLS directory lies inside the mapped, relocated image.
    let (raw_start, raw_end, index_at, zero_fill) = unsafe {
        let raw_start = ((dir + TLS64_START_ADDRESS_OF_RAW_DATA) as *const usize).read();
        let raw_end = ((dir + TLS64_END_ADDRESS_OF_RAW_DATA) as *const usize).read();
        let index_at = ((dir + TLS64_ADDRESS_OF_INDEX) as *const usize).read() as *mut u32;
        let zero_fill = ((dir + TLS64_SIZE_OF_ZERO_FILL) as *const u32).read() as usize;
        (raw_start, raw_end, index_at, zero_fill)
    };
    if raw_end < raw_start || index_at.is_null() {
        bail!("invalid TLS directory in large-page image");
    }
    let raw_len = raw_end - raw_start;
    let total_len = raw_len.saturating_add(zero_fill).max(64);
    // Page-align each thread's static TLS block (eliminates false sharing across cores).
    let stride = total_len.next_multiple_of(4096);
    let slab_bytes = stride.checked_mul(MANUAL_TLS_SLOTS).ok_or_else(|| anyhow::anyhow!("TLS slab overflow"))?;

    let Some((s_val, s_ptr, val_off, ptr_off)) = try_alloc_fast_teb_slots() else {
        bail!("low TEB TlsSlots (< 64) unavailable for LARP_LARGE_IMAGE");
    };

    // Allocate the 1024-thread static TLS slab on 2 MiB large pages if possible, else normal pages.
    let lp_min = unsafe { GetLargePageMinimum() };
    let mut slab_large = false;
    let slab_mem = if lp_min != 0 {
        let lp_bytes = slab_bytes.next_multiple_of(lp_min);
        let p = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                lp_bytes,
                MEM_RESERVE | MEM_COMMIT | MEM_LARGE_PAGES,
                PAGE_READWRITE,
            )
        };
        if !p.is_null() {
            slab_large = true;
            p
        } else {
            unsafe { VirtualAlloc(std::ptr::null(), slab_bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) }
        }
    } else {
        unsafe { VirtualAlloc(std::ptr::null(), slab_bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) }
    };
    if slab_mem.is_null() {
        unsafe {
            TlsFree(s_ptr);
            TlsFree(s_val);
        }
        bail!("VirtualAlloc for manual static TLS slab failed: {}", std::io::Error::last_os_error());
    }

    for w in &MANUAL_TLS_BITMAP {
        w.store(0, Ordering::Relaxed);
    }
    MANUAL_TLS_RAW_SRC.store(raw_start, Ordering::Relaxed);
    MANUAL_TLS_RAW_LEN.store(raw_len, Ordering::Relaxed);
    MANUAL_TLS_ZERO_LEN.store(zero_fill, Ordering::Relaxed);
    MANUAL_TLS_STRIDE.store(stride, Ordering::Relaxed);
    MANUAL_TLS_SLAB.store(slab_mem as usize, Ordering::Release);
    FAST_PTR_OFF.store(ptr_off, Ordering::Relaxed);
    FAST_VAL_OFF.store(val_off, Ordering::Release);

    init_this_thread();
    let existing_inited = init_existing_threads_manual(val_off, ptr_off);

    let mut patched = 0usize;
    let mut collapsed = 0usize;
    let mut direct_slot = 0usize;
    for section in info
        .sections
        .iter()
        .filter(|s| s.characteristics & SCN_MEM_EXECUTE != 0)
    {
        let start = base + section.rva as usize;
        let len = section.virtual_size as usize;
        let mut old = 0u32;
        if !unsafe { crate::windows::protect_image(start as _, len, PAGE_EXECUTE_READWRITE, &mut old) } {
            bail!("VirtualProtect(code) failed: {}", std::io::Error::last_os_error());
        }
        let code = unsafe { std::slice::from_raw_parts_mut(start as *mut u8, len) };
        let (p, col, dir_cnt) = patch_with_teb_slots(code, start, index_at as usize, val_off, ptr_off);
        patched += p;
        collapsed += col;
        direct_slot += dir_cnt;
        unsafe {
            crate::windows::restore_image_protect(start as _, len, old);
            FlushInstructionCache(GetCurrentProcess(), start as _, len);
        }
    }
    // `_tls_index = 0` so `[r_base + _tls_index * 8]` reads `TEB.TlsSlots[slot_val]`.
    unsafe { index_at.write(0) };

    tracing::info!(
        slot_val = s_val,
        slot_ptr = s_ptr,
        val_off = format_args!("{val_off:#x}"),
        ptr_off = format_args!("{ptr_off:#x}"),
        raw_len,
        zero_fill,
        stride,
        slab_mib = slab_bytes >> 20,
        slab_large,
        existing_inited,
        collapsed,
        direct_slot,
        total = patched,
        "reMono (LARP_LARGE_IMAGE): manual static TLS slab active (100% TEB-inlined, zero thunks)"
    );
    Ok(patched)
}

/// Redirects the image's TLS-array loads if the OS gave it an index other
/// than 0. Returns the number of loads patched.
///
/// # Safety
/// `base` is the image `info` describes, mapped and not yet running.
pub(crate) unsafe fn redirect(base: usize, info: &ImageInfo) -> Result<usize> {
    let Some(tls) = &info.tls else { return Ok(0) };
    // SAFETY: the TLS directory and the index it points to are in the image;
    // the OS relocated the pointer and wrote the index.
    let index_at = unsafe {
        ((base + tls.directory_rva as usize + TLS64_ADDRESS_OF_INDEX) as *const usize).read()
    } as *mut u32;
    // SAFETY: as above.
    let index = unsafe { index_at.read() };
    TITLE_INDEX.store(index, Ordering::Release);
    if index == 0 {
        return Ok(0);
    }
    let inline = opt_inline_tls();
    let teb_slots = if inline { try_alloc_fast_teb_slots() } else { None };
    let existing_inited = if let Some((_, _, val_off, ptr_off)) = teb_slots {
        // Publish slots BEFORE initializing existing threads so any thread
        // spawned concurrently is initialized by `on_thread(DLL_THREAD_ATTACH)`.
        FAST_PTR_OFF.store(ptr_off, Ordering::Relaxed);
        FAST_VAL_OFF.store(val_off, Ordering::Release);
        init_this_thread();
        init_existing_threads(index, val_off, ptr_off)
    } else {
        0
    };
    let thunks_addr = if teb_slots.is_none() {
        Some(thunks(near(base, info.size_of_image as usize)?, index)?)
    } else {
        None
    };

    let mut patched = 0usize;
    let mut collapsed = 0usize;
    let mut direct_slot = 0usize;
    let mut inlined_v1 = 0usize;
    for section in info
        .sections
        .iter()
        .filter(|s| s.characteristics & SCN_MEM_EXECUTE != 0)
    {
        let start = base + section.rva as usize;
        let len = section.virtual_size as usize;
        let mut old = 0;
        // SAFETY: the section is part of the mapped image.
        if !unsafe { crate::windows::protect_image(start as _, len, PAGE_EXECUTE_READWRITE, &mut old) } {
            bail!(
                "VirtualProtect(code) failed: {}",
                std::io::Error::last_os_error()
            );
        }
        // SAFETY: writable now, and no title code runs yet.
        let code = unsafe { std::slice::from_raw_parts_mut(start as *mut u8, len) };
        if let Some((_, _, val_off, ptr_off)) = teb_slots {
            let (p, col, dir) = patch_with_teb_slots(code, start, index_at as usize, val_off, ptr_off);
            patched += p;
            collapsed += col;
            direct_slot += dir;
        } else {
            let (p, inl) = patch_with_inline(
                code,
                start,
                thunks_addr.unwrap(),
                index,
                index_at as usize,
                inline,
            );
            patched += p;
            inlined_v1 += inl;
        }
        // SAFETY: restoring the protection we changed; flushing our own code.
        unsafe {
            crate::windows::restore_image_protect(start as _, len, old);
            FlushInstructionCache(GetCurrentProcess(), start as _, len);
        }
    }
    // SAFETY: see `index_at`; `.data` is writable.
    unsafe { index_at.write(0) };
    if let Some((s_val, s_ptr, val_off, ptr_off)) = teb_slots {
        tracing::info!(
            index,
            slot_val = s_val,
            slot_ptr = s_ptr,
            val_off = format_args!("{val_off:#x}"),
            ptr_off = format_args!("{ptr_off:#x}"),
            existing_inited,
            collapsed,
            direct_slot,
            thunked = 0usize,
            total = patched,
            "reMono (LARP_REMONO_INLINE_TLS): inlined 100% of static TLS loads via TEB TlsSlots (zero thunks)"
        );
    } else if inline {
        tracing::info!(
            index,
            inlined = inlined_v1,
            thunked = patched - inlined_v1,
            total = patched,
            "reMono (LARP_REMONO_INLINE_TLS): inlined direct TLS loads without call/ret thunks (v1 fallback)"
        );
    } else {
        tracing::debug!(index, patched, "static TLS: redirected");
    }
    Ok(patched)
}

/// Conservative superset bitmap of offsets targeted by any relative branch or
/// call byte pattern in `code` (`70..=7F`, `EB`, `E8`, `E9`, `0F 80..=8F`).
fn branch_targets_bitmap(code: &[u8]) -> Vec<u8> {
    let n = code.len();
    let mut bits = vec![0u8; n.div_ceil(8)];
    let mut mark = |dst: isize| {
        if dst >= 0 && (dst as usize) < n {
            let u = dst as usize;
            bits[u >> 3] |= 1u8 << (u & 7);
        }
    };
    for i in 0..n {
        let b = code[i];
        if (0x70..=0x7F).contains(&b) || b == 0xEB {
            if i + 2 <= n {
                mark((i + 2) as isize + (code[i + 1] as i8) as isize);
            }
        } else if b == 0xE8 || b == 0xE9 {
            if i + 5 <= n {
                let rel = i32::from_le_bytes([code[i + 1], code[i + 2], code[i + 3], code[i + 4]]);
                mark((i + 5) as isize + rel as isize);
            }
        } else if b == 0x0F && i + 6 <= n && (0x80..=0x8F).contains(&code[i + 1]) {
            let rel = i32::from_le_bytes([code[i + 2], code[i + 3], code[i + 4], code[i + 5]]);
            mark((i + 6) as isize + rel as isize);
        }
    }
    bits
}

#[inline]
fn is_target(bits: &[u8], off: usize) -> bool {
    (bits[off >> 3] & (1u8 << (off & 7))) != 0
}

/// Matches `mov r_idx32, DWORD PTR [rip + disp32]` loading from `index_at`.
/// Returns `(insn_len, reg_0_to_15)`.
#[inline]
fn match_tls_index_load(code: &[u8], at: usize, off: usize, index_at: usize) -> Option<(usize, usize)> {
    let n = code.len();
    if off + 6 <= n && code[off] == 0x8B && code[off + 1] & 0xC7 == 0x05 {
        let disp = i32::from_le_bytes([code[off + 2], code[off + 3], code[off + 4], code[off + 5]]);
        if (at + off + 6).wrapping_add_signed(disp as isize) == index_at {
            return Some((6, usize::from((code[off + 1] >> 3) & 7)));
        }
    }
    if off + 7 <= n && code[off] == 0x44 && code[off + 1] == 0x8B && code[off + 2] & 0xC7 == 0x05 {
        let disp = i32::from_le_bytes([code[off + 3], code[off + 4], code[off + 5], code[off + 6]]);
        if (at + off + 7).wrapping_add_signed(disp as isize) == index_at {
            return Some((7, 8 + usize::from((code[off + 2] >> 3) & 7)));
        }
    }
    None
}

/// Matches `mov r_base, QWORD PTR gs:[0x58]` (9 bytes, `r_base != rsp`).
#[inline]
fn match_gs_tls_load(code: &[u8], off: usize) -> Option<usize> {
    if off + LOAD_LEN > code.len() {
        return None;
    }
    let c = &code[off..off + LOAD_LEN];
    let rex = c[1];
    let reg = usize::from((c[3] >> 3) & 7) | if rex & 4 != 0 { 8 } else { 0 };
    if c[0] == 0x65
        && (rex == 0x48 || rex == 0x4C)
        && c[2] == 0x8B
        && c[3] & 0xC7 == 0x04
        && c[4..] == [0x25, 0x58, 0, 0, 0]
        && reg != 4
    {
        Some(reg)
    } else {
        None
    }
}

/// Matches `mov r_dst, QWORD PTR [r_base + r_idx*8]` (4 bytes) and returns `r_dst`.
#[inline]
fn match_indexed_tls_load(code: &[u8], off: usize, base_reg: usize, idx_reg: usize) -> Option<usize> {
    if off + 4 > code.len() {
        return None;
    }
    let [rex, op, modrm, sib] = [code[off], code[off + 1], code[off + 2], code[off + 3]];
    if op != 0x8B || (rex & 0xF8) != 0x48 || (modrm & 0xC7) != 0x04 {
        return None;
    }
    let scale = sib >> 6;
    let sib_idx = usize::from((sib >> 3) & 7) | if rex & 2 != 0 { 8 } else { 0 };
    let sib_base = usize::from(sib & 7) | if rex & 1 != 0 { 8 } else { 0 };
    let dst = usize::from((modrm >> 3) & 7) | if rex & 4 != 0 { 8 } else { 0 };
    (scale == 3 && sib_base == base_reg && sib_idx == idx_reg).then_some(dst)
}

/// Matches `mov r_dst, QWORD PTR [r_base]` (3B normally, 4B for `rbp`/`r13`/`r12`)
/// and returns `(insn_len, r_dst)`.
#[inline]
fn match_direct_tls_deref(code: &[u8], off: usize, base_reg: usize) -> Option<(usize, usize)> {
    let n = code.len();
    if off + 3 > n {
        return None;
    }
    let [rex, op, modrm] = [code[off], code[off + 1], code[off + 2]];
    if op != 0x8B || (rex & 0xFA) != 0x48 {
        return None;
    }
    let rm = usize::from(modrm & 7) | if rex & 1 != 0 { 8 } else { 0 };
    if rm != base_reg {
        return None;
    }
    let dst = usize::from((modrm >> 3) & 7) | if rex & 4 != 0 { 8 } else { 0 };
    let md = modrm >> 6;
    let bl = base_reg & 7;
    if md == 0 && bl != 4 && bl != 5 {
        return Some((3, dst));
    }
    if md == 1 && bl == 5 && off + 4 <= n && code[off + 3] == 0 {
        return Some((4, dst));
    }
    if md == 0 && bl == 4 && off + 4 <= n && code[off + 3] == 0x24 {
        return Some((4, dst));
    }
    None
}

/// Matches a pure register-to-register `mov r64/r32, r64/r32` (2 or 3 bytes,
/// no memory operand, no flags touched) that neither reads nor writes
/// `forbid_a`, `forbid_b`, or `rsp` (reg 4).
#[inline]
fn match_indep_reg_mov(code: &[u8], off: usize, forbid_a: usize, forbid_b: usize) -> Option<usize> {
    let n = code.len();
    if off + 2 > n {
        return None;
    }
    let b0 = code[off];
    if b0 == 0x89 || b0 == 0x8B {
        let m = code[off + 1];
        if (m & 0xC0) == 0xC0 {
            let r1 = usize::from((m >> 3) & 7);
            let r2 = usize::from(m & 7);
            if r1 != forbid_a && r1 != forbid_b && r1 != 4 && r2 != forbid_a && r2 != forbid_b && r2 != 4 {
                return Some(2);
            }
        }
    }
    if off + 3 <= n && (b0 & 0xF2) == 0x40 && (code[off + 1] == 0x89 || code[off + 1] == 0x8B) {
        let m = code[off + 2];
        if (m & 0xC0) == 0xC0 {
            let r1 = usize::from((m >> 3) & 7) | if b0 & 4 != 0 { 8 } else { 0 };
            let r2 = usize::from(m & 7) | if b0 & 1 != 0 { 8 } else { 0 };
            if r1 != forbid_a && r1 != forbid_b && r1 != 4 && r2 != forbid_a && r2 != forbid_b && r2 != 4 {
                return Some(3);
            }
        }
    }
    None
}

/// Writes `mov r64, QWORD PTR gs:[gs_off]` (exact 9 bytes; `reg != 4`).
#[inline]
fn write_mov_gs(dst: &mut [u8], reg: usize, gs_off: u32) {
    let r = ((reg >> 3) & 1) as u8;
    let l = (reg & 7) as u8;
    let d = gs_off.to_le_bytes();
    dst[..9].copy_from_slice(&[
        0x65,
        0x48 | (r << 2),
        0x8B,
        (l << 3) | 4,
        0x25,
        d[0],
        d[1],
        d[2],
        d[3],
    ]);
}

/// Fills `dst` with canonical x86-64 NOPs.
#[inline]
fn write_nops(dst: &mut [u8]) {
    match dst.len() {
        0 => {}
        1 => dst[0] = 0x90,
        2 => dst.copy_from_slice(&[0x66, 0x90]),
        3 => dst.copy_from_slice(&[0x0F, 0x1F, 0x00]),
        4 => dst.copy_from_slice(&[0x0F, 0x1F, 0x40, 0x00]),
        _ => dst.fill(0x90),
    }
}

/// Rewrites 100% of `mov r64, gs:[0x58]` loads using verified x64 TEB `TlsSlots`
/// (`val_off` -> `array[index]`, `ptr_off` -> `&TEB.TlsSlots[slot_val]`):
/// - Rule 1 (`P1_contig` & `P1_gap` with 0..=3 indep reg movs): parallel
///   `mov r_base, gs:[ptr_off]; mov r_dst, gs:[val_off]; <gap>; nop1/2`.
/// - Rule 2 (`P2_contig`): parallel `mov r_base, gs:[ptr_off]; mov r_dst, gs:[val_off]; nop1/2`.
/// - Rule 4 (`DIRECT_contig` & `DIRECT_gap` with `dst == base` and 0..=3 indep reg movs):
///   single instruction `mov r_base, gs:[val_off]; <gap>; nop3/4`.
/// - Rule 5 (every remaining `mov r_base, gs:[0x58]`): 9-byte in-place `mov r_base, gs:[ptr_off]`.
///
/// Returns `(total_patched, collapsed, direct_slot)`.
fn patch_with_teb_slots(
    code: &mut [u8],
    at: usize,
    index_at: usize,
    val_off: u32,
    ptr_off: u32,
) -> (usize, usize, usize) {
    let bits = branch_targets_bitmap(code);
    let mut total = 0usize;
    let mut collapsed = 0usize;
    let mut direct_slot = 0usize;
    let mut i = 0usize;
    while i + LOAD_LEN <= code.len() {
        // Rule 1: mov r_idx, [index_at] + mov r_base, gs:[0x58] + (0..=3 indep reg movs) + mov r_idx, [r_base + r_idx*8]
        if let Some((mlen, idx_reg)) = match_tls_index_load(code, at, i, index_at)
            && let Some(base_reg) = match_gs_tls_load(code, i + mlen)
            && base_reg != idx_reg
            && !is_target(&bits, i + mlen)
        {
            let gap_start = i + mlen + LOAD_LEN;
            let mut cur = gap_start;
            let mut gap_ok = !is_target(&bits, gap_start);
            let mut matched_end = None;
            if gap_ok {
                for step in 0..=3 {
                    if match_indexed_tls_load(code, cur, base_reg, idx_reg) == Some(idx_reg) {
                        matched_end = Some(cur + 4);
                        break;
                    }
                    if step == 3 {
                        break;
                    }
                    let Some(gl) = match_indep_reg_mov(code, cur, base_reg, idx_reg) else {
                        break;
                    };
                    cur += gl;
                    if is_target(&bits, cur) {
                        gap_ok = false;
                        break;
                    }
                }
            }
            if gap_ok && let Some(end) = matched_end {
                let glen = cur - gap_start;
                let mut gap_buf = [0u8; 16];
                if glen <= gap_buf.len() {
                    gap_buf[..glen].copy_from_slice(&code[gap_start..cur]);
                    write_mov_gs(&mut code[i..i + 9], base_reg, ptr_off);
                    write_mov_gs(&mut code[i + 9..i + 18], idx_reg, val_off);
                    code[i + 18..i + 18 + glen].copy_from_slice(&gap_buf[..glen]);
                    write_nops(&mut code[i + 18 + glen..end]);
                    total += 1;
                    collapsed += 1;
                    i = end;
                    continue;
                }
            }
        }
        if let Some(base_reg) = match_gs_tls_load(code, i) {
            // Rule 2: mov r_base, gs:[0x58] + mov r_idx, [index_at] + mov r_idx, [r_base + r_idx*8]
            if let Some((mlen, idx_reg)) = match_tls_index_load(code, at, i + LOAD_LEN, index_at)
                && base_reg != idx_reg
                && match_indexed_tls_load(code, i + LOAD_LEN + mlen, base_reg, idx_reg) == Some(idx_reg)
                && !is_target(&bits, i + LOAD_LEN)
                && !is_target(&bits, i + LOAD_LEN + mlen)
            {
                let end = i + LOAD_LEN + mlen + 4;
                write_mov_gs(&mut code[i..i + 9], base_reg, ptr_off);
                write_mov_gs(&mut code[i + 9..i + 18], idx_reg, val_off);
                write_nops(&mut code[i + 18..end]);
                total += 1;
                collapsed += 1;
                i = end;
                continue;
            }
            // Rule 4: mov r_base, gs:[0x58] + (0..=3 indep reg movs) + mov r_base, [r_base]
            let gap_start = i + LOAD_LEN;
            let mut cur = gap_start;
            let mut gap_ok = !is_target(&bits, gap_start);
            let mut matched_direct = None;
            if gap_ok {
                for step in 0..=3 {
                    if let Some((dlen, dst_reg)) = match_direct_tls_deref(code, cur, base_reg)
                        && dst_reg == base_reg
                    {
                        matched_direct = Some(cur + dlen);
                        break;
                    }
                    if step == 3 {
                        break;
                    }
                    let Some(gl) = match_indep_reg_mov(code, cur, base_reg, base_reg) else {
                        break;
                    };
                    cur += gl;
                    if is_target(&bits, cur) {
                        gap_ok = false;
                        break;
                    }
                }
            }
            if gap_ok && let Some(end) = matched_direct {
                let glen = cur - gap_start;
                let mut gap_buf = [0u8; 16];
                if glen <= gap_buf.len() {
                    gap_buf[..glen].copy_from_slice(&code[gap_start..cur]);
                    write_mov_gs(&mut code[i..i + 9], base_reg, val_off);
                    code[i + 9..i + 9 + glen].copy_from_slice(&gap_buf[..glen]);
                    write_nops(&mut code[i + 9 + glen..end]);
                    total += 1;
                    collapsed += 1;
                    i = end;
                    continue;
                }
            }
            // Rule 5: 9-byte in-place drop-in `mov r_base, gs:[ptr_off]` (zero thunks!)
            write_mov_gs(&mut code[i..i + 9], base_reg, ptr_off);
            total += 1;
            direct_slot += 1;
            i += LOAD_LEN;
        } else {
            i += 1;
        }
    }
    (total, collapsed, direct_slot)
}

/// Emits `mov r_base, gs:[0x58]; lea r_base, [r_base + disp]; mov r_dst, [r_base]`
/// padded with canonical NOPs to `dst.len()` (19 or 20 bytes). Preserves flags
/// and produces identical `r_base` and `r_dst` to the thunked sequence.
fn write_inlined_tls(dst: &mut [u8], base_reg: usize, dst_reg: usize, disp: i32) {
    let br = ((base_reg >> 3) & 1) as u8;
    let bl = (base_reg & 7) as u8;
    let dr = ((dst_reg >> 3) & 1) as u8;
    let dl = (dst_reg & 7) as u8;
    let mut pos = 0usize;
    // 1. mov r_base, QWORD PTR gs:[0x58] (9B)
    write_mov_gs(&mut dst[pos..pos + 9], base_reg, 0x58);
    pos += 9;
    // 2. lea r_base, [r_base + disp] (4B for disp8, 7B for disp32; bl != 4)
    let lea_rex = 0x48 | (br << 2) | br;
    if let Ok(d8) = i8::try_from(disp) {
        dst[pos..pos + 4].copy_from_slice(&[lea_rex, 0x8D, 0x40 | (bl << 3) | bl, d8 as u8]);
        pos += 4;
    } else {
        let d = disp.to_le_bytes();
        dst[pos..pos + 7].copy_from_slice(&[lea_rex, 0x8D, 0x80 | (bl << 3) | bl, d[0], d[1], d[2], d[3]]);
        pos += 7;
    }
    // 3. mov r_dst, QWORD PTR [r_base] (3B; bl != 4 && bl != 5)
    let mov_rex = 0x48 | (dr << 2) | br;
    dst[pos..pos + 3].copy_from_slice(&[mov_rex, 0x8B, (dl << 3) | bl]);
    pos += 3;
    // 4. Pad remainder (0, 1, 3, or 4 bytes) with canonical x86-64 NOPs.
    write_nops(&mut dst[pos..]);
}

/// Fallback path (used when `LARP_REMONO_INLINE_TLS=0` or when low TEB slots
/// are unavailable): rewrites each `mov r64, gs:[0x58]` in `code`.
fn patch_with_inline(
    code: &mut [u8],
    at: usize,
    thunks: usize,
    index: u32,
    index_at: usize,
    inline: bool,
) -> (usize, usize) {
    let disp = inline
        .then(|| index.checked_mul(8).and_then(|d| i32::try_from(d).ok()))
        .flatten();
    let targets = disp.map(|_| branch_targets_bitmap(code));
    let mut count = 0;
    let mut inlined = 0;
    let mut i = 0;
    while i + LOAD_LEN <= code.len() {
        // Pattern 1: mov r_idx, [index_at] (6/7B) + mov r_base, gs:[0x58] (9B) + mov r_dst, [r_base + r_idx*8] (4B)
        if let (Some(d), Some(bits)) = (disp, targets.as_deref())
            && let Some((mlen, idx_reg)) = match_tls_index_load(code, at, i, index_at)
            && let Some(base_reg) = match_gs_tls_load(code, i + mlen)
            && let Some(dst_reg) = match_indexed_tls_load(code, i + mlen + LOAD_LEN, base_reg, idx_reg)
            && dst_reg == idx_reg
            && base_reg != idx_reg
            && (base_reg & 7) != 4
            && (base_reg & 7) != 5
            && !is_target(bits, i + mlen)
            && !is_target(bits, i + mlen + LOAD_LEN)
        {
            let total = mlen + LOAD_LEN + 4;
            write_inlined_tls(&mut code[i..i + total], base_reg, dst_reg, d);
            count += 1;
            inlined += 1;
            i += total;
            continue;
        }
        if let Some(base_reg) = match_gs_tls_load(code, i) {
            // Pattern 2: mov r_base, gs:[0x58] (9B) + mov r_idx, [index_at] (6/7B) + mov r_dst, [r_base + r_idx*8] (4B)
            if let (Some(d), Some(bits)) = (disp, targets.as_deref())
                && let Some((mlen, idx_reg)) = match_tls_index_load(code, at, i + LOAD_LEN, index_at)
                && let Some(dst_reg) = match_indexed_tls_load(code, i + LOAD_LEN + mlen, base_reg, idx_reg)
                && dst_reg == idx_reg
                && base_reg != idx_reg
                && (base_reg & 7) != 4
                && (base_reg & 7) != 5
                && !is_target(bits, i + LOAD_LEN)
                && !is_target(bits, i + LOAD_LEN + mlen)
            {
                let total = LOAD_LEN + mlen + 4;
                write_inlined_tls(&mut code[i..i + total], base_reg, dst_reg, d);
                count += 1;
                inlined += 1;
                i += total;
                continue;
            }
            let rel = (thunks + base_reg * THUNK_SIZE) as i64 - (at + i + 5) as i64;
            code[i] = 0xE8;
            code[i + 1..i + 5].copy_from_slice(&(rel as i32).to_le_bytes());
            code[i + 5..i + 9].copy_from_slice(&[0x0F, 0x1F, 0x40, 0x00]);
            count += 1;
            i += LOAD_LEN;
        } else {
            i += 1;
        }
    }
    (count, inlined)
}

/// Fills `block` with one thunk per register: `mov r, gs:[0x58];
/// lea r, [r + index * 8]; ret` (flags untouched, like the load it replaces).
fn thunks(block: *mut u8, index: u32) -> Result<usize> {
    let disp = (index * 8).to_le_bytes();
    for reg in 0..16u8 {
        let (r, low) = (reg >> 3, reg & 7);
        let mut code = vec![0x65, 0x48 | r << 2, 0x8B, low << 3 | 4, 0x25, 0x58, 0, 0, 0];
        code.extend([0x48 | r << 2 | r, 0x8D, 0x80 | low << 3 | low]);
        if low == 4 {
            code.push(0x24); // SIB: [r12 + disp32]
        }
        code.extend(disp);
        code.push(0xC3);
        // SAFETY: `block` holds 16 thunks and is still writable.
        unsafe {
            std::ptr::copy_nonoverlapping(
                code.as_ptr(),
                block.add(usize::from(reg) * THUNK_SIZE),
                code.len(),
            )
        };
    }
    let mut old = 0;
    // SAFETY: `block` is our allocation of one page.
    if unsafe { VirtualProtect(block as _, 4096, PAGE_EXECUTE_READ, &mut old) } == 0 {
        bail!(
            "VirtualProtect(TLS thunks) failed: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(block as usize)
}

/// One writable page within `rel32` reach of `[base, base + size)`. Leaked:
/// title code calls into it for the life of the process (these thunks, and
/// the blocks of `crate::detour`).
pub(crate) fn near(base: usize, size: usize) -> Result<*mut u8> {
    near_block(base, size, 4096)
}

/// `len` writable, zeroed bytes within `rel32` reach of `[base, base +
/// size)`, leaked like [`near`]'s page.
pub(crate) fn near_block(base: usize, size: usize, len: usize) -> Result<*mut u8> {
    const GRANULE: usize = 0x1_0000;
    // The search spans 1 GiB each side, so every call site stays in reach.
    if size >= 1 << 30 {
        bail!("image too large for a page of ours within rel32 reach");
    }
    let above = (base + size).next_multiple_of(GRANULE);
    for k in 0..(1usize << 14) {
        for hint in [
            base.checked_sub(len.next_multiple_of(GRANULE) + k * GRANULE),
            Some(above + k * GRANULE),
        ] {
            let Some(hint) = hint else { continue };
            // SAFETY: a fresh allocation at a free address, or null.
            let p = unsafe {
                VirtualAlloc(
                    hint as *const c_void,
                    len,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_READWRITE,
                )
            };
            if !p.is_null() {
                return Ok(p.cast());
            }
        }
    }
    bail!("no free page near the image")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teb_canary_and_thread_basic_info_match_live_x64_os() {
        assert_eq!(size_of::<ThreadBasicInformationData>(), 48);
        let (s_val, s_ptr, val_off, ptr_off) =
            try_alloc_fast_teb_slots().expect("live x64 Windows TEB canary must pass");
        assert_eq!(val_off, TEB_TLS_SLOTS_OFFSET + s_val * 8);
        assert_eq!(ptr_off, TEB_TLS_SLOTS_OFFSET + s_ptr * 8);
        assert!(s_val < TEB_TLS_SLOTS_COUNT && s_ptr < TEB_TLS_SLOTS_COUNT && s_val != s_ptr);

        // Verify direct write/read of `(val_slot, ptr_slot)` on a freshly spawned thread.
        let handle = std::thread::spawn(move || unsafe {
            let teb: usize;
            std::arch::asm!("mov {}, gs:[0x30]", out(reg) teb, options(nostack, readonly, preserves_flags));
            let val_slot = (teb + val_off as usize) as *mut usize;
            let ptr_slot = (teb + ptr_off as usize) as *mut usize;
            let sentinel = 0x0000_7FF7_CAFE_BABEusize;
            val_slot.write(sentinel);
            ptr_slot.write(val_slot as usize);
            let got_val: usize;
            let got_ptr: usize;
            std::arch::asm!(
                "mov {v}, gs:[{voff}]",
                "mov {p}, gs:[{poff}]",
                v = out(reg) got_val,
                p = out(reg) got_ptr,
                voff = in(reg) val_off as usize,
                poff = in(reg) ptr_off as usize,
                options(nostack, readonly, preserves_flags),
            );
            assert_eq!(got_val, sentinel);
            assert_eq!(*(got_ptr as *const usize), sentinel);
        });
        handle.join().unwrap();

        // SAFETY: freeing slots allocated only for this test.
        unsafe {
            TlsFree(s_ptr);
            TlsFree(s_val);
        }
    }

    #[test]
    fn teb_slots_rewriter_handles_all_five_rules_with_exact_encodings() {
        let at = 0x14003_3000usize;
        let index_at = 0x146E0_8B2Cusize;
        let val_off = 0x14E0u32;
        let ptr_off = 0x14E8u32;

        // Rule 1 (P1_contig, 19B): mov eax, [rip+disp]; mov rcx, gs:[0x58]; mov rax, [rcx+rax*8]
        let d1 = (index_at as i64 - (at as i64 + 6)) as i32;
        let mut r1 = Vec::new();
        r1.extend([0x8B, 0x05]);
        r1.extend(d1.to_le_bytes());
        r1.extend([0x65, 0x48, 0x8B, 0x0C, 0x25, 0x58, 0, 0, 0]);
        r1.extend([0x48, 0x8B, 0x04, 0xC1]);
        assert_eq!(r1.len(), 19);
        assert_eq!(patch_with_teb_slots(&mut r1, at, index_at, val_off, ptr_off), (1, 1, 0));
        assert_eq!(
            r1,
            [
                0x65, 0x48, 0x8B, 0x0C, 0x25, 0xE8, 0x14, 0, 0, // mov rcx, gs:[0x14e8]
                0x65, 0x48, 0x8B, 0x04, 0x25, 0xE0, 0x14, 0, 0, // mov rax, gs:[0x14e0]
                0x90,                                            // nop
            ]
        );

        // Rule 1 with gap (P1_gap, 25B): mov eax, [rip+disp]; mov rcx, gs:[0x58]; mov rsi, rdx; mov edi, r8d; mov rax, [rcx+rax*8]
        let mut r1g = Vec::new();
        r1g.extend([0x8B, 0x05]);
        r1g.extend(d1.to_le_bytes());
        r1g.extend([0x65, 0x48, 0x8B, 0x0C, 0x25, 0x58, 0, 0, 0]);
        r1g.extend([0x48, 0x89, 0xD6]); // mov rsi, rdx (independent of rcx, rax)
        r1g.extend([0x44, 0x89, 0xC7]); // mov edi, r8d (independent of rcx, rax)
        r1g.extend([0x48, 0x8B, 0x04, 0xC1]);
        assert_eq!(r1g.len(), 25);
        assert_eq!(patch_with_teb_slots(&mut r1g, at, index_at, val_off, ptr_off), (1, 1, 0));
        assert_eq!(
            r1g,
            [
                0x65, 0x48, 0x8B, 0x0C, 0x25, 0xE8, 0x14, 0, 0, // mov rcx, gs:[0x14e8]
                0x65, 0x48, 0x8B, 0x04, 0x25, 0xE0, 0x14, 0, 0, // mov rax, gs:[0x14e0]
                0x48, 0x89, 0xD6,                               // mov rsi, rdx
                0x44, 0x89, 0xC7,                               // mov edi, r8d
                0x90,                                           // nop
            ]
        );

        // Rule 2 (P2_contig, 20B): mov r8, gs:[0x58]; mov r9d, [rip+disp]; mov r9, [r8+r9*8]
        let d2 = (index_at as i64 - (at as i64 + 16)) as i32;
        let mut r2 = Vec::new();
        r2.extend([0x65, 0x4C, 0x8B, 0x04, 0x25, 0x58, 0, 0, 0]);
        r2.extend([0x44, 0x8B, 0x0D]);
        r2.extend(d2.to_le_bytes());
        r2.extend([0x4F, 0x8B, 0x0C, 0xC8]);
        assert_eq!(r2.len(), 20);
        assert_eq!(patch_with_teb_slots(&mut r2, at, index_at, val_off, ptr_off), (1, 1, 0));
        assert_eq!(
            r2,
            [
                0x65, 0x4C, 0x8B, 0x04, 0x25, 0xE8, 0x14, 0, 0, // mov r8, gs:[0x14e8]
                0x65, 0x4C, 0x8B, 0x0C, 0x25, 0xE0, 0x14, 0, 0, // mov r9, gs:[0x14e0]
                0x66, 0x90,                                     // nop2
            ]
        );

        // Rule 4 (DIRECT_contig + DIRECT_gap): mov rax, gs:[0x58]; mov rsi, rcx; mov rax, [rax]
        let mut r4 = vec![
            0x65, 0x48, 0x8B, 0x04, 0x25, 0x58, 0, 0, 0, // mov rax, gs:[0x58]
            0x48, 0x89, 0xCE,                            // mov rsi, rcx
            0x48, 0x8B, 0x00,                            // mov rax, [rax]
        ];
        assert_eq!(patch_with_teb_slots(&mut r4, at, index_at, val_off, ptr_off), (1, 1, 0));
        assert_eq!(
            r4,
            [
                0x65, 0x48, 0x8B, 0x04, 0x25, 0xE0, 0x14, 0, 0, // mov rax, gs:[0x14e0]
                0x48, 0x89, 0xCE,                               // mov rsi, rcx
                0x0F, 0x1F, 0x00,                               // nop3
            ]
        );

        // Rule 4 with r12 (4B deref SIB 0x24): mov r12, gs:[0x58]; mov r12, [r12]
        let mut r4_r12 = vec![
            0x65, 0x4C, 0x8B, 0x24, 0x25, 0x58, 0, 0, 0, // mov r12, gs:[0x58]
            0x4D, 0x8B, 0x24, 0x24,                      // mov r12, [r12]
        ];
        assert_eq!(patch_with_teb_slots(&mut r4_r12, at, index_at, val_off, ptr_off), (1, 1, 0));
        assert_eq!(
            r4_r12,
            [
                0x65, 0x4C, 0x8B, 0x24, 0x25, 0xE0, 0x14, 0, 0, // mov r12, gs:[0x14e0]
                0x0F, 0x1F, 0x40, 0x00,                         // nop4
            ]
        );

        // Rule 5 (interior branch target guards Rule 4 -> 9-byte in-place `gs:[ptr_off]` drop-in!)
        let mut r5 = vec![
            0xEB, 0x09,                                     // jmp +9 -> lands on `mov rax, [rax]`
            0x65, 0x48, 0x8B, 0x04, 0x25, 0x58, 0, 0, 0,    // mov rax, gs:[0x58]
            0x48, 0x8B, 0x00,                               // mov rax, [rax]
        ];
        assert_eq!(patch_with_teb_slots(&mut r5, at, index_at, val_off, ptr_off), (1, 0, 1));
        assert_eq!(
            r5,
            [
                0xEB, 0x09,
                0x65, 0x48, 0x8B, 0x04, 0x25, 0xE8, 0x14, 0, 0, // mov rax, gs:[0x14e8]
                0x48, 0x8B, 0x00,                               // untouched!
            ]
        );
    }

    #[test]
    fn inline_tls_rewrites_pattern1_and_pattern2_with_exact_encodings() {
        let at = 0x14003_3000usize;
        let index_at = 0x146E0_8B2Cusize;
        let thunks = 0x14800_0000usize;

        // Pattern 1 (19B): mov eax, [rip+disp]; mov rcx, gs:[0x58]; mov rax, [rcx+rax*8]
        let d1 = (index_at as i64 - (at as i64 + 6)) as i32;
        let mut p1 = Vec::new();
        p1.extend([0x8B, 0x05]);
        p1.extend(d1.to_le_bytes());
        p1.extend([0x65, 0x48, 0x8B, 0x0C, 0x25, 0x58, 0, 0, 0]);
        p1.extend([0x48, 0x8B, 0x04, 0xC1]);
        assert_eq!(p1.len(), 19);

        // With index = 19 (disp = 0x98, disp32): exact 19B with zero padding.
        let mut buf = p1.clone();
        let (cnt, inl) = patch_with_inline(&mut buf, at, thunks, 19, index_at, true);
        assert_eq!((cnt, inl), (1, 1));
        assert_eq!(
            buf,
            [
                0x65, 0x48, 0x8B, 0x0C, 0x25, 0x58, 0, 0, 0, // mov rcx, gs:[0x58]
                0x48, 0x8D, 0x89, 0x98, 0x00, 0x00, 0x00,    // lea rcx, [rcx+0x98]
                0x48, 0x8B, 0x01,                             // mov rax, [rcx]
            ]
        );

        // With index = 3 (disp = 0x18, disp8): 16B + 3B NOP.
        let mut buf8 = p1.clone();
        let (cnt8, inl8) = patch_with_inline(&mut buf8, at, thunks, 3, index_at, true);
        assert_eq!((cnt8, inl8), (1, 1));
        assert_eq!(
            buf8,
            [
                0x65, 0x48, 0x8B, 0x0C, 0x25, 0x58, 0, 0, 0, // mov rcx, gs:[0x58]
                0x48, 0x8D, 0x49, 0x18,                       // lea rcx, [rcx+0x18]
                0x48, 0x8B, 0x01,                             // mov rax, [rcx]
                0x0F, 0x1F, 0x00,                             // nop3
            ]
        );

        // Pattern 2 (20B) with high regs: mov r8, gs:[0x58]; mov r9d, [rip+disp]; mov r9, [r8+r9*8]
        let d2 = (index_at as i64 - (at as i64 + 16)) as i32;
        let mut p2 = Vec::new();
        p2.extend([0x65, 0x4C, 0x8B, 0x04, 0x25, 0x58, 0, 0, 0]); // mov r8, gs:[0x58]
        p2.extend([0x44, 0x8B, 0x0D]);                             // mov r9d, [rip+disp]
        p2.extend(d2.to_le_bytes());
        p2.extend([0x4F, 0x8B, 0x0C, 0xC8]);                       // mov r9, [r8+r9*8]
        assert_eq!(p2.len(), 20);
        let (cnt2, inl2) = patch_with_inline(&mut p2, at, thunks, 19, index_at, true);
        assert_eq!((cnt2, inl2), (1, 1));
        assert_eq!(
            p2,
            [
                0x65, 0x4C, 0x8B, 0x04, 0x25, 0x58, 0, 0, 0, // mov r8, gs:[0x58]
                0x4D, 0x8D, 0x80, 0x98, 0x00, 0x00, 0x00,    // lea r8, [r8+0x98]
                0x4D, 0x8B, 0x08,                             // mov r9, [r8]
                0x90,                                         // nop
            ]
        );

        // Interior branch targeting `gs:[0x58]` (+6) must fall back to call thunk!
        let mut guarded = vec![0xEB, 0x06]; // jmp +6 -> lands on byte 8 (i.e. +6 inside Pattern 1 at offset 2)
        let d_g = (index_at as i64 - ((at + 2) as i64 + 6)) as i32;
        guarded.extend([0x8B, 0x05]);
        guarded.extend(d_g.to_le_bytes());
        guarded.extend([0x65, 0x48, 0x8B, 0x0C, 0x25, 0x58, 0, 0, 0]);
        guarded.extend([0x48, 0x8B, 0x04, 0xC1]);
        let (cnt_g, inl_g) = patch_with_inline(&mut guarded, at, thunks, 19, index_at, true);
        assert_eq!((cnt_g, inl_g), (1, 0));
        assert_eq!(guarded[8], 0xE8);
    }
}
