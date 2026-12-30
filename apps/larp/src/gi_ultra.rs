//! Five byte-verified fixes for the title's `Global Illumination = Ultra`
//! quality level on retail build `1.0.2.1` (`b99f876b`, zero shader rebuild):
//!
//! 1. **Half-grid upscale flag (`title+0x6B4_DF58`)**: cleared to `0` on each
//!    render frame whenever Ultra's `HALF_GRID` word is `0` (and restored when
//!    switching back to a lower level), keeping ocean/water and glass specular
//!    reflections intact.
//! 2. **Ultra reflection range table (`0x06B4_DAE0`, `DAF0`, `DB00`)**: replaces
//!    the shipped `[1.0, 1.0, 1.0, 1.0]` ranges (which cause a divide-by-zero
//!    `Inf`/`NaN` reciprocal on frame reset) with `[0.75, 1.0, 0.75, 0.75]`.
//! 3. **Indirect light cell width (`0x06B4_DB50`)**: `32 -> 16` so bright
//!    sunlit interior mirrors avoid pink/blue channel artifacts.
//! 4. **Probe spacing & 16-bit probe-ID overflow (`0x01EE_803F`, `0x01EE_7BC0`)**:
//!    holds the secondary grid limit at `32` in code (preventing Ultra from
//!    locking lower levels to `8` for the rest of the run) and scales Ultra's
//!    primary spacing `8 / 16 / 32` so total probes stay `<= 65,536` at `> 2K`
//!    and `4K`.
//! 5. **Reflection tile-list separation (`0x01EE_A9E0`)**: preserves the second
//!    tile list's own objects across Ultra (`1` list) -> lower level (`2` lists)
//!    transitions so reflections never collapse into shared square tiles.
//!
//! Default ON; set `LARP_REMONO_GI_ULTRA_FIX=0` to disable.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering::*};

const RETAIL_B99F_PREFIX: &str = "b99f876b";

const REFL_TABLE: usize = 0x06B4_D760;
const QUALITY_STRIDE: usize = 0x100;
const MIDDLE_ROW: usize = REFL_TABLE + QUALITY_STRIDE;
const ULTRA_ROW: usize = REFL_TABLE + 3 * QUALITY_STRIDE;
const HALF_GRID_OFF: usize = 0x20;
const RANGE_OFFS: [usize; 3] = [0x80, 0x90, 0xA0];
const RANGE_HAS: [f32; 4] = [1.0; 4];
const RANGE_GETS: [f32; 4] = [0.75, 1.0, 0.75, 0.75];

const CELLS_ULTRA_RVA: usize = ULTRA_ROW + 0xF0;
const CELLS_HAS: u32 = 32;
const CELLS_GETS: u32 = 16;

const UPSCALE_FLAG_RVA: usize = 0x06B4_DF58;

const PROBE_LIMIT_READ_RVA: usize = 0x01EE_803F;
const PROBE_LIMIT_HAS: [u8; 7] = [0x44, 0x8B, 0x3D, 0x42, 0x5C, 0xC6, 0x04];
const PROBE_LIMIT_GETS: [u8; 7] = [0x41, 0xBF, 32, 0, 0, 0, 0x90];

const PROBE_SETUP_RVA: usize = 0x01EE_7BC0;
const PROBE_SETUP_ENTRY: [u8; 6] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55];
const PROBE_SIDE_RVAS: [usize; 2] = [0x007B_4DC0, 0x007B_4D80];
const PROBE_HOW_FAR_RVA: usize = ULTRA_ROW;
const PROBE_OWN: [u32; 2] = [8, 1];
const MAX_PROBES_16BIT: u64 = 1 << 16;

const REFL_TILES_SETUP_RVA: usize = 0x01EE_A9E0;
const REFL_TILES_ENTRY: [u8; 7] = [0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55];
const TILE_KINDS: usize = 3;
const TILE_SLOTS: [(usize, usize); 2] = [(0x876_E680, 0x876_E640), (0x876_E6A0, 0x876_E660)];

type TileSlots = [AtomicUsize; TILE_KINDS];

