//! 2 MiB hardware large pages for fully committed, aligned pure-CPU XMem pools
//! and process allocator (`LARP_LARGE_PAGES`: `auto` default on >=24 GiB RAM
//! when `SeLockMemoryPrivilege` is granted, `1` force-try, `0` off).
//! Never promotes placeholders, demand commitments or partial reservations.
use std::ffi::c_void;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, SetLastError},
    Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    },
    System::{
        Memory::{
            GetLargePageMinimum, MEM_COMMIT, MEM_EXTENDED_PARAMETER, MEM_LARGE_PAGES, MEM_RESERVE,
            PAGE_READWRITE, VirtualAlloc2,
        },
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

/// Total cap across all promoted pure-CPU XMem pools (covers all 3 retail pools = ~2.28 GiB).
const MAX_TOTAL_LARGE_BYTES: usize = 4096 * super::MIB;
/// Minimum host physical RAM required for `LARP_LARGE_PAGES=auto`.
const AUTO_MIN_RAM_BYTES: u64 = 24 * 1024 * 1024 * 1024;

static LARGE_BYTES_USED: AtomicUsize = AtomicUsize::new(0);
static LARGE_FAILED: AtomicBool = AtomicBool::new(false);
static PRIVILEGE_ENABLED: OnceLock<bool> = OnceLock::new();

fn total_physical_ram() -> u64 {
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `dwLength` initialized to struct size.
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
        mem.ullTotalPhys
    } else {
        0
    }
}

pub(super) fn requested() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| match std::env::var("LARP_LARGE_PAGES").ok().as_deref().map(str::trim) {
        Some("0" | "off" | "false" | "no" | "OFF" | "FALSE" | "NO") => false,
        Some("1" | "on" | "true" | "yes" | "ON" | "TRUE" | "YES") => true,
        _ => total_physical_ram() >= AUTO_MIN_RAM_BYTES,
    })
}

/// Enables `SeLockMemoryPrivilege` on the process token once if available.
/// Returns `true` only when Windows confirms the privilege is active.
pub fn enable_process_privilege() -> bool {
    *PRIVILEGE_ENABLED.get_or_init(|| {
        // SAFETY: queries and adjusts only our own process token.
        unsafe {
            let process = GetCurrentProcess();
            let mut token = std::ptr::null_mut();
            let mut change: TOKEN_PRIVILEGES = std::mem::zeroed();
            change.PrivilegeCount = 1;
            change.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            if LookupPrivilegeValueW(
                std::ptr::null(),
                windows_sys::w!("SeLockMemoryPrivilege"),
                &mut change.Privileges[0].Luid,
            ) == 0
                || OpenProcessToken(process, TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0
            {
                return false;
            }
            SetLastError(0);
            let ok = AdjustTokenPrivileges(
                token,
                0,
                &change,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let error = GetLastError();
            CloseHandle(token);
            ok != 0 && error == 0
        }
    })
}

/// Called early in `main::tune_allocator()` so `mimalloc` can opt into 2 MiB OS
/// pages when `LARP_LARGE_PAGES` is active and `SeLockMemoryPrivilege` is granted.
pub fn enable_for_allocator() -> bool {
    requested() && enable_process_privilege()
}

pub(super) fn allocate(size: usize, parameter: &mut MEM_EXTENDED_PARAMETER) -> *mut c_void {
    if LARGE_FAILED.load(Ordering::Relaxed) {
        return std::ptr::null_mut();
    }
    // SAFETY: system query without arguments.
    let page = unsafe { GetLargePageMinimum() };
    let Some(alloc_size) = (page != 0)
        .then(|| size.checked_next_multiple_of(page))
        .flatten()
    else {
        return std::ptr::null_mut();
    };
    if alloc_size == 0 || alloc_size > MAX_TOTAL_LARGE_BYTES {
        return std::ptr::null_mut();
    }
    let prev = LARGE_BYTES_USED.load(Ordering::Relaxed);
    if prev.saturating_add(alloc_size) > MAX_TOTAL_LARGE_BYTES {
        return std::ptr::null_mut();
    }
    if !enable_process_privilege() {
        LARGE_FAILED.store(true, Ordering::Relaxed);
        tracing::debug!(
            size,
            "XMem large pages: SeLockMemoryPrivilege unavailable, using ordinary pages"
        );
        return std::ptr::null_mut();
    }
    // SAFETY: privilege is active on our process token; address bounds come from caller.
    let at = unsafe {
        VirtualAlloc2(
            GetCurrentProcess(),
            std::ptr::null_mut(),
            alloc_size,
            MEM_RESERVE | MEM_COMMIT | MEM_LARGE_PAGES,
            PAGE_READWRITE,
            parameter,
            1,
        )
    };
    if at.is_null() {
        let error = unsafe { GetLastError() };
        LARGE_FAILED.store(true, Ordering::Relaxed);
        tracing::warn!(
            size,
            alloc_size,
            error,
            "XMem large pages: allocation failed, falling back to ordinary pages"
        );
    } else {
        let total = LARGE_BYTES_USED.fetch_add(alloc_size, Ordering::Relaxed) + alloc_size;
        tracing::info!(
            req_mib = size >> 20,
            alloc_mib = alloc_size >> 20,
            total_mib = total >> 20,
            page,
            "XMem large pages: allocated 2 MiB pool"
        );
    }
    at
}
