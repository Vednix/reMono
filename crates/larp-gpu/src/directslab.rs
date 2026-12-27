//! Sub-allocator for small (`<= 48 KiB`) buffer-object copies in `4 MiB` slabs
//! aligned to `1536` bytes (`LARP_DIRECT_SLAB`, default ON).
//!
//! D3D12 committed and placed buffers round every resource up to 64 KiB. Dense
//! scenes hold thousands of 2–8 KiB buffer objects (`Shadow::uploaded_copy`),
//! wasting 300–470+ MiB of 64 KiB alignment padding inside `Pool::Copies`.
//!
//! Packing eligible buffers into shared `4 MiB` buffers aligned to
//! `ALIGN = 1536 = LCM(512, 256, 16, 12, 8, 4, 2, 1)` simultaneously satisfies:
//! - 256-byte CBV alignment,
//! - 512-byte placed-footprint texture-copy alignment,
//! - 12-byte (`R32G32B32`) typed views, and
//! - 16-byte / 4-byte structured and raw views.
//!
//! Two lifetime-separated pools are maintained:
//! - `PoolKind::UploadedDirect`: CPU-mapped `D3D12_HEAP_TYPE_GPU_UPLOAD` slabs
//!   (used when `LARP_OBJECT_DIRECT` and GPU upload heaps are available); reused
//!   slices are zero-initialized on the CPU with `_mm_sfence()`.
//! - `PoolKind::UploadedDefault`: device-local `D3D12_HEAP_TYPE_DEFAULT` slabs
//!   (used on GPUs without ReBAR / `GPU_UPLOAD` or when direct upload backs off);
//!   reused slices are zero-initialized on the copy queue via
//!   `crate::ownedslab::queue_zero_at` before first use.
//!
//! Each slice carries an `Arc<DirectLease>` held by both its `Shadow` and every
//! descriptor slot (`HostHeap::kept`) viewing it. Dropping the final lease
//! retires the slice behind `host::started() + 1` so no in-flight or unsubmitted
//! command list can ever alias a reused range. Empty slabs are released back to
//! D3D12 outside all pool locks.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

/// Alignment of every slice base offset and length:
/// `LCM(512, 256, 16, 12, 8, 4, 2, 1) = 1536` bytes.
pub(crate) const ALIGN: u64 = 1536;

/// Size of each backing committed buffer (`4 MiB`, exact multiple of 64 KiB).
const SLAB_SIZE: u64 = 4 << 20;

/// Largest usable extent inside a slab that is an exact multiple of [`ALIGN`].
const USABLE: u64 = (SLAB_SIZE / ALIGN) * ALIGN;

/// Largest title buffer eligible for sub-allocation (`48 KiB = 32 * 1536`).
/// Larger buffers already achieve >= 75% efficiency in their own 64 KiB unit.
pub(crate) const MAX_SLICE: u64 = 48 << 10;

// `memory.rs` builds page-wide views (`>= 64 KiB`) with resource base 0.
const _: () = assert!(MAX_SLICE < crate::pager::PAGE as u64);

const SLAB_GROWTH_SLACK: u64 = 32 << 20;
const SLAB_CAP_MIN: u64 = 64 << 20;
const SLAB_CAP_MAX: u64 = 256 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PoolKind {
    UploadedDirect,
    UploadedDefault,
}

/// `[live_slabs, slab_bytes, live_slices, slice_bytes]`.
static STATS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

#[allow(dead_code)]
pub(crate) fn stats() -> [u64; 4] {
    std::array::from_fn(|i| STATS[i].load(Ordering::Relaxed))
}

pub(crate) fn parse_enabled(raw: Option<&str>) -> bool {
    !matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_enabled(std::env::var("LARP_DIRECT_SLAB").ok().as_deref());
        tracing::info!(
            on,
            "card memory: 1536-byte sub-allocated 4 MiB copy slabs {} (LARP_DIRECT_SLAB)",
            if on { "on" } else { "off" }
        );
        on
    })
}

fn slab_cap(card_budget: u64) -> u64 {
    if card_budget == 0 {
        SLAB_CAP_MAX
    } else {
        (card_budget / 16).clamp(SLAB_CAP_MIN, SLAB_CAP_MAX)
    }
}

