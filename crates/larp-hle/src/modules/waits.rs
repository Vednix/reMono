//! Title synchronization HLE: `Sleep` / wait observation plus a zero-syscall
//! user-mode `WaitOnAddress` fast path (`LARP_OPT_USER_EVENTS`) for the
//! title's exclusive auto-reset worker-wake events.
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::{HleModule, hle_export, runtime};
use windows_sys::Win32::Foundation::{
    CloseHandle as os_close_handle, ERROR_TIMEOUT, GetLastError, HANDLE, SetLastError,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Threading as os;

// ---------------------------------------------------------------------------
// Pillar 1: Lock-free user-mode auto-reset events (`WaitOnAddress`).
// ---------------------------------------------------------------------------

/// Direct-mapped slot table indexed by `(handle >> 2) & (USER_EVENT_SLOTS - 1)`.
/// Windows kernel handles are 4-byte aligned and densely allocated from 0x4, so
/// 4096 slots cover handles 0x0000..0x3FFC with O(1) collision-free lookup and
/// one cache line touched per `SetEvent` / `WaitForSingleObject`.
const USER_EVENT_SLOTS: usize = 4096;

/// Handle tag states encoded in the low 2 bits of `UserEventSlot::handle`
/// (valid Win32 kernel handles are always multiples of 4).
const TAG_MASK: usize = 3;
const TAG_CLAIMING: usize = 1;
const TAG_ACTIVE: usize = 2;
const TAG_CLOSING: usize = 3;

#[inline]
fn is_user_routed(tag: usize, h: usize) -> bool {
    let mode = tag & TAG_MASK;
    (tag & !TAG_MASK) == h && (mode == TAG_ACTIVE || mode == TAG_CLAIMING)
}

/// Bitset recording handles created by the title via `CreateEventA`/`CreateEventW`
/// as unnamed auto-reset events (`bManualReset == 0 && lpName.is_null()`).
/// 256 * 64 = 16,384 handle indices (handles 0x0000..0xFFFC).
const TRACKED_WORDS: usize = 256;
static AUTO_RESET_EVENTS: [AtomicU64; TRACKED_WORDS] = [const { AtomicU64::new(0) }; TRACKED_WORDS];

/// Count of threads currently executing the cold OS `SetEvent` path.
/// Used once per claimed handle with `SeqCst` store/load ordering to guarantee
/// zero pre-claim `os::SetEvent` calls can race past our `os::WaitForSingleObject(h, 0)` drain.
static OS_SET_INFLIGHT: AtomicU32 = AtomicU32::new(0);

/// Diagnostics counters (only incremented on claim / close, never on hot path).
static USER_EVENTS_CLAIMED: AtomicU32 = AtomicU32::new(0);

#[repr(align(64))]
struct UserEventSlot {
    /// `0` (empty), `h | TAG_CLAIMING`, or `h | TAG_ACTIVE`.
    handle: AtomicUsize,
    /// `0` = unsignaled, `1` = signaled (auto-reset).
    state: AtomicU32,
    /// Number of threads currently parked (or about to park) in `WaitOnAddress`.
    waiters: AtomicU32,
}

impl UserEventSlot {
    const fn new() -> Self {
        Self {
            handle: AtomicUsize::new(0),
            state: AtomicU32::new(0),
            waiters: AtomicU32::new(0),
        }
    }
}

static USER_EVENTS: [UserEventSlot; USER_EVENT_SLOTS] =
    [const { UserEventSlot::new() }; USER_EVENT_SLOTS];

/// Verified exclusive 1:1 title producer-consumer auto-reset event wait sites
/// (never shared with `OVERLAPPED`, `ID3D12Fence::SetEventOnCompletion`, or
/// `WaitForMultipleObjects`; accounts for ~78k kernel syscalls/s at 36 FPS):
/// - `+0x221c3c2`: job worker pool (paired with `SetEvent` at `+0x4da42b6`)
/// - `+0x43c3d5d`: secondary worker pool (paired with `SetEvent` at `+0x43c431d`)
/// - `+0x5030d50`: tertiary worker pool (paired with `SetEvent` at `+0x4896515`)
const EXCLUSIVE_WAIT_PLACES: &[usize] = &[0x221c3c2, 0x43c3d5d, 0x5030d50];

#[inline]
fn is_exclusive_wait_place(place: usize) -> bool {
    EXCLUSIVE_WAIT_PLACES.contains(&place)
}

type WaitOnAddressFn = unsafe extern "system" fn(*const c_void, *const c_void, usize, u32) -> i32;
type WakeByAddressSingleFn = unsafe extern "system" fn(*const c_void);
type WakeByAddressAllFn = unsafe extern "system" fn(*const c_void);

struct SynchFutexApi {
    wait: WaitOnAddressFn,
    wake_single: WakeByAddressSingleFn,
    wake_all: WakeByAddressAllFn,
}

fn futex_api() -> Option<&'static SynchFutexApi> {
    static API: OnceLock<Option<SynchFutexApi>> = OnceLock::new();
    API.get_or_init(|| {
        let wait = crate::host::function("api-ms-win-core-synch-l1-2-0.dll", "WaitOnAddress")?;
        let wake_single =
            crate::host::function("api-ms-win-core-synch-l1-2-0.dll", "WakeByAddressSingle")?;
        let wake_all =
            crate::host::function("api-ms-win-core-synch-l1-2-0.dll", "WakeByAddressAll")?;
        // SAFETY: documented System32 API-set signatures for Windows 8+.
        unsafe {
            Some(SynchFutexApi {
                wait: std::mem::transmute::<usize, WaitOnAddressFn>(wait),
                wake_single: std::mem::transmute::<usize, WakeByAddressSingleFn>(wake_single),
                wake_all: std::mem::transmute::<usize, WakeByAddressAllFn>(wake_all),
            })
        }
    })
    .as_ref()
}

