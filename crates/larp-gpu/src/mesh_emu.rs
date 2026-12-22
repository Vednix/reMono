//! Software emulation of DirectX 12 Mesh Shaders for GPUs without hardware
//! mesh-shader support (e.g. AMD RDNA 1, NVIDIA Pascal) or when forced via
//! `LARP_MESH_EMU=1`.
//!
//! Each console mesh shader is lowered by `larp_shader::emit::mesh_emu` into:
//! - A Compute Shader (`cs_6_6`) that executes the mesh shader body and writes
//!   per-group primitive indices + vertex outputs into a bounded VRAM ring
//!   buffer (`u240, space1`), reading `[first_group, group_limit, 0, 0]` from
//!   4-DWORD root constants (`b240, space1`).
//! - A Passthrough Vertex Shader (`vs_6_6`) that reads the ring buffer
//!   (`t240, space1`) using `SV_VertexID` and forwards all vertex attributes
//!   directly into the title's original Pixel Shader.
//!
//! This module manages:
//! - The bounded device-local VRAM ring buffer (`LARP_MESH_EMU_MB`).
//! - The GPU helper compute pass that converts indirect `MESH` argument
//!   records (`ExecuteIndirect`) into bounded `Dispatch` + `Draw` indirect
//!   argument streams (handling both single-record multi-window splitting and
//!   record-major windows with independent group bases).
//! - Runtime telemetry counters for direct/indirect mesh workload analysis.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{Interface, s};

use crate::hostmem::Pool;
use crate::host::{HostList, host};

/// Maximum 1D dispatch group count supported by D3D12 (`65,535`).
pub(crate) const MAX_DISPATCH_GROUPS: u32 = D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION;

/// Card-time zones (`LARP_CARD_TIMES`) of the emulated mesh passes.
pub(crate) const ZONE_HELPER: &str = "mesh emulation: indirect argument helper";
pub(crate) const ZONE_COMPUTE: &str = "mesh emulation: mesh compute";
pub(crate) const ZONE_DRAWS: &str = "mesh emulation: passthrough draws";
pub(crate) const ZONE_UNBATCHED: &str = "mesh emulation: unbatched (split) draw";

/// Default ring buffer budget in MiB for >= 12 GiB GPUs (24 x 10.67 MiB slabs).
const HIGH_VRAM_RING_MB: u64 = 256;
/// Default ring buffer budget in MiB for 8 GiB GPUs (24 x 8 MiB slabs).
const DEFAULT_RING_MB: u64 = 192;
/// Default ring buffer budget in MiB for 6 GiB GPUs (16 x 8 MiB slabs).
/// 16 slabs matches `draw.rs`'s `packed_splits <= 16` batch cap so jumpy
/// indirect mesh shaders stay batched instead of falling back to unbatched
/// serial splits and stalling the GPU pipeline. Falls back automatically by
/// halving (128 -> 64 -> 32) if a tight VRAM driver refuses 128 MiB.
const SIX_GB_RING_MB: u64 = 128;
/// Default ring buffer budget in MiB for 4 GiB GPUs (4 x 8 MiB slabs).
const LOW_VRAM_RING_MB: u64 = 32;
const MIN_RING_MB: u64 = 8;
const MAX_RING_MB: u64 = 512;

/// Target group count covered by single-record indirect split windows.
/// Starts at 1,023 (covers observed gameplay peak of 1,014 groups in 1 window
/// on every <= 16 KiB layout on a 16 MiB slab) and auto-escalates if the GPU
/// ever reports a larger indirect group count or an overflow.
static ADAPTIVE_MIN_GROUPS: AtomicU32 = AtomicU32::new(1_023);
static LAST_OVERFLOWS: AtomicU32 = AtomicU32::new(0);

fn parse_ring_budget_mb(raw: Option<&str>, effective_vram: Option<u64>) -> u64 {
    if let Some(mb) = raw
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&mb| mb > 0)
    {
        return mb.clamp(MIN_RING_MB, MAX_RING_MB);
    }
    // The budget a card reports is below its size (an 8 GiB card: about 7).
    match effective_vram {
        Some(b) if b >= (12 << 30) => HIGH_VRAM_RING_MB,
        Some(b) if b >= (13 << 29) => DEFAULT_RING_MB,
        Some(b) if b >= (9 << 29) => SIX_GB_RING_MB,
        Some(_) => LOW_VRAM_RING_MB,
        None => DEFAULT_RING_MB,
    }
}

/// Full legal range for validation and unknown workloads. Reuse the whole
/// ring for serial windows so the worst case needs fewer indirect commands.
pub(crate) fn strict_windows() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MESH_EMU_STRICT").is_ok_and(|v| v.trim() == "1"))
}

/// Most ring slabs (`LARP_MESH_EMU_SLABS`): the largest wave of draws.
pub(crate) const MAX_SLABS: usize = 32;

fn parse_slab_count(raw: Option<&str>) -> Option<usize> {
    raw.and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .map(|n| n.min(MAX_SLABS))
}

/// Slab count asked for with `LARP_MESH_EMU_SLABS` (`1..=32`), if any.
fn slab_count_override() -> Option<usize> {
    static N: OnceLock<Option<usize>> = OnceLock::new();
    *N.get_or_init(|| parse_slab_count(std::env::var("LARP_MESH_EMU_SLABS").ok().as_deref()))
}

/// Slabs of a ring of `total_mb`: 8 MiB each up to 24 of them (a window of
/// the largest layout then holds 220 groups while cutting wrap barriers in half),
/// larger slabs beyond.
fn slab_count_for(total_mb: u64) -> usize {
    (total_mb / 8).clamp(1, 24) as usize
}

/// Whether wave-batched emulated mesh execution is enabled (`LARP_MESH_EMU_BATCH`,
/// default `true`, set `0`/`off`/`false` to disable for A/B comparison).
pub(crate) fn batch_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !std::env::var("LARP_MESH_EMU_BATCH")
            .ok()
            .map(|v| v.trim().to_ascii_lowercase())
            .is_some_and(|v| matches!(v.as_str(), "0" | "off" | "false" | "no"))
    })
}

/// Whether a wave's mesh compute pass is grouped by program
/// (`LARP_MESH_EMU_SORT`, default on; `0` keeps the draws' order).
pub(crate) fn sort_compute() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !std::env::var("LARP_MESH_EMU_SORT")
            .ok()
            .map(|v| v.trim().to_ascii_lowercase())
            .is_some_and(|v| matches!(v.as_str(), "0" | "off" | "false" | "no"))
    })
}

/// Configured ring buffer budget in MiB (`LARP_MESH_EMU_MB`, clamped `8..=512`).
pub(crate) fn ring_budget_mb() -> u64 {
    static MB: OnceLock<u64> = OnceLock::new();
    *MB.get_or_init(|| {
        parse_ring_budget_mb(
            std::env::var("LARP_MESH_EMU_MB").ok().as_deref(),
            crate::cardmem::effective_budget(),
        )
    })
}

fn parse_indirect_splits(raw: Option<&str>, window_groups: u32, min_groups: u32) -> u32 {
    let max_needed = MAX_DISPATCH_GROUPS.div_ceil(window_groups.max(1));
    if let Some(n) = raw
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&n| n > 0)
    {
        return n.clamp(1, 16).min(max_needed);
    }
    min_groups
        .max(1)
        .div_ceil(window_groups.max(1))
        .min(max_needed)
}

/// Number of split windows used for a single-record (`max == 1`) indirect mesh
/// dispatch given `window_groups` capacity per slab.
pub(crate) fn indirect_splits_for(window_groups: u32) -> u32 {
    static OVERRIDE: OnceLock<Option<String>> = OnceLock::new();
    let raw = OVERRIDE
        .get_or_init(|| std::env::var("LARP_MESH_EMU_INDIRECT_SPLITS").ok())
        .as_deref();
    parse_indirect_splits(raw, window_groups, ADAPTIVE_MIN_GROUPS.load(Ordering::Relaxed))
}

/// Most draws one wave holds (`State::flush_mesh_wave`).
pub(crate) const MAX_WAVE_DRAWS: usize = 128;

/// Byte alignment of a window placed inside a slab (root descriptor
/// addresses).
const PLACE_ALIGN: u64 = 256;

/// Groups one window of a single-record indirect mesh dispatch takes: the
/// adaptive target with a quarter more as headroom, or the whole slab when
/// the layout leaves fewer.
pub(crate) fn indirect_window_groups(capacity: u64, group_bytes: u32) -> u32 {
    let full = max_groups_for(capacity, group_bytes);
    let target = ADAPTIVE_MIN_GROUPS.load(Ordering::Relaxed).max(1);
    full.min(target.saturating_add(target / 4))
}

