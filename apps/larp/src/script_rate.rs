//! Script frame-rate query clamp (`LARP_SCRIPT_RATE`, default ON).
//!
//! The title's script command at `title+0x3E87E6E` calls `title+0x3EAF5D0` to
//! ask for the target frame rate (30, 40, or 60 on console). When running
//! uncapped, the engine passes 1,000 to the title; scripts that convert wait
//! durations from seconds into frames then stall many times longer than
//! intended. Clamping uncapped answers (`> 300`) to `60` preserves mission
//! timing while leaving explicit caps (`30..=300`) untouched.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

const RETAIL_1021: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const SWITCH: &str = "LARP_SCRIPT_RATE";

const ASK_RVA: usize = 0x03E8_7E6E;
const ASK_CALL: [u8; 5] = [0xE8, 0x5D, 0x77, 0x02, 0x00];
const ASK_BYTES: [u8; 14] = [
    0xE8, 0x5D, 0x77, 0x02, 0x00, 0x48, 0x8B, 0x4E, 0x08, 0x48, 0x98, 0x48, 0x89, 0x01,
];
const RATE_RVA: usize = 0x03EA_F5D0;
const FASTEST_CONSOLE_RATE: i32 = 60;
const MAX_EXPLICIT_CAP: i32 = 300;

static ORIG_RATE: AtomicUsize = AtomicUsize::new(0);

fn enabled(value: Option<&str>) -> bool {
    !matches!(
        value.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

#[inline]
fn clamp_script_rate(asked: i32) -> i32 {
    if asked > MAX_EXPLICIT_CAP { FASTEST_CONSOLE_RATE } else { asked }
}

unsafe extern "system" fn clamped_rate() -> i32 {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    // SAFETY: direct call target verified against `ASK_CALL` (`base + RATE_RVA`).
    let asked = unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn() -> i32>(ORIG_RATE.load(Relaxed))()
    };
    let told = clamp_script_rate(asked);
    if !LOGGED.swap(true, Relaxed) {
        tracing::info!(
            told,
            asked,
            "script rate: clamping uncapped script query to console maximum ({SWITCH}=0 disables)"
        );
    }
    told
}

/// Installs the script frame-rate clamp on the verified retail build before
/// title threads start.
pub fn install(blake3_hex: &str, base: usize) {
    if !enabled(std::env::var(SWITCH).ok().as_deref()) {
        tracing::info!("script rate: disabled ({SWITCH}=0)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(RETAIL_1021) {
        return;
    }
    // SAFETY: mapped title code in the verified image before title threads run.
    let actual = unsafe { std::slice::from_raw_parts((base + ASK_RVA) as *const u8, ASK_BYTES.len()) };
    if actual != ASK_BYTES {
        tracing::warn!(rva = format_args!("{ASK_RVA:#x}"), "script rate: instruction bytes differ; skipped");
        return;
    }
    ORIG_RATE.store(base + RATE_RVA, Relaxed);
    // SAFETY: verified 5-byte `call rel32` site; `clamped_rate` matches ABI.
    match unsafe { larp_loader::call_site(base + ASK_RVA, &ASK_CALL, clamped_rate as *const () as usize) } {
        Ok(()) => tracing::info!(
            rva = format_args!("{ASK_RVA:#x}"),
            "script rate: uncapped script frame-rate clamp active ({SWITCH}=1)"
        ),
        Err(e) => tracing::warn!("script rate: call-site hook failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_displacement_targets_rate_function() {
        let disp = i32::from_le_bytes(ASK_CALL[1..].try_into().unwrap());
        assert_eq!((ASK_RVA + 5).wrapping_add_signed(disp as isize), RATE_RVA);
        assert_eq!(&ASK_BYTES[..5], &ASK_CALL);
    }

    #[test]
    fn clamps_only_uncapped_sentinel_rates() {
        for (asked, expected) in [
            (0, 0),
            (30, 30),
            (40, 40),
            (60, 60),
            (90, 90),
            (120, 120),
            (300, 300),
            (301, 60),
            (1000, 60),
        ] {
            assert_eq!(clamp_script_rate(asked), expected, "asked={asked}");
        }
    }

    #[test]
    fn env_switch_defaults_on_and_honors_off_values() {
        assert!(enabled(None));
        assert!(enabled(Some("1")));
        assert!(!enabled(Some("0")));
        assert!(!enabled(Some("off")));
        assert!(!enabled(Some("FALSE")));
    }
}