fn user_events_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let disabled = matches!(
            std::env::var("LARP_OPT_USER_EVENTS").ok().as_deref().map(str::trim),
            Some("0" | "off" | "false" | "OFF" | "FALSE")
        );
        if disabled {
            tracing::info!("title waits: user-mode WaitOnAddress events disabled (LARP_OPT_USER_EVENTS=0)");
            return false;
        }
        let ok = futex_api().is_some();
        if ok {
            tracing::info!(
                spin = user_event_spin(),
                "title waits: user-mode WaitOnAddress fast path active for exclusive auto-reset events (LARP_OPT_USER_EVENTS=0 to disable)"
            );
        }
        ok
    })
}

fn user_event_spin() -> u32 {
    static SPIN: OnceLock<u32> = OnceLock::new();
    *SPIN.get_or_init(|| {
        std::env::var("LARP_OPT_USER_EVENT_SPIN")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(64)
            .min(8192)
    })
}

#[inline]
fn slot_index(h: usize) -> usize {
    (h >> 2) & (USER_EVENT_SLOTS - 1)
}

#[inline]
fn slot_for(h: usize) -> &'static UserEventSlot {
    &USER_EVENTS[slot_index(h)]
}

#[inline]
fn valid_event_handle(h: usize) -> bool {
    h != 0 && (h & TAG_MASK) == 0
}

#[inline]
fn set_tracked_auto_reset(h: usize, tracked: bool) {
    if !valid_event_handle(h) {
        return;
    }
    let idx = h >> 2;
    let word = idx >> 6;
    if word >= TRACKED_WORDS {
        return;
    }
    let mask = 1u64 << (idx & 63);
    if tracked {
        AUTO_RESET_EVENTS[word].fetch_or(mask, Ordering::Release);
    } else {
        AUTO_RESET_EVENTS[word].fetch_and(!mask, Ordering::Release);
    }
}

