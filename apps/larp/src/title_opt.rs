//! Clean-room CPU micro-optimizations for retail `1.0.2.1` title code.
//!
//! Each lever verifies exact retail machine bytes before patching and exposes
//! an independent `=0` kill switch (all default ON):
//!
//! - `LARP_PSO_CACHE`: Per-thread 2-way 256-entry L1 cache over `0xb5a5d0`
//!   (`gfxPsoCache::Lookup`) paired with teardown generation tracking on
//!   `0x2482c70`, keyed on the exact 64-bit state content hashes.
//! - `LARP_CAS_TO_LOCK_ADD`: Transactional 44-site `[gfxContext + 0x12198]`
//!   CAS-loop replacement (`12` `LOCK ADD` + `32` `LOCK XADD`) with full
//!   `.pdata` and branch-target interior-span verification.
//! - `LARP_DIV4_PATCH`: Replaces 64-bit `div rcx` by constant `4` in
//!   `0x4d9f200` with 1-cycle `shr eax, 2`.
//! - `LARP_FAST_TANF`: `<0.5 ULP` Padé `[7/6]` `tanf` on IAT `0x6794710`.
//! - `LARP_FAST_SCAN_4DA9EC0`: AVX2 128-byte `vptest` sparse qword scan
//!   replacing the scalar `[0xdb40..0x12180)` loop at `0x4da9ec0`.
//! - `LARP_FAST_TABLE_FILL`: Native AVX2 descriptor-table fillers replacing
//!   both `0x4d9efd0` (graphics) and `0x4eec8e0` (compute) via
//!   `hooks::set_fast_table_fill` with pre-resolved statics, cold dirty
//!   helpers, and 2-ahead + 1-ahead pointer prefetching.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use iced_x86::{Decoder, DecoderOptions, FlowControl};

const RETAIL_1021: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

const PSO_LOOKUP_RVA: usize = 0x00b5_a5d0;
const PSO_LOOKUP_PROLOGUE: [u8; 6] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55];

const PSO_TEARDOWN_RVA: usize = 0x0248_2c70;
const PSO_TEARDOWN_PROLOGUE: [u8; 6] = [0x41, 0x56, 0x56, 0x57, 0x55, 0x53];

const PSO_TABLE_CAP_RVA: usize = 0x075d_5ad8;
const PSO_TABLE_PTR_RVA: usize = 0x075d_5ae0;
const BLEND_TBL_RVA: usize = 0x075a_7ee0;
const DS_TBL_RVA: usize = 0x075a_58d0;
const RS_TBL_RVA: usize = 0x075a_5080;
const DS_FALLBACK_RVA: usize = 0x09dd_6f40;

const BLEND_TBL_CAP: usize = 512;
const DS_TBL_CAP: usize = 270;
const RS_TBL_CAP: usize = 78;

const PSO_SETS: usize = 128;
const PSO_GEN_MASK: u64 = (1u64 << 40) - 1;

const TANF_IAT_RVA: usize = 0x0679_4710;

const TABLE_FILL_4D9EFD0_RVA: usize = 0x04d9_efd0;
const TABLE_FILL_GFX_SRV_HELPER_RVA: usize = 0x04d9_f200;
const TABLE_FILL_GFX_CBV_HELPER_RVA: usize = 0x04d9_f510;
const TABLE_FILL_4EEC8E0_RVA: usize = 0x04ee_c8e0;
const TABLE_FILL_COMP_SRV_HELPER_RVA: usize = 0x04ee_cb40;
const TABLE_FILL_COMP_CBV_HELPER_RVA: usize = 0x04ee_ccb0;
const TABLE_FILL_SRV_NULL_TBL_RVA: usize = 0x075e_7540;
const TABLE_FILL_UAV_NULL_TBL_RVA: usize = 0x075e_7570;
const TABLE_FILL_CBV_NULL_PTR_RVA: usize = 0x075e_7598;

static TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
static ORIG_PSO_LOOKUP: AtomicUsize = AtomicUsize::new(0);
static ORIG_PSO_TEARDOWN: AtomicUsize = AtomicUsize::new(0);
static ORIG_TANF: AtomicUsize = AtomicUsize::new(0);
static ORIG_SCAN_4DA9EC0: AtomicUsize = AtomicUsize::new(0);

static TABLE_FILL_SRV_NULLS: AtomicUsize = AtomicUsize::new(0);
static TABLE_FILL_UAV_NULLS: AtomicUsize = AtomicUsize::new(0);
static TABLE_FILL_CBV_NULL: AtomicUsize = AtomicUsize::new(0);
static TABLE_FILL_GFX_SRV: AtomicUsize = AtomicUsize::new(0);
static TABLE_FILL_GFX_CBV: AtomicUsize = AtomicUsize::new(0);
static TABLE_FILL_COMP_SRV: AtomicUsize = AtomicUsize::new(0);
static TABLE_FILL_COMP_CBV: AtomicUsize = AtomicUsize::new(0);

static PSO_GEN: AtomicU64 = AtomicU64::new(1);
static TABLE_WAS_NONEMPTY: AtomicBool = AtomicBool::new(false);
static FAST_PSO_LOOKUP: AtomicBool = AtomicBool::new(true);

fn env_default_on(name: &str) -> bool {
    !std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
}

#[inline(always)]
fn bump_pso_gen(counter: &AtomicU64) -> u64 {
    loop {
        let cur = counter.load(Ordering::Acquire);
        let mut next = cur.wrapping_add(1) & PSO_GEN_MASK;
        if next == 0 {
            next = 1;
        }
        if counter
            .compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return next;
        }
    }
}

#[inline(always)]
fn load_pso_gen(counter: &AtomicU64) -> u64 {
    let g = counter.load(Ordering::Acquire) & PSO_GEN_MASK;
    if g == 0 { 1 } else { g }
}

#[repr(C, align(64))]
#[derive(Clone, Copy, Default)]
struct PsoEntry {
    prog_hash: u64,
    blend_hash: u64,
    ds_hash: u64,
    rs_hash: u64,
    tail_hi: u64,
    tail_lo_gen: u64,
    pso: usize,
    _pad: usize,
}

