//! Host copies of memory the GPU owns outside the title's alias pool
//! (`crate::shadow`'s owned copies), placed in heaps shared by many.
//!
//! Local copies use producer-segregated reusable heaps (GPU-owned vs uploaded
//! buffers). Each placed buffer attaches a private COM tag that retires its
//! slab slot through `crate::host::retire` on final release so a reused range
//! is never cleared while an in-flight submission may still read it. Reused
//! ranges receive a GPU zero-fill on the copy queue before any upload or shader
//! read. Shared buffers, direct `GPU_UPLOAD` slabs, and the opt-out path place
//! into fresh ranges. Larger copies (`> LARGEST`) and failed placements fall
//! back to committed buffers. Growth stays bounded by twice live bytes plus
//! [`SLACK`] ([`may_grow`]).

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_GPU_UPLOAD, D3D12_RANGE, ID3D12Heap, ID3D12Resource,
};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface};

/// Legacy, shared, and direct heap capacity.
const HEAP: u64 = 16 << 20;
/// Smaller direct `GPU_UPLOAD` slab capacity on tight-budget (`< 10 GiB`) GPUs.
const DIRECT_HEAP_TIGHT: u64 = 8 << 20;
/// The largest copy placed: one heap holds at least several of them.
const LARGEST: u64 = 1 << 20;
/// A buffer's placement alignment.
const ALIGN: u64 = 1 << 16;
/// What the heaps kept may hold past twice the copies alive.
const SLACK: u64 = 64 << 20;

/// The bytes of copies placed and alive, of heaps reserved while creating, and
/// of heaps currently kept.
#[derive(Default)]
struct Counts {
    live: AtomicU64,
    reserved: AtomicU64,
    kept: AtomicU64,
}

static COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    reserved: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};

/// A heap's share of `Counts::reserved` and `Counts::kept`, released when the
/// heap is dropped after its last copy and turn as active heap are over.
struct Book {
    counts: &'static Counts,
    capacity: u64,
    published: bool,
}

impl Drop for Book {
    fn drop(&mut self) {
        self.counts.reserved.fetch_sub(self.capacity, Relaxed);
        if self.published {
            self.counts.kept.fetch_sub(self.capacity, Relaxed);
        }
    }
}

/// Only bump placements are charged to the shadow. Reusable slots are charged
/// to the resource via [`SlotTag`], covering descriptor and command-list pins.
pub(crate) struct Placed {
    book: Option<Arc<Book>>,
    bytes: u64,
}

impl Drop for Placed {
    fn drop(&mut self) {
        if let Some(book) = &self.book {
            book.counts.live.fetch_sub(self.bytes, Relaxed);
        }
    }
}

/// Where in a heap of `capacity` bytes whose next free offset is `next` a
/// buffer of `size` bytes goes; `None` if it does not fit.
fn fit(next: u64, size: u64, capacity: u64) -> Option<(u64, u64)> {
    let at = next.checked_next_multiple_of(ALIGN)?;
    let end = at.checked_add(size.checked_next_multiple_of(ALIGN)?)?;
    (end <= capacity).then_some((at, end))
}

/// Whether one more heap of `capacity` bytes may be made for a copy of `size`
/// bytes, given `live` bytes of copies alive and `kept` bytes of heaps kept or
/// reserved.
fn may_grow(live: u64, kept: u64, size: u64, capacity: u64) -> bool {
    kept.saturating_add(capacity)
        <= live
            .saturating_add(size)
            .saturating_mul(2)
            .saturating_add(SLACK)
}

/// The bump heap placed into now, and its next free offset.
struct Now<H> {
    heap: H,
    next: u64,
    capacity: u64,
    last_used: u64,
    book: Arc<Book>,
}

/// Legacy bump-only slab pool (used for shared buffers, direct GPU_UPLOAD
/// slabs, and when slot reuse is opted out).
struct Slabs<H> {
    counts: &'static Counts,
    now: Option<Now<H>>,
}

impl<H> Slabs<H> {
    const fn new(counts: &'static Counts) -> Self {
        Self { counts, now: None }
    }
}