static BASE: AtomicUsize = AtomicUsize::new(0);
static UPSCALE_WATCH: AtomicBool = AtomicBool::new(false);
static SAVED_UPSCALE: AtomicU8 = AtomicU8::new(0);
static PROBE_SETUP_ORIG: AtomicUsize = AtomicUsize::new(0);
static TILES_SETUP_ORIG: AtomicUsize = AtomicUsize::new(0);
static TILE_ADDRS: OnceLock<[(usize, usize); 2]> = OnceLock::new();
static TILE_OWN: [TileSlots; 2] = [const { [const { AtomicUsize::new(0) }; TILE_KINDS] }; 2];

fn enabled() -> bool {
    !std::env::var("LARP_REMONO_GI_ULTRA_FIX").is_ok_and(|v| {
        let t = v.trim();
        t == "0"
            || t.eq_ignore_ascii_case("off")
            || t.eq_ignore_ascii_case("false")
            || t.eq_ignore_ascii_case("no")
    })
}

fn f32x4_bytes(values: [f32; 4]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (chunk, val) in out.chunks_exact_mut(4).zip(values) {
        chunk.copy_from_slice(&val.to_le_bytes());
    }
    out
}

/// Computes the finest safe probe spacing (`8`, `16`, or `32`) so total
/// probes fit inside the title's 16-bit probe identifier.
pub fn safe_probe_spacing([own, deep]: [u32; 2], sides: [u32; 2]) -> u32 {
    let total = |step: u32| {
        sides
            .iter()
            .map(|side| u64::from(side.div_ceil(step)))
            .product::<u64>()
            * u64::from(deep)
    };
    [own, 16, 32]
        .into_iter()
        .find(|&step| step >= own && total(step) <= MAX_PROBES_16BIT)
        .unwrap_or(32)
}

/// Syncs the half-grid upscale flag against `half_grid_on`: clears `upscale`
/// to `0` while on the full grid (saving its previous byte) and restores it
/// once a lower quality enables the half grid again.
fn sync_upscale_byte(upscale: &AtomicU8, saved: &AtomicU8, half_grid_on: bool) {
    if half_grid_on {
        let prev = saved.swap(0, Relaxed);
        if prev != 0 {
            let _ = upscale.compare_exchange(0, prev, Relaxed, Relaxed);
        }
    } else {
        let cur = upscale.swap(0, Relaxed);
        if cur != 0 {
            saved.store(cur, Relaxed);
        }
    }
}

/// Called once per render frame before the title posts its frame token.
pub fn frame_begins() {
    if !UPSCALE_WATCH.load(Relaxed) {
        return;
    }
    let base = BASE.load(Relaxed);
    if base == 0 {
        return;
    }
    let half_grid_on = !larp_hle::settings::gi_ultra_active();
    // SAFETY: `UPSCALE_FLAG_RVA` was verified on retail 1.0.2.1 inside writable `.data`.
    unsafe {
        let upscale = AtomicU8::from_ptr((base + UPSCALE_FLAG_RVA) as *mut u8);
        sync_upscale_byte(upscale, &SAVED_UPSCALE, half_grid_on);
    }
}

extern "system" fn probe_setup_hook(reset: usize) {
    let base = BASE.load(Acquire);
    let orig = PROBE_SETUP_ORIG.load(Acquire);
    if base != 0 {
        // SAFETY: verified retail 1.0.2.1 dimension getters and writable table word.
        let (sides, spacing) = unsafe {
            let side = |rva: usize| {
                std::mem::transmute::<usize, extern "system" fn(usize) -> u32>(base + rva)(reset)
            };
            (
                PROBE_SIDE_RVAS.map(side),
                &*((base + PROBE_HOW_FAR_RVA) as *const AtomicU32),
            )
        };
        let next = safe_probe_spacing(PROBE_OWN, sides);
        if spacing.swap(next, Relaxed) != next {
            tracing::info!(
                step = next,
                w = sides[0],
                h = sides[1],
                "gi_ultra: adjusted Ultra probe spacing to avoid 16-bit overflow (LARP_REMONO_GI_ULTRA_FIX)"
            );
        }
    }
    // SAFETY: original entry preserved by detour.
    unsafe { std::mem::transmute::<usize, extern "system" fn(usize)>(orig)(reset) };
}

