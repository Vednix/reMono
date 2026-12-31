//! Byte-verified retail `1.0.2.1` (`b99f876b`) CPU, VRAM, and rendering quick wins
//! ported from reMono Legado (`quick_wins.rs`) for items not already owned by
//! `engine::{hair_shadow, object_room, car_detail}`:
//!
//! 1. **Tree reflection LOD (`0x0326_49B9`)**: keeps full tree meshes up to `4x`
//!    farther in ray-traced reflections instead of flat crossed cards
//!    (`LARP_REMONO_TREE_REFLECTIONS=0|1|2|3|4`, default `4`).
//! 2. **Near-camera texture detail (`0x04F5_0211`)**: routes nearest entity
//!    requests through `stream_band` so `texture_detail < Full` saves an extra
//!    `150-350 MiB` VRAM on 4-8 GB GPUs (`Full` is untouched;
//!    `LARP_REMONO_NEAR_TEX_DETAIL=0` opts out).
//! 3. **RT-off CPU ray-scene bypass (`0x0093_CD9C`, `0x0325_EDD8`)**: skips the
//!    CPU ray-tracing scene preparation job (`job 78`) while hardware ray
//!    tracing is off, saving `4.7-6.8 ms` of CPU work per frame on Non-RT
//!    runs (`LARP_REMONO_RT_ABSENT_SCENE=0` opts out).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};

const RETAIL_B99F_PREFIX: &str = "b99f876b";

// 1. Tree reflections distance multiplier (1x -> 2x/3x/4x)
const TREE_REFL_RVA: usize = 0x0326_49B9;
const TREE_REFL_OLD: [u8; 8] = [0xC5, 0xFA, 0x10, 0x15, 0x17, 0x25, 0xD6, 0x02];
const TREE_REFL_AFTER_RVA: usize = 0x0326_49C1;
const TREE_REFL_AFTER: [u8; 16] = [
    0xC5, 0xF8, 0x28, 0xC3, 0xC5, 0xEA, 0x5F, 0xD3, 0xC5, 0xF2, 0x59, 0xCA, 0xC5, 0xFA, 0x10, 0x96,
];
const TREE_FACTORS: [(f32, usize); 3] = [(2.0, 0x0620_34C4), (3.0, 0x0614_F808), (4.0, 0x05FC_6F88)];

fn encode_tree_refl_load(const_rva: usize) -> [u8; 8] {
    let disp = (const_rva as isize - (TREE_REFL_RVA as isize + 8)) as i32;
    let [a, b, c, d] = disp.to_le_bytes();
    [0xC5, 0xFA, 0x10, 0x15, a, b, c, d]
}

// 2. Near-camera texture detail routing through stream_band
const NEAR_TEX_RVA: usize = 0x04F5_0211;
const NEAR_TEX_OLD: [u8; 9] = [0xB0, 0x03, 0x48, 0x81, 0xC4, 0xC8, 0x01, 0x00, 0x00];
const NEAR_TEX_NEW: [u8; 9] = [0xC5, 0xF8, 0x28, 0xC1, 0xE9, 0xD3, 0x00, 0x00, 0x00];

// 3. RT-off CPU ray-scene bypass
const RAY_PREPARES_RVA: usize = 0x016E_F290;
const RAY_PREPARED_CALL: (usize, [u8; 5]) = (0x0093_CD9C, [0xE8, 0xEF, 0x24, 0xDB, 0x00]);
const RAY_IN_FULL_CHECK: (usize, [u8; 8]) = (0x016E_F2FD, [0x84, 0xC9, 0x0F, 0x84, 0xCF, 0x28, 0x00, 0x00]);
const RAY_HAS_QUEUE_RVA: usize = 0x01F9_1A00;
const RAY_ASKED_CALL: (usize, [u8; 5]) = (0x0325_EDD8, [0xE8, 0x23, 0x2C, 0xD3, 0xFE]);

static RAY_PREPARES_AT: AtomicUsize = AtomicUsize::new(0);
static RAY_HAS_QUEUE_AT: AtomicUsize = AtomicUsize::new(0);
static RAY_AT_REST: AtomicBool = AtomicBool::new(false);
static RAY_PICTURES: AtomicU64 = AtomicU64::new(0);
static RAY_RESTED: AtomicU64 = AtomicU64::new(0);

extern "system" fn ray_has_queue_hook() -> u8 {
    let rests = !crate::render::rays();
    RAY_AT_REST.store(rests, Relaxed);
    if rests {
        return 0;
    }
    // SAFETY: verified retail function address stored before call-site redirect.
    let orig: extern "system" fn() -> u8 =
        unsafe { std::mem::transmute(RAY_HAS_QUEUE_AT.load(Acquire)) };
    orig()
}

extern "system" fn ray_prepare_hook(in_full: u8) {
    let rests = RAY_AT_REST.load(Relaxed);
    if in_full != 0 {
        let pics = RAY_PICTURES.fetch_add(1, Relaxed) + 1;
        let skip = RAY_RESTED.fetch_add(u64::from(rests), Relaxed) + u64::from(rests);
        if skip > 0 && pics.is_power_of_two() {
            tracing::info!(
                skipped = skip,
                total = pics,
                "reMono (LARP_REMONO_RT_ABSENT_SCENE): skipped CPU ray-scene preparation while RT is off"
            );
        }
    }
    // SAFETY: verified retail function address stored before call-site redirect.
    let orig: extern "system" fn(u8) =
        unsafe { std::mem::transmute(RAY_PREPARES_AT.load(Acquire)) };
    orig(if rests { 0 } else { in_full });
}