impl<H: Clone> Slabs<H> {
    fn place(&mut self, size: u64, capacity: u64, make: impl FnOnce(u64) -> Option<H>) -> Option<(H, u64, Placed)> {
        if size == 0 || size > LARGEST {
            return None;
        }
        let bytes = size.next_multiple_of(ALIGN);
        let counts = self.counts;
        if let Some(n) = self.now.as_mut()
            && let Some((at, end)) = fit(n.next, bytes, n.capacity)
        {
            n.next = end;
            n.last_used = crate::host::moment();
            counts.live.fetch_add(bytes, Relaxed);
            let placed = Placed { book: Some(n.book.clone()), bytes };
            return Some((n.heap.clone(), at, placed));
        }
        self.now = None;
        if !may_grow(counts.live.load(Relaxed), counts.reserved.load(Relaxed), bytes, capacity) {
            return None;
        }
        let heap = make(capacity)?;
        counts.reserved.fetch_add(capacity, Relaxed);
        counts.kept.fetch_add(capacity, Relaxed);
        let book = Arc::new(Book { counts, capacity, published: true });
        let (at, end) = fit(0, bytes, capacity)?;
        counts.live.fetch_add(bytes, Relaxed);
        let placed = Placed { book: Some(book.clone()), bytes };
        self.now = Some(Now {
            heap: heap.clone(),
            next: end,
            capacity,
            last_used: crate::host::moment(),
            book,
        });
        Some((heap, at, placed))
    }
}

fn trim_idle<H>(slabs: &Mutex<Slabs<H>>, idle: impl Fn(u64) -> bool) -> u64 {
    let Ok(mut guard) = slabs.try_lock() else {
        return 0;
    };
    let drop_now = guard.now.as_ref().is_some_and(|n| idle(n.last_used));
    let gone = drop_now.then(|| guard.now.take()).flatten();
    let bytes = gone.as_ref().map_or(0, |n| n.capacity);
    drop(guard);
    drop(gone);
    bytes
}

// Separate heap types have distinct budgets and mapping requirements.
static SHARED_COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    reserved: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};
static DIRECT_COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    reserved: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};
static SLABS: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs::new(&COUNTS));
static SHARED: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs::new(&SHARED_COUNTS));
static DIRECT_SLABS: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs::new(&DIRECT_COUNTS));

#[derive(Clone, Copy, PartialEq, Eq)]
enum PoolKind {
    Owned = 0,
    OwnedL0 = 1,
    Uploaded = 2,
    UploadedL0 = 3,
}

struct ReuseHeap<H> {
    id: u64,
    heap: H,
    size: u64,
    zeroed_hwm: u64,
    free: BTreeMap<u64, u64>,
    live_bytes: u64,
    free_bytes: u64,
    empty_since: Option<u64>,
    _book: Book,
}

impl<H> ReuseHeap<H> {
    fn candidate(&self, bytes: u64, can_zero: bool) -> Option<u64> {
        if self.size - self.zeroed_hwm >= bytes {
            return Some(self.zeroed_hwm);
        }
        if !can_zero {
            return None;
        }
        self.free.iter().find_map(|(&at, &len)| (len >= bytes).then_some(at))
    }

    fn take(&mut self, offset: u64, bytes: u64) -> bool {
        let needs_zero = offset < self.zeroed_hwm;
        if needs_zero {
            let len = self.free.remove(&offset).unwrap();
            if len > bytes {
                self.free.insert(offset + bytes, len - bytes);
            }
        } else {
            self.zeroed_hwm += bytes;
        }
        self.empty_since = None;
        self.live_bytes += bytes;
        self.free_bytes -= bytes;
        needs_zero
    }

    fn give(&mut self, mut offset: u64, bytes: u64) {
        let mut len = bytes;
        if let Some((&at, &prev)) = self.free.range(..offset).next_back()
            && at + prev == offset
        {
            self.free.remove(&at);
            offset = at;
            len += prev;
        }
        if let Some(next) = self.free.remove(&(offset + len)) {
            len += next;
        }
        self.free.insert(offset, len);
        self.live_bytes -= bytes;
        self.free_bytes += bytes;
        if self.live_bytes == 0 {
            self.empty_since = Some(crate::host::moment());
        }
    }
}