/// Mesh programs whose largest indirect group count is kept: a slot each, by
/// the program's hash ([`stat_slot`]); two programs sharing one keep the larger.
pub(crate) const PIPE_STAT_SLOTS: u32 = 16_384;

/// The slot of the mesh program with hash `hash` (hex) in the counts the
/// helper keeps.
pub(crate) fn stat_slot(hash: &str) -> u32 {
    (u64::from_str_radix(hash.get(..16).unwrap_or(hash), 16).unwrap_or(0) % u64::from(PIPE_STAT_SLOTS)) as u32
}

/// Whether windows are sized by each program's own largest indirect group
/// count (`LARP_MESH_EMU_PIPE_TARGETS`, default on; `0` sizes them all by the
/// adaptive target).
fn pipe_targets() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !std::env::var("LARP_MESH_EMU_PIPE_TARGETS")
            .ok()
            .map(|v| v.trim().to_ascii_lowercase())
            .is_some_and(|v| matches!(v.as_str(), "0" | "off" | "false" | "no"))
    })
}

/// Bytes a seen program's window keeps at least, whatever it asked for: a
/// small layout's room for a jump in its group count costs little, while
/// keeping 64-128 MiB rings from flushing every ~10 draws.
const SEEN_FLOOR_BYTES: u64 = 128 << 10;

/// The room a program not sized by its own count gets: the adaptive target
/// and a quarter.
fn global_need() -> u32 {
    let target = ADAPTIVE_MIN_GROUPS.load(Ordering::Relaxed).max(1);
    target.saturating_add(target / 4)
}

/// The groups a program's single-record indirect dispatches are given room
/// for: `1.5x` the most it has asked for and 16 more by default (at least 16
/// groups and [`SEEN_FLOOR_BYTES`]), once the helper has seen it; before, the
/// adaptive target and a quarter.
fn indirect_need(seen: u32, group_bytes: u32) -> u32 {
    if seen == 0 || !pipe_targets() {
        return global_need();
    }
    let most = seen - 1;
    let (mul_override, extra, floor_bytes) = headroom();
    let floor = (floor_bytes / u64::from(group_bytes.max(1))).min(u64::from(MAX_DISPATCH_GROUPS)) as u32;
    let scaled = match mul_override {
        Some(mul) => most.saturating_mul(mul),
        None => most.saturating_add(most / 2),
    };
    scaled.saturating_add(extra).max(floor).clamp(16, MAX_DISPATCH_GROUPS)
}

/// Optional integer multiplier, extra groups and floor (bytes) of a seen
/// program's room: `LARP_MESH_EMU_HEADROOM` (`mul`, `mul,extra` or
/// `mul,extra,floor_mb`). Unset uses `1.5x`, `+16`, `128 KiB`.
fn headroom() -> (Option<u32>, u32, u64) {
    static H: OnceLock<(Option<u32>, u32, u64)> = OnceLock::new();
    *H.get_or_init(|| {
        let raw = std::env::var("LARP_MESH_EMU_HEADROOM").unwrap_or_default();
        let mut it = raw.split(',').map(|s| s.trim().parse::<u32>().ok());
        let mul = it.next().flatten().filter(|&n| n >= 1);
        let extra = it.next().flatten().unwrap_or(16);
        let floor = it.next().flatten().map_or(SEEN_FLOOR_BYTES, |mb| u64::from(mb) << 20);
        (mul, extra, floor)
    })
}

/// By program slot: the room last given (groups), and whether the program
/// once asked for more than that. A program whose count jumped past its room
/// (new content in view) is given the adaptive target's room from then on, as
/// with `LARP_MESH_EMU_PIPE_TARGETS=0`: its groups past the room went undrawn
/// for the few frames until the count came back from the card, once.
struct Rooms {
    given: Box<[AtomicU32]>,
    jumpy: Box<[std::sync::atomic::AtomicBool]>,
    /// The counts of earlier runs ([`ROOMS_FILE`]), as the helper keeps them.
    kept: Box<[AtomicU32]>,
    saved_ms: AtomicU64,
}

/// The counts by program slot kept between runs, in the pipelines' cache
/// folder: a tag, then a little-endian word a slot (the helper's count, with
/// the top bit for a program whose count once jumped past its room).
const ROOMS_FILE: &str = "mesh-emu-rooms-v1.bin";
const ROOMS_TAG: &[u8; 8] = b"MEROOMS1";
const JUMPY_BIT: u32 = 1 << 31;
static ROOM_FLAGS_DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn rooms() -> &'static Rooms {
    static ROOMS: OnceLock<Rooms> = OnceLock::new();
    ROOMS.get_or_init(|| {
        let words = crate::pipeline::cache_dir()
            .and_then(|dir| std::fs::read(dir.join(ROOMS_FILE)).ok())
            .and_then(|bytes| decode_rooms(&bytes))
            .unwrap_or_else(|| vec![0; PIPE_STAT_SLOTS as usize]);
        let known = words.iter().filter(|&&w| w != 0).count();
        if known > 0 {
            tracing::info!(programs = known, "mesh emulation: indirect group counts of earlier runs loaded");
        }
        Rooms {
            given: (0..PIPE_STAT_SLOTS).map(|_| AtomicU32::new(0)).collect(),
            jumpy: words.iter().map(|&w| std::sync::atomic::AtomicBool::new(w & JUMPY_BIT != 0)).collect(),
            kept: words.iter().map(|&w| AtomicU32::new(w & !JUMPY_BIT)).collect(),
            saved_ms: AtomicU64::new(crate::host::now_ms()),
        }
    })
}

fn decode_rooms(bytes: &[u8]) -> Option<Vec<u32>> {
    let body = bytes.strip_prefix(ROOMS_TAG.as_slice())?;
    if body.len() != PIPE_STAT_SLOTS as usize * 4 {
        return None;
    }
    Some(body.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

fn encode_rooms(words: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + words.len() * 4);
    out.extend_from_slice(ROOMS_TAG);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out
}

/// Every 20 s, the counts of this run and earlier ones written back, on a
/// thread of their own, when they changed.
fn maybe_save_rooms() {
    let r = rooms();
    let now = crate::host::now_ms();
    let prev = r.saved_ms.load(Ordering::Relaxed);
    if now < prev.saturating_add(20_000)
        || r.saved_ms.compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed).is_err()
    {
        return;
    }
    let Some(dir) = crate::pipeline::cache_dir() else { return };
    let mut changed = ROOM_FLAGS_DIRTY.swap(false, Ordering::Relaxed);
    let words: Vec<u32> = (0..PIPE_STAT_SLOTS)
        .map(|slot| {
            let i = slot as usize;
            let was = r.kept[i].load(Ordering::Relaxed);
            let now = seen_groups(slot).max(was);
            if now != was {
                r.kept[i].store(now, Ordering::Relaxed);
                changed = true;
            }
            now | if r.jumpy[i].load(Ordering::Relaxed) { JUMPY_BIT } else { 0 }
        })
        .collect();
    if !changed {
        return;
    }
    let path = dir.join(ROOMS_FILE);
    std::thread::spawn(move || {
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&tmp, encode_rooms(&words)).and_then(|()| std::fs::rename(&tmp, &path)).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    });
}

/// The room for the program in `slot` whose helper count is `seen` (this
/// run's, or an earlier run's when larger).
fn room_for(slot: u32, seen: u32, group_bytes: u32) -> u32 {
    let r = rooms();
    let slot = slot.min(PIPE_STAT_SLOTS - 1) as usize;
    let seen = seen.max(r.kept[slot].load(Ordering::Relaxed)).min(MAX_DISPATCH_GROUPS + 1);
    let given = r.given[slot].load(Ordering::Relaxed);
    if seen > 0 && given > 0 && seen - 1 > given && !r.jumpy[slot].swap(true, Ordering::Relaxed) {
        ROOM_FLAGS_DIRTY.store(true, Ordering::Relaxed);
        STATS.jumpy.fetch_add(1, Ordering::Relaxed);
    }
    let need = if r.jumpy[slot].load(Ordering::Relaxed) {
        global_need().max(indirect_need(seen, group_bytes))
    } else {
        indirect_need(seen, group_bytes)
    };
    r.given[slot].store(need, Ordering::Relaxed);
    need
}

/// The windows of a single-record indirect mesh dispatch of the program in
/// `slot`: groups each (within one slab of `capacity` bytes) and how many.
pub(crate) fn indirect_windows(capacity: u64, group_bytes: u32, slot: u32) -> (u32, u32) {
    let full = max_groups_for(capacity, group_bytes);
    if full == 0 {
        return (0, 0);
    }
    let need = room_for(slot, seen_groups(slot), group_bytes).min(MAX_DISPATCH_GROUPS);
    let groups = full.min(need);
    (groups, need.min(MAX_DISPATCH_GROUPS).div_ceil(groups))
}

