//! Byte-verified retail `1.0.2.1` (`b99f876b`) stability, CPU, VRAM, and
//! rendering quick wins (zero shader rebuild; each controlled independently
//! by its own `LARP_REMONO_*` flag):
//!
//! 1. **Hair sun shadows (`0x003B_10A5`)**: keeps hair bounding boxes in the
//!    sun shadow list so backlit hair receives proper shadowing (`LARP_REMONO_HAIR_SHADOW=0` opts out).
//! 2. **Named pool headroom (`0x05DC_1020`)**: grows the title's named pool
//!    from `40,000` to `60,000` entries (`+0.3 MiB`, avoids late-game pool-exhaustion crashes;
//!    `LARP_REMONO_NAMED_ROOM=0` opts out).
//! 3. **Tree reflection LOD (`0x0326_49B9`)**: keeps full tree meshes `4x`
//!    farther in ray-traced reflections instead of flat crossed cards (`LARP_REMONO_TREE_REFLECTIONS=0|1|2|3`).
//! 4. **Near-camera texture detail (`0x04F5_0211`)**: routes nearest entity
//!    requests through `stream_band` so `texture_detail < Full` actually saves
//!    the extra `150-350 MiB` VRAM on 4-8 GB GPUs (`Full` is untouched;
//!    `LARP_REMONO_NEAR_TEX_DETAIL=0` opts out).
//! 5. **RT-off CPU ray-scene bypass (`0x0093_CD9C`, `0x0325_EDD8`)**: skips the
//!    ray-tracing scene preparation task while ray tracing is off, saving
//!    `6-7 ms` of CPU work per frame on non-RT GPUs (`LARP_REMONO_RT_ABSENT_SCENE=0` opts out).
//! 6. **Vehicle detail distance scale (`0x04E6_FB30`)**: scales the title's
//!    car LOD threshold via `LARP_REMONO_CAR_DETAIL` (`0.1..=1.5`, default `1.0`).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

const RETAIL_B99F_PREFIX: &str = "b99f876b";

// 1. Hair sun shadows
const HAIR_SHADOW_RVA: usize = 0x003B_10A5;
const HAIR_SHADOW_OLD: [u8; 15] = [
    0x80, 0x3D, 0x34, 0x9A, 0x9C, 0x08, 0x00, 0x74, 0x1A, 0x8A, 0x0D, 0x75, 0x8B, 0x9A, 0x08,
];
const HAIR_SHADOW_NEW: [u8; 15] = [
    0x8B, 0x45, 0xF0, 0xB9, 0x00, 0x00, 0x00, 0x10, 0xEB, 0x1E, 0x0F, 0x1F, 0x44, 0x00, 0x00,
];

// 2. Named pool 40k -> 60k
const NAMED_ROOM_RVA: usize = 0x05DC_1020;
const NAMED_ROOM_OLD: [u8; 5] = [0xE8, 0x1B, 0xDF, 0x30, 0xFF];
const NAMED_ROOM_PLACES: u32 = 60_000;

const fn named_room_new() -> [u8; 5] {
    let [a, b, c, d] = NAMED_ROOM_PLACES.to_le_bytes();
    [0xB8, a, b, c, d]
}

// 3. Tree reflections distance multiplier (1x -> 2x/3x/4x)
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

// 4. Near-camera texture detail routing through stream_band
const NEAR_TEX_RVA: usize = 0x04F5_0211;
const NEAR_TEX_OLD: [u8; 9] = [0xB0, 0x03, 0x48, 0x81, 0xC4, 0xC8, 0x01, 0x00, 0x00];
const NEAR_TEX_NEW: [u8; 9] = [0xC5, 0xF8, 0x28, 0xC1, 0xE9, 0xD3, 0x00, 0x00, 0x00];

// 5. RT-off CPU ray-scene bypass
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
    let rests = larp_gpu::rt_off();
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
                "quick_wins: skipped CPU ray-scene preparation while RT is off (LARP_REMONO_RT_ABSENT_SCENE)"
            );
        }
    }
    // SAFETY: verified retail function address stored before call-site redirect.
    let orig: extern "system" fn(u8) =
        unsafe { std::mem::transmute(RAY_PREPARES_AT.load(Acquire)) };
    orig(if rests { 0 } else { in_full });
}