struct ReuseSlabs<H> {
    pools: Mutex<[Vec<ReuseHeap<H>>; 4]>,
    counts: &'static Counts,
    over_budget: fn() -> bool,
}

static REUSE_SLABS: ReuseSlabs<ID3D12Heap> = ReuseSlabs::new(&COUNTS, tight_over_budget);

fn over_budget() -> bool {
    crate::cardmem::figures().is_some_and(|f| f.over_budget())
}

fn tight_over_budget() -> bool {
    crate::cardmem::tight_budget() && over_budget()
}

fn reuse_capacity(tight: bool) -> u64 {
    if tight { 4 << 20 } else { 8 << 20 }
}

// Refusing a slab sends each buffer to a separate committed allocation,
// which costs more VRAM than growing a small slab even under tight pressure.
fn growth_allowed(explicit: bool, cap: u64, may_grow_card: impl FnOnce(u64) -> bool) -> bool {
    !explicit || may_grow_card(cap)
}

impl<H> ReuseSlabs<H> {
    const fn new(counts: &'static Counts, over_budget: fn() -> bool) -> Self {
        Self { pools: Mutex::new([Vec::new(), Vec::new(), Vec::new(), Vec::new()]), counts, over_budget }
    }

    fn sweep(&self, idle: impl Fn(u64) -> bool) -> u64 {
        let mut gone = Vec::new();
        let Ok(mut pools) = self.pools.try_lock() else {
            return 0;
        };
        for pool in pools.iter_mut() {
            gone.extend(pool.extract_if(.., |h| h.empty_since.is_some_and(&idle)));
        }
        let bytes: u64 = gone.iter().map(|h| h.size).sum();
        drop(pools);
        drop(gone);
        bytes
    }
}

impl<H: Clone> ReuseSlabs<H> {
    fn allocate(
        &'static self,
        pool: PoolKind,
        size: u64,
        capacity: u64,
        can_zero: bool,
        allow: impl FnOnce(u64) -> bool,
        make: impl FnOnce(u64) -> Option<H>,
    ) -> Option<Slot<H>> {
        if size == 0 || size > LARGEST {
            return None;
        }
        let bytes = size.next_multiple_of(ALIGN);
        let counts = self.counts;
        let place = |heaps: &mut Vec<ReuseHeap<H>>| {
            let (h, offset) = heaps
                .iter_mut()
                .filter(|h| h.free_bytes >= bytes)
                .filter_map(|h| h.candidate(bytes, can_zero).map(|at| (h, at)))
                .min_by_key(|(h, _)| h.free_bytes)?;
            let needs_zero = h.take(offset, bytes);
            counts.live.fetch_add(bytes, Relaxed);
            Some(Slot { slabs: self, pool, heap: h.heap.clone(), heap_id: h.id, offset, bytes, needs_zero })
        };
        let mut pools = self.pools.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = place(&mut pools[pool as usize]) {
            return Some(hit);
        }
        if !may_grow(counts.live.load(Relaxed), counts.reserved.load(Relaxed), bytes, capacity)
            || !allow(capacity)
        {
            return None;
        }
        counts.reserved.fetch_add(capacity, Relaxed);
        let mut book = Book { counts, capacity, published: false };
        drop(pools);
        let heap = make(capacity)?;
        let mut pools = self.pools.lock().unwrap_or_else(|e| e.into_inner());
        let heaps = &mut pools[pool as usize];
        if let Some(hit) = place(heaps) {
            drop(pools);
            drop(heap);
            return Some(hit);
        }
        counts.kept.fetch_add(capacity, Relaxed);
        book.published = true;
        heaps.push(ReuseHeap {
            id: crate::host::fresh_id(),
            heap,
            size: capacity,
            zeroed_hwm: 0,
            free: BTreeMap::new(),
            live_bytes: 0,
            free_bytes: capacity,
            empty_since: None,
            _book: book,
        });
        place(heaps)
    }
}