fn may_grow_slab(live_slice_bytes: u64, slab_bytes: u64, card_budget: u64, over_budget: bool) -> bool {
    let next = slab_bytes.saturating_add(SLAB_SIZE);
    if over_budget || next > slab_cap(card_budget) {
        return false;
    }
    next <= live_slice_bytes.saturating_mul(2).saturating_add(SLAB_GROWTH_SLACK)
}

#[derive(Default)]
struct FreeRuns {
    spans: BTreeMap<u64, u64>,
    bytes: u64,
}

impl FreeRuns {
    fn take(&mut self, len: u64) -> Option<u64> {
        let (&at, &span_len) = self.spans.iter().find(|&(_, &n)| n >= len)?;
        self.spans.remove(&at);
        if span_len > len {
            self.spans.insert(at + len, span_len - len);
        }
        self.bytes -= len;
        Some(at)
    }

    fn give(&mut self, mut at: u64, mut len: u64) {
        let added = len;
        if let Some((&prev_at, &prev_len)) = self.spans.range(..at).next_back()
            && prev_at + prev_len == at
        {
            self.spans.remove(&prev_at);
            at = prev_at;
            len += prev_len;
        }
        if let Some(&next_len) = self.spans.get(&(at + len)) {
            self.spans.remove(&(at + len));
            len += next_len;
        }
        self.spans.insert(at, len);
        self.bytes += added;
    }
}

#[derive(Default)]
struct SlabRanges {
    bump: u64,
    free: FreeRuns,
    live: u32,
    retiring: u32,
}

impl SlabRanges {
    fn free_bytes(&self) -> u64 {
        USABLE.saturating_sub(self.bump).saturating_add(self.free.bytes)
    }

    fn can_fit(&self, len: u64) -> bool {
        self.bump + len <= USABLE || self.free.spans.values().any(|&n| n >= len)
    }

    fn take(&mut self, len: u64) -> Option<(u64, bool)> {
        let slice = if let Some(at) = self.free.take(len) {
            (at, true)
        } else if self.bump + len <= USABLE {
            let at = self.bump;
            self.bump += len;
            (at, false)
        } else {
            return None;
        };
        self.live += 1;
        Some(slice)
    }

    fn retire(&mut self) {
        self.live -= 1;
        self.retiring += 1;
    }

    fn reclaim(&mut self, item: &Retired) -> bool {
        self.retiring -= 1;
        self.free.give(item.offset, item.len);
        self.live == 0 && self.retiring == 0
    }
}

struct BackingSlab {
    buffer: ID3D12Resource,
    /// Non-null only for `PoolKind::UploadedDirect` (`GPU_UPLOAD` write-combined mapping).
    data: *mut u8,
    gpu: u64,
}

// SAFETY: D3D12 resources are free-threaded; each live slice owns an exclusively
// disjoint byte range inside the persistent write-combined mapping.
unsafe impl Send for BackingSlab {}

struct Slab<B> {
    backing: B,
    ranges: SlabRanges,
}

struct Retired {
    slab_id: u64,
    offset: u64,
    len: u64,
    retired_at: u64,
}

impl Retired {
    fn ready(&self, finished: u64) -> bool {
        self.retired_at <= finished
    }
}

struct SlabPool<B> {
    next_id: u64,
    slabs: BTreeMap<u64, Slab<B>>,
    retired: VecDeque<Retired>,
    live_slice_bytes: u64,
    slab_bytes: u64,
}

impl<B> SlabPool<B> {
    const fn new() -> Self {
        Self {
            next_id: 1,
            slabs: BTreeMap::new(),
            retired: VecDeque::new(),
            live_slice_bytes: 0,
            slab_bytes: 0,
        }
    }

    fn retire(&mut self, item: Retired) {
        self.live_slice_bytes = self.live_slice_bytes.saturating_sub(item.len);
        if let Some(slab) = self.slabs.get_mut(&item.slab_id) {
            slab.ranges.retire();
            self.retired.push_back(item);
        }
    }