#[inline]
fn is_tracked_auto_reset(h: usize) -> bool {
    if !valid_event_handle(h) {
        return false;
    }
    let idx = h >> 2;
    let word = idx >> 6;
    if word >= TRACKED_WORDS {
        return false;
    }
    (AUTO_RESET_EVENTS[word].load(Ordering::Acquire) & (1u64 << (idx & 63))) != 0
}

#[inline]
fn user_set_event(slot: &UserEventSlot) {
    // SeqCst swap pairs with the waiter's SeqCst fetch_add(waiters) + SeqCst swap(state)
    // so a sleeping waiter can never miss a 0 -> 1 transition.
    if slot.state.swap(1, Ordering::SeqCst) == 0 && slot.waiters.load(Ordering::SeqCst) != 0 {
        if let Some(api) = futex_api() {
            // SAFETY: `&slot.state` is a live static 4-byte aligned address.
            unsafe { (api.wake_single)((&raw const slot.state).cast()) };
        }
    }
}

#[inline]
fn user_wait_event(slot: &UserEventSlot, h: usize, ms: u32) -> u32 {
    // Ultra-fast path: already signaled -> consume with zero syscalls.
    if slot.state.swap(0, Ordering::Acquire) != 0 {
        return WAIT_OBJECT_0;
    }
    if ms == 0 {
        return WAIT_TIMEOUT;
    }

    // Brief user-mode PAUSE spin (zero syscalls) to catch microsecond producer wakes.
    let spin_iters = user_event_spin();
    for _ in 0..spin_iters {
        core::hint::spin_loop();
        if slot.state.load(Ordering::Relaxed) != 0 && slot.state.swap(0, Ordering::Acquire) != 0 {
            return WAIT_OBJECT_0;
        }
    }

    let Some(api) = futex_api() else {
        return WAIT_TIMEOUT;
    };
    let deadline = (ms != u32::MAX).then(|| Instant::now() + Duration::from_millis(u64::from(ms)));

    slot.waiters.fetch_add(1, Ordering::SeqCst);
    let result = loop {
        if slot.state.swap(0, Ordering::SeqCst) != 0 {
            break WAIT_OBJECT_0;
        }
        // Guard against CloseHandle unclaiming the slot while parked.
        if slot.handle.load(Ordering::Acquire) != (h | TAG_ACTIVE) {
            break WAIT_TIMEOUT;
        }
        let wait_ms = match deadline {
            None => u32::MAX,
            Some(dl) => {
                let now = Instant::now();
                if now >= dl {
                    break WAIT_TIMEOUT;
                }
                let rem = dl.duration_since(now).as_millis();
                rem.clamp(1, u128::from(u32::MAX - 1)) as u32
            }
        };
        let expected: u32 = 0;
        // SAFETY: `&slot.state` and `&expected` are valid 4-byte aligned values for this call.
        let ok = unsafe {
            (api.wait)(
                (&raw const slot.state).cast(),
                (&raw const expected).cast(),
                4,
                wait_ms,
            )
        };
        if ok == 0 {
            // SAFETY: thread-local Win32 last-error query.
            let err = unsafe { GetLastError() };
            if err == ERROR_TIMEOUT {
                if slot.state.swap(0, Ordering::Acquire) != 0 {
                    break WAIT_OBJECT_0;
                }
                break WAIT_TIMEOUT;
            }
        }
    };
    slot.waiters.fetch_sub(1, Ordering::Relaxed);
    result
}

enum ClaimResult {
    /// Slot is now `TAG_ACTIVE`, and a pre-claim OS signal was already consumed.
    ConsumedPreClaimSignal,
    /// Slot is now `TAG_ACTIVE`, ready to wait in user mode.
    Active,
    /// Slot occupied by another handle or handle ineligible; use OS wait.
    FallbackOs,
}