/// Moved into the COM tag on success. Failed resource creation returns the
/// reservation synchronously. The heap reference outlives the return.
struct Slot<H: 'static> {
    slabs: &'static ReuseSlabs<H>,
    pool: PoolKind,
    heap: H,
    heap_id: u64,
    offset: u64,
    bytes: u64,
    needs_zero: bool,
}

impl<H> Drop for Slot<H> {
    fn drop(&mut self) {
        let mut pools = self.slabs.pools.lock().unwrap_or_else(|e| e.into_inner());
        let heaps = &mut pools[self.pool as usize];
        let Some(index) = heaps.iter().position(|h| h.id == self.heap_id) else {
            return;
        };
        heaps[index].give(self.offset, self.bytes);
        self.slabs.counts.live.fetch_sub(self.bytes, Relaxed);
        if heaps[index].live_bytes != 0 {
            return;
        }
        let other = heaps.iter().position(|h| h.id != self.heap_id && h.live_bytes == 0);
        let gone = other.is_some().then(|| heaps.swap_remove(index));
        drop(pools);
        drop(gone);
        if !(self.slabs.over_budget)() {
            return;
        }
        // Reclaim the last empty spare when tight and over budget, querying
        // cardmem outside the pool lock to preserve lock ordering.
        let mut pools = self.slabs.pools.lock().unwrap_or_else(|e| e.into_inner());
        let heaps = &mut pools[self.pool as usize];
        let spare = heaps.iter().position(|h| h.live_bytes == 0).map(|i| heaps.swap_remove(i));
        drop(pools);
        drop(spare);
    }
}

const SLOT_TAG_GUID: GUID = GUID::from_u128(0x5a91_6b22_1939_4f86_a8da_561b_e265_cd84);

#[repr(C)]
struct SlotTag<H: 'static> {
    methods: &'static IUnknown_Vtbl,
    refs: AtomicU32,
    slot: Slot<H>,
}

impl<H: Send + Sync> SlotTag<H> {
    const METHODS: IUnknown_Vtbl = IUnknown_Vtbl {
        QueryInterface: Self::query,
        AddRef: Self::add_ref,
        Release: Self::release,
    };

    fn unknown(slot: Slot<H>) -> IUnknown {
        let tag = Box::new(Self { methods: &Self::METHODS, refs: AtomicU32::new(1), slot });
        // SAFETY: repr(C) with the IUnknown vtable first, one owned reference.
        unsafe { IUnknown::from_raw(Box::into_raw(tag).cast()) }
    }

    unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        use windows::Win32::Foundation::{E_NOINTERFACE, E_POINTER, S_OK};
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: the caller supplies a live tag and interface pointers.
        unsafe {
            if !iid.is_null() && *iid == IUnknown::IID {
                Self::add_ref(this);
                *out = this;
                return S_OK;
            }
            *out = std::ptr::null_mut();
        }
        E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        // SAFETY: a live tag of this vtable's type.
        unsafe { &*this.cast::<Self>() }.refs.fetch_add(1, Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        // SAFETY: this call consumes one owned tag reference.
        let left = unsafe { &*this.cast::<Self>() }.refs.fetch_sub(1, AcqRel) - 1;
        if left == 0 {
            // SAFETY: last reference to the Box allocated by unknown.
            let tag = unsafe { Box::from_raw(this.cast::<Self>()) };
            // Slot owns both the range and the heap. Retire behind in-flight
            // submissions so a future GPU clear never races with active reads.
            crate::host::retire(tag.slot);
        }
        left
    }
}

static ZERO_SOURCE: OnceLock<Option<ID3D12Resource>> = OnceLock::new();
static PENDING_ZEROS: Mutex<Vec<(ID3D12Resource, u64, u64)>> = Mutex::new(Vec::new());
static ZEROS_WAITING: AtomicBool = AtomicBool::new(false);

pub(crate) fn zero_source() -> Option<&'static ID3D12Resource> {
    ZERO_SOURCE
        .get_or_init(|| crate::host::host()?.uav_buffer(crate::hostmem::Pool::Copies, LARGEST))
        .as_ref()
}