    fn drain_retired(&mut self, finished: u64, dropped: &mut Vec<Slab<B>>) {
        if self.retired.is_empty() {
            return;
        }
        for _ in 0..self.retired.len() {
            let item = self.retired.pop_front().expect("queued slab slice");
            if !item.ready(finished) {
                self.retired.push_back(item);
                continue;
            }
            let empty = self
                .slabs
                .get_mut(&item.slab_id)
                .is_some_and(|slab| slab.ranges.reclaim(&item));
            if empty && let Some(slab) = self.slabs.remove(&item.slab_id) {
                self.slab_bytes = self.slab_bytes.saturating_sub(SLAB_SIZE);
                dropped.push(slab);
            }
        }
    }

    /// Picks the fullest fitting slab so sparser slabs drain and return to D3D12.
    fn pick_fullest_slab(&self, alloc_len: u64) -> Option<u64> {
        self.slabs
            .iter()
            .filter(|(_, slab)| slab.ranges.free_bytes() >= alloc_len && slab.ranges.can_fit(alloc_len))
            .min_by_key(|(id, slab)| (slab.ranges.free_bytes(), **id))
            .map(|(&id, _)| id)
    }

    fn insert_and_take(&mut self, backing: B, alloc_len: u64) -> (u64, u64) {
        let id = self.next_id;
        self.next_id += 1;
        let mut ranges = SlabRanges::default();
        let (offset, _) = ranges.take(alloc_len).expect("fresh slab fits <= MAX_SLICE");
        self.slabs.insert(id, Slab { backing, ranges });
        self.slab_bytes = self.slab_bytes.saturating_add(SLAB_SIZE);
        self.live_slice_bytes = self.live_slice_bytes.saturating_add(alloc_len);
        (id, offset)
    }
}

impl SlabPool<BackingSlab> {
    fn try_take(&mut self, alloc_len: u64) -> Option<(u64, u64, ID3D12Resource, *mut u8, u64, bool)> {
        let slab_id = self.pick_fullest_slab(alloc_len)?;
        let slab = self.slabs.get_mut(&slab_id)?;
        let (offset, needs_zero) = slab.ranges.take(alloc_len)?;
        self.live_slice_bytes = self.live_slice_bytes.saturating_add(alloc_len);
        let BackingSlab { buffer, data, gpu } = &slab.backing;
        let ptr = if data.is_null() {
            std::ptr::null_mut()
        } else {
            // SAFETY: `offset + alloc_len <= USABLE <= SLAB_SIZE`.
            unsafe { data.add(offset as usize) }
        };
        Some((slab_id, offset, buffer.clone(), ptr, *gpu + offset, needs_zero))
    }
}

static UPLOADED_DIRECT: Mutex<SlabPool<BackingSlab>> = Mutex::new(SlabPool::new());
static UPLOADED_DEFAULT: Mutex<SlabPool<BackingSlab>> = Mutex::new(SlabPool::new());

fn pool_for(kind: PoolKind) -> &'static Mutex<SlabPool<BackingSlab>> {
    match kind {
        PoolKind::UploadedDirect => &UPLOADED_DIRECT,
        PoolKind::UploadedDefault => &UPLOADED_DEFAULT,
    }
}

fn release_slabs(slabs: Vec<Slab<BackingSlab>>) -> u64 {
    let count = slabs.len() as u64;
    if count != 0 {
        let bytes = count * SLAB_SIZE;
        STATS[0].fetch_sub(count, Ordering::Relaxed);
        STATS[1].fetch_sub(bytes, Ordering::Relaxed);
        drop(slabs);
        bytes
    } else {
        0
    }
}

/// Owned lease for one 1536-byte aligned slice inside a `4 MiB` slab.
/// Retained by both the `Shadow` and every `HostHeap::kept` slot viewing it.
pub(crate) struct DirectLease {
    kind: PoolKind,
    slab_id: u64,
    offset: u64,
    alloc_len: u64,
}

impl Drop for DirectLease {
    fn drop(&mut self) {
        STATS[2].fetch_sub(1, Ordering::Relaxed);
        STATS[3].fetch_sub(self.alloc_len, Ordering::Relaxed);
        // Retire behind `started() + 1` so an unsubmitted command list that
        // already recorded references to this slice cannot alias a reuse.
        let retired_at = crate::host::started().saturating_add(1);
        let mut pool = pool_for(self.kind).lock().unwrap_or_else(|e| e.into_inner());
        pool.retire(Retired {
            slab_id: self.slab_id,
            offset: self.offset,
            len: self.alloc_len,
            retired_at,
        });
    }
}