fn on_by_default(key: &str) -> bool {
    !std::env::var(key).is_ok_and(|v| {
        let t = v.trim();
        t == "0"
            || t.eq_ignore_ascii_case("off")
            || t.eq_ignore_ascii_case("false")
            || t.eq_ignore_ascii_case("no")
    })
}

fn parse_tree_refl_factor(raw: Option<&str>) -> Option<(f32, usize)> {
    match raw.map(str::trim) {
        Some("0" | "1" | "off" | "OFF" | "false" | "FALSE" | "no" | "NO") => None,
        Some("2") => Some(TREE_FACTORS[0]),
        Some("3") => Some(TREE_FACTORS[1]),
        _ => Some(TREE_FACTORS[2]),
    }
}

unsafe fn bytes_eq(base: usize, rva: usize, expected: &[u8]) -> bool {
    // SAFETY: caller guarantees mapped retail 1.0.2.1 image bounds.
    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, expected.len()) == expected }
}

/// Installs byte-verified quick-win patches before title threads execute.
///
/// # Safety
/// Must run on the startup thread before title threads start.
pub(super) unsafe fn install(blake3_hex: &str, base: usize) {
    if !blake3_hex.starts_with(RETAIL_B99F_PREFIX) {
        return;
    }

    if let Some((factor, const_rva)) = parse_tree_refl_factor(std::env::var("LARP_REMONO_TREE_REFLECTIONS").ok().as_deref()) {
        let ok = unsafe {
            bytes_eq(base, TREE_REFL_RVA, &TREE_REFL_OLD)
                && bytes_eq(base, TREE_REFL_AFTER_RVA, &TREE_REFL_AFTER)
                && ((base + const_rva) as *const f32).read_unaligned() == factor
                && remono_loader::patch(base + TREE_REFL_RVA, &TREE_REFL_OLD, &encode_tree_refl_load(const_rva)).is_ok()
        };
        tracing::info!(ok, factor, "reMono (LARP_REMONO_TREE_REFLECTIONS): tree reflection LOD multiplier (+0x32649b9)");
    }

    if on_by_default("LARP_REMONO_NEAR_TEX_DETAIL") {
        let ok = unsafe {
            bytes_eq(base, NEAR_TEX_RVA, &NEAR_TEX_OLD)
                && remono_loader::patch(base + NEAR_TEX_RVA, &NEAR_TEX_OLD, &NEAR_TEX_NEW).is_ok()
        };
        tracing::info!(ok, "reMono (LARP_REMONO_NEAR_TEX_DETAIL): route near-camera textures through stream_band (+0x4f50211)");
    }

    if on_by_default("LARP_REMONO_RT_ABSENT_SCENE") {
        let ok = unsafe {
            if bytes_eq(base, RAY_PREPARED_CALL.0, &RAY_PREPARED_CALL.1)
                && bytes_eq(base, RAY_IN_FULL_CHECK.0, &RAY_IN_FULL_CHECK.1)
                && bytes_eq(base, RAY_ASKED_CALL.0, &RAY_ASKED_CALL.1)
            {
                RAY_PREPARES_AT.store(base + RAY_PREPARES_RVA, Release);
                RAY_HAS_QUEUE_AT.store(base + RAY_HAS_QUEUE_RVA, Release);
                remono_loader::call_site(
                    base + RAY_PREPARED_CALL.0,
                    &RAY_PREPARED_CALL.1,
                    ray_prepare_hook as *const () as usize,
                )
                .is_ok()
                    && remono_loader::call_site(
                        base + RAY_ASKED_CALL.0,
                        &RAY_ASKED_CALL.1,
                        ray_has_queue_hook as *const () as usize,
                    )
                    .is_ok()
            } else {
                false
            }
        };
        tracing::info!(ok, "reMono (LARP_REMONO_RT_ABSENT_SCENE): skip CPU ray-scene prep when RT is off (+0x93cd9c, +0x325edd8)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_reflection_factor_encoding_matches_expected_opcode() {
        assert_eq!(parse_tree_refl_factor(Some("0")), None);
        assert_eq!(parse_tree_refl_factor(Some("1")), None);
        assert_eq!(parse_tree_refl_factor(Some("2")), Some(TREE_FACTORS[0]));
        assert_eq!(parse_tree_refl_factor(Some("3")), Some(TREE_FACTORS[1]));
        assert_eq!(parse_tree_refl_factor(None), Some(TREE_FACTORS[2]));
        let enc = encode_tree_refl_load(TREE_FACTORS[2].1);
        assert_eq!(&enc[..4], &[0xC5, 0xFA, 0x10, 0x15]);
    }

    #[test]
    fn ray_scene_call_sites_resolve_to_expected_targets() {
        let target = |rva: usize, bytes: [u8; 5]| -> usize {
            assert_eq!(bytes[0], 0xE8);
            let rel = i32::from_le_bytes(bytes[1..].try_into().unwrap());
            (rva + 5).wrapping_add_signed(rel as isize)
        };
        assert_eq!(target(RAY_PREPARED_CALL.0, RAY_PREPARED_CALL.1), RAY_PREPARES_RVA);
        assert_eq!(target(RAY_ASKED_CALL.0, RAY_ASKED_CALL.1), RAY_HAS_QUEUE_RVA);
    }
}