fn queue_zero<T: Clone>(pending: &Mutex<Vec<(T, u64, u64)>>, waiting: &AtomicBool, needs_zero: bool, dst: &T, size: u64) {
    if needs_zero {
        let mut queue = pending.lock().unwrap_or_else(|e| e.into_inner());
        queue.push((dst.clone(), 0, size));
        waiting.store(true, Release);
    }
}

pub(crate) fn queue_zero_at(dst: &ID3D12Resource, offset: u64, size: u64) {
    let mut queue = PENDING_ZEROS.lock().unwrap_or_else(|e| e.into_inner());
    queue.push((dst.clone(), offset, size));
    ZEROS_WAITING.store(true, Release);
}

pub(crate) fn zeros_waiting() -> bool {
    ZEROS_WAITING.load(Acquire)
}

pub(crate) fn take_pending_zeros() -> Vec<(ID3D12Resource, u64, u64)> {
    let mut queue = PENDING_ZEROS.lock().unwrap_or_else(|e| e.into_inner());
    ZEROS_WAITING.store(false, Release);
    std::mem::take(&mut *queue)
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    crate::perf_flags::env_bool(&ON, "LARP_COPY_SLAB", "owned-copy slab heaps")
}

fn reuse_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    crate::perf_flags::env_bool(&ON, "LARP_COPY_SLAB_REUSE", "reuse freed copy-slab slots")
}

fn budget_gate_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = match std::env::var("LARP_COPY_SLAB_BUDGET").ok().as_deref().map(str::trim) {
            Some(v) if v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("yes") => true,
            Some(v) if v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("no") => false,
            _ => crate::cardmem::tight_budget() || crate::cardmem::effective_budget().is_some_and(|b| b < (10 << 30)),
        };
        tracing::info!(on, "perf: gate copy-slab heap growth on card budget (LARP_COPY_SLAB_BUDGET)");
        on
    })
}

pub(crate) fn log_mode() {
    enabled();
    reuse_enabled();
    budget_gate_enabled();
}

/// Called by the once-per-second host sweep to release empty idle slabs back
/// to D3D12. External resource references retain their heap via `SlotTag` or
/// `poolheap::hold`. Returns bytes of slabs reclaimed.
pub(crate) fn sweep() -> u64 {
    if !enabled() {
        return 0;
    }
    let Some(f) = crate::cardmem::figures() else {
        return 0;
    };
    let (ms, frames) = if f.over_budget() {
        (1_000, 30)
    } else if (f.budget != 0 && f.used > f.target()) || crate::cardmem::proactive_trim_needed(f) {
        (3_000, 90)
    } else {
        (10_000, 300)
    };
    let idle = |stamp| crate::host::long_ago(stamp, ms, frames);
    let mut reclaimed = if reuse_enabled() {
        REUSE_SLABS.sweep(|stamp| f.over_budget() || idle(stamp))
    } else {
        trim_idle(&SLABS, idle)
    };
    reclaimed = reclaimed.saturating_add(trim_idle(&DIRECT_SLABS, idle));
    reclaimed
}

/// Immediately release idle empty copy slabs (called before swap-chain resize
/// or on warm/critical VRAM trim) and return total bytes reclaimed.
pub(crate) fn sweep_now() -> u64 {
    if !enabled() {
        return 0;
    }
    let mut reclaimed = if reuse_enabled() {
        REUSE_SLABS.sweep(|_| true)
    } else {
        trim_idle(&SLABS, |_| true)
    };
    reclaimed = reclaimed.saturating_add(trim_idle(&DIRECT_SLABS, |_| true));
    reclaimed
}

/// `LARP_REMONO_OBJECT_DIRECT_SLAB` (default ON): sub-allocate small
/// (`<= 1 MiB`) `LARP_OBJECT_DIRECT=1` buffer-object copies from 16 MiB
/// `D3D12_HEAP_TYPE_GPU_UPLOAD` slabs instead of calling synchronous
/// `CreateCommittedResource` on `larp-list` during high-speed streaming.
pub(crate) fn opt_object_direct_slab() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = match std::env::var("LARP_REMONO_OBJECT_DIRECT_SLAB") {
            Ok(v) => {
                let s = v.trim();
                !(s == "0"
                    || s.eq_ignore_ascii_case("false")
                    || s.eq_ignore_ascii_case("off")
                    || s.eq_ignore_ascii_case("no"))
            }
            Err(_) => true,
        };
        tracing::info!(
            enabled = on,
            "reMono (LARP_REMONO_OBJECT_DIRECT_SLAB): pool small GPU_UPLOAD buffer-object copies in 16 MiB slabs"
        );
        on
    })
}

