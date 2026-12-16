//! Opt-in experiment: try one fully committed, aligned XMem pool. Never
//! promote placeholders, demand commitments or partial reservations.
use std::ffi::c_void;
use std::sync::{OnceLock, atomic::{AtomicBool, Ordering}};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, SetLastError},
    Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY},
    System::{Memory::{GetLargePageMinimum, MEM_COMMIT, MEM_EXTENDED_PARAMETER, MEM_LARGE_PAGES,
        MEM_RESERVE, PAGE_READWRITE, VirtualAlloc2}, Threading::{GetCurrentProcess, OpenProcessToken}},
};

pub(super) fn requested() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_LARGE_PAGES").as_deref() == Ok("1"))
}

pub(super) fn allocate(size: usize, parameter: &mut MEM_EXTENDED_PARAMETER) -> *mut c_void {
    static TRIED: AtomicBool = AtomicBool::new(false);
    // SAFETY: system query without arguments.
    let page = unsafe { GetLargePageMinimum() };
    if page == 0 || !size.is_multiple_of(page) || size > 8192 * super::MIB || TRIED.swap(true, Ordering::Relaxed) {
        return std::ptr::null_mut();
    }
    // SAFETY: only our process token; a single privilege fits both buffers.
    // The address bounds and any stricter alignment are the caller's.
    unsafe {
        let process = GetCurrentProcess();
        let mut token = std::ptr::null_mut();
        let mut change: TOKEN_PRIVILEGES = std::mem::zeroed();
        let mut old: TOKEN_PRIVILEGES = std::mem::zeroed();
        let mut bytes = 0;
        change.PrivilegeCount = 1;
        change.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(std::ptr::null(), windows_sys::w!("SeLockMemoryPrivilege"), &mut change.Privileges[0].Luid) == 0
            || OpenProcessToken(process, TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
            tracing::warn!(size, error = GetLastError(), "XMem large pages: token unavailable, using ordinary pages");
            return std::ptr::null_mut();
        }
        SetLastError(0);
        let ok = AdjustTokenPrivileges(token, 0, &change, size_of::<TOKEN_PRIVILEGES>() as u32, &mut old, &mut bytes);
        let error = GetLastError();
        if ok == 0 || error != 0 {
            CloseHandle(token);
            tracing::warn!(size, error, "XMem large pages: SeLockMemoryPrivilege unavailable, using ordinary pages");
            return std::ptr::null_mut();
        }
        let at = VirtualAlloc2(process, std::ptr::null_mut(), size, MEM_RESERVE | MEM_COMMIT | MEM_LARGE_PAGES,
            PAGE_READWRITE, parameter, 1);
        let error = GetLastError();
        if old.PrivilegeCount != 0 && AdjustTokenPrivileges(token, 0, &old, 0, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
            tracing::warn!("XMem large pages: could not restore token state");
        }
        CloseHandle(token);
        if at.is_null() {
            tracing::warn!(size, error, "XMem large pages: allocation failed, using ordinary pages");
        } else {
            tracing::info!(size, page, "XMem large pages: allocated");
        }
        at
    }
}
