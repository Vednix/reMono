//! Underwater glass transparency fix (`LARP_WATER_GLASS`, default ON).
//!
//! When the camera is submerged, the title renders glass a second time after
//! the water surface over a scene copy, then inadvertently binds a black
//! fallback texture because the pass test at `title+0x205046` ignores the
//! post-water pass flag in `edi`. Replacing the 8-byte test preserves register
//! clobbers (`eax` + flags) while keeping the scene copy visible through glass
//! drawn after water.

const RETAIL_1021: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const SWITCH: &str = "LARP_WATER_GLASS";

const TEST_RVA: usize = 0x0020_5046;
/// `mov eax, esi; or eax, 0x20; cmp eax, 0x2b`
const ORIG_TEST: [u8; 8] = [0x89, 0xF0, 0x83, 0xC8, 0x20, 0x83, 0xF8, 0x2B];
/// `lea eax, [rsi - 0x0b]; and al, 0xdf; or al, dil`
const FIXED_TEST: [u8; 8] = [0x8D, 0x46, 0xF5, 0x24, 0xDF, 0x40, 0x08, 0xF8];

const CONTEXT_CHECKS: [(usize, &[u8]); 3] = [
    (0x0020_4CC0, &[0x89, 0xD6]),
    (0x0020_4CD8, &[0x44, 0x89, 0xCF, 0x44, 0x89, 0xC5]),
    (0x0020_504E, &[0x0F, 0x84, 0xEA, 0x02, 0x00, 0x00, 0x89, 0xE9, 0x89, 0xFA, 0x41, 0x89, 0xD8]),
];

fn enabled(value: Option<&str>) -> bool {
    !matches!(
        value.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

unsafe fn apply_patch(base: usize) -> Result<(), String> {
    for (rva, expected) in CONTEXT_CHECKS {
        // SAFETY: mapped title code in the verified image before title threads start.
        let got = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, expected.len()) };
        if got != expected {
            return Err(format!("context mismatch at title+{rva:#x}"));
        }
    }
    // SAFETY: same-length instruction replacement verified byte-for-byte.
    unsafe { larp_loader::patch(base + TEST_RVA, &ORIG_TEST, &FIXED_TEST) }.map_err(|e| e.to_string())
}

/// Applies the underwater glass transparency patch on the verified retail build.
pub fn install(blake3_hex: &str, base: usize) {
    if !enabled(std::env::var(SWITCH).ok().as_deref()) {
        tracing::info!("water glass: disabled ({SWITCH}=0)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(RETAIL_1021) {
        return;
    }
    // SAFETY: mapped image before title execution begins.
    match unsafe { apply_patch(base) } {
        Ok(()) => tracing::info!(
            rva = format_args!("{TEST_RVA:#x}"),
            "water glass: underwater glass scene pass preserved ({SWITCH}=1)"
        ),
        Err(why) => tracing::warn!("water glass: skipped ({why})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_defaults_on() {
        assert!(enabled(None));
        assert!(enabled(Some("1")));
        assert!(!enabled(Some("0")));
        assert!(!enabled(Some("off")));
    }

    #[cfg(windows)]
    #[test]
    fn fixed_sequence_preserves_opaque_and_skips_black_after_water() {
        const MEM_COMMIT: u32 = 0x1000;
        const MEM_RESERVE: u32 = 0x2000;
        const MEM_RELEASE: u32 = 0x8000;
        const PAGE_EXECUTE_READWRITE: u32 = 0x40;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn VirtualAlloc(
                addr: *const core::ffi::c_void,
                size: usize,
                alloc_type: u32,
                protect: u32,
            ) -> *mut core::ffi::c_void;
            fn VirtualFree(addr: *mut core::ffi::c_void, size: usize, free_type: u32) -> i32;
        }
        let eval = |seq: &[u8; 8], pass: u32, post_water: bool| -> bool {
            let mut code = vec![0x56, 0x57, 0x89, 0xCE, 0x89, 0xD7];
            code.extend_from_slice(seq);
            code.extend_from_slice(&[0x0F, 0x94, 0xC0, 0x0F, 0xB6, 0xC0, 0x5F, 0x5E, 0xC3]);
            unsafe {
                let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
                assert!(!page.is_null());
                std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast::<u8>(), code.len());
                let f: extern "system" fn(u32, u32) -> u32 = std::mem::transmute(page);
                let out = f(pass, 0x5A5A_5A00 | u32::from(post_water));
                VirtualFree(page, 0, MEM_RELEASE);
                out != 0
            }
        };
        for (pass, is_glass) in [(0x0C, false), (0x0E, false), (0x0B, true), (0x2B, true)] {
            assert_eq!(eval(&ORIG_TEST, pass, false), is_glass);
            assert_eq!(eval(&ORIG_TEST, pass, true), is_glass);
            assert_eq!(eval(&FIXED_TEST, pass, false), is_glass);
            assert!(!eval(&FIXED_TEST, pass, true));
        }
    }
}