/// A fresh range for an owned copy (bump fallback), or None to commit on its own.
pub(crate) fn place(size: u64) -> Option<(ID3D12Heap, u64, Placed)> {
    SLABS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .place(size, HEAP, |cap| make(false, cap))
}

fn reuse_buffer(size: u64, pool: PoolKind) -> Option<(ID3D12Resource, Placed)> {
    let host = crate::host::host()?;
    let tight = crate::cardmem::tight_budget();
    let spill_l0 = (crate::cardmem::ultra_tight_budget() || crate::cardmem::copies_cap_explicit())
        && !crate::host::is_uma()
        && crate::cardmem::should_spill_copies_l0(size);
    // Keep local VRAM and PC RAM (L0) reuse pools strictly segregated so an
    // L0 spill request never silently takes a local VRAM slot (or vice versa).
    let placed_pool = match (pool, spill_l0) {
        (PoolKind::Owned | PoolKind::OwnedL0, true) => PoolKind::OwnedL0,
        (PoolKind::Owned | PoolKind::OwnedL0, false) => PoolKind::Owned,
        (PoolKind::Uploaded | PoolKind::UploadedL0, true) => PoolKind::UploadedL0,
        (PoolKind::Uploaded | PoolKind::UploadedL0, false) => PoolKind::Uploaded,
    };
    let slot = REUSE_SLABS.allocate(
        placed_pool,
        size,
        reuse_capacity(tight),
        !matches!(ZERO_SOURCE.get(), Some(None)),
        |cap| spill_l0 || growth_allowed(budget_gate_enabled(), cap, crate::cardmem::may_grow),
        |cap| make(spill_l0, cap),
    )?;
    let needs_zero = slot.needs_zero;
    if needs_zero {
        zero_source()?;
    }
    let buffer = match placed_pool {
        PoolKind::Owned | PoolKind::OwnedL0 => host.owned_title_buffer(size, Some((&slot.heap, slot.offset)))?,
        PoolKind::Uploaded | PoolKind::UploadedL0 => host.uav_buffer_from(&slot.heap, slot.offset, size)?,
    };
    let unknown = SlotTag::unknown(slot);
    // SAFETY: the resource retains the tag through its final COM release.
    if let Err(error) = unsafe { buffer.SetPrivateDataInterface(&SLOT_TAG_GUID, &unknown) } {
        std::mem::forget(unknown);
        tracing::warn!(%error, "copy slab tag refused, retiring slot permanently");
        return None;
    }
    queue_zero(&PENDING_ZEROS, &ZEROS_WAITING, needs_zero, &buffer, size);
    crate::host::note_buffer("unordered access", &buffer, size);
    Some((buffer, Placed { book: None, bytes: 0 }))
}

/// Allocate an owned-copy buffer from reusable producer-segregated slabs, or
/// return `None` to fall back to a committed buffer.
pub(crate) fn owned_buffer(size: u64) -> Option<(ID3D12Resource, Placed)> {
    if !enabled() || size == 0 || size > LARGEST {
        return None;
    }
    if reuse_enabled() {
        return reuse_buffer(size, PoolKind::Owned);
    }
    let (heap, offset, placed) = place(size)?;
    let buffer = crate::host::host()?.owned_title_buffer(size, Some((&heap, offset)))?;
    crate::poolheap::hold(&buffer, &heap).then_some((buffer, placed))
}

