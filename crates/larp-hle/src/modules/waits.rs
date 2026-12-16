//! The title's `Sleep`, passed to the host with the call's place in the
//! title noted for the frame's waits (`larp_gpu::framewaits`): its
//! polls sleep where its render thread ends a frame and where one of its
//! pools has run out, and only the place tells those apart.
#![allow(non_snake_case)]

use crate::{HleModule, hle_export, runtime};
use windows_sys::Win32::Foundation::{GetLastError, SetLastError, HANDLE};
use windows_sys::Win32::System::Threading as os;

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
    larp_gpu::framewaits::title_sleep(place, ms, || unsafe { windows_sys::Win32::System::Threading::Sleep(ms) });
}

/// `WaitForSingleObject(handle, ms)`: the return address is the place,
/// as for [`Sleep`].
#[unsafe(naked)]
extern "system" fn WaitForSingleObject(_handle: *mut core::ffi::c_void, _ms: u32) -> u32 {
    core::arch::naked_asm!("mov r8, [rsp]", "jmp {from}", from = sym wait_from)
}

/// `WaitForSingleObject(handle, ms)` called from `caller`.
extern "system" fn wait_from(handle: *mut core::ffi::c_void, ms: u32, caller: usize) -> u32 {
    let place = runtime::main_image().and_then(|base| caller.checked_sub(base)).unwrap_or(0);
    let path = larp_gpu::overlay::perf::path_profile();
    let began = path.then(std::time::Instant::now);
    let result = larp_gpu::framewaits::title_wait(place, ms, |ms| {
        // SAFETY: the title's own handle, waited on as it asked.
        unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(handle, ms) }
    });
    if let Some(began) = began && matches!(result, 0 | 0x102) {
        record(handle, place, 0, 1, began.elapsed().as_micros() as u64, result == 0x102);
    }
    result
}

fn record(handle: HANDLE, at: usize, kind: u8, units: u64, us: u64, timeout: bool) {
    // SAFETY: these APIs only touch the calling thread's state.
    unsafe {
        let error = GetLastError();
        larp_gpu::framewaits::dependencies::endpoint(os::GetCurrentThreadId(), at, handle as usize, kind, units, us, timeout);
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

#[unsafe(naked)]
extern "system" fn SetEvent(_handle: HANDLE) -> i32 {
    core::arch::naked_asm!("mov rdx, [rsp]", "jmp {from}", from = sym event_from)
}

extern "system" fn event_from(handle: HANDLE, caller: usize) -> i32 {
    // SAFETY: the title's own event, signalled exactly once.
    let result = unsafe { os::SetEvent(handle) };
    if result != 0 {
        let place = runtime::main_image().and_then(|b| caller.checked_sub(b)).unwrap_or(0);
        record(handle, place, 2, 1, 0, false);
    }
    result
}

pub(crate) fn module() -> HleModule {
    // Choose the unmodified Windows wait at import resolution when there
    // are no observers. Frequent worker wakeups then pay no per-call HLE tax.
    let wait = if larp_gpu::framewaits::observe_title_waits() {
        hle_export!(WaitForSingleObject)
    } else {
        crate::HleExport { name: "WaitForSingleObject", address: os::WaitForSingleObject as *const () as usize }
    };
    let mut exports = vec![hle_export!(Sleep), wait];
    if larp_gpu::overlay::perf::path_profile() {
        exports.extend([hle_export!(ReleaseSemaphore), hle_export!(SetEvent)]);
    }
    HleModule {
        name: "waits",
        dlls: &["kernel32.dll", "kernelbase.dll", "api-ms-win-core-synch-*"],
        exports,
    }
}

#[cfg(test)]
#[test]
fn observed_signal_preserves_count_and_auto_reset() {
    use windows_sys::Win32::Foundation::CloseHandle;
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
        CloseHandle(sem);
        let event = os::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        assert!(!event.is_null());
        assert_ne!(SetEvent(event), 0);
        assert_eq!(WaitForSingleObject(event, 0), 0);
        assert_eq!(WaitForSingleObject(event, 0), 0x102);
        CloseHandle(event);
    }
}
