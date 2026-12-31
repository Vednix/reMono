//! The library the game's PC program begins in (`remono_pc::system::program`):
//! Windows starts the locally-converted PC program, whose `.pctext` entry jumps
//! directly to [`remono_start`].

/// Embedded build marker for release verification (`REMONO-BUILD-ID:<id>;`).
#[unsafe(no_mangle)]
#[used]
pub static REMONO_BUILD_ID_MARKER: &str = concat!("REMONO-BUILD-ID:", env!("REMONO_EFFECTIVE_BUILD_ID"), ";\0");

/// Memory for our own code: every thread takes it from a store of its own, so
/// recording, file I/O and pipeline threads never contend on a global heap lock.
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

unsafe extern "C" {
    fn mi_option_set_default(option: i32, value: std::ffi::c_long);
}

/// The program's beginning: sets up our runtime on the main thread, then jumps
/// directly to the game's own entry point with Windows' original stack.
///
/// # Safety
/// Only the locally-converted PC program's entry instruction may jump here.
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "system" fn remono_start() {
    core::arch::naked_asm!("sub rsp, 40", "call {begin}", "add rsp, 40", "jmp rax", begin = sym begin)
}

extern "system" fn begin() -> usize {
    std::hint::black_box(REMONO_BUILD_ID_MARKER);
    const GOES_BACK_AFTER: i32 = 15;
    const ONLY_WHEN_USED: i32 = 40;
    // SAFETY: mimalloc v3 options set before any allocation.
    unsafe {
        mi_option_set_default(GOES_BACK_AFTER, 200);
        mi_option_set_default(ONLY_WHEN_USED, 1);
    }
    remono_pc::start::begin()
}
