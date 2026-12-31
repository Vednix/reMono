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
    const MI_OPTION_ALLOW_LARGE_OS_PAGES: i32 = 6;
    const GOES_BACK_AFTER: i32 = 15;
    const ONLY_WHEN_USED: i32 = 40;
    const LOW_RAM_LIMIT: u64 = 20 << 30;
    let large_pages = remono_pc::system::enable_large_pages_for_allocator();
    let total_ram = remono_pc::system::total_physical_ram_bytes();
    let low_ram = total_ram != 0 && total_ram <= LOW_RAM_LIMIT;
    // SAFETY: mimalloc v3 options set before any allocation.
    unsafe {
        if large_pages {
            mi_option_set_default(MI_OPTION_ALLOW_LARGE_OS_PAGES, 1);
            mi_option_set_default(GOES_BACK_AFTER, 2000);
        } else {
            mi_option_set_default(GOES_BACK_AFTER, if low_ram { 10 } else { 200 });
            mi_option_set_default(ONLY_WHEN_USED, 1);
        }
    }
    remono_pc::start::begin()
}