#[cold]
fn try_claim_user_event(slot: &UserEventSlot, handle: HANDLE, h: usize) -> ClaimResult {
    if !valid_event_handle(h) || futex_api().is_none() {
        return ClaimResult::FallbackOs;
    }
    match slot.handle.compare_exchange(
        0,
        h | TAG_CLAIMING,
        Ordering::SeqCst,
        Ordering::Acquire,
    ) {
        Ok(_) => {
            // Reset state cleanly before draining OS inflight setters.
            // Note: any SetEvent entering *after* our CAS already routes to `slot.state`,
            // so we must NOT zero `slot.state` after the CAS! `slot.state` is guaranteed 0
            // initially and cleared on CloseHandle before `slot.handle` becomes 0.
            //
            // Drain any pre-CAS cold-path `os::SetEvent` calls (Dekker SeqCst pair).
            while OS_SET_INFLIGHT.load(Ordering::SeqCst) != 0 {
                core::hint::spin_loop();
            }
            // Drain any signal already pending on the kernel event object before claim.
            // SAFETY: valid title event handle, non-blocking poll.
            let had_os_signal = unsafe { os::WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0;
            // Publish `TAG_ACTIVE` so waiters can enter `user_wait_event`.
            slot.handle.store(h | TAG_ACTIVE, Ordering::Release);
            let n = USER_EVENTS_CLAIMED.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 3 || n == 14 || n == 64 || n == 100 {
                tracing::debug!(claimed = n, handle = format_args!("{h:#x}"), "title waits: promoted auto-reset event to user-mode WaitOnAddress");
            }
            if had_os_signal {
                ClaimResult::ConsumedPreClaimSignal
            } else {
                ClaimResult::Active
            }
        }
        Err(cur) => {
            if cur == (h | TAG_ACTIVE) {
                return ClaimResult::Active;
            }
            if cur == (h | TAG_CLAIMING) {
                while slot.handle.load(Ordering::Acquire) == (h | TAG_CLAIMING) {
                    core::hint::spin_loop();
                }
                if slot.handle.load(Ordering::Acquire) == (h | TAG_ACTIVE) {
                    return ClaimResult::Active;
                }
            }
            ClaimResult::FallbackOs
        }
    }
}

fn unclaim_user_event(h: usize) {
    set_tracked_auto_reset(h, false);
    if !valid_event_handle(h) {
        return;
    }
    let slot = slot_for(h);
    let cur = slot.handle.load(Ordering::Acquire);
    if (cur & !TAG_MASK) != h {
        return;
    }
    // Wait out any brief claim transition before clearing.
    while slot.handle.load(Ordering::Acquire) == (h | TAG_CLAIMING) {
        core::hint::spin_loop();
    }
    if slot
        .handle
        .compare_exchange(
            h | TAG_ACTIVE,
            h | TAG_CLOSING,
            Ordering::SeqCst,
            Ordering::Relaxed,
        )
        .is_ok()
    {
        slot.state.store(0, Ordering::Release);
        if slot.waiters.load(Ordering::SeqCst) != 0 {
            if let Some(api) = futex_api() {
                // SAFETY: wake any thread parked during teardown.
                unsafe { (api.wake_all)((&raw const slot.state).cast()) };
            }
        }
        slot.handle.store(0, Ordering::SeqCst);
    }
}

#[inline]
fn set_event_impl(handle: HANDLE) -> i32 {
    let h = handle as usize;
    if valid_event_handle(h) {
        let slot = slot_for(h);
        let tag = slot.handle.load(Ordering::Acquire);
        if is_user_routed(tag, h) {
            user_set_event(slot);
            return 1;
        }
        // Cold path: coordinate with `try_claim_user_event` via `OS_SET_INFLIGHT`.
        OS_SET_INFLIGHT.fetch_add(1, Ordering::SeqCst);
        let tag2 = slot.handle.load(Ordering::SeqCst);
        if is_user_routed(tag2, h) {
            OS_SET_INFLIGHT.fetch_sub(1, Ordering::Release);
            user_set_event(slot);
            return 1;
        }
        // SAFETY: title event handle forwarded unchanged to Win32.
        let res = unsafe { os::SetEvent(handle) };
        OS_SET_INFLIGHT.fetch_sub(1, Ordering::Release);
        return res;
    }
    // SAFETY: forward invalid/unusual handle unchanged to Win32.
    unsafe { os::SetEvent(handle) }
}

// ---------------------------------------------------------------------------
// HLE Exports
// ---------------------------------------------------------------------------

/// `Sleep(ms)`: the return address is the place, and it is on the stack
/// only here, before any frame of ours.
#[unsafe(naked)]
extern "system" fn Sleep(_ms: u32) {
    core::arch::naked_asm!("mov rdx, [rsp]", "jmp {from}", from = sym sleep_from)
}

/// `Sleep(ms)` called from `caller`.
extern "system" fn sleep_from(ms: u32, caller: usize) {
    // An offset past the image's end is a caller above the title, and
    // reads as one.
    let place = runtime::main_image().and_then(|base| caller.checked_sub(base)).unwrap_or(0);
    // SAFETY: plain wait.
    larp_gpu::framewaits::title_sleep(place, ms, || unsafe { os::Sleep(ms) });
}

extern "system" fn CreateEventA(
    attrs: *const SECURITY_ATTRIBUTES,
    manual_reset: i32,
    initial_state: i32,
    name: *const u8,
) -> HANDLE {
    // SAFETY: forwarded directly to Win32.
    let h = unsafe { os::CreateEventA(attrs, manual_reset, initial_state, name) };
    if !h.is_null() {
        set_tracked_auto_reset(h as usize, manual_reset == 0 && name.is_null());
    }
    h
}

extern "system" fn CreateEventW(
    attrs: *const SECURITY_ATTRIBUTES,
    manual_reset: i32,
    initial_state: i32,
    name: *const u16,
) -> HANDLE {
    // SAFETY: forwarded directly to Win32.
    let h = unsafe { os::CreateEventW(attrs, manual_reset, initial_state, name) };
    if !h.is_null() {
        set_tracked_auto_reset(h as usize, manual_reset == 0 && name.is_null());
    }
    h
}

extern "system" fn ResetEvent(handle: HANDLE) -> i32 {
    let h = handle as usize;
    if valid_event_handle(h) {
        let slot = slot_for(h);
        let tag = slot.handle.load(Ordering::Acquire);
        if is_user_routed(tag, h) {
            slot.state.store(0, Ordering::Release);
            return 1;
        }
    }
    // SAFETY: forwarded unchanged to Win32.
    unsafe { os::ResetEvent(handle) }
}

extern "system" fn CloseHandle(handle: HANDLE) -> i32 {
    let h = handle as usize;
    unclaim_user_event(h);
    // SAFETY: forwarded unchanged to Win32.
    unsafe { os_close_handle(handle) }
}

/// `WaitForSingleObject(handle, ms)`: the return address is the place,
/// as for [`Sleep`].
#[unsafe(naked)]
extern "system" fn WaitForSingleObject(_handle: *mut c_void, _ms: u32) -> u32 {
    core::arch::naked_asm!("mov r8, [rsp]", "jmp {from}", from = sym wait_from)
}

/// `WaitForSingleObject(handle, ms)` called from `caller`.
extern "system" fn wait_from(handle: HANDLE, ms: u32, caller: usize) -> u32 {
    let observe = larp_gpu::framewaits::observe_title_waits();
    let path = larp_gpu::overlay::perf::path_profile();

    // Fast path when user-mode auto-reset events are active and no profiling observers are attached.
    let use_ev = user_events_enabled();
    if use_ev && !observe && !path {
        let h = handle as usize;
        if valid_event_handle(h) {
            let slot = slot_for(h);
            let tag = slot.handle.load(Ordering::Acquire);
            if tag == (h | TAG_ACTIVE) {
                return user_wait_event(slot, h, ms);
            }
            if tag == (h | TAG_CLAIMING) {
                while slot.handle.load(Ordering::Acquire) == (h | TAG_CLAIMING) {
                    core::hint::spin_loop();
                }
                if slot.handle.load(Ordering::Acquire) == (h | TAG_ACTIVE) {
                    return user_wait_event(slot, h, ms);
                }
            }
            if ms == u32::MAX && is_tracked_auto_reset(h) {
                let place =
                    runtime::main_image().and_then(|base| caller.checked_sub(base)).unwrap_or(0);
                if is_exclusive_wait_place(place) {
                    match try_claim_user_event(slot, handle, h) {
                        ClaimResult::ConsumedPreClaimSignal => return WAIT_OBJECT_0,
                        ClaimResult::Active => return user_wait_event(slot, h, ms),
                        ClaimResult::FallbackOs => {}
                    }
                }
            }
        }
        // SAFETY: the title's own handle, waited on as it asked.
        return unsafe { os::WaitForSingleObject(handle, ms) };
    }

    let place = runtime::main_image().and_then(|base| caller.checked_sub(base)).unwrap_or(0);
    let began = path.then(Instant::now);
    let h = handle as usize;
    let result = if use_ev {
        let use_user = if valid_event_handle(h) {
            let slot = slot_for(h);
            let tag = slot.handle.load(Ordering::Acquire);
            if tag == (h | TAG_ACTIVE) {
                Some(Ok(slot))
            } else if ms == u32::MAX && is_tracked_auto_reset(h) && is_exclusive_wait_place(place) {
                match try_claim_user_event(slot, handle, h) {
                    ClaimResult::ConsumedPreClaimSignal => Some(Err(WAIT_OBJECT_0)),
                    ClaimResult::Active => Some(Ok(slot)),
                    ClaimResult::FallbackOs => None,
                }
            } else {
                None
            }
        } else {
            None
        };
        match use_user {
            Some(Err(early)) => early,
            Some(Ok(slot)) => larp_gpu::framewaits::title_wait(place, ms, |wait_ms| {
                user_wait_event(slot, h, wait_ms)
            }),
            None => larp_gpu::framewaits::title_wait(place, ms, |wait_ms| {
                // SAFETY: the title's own handle, waited on as it asked.
                unsafe { os::WaitForSingleObject(handle, wait_ms) }
            }),
        }
    } else {
        larp_gpu::framewaits::title_wait(place, ms, |wait_ms| {
            // SAFETY: the title's own handle, waited on as it asked.
            unsafe { os::WaitForSingleObject(handle, wait_ms) }
        })
    };
    if let Some(began) = began && matches!(result, 0 | 0x102) {
        record(handle, place, 0, 1, began.elapsed().as_micros() as u64, result == 0x102);
    }
    result
}

extern "system" fn WaitForSingleObjectEx(handle: HANDLE, ms: u32, alertable: i32) -> u32 {
    if alertable == 0 && user_events_enabled() {
        let h = handle as usize;
        if valid_event_handle(h) {
            let slot = slot_for(h);
            if slot.handle.load(Ordering::Acquire) == (h | TAG_ACTIVE) {
                return user_wait_event(slot, h, ms);
            }
        }
    }
    // SAFETY: forwarded unchanged to Win32.
    unsafe { os::WaitForSingleObjectEx(handle, ms, alertable) }
}

fn record(handle: HANDLE, at: usize, kind: u8, units: u64, us: u64, timeout: bool) {
    // SAFETY: these APIs only touch the calling thread's state.
    unsafe {
        let error = GetLastError();
        larp_gpu::framewaits::dependencies::endpoint(
            os::GetCurrentThreadId(),
            at,
            handle as usize,
            kind,
            units,
            us,
            timeout,
        );
        SetLastError(error);
    }
}

#[unsafe(naked)]
extern "system" fn ReleaseSemaphore(_handle: HANDLE, _count: i32, _prev: *mut i32) -> i32 {
    core::arch::naked_asm!("mov r9, [rsp]", "jmp {from}", from = sym release_from)
}

extern "system" fn release_from(handle: HANDLE, count: i32, prev: *mut i32, caller: usize) -> i32 {
    // SAFETY: forward the original arguments, including optional previous count.
    let result = unsafe { os::ReleaseSemaphore(handle, count, prev) };
    if result != 0 {
        let place = runtime::main_image().and_then(|b| caller.checked_sub(b)).unwrap_or(0);
        record(handle, place, 1, count as u64, 0, false);
    }
    result
}

/// Fast-path `SetEvent` when `LARP_OPT_USER_EVENTS` is active and path profiling is off.
extern "system" fn SetEventFast(handle: HANDLE) -> i32 {
    set_event_impl(handle)
}

#[unsafe(naked)]
extern "system" fn SetEvent(_handle: HANDLE) -> i32 {
    core::arch::naked_asm!("mov rdx, [rsp]", "jmp {from}", from = sym event_from)
}

extern "system" fn event_from(handle: HANDLE, caller: usize) -> i32 {
    let result = if user_events_enabled() {
        set_event_impl(handle)
    } else {
        // SAFETY: the title's own event, signalled exactly once.
        unsafe { os::SetEvent(handle) }
    };
    if result != 0 {
        let place = runtime::main_image().and_then(|b| caller.checked_sub(b)).unwrap_or(0);
        record(handle, place, 2, 1, 0, false);
    }
    result
}

pub(crate) fn module() -> HleModule {
    let user_ev = user_events_enabled();
    let observe = larp_gpu::framewaits::observe_title_waits();
    let path = larp_gpu::overlay::perf::path_profile();

    // Choose the unmodified Windows wait at import resolution only when both
    // observers and user-mode event fast paths are disabled.
    let wait = if user_ev || observe || path {
        hle_export!(WaitForSingleObject)
    } else {
        crate::HleExport {
            name: "WaitForSingleObject",
            address: os::WaitForSingleObject as *const () as usize,
        }
    };
    let mut exports = vec![hle_export!(Sleep), wait];
    if user_ev {
        exports.extend([
            hle_export!(CreateEventA),
            hle_export!(CreateEventW),
            hle_export!(CloseHandle),
            hle_export!(ResetEvent),
            hle_export!(WaitForSingleObjectEx),
        ]);
        if path {
            exports.push(hle_export!(SetEvent));
        } else {
            exports.push(crate::HleExport {
                name: "SetEvent",
                address: SetEventFast as *const () as usize,
            });
        }
    } else if path {
        exports.push(hle_export!(SetEvent));
    }
    if path {
        exports.push(hle_export!(ReleaseSemaphore));
    }
    HleModule {
        name: "waits",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-synch-*",
            "api-ms-win-core-handle-*",
        ],
        exports,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observed_signal_preserves_count_and_auto_reset() {
        // SAFETY: local handles, nonblocking probes and a writable previous count.
        unsafe {
            let sem = os::CreateSemaphoreW(std::ptr::null(), 0, 2, std::ptr::null());
            assert!(!sem.is_null());
            let mut previous = -1;
            assert_ne!(ReleaseSemaphore(sem, 2, &mut previous), 0);
            assert_eq!(previous, 0);
            assert_eq!(ReleaseSemaphore(sem, 1, std::ptr::null_mut()), 0);
            assert_eq!(WaitForSingleObject(sem, 0), 0);
            assert_eq!(WaitForSingleObject(sem, 0), 0);
            assert_eq!(WaitForSingleObject(sem, 0), 0x102);
            os_close_handle(sem);
            let event = os::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
            assert!(!event.is_null());
            assert_ne!(SetEvent(event), 0);
            assert_eq!(WaitForSingleObject(event, 0), 0);
            assert_eq!(WaitForSingleObject(event, 0), 0x102);
            os_close_handle(event);
        }
    }

    #[test]
    fn user_event_claim_set_wait_reset_close_and_reuse() {
        let ev = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        assert!(!ev.is_null());
        let h = ev as usize;
        assert!(is_tracked_auto_reset(h));

        // Pre-claim OS signal must be consumed cleanly during claim.
        assert_ne!(SetEventFast(ev), 0);
        let slot = slot_for(h);
        assert!(matches!(
            try_claim_user_event(slot, ev, h),
            ClaimResult::ConsumedPreClaimSignal
        ));
        assert_eq!(slot.handle.load(Ordering::Acquire), h | TAG_ACTIVE);

        // Auto-reset semantics: single SetEvent yields one WAIT_OBJECT_0, then WAIT_TIMEOUT.
        assert_eq!(user_wait_event(slot, h, 0), WAIT_TIMEOUT);
        assert_ne!(SetEventFast(ev), 0);
        assert_ne!(SetEventFast(ev), 0); // coalesces to 1
        assert_eq!(user_wait_event(slot, h, 0), WAIT_OBJECT_0);
        assert_eq!(user_wait_event(slot, h, 0), WAIT_TIMEOUT);

        // ResetEvent clears signaled state.
        assert_ne!(SetEventFast(ev), 0);
        assert_ne!(ResetEvent(ev), 0);
        assert_eq!(user_wait_event(slot, h, 0), WAIT_TIMEOUT);

        // Finite timeout returns WAIT_TIMEOUT promptly.
        let t0 = Instant::now();
        assert_eq!(user_wait_event(slot, h, 5), WAIT_TIMEOUT);
        assert!(t0.elapsed() < Duration::from_secs(1));

        // CloseHandle clears tracking and frees slot.
        assert_ne!(CloseHandle(ev), 0);
        assert!(!is_tracked_auto_reset(h));
        assert_eq!(slot.handle.load(Ordering::Acquire), 0);
    }

    #[test]
    fn manual_reset_event_is_never_tracked_as_auto_reset() {
        let ev = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        assert!(!ev.is_null());
        assert!(!is_tracked_auto_reset(ev as usize));
        assert_ne!(CloseHandle(ev), 0);
    }

    #[test]
    fn user_event_stress_ping_pong_zero_lost_wakeups() {
        use std::sync::Arc;

        let ev_a = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        let ev_b = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        assert!(!ev_a.is_null() && !ev_b.is_null());
        let ha = ev_a as usize;
        let hb = ev_b as usize;
        assert!(matches!(
            try_claim_user_event(slot_for(ha), ev_a, ha),
            ClaimResult::Active
        ));
        assert!(matches!(
            try_claim_user_event(slot_for(hb), ev_b, hb),
            ClaimResult::Active
        ));

        const ROUNDS: u32 = 20_000;
        let counter = Arc::new(AtomicU32::new(0));
        let c2 = Arc::clone(&counter);

        let worker = std::thread::spawn(move || {
            let slot_a = slot_for(ha);
            let ev_b_h = hb as HANDLE;
            for _ in 0..ROUNDS {
                assert_eq!(user_wait_event(slot_a, ha, 5_000), WAIT_OBJECT_0);
                c2.fetch_add(1, Ordering::Relaxed);
                assert_ne!(SetEventFast(ev_b_h), 0);
            }
        });

        let slot_b = slot_for(hb);
        for _ in 0..ROUNDS {
            assert_ne!(SetEventFast(ev_a), 0);
            assert_eq!(user_wait_event(slot_b, hb, 5_000), WAIT_OBJECT_0);
        }

        worker.join().unwrap();
        assert_eq!(counter.load(Ordering::Relaxed), ROUNDS);
        assert_ne!(CloseHandle(ev_a), 0);
        assert_ne!(CloseHandle(ev_b), 0);
    }
}