// 6. Vehicle detail distance scale
const CAR_DETAIL_RVA: usize = 0x04E6_FB30;
const CAR_DETAIL_ENTRY: [u8; 11] = [0x56, 0x48, 0x83, 0xEC, 0x30, 0xC5, 0xF8, 0x29, 0x74, 0x24, 0x20];
static CAR_DETAIL_ORIG: AtomicUsize = AtomicUsize::new(0);
static CAR_DETAIL_SHARE: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

extern "system" fn car_detail_hook() -> f32 {
    // SAFETY: original prologue preserved by detour; zero-arg f32 getter.
    let orig: extern "system" fn() -> f32 =
        unsafe { std::mem::transmute(CAR_DETAIL_ORIG.load(Acquire)) };
    orig() * f32::from_bits(CAR_DETAIL_SHARE.load(Relaxed))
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

fn parse_car_detail_share(raw: Option<&str>) -> Option<f32> {
    let s = raw?.trim().trim_end_matches('%');
    let mut v = s.parse::<f32>().ok()?;
    if !v.is_finite() {
        return None;
    }
    if raw?.contains('%') || v > 1.5 {
        v /= 100.0;
    }
    let clamped = v.clamp(0.1, 1.5);
    ((clamped - 1.0).abs() > 1e-4).then_some(clamped)
}

unsafe fn bytes_eq(base: usize, rva: usize, expected: &[u8]) -> bool {
    // SAFETY: caller guarantees mapped retail 1.0.2.1 image bounds.
    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, expected.len()) == expected }
}