/// Allocate a small shadow/upload buffer in shared or reusable card slabs.
/// Retains the heap on the resource before publishing it.
pub(crate) fn shadow_buffer(size: u64, shared: bool) -> Option<(ID3D12Resource, Placed)> {
    static ON: OnceLock<bool> = OnceLock::new();
    if size == 0 || size > LARGEST || !crate::perf_flags::env_bool(&ON, "LARP_SHADOW_SLABS", "pool small shadow buffers") {
        return None;
    }
    if !shared && enabled() && reuse_enabled() {
        return reuse_buffer(size, PoolKind::Uploaded);
    }
    let (heap, offset, placed) = if shared {
        SHARED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .place(size, HEAP, |cap| make(true, cap))?
    } else {
        place(size)?
    };
    let buffer = crate::host::host()?.uav_buffer_from(&heap, offset, size)?;
    if !crate::poolheap::hold(&buffer, &heap) {
        return None;
    }
    crate::host::note_buffer(if shared { "shared" } else { "unordered access" }, &buffer, size);
    Some((buffer, placed))
}

/// Sub-allocate and persistently map a write-only `D3D12_HEAP_TYPE_GPU_UPLOAD`
/// buffer of `size` bytes for `LARP_OBJECT_DIRECT=1`, retaining its heap on
/// the resource (`crate::poolheap::hold`).
pub(crate) fn direct_shadow_buffer(size: u64) -> Option<(ID3D12Resource, *mut u8, Placed)> {
    if size == 0 || size > LARGEST || !opt_object_direct_slab() {
        return None;
    }
    if !crate::cardmem::direct_upload_pressure_ok(size) {
        return None;
    }
    let host = crate::host::host()?;
    if !host.card_mapped_supported() {
        return None;
    }
    let cap = if crate::cardmem::tight_budget() { DIRECT_HEAP_TIGHT } else { HEAP };
    let (heap, offset, placed) = DIRECT_SLABS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .place(size, cap, make_direct)?;
    let buffer = host.uav_buffer_from(&heap, offset, size)?;
    if !crate::poolheap::hold(&buffer, &heap) {
        return None;
    }
    let read = D3D12_RANGE::default();
    let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: a live buffer placed in a CPU-visible GPU_UPLOAD heap; empty read
    // range declares write-only access over PCIe.
    if unsafe { buffer.Map(0, Some(&raw const read), Some(&mut data)) }.is_err() || data.is_null() {
        return None;
    }
    crate::host::note_buffer("mapped in the card's memory (slab)", &buffer, size);
    Some((buffer, data.cast(), placed))
}

fn direct_properties() -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() }
}

fn make_direct(capacity: u64) -> Option<ID3D12Heap> {
    let host = crate::host::host()?;
    if !host.card_mapped_supported() {
        return None;
    }
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: capacity,
        Properties: direct_properties(),
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation of a GPU_UPLOAD heap on a device that supports it.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                error = ?made.err(),
                "host copies: no GPU_UPLOAD heap to place direct object copies in: each is made on its own (said once)"
            );
        });
        return None;
    };
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    crate::host::name(&heap, || "GPU_UPLOAD buffer copies".to_owned());
    Some(heap)
}

fn properties(shared: bool) -> D3D12_HEAP_PROPERTIES {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0,
    };
    if shared {
        D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        }
    } else {
        D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }
    }
}