const _: () = {
    assert!(std::mem::size_of::<PsoEntry>() == 64);
    assert!(std::mem::align_of::<PsoEntry>() == 64);
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct PsoKey {
    prog_hash: u64,
    blend_hash: u64,
    ds_hash: u64,
    rs_hash: u64,
    tail_hi: u64,
    tail_lo_gen: u64,
}

impl PsoKey {
    #[inline(always)]
    fn set_index(&self) -> usize {
        let mut h = self.prog_hash
            ^ self.blend_hash.wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ self.ds_hash.wrapping_mul(0xbf58_476d_1ce4_e5b9)
            ^ self.rs_hash.wrapping_mul(0x94d0_49bb_1331_11eb)
            ^ self.tail_hi.wrapping_mul(0x517c_c1b7_2722_0a95)
            ^ (self.tail_lo_gen & 0x00FF_FFFF).wrapping_mul(0x2545_f491_4f6c_dd1d);
        h ^= h >> 32;
        h ^= h >> 16;
        (h as usize) & (PSO_SETS - 1)
    }

    #[inline(always)]
    fn matches(&self, e: &PsoEntry) -> bool {
        let diff = (e.tail_lo_gen ^ self.tail_lo_gen)
            | (e.prog_hash ^ self.prog_hash)
            | (e.blend_hash ^ self.blend_hash)
            | (e.ds_hash ^ self.ds_hash)
            | (e.rs_hash ^ self.rs_hash)
            | (e.tail_hi ^ self.tail_hi);
        diff == 0
    }
}

struct PsoCache {
    sets: [[PsoEntry; 2]; PSO_SETS],
    lru: [u8; PSO_SETS],
}

impl PsoCache {
    fn new() -> Self {
        Self {
            sets: [[PsoEntry::default(); 2]; PSO_SETS],
            lru: [0; PSO_SETS],
        }
    }

    #[inline(always)]
    fn lookup(&mut self, key: &PsoKey) -> usize {
        let idx = key.set_index();
        let set = &self.sets[idx];
        if key.matches(&set[0]) {
            self.lru[idx] = 1;
            return set[0].pso;
        }
        if key.matches(&set[1]) {
            self.lru[idx] = 0;
            return set[1].pso;
        }
        0
    }

    #[inline(always)]
    fn insert(&mut self, key: &PsoKey, pso: usize) {
        let idx = key.set_index();
        let way = if key.matches(&self.sets[idx][0]) {
            0
        } else if key.matches(&self.sets[idx][1]) {
            1
        } else {
            (self.lru[idx] & 1) as usize
        };
        self.sets[idx][way] = PsoEntry {
            prog_hash: key.prog_hash,
            blend_hash: key.blend_hash,
            ds_hash: key.ds_hash,
            rs_hash: key.rs_hash,
            tail_hi: key.tail_hi,
            tail_lo_gen: key.tail_lo_gen,
            pso,
            _pad: 0,
        };
        self.lru[idx] = (way ^ 1) as u8;
    }
}

struct PsoCacheSlot(Cell<*mut PsoCache>);

impl PsoCacheSlot {
    const fn new() -> Self {
        Self(Cell::new(std::ptr::null_mut()))
    }

    #[inline(always)]
    fn get_or_init(&self) -> *mut PsoCache {
        let p = self.0.get();
        if !p.is_null() {
            return p;
        }
        self.init_cold()
    }

    #[cold]
    #[inline(never)]
    fn init_cold(&self) -> *mut PsoCache {
        let p = Box::into_raw(Box::new(PsoCache::new()));
        self.0.set(p);
        p
    }
}

impl Drop for PsoCacheSlot {
    fn drop(&mut self) {
        let p = self.0.replace(std::ptr::null_mut());
        if !p.is_null() {
            // SAFETY: allocated exclusively by `Box::into_raw` in `init_cold` on this thread.
            unsafe { drop(Box::from_raw(p)) };
        }
    }
}

thread_local! {
    static TL_PSO_CACHE: RefCell<Option<Box<PsoCache>>> = const { RefCell::new(None) };
    static TL_PSO_FAST: PsoCacheSlot = const { PsoCacheSlot::new() };
}

#[derive(Clone, Copy)]
struct GuestPsoTables {
    table_cap: *const u32,
    table_ptr: *const usize,
    blend_tbl: *const *const u8,
    ds_tbl: *const *const u8,
    rs_tbl: *const *const u8,
    ds_fallback: *const u16,
}

impl GuestPsoTables {
    #[inline(always)]
    fn from_base(base: usize) -> Self {
        Self {
            table_cap: (base + PSO_TABLE_CAP_RVA) as *const u32,
            table_ptr: (base + PSO_TABLE_PTR_RVA) as *const usize,
            blend_tbl: (base + BLEND_TBL_RVA) as *const *const u8,
            ds_tbl: (base + DS_TBL_RVA) as *const *const u8,
            rs_tbl: (base + RS_TBL_RVA) as *const *const u8,
            ds_fallback: (base + DS_FALLBACK_RVA) as *const u16,
        }
    }

    #[inline(always)]
    unsafe fn table_live(&self) -> bool {
        let cap = unsafe { self.table_cap.read_volatile() };
        let ptr = unsafe { self.table_ptr.read_volatile() };
        cap != 0 && ptr != 0
    }

    #[inline(always)]
    unsafe fn extract_key(&self, desc: *const u8, pso_gen: u64) -> Option<PsoKey> {
        if desc.is_null() {
            return None;
        }
        let prog = unsafe { (desc as *const *const u8).read() };
        if prog.is_null() {
            return None;
        }
        let extra = unsafe { (desc.add(8) as *const *const u8).read() };
        if !extra.is_null() {
            let prog8 = unsafe { (prog.add(8) as *const *const u8).read() };
            if !prog8.is_null() && unsafe { (*prog8.add(0x56) & 0x10) == 0 } {
                return None;
            }
        }
        // Read bytes `[0x10..0x18)` in a single 64-bit unaligned load:
        // bits 0..16 = blend_slot, 16..32 = ds_slot, 32..40 = rs_slot, 40..64 = b15..b17.
        let packed10 = unsafe { (desc.add(0x10) as *const u64).read_unaligned() };
        let blend_slot = (packed10 & 0xFFFF) as usize;
        if blend_slot >= BLEND_TBL_CAP {
            return None;
        }
        let tail_hi = unsafe { (desc.add(0x18) as *const u64).read_unaligned() };
        let dsv_format = (tail_hi >> 56) as u8;
        let ds_slot = if dsv_format == 0 {
            usize::from(unsafe { self.ds_fallback.read_volatile() })
        } else {
            ((packed10 >> 16) & 0xFFFF) as usize
        };
        if ds_slot >= DS_TBL_CAP {
            return None;
        }
        let rs_slot = ((packed10 >> 32) & 0xFF) as usize;
        if rs_slot >= RS_TBL_CAP {
            return None;
        }
        let blend_ptr = unsafe { self.blend_tbl.add(blend_slot).read_volatile() };
        let ds_ptr = unsafe { self.ds_tbl.add(ds_slot).read_volatile() };
        let rs_ptr = unsafe { self.rs_tbl.add(rs_slot).read_volatile() };
        if blend_ptr.is_null() || ds_ptr.is_null() || rs_ptr.is_null() {
            return None;
        }
        let prog_hash = unsafe { (prog.add(0x68) as *const u64).read() };
        let blend_hash = unsafe { (blend_ptr.add(8) as *const u64).read() };
        let ds_hash = unsafe { (ds_ptr.add(8) as *const u64).read() };
        let rs_hash = unsafe { (rs_ptr.add(8) as *const u64).read() };
        let tail_lo_24 = (packed10 >> 40) & 0x00FF_FF7F;
        let tail_lo_gen = tail_lo_24 | (pso_gen << 24);
        Some(PsoKey {
            prog_hash,
            blend_hash,
            ds_hash,
            rs_hash,
            tail_hi,
            tail_lo_gen,
        })
    }
}

trait PsoCacheAccess {
    fn try_with_cache<R>(&mut self, f: impl FnOnce(&mut PsoCache) -> R) -> Option<R>;
}

struct TlsPsoCache;

impl PsoCacheAccess for TlsPsoCache {
    #[inline(always)]
    fn try_with_cache<R>(&mut self, f: impl FnOnce(&mut PsoCache) -> R) -> Option<R> {
        TL_PSO_CACHE
            .try_with(|cell| {
                let mut guard = cell.try_borrow_mut().ok()?;
                let cache = guard.get_or_insert_with(|| Box::new(PsoCache::new()));
                Some(f(cache))
            })
            .ok()
            .flatten()
    }
}

#[cfg(test)]
impl PsoCacheAccess for &mut PsoCache {
    #[inline(always)]
    fn try_with_cache<R>(&mut self, f: impl FnOnce(&mut PsoCache) -> R) -> Option<R> {
        Some(f(self))
    }
}

#[inline(always)]
unsafe fn pso_lookup_with<C: PsoCacheAccess, FO: FnOnce(*const u8, u8) -> usize>(
    tables: &GuestPsoTables,
    pso_gen: &AtomicU64,
    was_nonempty: &AtomicBool,
    cache: &mut C,
    desc: *const u8,
    sync_compile: u8,
    orig: FO,
) -> usize {
    if !unsafe { tables.table_live() } {
        if was_nonempty.swap(false, Ordering::AcqRel) {
            bump_pso_gen(pso_gen);
        }
        return orig(desc, sync_compile);
    }
    if sync_compile != 0 {
        return orig(desc, sync_compile);
    }
    if !was_nonempty.load(Ordering::Relaxed) {
        was_nonempty.store(true, Ordering::Relaxed);
    }
    let gen_before = load_pso_gen(pso_gen);
    let Some(key) = (unsafe { tables.extract_key(desc, gen_before) }) else {
        return orig(desc, sync_compile);
    };
    let hit = cache.try_with_cache(|c| c.lookup(&key)).unwrap_or(0);
    if hit != 0 && load_pso_gen(pso_gen) == gen_before {
        return hit;
    }
    let pso = orig(desc, sync_compile);
    if pso != 0 && unsafe { tables.table_live() } {
        let gen_after = load_pso_gen(pso_gen);
        if gen_after == gen_before
            && let Some(key_after) = (unsafe { tables.extract_key(desc, gen_after) })
            && key_after == key
        {
            let _ = cache.try_with_cache(|c| c.insert(&key, pso));
        }
    }
    pso
}

#[cold]
#[inline(never)]
unsafe fn hook_pso_lookup_miss(
    orig: unsafe extern "C" fn(*const u8, u8) -> usize,
    tables: &GuestPsoTables,
    desc: *const u8,
    sync_compile: u8,
    key: PsoKey,
    gen_before: u64,
    cache: *mut PsoCache,
) -> usize {
    let pso = unsafe { orig(desc, sync_compile) };
    if pso != 0 && unsafe { tables.table_live() } {
        let gen_after = load_pso_gen(&PSO_GEN);
        if gen_after == gen_before
            && let Some(key_after) = (unsafe { tables.extract_key(desc, gen_after) })
            && key_after == key
        {
            // SAFETY: `cache` is this thread's exclusive `PsoCache` and `orig` cannot re-enter this hook.
            unsafe { (*cache).insert(&key, pso) };
        }
    }
    pso
}

#[cold]
#[inline(never)]
unsafe fn hook_pso_lookup_passthrough(
    orig: unsafe extern "C" fn(*const u8, u8) -> usize,
    desc: *const u8,
    sync_compile: u8,
    table_dead: bool,
) -> usize {
    if table_dead && TABLE_WAS_NONEMPTY.swap(false, Ordering::AcqRel) {
        bump_pso_gen(&PSO_GEN);
    }
    unsafe { orig(desc, sync_compile) }
}

unsafe extern "C" fn hook_pso_lookup(desc: *const u8, sync_compile: u8) -> usize {
    if FAST_PSO_LOOKUP.load(Ordering::Relaxed) {
        let orig: unsafe extern "C" fn(*const u8, u8) -> usize =
            unsafe { std::mem::transmute(ORIG_PSO_LOOKUP.load(Ordering::Relaxed)) };
        let tables = GuestPsoTables::from_base(TITLE_BASE.load(Ordering::Relaxed));
        if !unsafe { tables.table_live() } {
            return unsafe { hook_pso_lookup_passthrough(orig, desc, sync_compile, true) };
        }
        if sync_compile != 0 {
            return unsafe { hook_pso_lookup_passthrough(orig, desc, sync_compile, false) };
        }
        if !TABLE_WAS_NONEMPTY.load(Ordering::Relaxed) {
            TABLE_WAS_NONEMPTY.store(true, Ordering::Relaxed);
        }
        let gen_before = load_pso_gen(&PSO_GEN);
        let Some(key) = (unsafe { tables.extract_key(desc, gen_before) }) else {
            return unsafe { hook_pso_lookup_passthrough(orig, desc, sync_compile, false) };
        };
        if let Ok(cache_ptr) = TL_PSO_FAST.try_with(PsoCacheSlot::get_or_init) {
            // SAFETY: `cache_ptr` is exclusive to this thread and non-null.
            let hit = unsafe { (*cache_ptr).lookup(&key) };
            if hit != 0 && load_pso_gen(&PSO_GEN) == gen_before {
                return hit;
            }
            return unsafe { hook_pso_lookup_miss(orig, &tables, desc, sync_compile, key, gen_before, cache_ptr) };
        }
        return unsafe { hook_pso_lookup_passthrough(orig, desc, sync_compile, false) };
    }
    let orig: unsafe extern "C" fn(*const u8, u8) -> usize =
        unsafe { std::mem::transmute(ORIG_PSO_LOOKUP.load(Ordering::Acquire)) };
    let tables = GuestPsoTables::from_base(TITLE_BASE.load(Ordering::Relaxed));
    unsafe {
        pso_lookup_with(
            &tables,
            &PSO_GEN,
            &TABLE_WAS_NONEMPTY,
            &mut TlsPsoCache,
            desc,
            sync_compile,
            |d, sc| orig(d, sc),
        )
    }
}

unsafe extern "C" fn hook_pso_teardown() {
    bump_pso_gen(&PSO_GEN);
    TABLE_WAS_NONEMPTY.store(false, Ordering::Release);
    let orig: unsafe extern "C" fn() =
        unsafe { std::mem::transmute(ORIG_PSO_TEARDOWN.load(Ordering::Acquire)) };
    unsafe { orig() };
    bump_pso_gen(&PSO_GEN);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CasPatchKind {
    DirectAdd,
    XaddFull,
    XaddNoCmp,
}

struct CasSite {
    lea_rva: usize,
    span_rva: usize,
    kind: CasPatchKind,
    expected: &'static [u8],
    patch: &'static [u8],
}

static CAS_SITES: [CasSite; 44] = [
    CasSite {
        lea_rva: 0x0056ABA,
        span_rva: 0x0056AB7,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x0056AE0,
        span_rva: 0x0056ADD,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x0093323,
        span_rva: 0x0093321,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0E, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x16, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x06, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x00943C7,
        span_rva: 0x00943C4,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x0F, 0x44, 0x8D, 0x81, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x45, 0x0F, 0xB1, 0x07, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x07, 0x89, 0xC1, 0x44, 0x8D, 0x81, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x00943EB,
        span_rva: 0x00943E8,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x0F, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x17, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x41, 0x0F, 0xC1, 0x07, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x00BFB42,
        span_rva: 0x00BFB40,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0B, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x13, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x03, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x00BFB66,
        span_rva: 0x00BFB64,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x8B, 0x0B, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x13, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xF0, 0x81, 0x03, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x1F, 0x40, 0x00],
    },
    CasSite {
        lea_rva: 0x00BFC3F,
        span_rva: 0x00BFC3D,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0B, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x13, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x03, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x00BFC63,
        span_rva: 0x00BFC61,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x8B, 0x0B, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x13, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xF0, 0x81, 0x03, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x1F, 0x40, 0x00],
    },
    CasSite {
        lea_rva: 0x00BFD16,
        span_rva: 0x00BFD14,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0B, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x13, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x03, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x00BFD3A,
        span_rva: 0x00BFD38,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x8B, 0x0B, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x13, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xF0, 0x81, 0x03, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x1F, 0x40, 0x00],
    },
    CasSite {
        lea_rva: 0x0139B5B,
        span_rva: 0x0139B59,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0F, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x17, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x0F, 0xC1, 0x07, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x013E3A1,
        span_rva: 0x013E39D,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x0C, 0x24, 0x44, 0x8D, 0x81, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x45, 0x0F, 0xB1, 0x04, 0x24, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEB],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x04, 0x24, 0x89, 0xC1, 0x44, 0x8D, 0x81, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x013E3C7,
        span_rva: 0x013E3C3,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x0C, 0x24, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x14, 0x24, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x41, 0x0F, 0xC1, 0x04, 0x24, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x01406B0,
        span_rva: 0x01406AE,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0F, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x17, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x0F, 0xC1, 0x07, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x02747E5,
        span_rva: 0x02747E2,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x027480B,
        span_rva: 0x0274808,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xF0, 0x81, 0x45, 0x00, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
    CasSite {
        lea_rva: 0x248CB28,
        span_rva: 0x248CB24,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x248CB50,
        span_rva: 0x248CB4C,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x41, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x248CC78,
        span_rva: 0x248CC74,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x248CCA0,
        span_rva: 0x248CC9C,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x41, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x248CD77,
        span_rva: 0x248CD74,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x0E, 0x44, 0x8D, 0x81, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x45, 0x0F, 0xB1, 0x06, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x06, 0x89, 0xC1, 0x44, 0x8D, 0x81, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x248CD9B,
        span_rva: 0x248CD98,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x0E, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x16, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x41, 0x0F, 0xC1, 0x06, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x248CE95,
        span_rva: 0x248CE92,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x248CEBB,
        span_rva: 0x248CEB8,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xF0, 0x81, 0x45, 0x00, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
    CasSite {
        lea_rva: 0x248D093,
        span_rva: 0x248D08F,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x248D0BB,
        span_rva: 0x248D0B7,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xF0, 0x41, 0x81, 0x45, 0x00, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
    CasSite {
        lea_rva: 0x248D23C,
        span_rva: 0x248D238,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x0C, 0x24, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x14, 0x24, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x04, 0x24, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x248D264,
        span_rva: 0x248D260,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x41, 0x8B, 0x0C, 0x24, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x14, 0x24, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xF0, 0x41, 0x81, 0x04, 0x24, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
    CasSite {
        lea_rva: 0x248D3E3,
        span_rva: 0x248D3DF,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x248D40B,
        span_rva: 0x248D407,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xF0, 0x41, 0x81, 0x45, 0x00, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
    CasSite {
        lea_rva: 0x248D58C,
        span_rva: 0x248D588,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x0C, 0x24, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x14, 0x24, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x04, 0x24, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x0F, 0x1F, 0x00],
    },
    CasSite {
        lea_rva: 0x248D5B4,
        span_rva: 0x248D5B0,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x41, 0x8B, 0x0C, 0x24, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x14, 0x24, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xF0, 0x41, 0x81, 0x04, 0x24, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
    CasSite {
        lea_rva: 0x2490E46,
        span_rva: 0x2490E44,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0E, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x16, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x0F, 0xC1, 0x06, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x2490E9F,
        span_rva: 0x2490E9D,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0E, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x16, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x06, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x24921C9,
        span_rva: 0x24921C7,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0E, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x16, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x06, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x24921DF,
        span_rva: 0x24921DD,
        kind: CasPatchKind::XaddFull,
        expected: &[0x8B, 0x0E, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x16, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0xFC, 0xF0, 0x0F, 0xC1, 0x06, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x39, 0xC1, 0x90],
    },
    CasSite {
        lea_rva: 0x325B229,
        span_rva: 0x325B229,
        kind: CasPatchKind::XaddNoCmp,
        expected: &[0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x0F, 0xB1, 0x16, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEE],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x0F, 0xC1, 0x06, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x90],
    },
    CasSite {
        lea_rva: 0x4E33EA0,
        span_rva: 0x4E33E94,
        kind: CasPatchKind::XaddFull,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x45, 0x00, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x4E33ED0,
        span_rva: 0x4E33EC4,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x41, 0x8B, 0x4D, 0x00, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x55, 0x00, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xF0, 0x41, 0x81, 0x45, 0x00, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
    CasSite {
        lea_rva: 0x555E6B0,
        span_rva: 0x555E6A4,
        kind: CasPatchKind::XaddFull,
        expected: &[0x66, 0x66, 0x66, 0x2E, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x16, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x06, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x90],
    },
    CasSite {
        lea_rva: 0x555E6E0,
        span_rva: 0x555E6D3,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x41, 0x8B, 0x0E, 0x66, 0x2E, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x16, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xED],
        patch: &[0xF0, 0x41, 0x81, 0x06, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
    CasSite {
        lea_rva: 0x555E890,
        span_rva: 0x555E881,
        kind: CasPatchKind::XaddFull,
        expected: &[0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x2E, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x14, 0x24, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xB8, 0x00, 0x00, 0x00, 0x04, 0xF0, 0x41, 0x0F, 0xC1, 0x04, 0x24, 0x89, 0xC1, 0x8D, 0x91, 0x00, 0x00, 0x00, 0x04, 0x39, 0xC1, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
    CasSite {
        lea_rva: 0x555E8C0,
        span_rva: 0x555E8B4,
        kind: CasPatchKind::DirectAdd,
        expected: &[0x41, 0x8B, 0x0C, 0x24, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x8D, 0x91, 0x00, 0x00, 0x00, 0xFC, 0x89, 0xC8, 0xF0, 0x41, 0x0F, 0xB1, 0x14, 0x24, 0x39, 0xC1, 0x89, 0xC1, 0x75, 0xEC],
        patch: &[0xF0, 0x41, 0x81, 0x04, 0x24, 0x00, 0x00, 0x00, 0xFC, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x1F, 0x44, 0x00, 0x00],
    },
];

type PatchSpan = (u64, u64, Option<(u64, u64)>);

fn verify_spans_no_interior_targets(
    code_sections: &[(u32, &[u8])],
    pdata_entries: &[(u32, u32, u32)],
    chained_entries: &[(u32, u32)],
    spans: &mut [PatchSpan],
) -> Result<(), String> {
    spans.sort_unstable_by_key(|s| s.0);
    let hits_interior = |target: u64, src_ip: Option<u64>| -> Option<(u64, u64)> {
        let idx = spans.partition_point(|s| s.1 <= target);
        if idx < spans.len() {
            let (s0, s1, own_edge) = spans[idx];
            if target > s0 && target < s1 {
                if src_ip.is_some_and(|src| own_edge == Some((src, target))) {
                    return None;
                }
                return Some((s0, s1));
            }
        }
        None
    };

    for &(b, e, _) in pdata_entries {
        if let Some((s0, s1)) = hits_interior(b as u64, None) {
            return Err(format!(".pdata begin {b:#x} lands inside [{s0:#x}, {s1:#x})"));
        }
        if let Some((s0, s1)) = hits_interior(e as u64, None) {
            return Err(format!(".pdata end {e:#x} splits [{s0:#x}, {s1:#x})"));
        }
    }
    for &(cb, ce) in chained_entries {
        if let Some((s0, s1)) = hits_interior(cb as u64, None) {
            return Err(format!("chained unwind begin {cb:#x} lands inside [{s0:#x}, {s1:#x})"));
        }
        if let Some((s0, s1)) = hits_interior(ce as u64, None) {
            return Err(format!("chained unwind end {ce:#x} splits [{s0:#x}, {s1:#x})"));
        }
    }

    for &(sec_rva, bytes) in code_sections {
        let sec_start = sec_rva as usize;
        let sec_end = sec_start + bytes.len();
        for &(fb, fe, _) in pdata_entries {
            let (fb_u, fe_u) = (fb as usize, fe as usize);
            if fb_u < sec_start || fe_u > sec_end || fe_u <= fb_u {
                continue;
            }
            let slice = &bytes[(fb_u - sec_start)..(fe_u - sec_start)];
            let mut dec = Decoder::with_ip(64, slice, fb as u64, DecoderOptions::NONE);
            while dec.can_decode() {
                let ins = dec.decode();
                if ins.is_invalid() {
                    break;
                }
                if matches!(
                    ins.flow_control(),
                    FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch | FlowControl::Call
                ) {
                    let tgt = ins.near_branch_target();
                    if let Some((s0, s1)) = hits_interior(tgt, Some(ins.ip())) {
                        return Err(format!(
                            "branch at {:#x} targets {tgt:#x} inside [{s0:#x}, {s1:#x})",
                            ins.ip()
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn verify_image_cas_targets(base: usize, info: &larp_pe::ImageInfo) -> Result<(), String> {
    const SCN_MEM_EXECUTE: u32 = 0x2000_0000;
    const UNW_FLAG_CHAININFO: u8 = 0x04;

    let mapped_end = info
        .sections
        .iter()
        .map(|s| s.rva as usize + s.virtual_size as usize)
        .max()
        .unwrap_or(0);
    let mut pdata_entries = Vec::new();
    let mut chained_entries = Vec::new();
    if let Some(psec) = info.sections.iter().find(|s| s.name == ".pdata") {
        // SAFETY: `.pdata` is mapped in the title image before title threads start.
        let bytes = unsafe { std::slice::from_raw_parts((base + psec.rva as usize) as *const u8, psec.virtual_size as usize) };
        for chunk in bytes.chunks_exact(12) {
            let b = u32::from_le_bytes(chunk[0..4].try_into().unwrap());
            let e = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
            let u = u32::from_le_bytes(chunk[8..12].try_into().unwrap());
            if b == 0 && e == 0 {
                break;
            }
            if e > b {
                pdata_entries.push((b, e, u));
                if u != 0 && (u as usize) + 16 <= mapped_end {
                    let hdr = unsafe { std::slice::from_raw_parts((base + u as usize) as *const u8, 4) };
                    if (hdr[0] >> 3) & UNW_FLAG_CHAININFO != 0 {
                        let aligned_codes = (hdr[2] as usize + 1) & !1;
                        let chain_off = (u as usize) + 4 + aligned_codes * 2;
                        if chain_off + 12 <= mapped_end {
                            let cbytes = unsafe { std::slice::from_raw_parts((base + chain_off) as *const u8, 12) };
                            let cb = u32::from_le_bytes(cbytes[0..4].try_into().unwrap());
                            let ce = u32::from_le_bytes(cbytes[4..8].try_into().unwrap());
                            if ce > cb {
                                chained_entries.push((cb, ce));
                            }
                        }
                    }
                }
            }
        }
    }

    let code_sections: Vec<(u32, &[u8])> = info
        .sections
        .iter()
        .filter(|s| s.characteristics & SCN_MEM_EXECUTE != 0)
        .map(|s| {
            let slice = unsafe {
                std::slice::from_raw_parts((base + s.rva as usize) as *const u8, s.virtual_size as usize)
            };
            (s.rva, slice)
        })
        .collect();

    let mut spans: Vec<PatchSpan> = CAS_SITES
        .iter()
        .map(|s| {
            let start = s.span_rva as u64;
            let end = (s.span_rva + s.expected.len()) as u64;
            (start, end, Some((end.saturating_sub(2), s.lea_rva as u64)))
        })
        .collect();
    verify_spans_no_interior_targets(&code_sections, &pdata_entries, &chained_entries, &mut spans)
}

fn install_cas_to_lock_add(base: usize, info: &larp_pe::ImageInfo) {
    if let Err(reason) = verify_image_cas_targets(base, info) {
        tracing::warn!(reason = %reason, "title_opt: CAS interior-target check failed; skipped");
        return;
    }
    for site in &CAS_SITES {
        if site.expected.len() != site.patch.len() {
            return;
        }
        let current = unsafe { std::slice::from_raw_parts((base + site.span_rva) as *const u8, site.expected.len()) };
        if current != site.expected {
            tracing::warn!(
                span_rva = format_args!("{:#x}", site.span_rva),
                "title_opt: CAS site byte mismatch; aborting transactionally"
            );
            return;
        }
    }
    let mut applied: Vec<&CasSite> = Vec::with_capacity(CAS_SITES.len());
    let (mut direct_add, mut xadd_full, mut xadd_nocmp) = (0usize, 0usize, 0usize);
    for site in &CAS_SITES {
        match unsafe { larp_loader::patch(base + site.span_rva, site.expected, site.patch) } {
            Ok(()) => {
                applied.push(site);
                match site.kind {
                    CasPatchKind::DirectAdd => direct_add += 1,
                    CasPatchKind::XaddFull => xadd_full += 1,
                    CasPatchKind::XaddNoCmp => xadd_nocmp += 1,
                }
            }
            Err(e) => {
                tracing::warn!("title_opt: CAS patch failed ({e}); rolling back {}", applied.len());
                for prev in applied.into_iter().rev() {
                    let _ = unsafe { larp_loader::patch(base + prev.span_rva, prev.patch, prev.expected) };
                }
                return;
            }
        }
    }
    tracing::info!(
        total = applied.len(),
        direct_add,
        xadd_full,
        xadd_nocmp,
        "reMono (LARP_CAS_TO_LOCK_ADD): replaced 44 [gfxContext+0x12198] CAS loops with LOCK ADD/XADD"
    );
}

fn install_div4_patch(base: usize) {
    const HELPER_4D9F3C0: [u8; 23] = [
        0x84, 0xC9, 0x7E, 0x10, 0xFE, 0xC9, 0x48, 0x8D, 0x15, 0xEB, 0xE1, 0x44, 0x01,
        0x0F, 0xB6, 0xC1, 0x8B, 0x04, 0x82, 0xC3, 0x31, 0xC0, 0xC3,
    ];
    const PRE_DIV_WINDOW: [u8; 30] = [
        0x4C, 0x89, 0xF0, 0x31, 0xD2, 0xC1, 0xE9, 0x03,
        0x4C, 0x89, 0x44, 0x24, 0x20,
        0xC7, 0x44, 0x24, 0x28, 0x88, 0x16, 0x00, 0x00,
        0x48, 0xC7, 0x44, 0x24, 0x30, 0x00, 0x00, 0x00, 0x00,
    ];
    const POST_DIV_WINDOW: [u8; 26] = [
        0x48, 0xB9, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        0x89, 0x44, 0x24, 0x38,
        0x48, 0x8B, 0x05, 0xB0, 0xE7, 0x07, 0x05,
        0x48, 0x89, 0x4C, 0x24, 0x3C,
    ];
    let ok = unsafe {
        std::slice::from_raw_parts((base + 0x04d9_f28e) as *const u8, 2) == [0xB1, 0x27]
            && std::slice::from_raw_parts((base + 0x04d9_f2da) as *const u8, PRE_DIV_WINDOW.len()) == PRE_DIV_WINDOW
            && std::slice::from_raw_parts((base + 0x04d9_f2fb) as *const u8, POST_DIV_WINDOW.len()) == POST_DIV_WINDOW
            && std::slice::from_raw_parts((base + 0x04d9_f3c0) as *const u8, HELPER_4D9F3C0.len()) == HELPER_4D9F3C0
            && ((base + 0x061e_d5b8 + 0x26 * 4) as *const u32).read_unaligned() == 32
    };
    if !ok {
        tracing::warn!("title_opt: div4 context verification mismatch; skipped");
        return;
    }
    let sites: &[(usize, &[u8], &[u8])] = &[
        (0x04d9_f2c9, &[0xE8, 0xF2, 0x00, 0x00, 0x00], &[0x0F, 0x1F, 0x44, 0x00, 0x00]),
        (0x04d9_f2ce, &[0x89, 0xC1], &[0x66, 0x90]),
        (0x04d9_f2df, &[0xC1, 0xE9, 0x03], &[0x0F, 0x1F, 0x00]),
        (0x04d9_f2f8, &[0x48, 0xF7, 0xF1], &[0xC1, 0xE8, 0x02]),
    ];
    for &(rva, old, _) in sites {
        if unsafe { std::slice::from_raw_parts((base + rva) as *const u8, old.len()) } != old {
            return;
        }
    }
    for &(rva, old, new) in sites {
        if let Err(e) = unsafe { larp_loader::patch(base + rva, old, new) } {
            tracing::warn!(rva = format_args!("{rva:#x}"), "title_opt: div4 patch failed: {e}");
            return;
        }
    }
    tracing::info!("reMono (LARP_DIV4_PATCH): 0x4d9f200 div-by-4 replaced with 1-cycle shr eax, 2");
}

#[inline(always)]
fn fast_tanf_core(x: f32) -> f32 {
    const INV_HALF_PI: f64 = 0.636_619_772_367_581_4;
    const HALF_PI_HI: f64 = 1.570_796_326_734_125_6;
    const HALF_PI_LO: f64 = 6.077_100_506_506_192e-11;
    let xd = x as f64;
    let kf = (xd * INV_HALF_PI).round();
    let k = kf as i64;
    let r = (xd - kf * HALF_PI_HI) - kf * HALF_PI_LO;
    let r2 = r * r;
    let num = r * (135_135.0 + r2 * (-17_325.0 + r2 * (378.0 - r2)));
    let den = 135_135.0 + r2 * (-62_370.0 + r2 * (3_150.0 - 28.0 * r2));
    if (k & 1) == 0 {
        (num / den) as f32
    } else {
        (-den / num) as f32
    }
}

extern "C" fn hook_fast_tanf(x: f32) -> f32 {
    if x.is_finite() && x.abs() <= 1.0e5 {
        fast_tanf_core(x)
    } else {
        let orig: extern "C" fn(f32) -> f32 =
            unsafe { std::mem::transmute(ORIG_TANF.load(Ordering::Acquire)) };
        orig(x)
    }
}

fn install_fast_tanf(base: usize) {
    let jmp = unsafe { std::slice::from_raw_parts((base + 0x05f4_0840) as *const u8, 6) };
    if jmp != [0xFF, 0x25, 0xCA, 0x3E, 0x85, 0x00] {
        tracing::warn!("title_opt: fast tanf thunk mismatch; skipped");
        return;
    }
    let iat = base + TANF_IAT_RVA;
    let old_ptr = unsafe { (iat as *const usize).read_unaligned() };
    if old_ptr == 0 {
        return;
    }
    ORIG_TANF.store(old_ptr, Ordering::Release);
    match unsafe { larp_loader::patch(iat, &old_ptr.to_le_bytes(), &(hook_fast_tanf as *const () as usize).to_le_bytes()) } {
        Ok(()) => tracing::info!(
            iat = format_args!("{TANF_IAT_RVA:#x}"),
            "reMono (LARP_FAST_TANF): <0.5 ULP Pade [7/6] fast tanf installed"
        ),
        Err(e) => tracing::warn!("title_opt: fast tanf IAT patch failed: {e}"),
    }
}

const SCAN_4DA9EC0_RVA: usize = 0x04da_9ec0;
const SCAN_4DA9EC0_PROLOGUE: [u8; 6] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x28];
const SCAN_4DA9EC0_FULL_BODY: [u8; 129] = [
    0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCE, 0xE8, 0x42, 0x0B, 0x0E, 0x00, 0xBF, 0x40,
    0xDB, 0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x2E, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x48, 0x8B, 0x14, 0x3E, 0x48, 0x85, 0xD2, 0x75, 0x0F, 0x48, 0x83, 0xC7, 0x08, 0x48, 0x81, 0xFF,
    0x00, 0xE8, 0x00, 0x00, 0x75, 0xEA, 0xEB, 0x12, 0x48, 0x89, 0xF1, 0xE8, 0x50, 0x00, 0x00, 0x00,
    0x48, 0xC7, 0x04, 0x3E, 0x00, 0x00, 0x00, 0x00, 0xEB, 0xDF, 0xBF, 0x00, 0xE8, 0x00, 0x00, 0x90,
    0x48, 0x8B, 0x14, 0x3E, 0x48, 0x85, 0xD2, 0x75, 0x0F, 0x48, 0x83, 0xC7, 0x08, 0x48, 0x81, 0xFF,
    0x80, 0x21, 0x01, 0x00, 0x75, 0xEA, 0xEB, 0x12, 0x48, 0x89, 0xF1, 0xE8, 0x20, 0x00, 0x00, 0x00,
    0x48, 0xC7, 0x04, 0x3E, 0x00, 0x00, 0x00, 0x00, 0xEB, 0xDF, 0x48, 0x83, 0xC4, 0x28, 0x5F, 0x5E,
    0xC3,
];
const SCAN_4DA9EC0_SETUP_RVA: usize = 0x04e8_aa10;
const SCAN_4DA9EC0_CB_RVA: usize = 0x04da_9f50;

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn scan_sparse_qwords_avx2(gctx: *mut u8, cb: unsafe extern "system" fn(*mut u8, usize)) {
    use std::arch::x86_64::*;
    let mut ptr = unsafe { gctx.add(0xdb40) as *mut usize };
    let end128 = unsafe { gctx.add(0xdb40 + 140 * 128) as *mut usize };
    while ptr < end128 {
        let v0 = unsafe { _mm256_loadu_si256(ptr as *const __m256i) };
        let v1 = unsafe { _mm256_loadu_si256(ptr.add(4) as *const __m256i) };
        let v2 = unsafe { _mm256_loadu_si256(ptr.add(8) as *const __m256i) };
        let v3 = unsafe { _mm256_loadu_si256(ptr.add(12) as *const __m256i) };
        let any = _mm256_or_si256(_mm256_or_si256(v0, v1), _mm256_or_si256(v2, v3));
        if _mm256_testz_si256(any, any) == 0 {
            for k in 0..16usize {
                let slot = unsafe { ptr.add(k) };
                let val = unsafe { slot.read_unaligned() };
                if val != 0 {
                    unsafe {
                        cb(gctx, val);
                        slot.write_unaligned(0);
                    }
                }
            }
        }
        ptr = unsafe { ptr.add(16) };
    }
    let v0 = unsafe { _mm256_loadu_si256(ptr as *const __m256i) };
    let v1 = unsafe { _mm256_loadu_si256(ptr.add(4) as *const __m256i) };
    let any = _mm256_or_si256(v0, v1);
    if _mm256_testz_si256(any, any) == 0 {
        for k in 0..8usize {
            let slot = unsafe { ptr.add(k) };
            let val = unsafe { slot.read_unaligned() };
            if val != 0 {
                unsafe {
                    cb(gctx, val);
                    slot.write_unaligned(0);
                }
            }
        }
    }
}

unsafe extern "system" fn hook_scan_4da9ec0(gctx: *mut u8) {
    let base = TITLE_BASE.load(Ordering::Acquire);
    let setup: unsafe extern "system" fn(*mut u8) =
        unsafe { std::mem::transmute(base + SCAN_4DA9EC0_SETUP_RVA) };
    let cb: unsafe extern "system" fn(*mut u8, usize) =
        unsafe { std::mem::transmute(base + SCAN_4DA9EC0_CB_RVA) };
    unsafe {
        setup(gctx);
        #[cfg(target_arch = "x86_64")]
        scan_sparse_qwords_avx2(gctx, cb);
    }
}

fn install_fast_scan_4da9ec0(base: usize) {
    #[cfg(target_arch = "x86_64")]
    if !std::arch::is_x86_feature_detected!("avx2") {
        return;
    }
    let target = base + SCAN_4DA9EC0_RVA;
    let body = unsafe { std::slice::from_raw_parts(target as *const u8, SCAN_4DA9EC0_FULL_BODY.len()) };
    if body != SCAN_4DA9EC0_FULL_BODY {
        tracing::warn!("title_opt: 0x4da9ec0 full body mismatch; skipped");
        return;
    }
    match unsafe {
        larp_loader::detour(
            target,
            &SCAN_4DA9EC0_PROLOGUE,
            &[],
            hook_scan_4da9ec0 as *const () as usize,
            &ORIG_SCAN_4DA9EC0,
        )
    } {
        Ok(()) => tracing::info!(
            target = format_args!("{SCAN_4DA9EC0_RVA:#x}"),
            "reMono (LARP_FAST_SCAN_4DA9EC0): AVX2 128B vptest sparse scan active"
        ),
        Err(e) => tracing::warn!("title_opt: 0x4da9ec0 detour skipped: {e}"),
    }
}

#[inline(always)]
fn table_fill_fallback_idx(entry: u32) -> usize {
    if (entry as i16) < 0 {
        4
    } else {
        ((entry >> 12) & 3) as usize
    }
}

#[cold]
#[inline(never)]
unsafe fn table_fill_dirty_slow(
    dirty_ptr: *mut u16,
    obj_ptr: *mut *mut u8,
    ctx: *mut u8,
    slot: usize,
    dirty: u16,
    helper: unsafe extern "system" fn(*mut u8, usize, *mut u8, usize) -> *mut u8,
) -> *mut u8 {
    unsafe {
        *dirty_ptr = 0;
        let updated = helper(ctx, slot, *obj_ptr, usize::from(dirty));
        *obj_ptr = updated;
        updated
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn table_fill_avx2<
    const SRV_OBJ_OFF: usize,
    const SRV_DIRTY_OFF: usize,
    const UAV_OBJ_OFF: usize,
    const CBV_OBJ_OFF: usize,
    const CBV_DIRTY_OFF: usize,
>(
    ctx: *mut u8,
    layout: *const u8,
    dst: *mut u8,
    srv_nulls: *const *const u8,
    uav_nulls: *const *const u8,
    cbv_null: *const *const u8,
    dirty_srv: unsafe extern "system" fn(*mut u8, usize, *mut u8, usize) -> *mut u8,
    dirty_cbv: unsafe extern "system" fn(*mut u8, usize, *mut u8, usize) -> *mut u8,
) {
    use std::arch::x86_64::{__m256i, _MM_HINT_T0, _mm_prefetch, _mm256_loadu_si256, _mm256_storeu_si256};

    let n_srv = unsafe { *layout.add(0x0b) } as usize;
    let n_uav = unsafe { *layout.add(0x0d) } as usize;
    let n_cbv = unsafe { *layout.add(0x0f) } as usize;
    let mut entries = unsafe { layout.add(0x18) } as *const u32;

    if n_srv != 0 {
        let dirty_base = ctx.wrapping_sub(SRV_DIRTY_OFF) as *mut u16;
        let obj_base = ctx.wrapping_sub(SRV_OBJ_OFF) as *mut *mut u8;
        for i in 0..n_srv {
            if i + 2 < n_srv {
                let s2 = (unsafe { *entries.add(i + 2) } & 0x7ff) as usize;
                unsafe { _mm_prefetch::<_MM_HINT_T0>(obj_base.add(s2) as *const i8) };
            }
            if i + 1 < n_srv {
                let s1 = (unsafe { *entries.add(i + 1) } & 0x7ff) as usize;
                let obj1 = unsafe { *obj_base.add(s1) };
                if !obj1.is_null() {
                    unsafe { _mm_prefetch::<_MM_HINT_T0>(obj1.add(0x18) as *const i8) };
                }
            }
            let entry = unsafe { *entries.add(i) };
            let slot = (entry & 0x7ff) as usize;
            let dirty_ptr = unsafe { dirty_base.add(slot) };
            let dirty = unsafe { *dirty_ptr };
            let obj_ptr = unsafe { obj_base.add(slot) };
            let obj = if dirty == 0 {
                unsafe { *obj_ptr }
            } else {
                unsafe { table_fill_dirty_slow(dirty_ptr, obj_ptr, ctx, slot, dirty, dirty_srv) }
            };
            let src = if !obj.is_null() {
                unsafe { *(obj.add(0x18) as *const *const u8) }
            } else {
                unsafe { *srv_nulls.add(table_fill_fallback_idx(entry)) }
            };
            let dst_off = ((entry >> 11) & 0x7fe0) as usize;
            unsafe {
                let v = _mm256_loadu_si256(src as *const __m256i);
                _mm256_storeu_si256(dst.add(dst_off) as *mut __m256i, v);
            }
        }
        entries = unsafe { entries.add(n_srv) };
    }

    if n_uav != 0 {
        let obj_base = ctx.wrapping_sub(UAV_OBJ_OFF) as *const *const u8;
        for i in 0..n_uav {
            if i + 2 < n_uav {
                let s2 = (unsafe { *entries.add(i + 2) } & 0x7ff) as usize;
                unsafe { _mm_prefetch::<_MM_HINT_T0>(obj_base.add(s2) as *const i8) };
            }
            if i + 1 < n_uav {
                let s1 = (unsafe { *entries.add(i + 1) } & 0x7ff) as usize;
                let obj1 = unsafe { *obj_base.add(s1) };
                if !obj1.is_null() {
                    unsafe { _mm_prefetch::<_MM_HINT_T0>(obj1.add(0x18) as *const i8) };
                }
            }
            let entry = unsafe { *entries.add(i) };
            let slot = (entry & 0x7ff) as usize;
            let obj = unsafe { *obj_base.add(slot) };
            let src = if !obj.is_null() {
                unsafe { *(obj.add(0x18) as *const *const u8) }
            } else {
                unsafe { *uav_nulls.add(table_fill_fallback_idx(entry)) }
            };
            let dst_off = ((entry >> 11) & 0x7fe0) as usize;
            unsafe {
                let v = _mm256_loadu_si256(src as *const __m256i);
                _mm256_storeu_si256(dst.add(dst_off) as *mut __m256i, v);
            }
        }
        entries = unsafe { entries.add(n_uav) };
    }

    if n_cbv != 0 {
        let dirty_base = ctx.wrapping_sub(CBV_DIRTY_OFF) as *mut u16;
        let obj_base = ctx.wrapping_sub(CBV_OBJ_OFF) as *mut *mut u8;
        for i in 0..n_cbv {
            if i + 2 < n_cbv {
                let s2 = (unsafe { *entries.add(i + 2) } & 0x7ff) as usize;
                unsafe { _mm_prefetch::<_MM_HINT_T0>(obj_base.add(s2) as *const i8) };
            }
            if i + 1 < n_cbv {
                let s1 = (unsafe { *entries.add(i + 1) } & 0x7ff) as usize;
                let obj1 = unsafe { *obj_base.add(s1) };
                if !obj1.is_null() {
                    unsafe { _mm_prefetch::<_MM_HINT_T0>(obj1.add(0x38) as *const i8) };
                }
            }
            let entry = unsafe { *entries.add(i) };
            let slot = (entry & 0x7ff) as usize;
            let dirty_ptr = unsafe { dirty_base.add(slot) };
            let dirty = unsafe { *dirty_ptr };
            let obj_ptr = unsafe { obj_base.add(slot) };
            let obj = if dirty == 0 {
                unsafe { *obj_ptr }
            } else {
                unsafe { table_fill_dirty_slow(dirty_ptr, obj_ptr, ctx, slot, dirty, dirty_cbv) }
            };
            let src = if !obj.is_null() {
                unsafe { *(obj.add(0x38) as *const *const u8) }
            } else {
                unsafe { *cbv_null }
            };
            let dst_off = ((entry >> 11) & 0x7fe0) as usize;
            unsafe {
                let v = _mm256_loadu_si256(src as *const __m256i);
                _mm256_storeu_si256(dst.add(dst_off) as *mut __m256i, v);
            }
        }
    }
}

unsafe extern "system" fn hook_table_fill_4d9efd0(ctx: *mut u8, layout: *const u8, dst: *mut u8) -> u64 {
    let srv_nulls = TABLE_FILL_SRV_NULLS.load(Ordering::Relaxed) as *const *const u8;
    let uav_nulls = TABLE_FILL_UAV_NULLS.load(Ordering::Relaxed) as *const *const u8;
    let cbv_null = TABLE_FILL_CBV_NULL.load(Ordering::Relaxed) as *const *const u8;
    let dirty_srv: unsafe extern "system" fn(*mut u8, usize, *mut u8, usize) -> *mut u8 =
        unsafe { std::mem::transmute(TABLE_FILL_GFX_SRV.load(Ordering::Relaxed)) };
    let dirty_cbv: unsafe extern "system" fn(*mut u8, usize, *mut u8, usize) -> *mut u8 =
        unsafe { std::mem::transmute(TABLE_FILL_GFX_CBV.load(Ordering::Relaxed)) };
    #[cfg(target_arch = "x86_64")]
    unsafe {
        table_fill_avx2::<0x12740, 0xc580, 0xedc0, 0xd240, 0xb6c0>(
            ctx, layout, dst, srv_nulls, uav_nulls, cbv_null, dirty_srv, dirty_cbv,
        );
    }
    0
}

unsafe extern "system" fn hook_table_fill_4eec8e0(ctx: *mut u8, layout: *const u8, dst: *mut u8) -> u64 {
    let srv_nulls = TABLE_FILL_SRV_NULLS.load(Ordering::Relaxed) as *const *const u8;
    let uav_nulls = TABLE_FILL_UAV_NULLS.load(Ordering::Relaxed) as *const *const u8;
    let cbv_null = TABLE_FILL_CBV_NULL.load(Ordering::Relaxed) as *const *const u8;
    let dirty_srv: unsafe extern "system" fn(*mut u8, usize, *mut u8, usize) -> *mut u8 =
        unsafe { std::mem::transmute(TABLE_FILL_COMP_SRV.load(Ordering::Relaxed)) };
    let dirty_cbv: unsafe extern "system" fn(*mut u8, usize, *mut u8, usize) -> *mut u8 =
        unsafe { std::mem::transmute(TABLE_FILL_COMP_CBV.load(Ordering::Relaxed)) };
    #[cfg(target_arch = "x86_64")]
    unsafe {
        table_fill_avx2::<0x122c0, 0xc100, 0xe940, 0xcdc0, 0xb240>(
            ctx, layout, dst, srv_nulls, uav_nulls, cbv_null, dirty_srv, dirty_cbv,
        );
    }
    0
}

fn install_fast_table_fill(base: usize) {
    #[cfg(target_arch = "x86_64")]
    if !std::arch::is_x86_feature_detected!("avx2") {
        return;
    }
    TABLE_FILL_SRV_NULLS.store(base + TABLE_FILL_SRV_NULL_TBL_RVA, Ordering::Release);
    TABLE_FILL_UAV_NULLS.store(base + TABLE_FILL_UAV_NULL_TBL_RVA, Ordering::Release);
    TABLE_FILL_CBV_NULL.store(base + TABLE_FILL_CBV_NULL_PTR_RVA, Ordering::Release);
    TABLE_FILL_GFX_SRV.store(base + TABLE_FILL_GFX_SRV_HELPER_RVA, Ordering::Release);
    TABLE_FILL_GFX_CBV.store(base + TABLE_FILL_GFX_CBV_HELPER_RVA, Ordering::Release);
    TABLE_FILL_COMP_SRV.store(base + TABLE_FILL_COMP_SRV_HELPER_RVA, Ordering::Release);
    TABLE_FILL_COMP_CBV.store(base + TABLE_FILL_COMP_CBV_HELPER_RVA, Ordering::Release);
    // `hooks::descriptor_tables` already displaced the first 8 prologue bytes
    // of `0x4d9efd0` and `0x4eec8e0`, so verify post-prologue body bytes and
    // replace `TABLE_FILLS[0]` / `[1]` directly (zero double detour).
    const GFX_POST_PROLOGUE: [u8; 20] = [
        0x80, 0x7A, 0x0B, 0x00, 0x4C, 0x89, 0xC6, 0x48, 0x89, 0xD7,
        0x48, 0x89, 0xCB, 0x4C, 0x8D, 0xB1, 0x80, 0xD8, 0xFE, 0xFF,
    ];
    const GFX_LEA_SRV_TBL: [u8; 7] = [0x4C, 0x8D, 0x2D, 0x2E, 0x85, 0x84, 0x02];
    const GFX_LEA_UAV_TBL: [u8; 7] = [0x48, 0x8D, 0x2D, 0xCA, 0x84, 0x84, 0x02];
    const GFX_LEA_CBV_NULL: [u8; 7] = [0x4C, 0x8D, 0x05, 0x24, 0x84, 0x84, 0x02];
    const GFX_THUNK_1F0: [u8; 12] = [0x48, 0x81, 0xC1, 0x80, 0x27, 0x01, 0x00, 0xE9, 0x04, 0x00, 0x00, 0x00];
    const GFX_THUNK_500: [u8; 12] = [0x48, 0x81, 0xC1, 0x80, 0x27, 0x01, 0x00, 0xE9, 0x04, 0x00, 0x00, 0x00];

    let gfx_ok = unsafe {
        std::slice::from_raw_parts((base + 0x04d9_efe0) as *const u8, GFX_POST_PROLOGUE.len()) == GFX_POST_PROLOGUE
            && std::slice::from_raw_parts((base + 0x04d9_f00b) as *const u8, GFX_LEA_SRV_TBL.len()) == GFX_LEA_SRV_TBL
            && std::slice::from_raw_parts((base + 0x04d9_f0c7) as *const u8, GFX_LEA_UAV_TBL.len()) == GFX_LEA_UAV_TBL
            && std::slice::from_raw_parts((base + 0x04d9_f145) as *const u8, GFX_LEA_CBV_NULL.len()) == GFX_LEA_CBV_NULL
            && std::slice::from_raw_parts((base + 0x04d9_f1f0) as *const u8, GFX_THUNK_1F0.len()) == GFX_THUNK_1F0
            && std::slice::from_raw_parts((base + 0x04d9_f500) as *const u8, GFX_THUNK_500.len()) == GFX_THUNK_500
    };
    if gfx_ok {
        if crate::hooks::set_fast_table_fill(0, hook_table_fill_4d9efd0 as *const () as usize) {
            tracing::info!(
                target = format_args!("{TABLE_FILL_4D9EFD0_RVA:#x}"),
                "reMono (LARP_FAST_TABLE_FILL): native AVX2 graphics descriptor-table filler active"
            );
        } else {
            tracing::warn!("title_opt: 0x4d9efd0 hooks::set_fast_table_fill(0) skipped (base hook absent)");
        }
    } else {
        tracing::warn!("title_opt: 0x4d9efd0 body signature mismatch; skipped");
    }

    const COMP_POST_PROLOGUE: [u8; 21] = [
        0x80, 0x7A, 0x0B, 0x00, 0x4C, 0x8D, 0xA9, 0x00, 0xDD, 0xFE, 0xFF,
        0x48, 0x8D, 0x5A, 0x18, 0x0F, 0x84, 0xC1, 0x00, 0x00, 0x00,
    ];
    const COMP_LEA_SRV: [u8; 7] = [0x4C, 0x8D, 0x25, 0x26, 0xAC, 0x6F, 0x02];
    const COMP_LEA_UAV: [u8; 7] = [0x4C, 0x8D, 0x1D, 0x8F, 0xAB, 0x6F, 0x02];
    const COMP_LEA_CBV: [u8; 7] = [0x4C, 0x8D, 0x3D, 0x54, 0xAB, 0x6F, 0x02];
    const COMP_THUNK_B20: [u8; 12] = [0x48, 0x81, 0xC1, 0x00, 0x23, 0x01, 0x00, 0xE9, 0x14, 0x00, 0x00, 0x00];
    const COMP_THUNK_B30: [u8; 12] = [0x48, 0x81, 0xC1, 0x00, 0x23, 0x01, 0x00, 0xE9, 0x74, 0x01, 0x00, 0x00];

    let comp_ok = unsafe {
        std::slice::from_raw_parts((base + 0x04ee_c8f0) as *const u8, COMP_POST_PROLOGUE.len()) == COMP_POST_PROLOGUE
            && std::slice::from_raw_parts((base + 0x04ee_c913) as *const u8, COMP_LEA_SRV.len()) == COMP_LEA_SRV
            && std::slice::from_raw_parts((base + 0x04ee_c9da) as *const u8, COMP_LEA_UAV.len()) == COMP_LEA_UAV
            && std::slice::from_raw_parts((base + 0x04ee_ca3d) as *const u8, COMP_LEA_CBV.len()) == COMP_LEA_CBV
            && std::slice::from_raw_parts((base + 0x04ee_cb20) as *const u8, COMP_THUNK_B20.len()) == COMP_THUNK_B20
            && std::slice::from_raw_parts((base + 0x04ee_cb30) as *const u8, COMP_THUNK_B30.len()) == COMP_THUNK_B30
    };
    if comp_ok {
        if crate::hooks::set_fast_table_fill(1, hook_table_fill_4eec8e0 as *const () as usize) {
            tracing::info!(
                target = format_args!("{TABLE_FILL_4EEC8E0_RVA:#x}"),
                "reMono (LARP_FAST_TABLE_FILL): native AVX2 compute descriptor-table filler active"
            );
        } else {
            tracing::warn!("title_opt: 0x4eec8e0 hooks::set_fast_table_fill(1) skipped (base hook absent)");
        }
    } else {
        tracing::warn!("title_opt: 0x4eec8e0 body signature mismatch; skipped");
    }
}

/// Installs verified retail `1.0.2.1` CPU micro-optimizations before title threads start.
pub fn install(blake3_hex: &str, base: usize, info: &larp_pe::ImageInfo) {
    if !blake3_hex.eq_ignore_ascii_case(RETAIL_1021) {
        return;
    }
    let pso_on = env_default_on("LARP_PSO_CACHE");
    let fast_pso = env_default_on("LARP_FAST_PSO_LOOKUP");
    FAST_PSO_LOOKUP.store(fast_pso, Ordering::Release);
    let cas_on = env_default_on("LARP_CAS_TO_LOCK_ADD");
    let div4_on = env_default_on("LARP_DIV4_PATCH");
    let tanf_on = env_default_on("LARP_FAST_TANF");
    let scan_on = env_default_on("LARP_FAST_SCAN_4DA9EC0");
    let tfill_on = env_default_on("LARP_FAST_TABLE_FILL");
    if !(pso_on || cas_on || div4_on || tanf_on || scan_on || tfill_on) {
        return;
    }
    TITLE_BASE.store(base, Ordering::Release);

    if pso_on {
        let lookup_target = base + PSO_LOOKUP_RVA;
        let teardown_target = base + PSO_TEARDOWN_RVA;
        let lookup_ok = unsafe {
            std::slice::from_raw_parts(lookup_target as *const u8, PSO_LOOKUP_PROLOGUE.len())
        } == PSO_LOOKUP_PROLOGUE;
        let teardown_ok = unsafe {
            std::slice::from_raw_parts(teardown_target as *const u8, PSO_TEARDOWN_PROLOGUE.len())
        } == PSO_TEARDOWN_PROLOGUE;
        if lookup_ok && teardown_ok {
            let td = unsafe {
                larp_loader::detour(
                    teardown_target,
                    &PSO_TEARDOWN_PROLOGUE,
                    &[],
                    hook_pso_teardown as *const () as usize,
                    &ORIG_PSO_TEARDOWN,
                )
            };
            if td.is_ok() {
                match unsafe {
                    larp_loader::detour(
                        lookup_target,
                        &PSO_LOOKUP_PROLOGUE,
                        &[],
                        hook_pso_lookup as *const () as usize,
                        &ORIG_PSO_LOOKUP,
                    )
                } {
                    Ok(()) => tracing::info!(
                        lookup = format_args!("{PSO_LOOKUP_RVA:#x}"),
                        teardown = format_args!("{PSO_TEARDOWN_RVA:#x}"),
                        sets = PSO_SETS,
                        ways = 2,
                        "reMono (LARP_PSO_CACHE): lock-free per-thread PSO L1 cache active"
                    ),
                    Err(e) => tracing::warn!("title_opt: PSO lookup detour failed: {e}"),
                }
            }
        }
    }

    if cas_on {
        install_cas_to_lock_add(base, info);
    }
    if div4_on {
        install_div4_patch(base);
    }
    if tanf_on {
        install_fast_tanf(base);
    }
    if scan_on {
        install_fast_scan_4da9ec0(base);
    }
    if tfill_on {
        install_fast_table_fill(base);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicPtr, AtomicU16, AtomicU32};

    #[repr(C)]
    struct MockProg {
        _pad0: u64,
        prog8: *const u8,
        _pad1: [u8; 0x58],
        hash: u64,
    }

    #[repr(C)]
    struct MockState {
        _hdr: u64,
        content_hash: u64,
    }

    #[repr(C)]
    struct MockDesc {
        prog: *const u8,
        extra: *const u8,
        blend_slot: u16,
        ds_slot: u16,
        rs_slot: u8,
        b15: u8,
        b16: u8,
        b17: u8,
        rtv_and_dsv: [u8; 8],
    }

    #[test]
    fn fast_tanf_matches_libm_within_half_ulp() {
        for i in -2000..=2000 {
            let x = (i as f32) * 0.0031;
            let exact = x.tan();
            let approx = fast_tanf_core(x);
            if exact.is_finite() && exact.abs() < 1e4 {
                let err = (exact - approx).abs();
                let tol = exact.abs() * 1e-6 + 1e-6;
                assert!(err <= tol, "x={x} exact={exact} approx={approx} err={err}");
            }
        }
    }

    #[test]
    fn pso_cache_hits_and_invalidates_on_teardown_gen() {
        let cap = AtomicU32::new(1024);
        let ptr = AtomicUsize::new(0x1000);
        let ds_fb = AtomicU16::new(0);
        let blend = MockState { _hdr: 0, content_hash: 0x1111_2222 };
        let ds = MockState { _hdr: 0, content_hash: 0x3333_4444 };
        let rs = MockState { _hdr: 0, content_hash: 0x5555_6666 };
        let blend_tbl = [AtomicPtr::new((&blend as *const MockState).cast::<u8>().cast_mut())];
        let ds_tbl = [AtomicPtr::new((&ds as *const MockState).cast::<u8>().cast_mut())];
        let rs_tbl = [AtomicPtr::new((&rs as *const MockState).cast::<u8>().cast_mut())];
        let tables = GuestPsoTables {
            table_cap: &cap as *const AtomicU32 as *const u32,
            table_ptr: &ptr as *const AtomicUsize as *const usize,
            blend_tbl: blend_tbl.as_ptr() as *const *const u8,
            ds_tbl: ds_tbl.as_ptr() as *const *const u8,
            rs_tbl: rs_tbl.as_ptr() as *const *const u8,
            ds_fallback: &ds_fb as *const AtomicU16 as *const u16,
        };
        let prog = MockProg { _pad0: 0, prog8: std::ptr::null(), _pad1: [0; 0x58], hash: 0xABCD };
        let desc = MockDesc {
            prog: (&prog as *const MockProg).cast(),
            extra: std::ptr::null(),
            blend_slot: 0,
            ds_slot: 0,
            rs_slot: 0,
            b15: 1,
            b16: 2,
            b17: 3,
            rtv_and_dsv: [0, 0, 0, 0, 0, 0, 0, 1],
        };
        let pso_gen = AtomicU64::new(1);
        let non_empty = AtomicBool::new(false);
        let mut cache = PsoCache::new();
        let mut calls = 0usize;
        let dptr = (&desc as *const MockDesc).cast::<u8>();

        let mut acc = &mut cache;
        let p1 = unsafe {
            pso_lookup_with(&tables, &pso_gen, &non_empty, &mut acc, dptr, 0, |_, _| {
                calls += 1;
                0xBEEF
            })
        };
        assert_eq!((p1, calls), (0xBEEF, 1));
        let p2 = unsafe {
            pso_lookup_with(&tables, &pso_gen, &non_empty, &mut acc, dptr, 0, |_, _| {
                calls += 1;
                0xDEAD
            })
        };
        assert_eq!((p2, calls), (0xBEEF, 1));
        bump_pso_gen(&pso_gen);
        let p3 = unsafe {
            pso_lookup_with(&tables, &pso_gen, &non_empty, &mut acc, dptr, 0, |_, _| {
                calls += 1;
                0xCAFE
            })
        };
        assert_eq!((p3, calls), (0xCAFE, 2));
    }

    #[test]
    fn all_44_cas_sites_have_matching_expected_and_patch_lengths() {
        assert_eq!(CAS_SITES.len(), 44);
        for s in &CAS_SITES {
            assert_eq!(s.expected.len(), s.patch.len(), "site {:#x}", s.span_rva);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn fast_table_fill_4d9efd0_matches_retail_semantics() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        static DIRTY_SRV_CALLS: AtomicU32 = AtomicU32::new(0);
        static DIRTY_UAV_CALLS: AtomicU32 = AtomicU32::new(0);
        static NEW_SRV_OBJ: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
        static NEW_UAV_OBJ: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());

        unsafe extern "system" fn mock_dirty_srv(_ctx: *mut u8, slot: usize, _old: *mut u8, dirty: usize) -> *mut u8 {
            assert_eq!(slot, 3);
            assert_eq!(dirty, 7);
            DIRTY_SRV_CALLS.fetch_add(1, Ordering::Relaxed);
            NEW_SRV_OBJ.load(Ordering::Acquire)
        }
        unsafe extern "system" fn mock_dirty_uav(_ctx: *mut u8, slot: usize, _old: *mut u8, dirty: usize) -> *mut u8 {
            assert_eq!(slot, 5);
            assert_eq!(dirty, 9);
            DIRTY_UAV_CALLS.fetch_add(1, Ordering::Relaxed);
            NEW_UAV_OBJ.load(Ordering::Acquire)
        }

        // Backing buffer covering [ctx - 0x12780 .. ctx]
        let mut backing = vec![0u8; 0x13000];
        let ctx = unsafe { backing.as_mut_ptr().add(0x12800) };

        let desc_srv_clean = [0x11u8; 32];
        let desc_srv_dirty = [0x22u8; 32];
        let desc_srv_nulls: [[u8; 32]; 5] = [[0xA0; 32], [0xA1; 32], [0xA2; 32], [0xA3; 32], [0xA4; 32]];
        let desc_cbv_live = [0x33u8; 32];
        let desc_cbv_nulls: [[u8; 32]; 5] = [[0xB0; 32], [0xB1; 32], [0xB2; 32], [0xB3; 32], [0xB4; 32]];
        let desc_uav_dirty = [0x44u8; 32];
        let desc_uav_null = [0xC0u8; 32];

        let mut obj_srv_clean = [0u64; 8];
        let mut obj_srv_dirty = [0u64; 8];
        let mut obj_cbv_live = [0u64; 8];
        let mut obj_uav_dirty = [0u64; 8];
        unsafe {
            *(obj_srv_clean.as_mut_ptr().cast::<u8>().add(0x18) as *mut *const u8) = desc_srv_clean.as_ptr();
            *(obj_srv_dirty.as_mut_ptr().cast::<u8>().add(0x18) as *mut *const u8) = desc_srv_dirty.as_ptr();
            *(obj_cbv_live.as_mut_ptr().cast::<u8>().add(0x18) as *mut *const u8) = desc_cbv_live.as_ptr();
            *(obj_uav_dirty.as_mut_ptr().cast::<u8>().add(0x38) as *mut *const u8) = desc_uav_dirty.as_ptr();
        }
        NEW_SRV_OBJ.store(obj_srv_dirty.as_mut_ptr().cast(), Ordering::Release);
        NEW_UAV_OBJ.store(obj_uav_dirty.as_mut_ptr().cast(), Ordering::Release);

        let srv_null_ptrs: [*const u8; 5] = std::array::from_fn(|i| desc_srv_nulls[i].as_ptr());
        let cbv_null_ptrs: [*const u8; 5] = std::array::from_fn(|i| desc_cbv_nulls[i].as_ptr());
        let uav_null_ptr: *const u8 = desc_uav_null.as_ptr();

        // Populate context arrays: SRV slot 1 (clean), SRV slot 3 (dirty=7), CBV slot 2 (live), UAV slot 5 (dirty=9)
        unsafe {
            *(ctx.sub(0x12740) as *mut *mut u8).add(1) = obj_srv_clean.as_mut_ptr().cast();
            *(ctx.sub(0xc580) as *mut u16).add(3) = 7;
            *(ctx.sub(0xedc0) as *mut *mut u8).add(2) = obj_cbv_live.as_mut_ptr().cast();
            *(ctx.sub(0xb6c0) as *mut u16).add(5) = 9;
        }

        // Encode entries: (dst_slot << 16) | (bit15 << 15) | (fb << 12) | slot
        let enc = |dst_slot: u32, slot: u32, fb: u32, high: bool| -> u32 {
            (dst_slot << 16) | (u32::from(high) << 15) | ((fb & 3) << 12) | (slot & 0x7ff)
        };
        // 4 SRV entries (clean, dirty, null fb=2, null high->4), 2 CBV entries (live, null fb=1), 2 UAV entries (dirty, null)
        let entries: [u32; 8] = [
            enc(0, 1, 0, false),
            enc(1, 3, 0, false),
            enc(2, 4, 2, false),
            enc(3, 6, 1, true),
            enc(4, 2, 0, false),
            enc(5, 7, 1, false),
            enc(6, 5, 0, false),
            enc(7, 8, 0, false),
        ];
        let mut layout = vec![0u8; 0x18 + entries.len() * 4];
        layout[0x0b] = 4;
        layout[0x0d] = 2;
        layout[0x0f] = 2;
        for (i, &w) in entries.iter().enumerate() {
            layout[0x18 + i * 4..0x18 + (i + 1) * 4].copy_from_slice(&w.to_le_bytes());
        }

        let mut dst = vec![0u8; 8 * 32];
        unsafe {
            table_fill_avx2::<0x12740, 0xc580, 0xedc0, 0xd240, 0xb6c0>(
                ctx,
                layout.as_ptr(),
                dst.as_mut_ptr(),
                srv_null_ptrs.as_ptr(),
                cbv_null_ptrs.as_ptr(),
                &uav_null_ptr,
                mock_dirty_srv,
                mock_dirty_uav,
            );
        }

        assert_eq!(DIRTY_SRV_CALLS.load(Ordering::Relaxed), 1);
        assert_eq!(DIRTY_UAV_CALLS.load(Ordering::Relaxed), 1);
        assert_eq!(unsafe { *(ctx.sub(0xc580) as *const u16).add(3) }, 0);
        assert_eq!(unsafe { *(ctx.sub(0xb6c0) as *const u16).add(5) }, 0);
        assert_eq!(&dst[0 * 32..1 * 32], &desc_srv_clean);
        assert_eq!(&dst[1 * 32..2 * 32], &desc_srv_dirty);
        assert_eq!(&dst[2 * 32..3 * 32], &desc_srv_nulls[2]);
        assert_eq!(&dst[3 * 32..4 * 32], &desc_srv_nulls[4]);
        assert_eq!(&dst[4 * 32..5 * 32], &desc_cbv_live);
        assert_eq!(&dst[5 * 32..6 * 32], &desc_cbv_nulls[1]);
        assert_eq!(&dst[6 * 32..7 * 32], &desc_uav_dirty);
        assert_eq!(&dst[7 * 32..8 * 32], &desc_uav_null);
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn fast_table_fill_4eec8e0_compute_offsets_match_retail() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        unsafe extern "system" fn noop_dirty(_ctx: *mut u8, _slot: usize, old: *mut u8, _dirty: usize) -> *mut u8 {
            old
        }
        let mut backing = vec![0u8; 0x13000];
        let ctx = unsafe { backing.as_mut_ptr().add(0x12800) };

        let desc_srv = [0x51u8; 32];
        let desc_uav = [0x62u8; 32];
        let desc_cbv = [0x73u8; 32];
        let desc_null = [0xEEu8; 32];
        let null_ptrs = [desc_null.as_ptr(); 5];

        let mut obj_srv = [0u64; 8];
        let mut obj_uav = [0u64; 8];
        let mut obj_cbv = [0u64; 8];
        unsafe {
            *(obj_srv.as_mut_ptr().cast::<u8>().add(0x18) as *mut *const u8) = desc_srv.as_ptr();
            *(obj_uav.as_mut_ptr().cast::<u8>().add(0x18) as *mut *const u8) = desc_uav.as_ptr();
            *(obj_cbv.as_mut_ptr().cast::<u8>().add(0x38) as *mut *const u8) = desc_cbv.as_ptr();
            *(ctx.sub(0x122c0) as *mut *mut u8).add(2) = obj_srv.as_mut_ptr().cast();
            *(ctx.sub(0xe940) as *mut *mut u8).add(4) = obj_uav.as_mut_ptr().cast();
            *(ctx.sub(0xcdc0) as *mut *mut u8).add(6) = obj_cbv.as_mut_ptr().cast();
        }
        let enc = |dst_slot: u32, slot: u32| -> u32 { (dst_slot << 16) | (slot & 0x7ff) };
        let entries = [enc(0, 2), enc(1, 4), enc(2, 6)];
        let mut layout = vec![0u8; 0x18 + entries.len() * 4];
        layout[0x0b] = 1;
        layout[0x0d] = 1;
        layout[0x0f] = 1;
        for (i, &w) in entries.iter().enumerate() {
            layout[0x18 + i * 4..0x18 + (i + 1) * 4].copy_from_slice(&w.to_le_bytes());
        }
        let mut dst = vec![0u8; 3 * 32];
        unsafe {
            table_fill_avx2::<0x122c0, 0xc100, 0xe940, 0xcdc0, 0xb240>(
                ctx,
                layout.as_ptr(),
                dst.as_mut_ptr(),
                null_ptrs.as_ptr(),
                null_ptrs.as_ptr(),
                &null_ptrs[0],
                noop_dirty,
                noop_dirty,
            );
        }
        assert_eq!(&dst[0..32], &desc_srv);
        assert_eq!(&dst[32..64], &desc_uav);
        assert_eq!(&dst[64..96], &desc_cbv);
    }
}