/// Plans slab barriers and cursor rotation for one wave of emulated mesh draws
/// starting at `start_slab` and consuming `used_count` consecutive slabs
/// (modulo `slabs_len`, capped at `32`).
///
/// Returns `(used_mask, needs_vs_sync, next_slab, next_clean_mask)`:
/// - `used_mask`: bitmask of physical slabs written by CS and read by VS in this wave.
/// - `needs_vs_sync`: `true` iff any slab in `used_mask` was not marked clean in
///   `clean_mask` (first wave on this list or ring rotation wrap-around), requiring
///   a single batched `VS|CS -> CS` barrier over all slabs before Compute.
/// - `next_slab`: cyclic start slab for the following wave on this list.
/// - `next_clean_mask`: clean bitmask after this wave completes (all slabs synced if
///   `needs_vs_sync`, minus `used_mask` which this wave's VS will read).
pub(crate) fn wave_slab_plan(
    start_slab: usize,
    used_count: usize,
    slabs_len: usize,
    clean_mask: u32,
) -> (u32, bool, usize, u32) {
    let n = slabs_len.min(MAX_SLABS);
    if n == 0 || used_count == 0 {
        return (0, false, 0, clean_mask);
    }
    let start = start_slab % n;
    let count = used_count.min(n);
    let mut used_mask = 0u32;
    for k in 0..count {
        used_mask |= 1u32 << ((start + k) % n);
    }
    let all_mask = if n >= 32 { u32::MAX } else { (1u32 << n) - 1 };
    let needs_vs_sync = (used_mask & !clean_mask) != 0;
    let base_clean = if needs_vs_sync { all_mask } else { clean_mask & all_mask };
    let next_clean_mask = base_clean & !used_mask;
    let next_slab = (start + count) % n;
    (used_mask, needs_vs_sync, next_slab, next_clean_mask)
}

/// Places `count` windows of `bytes` each after `cursor` (slab, byte offset)
/// in a wave of `slabs` slabs of `capacity` bytes, writing each window's
/// place into `out`; the cursor after the last, or `None` if they do not fit.
pub(crate) fn place_windows(
    cursor: (usize, u64),
    capacity: u64,
    slabs: usize,
    bytes: u64,
    count: usize,
    out: &mut [(usize, u64)],
) -> Option<(usize, u64)> {
    if bytes == 0 || bytes > capacity || count > out.len() {
        return None;
    }
    let (mut slab, mut off) = cursor;
    for place in out.iter_mut().take(count) {
        if off.checked_add(bytes)? > capacity {
            slab += 1;
            off = 0;
        }
        if slab >= slabs {
            return None;
        }
        *place = (slab, off);
        off = (off + bytes).next_multiple_of(PLACE_ALIGN);
    }
    Some((slab, off))
}

/// Maximum number of mesh threadgroups that fit in a single window of a ring
/// buffer of `capacity` bytes, always reserving 1 trailing group slot as the
/// out-of-bounds trash slot at index `group_limit`.
pub(crate) fn max_groups_for(capacity: u64, group_bytes: u32) -> u32 {
    let gb = u64::from(group_bytes);
    if gb == 0 {
        return 0;
    }
    (capacity / gb)
        .saturating_sub(1)
        .min(u64::from(MAX_DISPATCH_GROUPS)) as u32
}

/// One distinct D3D12 buffer slab inside the multi-slab mesh emulation ring.
/// Rotating across distinct buffer resources with a single batched `VS -> CS`
/// barrier per full rotation reduces GPU pipeline stalls by `N`x while keeping
/// every buffer's Enhanced Barrier state transitions strictly valid.
pub(crate) struct RingSlab {
    pub(crate) resource: ID3D12Resource,
    pub(crate) gpu_va: u64,
}

// SAFETY: `ID3D12Resource` is free-threaded; fields are immutable after creation.
unsafe impl Send for RingSlab {}
// SAFETY: as above.
unsafe impl Sync for RingSlab {}

/// Multi-slab bounded device-local VRAM ring buffer shared across graphics
/// command lists executing sequentially on the direct queue.
pub(crate) struct Ring {
    pub(crate) slabs: Vec<RingSlab>,
    pub(crate) slab_capacity: u64,
    pub(crate) total_capacity: u64,
}

impl Ring {
    fn create() -> Option<Self> {
        let h = host()?;
        let target_mb = ring_budget_mb();
        // Graceful fallback if the requested size cannot be committed on a tight VRAM card.
        let mut try_mb = target_mb;
        loop {
            let count = if strict_windows() { 1 } else { slab_count_override()
                .map_or_else(|| slab_count_for(try_mb), |n| n.min(try_mb.max(1) as usize)) };
            let slab_bytes = ((try_mb << 20) / count as u64).next_multiple_of(64 << 10);
            let mut slabs = Vec::with_capacity(count);
            let mut ok = true;
            for i in 0..count {
                if let Some(resource) = h.uav_buffer(Pool::Bind, slab_bytes) {
                    crate::host::name(&resource, || {
                        format!("mesh emu slab {i}/{count} ({} MiB)", slab_bytes >> 20)
                    });
                    // SAFETY: live D3D12 buffer resource.
                    let gpu_va = unsafe { resource.GetGPUVirtualAddress() };
                    slabs.push(RingSlab { resource, gpu_va });
                } else {
                    ok = false;
                    break;
                }
            }
            if ok && !slabs.is_empty() {
                let total_capacity = slab_bytes * slabs.len() as u64;
                tracing::info!(
                    ring_mb = total_capacity >> 20,
                    slabs = slabs.len(),
                    slab_mb = slab_bytes >> 20,
                    requested_mb = target_mb,
                    "mesh emulation: multi-slab ring buffer allocated"
                );
                return Some(Self {
                    slabs,
                    slab_capacity: slab_bytes,
                    total_capacity,
                });
            }
            drop(slabs);
            if try_mb <= MIN_RING_MB {
                tracing::error!(
                    requested_mb = target_mb,
                    "mesh emulation: failed to allocate VRAM ring buffer"
                );
                return None;
            }
            try_mb = (try_mb / 2).max(MIN_RING_MB);
        }
    }

    /// Acquires the next distinct slab in rotation on `list`.
    ///
    /// When the returned `bool` is `true` (first mesh draw on `list` or full
    /// rotation wrap), the caller MUST emit
    /// `barriers::mesh_emu_before_cs_batch(list, &self.slabs)` before
    /// dispatching Compute so all `N` slabs transition back to UAV write in
    /// one batched barrier. When `false`, the returned slab is already ready
    /// for Compute UAV writes with zero preceding barrier.
    pub(crate) fn acquire_slab(&self, list: &HostList) -> (&RingSlab, bool) {
        if list.first(self.slabs[0].resource.as_raw() as usize) {
            for s in &self.slabs {
                list.keep(&s.resource);
            }
        }
        let cur = list.mesh_emu_cursor();
        let n = self.slabs.len() as u64;
        if cur == u64::MAX || cur >= n {
            list.set_mesh_emu_cursor(1);
            STATS.wrap_barriers.fetch_add(1, Ordering::Relaxed);
            (&self.slabs[0], true)
        } else {
            list.set_mesh_emu_cursor(cur + 1);
            (&self.slabs[cur as usize], false)
        }
    }
}

/// Global VRAM ring buffer, lazily created on the first emulated mesh draw.
pub(crate) fn ring() -> Option<&'static Ring> {
    static RING: OnceLock<Option<Ring>> = OnceLock::new();
    RING.get_or_init(Ring::create).as_ref()
}

// ============================================================================
// Indirect Mesh Helper Compute Shader (`ExecuteIndirect(MESH)`)
// ============================================================================

/// HLSL `cs_5_1` helper shader compiled via `D3DCompile`.
///
/// One lane per source record, or per compatible job in a packed wave.
/// Write a 12-byte dispatch and a 20-byte indexed draw for every window, including
/// inactive records. The draw stream follows the aligned dispatch stream in
/// the same UAV. No root descriptors alias the output.
const INDIRECT_HLSL: &str = r#"
cbuffer Params : register(b0) {
    uint mode;
    uint stride;
    uint records;
    uint args_offset;
    uint has_count;
    uint count_offset;
    uint window_groups;
    uint input_records;
    uint program_slot;
    uint draw_offset;
    uint first_record;
    uint reserved;
};

StructuredBuffer<uint> jobs : register(t2);
StructuredBuffer<uint> src_args : register(t0);
StructuredBuffer<uint> count_buf : register(t1);
RWStructuredBuffer<uint> output_args : register(u0);
// [0] = max_asked_x, [1] = overflow_records, [2] = split_records, [3] = total_groups_asked
RWStructuredBuffer<uint> gpu_stats : register(u2);
// Zero denotes an unseen program; counts are stored plus one.
RWStructuredBuffer<uint> pipe_max : register(u3);