fn make(shared: bool, capacity: u64) -> Option<ID3D12Heap> {
    let host = crate::host::host()?;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: capacity,
        Properties: properties(shared),
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: [std::sync::Once; 2] = [const { std::sync::Once::new() }; 2];
        SAID[usize::from(shared)].call_once(|| {
            tracing::warn!(error = ?made.err(), shared, "host copies: no heap to place them in: each is made on its own (said once)")
        });
        return None;
    };
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    crate::host::name(&heap, || if shared { "shared buffer copies".to_owned() } else { "GPU buffer copies".to_owned() });
    Some(heap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts() -> &'static Counts {
        Box::leak(Box::default())
    }

    fn reusable<H>(over: fn() -> bool) -> &'static ReuseSlabs<H> {
        Box::leak(Box::new(ReuseSlabs::new(counts(), over)))
    }

    fn slot(slabs: &'static ReuseSlabs<u64>, pool: PoolKind, bytes: u64) -> Slot<u64> {
        slabs
            .allocate(pool, bytes, 4 * ALIGN, true, |_| true, |_| Some(crate::host::fresh_id()))
            .unwrap()
    }

    #[test]
    fn shared_and_direct_placements_have_separate_budgets() {
        use windows::Win32::Graphics::Direct3D12::*;
        assert_eq!(properties(true).Type, D3D12_HEAP_TYPE_CUSTOM);
        assert_eq!(properties(false).Type, D3D12_HEAP_TYPE_DEFAULT);
        assert_eq!(direct_properties().Type, D3D12_HEAP_TYPE_GPU_UPLOAD);
        assert!(!std::ptr::eq(&COUNTS, &SHARED_COUNTS));
        assert!(!std::ptr::eq(&COUNTS, &DIRECT_COUNTS));
        assert!(shadow_buffer(0, true).is_none());
        assert!(direct_shadow_buffer(LARGEST + 1).is_none());
    }

    #[test]
    fn reused_slot_queues_zero_and_virgin_slot_does_not() {
        let slabs = reusable(|| false);
        let pending = Mutex::new(Vec::new());
        let waiting = AtomicBool::new(false);
        let first = slot(slabs, PoolKind::Owned, 2 * ALIGN);
        let id = first.heap_id;
        drop(first);
        let tail = slot(slabs, PoolKind::Owned, 2 * ALIGN);
        assert_eq!((tail.heap_id, tail.offset), (id, 2 * ALIGN));
        queue_zero(&pending, &waiting, tail.needs_zero, &tail.offset, tail.bytes);
        assert!(!waiting.load(Acquire));
        assert!(slabs.allocate(PoolKind::Owned, ALIGN, 4 * ALIGN, false, |_| false, |_| unreachable!()).is_none());
        let reused = slot(slabs, PoolKind::Owned, ALIGN);
        assert_eq!((reused.heap_id, reused.offset), (id, 0));
        queue_zero(&pending, &waiting, reused.needs_zero, &reused.offset, reused.bytes);
        assert!(waiting.load(Acquire));
        assert_eq!(*pending.lock().unwrap(), [(0, 0, ALIGN)]);
        let split = slot(slabs, PoolKind::Owned, ALIGN);
        assert_eq!((split.heap_id, split.offset, split.needs_zero), (id, ALIGN, true));
    }

    #[test]
    fn owned_and_uploaded_never_share_a_heap() {
        let slabs = reusable(|| false);
        let owned = slot(slabs, PoolKind::Owned, ALIGN);
        let uploaded = slot(slabs, PoolKind::Uploaded, ALIGN);
        assert_ne!(owned.heap, uploaded.heap);
        assert_ne!(owned.heap_id, uploaded.heap_id);
        drop((owned, uploaded));
        assert_eq!(slabs.counts.kept.load(Relaxed), 8 * ALIGN);
    }

    #[test]
    fn budget_gate_only_checks_explicit_growth() {
        let slabs = reusable(|| true);
        let cap = reuse_capacity(true);
        assert_eq!(cap, 4 << 20);
        assert_eq!(reuse_capacity(false), 8 << 20);
        let alloc = |explicit| {
            slabs.allocate(PoolKind::Owned, ALIGN, cap, true, |n| growth_allowed(explicit, n, |_| false), Some)
        };
        assert!(alloc(true).is_none());
        let first = alloc(false).unwrap();
        assert_eq!(first.heap, 4 << 20);
        assert_eq!(slabs.counts.reserved.load(Relaxed), 4 << 20);
        drop(first);
        assert_eq!(slabs.counts.reserved.load(Relaxed), 0);
    }

    #[test]
    fn card_and_l0_reuse_pools_stay_segregated() {
        let slabs = reusable(|| false);
        let card = slot(slabs, PoolKind::Owned, ALIGN);
        let l0 = slot(slabs, PoolKind::OwnedL0, ALIGN);
        let up_card = slot(slabs, PoolKind::Uploaded, ALIGN);
        let up_l0 = slot(slabs, PoolKind::UploadedL0, ALIGN);
        assert_ne!(card.heap_id, l0.heap_id);
        assert_ne!(up_card.heap_id, up_l0.heap_id);
        assert_ne!(card.heap_id, up_card.heap_id);
    }
}