pub fn install(blake3_hex: &str, base: usize) {
    if !blake3_hex.starts_with(RETAIL_B99F_PREFIX) {
        return;
    }
    let mut applied: Vec<&'static str> = Vec::new();

    // 1. Hair sun shadows
    if on_by_default("LARP_REMONO_HAIR_SHADOW") {
        // SAFETY: retail image before title executes.
        unsafe {
            if bytes_eq(base, HAIR_SHADOW_RVA, &HAIR_SHADOW_OLD)
                && larp_loader::patch(base + HAIR_SHADOW_RVA, &HAIR_SHADOW_OLD, &HAIR_SHADOW_NEW).is_ok()
            {
                applied.push("hair_shadow");
            }
        }
    }

    // 2. Named pool 40k -> 60k
    if on_by_default("LARP_REMONO_NAMED_ROOM") {
        let new = named_room_new();
        // SAFETY: retail image before title executes.
        unsafe {
            if bytes_eq(base, NAMED_ROOM_RVA, &NAMED_ROOM_OLD)
                && larp_loader::patch(base + NAMED_ROOM_RVA, &NAMED_ROOM_OLD, &new).is_ok()
            {
                applied.push("named_room_60k");
            }
        }
    }

    // 3. Tree reflections distance multiplier
    if let Some((factor, const_rva)) = parse_tree_refl_factor(std::env::var("LARP_REMONO_TREE_REFLECTIONS").ok().as_deref()) {
        // SAFETY: retail image before title executes.
        unsafe {
            if bytes_eq(base, TREE_REFL_RVA, &TREE_REFL_OLD)
                && bytes_eq(base, TREE_REFL_AFTER_RVA, &TREE_REFL_AFTER)
                && ((base + const_rva) as *const f32).read_unaligned() == factor
                && larp_loader::patch(base + TREE_REFL_RVA, &TREE_REFL_OLD, &encode_tree_refl_load(const_rva)).is_ok()
            {
                applied.push("tree_reflections");
            }
        }
    }

    // 4. Near-camera texture detail
    if on_by_default("LARP_REMONO_NEAR_TEX_DETAIL") {
        // SAFETY: retail image before title executes.
        unsafe {
            if bytes_eq(base, NEAR_TEX_RVA, &NEAR_TEX_OLD)
                && larp_loader::patch(base + NEAR_TEX_RVA, &NEAR_TEX_OLD, &NEAR_TEX_NEW).is_ok()
            {
                applied.push("near_tex_detail");
            }
        }
    }

    // 5. RT-off CPU ray-scene bypass
    if on_by_default("LARP_REMONO_RT_ABSENT_SCENE") {
        // SAFETY: retail image before title executes; all 3 signatures verified before patching.
        unsafe {
            if bytes_eq(base, RAY_PREPARED_CALL.0, &RAY_PREPARED_CALL.1)
                && bytes_eq(base, RAY_IN_FULL_CHECK.0, &RAY_IN_FULL_CHECK.1)
                && bytes_eq(base, RAY_ASKED_CALL.0, &RAY_ASKED_CALL.1)
            {
                RAY_PREPARES_AT.store(base + RAY_PREPARES_RVA, Release);
                RAY_HAS_QUEUE_AT.store(base + RAY_HAS_QUEUE_RVA, Release);
                if larp_loader::call_site(
                    base + RAY_PREPARED_CALL.0,
                    &RAY_PREPARED_CALL.1,
                    ray_prepare_hook as *const () as usize,
                )
                .is_ok()
                    && larp_loader::call_site(
                        base + RAY_ASKED_CALL.0,
                        &RAY_ASKED_CALL.1,
                        ray_has_queue_hook as *const () as usize,
                    )
                    .is_ok()
                {
                    applied.push("rt_absent_scene");
                }
            }
        }
    }

    // 6. Vehicle detail distance scale (only detours when explicitly != 1.0)
    if let Some(share) = parse_car_detail_share(std::env::var("LARP_REMONO_CAR_DETAIL").ok().as_deref()) {
        CAR_DETAIL_SHARE.store(share.to_bits(), Release);
        // SAFETY: retail image before title executes.
        unsafe {
            if bytes_eq(base, CAR_DETAIL_RVA, &CAR_DETAIL_ENTRY)
                && larp_loader::detour(
                    base + CAR_DETAIL_RVA,
                    &CAR_DETAIL_ENTRY,
                    &[],
                    car_detail_hook as *const () as usize,
                    &CAR_DETAIL_ORIG,
                )
                .is_ok()
            {
                applied.push("car_detail_distance");
            }
        }
    }

    if !applied.is_empty() {
        tracing::info!(patches = ?applied, "quick_wins: applied byte-verified v1.3.5 patches");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn car_detail_share_parses_ratios_and_percents() {
        assert_eq!(parse_car_detail_share(None), None);
        assert_eq!(parse_car_detail_share(Some("1.0")), None);
        assert_eq!(parse_car_detail_share(Some("100%")), None);
        assert_eq!(parse_car_detail_share(Some("0.5")), Some(0.5));
        assert_eq!(parse_car_detail_share(Some("50%")), Some(0.5));
        assert_eq!(parse_car_detail_share(Some("0.01")), Some(0.1));
        assert_eq!(parse_car_detail_share(Some("900%")), Some(1.5));
    }

    #[test]
    fn tree_reflection_factor_encoding_matches_expected_opcode() {
        assert_eq!(parse_tree_refl_factor(Some("0")), None);
        assert_eq!(parse_tree_refl_factor(Some("1")), None);
        assert_eq!(parse_tree_refl_factor(Some("2")), Some(TREE_FACTORS[0]));
        assert_eq!(parse_tree_refl_factor(None), Some(TREE_FACTORS[2]));
        let enc = encode_tree_refl_load(TREE_FACTORS[2].1);
        assert_eq!(&enc[..4], &[0xC5, 0xFA, 0x10, 0x15]);
    }

    #[test]
    fn named_room_encodes_mov_eax_60000() {
        assert_eq!(named_room_new(), [0xB8, 0x60, 0xEA, 0x00, 0x00]);
    }

    #[test]
    fn hair_shadow_patch_preserves_jump_target() {
        assert_eq!(u32::from_le_bytes(HAIR_SHADOW_NEW[4..8].try_into().unwrap()), 1 << 28);
        assert_eq!(HAIR_SHADOW_RVA + 10 + usize::from(HAIR_SHADOW_NEW[9]), 0x003B_10CD);
    }
}
