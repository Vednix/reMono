//! Recovers two fatal `int3` breakpoints inside the title image
//! (`b99f876b74d4a77f`) where normal execution can safely continue:
//! 1. Boot race where a worker queries a frame pool before initialization has
//!    written its state word (`+0x31f50`) -> waits for the word and resumes at
//!    `+0x31ef4`.
//! 2. Frame-stall watchdog breakpoint (`+0x2279daa`) on low-VRAM stalls ->
//!    steps over the 1-byte `int3` just as a debugger would.
//!
//! Opt-out: `LARP_TITLE_STOP_GUARDS=0`.

use windows_sys::Win32::Foundation::EXCEPTION_BREAKPOINT;
use windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS;

use crate::crash::{module_of, read_memory};
use crate::script_null::guards_enabled;

const IMAGE: &str = "larp-image-b99f876b74d4a77f";
const STALL_BREAK: (usize, [u8; 2]) = (0x227_9daa, [0xcc, 0xeb]);
const POOL_BREAK: (usize, [u8; 5]) = (0x31f50, [0xcc, 0x48, 0x89, 0xe9, 0xe8]);
const POOL_STATE_READ: (usize, [u8; 11]) = (0x31ee0, [0x48, 0x8d, 0x05, 0x59, 0xc4, 0x77, 0x07, 0x4e, 0x8b, 0x34, 0xe0]);
const POOL_GOES_ON: usize = 0x31ef4;
const POOL_STATES: usize = 0x77a_e340;
const POOL_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// # Safety
/// `info` is the exception pointers passed to the VEH handler with non-null record and context.
pub(crate) unsafe fn recover(info: *mut EXCEPTION_POINTERS) -> bool {
    if !guards_enabled() {
        return false;
    }
    // SAFETY: caller upholds non-null exception pointers.
    unsafe { pool_not_set_up_yet(info) || stall_break(info) }
}

unsafe fn stall_break(info: *mut EXCEPTION_POINTERS) -> bool {
    // SAFETY: valid exception pointers from Windows VEH.
    let (record, context) = unsafe { (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord) };
    if record.ExceptionCode != EXCEPTION_BREAKPOINT
        || !is_stall_break(record.ExceptionAddress as usize, module_of, read_memory)
    {
        return false;
    }
    static TOLD: std::sync::Once = std::sync::Once::new();
    TOLD.call_once(|| tracing::warn!("title frame-stall watchdog breakpoint (int3) stepped over cleanly"));
    context.Rip = record.ExceptionAddress as u64 + 1;
    true
}

fn is_stall_break(
    at: usize,
    site: impl FnOnce(usize) -> Option<String>,
    read: impl Fn(u64, &mut [u8]) -> bool,
) -> bool {
    let mut code = [0u8; 2];
    at & 0xffff == STALL_BREAK.0 & 0xffff
        && read(at as u64, &mut code)
        && code == STALL_BREAK.1
        && site(at).is_some_and(|s| s.starts_with(IMAGE) && s.ends_with("+0x2279daa"))
}