[numthreads(64, 1, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint i = tid.x;
    if (i >= input_records) return;
    uint src = args_offset + i * stride;
    uint counter = count_offset, counted = has_count, ordinal = first_record + i;
    uint cap = window_groups, windows = records, slot = program_slot;
    uint cs = i * windows * 3u, gfx = draw_offset + i * windows * 5u;
    if (mode == 2u) {
        uint j = i * 8u;
        src = jobs[j]; counter = jobs[j+1u]; counted = jobs[j+2u];
        cap = jobs[j+3u]; windows = jobs[j+4u]; slot = jobs[j+5u];
        cs = jobs[j+6u]; gfx = jobs[j+7u]; ordinal = 0u;
    }
    uint raw_x = 0u;
    bool active = true;
    if (counted != 0u) active = ordinal < count_buf[counter >> 2u];
    [branch] if (active) {
        uint at = src >> 2u;
        uint gx = src_args[at];
        if (gx <= 65535u && src_args[at+1u] != 0u && src_args[at+2u] != 0u) raw_x = gx;
    }
    uint was;
    InterlockedMax(pipe_max[slot], raw_x + 1u, was);
    if (raw_x != 0u) {
        InterlockedMax(gpu_stats[0], raw_x, was);
        InterlockedAdd(gpu_stats[3], raw_x, was);
        if (raw_x > cap) InterlockedAdd(gpu_stats[2], 1u, was);
        if (raw_x > windows * cap) InterlockedAdd(gpu_stats[1], 1u, was);
    }
    for (uint w = 0u; w < windows; w++) {
        uint first = w * cap;
        uint n = raw_x > first ? min(raw_x - first, cap) : 0u;
        output_args[cs] = n;
        output_args[cs+1u] = 1u;
        output_args[cs+2u] = 1u;
        output_args[gfx] = n * 384u;
        output_args[gfx+1u] = n > 0u ? 1u : 0u;
        output_args[gfx+2u] = 0u;
        output_args[gfx+3u] = 0u;
        output_args[gfx+4u] = 0u;
        cs += 3u;
        gfx += 5u;
    }
}
"#;

struct IndirectHelper {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    disp_sig: ID3D12CommandSignature,
    draw_sig: ID3D12CommandSignature,
    stats_gpu: ID3D12Resource,
    stats_gpu_va: u64,
    pipe_gpu: ID3D12Resource,
    pipe_gpu_va: u64,
    last_copy_ms: AtomicU64,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for IndirectHelper {}
// SAFETY: as above.
unsafe impl Sync for IndirectHelper {}

fn compile_indirect_helper(device: &ID3D12Device) -> windows::core::Result<(ID3D12RootSignature, ID3D12PipelineState)> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: source and entry strings live through the call; out pointers ours.
    let compiled = unsafe {
        D3DCompile(
            INDIRECT_HLSL.as_ptr().cast(),
            INDIRECT_HLSL.len(),
            s!("mesh_emu_indirect"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = compiled {
        if let Some(errors) = errors {
            // SAFETY: blob's own buffer.
            let text = unsafe {
                std::slice::from_raw_parts(
                    errors.GetBufferPointer().cast::<u8>(),
                    errors.GetBufferSize(),
                )
            };
            tracing::warn!(
                "mesh emulation indirect helper: shader compile failed: {}",
                String::from_utf8_lossy(text)
            );
        }
        return Err(e);
    }
    let code = code.ok_or_else(windows::core::Error::empty)?;
    let root = crate::host::root_signature_from_params(
        device,
        &[
            crate::host::root_param_constants(0, 12),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 1),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 2),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 3),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 2),
        ],
    )?;
    // SAFETY: `code` holds valid DXBC bytes outliving `CreateComputePipelineState`.
    let pso = unsafe {
        let bytes =
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: bytes.as_ptr().cast(),
                BytecodeLength: bytes.len(),
            },
            ..Default::default()
        })?
    };
    Ok((root, pso))
}

fn create_simple_sig(
    device: &ID3D12Device,
    arg_type: D3D12_INDIRECT_ARGUMENT_TYPE,
    stride: u32,
) -> windows::core::Result<ID3D12CommandSignature> {
    let arg = D3D12_INDIRECT_ARGUMENT_DESC {
        Type: arg_type,
        ..Default::default()
    };
    let desc = D3D12_COMMAND_SIGNATURE_DESC {
        ByteStride: stride,
        NumArgumentDescs: 1,
        pArgumentDescs: &arg,
        NodeMask: 0,
    };
    let mut sig: Option<ID3D12CommandSignature> = None;
    // SAFETY: valid single-argument command signature description with no root signature required.
    unsafe { device.CreateCommandSignature(&desc, None, &mut sig)? };
    sig.ok_or_else(windows::core::Error::empty)
}

fn indirect_helper() -> Option<&'static IndirectHelper> {
    static HELPER: OnceLock<Option<IndirectHelper>> = OnceLock::new();
    HELPER
        .get_or_init(|| {
            let h = host()?;
            let (root, pso) = match compile_indirect_helper(&h.device) {
                Ok(pair) => pair,
                Err(e) => {
                    tracing::warn!(error = %e, "mesh emulation: indirect helper PSO failed");
                    return None;
                }
            };
            let disp_sig = create_simple_sig(&h.device, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, 12).ok()?;
            let draw_sig = create_simple_sig(&h.device, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED, 20).ok()?;
            crate::host::name(&pso, || "mesh emu indirect helper".to_owned());
            let stats_gpu = h.uav_buffer(Pool::Bind, 256)?;
            crate::host::name(&stats_gpu, || "mesh emu gpu stats".to_owned());
            // SAFETY: live D3D12 buffer.
            let stats_gpu_va = unsafe { stats_gpu.GetGPUVirtualAddress() };
            let pipe_bytes = u64::from(PIPE_STAT_SLOTS) * 4;
            let pipe_gpu = h.uav_buffer(Pool::Bind, pipe_bytes)?;
            crate::host::name(&pipe_gpu, || "mesh emu group counts by program".to_owned());
            // SAFETY: live D3D12 buffer.
            let pipe_gpu_va = unsafe { pipe_gpu.GetGPUVirtualAddress() };
            Some(IndirectHelper {
                root,
                pso,
                disp_sig,
                draw_sig,
                stats_gpu,
                stats_gpu_va,
                pipe_gpu,
                pipe_gpu_va,
                last_copy_ms: AtomicU64::new(0),
            })
        })
        .as_ref()
}

/// Cached Dispatch (12 B) and Draw (16 B) command signatures for `max == 1`
/// emulated indirect mesh draws (zero Mutex/COM clone overhead per draw).
pub(crate) fn single_indirect_sigs() -> Option<(&'static ID3D12CommandSignature, &'static ID3D12CommandSignature)> {
    let h = indirect_helper()?;
    Some((&h.disp_sig, &h.draw_sig))
}

fn create_stats_readback(device: &ID3D12Device, bytes: u64) -> Option<(ID3D12Resource, usize)> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_READBACK,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut res: Option<ID3D12Resource> = None;
    let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: valid readback buffer description and persistent map for 16-byte stats reads.
    unsafe {
        device
            .CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut res,
            )
            .ok()?;
        let res = res?;
        let range = D3D12_RANGE { Begin: 0, End: bytes as usize };
        res.Map(0, Some(&range), Some(&mut ptr)).ok()?;
        (!ptr.is_null()).then_some((res, ptr as usize))
    }
}

// One outstanding sample. A discarded recording releases the lease without
// publishing. Only the list completion path reads the mapped bytes.
static SAMPLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static GPU_COUNTS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static PROGRAM_COUNTS: [AtomicU32; PIPE_STAT_SLOTS as usize] = [const { AtomicU32::new(0) }; PIPE_STAT_SLOTS as usize];
const SAMPLE_BYTES: u64 = 16 + PIPE_STAT_SLOTS as u64 * 4;

pub(crate) struct Sample {
    buffer: ID3D12Resource,
    address: usize,
}

impl Drop for Sample {
    fn drop(&mut self) {
        SAMPLING.store(false, Ordering::Release);
    }
}

impl Sample {
    pub(crate) fn land(&self) {
        // SAFETY: the host has waited for this list's fence. The mapped resource
        // is owned by this sample and never reused for another recording.
        let words = unsafe {
            std::slice::from_raw_parts(self.address as *const u32, SAMPLE_BYTES as usize / 4)
        };
        for (dst, &word) in GPU_COUNTS.iter().chain(PROGRAM_COUNTS.iter()).zip(words) {
            dst.store(word, Ordering::Relaxed);
        }
    }
}