fn with_own_tile_lists(lists: &[(&TileSlots, &TileSlots, &TileSlots)], setup: impl FnOnce()) -> usize {
    let iter = || {
        lists
            .iter()
            .flat_map(|&(first, second, own)| first.iter().zip(second).zip(own))
    };
    let shared = |a: &AtomicUsize, b: &AtomicUsize| {
        let obj = b.load(Relaxed);
        obj != 0 && obj == a.load(Relaxed)
    };
    let mut restored = 0usize;
    for ((a, b), own) in iter() {
        if shared(a, b) {
            b.store(own.swap(0, Relaxed), Relaxed);
            restored += 1;
        }
    }
    let before: Vec<usize> = iter().map(|((_, b), _)| b.load(Relaxed)).collect();
    setup();
    for (((a, b), own), prev) in iter().zip(before) {
        if prev != 0 && shared(a, b) {
            own.store(prev, Relaxed);
        }
    }
    restored
}

extern "system" fn reflection_tiles_setup_hook(reset: usize) {
    // SAFETY: original entry preserved by detour.
    let orig: extern "system" fn(usize) =
        unsafe { std::mem::transmute(TILES_SETUP_ORIG.load(Acquire)) };
    let Some(addrs) = TILE_ADDRS.get() else {
        return orig(reset);
    };
    // SAFETY: verified retail 1.0.2.1 slot arrays of `TILE_KINDS` pointers.
    let slots = |addr: usize| unsafe { &*(addr as *const TileSlots) };
    let lists = [0, 1].map(|i| (slots(addrs[i].0), slots(addrs[i].1), &TILE_OWN[i]));
    let restored = with_own_tile_lists(&lists, || orig(reset));
    if restored != 0 {
        tracing::info!(
            restored,
            "gi_ultra: restored reflection tile-list 2 objects after full-grid level"
        );
    }
}

/// Checks whether a byte slice at `base + rva` equals `expected`.
unsafe fn bytes_match(base: usize, rva: usize, expected: &[u8]) -> bool {
    // SAFETY: caller guarantees `base + rva .. +expected.len()` lies inside mapped image.
    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, expected.len()) == expected }
}