unsafe fn pool_not_set_up_yet(info: *mut EXCEPTION_POINTERS) -> bool {
    // SAFETY: valid exception pointers from Windows VEH.
    let (record, context) = unsafe { (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord) };
    if record.ExceptionCode != EXCEPTION_BREAKPOINT {
        return false;
    }
    let at = record.ExceptionAddress as usize;
    let started = std::time::Instant::now();
    let site = || module_of(at);
    match pool_goes_on(at, context.R12, context.R14, site, read_memory, POOL_WAIT) {
        PoolBreak::Other => false,
        PoolBreak::NeverSetUp => {
            tracing::warn!(pool = context.R12, "title frame pool remained uninitialized past wait; keeping stop");
            false
        }
        PoolBreak::GoesOn { state, at } => {
            static TOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if TOLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
                tracing::warn!(
                    pool = context.R12,
                    waited_ms = started.elapsed().as_millis() as u64,
                    "title queried frame pool before init wrote it: waited for init and resumed"
                );
            }
            (context.R14, context.Rip) = (state, at);
            true
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum PoolBreak {
    Other,
    NeverSetUp,
    GoesOn { state: u64, at: u64 },
}

fn pool_goes_on(
    at: usize,
    r12: u64,
    r14: u64,
    site: impl FnOnce() -> Option<String>,
    read: impl Fn(u64, &mut [u8]) -> bool,
    most: std::time::Duration,
) -> PoolBreak {
    if r14 != 0 || r12 >= 6 {
        return PoolBreak::Other;
    }
    let Some(site) = site() else { return PoolBreak::Other };
    if !site.starts_with(IMAGE) || !site.ends_with("+0x31f50") {
        return PoolBreak::Other;
    }
    let base = at - POOL_BREAK.0;
    let (mut here, mut code) = ([0u8; 5], [0u8; 11]);
    if !read(at as u64, &mut here)
        || here != POOL_BREAK.1
        || !read((base + POOL_STATE_READ.0) as u64, &mut code)
        || code != POOL_STATE_READ.1
    {
        return PoolBreak::Other;
    }
    let word = (base + POOL_STATES + r12 as usize * 8) as u64;
    let state = || {
        let mut bytes = [0u8; 8];
        read(word, &mut bytes).then(|| u64::from_le_bytes(bytes))
    };
    match pool_written(state, most) {
        Some(state) => PoolBreak::GoesOn { state, at: (base + POOL_GOES_ON) as u64 },
        None => PoolBreak::NeverSetUp,
    }
}

fn pool_written(state: impl Fn() -> Option<u64>, most: std::time::Duration) -> Option<u64> {
    let started = std::time::Instant::now();
    loop {
        match state()? {
            0 if started.elapsed() < most => std::thread::sleep(std::time::Duration::from_millis(1)),
            0 => return None,
            now => return Some(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stall_break_matches_only_expected_image_and_bytes() {
        let at = 0x7ff8_0000_0000usize + 0x227_9daa;
        let holds = |code: [u8; 2]| move |_: u64, to: &mut [u8]| { to.copy_from_slice(&code); true };
        let here = |_: usize| Some("larp-image-b99f876b74d4a77f.dll+0x2279daa".to_owned());
        assert!(is_stall_break(at, here, holds([0xcc, 0xeb])));
        assert!(!is_stall_break(at, here, holds([0xcc, 0xe8])));
        assert!(!is_stall_break(at + 1, here, holds([0xcc, 0xeb])));
        assert!(!is_stall_break(at, |_| Some("larp-image-0000000000000000.dll+0x2279daa".to_owned()), holds([0xcc, 0xeb])));
    }

    #[test]
    fn pool_break_waits_for_uninitialized_word_only() {
        let base = 0x7ff8_0000_0000usize;
        let at = base + POOL_BREAK.0;
        let here = || Some("larp-image-b99f876b74d4a77f.dll+0x31f50".to_owned());
        let size = 0x0040_0000_0000_0000u64;
        let short = std::time::Duration::from_millis(5);
        let reader = |word: u64| {
            move |addr: u64, buf: &mut [u8]| {
                let addr = addr as usize;
                let from: &[u8] = if addr == base + POOL_BREAK.0 {
                    &POOL_BREAK.1
                } else if addr == base + POOL_STATE_READ.0 {
                    &POOL_STATE_READ.1
                } else if addr == base + POOL_STATES + 8 {
                    &word.to_le_bytes()
                } else {
                    return false;
                };
                buf.copy_from_slice(&from[..buf.len()]);
                true
            }
        };
        assert_eq!(
            pool_goes_on(at, 1, 0, here, reader(size), short),
            PoolBreak::GoesOn { state: size, at: (base + POOL_GOES_ON) as u64 }
        );
        assert_eq!(pool_goes_on(at, 1, 0, here, reader(0), short), PoolBreak::NeverSetUp);
        assert_eq!(pool_goes_on(at, 1, size, here, reader(size), short), PoolBreak::Other);
        assert_eq!(pool_goes_on(at, 6, 0, here, reader(size), short), PoolBreak::Other);
    }
}