fn maybe_copy_gpu_stats(list: &HostList, helper: &IndirectHelper) {
    // Often enough that a program asking for more groups than it was given
    // room for has it a few frames later.
    let now = crate::host::now_ms();
    let prev = helper.last_copy_ms.load(Ordering::Relaxed);
    if now < prev.saturating_add(100) {
        return;
    }
    if helper
        .last_copy_ms
        .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    // Check prior readback sample and adaptively escalate split window coverage
    // if any indirect draw exceeded the current target group count.
    maybe_adapt_indirect_splits();
    maybe_save_rooms();
    let Some(h) = crate::host::host() else { return };
    if SAMPLING.swap(true, Ordering::Acquire) {
        return;
    }
    let Some((buffer, address)) = create_stats_readback(&h.device, SAMPLE_BYTES) else {
        SAMPLING.store(false, Ordering::Release);
        return;
    };
    let sample = Box::new(Sample { buffer, address });
    for (src, offset, bytes) in [(&helper.stats_gpu, 0, 16), (&helper.pipe_gpu, 16, SAMPLE_BYTES - 16)] {
        crate::barriers::mesh_emu_stats_copy_before(list, src);
        // SAFETY: static source buffers, non-overlapping destination ranges,
        // and sample ownership transferred to the recording until completion.
        unsafe { list.list().CopyBufferRegion(&sample.buffer, offset, src, 0, bytes) };
        crate::barriers::mesh_emu_stats_copy_after(list, src);
    }
    list.save_mesh_sample(sample);
}

fn seen_groups(slot: u32) -> u32 {
    PROGRAM_COUNTS[slot.min(PIPE_STAT_SLOTS - 1) as usize].load(Ordering::Relaxed)
}

fn maybe_adapt_indirect_splits() {
    let [gpu_max_x, gpu_overflows, _, _] = read_gpu_stats();
    let cur = ADAPTIVE_MIN_GROUPS.load(Ordering::Relaxed);
    let prev_ovf = LAST_OVERFLOWS.load(Ordering::Relaxed);
    let need_bump = gpu_max_x > cur || gpu_overflows > prev_ovf;
    if !need_bump {
        return;
    }
    let next = if gpu_overflows > prev_ovf {
        LAST_OVERFLOWS.store(gpu_overflows, Ordering::Relaxed);
        // Sized by program, a program that asked for more has its own room
        // raised from its count; the target only covers programs not seen yet.
        let grown = if pipe_targets() { cur } else { cur.saturating_mul(2) };
        gpu_max_x
            .saturating_add(256)
            .max(grown)
            .min(MAX_DISPATCH_GROUPS)
    } else {
        gpu_max_x.saturating_add(128).min(MAX_DISPATCH_GROUPS)
    };
    if next > cur
        && ADAPTIVE_MIN_GROUPS
            .compare_exchange(cur, next, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        tracing::info!(
            previous_min_groups = cur,
            new_min_groups = next,
            gpu_max_x,
            gpu_overflows,
            "mesh emulation: raised adaptive indirect split target"
        );
    }
}

fn read_gpu_stats() -> [u32; 4] {
    GPU_COUNTS.each_ref().map(|v| v.load(Ordering::Relaxed))
}

/// Deferred single-record (`max == 1`) helper Compute job queued for
/// wave-batched indirect mesh execution: `splits` windows, each taking one
/// ring slab of the wave.
pub(crate) struct IndirectSingleJob {
    pub(crate) dst_buf: ID3D12Resource,
    pub(crate) dst_va: u64,
    pub(crate) cs_off: u64,
    pub(crate) gfx_off: u64,
    pub(crate) src_va: u64,
    pub(crate) count_va: u64,
    pub(crate) constants: [u32; 12],
    pub(crate) splits: u32,
}

// SAFETY: `ID3D12Resource` is free-threaded.
unsafe impl Send for IndirectSingleJob {}

/// Allocates indirect argument scratch space and prepares parameters for a
/// deferred single-record helper Compute job without dispatching yet.
pub(crate) fn build_indirect_single_job(
    list: &HostList,
    src: (&ID3D12Resource, u64),
    count: Option<(&ID3D12Resource, u64)>,
    stride: u32,
    splits: u32,
    window_groups: u32,
    stat_slot: u32,
) -> Option<IndirectSingleJob> {
    if stride < 12 || !stride.is_multiple_of(4) || window_groups == 0 || !(1..=16).contains(&splits) {
        return None;
    }
    let _helper = indirect_helper()?;
    let (src_va, args_off) = rebase_buffer_va(src.0, src.1, 12)?;
    if list.first(src.0.as_raw() as usize) {
        list.keep(src.0);
    }
    let (count_va, has_count, count_off) = match count {
        Some((buf, off)) => {
            if list.first(buf.as_raw() as usize) {
                list.keep(buf);
            }
            let (va, rel) = rebase_buffer_va(buf, off, 4)?;
            (va, 1u32, rel)
        }
        None => (src_va, 0u32, 0u32),
    };
    let cs_aligned = (u64::from(splits) * 12).next_multiple_of(16);
    let total_bytes = cs_aligned + u64::from(splits) * 20;
    let (dst_buf, dst_base) = list.indirect_slot(total_bytes)?;
    let cs_off = dst_base;
    let gfx_off = dst_base + cs_aligned;
    // SAFETY: live D3D12 buffer.
    let dst_va = unsafe { dst_buf.GetGPUVirtualAddress() };
    let constants = [
        0u32, // mode 0: single-record
        stride,
        splits,
        args_off,
        has_count,
        count_off,
        window_groups,
        1,
        stat_slot.min(PIPE_STAT_SLOTS - 1),
        (cs_aligned / 4) as u32,
        0u32,
        0u32,
    ];
    Some(IndirectSingleJob {
        dst_buf,
        dst_va,
        cs_off,
        gfx_off,
        src_va,
        count_va,
        constants,
        splits,
    })
}

/// Runs a batch of queued `IndirectSingleJob`s under ONE helper root signature
/// and ONE helper PSO bind. The argument buffers it wrote go into `bufs`
/// (their count is returned): the caller orders them before the fetches
/// (`barriers::mesh_emu_wave_begin`).
pub(crate) fn run_indirect_single_batch<'a>(
    list: &HostList,
    jobs: impl IntoIterator<Item = &'a IndirectSingleJob>,
    bufs: &mut [*mut std::ffi::c_void; 16],
) -> Option<usize> {
    let mut dispatches = 0u64;
    let mut iter = jobs.into_iter().peekable();
    if iter.peek().is_none() {
        return Some(0);
    }
    let helper = indirect_helper()?;
    list.note_gpu_work();
    let unique_bufs = bufs;
    let mut unique_len = 0usize;
    // SAFETY: open command list; live helper PSO/root and scratch buffers.
    unsafe {
        let l = &list.list();
        l.SetComputeRootSignature(&helper.root);
        l.SetPipelineState(&helper.pso);
        l.SetComputeRootUnorderedAccessView(4, helper.stats_gpu_va);
        l.SetComputeRootUnorderedAccessView(5, helper.pipe_gpu_va);
        // Root SRVs cannot be indexed by GPU virtual address. Coalesce only
        // records sharing the same argument, counter and output resources.
        while let Some(job) = iter.next() {
            let mut batch = [job; MAX_WAVE_DRAWS];
            let mut n = 1;
            while n < batch.len() && iter.peek().is_some_and(|next| {
                (next.src_va, next.count_va, next.dst_va) == (job.src_va, job.count_va, job.dst_va)
                    && next.gfx_off <= u64::from(u32::MAX)
            }) && job.gfx_off <= u64::from(u32::MAX) {
                batch[n] = iter.next().unwrap();
                n += 1;
            }
            l.SetComputeRootShaderResourceView(1, job.src_va);
            l.SetComputeRootShaderResourceView(2, job.count_va);
            if n > 1 && let Some((_, _, va, ptr)) = list.scratch_words(n * 8) {
                for (i, item) in batch[..n].iter().enumerate() {
                    let c = item.constants;
                    let words = [c[3], c[5], c[4], c[6], c[2], c[8], (item.cs_off / 4) as u32, (item.gfx_off / 4) as u32];
                    std::ptr::copy_nonoverlapping(words.as_ptr().cast::<u8>(), ptr.add(i * 32), 32);
                }
                let mut params = job.constants;
                params[0] = 2;
                params[7] = n as u32;
                l.SetComputeRoot32BitConstants(0, 12, params.as_ptr().cast(), 0);
                l.SetComputeRootUnorderedAccessView(3, job.dst_va);
                l.SetComputeRootShaderResourceView(6, va);
                dispatches += 1;
                l.Dispatch((n as u32).div_ceil(64), 1, 1);
            } else {
                l.SetComputeRootShaderResourceView(6, job.src_va);
                for item in &batch[..n] {
                    l.SetComputeRoot32BitConstants(0, 12, item.constants.as_ptr().cast(), 0);
                    l.SetComputeRootUnorderedAccessView(3, item.dst_va + item.cs_off);
                    dispatches += 1;
                    l.Dispatch(1, 1, 1);
                }
            }
            let raw = job.dst_buf.as_raw();
            if !unique_bufs[..unique_len].contains(&raw) {
                if unique_len == unique_bufs.len() {
                    // More argument buffers than one barrier names: order these now.
                    crate::barriers::clamp_after_batch(list, &unique_bufs[..unique_len]);
                    unique_len = 0;
                }
                unique_bufs[unique_len] = raw;
                unique_len += 1;
            }
        }
    }
    HELPER_DISPATCHES.fetch_add(dispatches, Ordering::Relaxed);
    maybe_copy_gpu_stats(list, helper);
    Some(unique_len)
}