/// Successful sub-allocation from [`alloc_direct`] or [`alloc_default`].
pub(crate) struct SliceAlloc {
    pub(crate) buffer: ID3D12Resource,
    /// Non-null for `PoolKind::UploadedDirect`, null for `PoolKind::UploadedDefault`.
    pub(crate) map: *mut u8,
    pub(crate) gpu: u64,
    pub(crate) base_offset: u64,
    pub(crate) alloc_len: u64,
    pub(crate) lease: Arc<DirectLease>,
}

fn zero_wc(ptr: *mut u8, len: usize) {
    // SAFETY: caller owns an exclusively disjoint mapped write-combined slice.
    unsafe {
        std::ptr::write_bytes(ptr, 0, len);
        #[cfg(target_arch = "x86_64")]
        std::arch::x86_64::_mm_sfence();
    }
}

fn alloc_from(kind: PoolKind, len: u64) -> Option<SliceAlloc> {
    if !enabled() || len == 0 || len > MAX_SLICE {
        return None;
    }
    let alloc_len = len.next_multiple_of(ALIGN);
    let finished = crate::host::finished();
    let mut dropped = Vec::new();
    let (existing, can_grow) = {
        let mut pool = pool_for(kind).lock().unwrap_or_else(|e| e.into_inner());
        pool.drain_retired(finished, &mut dropped);
        if let Some(hit) = pool.try_take(alloc_len) {
            (Some(hit), false)
        } else {
            let (budget, over) = crate::cardmem::figures().map_or((0, false), |f| (f.budget, f.over_budget()));
            let allow = may_grow_slab(pool.live_slice_bytes, pool.slab_bytes, budget, over);
            (None, allow)
        }
    };
    release_slabs(dropped);

    if let Some((slab_id, base_offset, buffer, map, gpu, needs_zero)) = existing {
        if needs_zero {
            match kind {
                PoolKind::UploadedDirect if !map.is_null() => zero_wc(map, alloc_len as usize),
                PoolKind::UploadedDefault => crate::ownedslab::queue_zero_at(&buffer, base_offset, alloc_len),
                _ => {}
            }
        }
        STATS[2].fetch_add(1, Ordering::Relaxed);
        STATS[3].fetch_add(alloc_len, Ordering::Relaxed);
        return Some(SliceAlloc {
            buffer,
            map,
            gpu,
            base_offset,
            alloc_len,
            lease: Arc::new(DirectLease { kind, slab_id, offset: base_offset, alloc_len }),
        });
    }

    if !can_grow {
        return None;
    }

    let host = crate::host::host()?;
    let (buffer, data) = match kind {
        PoolKind::UploadedDirect => {
            if !crate::cardmem::direct_upload_pressure_ok(SLAB_SIZE) {
                return None;
            }
            host.card_mapped_buffer_as(crate::hostmem::Pool::Copies, SLAB_SIZE, true)?
        }
        PoolKind::UploadedDefault => (host.uav_buffer(crate::hostmem::Pool::Copies, SLAB_SIZE)?, std::ptr::null_mut()),
    };
    // SAFETY: live D3D12 buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    let out_buf = buffer.clone();
    let (slab_id, base_offset) = {
        let mut pool = pool_for(kind).lock().unwrap_or_else(|e| e.into_inner());
        pool.insert_and_take(BackingSlab { buffer, data, gpu }, alloc_len)
    };
    STATS[0].fetch_add(1, Ordering::Relaxed);
    STATS[1].fetch_add(SLAB_SIZE, Ordering::Relaxed);
    STATS[2].fetch_add(1, Ordering::Relaxed);
    STATS[3].fetch_add(alloc_len, Ordering::Relaxed);
    let map = if data.is_null() {
        std::ptr::null_mut()
    } else {
        // SAFETY: fresh slab base_offset == 0 < SLAB_SIZE.
        unsafe { data.add(base_offset as usize) }
    };
    Some(SliceAlloc {
        buffer: out_buf,
        map,
        gpu: gpu + base_offset,
        base_offset,
        alloc_len,
        lease: Arc::new(DirectLease { kind, slab_id, offset: base_offset, alloc_len }),
    })
}