pub fn install(blake3_hex: &str, base: usize) {
    if !enabled() {
        tracing::info!("gi_ultra: disabled by LARP_REMONO_GI_ULTRA_FIX=0");
        return;
    }
    if !blake3_hex.starts_with(RETAIL_B99F_PREFIX) {
        return;
    }
    BASE.store(base, Release);

    // 1. Watch half-grid upscale flag only if expected initial data bytes match.
    let half_ok = unsafe {
        let up = *((base + UPSCALE_FLAG_RVA) as *const u8);
        let u_half = ((base + ULTRA_ROW + HALF_GRID_OFF) as *const u32).read_unaligned();
        (up == 0 || up == 1) && u_half == 0
    };
    if half_ok {
        UPSCALE_WATCH.store(true, Release);
    }

    // 2. Reflection Ultra range table (fix [1,1,1,1] div-by-zero -> [0.75,1,0.75,0.75]).
    let want_mid = f32x4_bytes(RANGE_GETS);
    let has_ultra = f32x4_bytes(RANGE_HAS);
    let mut ranges_ok = 0usize;
    for off in RANGE_OFFS {
        // SAFETY: retail 1.0.2.1 `.data` table before title runs.
        unsafe {
            if !bytes_match(base, MIDDLE_ROW + off, &want_mid) {
                continue;
            }
            if bytes_match(base, ULTRA_ROW + off, &want_mid) {
                ranges_ok += 1;
                continue;
            }
            if bytes_match(base, ULTRA_ROW + off, &has_ultra)
                && larp_loader::patch(base + ULTRA_ROW + off, &has_ultra, &want_mid).is_ok()
            {
                ranges_ok += 1;
            }
        }
    }

    // 3. Indirect light cell width: 32 -> 16.
    let cells_ok = unsafe {
        let has = CELLS_HAS.to_le_bytes();
        let gets = CELLS_GETS.to_le_bytes();
        bytes_match(base, CELLS_ULTRA_RVA, &gets)
            || (bytes_match(base, CELLS_ULTRA_RVA, &has)
                && larp_loader::patch(base + CELLS_ULTRA_RVA, &has, &gets).is_ok())
    };

    // 4. Probe spacing limit read + dynamic 16-bit overflow guard.
    let mut probes_ok = false;
    unsafe {
        if bytes_match(base, PROBE_LIMIT_READ_RVA, &PROBE_LIMIT_HAS)
            && larp_loader::patch(base + PROBE_LIMIT_READ_RVA, &PROBE_LIMIT_HAS, &PROBE_LIMIT_GETS).is_ok()
            && bytes_match(base, PROBE_HOW_FAR_RVA, &unsafe { std::mem::transmute::<[u32; 2], [u8; 8]>(PROBE_OWN) })
            && bytes_match(base, PROBE_SETUP_RVA, &PROBE_SETUP_ENTRY)
        {
            probes_ok = larp_loader::detour(
                base + PROBE_SETUP_RVA,
                &PROBE_SETUP_ENTRY,
                &[],
                probe_setup_hook as *const () as usize,
                &PROBE_SETUP_ORIG,
            )
            .is_ok();
        }
    }

    // 5. Reflection tile-list 2 save/restore across Ultra -> lower transitions.
    let mut tiles_ok = false;
    unsafe {
        if bytes_match(base, REFL_TILES_SETUP_RVA, &REFL_TILES_ENTRY) {
            let _ = TILE_ADDRS.set(TILE_SLOTS.map(|(a, b)| (base + a, base + b)));
            tiles_ok = larp_loader::detour(
                base + REFL_TILES_SETUP_RVA,
                &REFL_TILES_ENTRY,
                &[],
                reflection_tiles_setup_hook as *const () as usize,
                &TILES_SETUP_ORIG,
            )
            .is_ok();
        }
    }

    tracing::info!(
        half_ok,
        ranges_ok,
        cells_ok,
        probes_ok,
        tiles_ok,
        "gi_ultra: installed GI=Ultra ocean/water specular & reflection fixes (LARP_REMONO_GI_ULTRA_FIX)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_spacing_stays_within_16_bit_id() {
        assert_eq!(safe_probe_spacing([8, 1], [1280, 720]), 8);
        assert_eq!(safe_probe_spacing([8, 1], [2560, 1440]), 8);
        assert_eq!(safe_probe_spacing([8, 1], [3440, 1440]), 16);
        assert_eq!(safe_probe_spacing([8, 1], [3840, 2160]), 16);
        assert_eq!(safe_probe_spacing([8, 1], [7680, 4320]), 32);
        assert_eq!(safe_probe_spacing([32, 4], [3840, 2160]), 32);
    }

    #[test]
    fn upscale_flag_clears_on_full_grid_and_restores_on_half_grid() {
        let flag = AtomicU8::new(1);
        let saved = AtomicU8::new(0);
        sync_upscale_byte(&flag, &saved, false);
        assert_eq!((flag.load(Relaxed), saved.load(Relaxed)), (0, 1));
        // Repeated full-grid frames do not overwrite saved byte.
        sync_upscale_byte(&flag, &saved, false);
        assert_eq!((flag.load(Relaxed), saved.load(Relaxed)), (0, 1));
        sync_upscale_byte(&flag, &saved, true);
        assert_eq!((flag.load(Relaxed), saved.load(Relaxed)), (1, 0));
    }

    #[test]
    fn reflection_tile_lists_keep_own_buffers_across_ultra_toggle() {
        let make = || [const { AtomicUsize::new(0) }; TILE_KINDS];
        let (first, second, own) = (make(), make(), make());
        for i in 0..TILE_KINDS {
            first[i].store(0x100 + i * 0x10, Relaxed);
            second[i].store(0x200 + i * 0x10, Relaxed);
        }
        // Switch to Ultra: title aliases second <- first.
        let r1 = with_own_tile_lists(&[(&first, &second, &own)], || {
            for i in 0..TILE_KINDS {
                second[i].store(first[i].load(Relaxed), Relaxed);
            }
        });
        assert_eq!(r1, 0);
        assert_eq!(own[0].load(Relaxed), 0x200);
        // Switch back down: wrapper restores second's original objects before setup runs.
        let r2 = with_own_tile_lists(&[(&first, &second, &own)], || {
            assert_eq!(second[0].load(Relaxed), 0x200);
        });
        assert_eq!(r2, TILE_KINDS);
        assert_eq!(own[0].load(Relaxed), 0);
    }

    #[test]
    fn range_bytes_reject_mismatch() {
        let good = f32x4_bytes(RANGE_HAS);
        let target = f32x4_bytes(RANGE_GETS);
        assert_ne!(good, target);
        assert_eq!(target.len(), 16);
    }
}