/// Output buffer for record-major execution.
pub(crate) struct PreparedIndirect {
    pub(crate) buf: ID3D12Resource,
    pub(crate) cs_off: u64,
    pub(crate) gfx_off: u64,
}

fn rebase_buffer_va(buf: &ID3D12Resource, offset: u64, bytes: u64) -> Option<(u64, u32)> {
    // SAFETY: live D3D12 buffer.
    let base = unsafe { buf.GetGPUVirtualAddress() };
    if base == 0 || !base.is_multiple_of(4) || !offset.is_multiple_of(4) {
        return None;
    }
    let end = offset.checked_add(bytes)?;
    match (end <= u64::from(u32::MAX)).then_some(end) {
        Some(_) => Some((base, offset as u32)),
        None => Some((base.checked_add(offset)?, 0)),
    }
}

/// Each record starts at group zero and has its own complete set of windows.
///
/// Replaces the list's compute root signature and PSO (caller must invalidate
/// `self.host_pipeline` and `self.host_roots[1]`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_records(
    list: &HostList,
    src: (&ID3D12Resource, u64),
    count: Option<(&ID3D12Resource, u64)>,
    stride: u32,
    splits: u32,
    window_groups: u32,
    stat_slot: u32,
    records: u32,
    first_record: u32,
) -> Option<PreparedIndirect> {
    if stride < 12 || !stride.is_multiple_of(4) || splits == 0 || window_groups == 0 {
        return None;
    }
    let helper = indirect_helper()?;
    let span = u64::from(records.checked_sub(1)?) * u64::from(stride) + 12;
    if span > u64::from(u32::MAX) || records > 64 { return None; }
    let (src_va, args_off) = rebase_buffer_va(src.0, src.1, span)?;
    if list.first(src.0.as_raw() as usize) { list.keep(src.0); }
    if let Some((buf, _)) = count && list.first(buf.as_raw() as usize) { list.keep(buf); }
    let (count_va, has_count, count_off) = match count {
        Some((buf, off)) => {
            let (va, rel) = rebase_buffer_va(buf, off, 4)?;
            (va, 1u32, rel)
        }
        None => (src_va, 0u32, 0u32),
    };
    let slots = u64::from(splits) * u64::from(records);
    let cs_bytes = slots * 12;
    let gfx_bytes = slots * 20;
    let cs_aligned = cs_bytes.next_multiple_of(16);
    let total_bytes = cs_aligned.checked_add(gfx_bytes)?;
    let (dst_buf, dst_base) = list.indirect_slot(total_bytes)?;
    let cs_off = dst_base;
    let gfx_off = dst_base + cs_aligned;
    // SAFETY: live D3D12 buffer.
    let dst_va = unsafe { dst_buf.GetGPUVirtualAddress() };
    let constants = [
        0u32, // independent records
        stride,
        splits,
        args_off,
        has_count,
        count_off,
        window_groups,
        records,
        stat_slot.min(PIPE_STAT_SLOTS - 1),
        (cs_aligned / 4) as u32,
        first_record,
        0u32,
    ];
    list.note_gpu_work();
    // SAFETY: open command list; live helper PSO/root and scratch buffers.
    unsafe {
        let l = &list.list();
        l.SetComputeRootSignature(&helper.root);
        l.SetPipelineState(&helper.pso);
        l.SetComputeRoot32BitConstants(0, 12, constants.as_ptr().cast(), 0);
        l.SetComputeRootShaderResourceView(1, src_va);
        l.SetComputeRootShaderResourceView(2, count_va);
        l.SetComputeRootUnorderedAccessView(3, dst_va + cs_off);
        l.SetComputeRootUnorderedAccessView(4, helper.stats_gpu_va);
        l.SetComputeRootUnorderedAccessView(5, helper.pipe_gpu_va);
        l.SetComputeRootShaderResourceView(6, src_va);
        l.Dispatch(1, 1, 1);
    }
    HELPER_DISPATCHES.fetch_add(1, Ordering::Relaxed);
    crate::barriers::clamp_after(list, &dst_buf);
    maybe_copy_gpu_stats(list, helper);
    Some(PreparedIndirect {
        buf: dst_buf,
        cs_off,
        gfx_off,
    })
}

// ============================================================================
// Runtime Instrumentation & Telemetry
// ============================================================================

static HELPER_DISPATCHES: AtomicU64 = AtomicU64::new(0);
static RING_BARRIERS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum FlushReason {
    RingFull = 0,
    MaxDraws = 1,
    NonMeshDraw = 2,
    Dispatch = 3,
    Targets = 4,
    ViewportScissor = 5,
    FixedState = 6,
    CloseOrOther = 7,
}