/// Allocates a `1536`-byte aligned CPU-mapped `GPU_UPLOAD` slice (`<= 48 KiB`).
pub(crate) fn alloc_direct(len: u64) -> Option<SliceAlloc> {
    alloc_from(PoolKind::UploadedDirect, len)
}

/// Allocates a `1536`-byte aligned device-local `DEFAULT` slice (`<= 48 KiB`).
pub(crate) fn alloc_default(len: u64) -> Option<SliceAlloc> {
    alloc_from(PoolKind::UploadedDefault, len)
}

/// Drains fence-completed slices and drops empty `4 MiB` slabs outside all locks.
/// Returns total backing bytes reclaimed.
pub(crate) fn reclaim() -> u64 {
    let finished = crate::host::finished();
    let mut dropped = Vec::new();
    for kind in [PoolKind::UploadedDirect, PoolKind::UploadedDefault] {
        if let Ok(mut pool) = pool_for(kind).try_lock() {
            pool.drain_retired(finished, &mut dropped);
        }
    }
    release_slabs(dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn align_1536_satisfies_all_d3d12_alignments() {
        for a in [1u64, 2, 4, 8, 12, 16, 256, 512] {
            assert_eq!(ALIGN % a, 0, "ALIGN={ALIGN} must be divisible by {a}");
        }
        assert_eq!(MAX_SLICE % ALIGN, 0);
        assert!(USABLE <= SLAB_SIZE && SLAB_SIZE - USABLE < ALIGN);
    }

    #[test]
    fn free_runs_coalesce_and_reuse_freed_spans() {
        let mut runs = FreeRuns::default();
        runs.give(ALIGN, ALIGN);
        runs.give(ALIGN * 3, ALIGN);
        assert_eq!(runs.spans.len(), 2);
        // Bridging middle span merges all three into one contiguous run.
        runs.give(ALIGN * 2, ALIGN);
        assert_eq!(runs.spans.len(), 1);
        assert_eq!(runs.bytes, ALIGN * 3);
        assert_eq!(runs.take(ALIGN * 3), Some(ALIGN));
        assert!(runs.spans.is_empty());
        assert_eq!(runs.bytes, 0);
    }

    #[test]
    fn fullest_slab_drains_sparse_slab_on_retire() {
        let mut pool = SlabPool::<u32>::new();
        let (s1, o1) = pool.insert_and_take(1, ALIGN * 2);
        let (s2, o2) = pool.insert_and_take(2, ALIGN * 4);
        assert_eq!((s1, o1, s2, o2), (1, 0, 2, 0));
        // Slab 2 is fuller (4*ALIGN used vs 2*ALIGN), so next fit picks Slab 2.
        assert_eq!(pool.pick_fullest_slab(ALIGN), Some(2));
        // Retire Slab 1's single slice; once fence completes, Slab 1 is dropped.
        pool.retire(Retired { slab_id: 1, offset: 0, len: ALIGN * 2, retired_at: 10 });
        let mut dropped = Vec::new();
        pool.drain_retired(9, &mut dropped);
        assert!(dropped.is_empty());
        pool.drain_retired(10, &mut dropped);
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].backing, 1);
        assert_eq!(pool.slabs.len(), 1);
    }

    #[test]
    fn slab_cap_and_growth_gate_bound_fragmentation() {
        assert_eq!(slab_cap(512 << 20), SLAB_CAP_MIN);
        assert_eq!(slab_cap(4 << 30), SLAB_CAP_MAX);
        assert_eq!(slab_cap(16 << 30), SLAB_CAP_MAX);
        assert!(!may_grow_slab(16 << 20, 16 << 20, 8 << 30, true));
        assert!(may_grow_slab(16 << 20, 32 << 20, 8 << 30, false));
        // Beyond 2*live + 32 MiB slack -> refused to prevent fragmentation growth.
        assert!(!may_grow_slab(4 << 20, 40 << 20, 16 << 30, false));
    }

    #[test]
    fn switch_defaults_on_and_honors_off_values() {
        assert!(parse_enabled(None));
        assert!(parse_enabled(Some("1")));
        assert!(parse_enabled(Some("on")));
        assert!(!parse_enabled(Some("0")));
        assert!(!parse_enabled(Some("off")));
        assert!(!parse_enabled(Some("false")));
    }
}