static FLUSH_REASONS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static WAVE_VS_SYNCS: AtomicU64 = AtomicU64::new(0);
static WAVE_VS_SKIPPED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn note_flush_reason(reason: FlushReason) {
    FLUSH_REASONS[reason as usize].fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_wave_sync(synced: bool) {
    if synced {
        WAVE_VS_SYNCS.fetch_add(1, Ordering::Relaxed);
    } else {
        WAVE_VS_SKIPPED.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn note_ring_barrier() {
    RING_BARRIERS.fetch_add(1, Ordering::Relaxed);
}

struct Stats {
    direct_calls: AtomicU64,
    direct_groups: AtomicU64,
    direct_splits: AtomicU64,
    direct_max_groups: AtomicU32,
    indirect_single_calls: AtomicU64,
    indirect_multi_calls: AtomicU64,
    indirect_max_records: AtomicU32,
    wrap_barriers: AtomicU64,
    unbatched: AtomicU64,
    jumpy: AtomicU64,
    waves_flushed: AtomicU64,
    wave_draws: AtomicU64,
    dropped: AtomicU64,
    last_log_ms: AtomicU64,
}

static STATS: Stats = Stats {
    direct_calls: AtomicU64::new(0),
    direct_groups: AtomicU64::new(0),
    direct_splits: AtomicU64::new(0),
    direct_max_groups: AtomicU32::new(0),
    indirect_single_calls: AtomicU64::new(0),
    indirect_multi_calls: AtomicU64::new(0),
    indirect_max_records: AtomicU32::new(0),
    wrap_barriers: AtomicU64::new(0),
    unbatched: AtomicU64::new(0),
    jumpy: AtomicU64::new(0),
    waves_flushed: AtomicU64::new(0),
    wave_draws: AtomicU64::new(0),
    dropped: AtomicU64::new(0),
    last_log_ms: AtomicU64::new(0),
};

pub(crate) fn note_wave(draws: usize) {
    STATS.waves_flushed.fetch_add(1, Ordering::Relaxed);
    STATS.wave_draws.fetch_add(draws as u64, Ordering::Relaxed);
}

pub(crate) fn note_direct(groups: u32, windows: u32) {
    STATS.direct_calls.fetch_add(1, Ordering::Relaxed);
    STATS.direct_groups.fetch_add(u64::from(groups), Ordering::Relaxed);
    if windows > 1 {
        STATS.direct_splits.fetch_add(1, Ordering::Relaxed);
    }
    STATS.direct_max_groups.fetch_max(groups, Ordering::Relaxed);
    maybe_log_stats();
}

pub(crate) fn note_indirect(max_records: u32) {
    if max_records <= 1 {
        STATS.indirect_single_calls.fetch_add(1, Ordering::Relaxed);
    } else {
        STATS.indirect_multi_calls.fetch_add(1, Ordering::Relaxed);
    }
    STATS.indirect_max_records.fetch_max(max_records, Ordering::Relaxed);
    maybe_log_stats();
}

/// A mesh draw recorded outside the wave batch (split windows or multi-record).
pub(crate) fn note_unbatched() {
    STATS.unbatched.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_dropped() {
    STATS.dropped.fetch_add(1, Ordering::Relaxed);
}

fn maybe_log_stats() {
    let now = crate::host::now_ms();
    let prev = STATS.last_log_ms.load(Ordering::Relaxed);
    if now < prev.saturating_add(5_000) {
        return;
    }
    if STATS
        .last_log_ms
        .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let direct_calls = STATS.direct_calls.swap(0, Ordering::Relaxed);
    let direct_groups = STATS.direct_groups.swap(0, Ordering::Relaxed);
    let direct_splits = STATS.direct_splits.swap(0, Ordering::Relaxed);
    let direct_max = STATS.direct_max_groups.swap(0, Ordering::Relaxed);
    let ind_single = STATS.indirect_single_calls.swap(0, Ordering::Relaxed);
    let ind_multi = STATS.indirect_multi_calls.swap(0, Ordering::Relaxed);
    let ind_max_rec = STATS.indirect_max_records.swap(0, Ordering::Relaxed);
    let wraps = STATS.wrap_barriers.swap(0, Ordering::Relaxed);
    let unbatched = STATS.unbatched.swap(0, Ordering::Relaxed);
    let waves = STATS.waves_flushed.swap(0, Ordering::Relaxed);
    let wave_draws = STATS.wave_draws.swap(0, Ordering::Relaxed);
    let dropped = STATS.dropped.swap(0, Ordering::Relaxed);
    if direct_calls == 0 && ind_single == 0 && ind_multi == 0 && dropped == 0 {
        return;
    }
    let (cap_mb, slabs) = ring().map_or((0, 0), |r| (r.total_capacity >> 20, r.slabs.len()));
    let [gpu_max_x, gpu_overflows, gpu_splits, gpu_total_groups] = read_gpu_stats();
    let avg_wave = if waves > 0 {
        (wave_draws as f64) / (waves as f64)
    } else {
        0.0
    };
    let f_ring = FLUSH_REASONS[FlushReason::RingFull as usize].swap(0, Ordering::Relaxed);
    let f_max = FLUSH_REASONS[FlushReason::MaxDraws as usize].swap(0, Ordering::Relaxed);
    let f_non = FLUSH_REASONS[FlushReason::NonMeshDraw as usize].swap(0, Ordering::Relaxed);
    let f_disp = FLUSH_REASONS[FlushReason::Dispatch as usize].swap(0, Ordering::Relaxed);
    let f_rtv = FLUSH_REASONS[FlushReason::Targets as usize].swap(0, Ordering::Relaxed);
    let f_vp = FLUSH_REASONS[FlushReason::ViewportScissor as usize].swap(0, Ordering::Relaxed);
    let f_fix = FLUSH_REASONS[FlushReason::FixedState as usize].swap(0, Ordering::Relaxed);
    let f_cls = FLUSH_REASONS[FlushReason::CloseOrOther as usize].swap(0, Ordering::Relaxed);
    let vs_syncs = WAVE_VS_SYNCS.swap(0, Ordering::Relaxed);
    let vs_skipped = WAVE_VS_SKIPPED.swap(0, Ordering::Relaxed);
    tracing::info!(
        ring_mb = cap_mb,
        slabs,
        waves,
        avg_wave = format_args!("{avg_wave:.2}"),
        vs_syncs,
        vs_skipped,
        flushes = format_args!("ring={f_ring},max={f_max},non={f_non},disp={f_disp},rtv={f_rtv},vp={f_vp},fix={f_fix},cls={f_cls}"),
        direct_calls,
        direct_groups,
        direct_splits,
        direct_max,
        indirect_single = ind_single,
        indirect_multi = ind_multi,
        indirect_max_records = ind_max_rec,
        wrap_barriers = wraps,
        ring_barriers = RING_BARRIERS.swap(0, Ordering::Relaxed),
        helper_dispatches = HELPER_DISPATCHES.swap(0, Ordering::Relaxed),
        unbatched,
        jumpy_programs = STATS.jumpy.load(Ordering::Relaxed),
        dropped,
        gpu_indirect_max_x = gpu_max_x,
        gpu_indirect_splits = gpu_splits,
        gpu_indirect_overflows = gpu_overflows,
        gpu_indirect_groups_total = gpu_total_groups,
        "mesh emulation: 5s activity summary"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_pack_into_slabs_in_order_and_never_overlap() {
        let mut out = [(0usize, 0u64); 16];
        // Three 3 MiB windows in 8 MiB slabs: two in the first, one in the next.
        let mib = 1u64 << 20;
        let end = place_windows((0, 0), 8 * mib, 4, 3 * mib, 3, &mut out).unwrap();
        assert_eq!(&out[..3], &[(0, 0), (0, 3 * mib), (1, 0)]);
        assert_eq!(end, (1, 3 * mib));
        // Offsets are 256-byte aligned after odd sizes.
        let end = place_windows((0, 0), 8 * mib, 1, 1000, 2, &mut out).unwrap();
        assert_eq!(&out[..2], &[(0, 0), (0, 1024)]);
        assert_eq!(end, (0, 2048));
        // A window larger than a slab, or past the last slab, does not fit.
        assert!(place_windows((0, 0), 8 * mib, 4, 9 * mib, 1, &mut out).is_none());
        assert!(place_windows((3, 6 * mib), 8 * mib, 4, 3 * mib, 1, &mut out).is_none());
        assert!(place_windows((0, 0), 8 * mib, 2, 8 * mib, 3, &mut out).is_none());
        // Exactly full slabs fit.
        assert_eq!(place_windows((0, 0), 8 * mib, 2, 8 * mib, 2, &mut out), Some((1, 8 * mib)));
    }

    #[test]
    fn wave_slab_rotation_eliminates_inter_wave_vs_barriers_until_wrap() {
        let mut cursor = 0usize;
        let mut clean = 0u32;
        let mut syncs = 0u32;
        // 16 single-slab waves in a 16-slab ring: only Wave 0 syncs; Waves 1..15 skip VS->CS.
        for wave in 0..16 {
            let (used, need_sync, next_cursor, next_clean) = wave_slab_plan(cursor, 1, 16, clean);
            assert_eq!(used, 1u32 << wave);
            assert_eq!(need_sync, wave == 0);
            syncs += u32::from(need_sync);
            cursor = next_cursor;
            clean = next_clean;
        }
        assert_eq!(syncs, 1);
        assert_eq!(cursor, 0);
        assert_eq!(clean, 0);
        // Wave 16 wraps to slab 0 and triggers one batched sync, refilling clean for slabs 1..15.
        let (used, need_sync, next_cursor, next_clean) = wave_slab_plan(cursor, 2, 16, clean);
        assert_eq!(used, 0b11);
        assert!(need_sync);
        assert_eq!(next_cursor, 2);
        assert_eq!(next_clean, 0xFFFC);
        // Wave 17 uses slabs 2..4 (all clean) -> zero VS->CS sync!
        let (used2, need_sync2, next_cursor2, next_clean2) = wave_slab_plan(next_cursor, 3, 16, next_clean);
        assert_eq!(used2, 0b1_1100);
        assert!(!need_sync2);
        assert_eq!(next_cursor2, 5);
        assert_eq!(next_clean2, 0xFFE0);
    }

    #[test]
    fn programs_seen_get_room_for_headroom_and_unseen_the_target() {
        // Unseen: the adaptive target and a quarter.
        assert_eq!(indirect_need(0, 36_864), 1023 + 255);
        // Seen with none or few groups: at least 16 groups, and 128 KiB.
        assert_eq!(indirect_need(1, 36_864), 16);
        assert_eq!(indirect_need(5, 36_864), 22);
        assert_eq!(indirect_need(1, 2_560), 51);
        // Seen with many: 1.5x and 16 more, up to the dispatch limit.
        assert_eq!(indirect_need(3079, 36_864), 3078 + 3078 / 2 + 16);
        assert_eq!(indirect_need(60_000, 36_864), MAX_DISPATCH_GROUPS);
        assert_eq!(stat_slot("0000000000004001"), 1);
        let words: Vec<u32> = (0..PIPE_STAT_SLOTS).map(|i| i ^ JUMPY_BIT).collect();
        assert_eq!(decode_rooms(&encode_rooms(&words)), Some(words));
        assert_eq!(decode_rooms(b"MEROOMS1short"), None);
        // A program that asked past its room keeps the adaptive target's from then on.
        let slot = PIPE_STAT_SLOTS - 2;
        assert_eq!(room_for(slot, 11, 36_864), 31);
        assert_eq!(room_for(slot, 11, 36_864), 31);
        assert_eq!(room_for(slot, 501, 36_864), 1023 + 255);
        assert_eq!(room_for(slot, 2, 36_864), 1023 + 255);
        assert!(stat_slot("not hex") < PIPE_STAT_SLOTS);
    }

    #[test]
    fn indirect_windows_keep_headroom_over_the_target() {
        let mib = 1u64 << 20;
        // A small layout: the target and a quarter, not the whole slab.
        assert_eq!(indirect_window_groups(16 * mib, 2560), 1023 + 255);
        // A large one: the whole slab.
        assert_eq!(indirect_window_groups(8 * mib, 36864), max_groups_for(8 * mib, 36864));
    }

    #[test]
    fn ring_budget_defaults_and_clamps_safely() {
        assert_eq!(parse_ring_budget_mb(None, None), 192);
        assert_eq!(parse_ring_budget_mb(None, Some(16 << 30)), 256);
        // An 8 GiB card reports about 7 GiB, a 6 GiB one about 5.2 (16 x 8 MiB slabs).
        assert_eq!(parse_ring_budget_mb(None, Some(7152 << 20)), 192);
        assert_eq!(parse_ring_budget_mb(None, Some(5098 << 20)), 128);
        assert_eq!(parse_ring_budget_mb(None, Some(3400 << 20)), 32);
        assert_eq!(parse_ring_budget_mb(Some(""), Some(16 << 30)), 256);
        assert_eq!(parse_ring_budget_mb(Some("0"), Some(16 << 30)), 256);
        assert_eq!(parse_ring_budget_mb(Some("2"), Some(16 << 30)), 8);
        assert_eq!(parse_ring_budget_mb(Some("128"), Some(6 << 30)), 128);
        assert_eq!(parse_ring_budget_mb(Some("99999"), None), 512);
        assert_eq!(slab_count_for(256), 24);
        assert_eq!(slab_count_for(192), 24);
        assert_eq!(slab_count_for(128), 16);
        assert_eq!(slab_count_for(64), 8);
        assert_eq!(slab_count_for(32), 4);
        assert_eq!(slab_count_for(16), 2);
        assert_eq!(slab_count_for(8), 1);
        assert_eq!(parse_slab_count(Some("24")), Some(24));
        assert_eq!(parse_slab_count(Some("99")), Some(MAX_SLABS));
        assert_eq!(parse_slab_count(Some("0")), None);
    }

    #[test]
    fn max_groups_always_reserves_trash_slot_and_caps_at_65535() {
        // Worst-case 36 KiB per group in 64 MiB: 67,108,864 / 36,864 = 1,820 -> 1,819 usable + 1 trash.
        let cap64 = 64u64 << 20;
        assert_eq!(max_groups_for(cap64, 36_864), 1_819);
        assert!(u64::from(1_819u32 + 1) * 36_864 <= cap64);
        // Minimum 2,560 bytes per group in 64 MiB: 26,214 -> 26,213 usable + 1 trash.
        assert_eq!(max_groups_for(cap64, 2_560), 26_213);
        // Tiny group size in huge ring caps cleanly at D3D12's 65,535 limit.
        assert_eq!(max_groups_for(512u64 << 20, 2_560), 65_535);
        assert_eq!(max_groups_for(cap64, 0), 0);
        assert_eq!(max_groups_for(1024, 36_864), 0);
    }

    #[test]
    fn indirect_splits_scale_with_window_capacity() {
        assert_eq!(parse_indirect_splits(None, 100, 3_078), 31);
        assert_eq!(parse_indirect_splits(None, 65_535, 1_023), 1);
        assert_eq!(parse_indirect_splits(None, 2_047, 1_023), 1);
        assert_eq!(parse_indirect_splits(None, 1_023, 1_023), 1);
        assert_eq!(parse_indirect_splits(None, 681, 1_023), 2);
        assert_eq!(parse_indirect_splits(None, 454, 1_023), 3);
        assert_eq!(parse_indirect_splits(None, 454, 2_048), 5);
        assert_eq!(parse_indirect_splits(Some("6"), 454, 1_023), 6);
        assert_eq!(parse_indirect_splits(Some("16"), 65_535, 1_023), 1);
    }

    #[test]
    fn record_windows_round_trip_after_graphics_fence() {
        let Some(h) = crate::host::offline_host() else {
            eprintln!("no D3D12 adapter for indirect round trip");
            return;
        };
        let list = h.new_list().expect("graphics list");
        let input = [99u32, 67, 0, 0, 3078, 1, 1, 0, 65535, 1, 1, 0, 32, 0, 1, 0, 1234, 1, 1];
        let (buf, ptr) = list.upload(h, size_of_val(&input) as u64).unwrap();
        // SAFETY: the upload allocation holds the entire input until completion.
        unsafe { std::ptr::copy_nonoverlapping(input.as_ptr().cast::<u8>(), ptr, size_of_val(&input)) };
        let cap = 226u32;
        let splits = MAX_DISPATCH_GROUPS.div_ceil(cap);
        let p = prepare_records(&list, (&buf, 16), Some((&buf, 4)), 16, splits, cap, 12, 4, 64).unwrap();
        let bytes = p.gfx_off - p.cs_off + 4 * u64::from(splits) * 20;
        let (back, address) = create_stats_readback(&h.device, bytes).unwrap();
        // SAFETY: both buffers remain live, with the entire argument range allocated.
        unsafe {
            list.list().ResourceBarrier(&[crate::host::transition(&p.buf,
                D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.list().CopyBufferRegion(&back, 0, &p.buf, p.cs_off, bytes);
        }
        list.close();
        h.execute(&[&list]);
        // SAFETY: execute waited for the graphics fence and back remains mapped.
        let words = unsafe { std::slice::from_raw_parts(address as *const u32, bytes as usize / 4) };
        for (r, total) in [3078u32, 65535, 0, 0].into_iter().enumerate() {
            let mut sum = 0;
            for w in 0..splits {
                let slot = r * splits as usize + w as usize;
                let n = total.saturating_sub(w * cap).min(cap);
                let g = ((p.gfx_off - p.cs_off) / 4) as usize + slot * 5;
                assert_eq!(&words[slot * 3..slot * 3 + 3], &[n, 1, 1]);
                assert_eq!(&words[g..g + 5], &[n * 384, u32::from(n != 0), 0, 0, 0]);
                sum += words[slot * 3];
            }
            assert_eq!(sum, total);
        }
        eprintln!("D3D12 indirect round trip: 3078 + 65535 groups, empty and masked records verified");
    }

    #[test]
    fn indirect_helper_compiles_and_creates_pso_on_real_d3d12_device() {
        let Some(h) = crate::host::offline_host() else {
            return;
        };
        let (root, pso) = compile_indirect_helper(&h.device)
            .expect("indirect helper CS should compile and create PSO");
        let _ = (root, pso);
    }

    #[test]
    fn passthrough_vs_creates_on_real_d3d12_device() {
        use larp_shader::emit::mesh_emu;
        let Some(h) = crate::host::offline_host() else { return };
        let vs_bytes = mesh_emu::passthrough_smoke_vs();
        // Build root signature with register space 1 for t240 matching passthrough_vs.
        let srv_param = D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                    ShaderRegister: u32::from(mesh_emu::SLOT),
                    RegisterSpace: 1,
                    Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_VERTEX,
        };
        let rs_desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
            Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
            Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                    NumParameters: 1,
                    pParameters: &srv_param,
                    NumStaticSamplers: 0,
                    pStaticSamplers: std::ptr::null(),
                    Flags: D3D12_ROOT_SIGNATURE_FLAG_DENY_HULL_SHADER_ROOT_ACCESS
                        | D3D12_ROOT_SIGNATURE_FLAG_DENY_DOMAIN_SHADER_ROOT_ACCESS
                        | D3D12_ROOT_SIGNATURE_FLAG_DENY_GEOMETRY_SHADER_ROOT_ACCESS
                        | D3D12_ROOT_SIGNATURE_FLAG_DENY_PIXEL_SHADER_ROOT_ACCESS,
                },
            },
        };
        let vs_root: ID3D12RootSignature = unsafe {
            let mut blob = None;
            D3D12SerializeVersionedRootSignature(&rs_desc, &mut blob, None)
                .expect("serialize vs root");
            let blob = blob.unwrap();
            let slice =
                std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            h.device
                .CreateRootSignature(0, slice)
                .expect("create vs root")
        };
        let mut pso_desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: unsafe { std::mem::transmute_copy(&vs_root) },
            VS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: vs_bytes.as_ptr().cast(),
                BytecodeLength: vs_bytes.len(),
            },
            SampleMask: u32::MAX,
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            DSVFormat: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_D32_FLOAT,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        pso_desc.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
        pso_desc.RasterizerState.CullMode = D3D12_CULL_MODE_BACK;
        pso_desc.RasterizerState.DepthClipEnable = true.into();
        let _vs_pso: ID3D12PipelineState = unsafe {
            h.device
                .CreateGraphicsPipelineState(&pso_desc)
                .expect("passthrough VS graphics PSO should create cleanly on D3D12")
        };
        std::mem::forget(pso_desc.pRootSignature);
    }
}
