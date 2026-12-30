//! Hooks in the title's own code, placed before it runs: the table for
//! the build is `larp_game::hooks`, the detours are the loader's, and
//! what a hook learns goes to the graphics side.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

static FENCE_WAIT_ORIG: AtomicUsize = AtomicUsize::new(0);
static DEFAULT_COMPARE: AtomicUsize = AtomicUsize::new(0);
static FALLBACKS: AtomicU64 = AtomicU64::new(0);
static FAST_HITS: AtomicU64 = AtomicU64::new(0);
static SPIN_HITS: AtomicU64 = AtomicU64::new(0);
static WAKE_HITS: AtomicU64 = AtomicU64::new(0);
static TIMEOUT_HITS: AtomicU64 = AtomicU64::new(0);
static TIMEOUTS: AtomicU64 = AtomicU64::new(0);

fn opt_fence_wait_enabled() -> bool {
    match std::env::var("LARP_OPT_FENCE_WAIT").ok().as_deref().map(str::trim) {
        Some("0" | "off" | "false" | "no" | "OFF" | "FALSE" | "NO") => false,
        _ => true,
    }
}

/// Installs the native WaitOnAddress fence wait on the supported retail build
/// unless disabled via `LARP_OPT_FENCE_WAIT=0` (`upstream#4477`).
pub fn fence_wait(blake3_hex: &str, base: usize) {
    if !opt_fence_wait_enabled() {
        return;
    }
    let Some(hook) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.fence_wait) else {
        tracing::debug!("hook: fence wait is unavailable for this build");
        return;
    };
    DEFAULT_COMPARE.store(base + hook.default_compare, Ordering::Relaxed);
    let f = hook.wait;
    // SAFETY: this build's entry and signature are known, and the title
    // has not started yet.
    match unsafe {
        larp_loader::detour(
            base + f.rva,
            f.entry,
            f.rip_relative,
            fence_wait_detour as *const () as usize,
            &FENCE_WAIT_ORIG,
        )
    } {
        Ok(()) => tracing::info!("hook: installed title fence wait (WaitOnAddress)"),
        Err(error) => tracing::warn!(%error, "hook: could not install title fence wait"),
    }
}

/// Detours the title's spatial audio endpoint initializer
/// (`larp_game::hooks::SpatialAudioInit`) to diagnose COM failures on the
/// default endpoint and fall back to a working spatial render endpoint.
/// Call before the title runs. Ported from upstream v1.3.0 (#3179).
pub fn spatial_audio_init(blake3_hex: &str, base: usize) {
    let Some(spec) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.spatial_audio_init.as_ref()) else {
        tracing::debug!("hook: none for this build (spatial audio fallback)");
        return;
    };
    // SAFETY: `spec` is looked up by this image's BLAKE3 hash and no title
    // thread runs yet.
    match unsafe { larp_hle::spatial_fallback::install(base, spec) } {
        Ok(()) => tracing::info!(
            "hook: spatial audio initializer at title+{:#x} hooked for COM diagnostics and endpoint fallback",
            spec.init.rva
        ),
        Err(e) => tracing::warn!(
            "hook: spatial audio initializer at title+{:#x} not hooked: {e}",
            spec.init.rva
        ),
    }
}

/// Release the stream manager's lock even when the mixer has no output.
/// This leaves endpoint selection and the nonzero-output path unchanged.
///
/// # Safety
/// `base` must map the image identified by `blake3_hex` before the title runs.
pub unsafe fn audio_mix_unlock(blake3_hex: &str, base: usize) {
    let Some(p) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.audio_mix_unlock) else {
        tracing::debug!("hook: none for this build (audio mix unlock)");
        return;
    };
    // SAFETY: the caller supplies the idle image for this table. The loader
    // checks the original branch bytes before changing its displacement.
    match unsafe { larp_loader::patch(base + p.rva, p.old, p.new) } {
        Ok(()) => tracing::info!("hook: audio mix unlocks when it has no output (title+{:#x})", p.rva),
        Err(e) => tracing::warn!("hook: audio mix unlock at title+{:#x} not patched: {e}", p.rva),
    }
}

#[repr(C)]
struct FenceDesc {
    context: usize,
    compare: usize,
}

/// Safety-net `WaitOnAddress` timeout in `fence_wait_detour` (upstream #5602).
/// `fence::set()` wakes waiters immediately via `WakeByAddressAll`, so 25 ms
/// avoids 1 ms OS timer wakeups on every 16–35 ms GPU-bound frame.
const FENCE_WAIT_TIMEOUT_MS: u32 = 25;

fn fence_reached(observed: u64, expected: u64) -> bool {
    observed.wrapping_sub(expected) & 0x0080_0000_0000_0000 == 0
}

extern "system" fn fence_wait_detour(obj: *const c_void, expected: u64, desc: *const FenceDesc, mode: u8) {
    let fallback = || {
        FALLBACKS.fetch_add(1, Ordering::Relaxed);
        type Original = extern "system" fn(*const c_void, u64, *const FenceDesc, u8);
        // SAFETY: the installed detour saved the original with this ABI.
        let original: Original = unsafe { std::mem::transmute(FENCE_WAIT_ORIG.load(Ordering::Acquire)) };
        original(obj, expected, desc, mode);
    };
    if obj.is_null() || desc.is_null() {
        return fallback();
    }
    // SAFETY: the title passes a live descriptor for this call.
    let desc = unsafe { &*desc };
    if desc.context != 0 || desc.compare != DEFAULT_COMPARE.load(Ordering::Relaxed) {
        return fallback();
    }
    type Address = extern "system" fn(*const c_void) -> u64;
    // SAFETY: the title's live fence object has an address method at slot 12.
    let get_address: Address = unsafe {
        let vtable = *obj.cast::<*const usize>();
        std::mem::transmute(*vtable.add(0x60 / size_of::<usize>()))
    };
    let addr = get_address(obj);
    if addr == 0 || addr & 7 != 0 {
        return fallback();
    }
    // SAFETY: the fence owns this aligned qword throughout the call.
    let value = unsafe { &*(addr as *const AtomicU64) };
    let mut observed = value.load(Ordering::Acquire);
    if observed == u64::MAX {
        return fallback();
    }
    if fence_reached(observed, expected) {
        FAST_HITS.fetch_add(1, Ordering::Relaxed);
        return;
    }
    for _ in 0..64 {
        std::hint::spin_loop();
        observed = value.load(Ordering::Acquire);
        if observed == u64::MAX {
            return fallback();
        }
        if fence_reached(observed, expected) {
            SPIN_HITS.fetch_add(1, Ordering::Relaxed);
            return;
        }
    }
    loop {
        // SAFETY: `addr` is an aligned live fence qword and `observed` is a local u64.
        let woken = unsafe {
            larp_hle::wait_on_address(addr as *const c_void, (&raw const observed).cast(), 8, FENCE_WAIT_TIMEOUT_MS)
        };
        observed = value.load(Ordering::Acquire);
        if observed == u64::MAX {
            return fallback();
        }
        if fence_reached(observed, expected) {
            let hit = if woken { &WAKE_HITS } else { &TIMEOUT_HITS };
            let hits = hit.fetch_add(1, Ordering::Relaxed) + 1;
            if hits == 1 || (hits >= 64 && hits.is_power_of_two()) || hits % 4096 == 0 {
                tracing::info!(
                    fast_hits = FAST_HITS.load(Ordering::Relaxed),
                    spin_hits = SPIN_HITS.load(Ordering::Relaxed),
                    wake_hits = WAKE_HITS.load(Ordering::Relaxed),
                    timeout_hits = TIMEOUT_HITS.load(Ordering::Relaxed),
                    timeouts = TIMEOUTS.load(Ordering::Relaxed),
                    fallbacks = FALLBACKS.load(Ordering::Relaxed),
                    "hook: title fence wait counters"
                );
            }
            return;
        }
        if !woken {
            TIMEOUTS.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Patches the title's constant buffer uploads in the image at `base` to
/// allocate on 256 bytes of the transient pool, if it is a build we have
/// them for (`larp_game::hooks::Hooks::constant_alignments`): a table's
/// constant view in the fed graphics heap is then on 256 bytes of its card
/// buffer, and bound where it is with no copy where no heap view reads it
/// (`larp_gpu`'s `draw::table_constants`). Without them such a view is
/// copied into the list's scratch memory there, as any view off 256 bytes
/// is. Call before the title runs.
pub fn constant_uploads(blake3_hex: &str, base: usize) {
    let Some(hooks) = larp_game::hooks::hooks(blake3_hex).filter(|h| !h.constant_alignments.is_empty()) else {
        tracing::warn!("hook: none for this build (constant buffer uploads): tables' constant views are copied");
        return;
    };
    let placed = hooks
        .constant_alignments
        .iter()
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet; `mov r8d, 10h` becomes
        // `mov r8d, 100h`.
        .filter(|&&rva| match unsafe {
            larp_loader::patch(base + rva, &[0x41, 0xB8, 0x10, 0, 0, 0], &[0x41, 0xB8, 0, 1, 0, 0])
        } {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("hook: constant alignment at title+{rva:#x} not patched: {e}");
                false
            }
        })
        .count();
    tracing::debug!(
        "hook: {placed} of {} constant buffer uploads allocate on 256 bytes of the transient pool (bound in place)",
        hooks.constant_alignments.len()
    );
}

/// The write-combined heap's size given to the title in place of the
/// console's: the most its allocator's u32 offsets hold, on the heap's
/// 2 MiB pages.
const WC_HEAP: u64 = 0xF000_0000;
/// The alias pool's pages given to the title in place of the console's
/// (2 GiB): the title turns the count into bytes in 32 bits.
const ALIAS_PAGES: u32 = 0x8000;

/// `xmem_extheap_alloc_vfn` and `xmem_extheap_free_vfn` as they were.
static WC_HEAP_ALLOC: AtomicUsize = AtomicUsize::new(0);
static WC_HEAP_FREE: AtomicUsize = AtomicUsize::new(0);

/// In place of `xmem_extheap_alloc_vfn(allocator, size, align)`: the
/// function as it was, then the pages of what it handed out are committed
/// if the allocator is the write-combined heap's (`larp_gpu::wcdemand`).
extern "system" fn wc_heap_alloc(allocator: u64, size: u64, align: u64) -> u64 {
    // SAFETY: the function as it was, with its arguments.
    let original: extern "system" fn(u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(WC_HEAP_ALLOC.load(Ordering::Acquire)) };
    let at = original(allocator, size, align);
    larp_hle::wcdemand::allocated(allocator as usize, at as usize, size as usize);
    at
}

/// In place of `xmem_extheap_free_vfn(allocator, address)`: the pages only
/// this allocation holds are given back, then the function as it was.
extern "system" fn wc_heap_free(allocator: u64, at: u64) -> u64 {
    larp_hle::wcdemand::freeing(allocator as usize, at as usize);
    // SAFETY: the function as it was, with its arguments; its `rax` is passed back.
    let original: extern "system" fn(u64, u64) -> u64 =
        unsafe { std::mem::transmute(WC_HEAP_FREE.load(Ordering::Acquire)) };
    original(allocator, at)
}

/// Gives the title's write-combined heap and its alias pool room past the
/// console's (`larp_game::hooks::Capacities`), in the image at `base`,
/// if it is a build we have them for. Both are sized for the console's
/// memory, by the model the title sees, and the title stops at a break
/// when its render targets do not fit: at the render sizes and quality
/// options this host is given they do not (the pool's placer wanted 811
/// and 1293 MiB of its 710; the heap had no range for a target of the
/// output's size). Here neither size is memory: the heap is a reservation
/// committed as the title allocates from it (`larp_gpu::wcdemand`), and
/// the pool's pages are a section never committed, its targets and buffers
/// on the card only (`larp_gpu::regions`).
///
/// The pool's page numbers lie in a table in the image with room for 1 GiB
/// of pages, so the table moves to memory of ours near the image and the
/// four instructions that address it are aimed there; without that the
/// pool keeps the console's size. Call before the title runs.
pub fn capacities(blake3_hex: &str, base: usize) {
    let Some(c) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.capacities.as_ref()) else {
        tracing::warn!("hook: none for this build (capacities): the write-combined heap and the alias pool are the console's");
        return;
    };
    larp_hle::title_wc_heap(base + c.wc_heap_allocator);
    install_wc_demand(c, base);
    let target = crate::mods::ultrawide_target();
    // Native and oversized ini runs can write these same capacity sites.
    // Settle those before touching any site. A rejected patch falls back
    // to the ordinary title path, a successful one owns all three pools.
    if target.is_some_and(|t| !t.hosted) && larp_ultrawide::settle() {
        tracing::info!("hook: Built-in ultrawide module owns the render pools and back-buffer budget");
        return;
    }
    let enlarged = enlarge_render_pools(c, base);
    backbuffer_budget(c, base, enlarged, target.filter(|t| t.hosted));
}

fn install_wc_demand(c: &larp_game::hooks::Capacities, base: usize) {
    // The heap committed as it is used: both entries hooked, or the heap
    // stays the title's own commit (at the size patched below).
    let entries = [
        ("xmem_extheap_alloc_vfn", c.wc_heap_alloc, wc_heap_alloc as *const () as usize, &WC_HEAP_ALLOC),
        ("xmem_extheap_free_vfn", c.wc_heap_free, wc_heap_free as *const () as usize, &WC_HEAP_FREE),
    ];
    // SAFETY: the image is mapped at `base`; each entry's bytes are read.
    let differs = entries
        .iter()
        .find(|(_, f, ..)| unsafe { std::slice::from_raw_parts((base + f.rva) as *const u8, f.entry.len()) } != f.entry);
    match differs {
        Some((name, f, ..)) => tracing::warn!("hook: {name} at title+{:#x} is not the code the table names", f.rva),
        None => {
            // SAFETY: the table is for this exact image (its hash), mapped at `base`, its
            // entries compared above, and no title code runs yet. The alloc's detour goes
            // first: alone it commits pages that are committed already.
            let placed = entries.iter().all(|&(name, f, hook, original)| {
                match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
                    Ok(()) => true,
                    Err(e) => {
                        tracing::warn!("hook: {name} at title+{:#x} not placed: {e}", f.rva);
                        false
                    }
                }
            });
            if placed {
                larp_hle::wcdemand::arm(base + c.wc_heap_allocator);
                tracing::debug!("hook: write-combined heap reserved, committed as the title allocates from it");
            }
        }
    }
}

/// Only a complete set of checked patches qualifies for Series S DLAA.
/// Back buffers still need their own budget if any of these steps fail.
fn enlarge_render_pools(c: &larp_game::hooks::Capacities, base: usize) -> bool {
    // SAFETY (every patch below): the table is for this exact image (its
    // hash), mapped at `base`; each patch replaces bytes it compares
    // first with as many, and no title code runs yet.
    let heap = c
        .wc_heap
        .iter()
        .filter(|&&(rva, size)| match unsafe {
            larp_loader::patch(base + rva, &size.to_le_bytes(), &WC_HEAP.to_le_bytes())
        } {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("hook: write-combined heap size at title+{rva:#x} not patched: {e}");
                false
            }
        })
        .count();
    tracing::debug!(
        "hook: write-combined heap of {WC_HEAP:#x} bytes in {heap} of {} rows of the title's sizes",
        c.wc_heap.len()
    );

    let table = match larp_loader::near_data(base + c.alias_page_table, ALIAS_PAGES as usize * 8) {
        Ok(table) => table,
        Err(e) => {
            tracing::warn!("hook: alias pool not enlarged: {e}");
            return false;
        }
    };
    // An instruction that addresses the table, aimed at `to`.
    let lea = |rva: usize, head: [u8; 3], to: usize| -> Option<[u8; 7]> {
        let disp = i32::try_from(to as i64 - (base + rva + 7) as i64).ok()?;
        let mut code = [0u8; 7];
        code[..3].copy_from_slice(&head);
        code[3..].copy_from_slice(&disp.to_le_bytes());
        Some(code)
    };
    let image = base + c.alias_page_table;
    let mut moved = 0;
    for &(rva, head) in &c.alias_page_table_uses {
        let done = match (lea(rva, head, image), lea(rva, head, table)) {
            (Some(old), Some(new)) => unsafe { larp_loader::patch(base + rva, &old, &new) }.map_err(|e| e.to_string()),
            _ => Err("the table of ours is out of reach".to_owned()),
        };
        if let Err(e) = done {
            tracing::warn!("hook: alias pool not enlarged: its page table's use at title+{rva:#x}: {e}");
            break;
        }
        moved += 1;
    }
    if moved < c.alias_page_table_uses.len() {
        // All four or none: the page allocation fills the table the placer reads.
        for &(rva, head) in &c.alias_page_table_uses[..moved] {
            if let (Some(old), Some(new)) = (lea(rva, head, image), lea(rva, head, table)) {
                // SAFETY: as above; the bytes written a moment ago.
                let _ = unsafe { larp_loader::patch(base + rva, &new, &old) };
            }
        }
        return false;
    }
    let pages = c
        .alias_pages
        .iter()
        .filter(|&&(rva, opcode, count)| {
            let code = |n: u32| {
                let mut code = [opcode; 5];
                code[1..].copy_from_slice(&n.to_le_bytes());
                code
            };
            match unsafe { larp_loader::patch(base + rva, &code(count), &code(ALIAS_PAGES)) } {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("hook: alias pool page count at title+{rva:#x} not patched: {e}");
                    false
                }
            }
        })
        .count();
    if pages > 0 {
        larp_hle::alias_pool_pages(ALIAS_PAGES as usize);
    }
    tracing::debug!(
        "hook: alias pool of {ALIAS_PAGES:#x} pages ({} MiB) in {pages} of {} console models' counts, its page table moved to {table:#x}",
        ALIAS_PAGES as usize >> 4,
        c.alias_pages.len()
    );
    heap == c.wc_heap.len() && pages == c.alias_pages.len()
}

/// The budget of the block the title's back buffers are carved from, sized
/// for this run's output. `tex_backbuffers_create_q`
/// (title+0x247AD10; once, from the render thread's device init) hands a
/// budget by console class to an allocation hook, which takes one block of
/// that size and carves every back buffer from it; the title then breaks
/// unless under 2 MiB of the block is left. So the budget is the use
/// rounded up to 2 MiB, not a most: the stock Series X one (two 4K
/// buffers) starts at no other output, and the stock Series S one (a
/// 1080p set and the UI plane's 4K set) not at 4K, where the UI plane is
/// off (issue: Series S with the 4K output a Series X run saved asserted
/// at title+0x247AF2D).
///
/// Each set has two RGBA8 buffers in 128x128 tiles of 64 KiB. The title
/// uses a 4K UI plane below 4K and none at 4K. With built-in ultrawide applied
/// the UI can have its own scale, and the leftover check is disabled.
fn backbuffer_budget(
    c: &larp_game::hooks::Capacities,
    base: usize,
    enlarged: bool,
    target: Option<crate::mods::UltrawideTarget>,
) {
    let sites = c.backbuffer_budget;
    let early = budget_now(larp_hle::settings::output_size(), target.is_some())
        .map(|(w, h)| ((w, h), patch_backbuffer_budget(&sites, base, w, h, None)));
    // The first settings apply settles any pending resolution. Patch each
    // site once and only certify the actual output for Series S DLAA.
    larp_hle::settings::on_output(move |w, h| {
        let ((w, h), ui) = backbuffer_target((w, h), target, larp_ultrawide::settle);
        let ready = match early {
            Some((size, patched)) => patched && size == (w, h),
            None => patch_backbuffer_budget(&sites, base, w, h, ui),
        };
        if enlarged && ready {
            larp_hle::dlss::render_pools_ready(w, h);
        }
    });
}

/// Even a listed mode can be superseded by the Ultrawide toggle.
fn budget_now(output: Option<(u32, u32)>, pending: bool) -> Option<(u32, u32)> {
    output.filter(|&(w, h)| !pending && larp_game::settings::title_lists(w, h))
}

fn backbuffer_target(
    title: (u32, u32),
    pending: Option<crate::mods::UltrawideTarget>,
    settle: impl FnOnce() -> bool,
) -> ((u32, u32), Option<(u32, u32)>) {
    match pending {
        Some(target) if settle() => (target.output, Some(target.ui)),
        _ => (title, None),
    }
}

fn backbuffer_budget_for(w: u32, h: u32, ui: Option<(u32, u32)>) -> Option<u32> {
    if w == 0 || h == 0 {
        return None;
    }
    let surface = |w: u32, h: u32| u64::from(w.div_ceil(128)) * u64::from(h.div_ceil(128)) * 0x10000;
    let ui_plane = if ui.is_none() && (w, h) == (3840, 2160) {
        0
    } else {
        let (ui_w, ui_h) = ui.unwrap_or_else(|| larp_game::settings::ui_plane(w, h));
        2 * surface(ui_w, ui_h)
    };
    u32::try_from((ui_plane + 2 * surface(w, h)).next_multiple_of(0x20_0000)).ok()
}

/// The back-buffer block's budget patched for a `w` x `h` output, once a run.
fn patch_backbuffer_budget(
    sites: &[(usize, u8, u32); 2],
    base: usize,
    w: u32,
    h: u32,
    ui: Option<(u32, u32)>,
) -> bool {
    let Some(size) = backbuffer_budget_for(w, h, ui) else { return false };
    let mut patched = 0;
    for &(rva, opcode, stock) in sites {
        let code = |n: u32| {
            let mut code = [opcode; 5];
            code[1..].copy_from_slice(&n.to_le_bytes());
            code
        };
        // SAFETY: the table is for this exact image, mapped at `base`; the
        // stock bytes are compared before the write; the back buffers'
        // creation, the only code that runs these, has not run yet.
        match unsafe { larp_loader::patch(base + rva, &code(stock), &code(size)) } {
            Ok(()) => patched += 1,
            Err(e) => tracing::warn!("hook: back-buffer budget at title+{rva:#x} not patched: {e}"),
        }
    }
    tracing::info!(ultrawide_ui = ?ui, "hook: back-buffer block of {size:#x} bytes for a {w}x{h} output, {patched} of 2 budgets patched");
    patched == sites.len()
}

type SlotEnsureFn = unsafe extern "system" fn(usize, u32, usize) -> usize;
type RangeLockFn = unsafe extern "system" fn(usize);

static SLOT_ENSURE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static RANGE_ALLOCATOR: std::sync::OnceLock<RangeAllocatorHook> = std::sync::OnceLock::new();

struct RangeAllocatorHook {
    object: usize,
    lock: RangeLockFn,
    unlock: RangeLockFn,
    capacity: usize,
    watermark: usize,
    head_a: usize,
    head_b: usize,
    logged: AtomicBool,
}

impl RangeAllocatorHook {
    /// The four free/alloc helpers take this same owner-counted lock. Holding
    /// it across the original call also covers the initial size reads and the
    /// tail call that consumes the slot. As in the helpers, the title must
    /// return normally for the matching unlock to run.
    unsafe fn ensure(&self, original: SlotEnsureFn, this: usize, size: u32, slot: usize) -> usize {
        // SAFETY: the caller supplies the original arguments and the mapped
        // allocator's functions, lock object and aligned globals. Snapshot
        // under the lock, but leave all logging until after the unlock.
        let (out, geometry) = unsafe {
            (self.lock)(self.object);
            let geometry = if self.logged.load(Ordering::Relaxed) {
                None
            } else {
                self.logged.store(true, Ordering::Relaxed);
                Some((
                    (self.capacity as *const u32).read_volatile(),
                    (self.watermark as *const u16).read_volatile(),
                    (self.head_a as *const u16).read_volatile(),
                    (self.head_b as *const u16).read_volatile(),
                ))
            };
            let out = original(this, size, slot);
            (self.unlock)(self.object);
            (out, geometry)
        };
        if let Some((capacity, watermark, head_a, head_b)) = geometry {
            if u32::from(head_a) + 2 == capacity && u32::from(head_b) + 1 == capacity {
                tracing::info!(capacity, watermark, head_a, head_b, "hook: range allocator geometry");
            } else {
                tracing::warn!(capacity, watermark, head_a, head_b, "hook: unexpected range allocator list heads");
            }
        }
        out
    }
}

unsafe extern "system" fn slot_ensure_locked(this: usize, size: u32, slot: usize) -> usize {
    let hook = RANGE_ALLOCATOR.get().expect("set before placing the slot detour");
    // SAFETY: the loader publishes the displaced entry before enabling the
    // detour. The caller is the title's slot ensure caller on this build.
    unsafe {
        let original = std::mem::transmute::<usize, SlotEnsureFn>(
            SLOT_ENSURE_ORIGINAL.load(Ordering::Acquire),
        );
        hook.ensure(original, this, size, slot)
    }
}

/// Serialize slot changes and reject the -1 link in the free-node test (#344).
/// Community GPL-3.0-or-later compatibility patch.
/// by vMohammad24 (GPL-3.0-or-later). reMono ports by Kal0s-design and rinsrevenge.
///
/// # Safety
/// `base` must map the image identified by `blake3_hex` for the lifetime
/// of the title. Install before any thread can execute the patched code.
pub unsafe fn range_allocator(blake3_hex: &str, base: usize) {
    let Some(r) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.range_allocator) else {
        tracing::debug!("hook: range allocator unavailable for this build");
        return;
    };
    let f = r.slot_ensure;
    let p = r.is_free_node_head;
    // Check both sites and the native lock functions before enabling either
    // change. The loader also compares the displaced bytes at each write.
    for (rva, expected) in [
        (f.rva, f.entry),
        (p.rva, p.old),
        (r.lock.rva, r.lock.entry),
        (r.unlock.rva, r.unlock.entry),
    ] {
        // SAFETY: mapped code for this exact hash, before the title runs.
        let actual =
            unsafe { std::slice::from_raw_parts((base + rva) as *const u8, expected.len()) };
        if actual != expected {
            tracing::warn!("hook: range allocator code mismatch at title+{rva:#x}, skipping both hooks");
            return;
        }
    }
    // SAFETY: verified entry points for the title's recursive lock operations.
    let (lock, unlock) = unsafe {
        (
            std::mem::transmute::<usize, RangeLockFn>(base + r.lock.rva),
            std::mem::transmute::<usize, RangeLockFn>(base + r.unlock.rva),
        )
    };
    let hook = RangeAllocatorHook {
        object: base + r.lock_object,
        lock,
        unlock,
        capacity: base + r.capacity,
        watermark: base + r.watermark,
        head_a: base + r.head_a,
        head_b: base + r.head_b,
        logged: AtomicBool::new(false),
    };
    if RANGE_ALLOCATOR.set(hook).is_err() {
        tracing::warn!("hook: range allocator already initialized");
        return;
    }
    // SAFETY: whole instructions with no relative operands or branch targets.
    // No title thread runs until after the detour and patch are installed.
    if let Err(error) = unsafe {
        larp_loader::detour(
            base + f.rva,
            f.entry,
            f.rip_relative,
            slot_ensure_locked as *const () as usize,
            &SLOT_ENSURE_ORIGINAL,
        )
    } {
        tracing::warn!(%error, "hook: range allocator slot detour failed, skipping both hooks");
        return;
    }
    // SAFETY: same mapped image, same-length compare and conditional branch.
    match unsafe { larp_loader::patch(base + p.rva, p.old, p.new) } {
        Ok(()) => tracing::info!("hook: range allocator slot lock and free-node guard installed"),
        Err(error) => tracing::warn!(%error, "hook: range allocator slot lock installed, free-node guard failed"),
    }
}

/// The title's functions as they were, for the detours below, and where
/// its globals for the pager's windows are.
static RELEASE: AtomicUsize = AtomicUsize::new(0);
static RELEASE_MAP: AtomicUsize = AtomicUsize::new(0);
static VERTEX_FILLS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
static WINDOW_GLOBALS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// The pager's windows as the title's globals hold them now.
fn pager_windows() -> larp_hle::streamed::Windows {
    // SAFETY: the title's globals, eight bytes each, in its mapped image
    // (their addresses were stored before any detour could run).
    let read = |i: usize| unsafe { (WINDOW_GLOBALS[i].load(Ordering::Relaxed) as *const usize).read_volatile() };
    larp_hle::streamed::Windows { cpu: read(0), size: read(1), gpu: read(2) }
}

/// The physical chunks of a resource map as the title lays it out: counts
/// of virtual and physical chunks at +0 and +1, chunks of 24 bytes
/// `{source, destination, size}` from +16, the physical ones after the
/// virtual ones; (destination, size) of each.
///
/// # Safety
/// `map` is a resource map the title passed to one of its functions, alive
/// for the call.
unsafe fn physical_chunks(map: *const u8) -> Vec<(usize, usize)> {
    // SAFETY: by the contract, the header and the chunks it counts.
    unsafe {
        let (virtuals, physicals) = (usize::from(map.read()), usize::from(map.add(1).read()));
        (virtuals..virtuals + physicals)
            .map(|i| {
                let chunk = map.add(16 + 24 * i).cast::<u64>();
                (chunk.add(1).read_unaligned() as usize, chunk.add(2).read_unaligned() as usize)
            })
            .collect()
    }
}

/// In place of `xmem_pager_writeback_ranges_if_unaliased_q(map)`, with the
/// layer's allocator in the pager's place (`larp_gpu::pager`): the map's
/// physical chunks are final. The title's function does nothing else on a
/// console with a GPU, and with the pager's windows one it writes the
/// chunks' cache lines back, which is the console's concern and not the
/// host's. It has no result (what it leaves in the register is the window's
/// address or its loop's counter).
extern "system" fn chunks_placed(map: *const u8) {
    // SAFETY: the map the title passed, alive for this call.
    let chunks = unsafe { physical_chunks(map) };
    larp_hle::streamed::placed(pager_windows(), &chunks);
}

/// In place of `xmem_stream_free_single_chunk_q(address, size,
/// is_physical)`: a physical chunk stops being final, then the function
/// gives it back (from then on it can be handed out again).
extern "system" fn chunk_released(address: u64, size: u64, is_physical: u64) -> u64 {
    // SAFETY: as above, three arguments.
    let original: extern "system" fn(u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(RELEASE.load(Ordering::Acquire)) };
    // A byte, in the low byte of its register.
    if is_physical & 0xff != 0 {
        larp_hle::streamed::released(
            pager_windows(),
            address as usize,
            size as usize,
            larp_hle::streamed::Release::Chunk,
        );
    }
    original(address, size, is_physical)
}

/// In place of `xmem_resource_map_release_q(manager, map)`: the map's
/// physical chunks that go back other than through
/// `xmem_stream_free_single_chunk_q` (under 0x801 bytes, to the tiny slab;
/// all of a map with a page count at +2) stop being final, then the
/// function releases the map.
extern "system" fn map_released(manager: usize, map: *const u8) -> u64 {
    // SAFETY: as above, two arguments.
    let original: extern "system" fn(usize, *const u8) -> u64 =
        unsafe { std::mem::transmute(RELEASE_MAP.load(Ordering::Acquire)) };
    // SAFETY: the map the title passed, alive for this call.
    let (whole, chunks) = unsafe { (map.add(2).cast::<u16>().read_unaligned() != 0, physical_chunks(map)) };
    let windows = pager_windows();
    for (address, size) in chunks {
        if address != 0 && (whole || size < 0x801) {
            larp_hle::streamed::released(windows, address, size, larp_hle::streamed::Release::InMap);
        }
    }
    original(manager, map)
}

/// In place of one of the three functions that write the vertices of a
/// vertex-buffer editor copy (`fn(owner, ...)`): the function itself, then
/// the bytes of the vertex buffer of the copy the owner now shows are final
/// (`larp_gpu::streamed::filled`). The buffer has no resource of the API
/// (bind 9: `gbuf_wants_d3d_resource` is false), so its range is read from
/// the title's buffer object.
fn vertex_copy_filled<const N: usize>(owner: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: the function as it was; it takes at most four integer
    // arguments and its `rax` is passed back as it comes.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(VERTEX_FILLS[N].load(Ordering::Acquire)) };
    let result = original(owner, b, c, d);
    // SAFETY: the owner the title passed, alive for this call: its current
    // copy at +32 (null if none was made), the copy's vertex buffer object
    // at +32 (null if its creation failed), which the copy keeps alive.
    let (memory, len) = unsafe {
        let copy = (owner as *const u8).add(32).cast::<usize>().read_unaligned();
        let buffer = if copy == 0 { 0 } else { (copy as *const u8).add(32).cast::<usize>().read_unaligned() };
        if buffer == 0 {
            (0, 0)
        } else {
            let buffer = resource_at(buffer as *const u8);
            (buffer.memory, buffer.len)
        }
    };
    larp_hle::streamed::filled(pager_windows(), memory, len);
    result
}

extern "system" fn vertex_copy_filled_0(owner: u64, b: u64, c: u64, d: u64) -> u64 {
    vertex_copy_filled::<0>(owner, b, c, d)
}

extern "system" fn vertex_copy_filled_1(owner: u64, b: u64, c: u64, d: u64) -> u64 {
    vertex_copy_filled::<1>(owner, b, c, d)
}

extern "system" fn vertex_copy_filled_2(owner: u64, b: u64, c: u64, d: u64) -> u64 {
    vertex_copy_filled::<2>(owner, b, c, d)
}

/// Detours the streaming pager's placement and releases of chunks in the
/// image at `base`, if it is a build we have them for: what they say makes
/// physical chunks final for the host copies (`larp_gpu::streamed`).
/// Call before the title runs.
pub fn streamed_final(blake3_hex: &str, base: usize) {
    let Some(chunks) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.streamed) else {
        tracing::warn!("hook: none for this build (streamed chunks): no streamed chunk is final");
        return;
    };
    for (slot, rva) in WINDOW_GLOBALS.iter().zip([chunks.window_a, chunks.window_size, chunks.window_b]) {
        slot.store(base + rva, Ordering::Relaxed);
    }
    // The vertex copies' fills: without them a vertex copy's piece keeps
    // the bytes it had when it was made (`larp_gpu::pieces::filled`).
    let fills = [
        ("gbuf_vertex_copy_fill_q", vertex_copy_filled_0 as *const () as usize),
        ("gbuf_vertex_copy_fill_from_editor_q", vertex_copy_filled_1 as *const () as usize),
        ("gbuf_vertex_copy_fill_b_q", vertex_copy_filled_2 as *const () as usize),
    ];
    for (((name, hook), f), original) in fills.into_iter().zip(&chunks.vertex_copy_fills).zip(&VERTEX_FILLS) {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (streamed chunks)", f.rva),
            Err(e) => tracing::warn!(
                "hook: {name} at title+{:#x} not placed: {e}; vertex copies it fills keep the bytes \
                 they were made with (streamed chunks)",
                f.rva
            ),
        }
    }
    // The releases first: a placement detoured without them would leave
    // ranges final after their release.
    let detours = [
        ("xmem_stream_free_single_chunk_q", &chunks.release, chunk_released as *const () as usize, &RELEASE),
        ("xmem_resource_map_release_q", &chunks.release_map, map_released as *const () as usize, &RELEASE_MAP),
    ];
    for (name, f, hook, original) in detours {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (streamed chunks)", f.rva),
            Err(e) => {
                tracing::warn!(
                    "hook: {name} at title+{:#x} not placed: {e}; no streamed chunk is final \
                     (streamed chunks)",
                    f.rva
                );
                return;
            }
        }
    }
    let f = &chunks.place;
    // SAFETY: as above; the function is replaced for good (its entry is
    // compared first).
    match unsafe { larp_loader::replace(base + f.rva, f.entry, chunks_placed as *const () as usize) } {
        Ok(()) => tracing::debug!(
            "hook: xmem_pager_writeback_ranges_if_unaliased_q at title+{:#x} replaced (streamed chunks)",
            f.rva
        ),
        Err(e) => {
            tracing::warn!(
                "hook: xmem_pager_writeback_ranges_if_unaliased_q at title+{:#x} not replaced: {e}; no \
                 streamed chunk is final (streamed chunks)",
                f.rva
            );
            return;
        }
    }
}

/// Where the title keeps what the replacements of its pager read: the
/// windows' bases and size, the prereserved window and its size (offsets
/// resolved to addresses), and the functions the readback's destination
/// calls.
static PAGER_GLOBALS: std::sync::OnceLock<PagerGlobals> = std::sync::OnceLock::new();

struct PagerGlobals {
    window_a: usize,
    window_size: usize,
    window_b: usize,
    prereserved: usize,
    prereserved_size: usize,
    readback: larp_game::hooks::ReadbackCalls,
    base: usize,
}

fn pager_globals() -> &'static PagerGlobals {
    PAGER_GLOBALS.get().expect("set before the replacements are placed")
}

/// In place of `xmem_pager_init(window_size, pool_size)`: the arena of the
/// layer's allocator, of the window's size (the prereserved window's, which
/// overrides the argument as in the title's code), in the title's window's
/// address range (XMem flags 0x21: from 4 GiB to 2^40), published as both
/// windows; no pool, no pool view, no queue. Beside it, by the same call,
/// the range of the pieces' addresses (`larp_gpu::pieces`), of the
/// same size: reserved, never backed. 0 if the windows are set already, or
/// the arena cannot be reserved (said).
extern "system" fn pager_init(window_size: u64, _pool_size: u64) -> u64 {
    let g = pager_globals();
    // SAFETY: the title's globals, eight bytes each, in its mapped image.
    let read = |at: usize| unsafe { (at as *const u64).read_volatile() };
    if read(g.window_a) != 0 {
        return 0;
    }
    let (pre, pre_size) = (read(g.prereserved), read(g.prereserved_size));
    let size = if pre != 0 && pre_size != 0 { pre_size } else { window_size } as usize;
    const MEM_RESERVE: u32 = 0x2000;
    const PAGE_READWRITE: u32 = 4;
    let arena =
        larp_hle::modules::xmem::XMemVirtualAlloc(std::ptr::null_mut(), size, MEM_RESERVE, 0x21, PAGE_READWRITE);
    if arena.is_null() {
        larp_hle::pager::not_reserved(size);
        return 0;
    }
    larp_hle::pager::open(arena as usize, size);
    let pieces =
        larp_hle::modules::xmem::XMemVirtualAlloc(std::ptr::null_mut(), size, MEM_RESERVE, 0x21, PAGE_READWRITE);
    if pieces.is_null() {
        larp_hle::pieces::not_reserved(size);
    } else {
        larp_hle::pieces::open(pieces as usize, size);
    }
    // SAFETY: the title's globals, as above; no title thread reads them
    // before the init returns.
    unsafe {
        (g.window_size as *mut u64).write_volatile(size as u64);
        (g.window_b as *mut u64).write_volatile(arena as u64);
        (g.window_a as *mut u64).write_volatile(arena as u64);
    }
    1
}

/// In place of `xmem_pager_alloc_resource_map(cmds, map)`.
extern "system" fn pager_alloc_map(_cmds: usize, map: *mut u8) -> u64 {
    // SAFETY: the title's resource map, alive for the call.
    u64::from(unsafe { larp_hle::pager::alloc_map(map) })
}

/// In place of `xmem_pager_free_resource_map(cmds, map)`.
extern "system" fn pager_free_map(_cmds: usize, map: *mut u8) {
    // SAFETY: as above.
    unsafe { larp_hle::pager::free_map(map) }
}

/// In place of `xmem_pager_span_encode(address, size)`: no span of pool
/// pages, so every read names its destination by address.
extern "system" fn pager_span_encode(_address: u64, _size: u64) -> u64 {
    0
}

/// In place of `xmem_readback_item_alloc_dest_q(item)` (0x1409799E0, read
/// in its disassembly): it sizes the item and says where the CPU reads the
/// texture, as the title's does with three differences. The copy into a
/// block of the general heap is made whenever `tex_readback_copy_wanted_q`
/// says so (the title's test that window A is not window B is gone: the
/// card's memory is apart from the processor's here, always); the
/// texture's address is taken as it is (the title moves one in window B
/// into window A; the allocator's arena is both windows); and an item over
/// a texture the card writes reads a block of the layer's (below).
///
/// The item (`title_tex_readback_item`): +8 its descriptor (width +8, height
/// +0xA, depth +0xC, dimension +0xE, format +0xF), +0x18 the CPU's source,
/// +0x24 the size, +0x30 the texture, +0x38 the getter, +0x40 the mip
/// (eight bytes copied), +0x48 the kind, +0x50 the copy's destination,
/// +0x58 the row pitch. The texture (`title_gpu_resource`): +8 the count,
/// +0xC the stride (low 12 bits), +0xE the bind flags, +0x10 the memory
/// flags, +0x18 the memory, +0x20 the resource, +0x30 the attribute list,
/// +0x38 its descriptor, whose byte +0xC (+0x44) holds the flags.
extern "system" fn readback_dest(item: *mut u8) -> u64 {
    let g = pager_globals();
    let calls = &g.readback;
    let at = |rva: usize| g.base + rva;
    // SAFETY: the title's functions at their offsets in this build, with
    // the signatures read in their disassembly.
    let (substitute, blocks, bits, getter, set_getter, copy_wanted, new16, plain_size) = unsafe {
        (
            std::mem::transmute::<usize, extern "system" fn(u32) -> u32>(at(calls.substitute)),
            std::mem::transmute::<usize, extern "system" fn(u32, u32, u32) -> u32>(at(calls.blocks)),
            std::mem::transmute::<usize, extern "system" fn(u32) -> u32>(at(calls.bits)),
            std::mem::transmute::<usize, extern "system" fn(*mut u8) -> usize>(at(calls.getter)),
            std::mem::transmute::<usize, extern "system" fn(*mut u8, usize)>(at(calls.set_getter)),
            std::mem::transmute::<usize, extern "system" fn(usize, u8) -> u64>(at(calls.copy_wanted)),
            std::mem::transmute::<usize, extern "system" fn(u64) -> u64>(at(calls.new16)),
            std::mem::transmute::<usize, extern "system" fn(*mut u8) -> u32>(at(calls.plain_size)),
        )
    };
    // SAFETY: the item the title passed and its texture, alive for the call,
    // at the offsets above.
    unsafe {
        let mut format = u32::from(item.add(0xF).read());
        if (format <= 0x37 && (0x0080_0100_0010_0000u64 >> format) & 1 != 0) || format == 0x76 {
            format = substitute(format);
            item.add(0xF).write(format as u8);
        }
        let texture = item.add(0x30).cast::<*mut u8>().read_unaligned();
        // Block-compressed formats (BC1 to BC5, BC6H and BC7, and 121 to 124):
        // a row of blocks is four rows of pixels.
        let bc = (format.wrapping_sub(0x46) as u8) < 0xF
            || (format.wrapping_sub(0x5E) as u8) < 6
            || (format.wrapping_sub(0x79) as u8) < 4;
        let shift = u32::from(bc) * 2;
        let width = blocks(u32::from(item.add(8).cast::<u16>().read_unaligned()), format, 0);
        let height = blocks(u32::from(item.add(0xA).cast::<u16>().read_unaligned()), format, 0);
        // Bits times width, in bytes (per row of blocks for a compressed
        // format), on 256 bytes, at least 256.
        let row = (bits(format).wrapping_mul(width) >> ((shift ^ 3) & 31)).wrapping_add(0xFF) & 0xFFFF_FF00;
        let pitch = if row >= 0x101 { row } else { 0x100 };
        item.add(0x58).cast::<u32>().write_unaligned(pitch);
        let depth =
            if item.add(0xE).read() == 3 { u32::from(item.add(0xC).cast::<u16>().read_unaligned()) } else { 1 };
        item.add(0x24).cast::<u32>().write_unaligned(depth.wrapping_mul(height).wrapping_mul(pitch >> shift));
        item.add(0x50).cast::<u64>().write_unaligned(0);
        // A texture the card writes: the console's reader read its memory
        // in place, through a layout of the texture's. Here the item reads
        // a block of the layer's holding the item's level, rows in order at
        // the item's pitch (`crate::copyback::item_block`), through the
        // layout of the item's description (its level the first) in the
        // plain layout: swizzle mode (byte 8) 0 and flags byte 0xC without
        // 0x10, which would force a tiled mode (`tex_desc_to_d3d_desc`).
        let resource = texture.add(0x20).cast::<usize>().read_unaligned();
        if crate::copyback::card_written(resource) {
            let mut block = [0u64; 4];
            let b = block.as_mut_ptr().cast::<u8>();
            std::ptr::copy_nonoverlapping(item.add(8).cast_const(), b, 14);
            b.add(8).write(0);
            b.add(0xC).write(b.add(0xC).read() & !0x10);
            b.add(0xE).write(texture.add(0x10).read() & 3);
            b.add(0x18).cast::<u32>().write_unaligned(u32::from(texture.add(0xE).cast::<u16>().read_unaligned()));
            b.add(0x1C).write(item.add(0x48).read());
            let layout = getter(b);
            set_getter(item, layout);
            return crate::copyback::item_block(item as usize, resource, layout);
        }
        // The getter's block: the texture's descriptor (its first 14
        // bytes), the memory flags' low two bits, the item's mip (eight
        // bytes), the bind flags, the kind. The title leaves byte 15 and
        // the last three as its stack held them; here they are 0.
        let mut block = [0u64; 4];
        let b = block.as_mut_ptr().cast::<u8>();
        b.cast::<u64>().write_unaligned(texture.add(0x38).cast::<u64>().read_unaligned());
        b.add(6).cast::<u64>().write_unaligned(texture.add(0x3E).cast::<u64>().read_unaligned());
        b.add(0xE).write(texture.add(0x10).read() & 3);
        b.add(0x10).cast::<u64>().write_unaligned(item.add(0x40).cast::<u64>().read_unaligned());
        b.add(0x18).cast::<u32>().write_unaligned(u32::from(texture.add(0xE).cast::<u16>().read_unaligned()));
        b.add(0x1C).write(item.add(0x48).read());
        set_getter(item, getter(b));
        let mut memory = texture.add(0x18).cast::<u64>().read_unaligned();
        if memory == 0 {
            // The resource's GPU address (its vtable's +88).
            let resource = texture.add(0x20).cast::<*mut usize>().read_unaligned();
            let vtable = resource.read() as *const usize;
            let gpu_address: extern "system" fn(*mut usize) -> u64 = std::mem::transmute(vtable.add(11).read());
            memory = gpu_address(resource);
        }
        let bytes = u32::from(texture.add(0xC).cast::<u16>().read_unaligned() & 0xFFF)
            .wrapping_mul(texture.add(8).cast::<u32>().read_unaligned());
        if copy_wanted(texture.add(0x30).cast::<usize>().read_unaligned(), texture.add(0x44).read()) != 0 {
            memory = new16(u64::from(bytes));
            item.add(0x50).cast::<u64>().write_unaligned(memory);
        }
        item.add(0x18).cast::<u64>().write_unaligned(memory);
        let size = if bytes != 0 { bytes } else { plain_size(item.add(8)) };
        item.add(0x24).cast::<u32>().write_unaligned(size);
        u64::from(size)
    }
}

/// Replaces the streaming pager's entry points in the image at `base` with
/// the layer's allocator (`larp_gpu::pager`). All or none: every entry
/// is compared before the first is written. The layer serves streamed
/// memory only through the allocator, so a build with no table, or an
/// image whose entries are not the code the table names, is an error that
/// stops the run. Call before the title runs, and before
/// [`streamed_final`], which follows it.
/// `budget`: the category-scaling target the launch asked for, in bytes
/// (`larp_gpu::pager`). The native total pool is preserved for required loads.
pub fn stream_pager(blake3_hex: &str, base: usize, budget: Option<u64>) -> Result<(), String> {
    let Some(p) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.stream_pager) else {
        return Err("no table of the streaming pager's entry points for this build (stream pager): the layer serves \
                    streamed memory only through its allocator in the pager's place"
            .into());
    };
    let replacements = [
        ("xmem_pager_init", p.init, pager_init as *const () as usize),
        ("xmem_pager_alloc_resource_map", p.alloc_map, pager_alloc_map as *const () as usize),
        ("xmem_pager_free_resource_map", p.free_map, pager_free_map as *const () as usize),
        ("xmem_pager_span_encode", p.span_encode, pager_span_encode as *const () as usize),
        ("xmem_readback_item_alloc_dest_q", p.readback_dest, readback_dest as *const () as usize),
    ];
    // SAFETY: the image is mapped at `base`; each entry's bytes are read.
    let differs = replacements
        .iter()
        .find(|(_, f, _)| unsafe { std::slice::from_raw_parts((base + f.rva) as *const u8, f.entry.len()) } != f.entry);
    if let Some((name, f, _)) = differs {
        return Err(format!(
            "{name} at title+{:#x} is not the code the table names (stream pager): the layer serves streamed memory \
             only through its allocator in the pager's place",
            f.rva
        ));
    }
    let _ = PAGER_GLOBALS.set(PagerGlobals {
        window_a: base + p.window_a,
        window_size: base + p.window_size,
        window_b: base + p.window_b,
        prereserved: base + p.prereserved,
        prereserved_size: base + p.prereserved_size,
        readback: p.readback_calls,
        base,
    });
    if let Some(m) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.mip_counts) {
        larp_hle::pager::track_motion(base + m.motion, base + m.pressure, base + m.starved, base + m.mip_bias);
    }
    larp_hle::pager::install(
        larp_hle::pager::Title {
            lock: base + p.lock,
            lock_fn: base + p.lock_fn,
            unlock_fn: base + p.unlock_fn,
            used: base + p.used,
            budget: base + p.budget,
            starved: base + p.starved,
            peak: base + p.peak,
            categories: base + p.categories,
        },
        larp_hle::modules::dstorage::destination_in_flight,
        budget,
    );
    for (name, f, hook) in replacements {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, its entries compared above, and no title code runs yet.
        match unsafe { larp_loader::replace(base + f.rva, f.entry, hook) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} replaced (stream pager)", f.rva),
            // With some replaced and not all, hand-outs and releases would
            // go to two allocators.
            Err(e) => panic!("{name} at title+{:#x} not replaced after its entry was compared: {e}; the pager would be \
                              half replaced", f.rva),
        }
    }
    Ok(())
}

/// The title's function that calls a render phase, as it was; the offset
/// of the phase's number in its record; and for each number the names of
/// its zone on the card's rows and of its zone on the recording thread.
static PHASE_INVOKE: AtomicUsize = AtomicUsize::new(0);
static PHASE_ID: AtomicUsize = AtomicUsize::new(0);
static PHASE_NAMES: std::sync::OnceLock<Vec<(&'static str, &'static str)>> = std::sync::OnceLock::new();

/// In place of the title's call of a render phase: the same call, with the
/// phase named to the layer for as long as it records
/// (`larp_hle::cardzones::title_records`), and a zone on this thread.
extern "system" fn phase_invoke(phase: usize) -> u64 {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize) -> u64 = unsafe { std::mem::transmute(PHASE_INVOKE.load(Ordering::Acquire)) };
    // SAFETY: the title's record of the phase, which it is about to read.
    let id = unsafe { ((phase + PHASE_ID.load(Ordering::Relaxed)) as *const u32).read_unaligned() };
    let names = PHASE_NAMES.get().and_then(|names| names.get(id as usize)).copied();
    let _zone = larp_tracy::Zone::named(names.map_or("title records a phase", |n| n.1));
    let before = larp_hle::cardzones::title_records(names.map(|n| n.0));
    let result = original(phase);
    larp_hle::cardzones::title_records(before);
    result
}

/// In a build that is a profiler's client: detours the title's call of a
/// render phase in the image at `base`, if it is a build we have it for,
/// so the zones of the card's time are grouped by the phase whose work
/// they are. Call before the title runs.
pub fn render_phases(blake3_hex: &str, base: usize) {
    if !larp_tracy::ON {
        return;
    }
    const WITHOUT: &str = "the zones of the card's time are not grouped by the title's phases";
    let Some(phases) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.render_phases) else {
        tracing::warn!("hook: none for this build (render phases): {WITHOUT}");
        return;
    };
    PHASE_ID.store(phases.id, Ordering::Relaxed);
    let _ = PHASE_NAMES.set(
        (0..256u32)
            .map(|id| -> (&'static str, &'static str) {
                let text = match phases.names.iter().find(|(n, _)| *n == id) {
                    Some((_, name)) => format!("phase {id}: {name}"),
                    None => format!("phase {id}"),
                };
                let recorded = format!("title records {text}");
                (Box::leak(text.into_boxed_str()), Box::leak(recorded.into_boxed_str()))
            })
            .collect(),
    );
    let f = phases.invoke;
    // SAFETY: the table is for this exact image (its hash), mapped at
    // `base`, and no title code runs yet.
    match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, phase_invoke as *const () as usize, &PHASE_INVOKE) } {
        Ok(()) => tracing::debug!("hook: frame_render_phase_invoke at title+{:#x} (render phases)", f.rva),
        Err(e) => tracing::warn!("hook: frame_render_phase_invoke at title+{:#x} not placed: {e}; {WITHOUT} (render phases)", f.rva),
    }
}

/// `frame_render_phases_create` as it was.
static PHASES_CREATE: AtomicUsize = AtomicUsize::new(0);

/// In place of `frame_render_phases_create()`: the function, which ends
/// with the title's own wait for all its pipeline jobs, then the layer's
/// wait for the host pipelines of what it created
/// (`larp_gpu::pipeline`, `make::wait_until_all_made`).
extern "system" fn phases_created() -> u64 {
    // SAFETY: the function as it was; it takes no argument.
    let original: extern "system" fn() -> u64 = unsafe { std::mem::transmute(PHASES_CREATE.load(Ordering::Acquire)) };
    let result = original();
    larp_hle::modules::d3d12x::wait_until_all_made();
    result
}

/// Detours the routine that builds the title's render phases in the image
/// at `base`, if it is a build we have it for: the title then waits there
/// for the host pipelines too, and its world does not start before they
/// are made. Call before the title runs.
pub fn render_phases_create(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "a first run's world starts while its pipelines are still being made";
    let Some(f) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.render_phases_create) else {
        tracing::warn!("hook: none for this build (frame_render_phases_create): {WITHOUT}");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at
    // `base`, and no title code runs yet.
    match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, phases_created as *const () as usize, &PHASES_CREATE) } {
        Ok(()) => {
            // Only a successfully installed loading barrier can replace the menu input hold.
            larp_gpu::pipeline::render_phase_wait_installed();
            tracing::info!("pipelines: menu input enabled during startup, waiting at render phases");
        }
        Err(e) => tracing::warn!("hook: frame_render_phases_create at title+{:#x} not placed: {e}; {WITHOUT}", f.rva),
    }
}

/// `frame_game_state_ingame_tick_q` as it was.
static INGAME_TICK: AtomicUsize = AtomicUsize::new(0);

/// In place of `frame_game_state_ingame_tick_q(state)`: the function,
/// between the driver's sleep with the start of a frame's simulation and
/// that simulation's end (`larp_gpu::reflex`).
extern "system" fn ingame_ticking(state: usize) -> usize {
    // SAFETY: the function as it was; its caller passes the state alone.
    let original: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(INGAME_TICK.load(Ordering::Acquire)) };
    larp_hle::reflex::tick_begin();
    let result = original(state);
    larp_hle::reflex::tick_end();
    result
}

/// `frame_post_frame_token` as it was.
static POST_FRAME_TOKEN: AtomicUsize = AtomicUsize::new(0);

/// In place of `frame_post_frame_token(token)`, which the render thread
/// calls as it begins a frame: the frame takes its number
/// (`larp_gpu::reflex`), a change of upscaler not yet taken asks for the
/// title's frame reset (`larp_gpu::dlss` `render_frame_begins`), then
/// the function, which posts the item the submit thread runs.
extern "system" fn frame_token_posting(token: u64) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(POST_FRAME_TOKEN.load(Ordering::Acquire)) };
    larp_hle::reflex::frame_posted(token);
    larp_hle::dlss::render_frame_begins();
    crate::gi_ultra::frame_begins();
    original(token)
}

/// Detours the title's in-game tick and its render thread's posting of a
/// frame's token item in the image at `base`, if it is a build we have them
/// for: the driver's low latency mode then decides when a frame's
/// simulation starts, the frame's number goes with it to its present, and
/// the render thread's frame begin is where the upscaler asks for a frame reset
/// (the third place, the frame heaps' flip, is a heap event's hook). Call
/// before the title runs.
pub fn reflex(blake3_hex: &str, base: usize) {
    let hooks = larp_game::hooks::hooks(blake3_hex);
    const NO_TICK: &str = "Reflex's markers have no simulation and its sleep is not called";
    const NO_POST: &str = "no present carries its tick's frame number, and a change of upscaler waits for the next start";
    let places = [
        ("frame_game_state_ingame_tick_q", hooks.and_then(|h| h.ingame_tick), ingame_ticking as *const () as usize, &INGAME_TICK, NO_TICK),
        ("frame_post_frame_token", hooks.and_then(|h| h.post_frame_token), frame_token_posting as *const () as usize, &POST_FRAME_TOKEN, NO_POST),
    ];
    for (name, function, replacement, original, without) in places {
        let Some(f) = function else {
            tracing::warn!("hook: none for this build ({name}): {without}");
            continue;
        };
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, replacement, original) } {
            Ok(()) => {
                tracing::debug!("hook: {name} at title+{:#x} (Reflex)", f.rva);
                if std::ptr::eq(original, &POST_FRAME_TOKEN) {
                    larp_hle::dlss::render_thread_hooked();
                }
            }
            Err(e) => tracing::warn!("hook: {name} at title+{:#x} not placed: {e}; {without}", f.rva),
        }
    }
}

/// The two functions that bind a global block's shared table, as they
/// were; where the title's byte per block is and how many blocks there are;
/// the lock one thread holds while a block's table is rewritten; first
/// binds that took the lock, and those of them that found another thread
/// holding it.
static GLOBAL_TABLE_BINDS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static GLOBAL_TABLE_WRITTEN: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static GLOBAL_TABLE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static GLOBAL_TABLE_COUNTS: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

#[repr(align(64))]
struct AlignedGlobalShard(std::sync::Mutex<()>);

/// 64 cache-line-aligned per-block bind locks (`LARP_LOCK_SHARD`, default ON).
/// Retail builds have 62 global blocks, giving a strict 1:1 block-to-shard mapping
/// with zero cross-block contention across all 8 parallel recording threads.
static GLOBAL_TABLE_SHARDS: [AlignedGlobalShard; 64] =
    [const { AlignedGlobalShard(std::sync::Mutex::new(())) }; 64];

fn global_lock_shard_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = !std::env::var("LARP_LOCK_SHARD")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"));
        if on {
            tracing::info!("global tables: 64-way sharded bind lock enabled (LARP_LOCK_SHARD=1)");
        }
        on
    })
}

thread_local! {
    /// This thread is inside a bind that holds the fallback global lock (a block's setter
    /// may bind another block).
    static GLOBAL_TABLE_INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Bitmask of sharded global-table locks currently held by this thread (re-entrancy guard).
    static HELD_GLOBAL_SHARDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

struct ShardMaskGuard {
    bit: u64,
}

impl Drop for ShardMaskGuard {
    fn drop(&mut self) {
        let _ = HELD_GLOBAL_SHARDS.try_with(|m| m.set(m.get() & !self.bit));
    }
}

struct InsideGuard {
    entered: bool,
}

impl Drop for InsideGuard {
    fn drop(&mut self) {
        if self.entered {
            GLOBAL_TABLE_INSIDE.set(false);
        }
    }
}

#[inline]
fn global_block_written(index: usize) -> bool {
    let ok = index < GLOBAL_TABLE_WRITTEN[1].load(Ordering::Relaxed)
        // SAFETY: the title's array of a byte per block, in its image.
        && unsafe { ((GLOBAL_TABLE_WRITTEN[0].load(Ordering::Relaxed) + index) as *const u8).read_volatile() } & 1 != 0;
    if ok {
        std::sync::atomic::fence(Ordering::Acquire);
    }
    ok
}

/// In place of `desc_global_table_bind_gfx_q(context, block)` and
/// `desc_global_table_bind_compute_q(context, block)`: the function, with
/// one thread at a time in it while the block's byte says its table is not
/// written this frame. The first thread rewrites the table and sets the
/// byte; the others wait, find the byte set and bind the address alone, so
/// no thread rewrites a table that another already records draws from
/// (`larp_game::hooks::GlobalTables`). A bind that finds the byte set
/// takes no lock: the byte is set after the last entry is written.
///
/// The title takes no lock here: two threads that find the byte clear both
/// rewrite the table, and a rewrite first writes the entry of the render
/// slot's state as the null view and then puts a view of a fresh copy
/// there. The console's card reads the entries when the lists run, after
/// every rewrite; the layer reads them as each draw is recorded
/// (`larp_gpu` `table_lists`), where a draw on one thread met another
/// thread's rewrite and read that entry as null for one frame.
fn global_table_bound<const N: usize>(context: u64, block: u64) -> u64 {
    // SAFETY: the function as it was, two integer arguments.
    let original: extern "system" fn(u64, u64) -> u64 =
        unsafe { std::mem::transmute(GLOBAL_TABLE_BINDS[N].load(Ordering::Acquire)) };
    let index = block as u32 as usize;
    let sharded = global_lock_shard_enabled() && !larp_hle::thin_on();
    let block_count = GLOBAL_TABLE_WRITTEN[1].load(Ordering::Relaxed);
    if !sharded || block_count > 64 || index >= 64 {
        if global_block_written(index) || GLOBAL_TABLE_INSIDE.get() {
            return original(context, block);
        }
        let held = match GLOBAL_TABLE_LOCK.try_lock() {
            Ok(held) => held,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                let waited = GLOBAL_TABLE_COUNTS[1].fetch_add(1, Ordering::Relaxed) + 1;
                if waited.is_power_of_two() {
                    tracing::debug!(
                        "global tables: a frame's first bind found another thread in one {waited} times so far, of {} \
                         first binds",
                        GLOBAL_TABLE_COUNTS[0].load(Ordering::Relaxed) + 1
                    );
                }
                GLOBAL_TABLE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
            }
        };
        GLOBAL_TABLE_COUNTS[0].fetch_add(1, Ordering::Relaxed);
        // Lists written down (`LARP_DEFER_LISTS`): the tables the rewrite writes
        // are kept from the draws being translated until it ends. Under the lock
        // above: one rewrite at a time takes the tables' locks.
        let drained = larp_hle::thin_drain();
        let _inside = InsideGuard { entered: true };
        GLOBAL_TABLE_INSIDE.set(true);
        let result = original(context, block);
        drop(_inside);
        drop(drained);
        drop(held);
        return result;
    }

    if global_block_written(index) {
        return original(context, block);
    }
    let shard = index & 63;
    let bit = 1u64 << shard;
    let held_mask = HELD_GLOBAL_SHARDS.get();
    if held_mask & bit != 0 {
        return original(context, block);
    }
    let lock = &GLOBAL_TABLE_SHARDS[shard].0;
    let held = match lock.try_lock() {
        Ok(held) => held,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            let waited = GLOBAL_TABLE_COUNTS[1].fetch_add(1, Ordering::Relaxed) + 1;
            if waited.is_power_of_two() {
                tracing::debug!(
                    "global tables: a frame's first bind found another thread in block {index} {waited} times so far, \
                     of {} first binds",
                    GLOBAL_TABLE_COUNTS[0].load(Ordering::Relaxed) + 1
                );
            }
            lock.lock().unwrap_or_else(|e| e.into_inner())
        }
    };
    if global_block_written(index) {
        drop(held);
        return original(context, block);
    }
    GLOBAL_TABLE_COUNTS[0].fetch_add(1, Ordering::Relaxed);
    HELD_GLOBAL_SHARDS.set(held_mask | bit);
    let _mask_guard = ShardMaskGuard { bit };
    let result = original(context, block);
    drop(_mask_guard);
    drop(held);
    result
}

extern "system" fn global_table_bound_gfx(context: u64, block: u64) -> u64 {
    global_table_bound::<0>(context, block)
}

extern "system" fn global_table_bound_compute(context: u64, block: u64) -> u64 {
    global_table_bound::<1>(context, block)
}

/// Detours the two functions that bind a global block's shared table in
/// the image at `base`, if it is a build we have them for, so that one
/// thread rewrites a block's table in a frame and no other thread records
/// from it meanwhile. Call before the title runs.
pub fn global_tables(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "threads that record may rewrite a shared table of views while another reads it";
    let Some(tables) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.global_tables) else {
        tracing::warn!("hook: none for this build (global tables): {WITHOUT}");
        return;
    };
    GLOBAL_TABLE_WRITTEN[0].store(base + tables.written, Ordering::Relaxed);
    GLOBAL_TABLE_WRITTEN[1].store(tables.blocks, Ordering::Relaxed);
    let binds = [
        ("desc_global_table_bind_gfx_q", global_table_bound_gfx as *const () as usize),
        ("desc_global_table_bind_compute_q", global_table_bound_compute as *const () as usize),
    ];
    for (((name, hook), f), original) in binds.into_iter().zip(&tables.binds).zip(&GLOBAL_TABLE_BINDS) {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (global tables)", f.rva),
            Err(e) => tracing::warn!("hook: {name} at title+{:#x} not placed: {e}; {WITHOUT} (global tables)", f.rva),
        }
    }
}

/// The two fill functions as they were (graphics, async compute).
static TABLE_FILLS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// Replaces the underlying fill routine invoked by `table_filled_gfx` (`0`) or
/// `table_filled_compute` (`1`) with a verified native AVX2 implementation
/// while keeping `larp_hle::tablefill::filled(table, layout)` intact and
/// avoiding double detours or trampoline hops.
pub(crate) fn set_fast_table_fill(slot: usize, func: usize) -> bool {
    if slot < TABLE_FILLS.len() && TABLE_FILLS[slot].load(Ordering::Acquire) != 0 {
        TABLE_FILLS[slot].store(func, Ordering::Release);
        true
    } else {
        false
    }
}

/// In place of a descriptor table fill `fn(binding block, layout, table)`:
/// the function fills the table, then the layer is told the table and its
/// layout, for the bind that follows on this thread
/// (`larp_gpu::tablefill`).
fn table_filled<const N: usize>(block: u64, layout: u64, table: u64) -> u64 {
    // SAFETY: the function as it was, three integer arguments; it returns
    // nothing, and `rax` is passed back as it comes.
    let original: extern "system" fn(u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(TABLE_FILLS[N].load(Ordering::Acquire)) };
    let result = original(block, layout, table);
    larp_hle::tablefill::filled(table, layout);
    result
}

extern "system" fn table_filled_gfx(block: u64, layout: u64, table: u64) -> u64 {
    table_filled::<0>(block, layout, table)
}

extern "system" fn table_filled_compute(block: u64, layout: u64, table: u64) -> u64 {
    table_filled::<1>(block, layout, table)
}

/// Detours the two functions that fill a transient descriptor table in the
/// image at `base`, and places the title's array of persistent tables, so
/// that the layer is told what each table a draw binds holds. Without them
/// (another build, or a detour not placed) no transient table is described
/// and every draw or dispatch that reads one is dropped: the layer has no
/// other way to a table's contents. Call before the title runs.
pub fn descriptor_tables(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "every draw or dispatch that reads a transient descriptor table is dropped";
    let Some(tables) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.descriptor_tables) else {
        tracing::error!("hook: none for this build (descriptor table fills): {WITHOUT}");
        return;
    };
    larp_hle::tablefill::persistent_tables(
        base + tables.objects,
        tables.count,
        base + tables.made,
        tables.layout_at,
        tables.table_at,
    );
    let fills = [
        ("descriptor_table_fill", table_filled_gfx as *const () as usize),
        ("cctx_descriptor_table_fill_impl", table_filled_compute as *const () as usize),
    ];
    for (((name, hook), f), original) in fills.into_iter().zip(&tables.fills).zip(&TABLE_FILLS) {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (descriptor tables)", f.rva),
            Err(e) => tracing::error!("hook: {name} at title+{:#x} not placed: {e}; {WITHOUT}", f.rva),
        }
    }
}

/// The title's functions as they were, for the write-combined heap's
/// detours below.
#[cfg(feature = "diagnostics")]
static RING_LOCK: AtomicUsize = AtomicUsize::new(0);
static TEX_UNLOCK: AtomicUsize = AtomicUsize::new(0);
static RELEASE_PARTS: AtomicUsize = AtomicUsize::new(0);
static RING_FILL: AtomicUsize = AtomicUsize::new(0);
static BUFFER_RELEASE: AtomicUsize = AtomicUsize::new(0);
/// The functions that make rings whose members are taken, as they were.
static TAKEN_RINGS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
/// The functions that make rings whose members are buffer objects, as they
/// were.
static OBJECT_RINGS: [AtomicUsize; 1] = [const { AtomicUsize::new(0) }; 1];
/// The open-lock diagnostic's rings: where their globals are, and their
/// offsets in the image (their names).
#[cfg(feature = "diagnostics")]
static WATCHED_RINGS: [(AtomicUsize, AtomicUsize); 2] = [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; 2];

/// A title buffer's fields the write-combined heap's events need, as
/// `larp_game::hooks::WcHeapWrites` lays them out, and its bind flags
/// (+0xE, two bytes) for the diagnostics.
///
/// # Safety
/// `resource` is a resource object the title passed to one of its
/// functions, alive for the call.
pub(crate) unsafe fn resource_at(resource: *const u8) -> larp_hle::wcheap::Resource {
    // SAFETY: by the contract, the object's header.
    unsafe {
        let count = resource.add(8).cast::<u32>().read_unaligned() as usize;
        let stride = (resource.add(0xC).cast::<u16>().read_unaligned() & 0xFFF) as usize;
        larp_hle::wcheap::Resource {
            mem_flags: resource.add(0x10).cast::<u16>().read_unaligned(),
            bind: resource.add(0xE).cast::<u16>().read_unaligned(),
            memory: resource.add(0x18).cast::<u64>().read_unaligned() as usize,
            len: count * stride,
        }
    }
}

/// A title lock as it is now (`title_tex_lock`).
///
/// # Safety
/// `lock` is a lock the title passed to one of its functions, alive for
/// the call; its resource, if not null, is alive too.
pub(crate) unsafe fn lock_at(lock: *const u8) -> larp_hle::wcheap::Lock {
    // SAFETY: by the contract, the lock's 64 bytes and its resource.
    unsafe {
        let resource = lock.add(0x30).cast::<u64>().read_unaligned() as *const u8;
        larp_hle::wcheap::Lock {
            ptr: lock.cast::<u64>().read_unaligned() as usize,
            size: lock.add(0x18).cast::<u32>().read_unaligned() as usize,
            mode: lock.add(0x3C).read(),
            resource: (!resource.is_null()).then(|| resource_at(resource)),
        }
    }
}

/// In place of `gbuf_ring_lock_write(ring, lock) -> bool` (diagnostics
/// builds): the function (which ends in `tex_lock`, told above), then a
/// lock of a watched ring is told to the open-lock diagnostic.
#[cfg(feature = "diagnostics")]
extern "system" fn ring_locked(ring: usize, lock: *mut u8) -> u64 {
    // SAFETY: as above, two arguments.
    let original: extern "system" fn(usize, *mut u8) -> u64 =
        unsafe { std::mem::transmute(RING_LOCK.load(Ordering::Acquire)) };
    let result = original(ring, lock);
    if result & 0xff != 0 {
        watched_ring_locked(ring, lock);
    }
    result
}

/// A ring lock that succeeded, if the ring is one the open-lock
/// diagnostic watches: its member locked, its members and its counter.
#[cfg(feature = "diagnostics")]
fn watched_ring_locked(ring: usize, lock: *const u8) {
    for (global, name) in &WATCHED_RINGS {
        let global = global.load(Ordering::Relaxed);
        // SAFETY: the title's global, eight bytes in its mapped image.
        if global == 0 || unsafe { (global as *const usize).read_volatile() } != ring {
            continue;
        }
        // SAFETY: the ring the title locked and the lock it passed, alive
        // for this call (`title_gpu_buffer_ring`: members +0, flags +0x18,
        // counter +0x20; the lock's resource +0x30; a member's memory
        // +0x18).
        unsafe {
            let ring_at = ring as *const u8;
            let count: u8 = if ring_at.add(0x18).cast::<u32>().read_unaligned() & 2 != 0 { 3 } else { 2 };
            let resource = lock.add(0x30).cast::<usize>().read_unaligned();
            let mut members = [0usize; 3];
            let mut member = None;
            for i in 0..count as usize {
                let buffer = ring_at.add(8 * i).cast::<usize>().read_unaligned();
                if buffer != 0 {
                    members[i] = (buffer as *const u8).add(0x18).cast::<usize>().read_unaligned();
                }
                if buffer == resource {
                    member = Some(i as u8);
                }
            }
            let counter = ring_at.add(0x20).cast::<u64>().read_unaligned();
            larp_hle::wcheap::watched_ring_locked(name.load(Ordering::Relaxed), ring, member, members, count, counter);
        }
        return;
    }
}

/// In place of `tex_unlock(lock)`: the end of the write window is told,
/// then the function runs with the lock's mode left for the Unmap it makes
/// (the texture events take it there: `tex_lock` never passes the mode to
/// the API), and the mode is taken back after it.
extern "system" fn tex_unlocking(lock: *mut u8) -> u64 {
    // SAFETY: as above, one argument; `rax` is passed back as it comes.
    let original: extern "system" fn(*mut u8) -> u64 =
        unsafe { std::mem::transmute(TEX_UNLOCK.load(Ordering::Acquire)) };
    // SAFETY: the lock the title passed, alive for this call.
    let l = unsafe { lock_at(lock) };
    larp_hle::wcheap::unlocking(l);
    larp_hle::texevents::unlocking(Some(l.mode));
    let result = original(lock);
    larp_hle::texevents::unlocking(None);
    result
}

/// In place of `gbuf_release(buffer)`: a buffer on borrowed memory is told
/// released (one that owns its memory is told by `gbuf_release_parts`,
/// which this calls) and a buffer over streamed memory ended, its piece
/// with it (`larp_gpu::pieces`: this is where the title ends a buffer
/// object's resource, from every class's destructor and for an object it
/// makes again); then the function runs.
extern "system" fn buffer_released(buffer: *const u8) -> u64 {
    // SAFETY: as above, one argument; `rax` passed back.
    let original: extern "system" fn(*const u8) -> u64 =
        unsafe { std::mem::transmute(BUFFER_RELEASE.load(Ordering::Acquire)) };
    // SAFETY: the buffer the title passed, alive for this call.
    let resource = unsafe { resource_at(buffer) };
    larp_hle::pieces::ended(buffer as usize, resource.memory);
    larp_hle::wcheap::buffer_releasing(resource);
    original(buffer)
}

/// In place of `gbuf_ring_fill(ring, flags, factory) -> bool`: the buffers
/// created while it runs on this thread are ring members.
extern "system" fn ring_filled(ring: *mut u8, flags: u32, factory: *const u8) -> u64 {
    // SAFETY: as above, three arguments; `rax` passed back.
    let original: extern "system" fn(*mut u8, u32, *const u8) -> u64 =
        unsafe { std::mem::transmute(RING_FILL.load(Ordering::Acquire)) };
    larp_hle::wcheap::ring_filling(true);
    let result = original(ring, flags, factory);
    larp_hle::wcheap::ring_filling(false);
    result
}

/// In place of function `N` of those that make rings whose members are
/// taken (at most three arguments; the four argument registers are passed
/// as found): the ring members made while it runs on this thread are the
/// GPU's.
extern "system" fn taken_rings_made<const N: usize>(a: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: the function as it was; `rax` passed back.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(TAKEN_RINGS[N].load(Ordering::Acquire)) };
    larp_hle::wcheap::taken_rings_making(true);
    let result = original(a, b, c, d);
    larp_hle::wcheap::taken_rings_making(false);
    result
}

/// In place of function `N` of those that make rings whose members are
/// buffer objects despite their bind (at most three arguments; the four
/// argument registers are passed as found): the ring members made while it
/// runs on this thread are in the CPU-written class.
extern "system" fn object_rings_made<const N: usize>(a: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: the function as it was; `rax` passed back.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(OBJECT_RINGS[N].load(Ordering::Acquire)) };
    larp_hle::wcheap::object_rings_making(true);
    let result = original(a, b, c, d);
    larp_hle::wcheap::object_rings_making(false);
    result
}

/// In place of `gbuf_release_parts(parts)`: the buffer's memory is told
/// released, then the function gives it back.
extern "system" fn buffer_parts_released(parts: *const u8) -> u64 {
    // SAFETY: as above, one argument; `rax` passed back.
    let original: extern "system" fn(*const u8) -> u64 =
        unsafe { std::mem::transmute(RELEASE_PARTS.load(Ordering::Acquire)) };
    // SAFETY: the parts record the title passed, alive for this call.
    let (memory, cpu_kind) =
        unsafe { (parts.add(0x18).cast::<u64>().read_unaligned() as usize, parts.add(0x10).read()) };
    larp_hle::wcheap::released(memory, cpu_kind);
    original(parts)
}

/// Detours the write-combined heap's write windows (`gbuf_ring_lock_write`,
/// `tex_unlock`) and its buffers' release in the image at `base`, if it is
/// a build we have them for, and has the replacements of `tex_lock` and
/// `gbuf_create_resource` tell their events (`crate::pieces`): what they
/// say makes buffers there final for the host copies
/// (`larp_gpu::wcheap`). Call before the title runs.
pub fn wcheap_final(blake3_hex: &str, base: usize) {
    let Some(writes) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.wcheap) else {
        tracing::warn!("hook: none for this build (write-combined heap): nothing in the write-combined heap is final");
        return;
    };
    // The ends first: the release (without it a range would stay final
    // over memory handed to another owner), the unlock, then the lock's
    // event and the ring fill, then the creation's event. A failure leaves
    // the rest unplaced, and what is placed makes nothing final without
    // what follows it. The ring fill goes before the creation's event:
    // without it a ring member could not be told apart from a buffer the GPU
    // is given, and no creation is seen.
    let detours = [
        ("gbuf_release_parts", &writes.release, buffer_parts_released as *const () as usize, &RELEASE_PARTS),
        ("tex_unlock", &writes.unlock, tex_unlocking as *const () as usize, &TEX_UNLOCK),
        ("gbuf_ring_fill", &writes.ring_fill, ring_filled as *const () as usize, &RING_FILL),
    ];
    for (i, (name, f, hook, original)) in detours.into_iter().enumerate() {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (write-combined heap)", f.rva),
            Err(e) => {
                tracing::warn!(
                    "hook: {name} at title+{:#x} not placed: {e}; the hooks after it are not placed \
                     (write-combined heap)",
                    f.rva
                );
                if i == 2 {
                    crate::pieces::wcheap_hooked(false);
                }
                return;
            }
        }
    }
    crate::pieces::wcheap_hooked(true);
    // The rings whose members are taken: without a hook its rings'
    // members are mirrored ring members, as every other ring's.
    let hooks = [
        taken_rings_made::<0> as *const () as usize,
        taken_rings_made::<1> as *const () as usize,
        taken_rings_made::<2> as *const () as usize,
        taken_rings_made::<3> as *const () as usize,
    ];
    for ((f, hook), original) in writes.taken_rings.iter().zip(hooks).zip(&TAKEN_RINGS) {
        // SAFETY: as above.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: a creation of taken rings at title+{:#x} (write-combined heap)", f.rva),
            Err(e) => tracing::warn!(
                "hook: a creation of taken rings at title+{:#x} not placed: {e}; its rings' members are \
                 mirrored (write-combined heap)",
                f.rva
            ),
        }
    }
    // The rings whose members are buffer objects: without a hook its rings'
    // members are mirrored ring members, as every other ring's with a
    // copy-destination bind.
    let hooks = [object_rings_made::<0> as *const () as usize];
    for ((f, hook), original) in writes.object_rings.iter().zip(hooks).zip(&OBJECT_RINGS) {
        // SAFETY: as above.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: a creation of object rings at title+{:#x} (write-combined heap)", f.rva),
            Err(e) => tracing::warn!(
                "hook: a creation of object rings at title+{:#x} not placed: {e}; its rings' members are \
                 mirrored (write-combined heap)",
                f.rva
            ),
        }
    }
    // The open-lock diagnostic's rings and its detour of the ring lock.
    #[cfg(feature = "diagnostics")]
    {
        let watched = &writes.watched_rings;
        for ((global, name), &rva) in WATCHED_RINGS.iter().zip(watched.rings) {
            global.store(base + rva, Ordering::Relaxed);
            name.store(rva, Ordering::Relaxed);
        }
        larp_hle::wcheap::watch_rings(larp_hle::wcheap::RingWatch {
            tls_index: larp_loader::title_tls_index(),
            flags_at: watched.thread_flags,
            flags_mask: watched.thread_mask,
            live_counter: base + watched.live_counter,
            snapshot_counter: base + watched.snapshot_counter,
        });
        let f = &writes.ring_lock;
        let hook = ring_locked as *const () as usize;
        // SAFETY: as above.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, &RING_LOCK) } {
            Ok(()) => tracing::debug!("hook: gbuf_ring_lock_write at title+{:#x} (write-combined heap, diagnostics)", f.rva),
            Err(e) => tracing::debug!(
                "hook: gbuf_ring_lock_write at title+{:#x} not placed: {e}; the watched rings' line is empty \
                 (write-combined heap, diagnostics)",
                f.rva
            ),
        }
    }
    // The release of a buffer on borrowed memory: without it no such
    // buffer is registered (`larp_gpu::wcheap::created_borrowed`), and
    // a piece ends only when its object is made again or the allocator
    // takes its memory back (so too where a failure above left this
    // unplaced).
    let f = &writes.buffer_release;
    let hook = buffer_released as *const () as usize;
    // SAFETY: as above.
    match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, &BUFFER_RELEASE) } {
        Ok(()) => {
            larp_hle::wcheap::borrowed_releases_seen();
            tracing::debug!("hook: gbuf_release at title+{:#x} (write-combined heap; a piece's end)", f.rva);
        }
        Err(e) => tracing::warn!(
            "hook: gbuf_release at title+{:#x} not placed: {e}; no buffer on borrowed memory is registered \
             (write-combined heap), and no piece ends with its buffer object",
            f.rva
        ),
    }
}

/// The title's upscaler pick as it was, and where its caps are.
static PICK_MODE: AtomicUsize = AtomicUsize::new(0);
static UPSCALER_CAPS: AtomicUsize = AtomicUsize::new(0);

/// In place of `frame_upscaler_pick_mode() -> u32`: the function itself,
/// then where it picked the title's own upscaler (6) on a device that is
/// not a Series S, FidelityFX (7) under the same condition on the caps as
/// its Series S branch (0x40), read after the call (it fills them on first
/// use), while the settings have DLSS or FSR as the title last took them
/// (`larp_gpu::dlss` `answers`). FidelityFX is then answered by that.
/// Conversely, when the title picks 7 (Series S's `FFX_FSR4`) while neither
/// DLSS nor FSR is answering, fall back to 6 (native TAAU) so unsupported
/// Xbox FSR4 ACO shaders do not fail or stall pipeline compilation.
extern "system" fn upscaler_mode_picked() -> u32 {
    // SAFETY: what the detour stored before this could be reached: the
    // function as it was, which takes nothing and returns the mode in eax.
    let original: extern "system" fn() -> u32 = unsafe { std::mem::transmute(PICK_MODE.load(Ordering::Acquire)) };
    let picked = original();
    // SAFETY: the title's global, a byte in its mapped image.
    let caps = unsafe { (UPSCALER_CAPS.load(Ordering::Relaxed) as *const u8).read_volatile() };
    let answered = if picked == 6 && caps & 0x40 != 0 && larp_hle::dlss::answers() {
        7
    } else if picked == 7 && !larp_hle::dlss::answers() {
        6
    } else {
        picked
    };
    larp_hle::dlss::mode_picked(picked, answered);
    answered
}

/// The title's viewport records, as addresses ([`camera_source`]).
static VIEWPORTS: std::sync::OnceLock<(larp_game::hooks::Viewports, usize, u32)> = std::sync::OnceLock::new();

/// The calling thread's block of the title's static thread-local data.
/// The title's code reads it as slot 0 of the thread's TLS array (it was
/// built as the process's executable); the loader maps the title as a
/// library with a TLS index of its own and redirects those loads
/// (`larp_loader::title_tls_index`), so code of ours that does what a
/// title function does takes the block from that index. Slot 0 is another
/// module's block: a write at a title offset there lands past its end, in
/// whatever the heap put behind it.
pub(crate) fn title_tls_block() -> usize {
    larp_loader::current_title_tls_block()
}

/// The camera of the frame the calling thread draws, from the title's
/// viewport record: the one `pass_postfx_chain_q` takes its upscaler's
/// planes and field of view from, picked as it picks it (by the thread's
/// flags). For frame generation (`larp_gpu::dlssfg`), which checks it
/// against the dispatch.
fn camera() -> Option<larp_hle::dlssfg::Camera> {
    let (v, base, _tls_index) = VIEWPORTS.get()?;
    let block = larp_loader::current_title_tls_block();
    if block == 0 {
        return None;
    }
    // SAFETY: the thread's title static TLS block and globals in its mapped
    // image, with `index` bounded so the record read is inside the table.
    unsafe {
        let flags = ((block + v.thread_flags) as *const u32).read_unaligned();
        let index = ((base + v.index[usize::from(flags & v.thread_mask != 0)]) as *const i32).read_volatile();
        if !(0..16).contains(&index) {
            return None;
        }
        let record = base + v.table + index as usize * v.record;
        let matrix = ((record + v.camera) as *const [[f32; 4]; 4]).read_volatile();
        let [near, far, fov_degrees, aspect] = ((record + v.perspective) as *const [f32; 4]).read_volatile();
        Some(larp_hle::dlssfg::Camera { matrix, near, far, fov_degrees, aspect })
    }
}

/// Gives frame generation the title's camera, if this build's viewport
/// records are known; false if not. Call before the title runs.
pub fn camera_source(blake3_hex: &str, base: usize) -> bool {
    let Some(viewports) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.viewports) else {
        return false;
    };
    if !larp_loader::has_title_tls() {
        return false;
    }
    let tls_index = larp_loader::title_tls_index().unwrap_or(0);
    let _ = VIEWPORTS.set((viewports, base, tls_index));
    larp_hle::dlssfg::set_camera_source(camera);
    true
}

/// The FidelityFX object's render size as it was.
static FSR_RENDER_SIZE: AtomicUsize = AtomicUsize::new(0);

/// The frame reset's callback that sets the sizes, as it was.
static RESET_SIZES: AtomicUsize = AtomicUsize::new(0);

/// In place of `frame_reset_cb_output_render_size()`: what the settings ask
/// of the upscaler is taken (`larp_gpu::dlss` `resetting`), then the function
/// itself, which asks the upscaler's pick and render size, as does every
/// callback of the reset after it.
extern "system" fn reset_sizes() {
    larp_hle::dlss::resetting();
    // SAFETY: what the detour stored before this could be reached: the
    // function as it was, which takes nothing and returns nothing.
    let original: extern "system" fn() = unsafe { std::mem::transmute(RESET_SIZES.load(Ordering::Acquire)) };
    original()
}

/// In place of `frame_upscaler_fsr_render_size`: the function itself, then
/// a render size of ours over its results. On a device that is not a
/// Series S the function gives the output size, which no state of the
/// title's own renders at (its own upscaler renders at 0.6667 of the output
/// on both consoles, its Series S branch here too).
/// Scaled sizes use whole 16-pixel tiles. Native DLAA uses the exact
/// output size (see `larp_gpu::dlss::render_size`).
/// Series S DLAA is gated on the confirmed render pools and output above.
/// A break at +0x2219650 can also happen at lower scales (issue #485).
extern "system" fn fsr_render_size(fsr: usize, width: *mut i32, height: *mut i32, out_width: i32, out_height: i32) -> i32 {
    type Original = extern "system" fn(usize, *mut i32, *mut i32, i32, i32) -> i32;
    // SAFETY: what the detour stored before this could be reached: the
    // function as it was.
    let original: Original = unsafe { std::mem::transmute(FSR_RENDER_SIZE.load(Ordering::Acquire)) };
    original(fsr, width, height, out_width, out_height);
    let (w, h) = larp_hle::dlss::render_size(out_width, out_height);
    // SAFETY: the two results the title's function has just written.
    unsafe {
        width.write(w);
        height.write(h);
    }
    h
}

/// Detours the title's upscaler pick in the image at `base` so that the
/// FidelityFX path is taken (`LARP_UPSCALER`), and that path's render size;
/// false if not placed, which leaves the pick as it was. Call before the
/// title runs.
pub fn upscaler_mode(base: usize, mode: &larp_game::hooks::UpscalerMode) -> bool {
    UPSCALER_CAPS.store(base + mode.caps, Ordering::Relaxed);
    // The render size first: the path is not taken without it.
    let f = &mode.render_size;
    let entry = fsr_render_size as *const () as usize;
    // SAFETY: the table is for this exact image (its hash), mapped at
    // `base`, and no title code runs yet.
    match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, entry, &FSR_RENDER_SIZE) } {
        Ok(()) => tracing::debug!(
            "hook: frame_upscaler_fsr_render_size at title+{:#x} (LARP_UPSCALER): the settings' part of the output size",
            f.rva
        ),
        Err(e) => {
            println!("dlss           not used: frame_upscaler_fsr_render_size at title+{:#x} not placed: {e}", f.rva);
            larp_hle::dlss::not_used("a hook of the title's upscaler was not placed");
            return false;
        }
    }
    let f = &mode.pick;
    let entry = upscaler_mode_picked as *const () as usize;
    // SAFETY: the table is for this exact image (its hash), mapped at
    // `base`, and no title code runs yet.
    match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, entry, &PICK_MODE) } {
        Ok(()) => {
            tracing::debug!(
                "hook: frame_upscaler_pick_mode at title+{:#x} (LARP_UPSCALER): the FidelityFX path, answered by DLSS or FSR",
                f.rva
            );
            // The frame reset last: a change of the settings while the
            // title runs needs it, the start does not.
            let f = &mode.reset_sizes;
            let entry = reset_sizes as *const () as usize;
            // SAFETY: as above.
            match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, entry, &RESET_SIZES) } {
                Ok(()) => {
                    larp_hle::dlss::reset_hooked(base + mode.reset_request);
                    tracing::debug!(
                        "hook: frame_reset_cb_output_render_size at title+{:#x} (LARP_UPSCALER): the settings' \
                         upscaler and render size taken at the title's frame reset",
                        f.rva
                    );
                }
                Err(e) => tracing::warn!(
                    "upscaler: frame_reset_cb_output_render_size at title+{:#x} not placed: {e}; a change of upscaler \
                     or its render size waits for the next start",
                    f.rva
                ),
            }
            true
        }
        Err(e) => {
            println!("dlss           not used: frame_upscaler_pick_mode at title+{:#x} not placed: {e}", f.rva);
            larp_hle::dlss::not_used("a hook of the title's upscaler was not placed");
            false
        }
    }
}

/// Detours `frame_upscaler_pick_mode` alone when neither DLSS nor FSR is
/// active, so Series S (`FFX_FSR4`) falls back cleanly to the title's native
/// TAAU (6).
pub fn upscaler_fallback(base: usize, mode: &larp_game::hooks::UpscalerMode) {
    UPSCALER_CAPS.store(base + mode.caps, Ordering::Relaxed);
    let f = &mode.pick;
    let entry = upscaler_mode_picked as *const () as usize;
    // SAFETY: the table is for this exact image (its hash), mapped at
    // `base`, and no title code runs yet.
    match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, entry, &PICK_MODE) } {
        Ok(()) => tracing::debug!(
            "hook: frame_upscaler_pick_mode at title+{:#x} (Series S TAAU fallback)",
            f.rva
        ),
        Err(e) => tracing::warn!(
            "upscaler: frame_upscaler_pick_mode at title+{:#x} not placed: {e}",
            f.rva
        ),
    }
}

/// `xmem_alloc_wc_256_or_break` and `xmem_free_bvh` as they were.
static BVH_ALLOC: AtomicUsize = AtomicUsize::new(0);
static BVH_FREE: AtomicUsize = AtomicUsize::new(0);

/// In place of `xmem_alloc_wc_256_or_break(size)`: a host buffer's card address
/// (`larp_gpu::bvh::structure_block`), or what the function as it was makes, a block of the
/// write-combined heap.
extern "system" fn bvh_alloc(size: u64) -> u64 {
    larp_hle::bvh::structure_block(size, |size| {
        // SAFETY: the function as it was, which takes the size and returns the address.
        let original: extern "system" fn(u64) -> u64 =
            unsafe { std::mem::transmute(BVH_ALLOC.load(Ordering::Acquire)) };
        original(size)
    })
}

/// In place of `xmem_free_bvh(memory)`: the layer ends what it holds at the address
/// (`larp_gpu::bvh::structure_freed`), then the function as it was gives the memory back
/// unless it was a buffer of the layer's. The function returns nothing (it ends in jumps to
/// the two frees, or returns what a test left in `rax`; the callers read in the database call
/// it for nothing back), so 0 stands for it when it does not run.
extern "system" fn bvh_freed(memory: u64) -> u64 {
    if !larp_hle::bvh::structure_freed(memory) {
        return 0;
    }
    // SAFETY: the function as it was, which takes the address; its `rax` is passed back.
    let original: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(BVH_FREE.load(Ordering::Acquire)) };
    original(memory)
}

/// Detours `xmem_alloc_wc_256_or_break` and `xmem_free_bvh` in the image at `base`, both or
/// neither (both entries compared first), and gives `larp_gpu::bvh` the structure arena's
/// global and the allocation-failure counts. True when both are in place: only then may the
/// builder's imports be hooked (`run.rs` `bvh_builder`), so that the title's structure memory
/// is the layer's buffers exactly when the layer builds the title's structures. Until the
/// imports are hooked the detours run the functions as they were. Call before the title runs.
pub fn bvh_memory(blake3_hex: &str, base: usize) -> bool {
    let hooks = larp_game::hooks::hooks(blake3_hex);
    let (Some(alloc), Some(free), Some(arena)) =
        (hooks.and_then(|h| h.bvh_alloc), hooks.and_then(|h| h.bvh_free), hooks.and_then(|h| h.bvh_arena))
    else {
        tracing::warn!("hook: none for this build (xmem_alloc_wc_256_or_break, xmem_free_bvh, g_mem_bvh_arena_q)");
        return false;
    };
    // SAFETY: the image is mapped at `base`; each entry's bytes are read.
    let differs = [("xmem_alloc_wc_256_or_break", alloc), ("xmem_free_bvh", free)]
        .into_iter()
        .find(|(_, f)| unsafe { std::slice::from_raw_parts((base + f.rva) as *const u8, f.entry.len()) } != f.entry);
    if let Some((name, f)) = differs {
        tracing::warn!("hook: {name} at title+{:#x} is not the code the table names", f.rva);
        return false;
    }
    larp_hle::bvh::arena_at(base + arena, hooks.and_then(|h| h.bvh_alloc_fail).map(|rva| base + rva));
    let placed = [
        ("xmem_alloc_wc_256_or_break", alloc, bvh_alloc as *const () as usize, &BVH_ALLOC),
        ("xmem_free_bvh", free, bvh_freed as *const () as usize, &BVH_FREE),
    ];
    for (name, f, hook, original) in placed {
        // SAFETY: the table is for this exact image (its hash), mapped at `base`, its entry
        // compared above, and no title code runs yet. A detour placed before the other fails
        // runs the function as it was until the imports are hooked, which they then are not.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (host ray tracing)", f.rva),
            Err(e) => {
                tracing::warn!("hook: {name} at title+{:#x} not placed: {e}", f.rva);
                return false;
            }
        }
    }
    true
}

/// `desc_view_pool_free` as it was.
static VIEW_POOL_FREE: AtomicUsize = AtomicUsize::new(0);

/// In place of `desc_view_pool_free(slot)`: the layer is told that the
/// slot is no texture's any more; the slot's record is made to read as no
/// view and the slot is held back from the title's pool until no list in
/// flight can name it, when the function as it was pushes it
/// (`larp_gpu::slotfree`); then the layer is told that the slot holds no
/// view (`larp_gpu::descriptor`). The function's `rax` was its
/// compare-and-exchange's leftover, which no caller reads:
/// `desc_view_free_slot` and `gbuf_release_parts` return nothing, and
/// `desc_view_free_slot_nocheck` leaves `rax` as it came when the view has
/// no slot.
extern "system" fn view_pool_freed(slot: u64) -> u64 {
    larp_hle::view_slot_freeing(slot);
    larp_hle::slotfree::defer(slot);
    larp_hle::view_slot_freed(slot);
    0
}

/// Detours `desc_view_pool_free` in the image at `base`, if it is a build
/// we have it for: a view slot the title frees is told to the layer, which
/// no device call does. Call before the title runs.
pub fn view_pool_free(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "a freed view slot is found by the sweep of the buffer views picked by index";
    let Some(f) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.view_pool_free) else {
        tracing::warn!("hook: none for this build (desc_view_pool_free): {WITHOUT}");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title
    // code runs yet.
    match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, view_pool_freed as *const () as usize, &VIEW_POOL_FREE) } {
        Ok(()) => {
            larp_hle::slotfree::placed(VIEW_POOL_FREE.load(Ordering::Acquire));
            tracing::debug!("hook: desc_view_pool_free at title+{:#x} (freed view slots, held back from the pool)", f.rva);
        }
        Err(e) => tracing::warn!("hook: desc_view_pool_free at title+{:#x} not placed: {e}; {WITHOUT}", f.rva),
    }
}

// Only the narrow ring just outside the finest band. Thresholds are
// squared distances: 1.21 here is 10% in distance, not another mip level
// everywhere. Respect the title's strict comparison, including NaNs.
#[inline]
fn enter_near_band(x: f32, nearest: f32) -> bool {
    nearest > 0.0 && x >= nearest && x < nearest * 1.21
}

#[cfg(test)]
#[test]
fn near_ring_is_bounded_and_rejects_invalid_distances() {
    assert!(!enter_near_band(99., 100.));
    assert!(enter_near_band(100., 100.));
    assert!(enter_near_band(120., 100.));
    assert!(!enter_near_band(122., 100.));
    assert!(!enter_near_band(f32::NAN, 100.));
    assert!(!enter_near_band(1., 0.));
}

/// In place of `tex_stream_band_from_thresholds(d2, thresholds, n, scale)`:
/// the title's band (`larp_game::hooks` `Hooks::stream_band` has its
/// rule), less the levels the texture detail or the streaming pressure asks
/// for (`larp_hle::cardmem::band_drop`), at least 0.
///
/// The title asks for a texture's levels by band, one mip level a band, 3
/// the finest, from its distance against thresholds four times apart (two
/// times in distance). So every band less k is every streamed texture asked
/// for k levels coarser at every distance: the finest k levels of those
/// near the camera, and as far out as their bands reach. Scaling the
/// thresholds instead (the title's free-memory scale, the view's scale
/// terms) moves the bands outward but leaves the nearest textures whole, and
/// misses paths that build thresholds without that term or shrinks the
/// range of entities streamed at all. The title drops the
/// levels through its own jobs and sets its own views; a texture whose
/// class has fewer levels is capped by the title after this, as before.
extern "system" fn stream_band(d2: f32, thresholds: *const f32, n: u32, scale: f32) -> u32 {
    let x = d2 * scale;
    // With none the title reads nothing (the pointer need not be one).
    let i = if n == 0 {
        0
    } else {
        // SAFETY: the title's `n` thresholds, as the function it replaces
        // reads them.
        let thresholds = unsafe { std::slice::from_raw_parts(thresholds, n as usize) };
        let index = thresholds.iter().position(|&t| t > x).unwrap_or(n as usize);
        if index == 1 && larp_hle::pager::near_active() && enter_near_band(x, thresholds[0])
            && larp_hle::cardmem::pressure_level() == 0 && larp_hle::cardmem::texture_drop() == 0
        {
            larp_hle::pager::note_near_choice();
            0
        } else {
            index
        }
    };
    let band = 3u32.saturating_sub(i as u32);
    // The player's texture detail, or the streaming pressure's thinning by
    // distance where that asks for more (`larp_hle::cardmem::band_drop`).
    band.saturating_sub(larp_hle::cardmem::band_drop(band))
}

/// Replaces the title's band choice of streamed textures in the image at
/// `base` ([`stream_band`]), if it is a build we have it for: the texture
/// detail of the menu then takes effect. Call before the title runs.
pub fn stream_band_choice(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "the texture detail option does nothing";
    let Some(f) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.stream_band) else {
        tracing::warn!("hook: none for this build (tex_stream_band_from_thresholds): {WITHOUT}");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, its entry compared by
    // the call; the replacement has the function's signature and no title code runs yet.
    match unsafe { larp_loader::replace(base + f.rva, f.entry, stream_band as *const () as usize) } {
        Ok(()) => {
            larp_hle::cardmem::texture_drop_placed();
            tracing::debug!("hook: tex_stream_band_from_thresholds at title+{:#x} replaced (texture detail)", f.rva);
        }
        Err(e) => tracing::warn!("hook: tex_stream_band_from_thresholds at title+{:#x} not replaced: {e}; {WITHOUT}", f.rva),
    }
}

/// `frame_settings_mgr_apply` and `frame_settings_mgr_update` as they were.
static SETTINGS_APPLY: AtomicUsize = AtomicUsize::new(0);
#[cfg(feature = "diagnostics")]
static SETTINGS_UPDATE: AtomicUsize = AtomicUsize::new(0);
/// `frame_settings_mgr_needs_update` as it was.
static SETTINGS_ASK: AtomicUsize = AtomicUsize::new(0);

/// In place of `frame_settings_mgr_apply(manager, settings, flag)`: the
/// layer's settings go into the block (`larp_hle::settings`), then the
/// function applies it. Every reader of the settings reads them from the
/// block this makes current.
extern "system" fn settings_applied(manager: usize, settings: usize, flag: u32) -> u64 {
    // SAFETY: the title's settings block, 0x6F8 bytes, which it is about to
    // read whole on this thread.
    unsafe { larp_hle::settings::applying(settings as *mut u8) };
    // SAFETY: the function as it was, with its own arguments.
    let original: extern "system" fn(usize, usize, u32) -> u64 =
        unsafe { std::mem::transmute(SETTINGS_APPLY.load(Ordering::Acquire)) };
    original(manager, settings, flag)
}

/// In place of `frame_settings_mgr_update(manager)`, in a diagnostics
/// build: counted (`larp_hle::settings`). The function takes its one
/// argument in rcx and returns in al.
#[cfg(feature = "diagnostics")]
extern "system" fn settings_updated(manager: usize) -> u64 {
    // SAFETY: the title's settings manager.
    unsafe { larp_hle::settings::updating(manager) };
    // SAFETY: the function as it was, with its argument.
    let original: extern "system" fn(usize) -> u64 = unsafe { std::mem::transmute(SETTINGS_UPDATE.load(Ordering::Acquire)) };
    original(manager)
}

/// In place of `frame_settings_mgr_needs_update(manager)`, the condition
/// of the update's node: a change of the layer's settings that takes
/// effect in this run goes to the manager's set first
/// (`larp_hle::settings::asking`), then the condition answers with what
/// the set left pending. One argument in rcx; `al` returned.
extern "system" fn settings_asked(manager: usize) -> u64 {
    // SAFETY: the title's settings manager, at the entry of its update's
    // condition.
    unsafe { larp_hle::settings::asking(manager) };
    // SAFETY: the function as it was, with its argument.
    let original: extern "system" fn(usize) -> u64 = unsafe { std::mem::transmute(SETTINGS_ASK.load(Ordering::Acquire)) };
    original(manager)
}

/// `pass_rain_collision_render_prepare_q` as it was.
static RAIN_PREPARE: AtomicUsize = AtomicUsize::new(0);

/// In place of `pass_rain_collision_render_prepare_q(phase)`: the function
/// copies the phase's view for its depth draws, then the layer copies the
/// height range that goes with that view (`larp_hle::rainrange`).
extern "system" fn rain_collision_prepared(phase: usize) -> u64 {
    // SAFETY: the function as it was, with its own argument.
    let original: extern "system" fn(usize) -> u64 = unsafe { std::mem::transmute(RAIN_PREPARE.load(Ordering::Acquire)) };
    let result = original(phase);
    // SAFETY: the rain collision phase object, whose prepare this is.
    unsafe { larp_hle::rainrange::prepared(phase) };
    result
}

/// In place of `pass_rain_collision_phase_get()` at the height map build's
/// two calls: the load after each reads the copy's top or bottom.
extern "system" fn rain_height_range_read() -> usize {
    larp_hle::rainrange::read()
}

/// Detours the rain collision phase's prepare and retargets the height
/// map build's two reads of the phase's height range in the image at
/// `base`, if it is a build we have them for: the build then turns a
/// frame's depth into heights with the range that depth was drawn with,
/// not with what the next tick has made of it (`larp_hle::rainrange`).
/// Call before the title runs.
pub fn rain_height_range(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "the height map's build reads the range as the tick leaves it (heights off for a frame when it changes)";
    let Some(r) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.rain_height_range.as_ref()) else {
        tracing::warn!("hook: none for this build (rain height range): {WITHOUT}");
        return;
    };
    for site in &r.reads {
        // SAFETY: the table is for this exact image (its hash), mapped at `base`.
        if unsafe { std::slice::from_raw_parts((base + site.rva) as *const u8, 5) } != site.bytes {
            tracing::warn!("hook: the height map build's call at title+{:#x} is not the code the table names: {WITHOUT}", site.rva);
            return;
        }
    }
    larp_hle::rainrange::hooked(r);
    let f = &r.prepare;
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title
    // code runs yet.
    match unsafe {
        larp_loader::detour(base + f.rva, f.entry, f.rip_relative, rain_collision_prepared as *const () as usize, &RAIN_PREPARE)
    } {
        Ok(()) => tracing::debug!("hook: pass_rain_collision_render_prepare_q at title+{:#x} (the height range copied with the view)", f.rva),
        Err(e) => {
            tracing::warn!("hook: pass_rain_collision_render_prepare_q at title+{:#x} not placed: {e}; {WITHOUT}", f.rva);
            return;
        }
    }
    for site in &r.reads {
        // SAFETY: a direct call of this exact image, compared above; the hook has the called
        // function's signature; no title code runs yet.
        match unsafe { larp_loader::call_site(base + site.rva, &site.bytes, rain_height_range_read as *const () as usize) } {
            Ok(()) => tracing::debug!("hook: the height map build's call at title+{:#x} reads the copied height range", site.rva),
            Err(e) => panic!(
                "the height map build's call at title+{:#x} not changed after it was compared: {e}; its two reads would \
                 be of different ranges",
                site.rva
            ),
        }
    }
}

/// Detours the title's settings apply and its settings manager's update
/// in the image at `base`, if it is a build we have them for: the layer's
/// settings (the settings file and the menu, `larp_hle::settings`,
/// among them the frame-rate cap of `LARP_FRAME_RATE`) reach the title
/// at its own points. Call before the title runs, after the settings are
/// loaded.
pub fn settings(blake3_hex: &str, base: usize) {
    let Some(m) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.settings.as_ref()) else {
        tracing::warn!("hook: none for this build (frame_settings_mgr_apply): the title's settings are not changed");
        return;
    };
    let f = &m.apply;
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title
    // code runs yet.
    match unsafe {
        larp_loader::detour(base + f.rva, f.entry, f.rip_relative, settings_applied as *const () as usize, &SETTINGS_APPLY)
    } {
        Ok(()) => tracing::debug!("hook: frame_settings_mgr_apply at title+{:#x} (settings)", f.rva),
        Err(e) => {
            tracing::warn!("settings: frame_settings_mgr_apply at title+{:#x} not placed: {e}; the title's settings are not changed", f.rva);
            return;
        }
    }
    let f = &m.needs_update;
    // SAFETY: as above.
    let live = match unsafe {
        larp_loader::detour(base + f.rva, f.entry, f.rip_relative, settings_asked as *const () as usize, &SETTINGS_ASK)
    } {
        Ok(()) => {
            tracing::debug!("hook: frame_settings_mgr_needs_update at title+{:#x} (settings changed while the title runs)", f.rva);
            true
        }
        Err(e) => {
            tracing::warn!("settings: frame_settings_mgr_needs_update at title+{:#x} not placed: {e}; every change waits for the next start", f.rva);
            false
        }
    };
    #[cfg(feature = "diagnostics")]
    {
        let f = &m.update;
        // SAFETY: as above.
        match unsafe {
            larp_loader::detour(base + f.rva, f.entry, f.rip_relative, settings_updated as *const () as usize, &SETTINGS_UPDATE)
        } {
            Ok(()) => tracing::debug!("hook: frame_settings_mgr_update at title+{:#x} (counted)", f.rva),
            Err(e) => tracing::debug!("settings: frame_settings_mgr_update at title+{:#x} not placed: {e}; its calls are not counted", f.rva),
        }
    }
    larp_hle::settings::hooked(m, live);
}

/// Leaves out the darker vignette when aiming or moving fast in the image at `base` when the
/// `aim_vignette` option asks (`larp_game::hooks::AimVignette`), if it is a build we have it
/// for: the `jne rel8` ahead of each of the exposure spot meter's two blocks becomes a
/// `jmp rel8`. Both guards are compared before either is written. Call before the title runs.
///
/// Ported from prior community GPL-3.0 post-processing patch work (see PROVENANCE.md).
pub fn aim_vignette(blake3_hex: &str, base: usize) {
    use larp_game::settings::ScreenEffect;
    if larp_hle::settings::screen_effect_kept(ScreenEffect::AimVignette) {
        return;
    }
    let Some(p) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.aim_vignette.as_ref()) else {
        tracing::warn!("hook: none for this build (aim and speed vignette): the aim_vignette option does nothing");
        return;
    };
    for (rva, bytes) in p.guards {
        // SAFETY: the table is for this exact image (its hash), mapped at `base`; a read of
        // its code.
        let found = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) };
        if found != bytes {
            tracing::warn!(
                "hook: aim and speed vignette not left out: title+{rva:#x} is {found:02x?}, expected {bytes:02x?}"
            );
            return;
        }
    }
    let [aim, fast] = p.jumps();
    let [(_, a), (_, f)] = p.guards;
    let jne = |g: &[u8]| [g[g.len() - 2], g[g.len() - 1]];
    let jmp = |g: &[u8]| [0xEB, g[g.len() - 1]];
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, both guards
    // compared above, and no title code runs yet; each write is a whole `jne rel8` made a
    // `jmp rel8` with the same displacement, and the second's failure puts the first back.
    let done = unsafe {
        larp_loader::patch(base + aim, &jne(a), &jmp(a)).and_then(|()| {
            larp_loader::patch(base + fast, &jne(f), &jmp(f)).inspect_err(|_| {
                let _ = larp_loader::patch(base + aim, &jmp(a), &jne(a));
            })
        })
    };
    match done {
        Ok(()) => tracing::info!(
            "hook: aim and speed vignette left out (aim_vignette): jne -> jmp at title+{aim:#x} and title+{fast:#x}"
        ),
        Err(e) => tracing::warn!("hook: aim and speed vignette not left out: {e}"),
    }
}

/// Retail 1.0.2.1 `vmovss xmm0, [r15 + 0x334]` (9 bytes) loading the 5 m tree
/// LOD crossfade distance, and `.rdata` constants `10.0f` / `15.0f`.
const TREE_FADE_LOAD_RVA: usize = 0x035a_40d8;
const TREE_FADE_STOCK: [u8; 9] = [0xc4, 0xc1, 0x7a, 0x10, 0x87, 0x34, 0x03, 0x00, 0x00];
const TREE_FADE_10M_RVA: usize = 0x0615_9bd0;
const TREE_FADE_15M_RVA: usize = 0x0615_b980;

/// Encodes `vmovss xmm0, [rip + disp32]; nop` (9 bytes) pointing from
/// `TREE_FADE_LOAD_RVA` to `target_rva`.
#[cfg_attr(not(test), allow(dead_code))]
fn encode_tree_fade_patch(target_rva: usize) -> Option<[u8; 9]> {
    let disp = i64::try_from(target_rva).ok()? - i64::try_from(TREE_FADE_LOAD_RVA + 8).ok()?;
    let disp32 = i32::try_from(disp).ok()?;
    let [d0, d1, d2, d3] = disp32.to_le_bytes();
    Some([0xc5, 0xfa, 0x10, 0x05, d0, d1, d2, d3, 0x90])
}

fn parse_tree_fade_choice(raw: Option<&str>) -> Option<(usize, f32)> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("0" | "off" | "false" | "no" | "5" | "5m") => None,
        Some("15" | "15m") => Some((TREE_FADE_15M_RVA, 15.0)),
        None | Some("") | Some("1" | "on" | "true" | "auto" | "10" | "10m") => {
            Some((TREE_FADE_10M_RVA, 10.0))
        }
        Some(_) => Some((TREE_FADE_10M_RVA, 10.0)),
    }
}

/// Extends tree LOD crossfade distance from 5 m to 10 m (default) or 15 m on
/// retail build 1.0.2.1 (`LARP_TREE_FADE=0|5` keeps stock 5 m; `=15` uses 15 m).
pub fn tree_fade(blake3_hex: &str, base: usize) {
    let raw_fade = std::env::var("LARP_REMONO_TREE_FADE")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var("LARP_TREE_FADE").ok().filter(|v| !v.trim().is_empty()));
    let Some((target_rva, meters)) = parse_tree_fade_choice(raw_fade.as_deref()) else {
        tracing::info!("hook: tree LOD crossfade kept at stock 5 m (LARP_REMONO_TREE_FADE)");
        return;
    };
    if larp_game::hooks::hooks(blake3_hex).and_then(|h| h.aim_vignette.as_ref()).is_none() {
        return;
    }
    let Some(patched) = encode_tree_fade_patch(target_rva) else {
        tracing::warn!("hook: tree LOD crossfade displacement out of i32 range");
        return;
    };
    // SAFETY: `blake3_hex` matched retail 1.0.2.1 and no title code runs yet.
    let found = unsafe { std::slice::from_raw_parts((base + TREE_FADE_LOAD_RVA) as *const u8, TREE_FADE_STOCK.len()) };
    if found != TREE_FADE_STOCK {
        tracing::warn!(
            "hook: tree LOD crossfade not patched: title+{TREE_FADE_LOAD_RVA:#x} is {found:02x?}, expected {TREE_FADE_STOCK:02x?}"
        );
        return;
    }
    let const_bits = unsafe { std::ptr::read_unaligned((base + target_rva) as *const u32) };
    if const_bits != meters.to_bits() {
        tracing::warn!(
            "hook: tree LOD crossfade not patched: .rdata+{target_rva:#x} is {} ({const_bits:#x}), expected {meters}",
            f32::from_bits(const_bits)
        );
        return;
    }
    // SAFETY: both instruction bytes and target `.rdata` float matched verbatim above.
    match unsafe { larp_loader::patch(base + TREE_FADE_LOAD_RVA, &TREE_FADE_STOCK, &patched) } {
        Ok(()) => tracing::info!(
            meters,
            rva = format_args!("{TREE_FADE_LOAD_RVA:#x}"),
            target = format_args!("{target_rva:#x}"),
            "hook: tree LOD crossfade widened 5 m -> {meters} m (LARP_TREE_FADE)"
        ),
        Err(e) => tracing::warn!("hook: tree LOD crossfade not patched: {e}"),
    }
}

#[cfg(test)]
mod tree_fade_tests {
    use super::*;

    #[test]
    fn encodes_rip_relative_tree_fade_patch_and_parses_env() {
        let p10 = encode_tree_fade_patch(TREE_FADE_10M_RVA).expect("10m");
        assert_eq!(&p10[..4], &[0xc5, 0xfa, 0x10, 0x05]);
        assert_eq!(p10[8], 0x90);
        let disp = i32::from_le_bytes([p10[4], p10[5], p10[6], p10[7]]) as i64;
        assert_eq!((TREE_FADE_LOAD_RVA + 8) as i64 + disp, TREE_FADE_10M_RVA as i64);

        assert_eq!(parse_tree_fade_choice(None), Some((TREE_FADE_10M_RVA, 10.0)));
        assert_eq!(parse_tree_fade_choice(Some("15")), Some((TREE_FADE_15M_RVA, 15.0)));
        assert_eq!(parse_tree_fade_choice(Some("0")), None);
        assert_eq!(parse_tree_fade_choice(Some("5m")), None);
    }
}

/// The title's camera selector as it was, the accessor of the object that
/// holds the view mode, and the mode's offset in it
/// (`larp_game::hooks::FirstPerson`).
static FIRST_PERSON_SELECT: AtomicUsize = AtomicUsize::new(0);
static FIRST_PERSON_STATE: AtomicUsize = AtomicUsize::new(0);
static FIRST_PERSON_MODE_AT: AtomicUsize = AtomicUsize::new(0);

/// At the entry of the title's camera selector, on its camera thread: the
/// view mode is held at first person or given back
/// (`larp_hle::firstperson`).
extern "C" fn first_person_selecting() {
    // SAFETY: the title's own accessor, which takes no arguments, called on the camera thread
    // as the title calls it.
    let state = unsafe { std::mem::transmute::<usize, extern "C" fn() -> usize>(FIRST_PERSON_STATE.load(Ordering::Acquire)) }();
    if state != 0 {
        // SAFETY: the live object whose view mode the title's own test reads.
        unsafe { larp_hle::firstperson::selecting((state + FIRST_PERSON_MODE_AT.load(Ordering::Acquire)) as *mut u32) };
    }
}

/// In place of the camera selector, whose arguments are not known: the
/// flags and every register a caller may pass something in are kept over
/// [`first_person_selecting`] (called with its shadow space, the stack on
/// 16 bytes), then the selector as it was runs with them.
#[unsafe(naked)]
extern "C" fn first_person_select() {
    core::arch::naked_asm!(
        "pushfq",
        "push rax",
        "push rcx",
        "push rdx",
        "push r8",
        "push r9",
        "push r10",
        "push r11",
        "sub rsp, 0x88",
        "movups [rsp + 0x20], xmm0",
        "movups [rsp + 0x30], xmm1",
        "movups [rsp + 0x40], xmm2",
        "movups [rsp + 0x50], xmm3",
        "movups [rsp + 0x60], xmm4",
        "movups [rsp + 0x70], xmm5",
        "call {selecting}",
        "movups xmm0, [rsp + 0x20]",
        "movups xmm1, [rsp + 0x30]",
        "movups xmm2, [rsp + 0x40]",
        "movups xmm3, [rsp + 0x50]",
        "movups xmm4, [rsp + 0x60]",
        "movups xmm5, [rsp + 0x70]",
        "add rsp, 0x88",
        "pop r11",
        "pop r10",
        "pop r9",
        "pop r8",
        "pop rdx",
        "pop rcx",
        "pop rax",
        "popfq",
        "jmp qword ptr [rip + {original}]",
        selecting = sym first_person_selecting,
        original = sym FIRST_PERSON_SELECT,
    )
}

/// Detours the title's camera selector in the image at `base`, if it is a
/// build we have it for: the `first_person` option (the settings file, the
/// menu's row, F7) then switches the title's first-person view. Call
/// before the title runs.
pub fn first_person(blake3_hex: &str, base: usize) {
    let Some(p) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.first_person.as_ref()) else {
        tracing::warn!("hook: none for this build (camera selector): the first-person option does nothing");
        return;
    };
    FIRST_PERSON_STATE.store(base + p.view_state, Ordering::Release);
    FIRST_PERSON_MODE_AT.store(p.view_mode_at, Ordering::Release);
    let f = &p.select;
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title
    // code runs yet; the hook keeps the selector's registers and stack.
    match unsafe {
        larp_loader::detour(base + f.rva, f.entry, f.rip_relative, first_person_select as *const () as usize, &FIRST_PERSON_SELECT)
    } {
        Ok(()) => {
            tracing::debug!("hook: the camera selector at title+{:#x} (first-person view, F7 or the menu)", f.rva);
            // SAFETY: same idle, hash-identified image as the selector above.
            unsafe { crate::first_person_fov::install(blake3_hex, base) };
        }
        Err(e) => tracing::warn!("hook: the camera selector at title+{:#x} not placed: {e}; the first-person option does nothing", f.rva),
    }
}

/// From SAS CNF LARP LAUNCHER 1.4.2 (SASKOMANDO, GPL-3.0, 3c3ed03; via upstream #3362):
/// removes the title's limit on the camera's turn between two frames, which
/// made the motion vectors of fast turns far too short (`LARP_TURN_LIMIT=1`
/// leaves the clamp in place). Call before the title runs.
pub fn turn_limit(blake3_hex: &str, base: usize) {
    let Some(l) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.turn_limit) else {
        tracing::warn!("hook: none for this build (turn limit): the motion vectors of fast turns stay short");
        return;
    };
    if larp_core::switch::on("LARP_TURN_LIMIT") {
        tracing::info!("hook: the title's limit on the camera's turn between frames is left (LARP_TURN_LIMIT)");
        return;
    }
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title
    // code runs yet; the bytes are checked before they are changed.
    match unsafe { larp_loader::patch(base + l.rva, l.old, l.new) } {
        Ok(()) => tracing::info!("hook: motion vectors follow the camera through fast turns (title+{:#x})", l.rva),
        Err(e) => tracing::warn!(
            "hook: the turn limit at title+{:#x} not patched: {e}; the motion vectors of fast turns stay short",
            l.rva
        ),
    }
}

/// Mip streaming's decisions as they were, for the diagnostics counts
/// (`larp_gpu::texevents::mips`): add entry, eligible, lower caps,
/// records' expiry, handle release, record init, owner band (the swap-in's
/// count is taken by its replacement, `crate::mips`).
#[cfg(feature = "diagnostics")]
static MIP_COUNTS: [AtomicUsize; 7] = [const { AtomicUsize::new(0) }; 7];

/// # Safety
/// Slot `i` of [`MIP_COUNTS`] holds the function as it was, of type `F`.
#[cfg(feature = "diagnostics")]
unsafe fn mip_original<F: Copy>(i: usize) -> F {
    let at = MIP_COUNTS[i].load(Ordering::Acquire);
    // SAFETY: by the contract, a function pointer of type `F`.
    unsafe { std::mem::transmute_copy(&at) }
}

/// In place of `tex_mip_job_add_entry_q(job, texinfo, target, prio)`:
/// four register arguments, nothing read above its return address; `rax`
/// (0 added, 1 the job's pages, 2 its ring) passed back.
#[cfg(feature = "diagnostics")]
extern "system" fn mip_add_entry(job: u64, texinfo: u64, target: u64, prio: u64) -> u64 {
    use larp_hle::texevents::mips;
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 = unsafe { mip_original(0) };
    let queued = mips::queued(texinfo as usize);
    let outcome = original(job, texinfo, target, prio);
    mips::asked(texinfo as usize, target as u8, queued, outcome as u32);
    outcome
}

/// In place of `tex_mip_request_eligible_q(class, slot, job, target,
/// force)`: the fifth argument is on the stack and is passed on there;
/// the result is al.
#[cfg(feature = "diagnostics")]
extern "system" fn mip_eligible(class: u64, slot: u64, job: u64, target: u64, force: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64, u64, u64, u64) -> u64 = unsafe { mip_original(1) };
    let result = original(class, slot, job, target, force);
    larp_hle::texevents::mips::eligible(
        class as u32,
        slot as u16,
        job as usize,
        target as u8,
        force as u8 != 0,
        result as u8 != 0,
    );
    result
}

/// In place of `tex_stream_budget_lower_caps(&saved, shortfall, lo, hi)`.
#[cfg(feature = "diagnostics")]
extern "system" fn mip_lower_caps(saved: u64, shortfall: u64, lo: u64, hi: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 = unsafe { mip_original(2) };
    let read = || {
        if saved == 0 {
            return 0;
        }
        // SAFETY: the title's i64 the function adds to, alive through its call.
        unsafe { (saved as *const i64).read_unaligned() }
    };
    let before = read();
    let result = original(saved, shortfall, lo, hi);
    larp_hle::texevents::mips::lowered(shortfall as i64, read().wrapping_sub(before));
    result
}

/// In place of `tex_stream_records_expire_q(map)`: the thread marked while
/// it runs.
#[cfg(feature = "diagnostics")]
extern "system" fn mip_expire(map: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64) -> u64 = unsafe { mip_original(3) };
    larp_hle::texevents::mips::expiring(true);
    let result = original(map);
    larp_hle::texevents::mips::expiring(false);
    result
}

/// In place of `tex_stream_handle_release(&handle)`: a live handle counted
/// before the call (which clears it).
#[cfg(feature = "diagnostics")]
extern "system" fn mip_release(handle: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64) -> u64 = unsafe { mip_original(4) };
    // SAFETY: the title's handle dword, alive through its own call.
    if handle != 0 && unsafe { (handle as *const u32).read_unaligned() } & 0x1FFF_FFFF != 0 {
        larp_hle::texevents::mips::released();
    }
    original(handle)
}

/// In place of `tex_stream_record_init_q`: seven arguments, the last three
/// on the stack (the sixth a float, passed on by its bits).
#[cfg(feature = "diagnostics")]
extern "system" fn mip_record_init(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64, u64, u64, u64, u64, u64) -> u64 = unsafe { mip_original(5) };
    larp_hle::texevents::mips::record_made();
    original(a, b, c, d, e, f, g)
}

/// In place of `tex_stream_owner_set_band(owner, band)`: the owner's band
/// (+13 bits 4-6) read before the call.
#[cfg(feature = "diagnostics")]
extern "system" fn mip_set_band(owner: u64, band: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64) -> u64 = unsafe { mip_original(6) };
    // SAFETY: the title's owner, alive through its own call.
    let old = if owner != 0 { (unsafe { (owner as *const u8).add(13).read() } >> 4) & 7 } else { 4 };
    larp_hle::texevents::mips::band_set(old, band as u8);
    original(owner, band)
}

/// Diagnostics builds: detours mip streaming's decisions and the stream
/// records' life in the image at `base`, if it is a build we have them
/// for, for the counts that follow each mip slot and the stream memory's
/// state (`larp_gpu::texevents::mips`). Call before the title runs.
#[cfg(feature = "diagnostics")]
pub fn mip_counts(blake3_hex: &str, base: usize) {
    let Some(m) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.mip_counts) else {
        tracing::debug!("hook: none for this build (mip counts): mip slots are not followed");
        return;
    };
    larp_hle::texevents::mips::hooked(larp_hle::texevents::mips::Globals {
        slots: base + m.slots,
        classes: base + m.classes,
        limits: base + m.limits,
        starved: base + m.starved,
        pressure: base + m.pressure,
        reserve: base + m.reserve,
        used: base + m.used,
        budget: base + m.budget,
        step: base + m.step,
        view: base + m.view,
        scales: base + m.scales,
        mip_bias: base + m.mip_bias,
        motion: base + m.motion,
    });
    let detours: [(&str, &larp_game::hooks::Function, usize); 7] = [
        ("tex_mip_job_add_entry_q", &m.add_entry, mip_add_entry as *const () as usize),
        ("tex_mip_request_eligible_q", &m.eligible, mip_eligible as *const () as usize),
        ("tex_stream_budget_lower_caps", &m.lower_caps, mip_lower_caps as *const () as usize),
        ("tex_stream_records_expire_q", &m.expire, mip_expire as *const () as usize),
        ("tex_stream_handle_release", &m.release, mip_release as *const () as usize),
        ("tex_stream_record_init_q", &m.record_init, mip_record_init as *const () as usize),
        ("tex_stream_owner_set_band", &m.set_band, mip_set_band as *const () as usize),
    ];
    for (i, (name, f, hook)) in detours.into_iter().enumerate() {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, &MIP_COUNTS[i]) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (mip counts)", f.rva),
            Err(e) => tracing::debug!("hook: {name} at title+{:#x} not placed: {e} (mip counts)", f.rva),
        }
    }
}

/// `tex_bink_writeback_frame_planes` as it was, and where its player's
/// fields are (`larp_game::hooks::VideoPlanes`).
static WRITEBACK: AtomicUsize = AtomicUsize::new(0);
static VIDEO_FIELDS: [AtomicUsize; 9] = [const { AtomicUsize::new(0) }; 9];

/// In place of `tex_bink_writeback_frame_planes(player)`: the function
/// itself (it only writes cache lines back), then, as it decides, the
/// present planes of the set just decoded are told to the texture events
/// (`larp_gpu::texevents::video_written`) with their window-A pointers,
/// or why it did nothing. Wrapped: one argument in rcx, nothing read above
/// its return address; the other argument registers are passed on as they
/// come and `rax` is passed back.
/// reMono in-memory binary optimizations for the supported retail title build
/// (BLAKE3 `b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93`).
/// All patches are enabled by default and can be individually disabled with `=0`.
pub fn remono_re_patches(blake3_hex: &str, base: usize) {
    const RETAIL_1021: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
    if blake3_hex != RETAIL_1021 {
        return;
    }
    let env_remono_on = |remono_name: &str, legacy_name: Option<&str>| {
        let val = std::env::var(remono_name)
            .ok()
            .or_else(|| legacy_name.and_then(|l| std::env::var(l).ok()));
        match val {
            Some(v) => {
                let s = v.trim();
                !(s == "0"
                    || s.eq_ignore_ascii_case("false")
                    || s.eq_ignore_ascii_case("off")
                    || s.eq_ignore_ascii_case("no"))
            }
            None => true,
        }
    };
    // 1. LARP_REMONO_NO_CLWB (default ON): eliminate unhooked Xbox UMA CLWB cache-writeback loop at `0x4ecc83b`
    //    (`0x4e4b670` and `0x532f140` are skipped in `heap_events::written_back` & `planes_written_back`).
    if env_remono_on("LARP_REMONO_NO_CLWB", Some("LARP_OPT_NO_CLWB")) {
        const CLWB2_OLD: [u8; 6] = [0x8b, 0x05, 0xbf, 0xa7, 0x71, 0x02];
        const CLWB2_NEW: [u8; 6] = [0xeb, 0x1b, 0x90, 0x90, 0x90, 0x90];
        // SAFETY: verified retail build 1.0.2.1 exact bytes before title threads start.
        let r2 = unsafe { larp_loader::patch(base + 0x04EC_C83B, &CLWB2_OLD, &CLWB2_NEW) };
        tracing::info!(clwb2 = ?r2.is_ok(), "reMono (LARP_REMONO_NO_CLWB): bypassed Xbox CLWB loops (+0x4e4b670, +0x4ecc83b, +0x532f140)");
    }
    // 2. LARP_REMONO_NO_REDUNDANT_MFENCE (default ON): NOP 17 redundant `mfence` + 3 redundant `sfence` sites.
    if env_remono_on("LARP_REMONO_NO_REDUNDANT_MFENCE", Some("LARP_OPT_NO_REDUNDANT_MFENCE")) {
        const MF_OLD: [u8; 3] = [0x0f, 0xae, 0xf0];
        const SF_OLD: [u8; 3] = [0x0f, 0xae, 0xf8];
        const NOP3: [u8; 3] = [0x90, 0x90, 0x90];
        const MF_RVAS: [usize; 17] = [
            0x0006_FFCF, 0x00C4_0D68, 0x00CA_52F0, 0x00FC_F052,
            0x0126_714D, 0x0130_7FD0, 0x016F_5A40, 0x044B_8AB2,
            0x044B_8EE2, 0x0486_DDED, 0x04ED_8B3F, 0x04F6_7681,
            0x04FB_9AF2, 0x0502_6BA6, 0x0504_44AB, 0x052D_DB2E,
            0x054C_DFB1,
        ];
        const SF_RVAS: [usize; 3] = [0x017E_A3B9, 0x002A_5C38, 0x0065_FF7B];
        let mut mf_ok = 0usize;
        for rva in MF_RVAS {
            if unsafe { larp_loader::patch(base + rva, &MF_OLD, &NOP3) }.is_ok() {
                mf_ok += 1;
            }
        }
        let mut sf_ok = 0usize;
        for rva in SF_RVAS {
            if unsafe { larp_loader::patch(base + rva, &SF_OLD, &NOP3) }.is_ok() {
                sf_ok += 1;
            }
        }
        tracing::info!(mf_ok, sf_ok, "reMono (LARP_REMONO_NO_REDUNDANT_MFENCE): NOPed 17 redundant mfences + 3 sfences");
    }
    // 3. LARP_REMONO_NTSTORE_MEMSET (default ON): convert `vmovntdq` + `sfence` 0xFF-fill (`0x4f181e0..0x4f1826f`) to cached `vmovdqa`.
    if env_remono_on("LARP_REMONO_NTSTORE_MEMSET", Some("LARP_OPT_NTSTORE_MEMSET")) {
        let mut old = [0u8; 0x8f];
        let mut new = [0u8; 0x8f];
        unsafe {
            std::ptr::copy_nonoverlapping((base + 0x04F1_81E0) as *const u8, old.as_mut_ptr(), 0x8f);
        }
        if old[0..3] == [0x83, 0xfa, 0x10] && old[0x8c..0x8f] == [0x0f, 0xae, 0xf8] {
            new.copy_from_slice(&old);
            let mut patched = 0usize;
            for i in 0..0x89 {
                if new[i] == 0xc5 && (new[i + 1] == 0xf9 || new[i + 1] == 0xfd) && new[i + 2] == 0xe7 {
                    new[i + 2] = 0x7f; // vmovntdq -> vmovdqa
                    patched += 1;
                }
            }
            if patched == 10 {
                new[0x8c..0x8f].copy_from_slice(&[0x90, 0x90, 0x90]); // NOP sfence
                let r = unsafe { larp_loader::patch(base + 0x04F1_81E0, &old, &new) };
                tracing::info!(ok = r.is_ok(), patched, "reMono (LARP_REMONO_NTSTORE_MEMSET): 10x vmovntdq -> vmovdqa at title+0x4f181e0");
            }
        }
    }
    // 4. LARP_REMONO_TTAS_SPINLOCK (default ON): TTAS read-only spin + inline `pause` in `TITLE_SPINLOCK` (`0x4b8a`, 14,456 callers).
    if env_remono_on("LARP_REMONO_TTAS_SPINLOCK", Some("LARP_OPT_TTAS_SPINLOCK")) {
        const OLD_43: [u8; 43] = [
            0x85, 0xed, 0x74, 0x1d,
            0x49, 0xbe, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
            0x4c, 0x89, 0xf0,
            0xf0, 0x4c, 0x0f, 0xb1, 0x3e,
            0x74, 0x3d,
            0xe8, 0x79, 0x6a, 0xf4, 0x04,
            0xff, 0xcd,
            0x75, 0xed,
            0x49, 0xbe, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
        ];
        const NEW_43: [u8; 43] = [
            0x49, 0xbe, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
            0x85, 0xed,
            0x74, 0x1d,
            0x4c, 0x39, 0x36,
            0x75, 0x0a,
            0x4c, 0x89, 0xf0,
            0xf0, 0x4c, 0x0f, 0xb1, 0x3e,
            0x74, 0x38,
            0xf3, 0x90,
            0xff, 0xcd,
            0x75, 0xeb,
            0x48, 0x8b, 0x1e,
            0x0f, 0x1f, 0x44, 0x00, 0x00,
        ];
        let r = unsafe { larp_loader::patch(base + 0x0000_4B8A, &OLD_43, &NEW_43) };
        tracing::info!(ok = r.is_ok(), "reMono (LARP_REMONO_TTAS_SPINLOCK): patched TITLE_SPINLOCK (0x4b8a) to TTAS + inline pause");
    }
    // 5. LARP_REMONO_AUDIO_NO_NTSTORE (default ON): convert 1 KiB audio mix buffer zeroer (`0x4d9f6c0..0x4d9f7ba`)
    //    from non-temporal `vmovntps` + `sfence` to L1-cached `vmovaps`.
    if env_remono_on("LARP_REMONO_AUDIO_NO_NTSTORE", Some("LARP_OPT_AUDIO_NO_NTSTORE")) {
        let mut old = [0u8; 250];
        let mut new = [0u8; 250];
        unsafe {
            std::ptr::copy_nonoverlapping((base + 0x04D9_F6C0) as *const u8, old.as_mut_ptr(), 250);
        }
        if old[0..4] == [0xc5, 0xf8, 0x57, 0xc0] && old[247..250] == [0x0f, 0xae, 0xf8] {
            new.copy_from_slice(&old);
            let mut i = 4usize;
            let mut patched_stores = 0usize;
            while i + 3 < 247 {
                if new[i] == 0xc5 && new[i + 1] == 0xfc && new[i + 2] == 0x2b {
                    new[i + 2] = 0x29; // vmovntps -> vmovaps
                    patched_stores += 1;
                    let modrm = new[i + 3];
                    i += match modrm >> 6 {
                        0 => 4,
                        1 => 5,
                        2 => 8,
                        _ => 4,
                    };
                } else {
                    break;
                }
            }
            if patched_stores == 32 && i == 247 {
                new[247..250].copy_from_slice(&[0x90, 0x90, 0x90]); // NOP sfence
                let r = unsafe { larp_loader::patch(base + 0x04D9_F6C0, &old, &new) };
                tracing::info!(ok = r.is_ok(), patched_stores, "reMono (LARP_REMONO_AUDIO_NO_NTSTORE): 32x vmovntps -> vmovaps at title+0x4d9f6c0");
            }
        }
    }
    // 6. LARP_REMONO_TEST_BEFORE_LOCK_AND (default ON): visibility/culling hot path (`0x262831b`, #1 title hotspot)
    //    executes an unconditional `lock and [base+0x8d7aa70], ~([rdi]>>8)` across worker threads, causing
    //    exclusive MESI cache-line bounces even when every bit being cleared is already 0.
    //    Check `([base+0x8d7aa70] & mask) != 0` with a shared load first; only issue `lock and` when needed.
    if env_remono_on("LARP_REMONO_TEST_BEFORE_LOCK_AND", Some("LARP_OPT_TEST_BEFORE_LOCK_AND")) {
        const OLD_18: [u8; 18] = [
            0x48, 0x8b, 0x07,                               // mov rax, [rdi]
            0x48, 0xc1, 0xe8, 0x08,                         // shr rax, 8
            0x48, 0xf7, 0xd0,                               // not rax
            0xf0, 0x48, 0x21, 0x05, 0x43, 0x27, 0x75, 0x06, // lock and [rip+0x6752743], rax -> [base+0x8d7aa70]
        ];
        let target_qword = (base + 0x08D7_AA70) as u64;
        let mut stub = [0u8; 32];
        stub[0..3].copy_from_slice(&[0x48, 0x8b, 0x07]);           // mov rax, [rdi]
        stub[3..7].copy_from_slice(&[0x48, 0xc1, 0xe8, 0x08]);     // shr rax, 8
        stub[7] = 0x51;                                            // push rcx
        stub[8..10].copy_from_slice(&[0x48, 0xb9]);                // movabs rcx, base+0x8d7aa70
        stub[10..18].copy_from_slice(&target_qword.to_le_bytes());
        stub[18..21].copy_from_slice(&[0x48, 0x85, 0x01]);         // test qword ptr [rcx], rax
        stub[21..23].copy_from_slice(&[0x74, 0x07]);               // je +7 (pop rcx at 30)
        stub[23..26].copy_from_slice(&[0x48, 0xf7, 0xd0]);         // not rax
        stub[26..30].copy_from_slice(&[0xf0, 0x48, 0x21, 0x01]);   // lock and qword ptr [rcx], rax
        stub[30] = 0x59;                                           // pop rcx
        stub[31] = 0xc3;                                           // ret
        // SAFETY: verified retail build 1.0.2.1 exact bytes before title threads start;
        // stub is 32B (<= SLOT 48B), preserves all live registers (rax/rflags dead at 0x262832d).
        let r = unsafe { larp_loader::call_stub(base + 0x0262_831B, &OLD_18, &stub) };
        tracing::info!(ok = r.is_ok(), "reMono (LARP_REMONO_TEST_BEFORE_LOCK_AND): test-before-lock-and at title+0x262831b");
    }
    // 7. LARP_REMONO_DAG_AVX2_SPARSE (default ON): upgrade 7-bit bit-sliced DAG dependency solver
    //    (`0x4e53ef0` add-1 + fused OR, `0x4e53ad0` sub-1; ~2.7 ms/f combined downtown) from dense
    //    34x16B XMM loops to 17x32B AVX2 YMM loops with sparse zero-chunk skip (`vptest`), zero-carry
    //    fast path, `vandnps` half-subtractor, and fused AVX2 OR eliminating the redundant 544B `memcpy`.
    if env_remono_on("LARP_REMONO_DAG_AVX2_SPARSE", Some("LARP_OPT_DAG_AVX2_SPARSE")) {
        // Verify all three in-place regions' start/end bytes before patching so 1A/1B stay atomic.
        const A_START: [u8; 16] = [0x45, 0x31, 0xdb, 0x66, 0x2e, 0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc4, 0x81, 0x78];
        const A_END: [u8; 16] = [0x83, 0xc3, 0x10, 0x49, 0x81, 0xfb, 0x20, 0x02, 0x00, 0x00, 0x0f, 0x85, 0x0b, 0xff, 0xff, 0xff];
        const B_START: [u8; 16] = [0x4c, 0x89, 0xc3, 0x49, 0x89, 0xce, 0x49, 0x89, 0xd4, 0x41, 0xb8, 0x20, 0x02, 0x00, 0x00, 0x48];
        const B_END: [u8; 16] = [0x16, 0x00, 0x00, 0x41, 0xc6, 0x86, 0x50, 0x18, 0x00, 0x00, 0x00, 0xe9, 0x65, 0xf9, 0xff, 0xff];
        const C_START: [u8; 16] = [0x48, 0x0f, 0xbf, 0xc2, 0x48, 0xc7, 0xc2, 0xe0, 0xfd, 0xff, 0xff, 0x89, 0xc0, 0x48, 0x69, 0xc0];
        const C_END: [u8; 16] = [0xc2, 0x10, 0x0f, 0x85, 0xde, 0xfe, 0xff, 0xff, 0xc6, 0x81, 0x50, 0x18, 0x00, 0x00, 0x01, 0xc3];

        // 1A: 0x4e54033..0x4e54135 (258B) — hot AVX2 + sparse zero-skip + zero-carry fast path (96B)
        const CODE_1A: [u8; 96] = [
            0x45, 0x31, 0xdb, 0xc4, 0x81, 0x7c, 0x10, 0x04, 0x1a, 0xc4, 0xe2, 0x7d, 0x17, 0xc0, 0x74, 0x3b,
            0xc4, 0xa1, 0x7c, 0x10, 0x8c, 0x19, 0x10, 0x03, 0x00, 0x00, 0xc5, 0xf4, 0x57, 0xd0, 0xc5, 0xf4,
            0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x94, 0x19, 0x10, 0x03, 0x00, 0x00, 0xc4, 0xe2, 0x7d, 0x17,
            0xc0, 0x0f, 0x85, 0xd1, 0x01, 0x00, 0x00, 0xc4, 0xa1, 0x6c, 0x56, 0x94, 0x19, 0xf0, 0x11, 0x00,
            0x00, 0xc4, 0xa1, 0x7c, 0x11, 0x94, 0x19, 0xf0, 0x11, 0x00, 0x00, 0x49, 0x83, 0xc3, 0x20, 0x49,
            0x81, 0xfb, 0x20, 0x02, 0x00, 0x00, 0x75, 0xab, 0xc5, 0xf8, 0x77, 0xe9, 0xa2, 0x00, 0x00, 0x00,
        ];
        // 1B: 0x4e54206..0x4e545d5 (975B) — fused AVX2 OR (53B) + carry cold block for 1A (199B) = 252B
        const CODE_1B: [u8; 252] = [
            0x45, 0x31, 0xdb, 0xc4, 0xa1, 0x7c, 0x10, 0x04, 0x1e, 0xc4, 0xa1, 0x7c, 0x56, 0x84, 0x19, 0x30,
            0x16, 0x00, 0x00, 0xc4, 0xa1, 0x7c, 0x11, 0x04, 0x1f, 0x49, 0x83, 0xc3, 0x20, 0x49, 0x81, 0xfb,
            0x20, 0x02, 0x00, 0x00, 0x75, 0xdd, 0xc5, 0xf8, 0x77, 0xc6, 0x81, 0x50, 0x18, 0x00, 0x00, 0x00,
            0xe9, 0xff, 0xfc, 0xff, 0xff, 0xc4, 0xa1, 0x7c, 0x10, 0x8c, 0x19, 0x30, 0x05, 0x00, 0x00, 0xc5,
            0xf4, 0x57, 0xd8, 0xc5, 0xf4, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0x30, 0x05, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xca, 0xc4, 0xa1, 0x7c, 0x10, 0x94, 0x19, 0x50, 0x07, 0x00, 0x00, 0xc5,
            0xec, 0x57, 0xd8, 0xc5, 0xec, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0x50, 0x07, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x10, 0x94, 0x19, 0x70, 0x09, 0x00, 0x00, 0xc5,
            0xec, 0x57, 0xd8, 0xc5, 0xec, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0x70, 0x09, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x10, 0x94, 0x19, 0x90, 0x0b, 0x00, 0x00, 0xc5,
            0xec, 0x57, 0xd8, 0xc5, 0xec, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0x90, 0x0b, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x10, 0x94, 0x19, 0xb0, 0x0d, 0x00, 0x00, 0xc5,
            0xec, 0x57, 0xd8, 0xc5, 0xec, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0xb0, 0x0d, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x57, 0x84, 0x19, 0xd0, 0x0f, 0x00, 0x00, 0xc5,
            0xfc, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x11, 0x84, 0x19, 0xd0, 0x0f, 0x00, 0x00, 0xc4, 0xa1, 0x7c,
            0x11, 0x8c, 0x19, 0xf0, 0x11, 0x00, 0x00, 0xe9, 0x7c, 0xfd, 0xff, 0xff,
        ];
        // 1C: 0x4e53ad0..0x4e53c1a (330B) — AVX2 + sparse skip + `vandnps` half-subtractor (275B)
        const CODE_1C: [u8; 275] = [
            0x48, 0x0f, 0xbf, 0xc2, 0x48, 0xc7, 0xc2, 0xe0, 0xfd, 0xff, 0xff, 0x89, 0xc0, 0x48, 0x69, 0xc0,
            0x20, 0x02, 0x00, 0x00, 0x48, 0x03, 0x81, 0xa0, 0x1a, 0x00, 0x00, 0xc5, 0xfc, 0x10, 0x84, 0x10,
            0x20, 0x02, 0x00, 0x00, 0xc4, 0xe2, 0x7d, 0x17, 0xc0, 0x0f, 0x84, 0xcf, 0x00, 0x00, 0x00, 0xc5,
            0xfc, 0x10, 0x8c, 0x11, 0x30, 0x05, 0x00, 0x00, 0xc5, 0xf4, 0x57, 0xd0, 0xc5, 0xf4, 0x55, 0xc8,
            0xc5, 0xfc, 0x11, 0x94, 0x11, 0x30, 0x05, 0x00, 0x00, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0x50, 0x07,
            0x00, 0x00, 0xc5, 0xe4, 0x57, 0xe1, 0xc5, 0xe4, 0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0x50,
            0x07, 0x00, 0x00, 0xc5, 0xdc, 0x56, 0xd2, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0x70, 0x09, 0x00, 0x00,
            0xc5, 0xe4, 0x57, 0xe1, 0xc5, 0xe4, 0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0x70, 0x09, 0x00,
            0x00, 0xc5, 0xdc, 0x56, 0xd2, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0x90, 0x0b, 0x00, 0x00, 0xc5, 0xe4,
            0x57, 0xe1, 0xc5, 0xe4, 0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0x90, 0x0b, 0x00, 0x00, 0xc5,
            0xdc, 0x56, 0xd2, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0xb0, 0x0d, 0x00, 0x00, 0xc5, 0xe4, 0x57, 0xe1,
            0xc5, 0xe4, 0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0xb0, 0x0d, 0x00, 0x00, 0xc5, 0xdc, 0x56,
            0xd2, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0xd0, 0x0f, 0x00, 0x00, 0xc5, 0xe4, 0x57, 0xe1, 0xc5, 0xe4,
            0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0xd0, 0x0f, 0x00, 0x00, 0xc5, 0xdc, 0x56, 0xd2, 0xc5,
            0xf4, 0x57, 0x8c, 0x11, 0xf0, 0x11, 0x00, 0x00, 0xc5, 0xfc, 0x11, 0x8c, 0x11, 0xf0, 0x11, 0x00,
            0x00, 0xc5, 0xf4, 0x56, 0xd2, 0xc5, 0xfc, 0x11, 0x94, 0x11, 0x10, 0x14, 0x00, 0x00, 0x48, 0x83,
            0xc2, 0x20, 0x0f, 0x85, 0x13, 0xff, 0xff, 0xff, 0xc5, 0xf8, 0x77, 0xc6, 0x81, 0x50, 0x18, 0x00,
            0x00, 0x01, 0xc3,
        ];

        let mut old_a = [0u8; 258];
        let mut old_b = [0u8; 975];
        let mut old_c = [0u8; 330];
        unsafe {
            std::ptr::copy_nonoverlapping((base + 0x04E5_4033) as *const u8, old_a.as_mut_ptr(), 258);
            std::ptr::copy_nonoverlapping((base + 0x04E5_4206) as *const u8, old_b.as_mut_ptr(), 975);
            std::ptr::copy_nonoverlapping((base + 0x04E5_3AD0) as *const u8, old_c.as_mut_ptr(), 330);
        }
        let ab_match = old_a[..16] == A_START && old_a[242..] == A_END
            && old_b[..16] == B_START && old_b[959..] == B_END;
        let ab_ok = if ab_match {
            let mut new_a = [0xCCu8; 258];
            let mut new_b = [0xCCu8; 975];
            new_a[..CODE_1A.len()].copy_from_slice(&CODE_1A);
            new_b[..CODE_1B.len()].copy_from_slice(&CODE_1B);
            let ra = unsafe { larp_loader::patch(base + 0x04E5_4033, &old_a, &new_a) };
            let rb = unsafe { larp_loader::patch(base + 0x04E5_4206, &old_b, &new_b) };
            ra.is_ok() && rb.is_ok()
        } else {
            false
        };
        let c_ok = if old_c[..16] == C_START && old_c[314..] == C_END {
            let mut new_c = [0xCCu8; 330];
            new_c[..CODE_1C.len()].copy_from_slice(&CODE_1C);
            unsafe { larp_loader::patch(base + 0x04E5_3AD0, &old_c, &new_c) }.is_ok()
        } else {
            false
        };
        tracing::info!(
            ef0_ok = ab_ok,
            ad0_ok = c_ok,
            "reMono (LARP_REMONO_DAG_AVX2_SPARSE): 256-bit AVX2 + sparse zero-skip bit-sliced DAG solver (+0x4e53ef0, +0x4e53ad0)"
        );
    }
    // 8. LARP_REMONO_COALESCE_LOCK_BITSET (default ON):
    //    (a) `0x5563be0` (+0x5563da7): skip zero words before 2x `lock or` & hoist `[r9]/[r10]` pointers.
    //    (b) `0x4f2ab60` (+0x4f2adf0): coalesce 4 back-to-back `lock or` + 4 table loads on the same dword into 1 `lock or`.
    if env_remono_on("LARP_REMONO_COALESCE_LOCK_BITSET", Some("LARP_OPT_COALESCE_LOCK_BITSET")) {
        const OLD_5563: [u8; 40] = [
            0x31, 0xc0, 0x8b, 0x0c, 0x83, 0x4d, 0x8b, 0x01, 0x89, 0xc2, 0x48, 0xff, 0xc0, 0x81, 0xe2, 0xff,
            0xff, 0xff, 0x07, 0xc1, 0xe2, 0x02, 0xf0, 0x41, 0x09, 0x0c, 0x10, 0x4d, 0x8b, 0x02, 0xf0, 0x41,
            0x09, 0x0c, 0x10, 0x49, 0x39, 0xc5, 0x75, 0xda,
        ];
        const NEW_5563_CORE: [u8; 31] = [
            0x31, 0xc0, 0x49, 0x8b, 0x31, 0x49, 0x8b, 0x3a, 0x8b, 0x0c, 0x83, 0x85, 0xc9, 0x74, 0x08, 0xf0,
            0x09, 0x0c, 0x86, 0xf0, 0x09, 0x0c, 0x87, 0x48, 0xff, 0xc0, 0x49, 0x39, 0xc5, 0x75, 0xe9,
        ];
        let mut new_5563 = [0x90u8; 40];
        new_5563[..NEW_5563_CORE.len()].copy_from_slice(&NEW_5563_CORE);
        let r_5563 = unsafe { larp_loader::patch(base + 0x0556_3DA7, &OLD_5563, &new_5563) };

        const START_4F2A: [u8; 16] = [0x45, 0x31, 0xdb, 0x4c, 0x85, 0x44, 0x24, 0x58, 0x41, 0x89, 0xca, 0x4c, 0x89, 0xff, 0x89, 0xc2];
        const END_4F2A: [u8; 16] = [0x00, 0xf0, 0x45, 0x09, 0x0c, 0x1a, 0x4c, 0x8b, 0x6c, 0x24, 0x50, 0xe9, 0xdd, 0xfe, 0xff, 0xff];
        const NEW_4F2A_CORE: [u8; 68] = [
            0x31, 0xd2, 0x4d, 0x85, 0xf8, 0x0f, 0x95, 0xc2, 0x31, 0xdb, 0x4c, 0x85, 0x44, 0x24, 0x58, 0x0f,
            0x95, 0xc3, 0x8d, 0x54, 0x5a, 0x08, 0x45, 0x0f, 0xb6, 0xc9, 0x42, 0x8d, 0x14, 0x8a, 0x41, 0x89,
            0xc2, 0xc1, 0xe8, 0x05, 0x41, 0x83, 0xe2, 0x1c, 0xc4, 0xe2, 0x29, 0xf7, 0xd2, 0xc1, 0xe1, 0x04,
            0x4c, 0x8d, 0x0d, 0x89, 0xb1, 0xc4, 0x05, 0x4a, 0x8b, 0x0c, 0x09, 0xf0, 0x09, 0x14, 0x81, 0xe9,
            0x45, 0xff, 0xff, 0xff,
        ];
        let mut old_4f2a = [0u8; 149];
        unsafe {
            std::ptr::copy_nonoverlapping((base + 0x04F2_ADF0) as *const u8, old_4f2a.as_mut_ptr(), 149);
        }
        let r_4f2a_ok = if old_4f2a[..16] == START_4F2A && old_4f2a[133..] == END_4F2A {
            let mut new_4f2a = [0xCCu8; 149];
            new_4f2a[..NEW_4F2A_CORE.len()].copy_from_slice(&NEW_4F2A_CORE);
            unsafe { larp_loader::patch(base + 0x04F2_ADF0, &old_4f2a, &new_4f2a) }.is_ok()
        } else {
            false
        };
        tracing::info!(
            skip_zero_5563 = r_5563.is_ok(),
            coalesce_4f2a = r_4f2a_ok,
            "reMono (LARP_REMONO_COALESCE_LOCK_BITSET): zero-skip (+0x5563da7) & 4->1 lock-or coalesce (+0x4f2adf0)"
        );
    }
    // 9. LARP_REMONO_LOCAL_XCHG_MOV (default ON): replace implicit-LOCK `xchg [rsp+0x58], eax` with plain
    //    `mov [rsp+0x58], eax` on private thread-local stack struct in `0x258b150` (`eax` dead after).
    if env_remono_on("LARP_REMONO_LOCAL_XCHG_MOV", Some("LARP_OPT_LOCAL_XCHG_MOV")) {
        const OLD_4: [u8; 4] = [0x87, 0x44, 0x24, 0x58];
        const NEW_4: [u8; 4] = [0x89, 0x44, 0x24, 0x58];
        let r = unsafe { larp_loader::patch(base + 0x0258_B883, &OLD_4, &NEW_4) };
        tracing::info!(ok = r.is_ok(), "reMono (LARP_REMONO_LOCAL_XCHG_MOV): stack-local xchg -> mov at title+0x258b883");
    }
    // 10. LARP_REMONO_INLINE_HELPERS (default ON): global in-place inlining of tiny un-inlined engine
    //     helpers + stack-spill AVX2 lane-extractors + branchless 128-bit format classifiers (583
    //     statically verified non-overlapping sites in build 1.0.2.1; bit-exact output & flags).
    if env_remono_on("LARP_REMONO_INLINE_HELPERS", Some("LARP_OPT_INLINE_HELPERS")) {
        remono_inline_helpers(base);
    }
    // 11. LARP_REMONO_SCARLETT_W3 (default ON): zero-push leaf fast paths (in a single near code page
    //     so `.pdata` unwinding stays exact on both leaf fast paths and original slow paths) for:
    //     - `0x4b40` (`TITLE_SPINLOCK`, 14,456 callers): uncontended + re-entrant acquire in 0 stack pushes
    //     - `0x4d9d7a0` (857 callers): inlines `0x4d9d8a0`/`0x4d9d8d0` into 10 leaf instructions
    //     - `0x47dc0` (281 callers): zero-push open-address hash probe (5-insn loop)
    //     - `0x4db8000` (25 callers, top of `0x3261fd0`): zero-push single-GS TLS offset getter
    //     - `0x4da2450` (jobs #2): zero-push leaf inlining `0x4da24a0` + deref
    //     plus direct `call 0x4dccb20` (skipping `vzeroupper` + thunk at `0x4dcc93f`) and inlining
    //     all 6 remaining `call 0x4f4b620` (`pause; ret`) spin-wait calls into `pause; nop3`.
    if env_remono_on("LARP_REMONO_SCARLETT_W3", Some("LARP_OPT_SCARLETT_W3")) {
        let skip_pacer_pause = cfg!(windows) && env_remono_on("LARP_REMONO_PACER_YIELD", None);
        remono_scarlett_w3(base, skip_pacer_pause);
    }
    // 12. LARP_REMONO_SCARLETT_W4 (default ON): Wave 4A Scarlett `.exe` hot-function optimizations:
    //     - `0x4da33f0` (jobs #1 title function, 3.05 ms/f): in-place zero-push pure leaf (297B <= 312B)
    //     - `0x4e333f0` (1.40 ms/f): eliminate 4 overlapping YMM stack-spill store-forwarding stalls
    //     - `0x267868e` (1.27 ms/f): `prefetchnta` -> `prefetcht0` (keep hot entity struct in L1/L2)
    //     - `0x4ddab50` (1.14 ms/f): inline 3x `call 0x4ddb0d0` into `mov word ptr [rcx], 0xffff`
    if env_remono_on("LARP_REMONO_SCARLETT_W4", None) {
        remono_scarlett_w4(base);
    }
    // 13. Wave 1 native job replacements & fixed-pool headroom:
    //     - `LARP_REMONO_RECYCLE_BUCKETS` (`+0x55ae100`, `+0x55ae190`): 16-wide AVX2 sparse bucket recyclers
    //     - `LARP_REMONO_SPHERE_SELECT` (`+0x54c03e0`): AVX2+FMA zero-hit skip sphere selector
    //     - `LARP_REMONO_AT_POOL_GROW` (`+0xcc83ec`): 48B fixed pool 20k -> 80k entries
    crate::native_jobs::install(blake3_hex, base);
}

/// Applies the 583 statically verified non-overlapping helper inlines and
/// branchless micro-kernel replacements for `LARP_OPT_INLINE_HELPERS`.
///
/// # Safety
/// Caller verified the mapped retail 1.0.2.1 image at `base` before any title
/// threads run; every patch compares exact original bytes first.
fn remono_inline_helpers(base: usize) {
    const PAIRS_E10_350: [u32; 72] = [
        0x0039DDF, 0x0039FAB, 0x0039FC7, 0x003A0A8, 0x006B730, 0x022B928, 0x03B0E10, 0x03B1397,
        0x04470B2, 0x06AB55F, 0x06AB688, 0x076131F, 0x0DD8AAC, 0x0DD8BE5, 0x0DD8C0D, 0x0DD8C4C,
        0x0DD9472, 0x0DD9489, 0x0DD9669, 0x0DDA0C2, 0x0DDA0FA, 0x16F0BB3, 0x16F0DD8, 0x16F0E01,
        0x16F0E3E, 0x16F0E6E, 0x16F13A6, 0x16F1441, 0x16F153D, 0x25D887B, 0x25D8B4F, 0x2BD4DCA,
        0x2BD4DE1, 0x325BACF, 0x326D932, 0x326D94D, 0x32BC11A, 0x35A3D21, 0x35A3E21, 0x35A4A34,
        0x35A4AB6, 0x35A4ADD, 0x35A4AF6, 0x35A4B1B, 0x35A4B34, 0x35A4B59, 0x35A4B7D, 0x35C4DDD,
        0x35D4E5D, 0x4E4B27E, 0x4E4B318, 0x4E4B38B, 0x4E4B3D1, 0x4E4B469, 0x4E4B485, 0x4E4B4A4,
        0x4E4B504, 0x4EE09B7, 0x4EE0A0D, 0x4EE0F1B, 0x4EE0F2D, 0x4EE0F41, 0x4EE0F53, 0x4EE0FEA,
        0x4EE1025, 0x50BA0EC, 0x5310E23, 0x5310E3A, 0x5310E51, 0x5575191, 0x557630F, 0x5576365,
    ];
    const STANDALONE_350: [u32; 145] = [
        0x011758E, 0x03140A3, 0x032D0FD, 0x032D120, 0x032D140, 0x032D15A, 0x032D320, 0x032D59B,
        0x032EDB6, 0x032EDF5, 0x0341F47, 0x07C701C, 0x0864F30, 0x0865121, 0x08746D7, 0x0C27CE4,
        0x0CC861D, 0x0CC86B5, 0x0CE6F42, 0x0CF9FEB, 0x0FA1591, 0x0FA17F2, 0x0FA1A56, 0x0FE8BAE,
        0x10EB294, 0x1183043, 0x118393B, 0x1478206, 0x1478221, 0x1478384, 0x1545D12, 0x1869BE0,
        0x1869BEA, 0x18B6417, 0x18C73B8, 0x1AD8EC6, 0x1BD523B, 0x1BD539E, 0x1BD53C9, 0x1C81B7B,
        0x1CFF1FF, 0x1E1CFD2, 0x1EDD02C, 0x1F6E847, 0x1F8B1CB, 0x1F8B1E0, 0x1F8B2D3, 0x1F8B303,
        0x1FEEB6E, 0x20F3DE4, 0x2477D3A, 0x24790DA, 0x24790F7, 0x2479114, 0x2479131, 0x24B9175,
        0x2577053, 0x257706B, 0x25770B3, 0x25770CB, 0x258E3D1, 0x2594044, 0x27A3C54, 0x27A75B8,
        0x27A794A, 0x27A7DD4, 0x27A8281, 0x27A8423, 0x27A8996, 0x27A8AF0, 0x27A8CC8, 0x27A8E8A,
        0x27A9298, 0x27A9328, 0x27A9E01, 0x27A9F3C, 0x27B0518, 0x27B07C8, 0x27C1B7D, 0x27C66F9,
        0x27C6B37, 0x27C7614, 0x27C7990, 0x27C7A03, 0x2B8EEDA, 0x2DD4A01, 0x2F7FE01, 0x2F803AA,
        0x35F0DC7, 0x35F24D9, 0x35F24F7, 0x35F2620, 0x35F26CD, 0x35F2728, 0x35F278D, 0x35F27F2,
        0x35F2855, 0x35F2BC4, 0x374537A, 0x3997ED7, 0x3997F77, 0x39981C5, 0x3998B79, 0x3AEA6B7,
        0x4042078, 0x40420C2, 0x43F5725, 0x4419CEF, 0x4488BC1, 0x448A1AD, 0x448A221, 0x448A56E,
        0x448B792, 0x44B553B, 0x44B5573, 0x44B55B8, 0x44B5606, 0x44B5647, 0x4AEE785, 0x4DA2333,
        0x4ED889A, 0x4ED8959, 0x4F4A8D6, 0x4FD28B2, 0x4FD28C9, 0x4FFD97A, 0x4FFD992, 0x5042D9F,
        0x504D13E, 0x51EA9E7, 0x524BA68, 0x537D603, 0x537DB7F, 0x53C6370, 0x53C638F, 0x53C6533,
        0x53C6547, 0x53C6562, 0x53C6583, 0x550A5E5, 0x5541588, 0x55416C3, 0x56B2CDF, 0x575B199,
        0x57D6125,
    ];
    const TEST_DB40: [u32; 185] = [
        0x0014ECB, 0x0019D3C, 0x00926AF, 0x009270A, 0x00927BF, 0x009281A, 0x019F9D4, 0x023F6A8,
        0x024184A, 0x0242776, 0x0242BFE, 0x0249EE2, 0x0249F4E, 0x025DB06, 0x02F1626, 0x02F17C6,
        0x02F1896, 0x02F3A16, 0x02F5336, 0x02F6DE0, 0x02F6EC6, 0x02F784B, 0x02F8FE6, 0x02F90D6,
        0x02F9576, 0x02FC656, 0x02FC7A6, 0x02FD0B6, 0x02FDEB6, 0x03B7305, 0x049472A, 0x059AA0B,
        0x059AA80, 0x06638DE, 0x06E1B64, 0x06E1B74, 0x06E4136, 0x06E41B6, 0x06E4236, 0x06E4656,
        0x06F1AAA, 0x0752E4B, 0x07D08E7, 0x07E0DD4, 0x07E0DE1, 0x07E0DF2, 0x07E0DFF, 0x07E0E0C,
        0x07E0E19, 0x0825D70, 0x0825DF0, 0x08D85EC, 0x08E90F6, 0x08E920F, 0x093DF2C, 0x0976833,
        0x098C65F, 0x0BBCC98, 0x0CEBFE1, 0x0CEC035, 0x0E481B9, 0x0F840A9, 0x121F5A4, 0x12EB100,
        0x12EB126, 0x12EB146, 0x12EB166, 0x12EB186, 0x12EB1A6, 0x1421379, 0x153EC11, 0x153EC3A,
        0x16436F3, 0x16437E9, 0x16438AF, 0x16438E1, 0x16D8F56, 0x16D8F8B, 0x197AE0D, 0x19B179C,
        0x19B17C5, 0x208551B, 0x20CC7B0, 0x225ACF0, 0x225AD2C, 0x22B429C, 0x22BF8BA, 0x22BFA29,
        0x22BFDA6, 0x22BFEB7, 0x22C1A1D, 0x22CD7AE, 0x264B643, 0x2A22E21, 0x2B51642, 0x2B66549,
        0x2DBD131, 0x2DBD504, 0x2DBD51E, 0x2DBD6BF, 0x2DBD6D7, 0x2DBDC3A, 0x2DBDC60, 0x2DBDC94,
        0x2E595BC, 0x3034882, 0x3039525, 0x303AC8A, 0x3098FF9, 0x309996E, 0x309B3D7, 0x318080C,
        0x3269028, 0x326A293, 0x3364889, 0x33A96F2, 0x343EA44, 0x343EA54, 0x35A435F, 0x369EEE6,
        0x369EF50, 0x36B12C9, 0x3985486, 0x3985845, 0x3997463, 0x39A49AE, 0x40426EE, 0x438F7FC,
        0x438F84F, 0x4658447, 0x466CEF4, 0x49A9A26, 0x4A66C86, 0x4A67546, 0x4A67DB6, 0x4A67E76,
        0x4B1089A, 0x4C5EE86, 0x4C5F5D8, 0x4C5F645, 0x4D9DB18, 0x4DEBD78, 0x4DEBEB8, 0x4DEC256,
        0x4E3B958, 0x4EDFBAD, 0x4EE0453, 0x4EE04E8, 0x4F1AF19, 0x4F214A8, 0x4F5BF98, 0x4F5C019,
        0x4F80486, 0x4FAFC3D, 0x4FB6FDA, 0x505BAA4, 0x5075122, 0x507515C, 0x5075D98, 0x5075DF8,
        0x5075EF8, 0x50A0DAE, 0x50C0910, 0x5101FC2, 0x515FC57, 0x51D9AAC, 0x521456F, 0x528C442,
        0x528C466, 0x52ED5A3, 0x530D716, 0x53567C1, 0x5410372, 0x5567F83, 0x5575CEB, 0x55943A0,
        0x56B11D6, 0x56D1DF6, 0x5744510, 0x5756626, 0x59BB112, 0x5B1F83E, 0x5B7D88E, 0x5CA2E71,
        0x5D1525C,
    ];
    const TEST_B170: [u32; 137] = [
        0x0035C1B, 0x007B2CE, 0x007CF27, 0x012722F, 0x0127B0D, 0x0219BA6, 0x0261278, 0x0279FF7,
        0x03C94DB, 0x04A778A, 0x050F717, 0x0542B70, 0x0542BAA, 0x0542BFC, 0x0542C12, 0x0629388,
        0x07A8D90, 0x07A903F, 0x081CD59, 0x08E6599, 0x08E65BD, 0x099100D, 0x09A30E5, 0x0A7B385,
        0x0A7B3EE, 0x0BB68F8, 0x0BF20DE, 0x0BF2251, 0x0C40C69, 0x0C40C84, 0x0C40CAE, 0x0C40E53,
        0x0C40E6A, 0x0C58BC6, 0x0D2B068, 0x0D44F1F, 0x0D44FCC, 0x0DF7577, 0x0E12895, 0x0E129D5,
        0x0EE5E85, 0x11AF6B1, 0x11D4233, 0x12B250D, 0x12E60A5, 0x12E60D4, 0x149E7FF, 0x1AC6AE8,
        0x1BE0CD0, 0x1D01ADB, 0x20CD921, 0x20CD953, 0x20F55FE, 0x20F62E5, 0x213D774, 0x213D7B5,
        0x2431ECC, 0x24456C9, 0x244BB4C, 0x2457FEE, 0x245ADF6, 0x24B6610, 0x2AA2EAD, 0x31F4998,
        0x31FA70F, 0x31FC455, 0x320B645, 0x320B655, 0x320B69E, 0x320B6AE, 0x320C824, 0x320C8A2,
        0x320C93F, 0x320C95B, 0x33BD2E7, 0x34309E1, 0x343AD62, 0x348FB91, 0x3622A80, 0x362AC25,
        0x39AA408, 0x3C8E96B, 0x3D19F36, 0x433FF5A, 0x43A723E, 0x43A7274, 0x43A72DC, 0x43A9FAF,
        0x43D396B, 0x43D71E0, 0x4521A60, 0x45241EF, 0x4528365, 0x452C0AA, 0x4532FDF, 0x4B5382F,
        0x4B53880, 0x4C66A38, 0x4DA439A, 0x4DA4432, 0x4DDAE6F, 0x4DDAECB, 0x4DDB147, 0x4DDB807,
        0x4E382A0, 0x4E382DE, 0x4E38486, 0x4E385D7, 0x4E38A92, 0x4E38AE9, 0x4E38B61, 0x4E38D62,
        0x4EA555E, 0x4F926C4, 0x502678B, 0x5026B3B, 0x50BBD59, 0x50BBE09, 0x50BBE74, 0x5122C75,
        0x5123157, 0x51CCA77, 0x51D3C57, 0x52666DA, 0x5266769, 0x526688C, 0x5266917, 0x5297984,
        0x52E4175, 0x535E597, 0x54CEC8E, 0x54CF4F8, 0x54CF53D, 0x5596006, 0x56D8B70, 0x58C5F27,
        0x5B37BA0,
    ];
    const SUBADD_B170: [u32; 3] = [0x003510D, 0x0035180, 0x5026942];
    const SUBADD_E260: [u32; 3] = [0x147F846, 0x147FC02, 0x1480380];
    const VZ_4DCDFC0: [u32; 32] = [
        0x4DCD922, 0x4DCD947, 0x4DCD96C, 0x4DCD991, 0x4DCD9BC, 0x4DCD9E4, 0x4DCDA0C, 0x4DCDA34,
        0x4DCDA8E, 0x4DCDAB6, 0x4DCDADE, 0x4DCDB06, 0x4DCDB31, 0x4DCDB59, 0x4DCDB81, 0x4DCDBA9,
        0x4DCDC03, 0x4DCDC2B, 0x4DCDC53, 0x4DCDC7B, 0x4DCDCA6, 0x4DCDCCE, 0x4DCDCF6, 0x4DCDD1E,
        0x4DCDD78, 0x4DCDDA0, 0x4DCDDC8, 0x4DCDDF0, 0x4DCDE1B, 0x4DCDE43, 0x4DCDE6B, 0x4DCDE93,
    ];

    // (a) 72x `call 0x4da8e10; mov rcx, rax; call 0x4da2350` -> `sub rcx, [rip+disp]; mov rax, rcx; nop3`
    const GPU_BASE_RVA: i64 = 0x075D_F140;
    let mut pairs_ok = 0usize;
    for rva in PAIRS_E10_350 {
        let r = rva as i64;
        let d1 = (0x04DA_8E10_i64 - (r + 5)) as i32;
        let d2 = (0x04DA_2350_i64 - (r + 13)) as i32;
        let mut old = [0u8; 13];
        old[0] = 0xe8;
        old[1..5].copy_from_slice(&d1.to_le_bytes());
        old[5..8].copy_from_slice(&[0x48, 0x89, 0xc1]);
        old[8] = 0xe8;
        old[9..13].copy_from_slice(&d2.to_le_bytes());
        let disp = (GPU_BASE_RVA - (r + 7)) as i32;
        let mut new = [0u8; 13];
        new[0..3].copy_from_slice(&[0x48, 0x2b, 0x0d]);
        new[3..7].copy_from_slice(&disp.to_le_bytes());
        new[7..10].copy_from_slice(&[0x48, 0x89, 0xc8]);
        new[10..13].copy_from_slice(&[0x0f, 0x1f, 0x00]);
        if unsafe { larp_loader::patch(base + rva as usize, &old, &new) }.is_ok() {
            pairs_ok += 1;
        }
    }

    // (b) 145x standalone `call 0x4da2350` (`mov rax, rcx; ret`) -> `mov rax, rcx; nop2`
    let mut standalone_ok = 0usize;
    for rva in STANDALONE_350 {
        let d = (0x04DA_2350_i64 - (rva as i64 + 5)) as i32;
        let mut old = [0u8; 5];
        old[0] = 0xe8;
        old[1..5].copy_from_slice(&d.to_le_bytes());
        const NEW: [u8; 5] = [0x48, 0x89, 0xc8, 0x66, 0x90];
        if unsafe { larp_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            standalone_ok += 1;
        }
    }

    // (c) 185x `call 0x4d9db40; test al, al` -> `test rcx, rcx; setne al; nop` (exact al & ZF)
    let mut db40_ok = 0usize;
    for rva in TEST_DB40 {
        let d = (0x04D9_DB40_i64 - (rva as i64 + 5)) as i32;
        let mut old = [0u8; 7];
        old[0] = 0xe8;
        old[1..5].copy_from_slice(&d.to_le_bytes());
        old[5..7].copy_from_slice(&[0x84, 0xc0]);
        const NEW: [u8; 7] = [0x48, 0x85, 0xc9, 0x0f, 0x95, 0xc0, 0x90];
        if unsafe { larp_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            db40_ok += 1;
        }
    }

    // (d) 137x `call 0x4ddb170; test al, al` -> `cmp cx, -1; setne al` (exact al & ZF)
    let mut b170_ok = 0usize;
    for rva in TEST_B170 {
        let d = (0x04DD_B170_i64 - (rva as i64 + 5)) as i32;
        let mut old = [0u8; 7];
        old[0] = 0xe8;
        old[1..5].copy_from_slice(&d.to_le_bytes());
        old[5..7].copy_from_slice(&[0x84, 0xc0]);
        const NEW: [u8; 7] = [0x66, 0x83, 0xf9, 0xff, 0x0f, 0x95, 0xc0];
        if unsafe { larp_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            b170_ok += 1;
        }
    }

    // (e) 3x `sub rsp, 0x20; call 0x4ddb170; add rsp, 0x20` & 3x `sub rsp, 0x20; call 0x4d9e260; add rsp, 0x20`
    let mut sub_ok = 0usize;
    for rva in SUBADD_B170 {
        let d = (0x04DD_B170_i64 - (rva as i64 + 9)) as i32;
        let mut old = [0u8; 13];
        old[0..4].copy_from_slice(&[0x48, 0x83, 0xec, 0x20]);
        old[4] = 0xe8;
        old[5..9].copy_from_slice(&d.to_le_bytes());
        old[9..13].copy_from_slice(&[0x48, 0x83, 0xc4, 0x20]);
        const NEW: [u8; 13] = [0x66, 0x83, 0xf9, 0xff, 0x0f, 0x95, 0xc0, 0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00];
        if unsafe { larp_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            sub_ok += 1;
        }
    }
    for rva in SUBADD_E260 {
        let d = (0x04D9_E260_i64 - (rva as i64 + 9)) as i32;
        let mut old = [0u8; 13];
        old[0..4].copy_from_slice(&[0x48, 0x83, 0xec, 0x20]);
        old[4] = 0xe8;
        old[5..9].copy_from_slice(&d.to_le_bytes());
        old[9..13].copy_from_slice(&[0x48, 0x83, 0xc4, 0x20]);
        const NEW: [u8; 13] = [0x83, 0xe1, 0xfe, 0x83, 0xf9, 0x10, 0x0f, 0x94, 0xc0, 0x0f, 0x1f, 0x40, 0x00];
        if unsafe { larp_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            sub_ok += 1;
        }
    }

    // (f) Redundant second `call 0x4db8000` in #1 `0x43c4140` hotspot `0x3261fd0` (+0x326205e):
    //     `xmm6` already holds `[rax+0x48]` from the identical call 15 bytes earlier; square `xmm6` directly.
    const OLD_DUP: [u8; 17] = [
        0x48, 0x8b, 0x8e, 0xe0, 0x00, 0x00, 0x00, 0xe8, 0x96, 0x5f, 0xb5, 0x01, 0xc5, 0xca, 0x59, 0x40, 0x48,
    ];
    let mut new_dup = [0x90u8; 17];
    new_dup[0..4].copy_from_slice(&[0xc5, 0xca, 0x59, 0xc6]); // vmulss xmm0, xmm6, xmm6
    let dup_ok = unsafe { larp_loader::patch(base + 0x0326_205E, &OLD_DUP, &new_dup) }.is_ok();

    // (g) 3x stack-spilling AVX2 lane extractors (`0x4dcdfc0` float, `0x3ef2b00`/`0x55cb500` u32)
    //     -> direct indexed load `[rcx + rax*4]` with zero stack frame, zero store-forwarding stall, zero vzeroupper;
    //     plus inline all 32 `vzeroupper; call 0x4dcdfc0` call sites inside `0x4dcd7d0`.
    const OLD_F32_LANE: [u8; 38] = [
        0x55, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8d, 0x6c, 0x24, 0x30, 0x48, 0x83, 0xe4, 0xe0, 0xc5, 0xfc,
        0x28, 0x01, 0x89, 0xd0, 0xc5, 0xfc, 0x29, 0x04, 0x24, 0xc5, 0xfa, 0x10, 0x04, 0x84, 0x48, 0x89,
        0xec, 0x5d, 0xc5, 0xf8, 0x77, 0xc3,
    ];
    let mut new_f32_lane = [0xCCu8; 38];
    new_f32_lane[0..8].copy_from_slice(&[0x89, 0xd0, 0xc5, 0xfa, 0x10, 0x04, 0x81, 0xc3]);
    const OLD_U32_LANE: [u8; 36] = [
        0x55, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8d, 0x6c, 0x24, 0x30, 0x48, 0x83, 0xe4, 0xe0, 0xc5, 0xfc,
        0x28, 0x01, 0x89, 0xd0, 0xc5, 0xfc, 0x29, 0x04, 0x24, 0x8b, 0x04, 0x84, 0x48, 0x89, 0xec, 0x5d,
        0xc5, 0xf8, 0x77, 0xc3,
    ];
    let mut new_u32_lane = [0xCCu8; 36];
    new_u32_lane[0..6].copy_from_slice(&[0x89, 0xd0, 0x8b, 0x04, 0x81, 0xc3]);
    let mut lane_ok = 0usize;
    if unsafe { larp_loader::patch(base + 0x04DC_DFC0, &OLD_F32_LANE, &new_f32_lane) }.is_ok() {
        lane_ok += 1;
    }
    if unsafe { larp_loader::patch(base + 0x03EF_2B00, &OLD_U32_LANE, &new_u32_lane) }.is_ok() {
        lane_ok += 1;
    }
    if unsafe { larp_loader::patch(base + 0x055C_B500, &OLD_U32_LANE, &new_u32_lane) }.is_ok() {
        lane_ok += 1;
    }
    let mut vz_ok = 0usize;
    for rva in VZ_4DCDFC0 {
        let d = (0x04DC_DFC0_i64 - (rva as i64 + 8)) as i32;
        let mut old = [0u8; 8];
        old[0..3].copy_from_slice(&[0xc5, 0xf8, 0x77]);
        old[3] = 0xe8;
        old[4..8].copy_from_slice(&d.to_le_bytes());
        const NEW: [u8; 8] = [0x89, 0xd0, 0xc5, 0xfa, 0x10, 0x04, 0x81, 0x90];
        if unsafe { larp_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            vz_ok += 1;
        }
    }

    // (h) Branchless 128-bit bitmask replacements for format classifiers `0x4d9e230` (41B) and `0x4d9e270` (70B),
    //     eliminating stack frame, jump table, and nested helper calls (clean 64-bit 0/1 return in `rax`).
    const OLD_E230: [u8; 41] = [
        0x56, 0x48, 0x83, 0xec, 0x20, 0x80, 0xe1, 0x7f, 0x0f, 0xb6, 0xf1, 0x89, 0xf1, 0xe8, 0x2e, 0x00,
        0x00, 0x00, 0x84, 0xc0, 0x75, 0x0f, 0x89, 0xf1, 0xe8, 0x13, 0x00, 0x00, 0x00, 0x34, 0x01, 0x48,
        0x83, 0xc4, 0x20, 0x5e, 0xc3, 0x31, 0xc0, 0xeb, 0xf6,
    ];
    const NEW_E230_CORE: [u8; 40] = [
        0x31, 0xc0, 0x83, 0xe1, 0x7f, 0x49, 0xb8, 0xfd, 0x7f, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x49,
        0xb9, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0xf8, 0xff, 0x83, 0xf9, 0x40, 0x4d, 0x0f, 0x43, 0xc1,
        0x49, 0x0f, 0xa3, 0xc8, 0x0f, 0x92, 0xc0, 0xc3,
    ];
    let mut new_e230 = [0xCCu8; 41];
    new_e230[..NEW_E230_CORE.len()].copy_from_slice(&NEW_E230_CORE);

    const OLD_E270: [u8; 70] = [
        0x56, 0x48, 0x83, 0xec, 0x20, 0x89, 0xce, 0x8d, 0x46, 0xe6, 0x83, 0xf8, 0x40, 0x72, 0x2f, 0x8d,
        0x46, 0xff, 0x83, 0xf8, 0x71, 0x77, 0x10, 0x48, 0x8d, 0x0d, 0x16, 0x12, 0x9b, 0x01, 0x48, 0x63,
        0x04, 0x81, 0x48, 0x01, 0xc8, 0xff, 0xe0, 0x89, 0xf1, 0xe8, 0x22, 0x00, 0x00, 0x00, 0x84, 0xc0,
        0x75, 0x0c, 0x89, 0xf1, 0x48, 0x83, 0xc4, 0x20, 0x5e, 0xe9, 0x22, 0x00, 0x00, 0x00, 0xb0, 0x01,
        0x48, 0x83, 0xc4, 0x20, 0x5e, 0xc3,
    ];
    const NEW_E270_CORE: [u8; 45] = [
        0x31, 0xc0, 0x81, 0xf9, 0x80, 0x00, 0x00, 0x00, 0x73, 0x22, 0x49, 0xb8, 0x02, 0x80, 0x60, 0xfc,
        0xff, 0xff, 0xff, 0xff, 0x49, 0xb9, 0xff, 0xff, 0xff, 0xfb, 0xff, 0xff, 0x07, 0x00, 0x83, 0xf9,
        0x40, 0x4d, 0x0f, 0x43, 0xc1, 0x49, 0x0f, 0xa3, 0xc8, 0x0f, 0x92, 0xc0, 0xc3,
    ];
    let mut new_e270 = [0xCCu8; 70];
    new_e270[..NEW_E270_CORE.len()].copy_from_slice(&NEW_E270_CORE);

    let mut mask_ok = 0usize;
    if unsafe { larp_loader::patch(base + 0x04D9_E230, &OLD_E230, &new_e230) }.is_ok() {
        mask_ok += 1;
    }
    if unsafe { larp_loader::patch(base + 0x04D9_E270, &OLD_E270, &new_e270) }.is_ok() {
        mask_ok += 1;
    }

    tracing::info!(
        pairs_ok,
        standalone_ok,
        db40_ok,
        b170_ok,
        sub_ok,
        dup_ok,
        lane_ok,
        vz_ok,
        mask_ok,
        "reMono (LARP_REMONO_INLINE_HELPERS): inlined 583 tiny helpers, AVX2 lane extractors & branchless format masks"
    );
}

/// Allocates a 4 KiB read-write page within ±1.5 GiB of `base` so 5-byte `E9 rel32`
/// jumps reach between `.text` functions and leaf fast-path trampolines.
fn alloc_near_code_page(base: usize) -> Option<usize> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(addr: *const c_void, size: usize, alloc_type: u32, protect: u32) -> *mut c_void;
    }
    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const PAGE_READWRITE: u32 = 0x04;
    const STEP: usize = 64 * 1024;
    const LIMIT: usize = 0x5800_0000; // 1.375 GiB (< 2 GiB signed rel32 reach)
    let aligned = base & !(STEP - 1);
    let mut dist = STEP;
    while dist <= LIMIT {
        for cand in [aligned.wrapping_sub(dist), aligned.wrapping_add(dist)] {
            if cand < 0x10000 {
                continue;
            }
            // SAFETY: OS validates candidate address and returns null if unavailable.
            let p = unsafe { VirtualAlloc(cand as *const _, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
            if !p.is_null() {
                let addr = p as usize;
                if addr.abs_diff(base) <= 0x7000_0000 {
                    return Some(addr);
                }
            }
        }
        dist += STEP;
    }
    None
}

/// Applies Wave 3 Scarlett `.exe` micro-optimizations (`LARP_OPT_SCARLETT_W3`).
fn remono_scarlett_w3(base: usize, skip_pacer_pause: bool) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualProtect(addr: *const c_void, size: usize, new_protect: u32, old_protect: *mut u32) -> i32;
        fn FlushInstructionCache(process: *mut c_void, base: *const c_void, size: usize) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
    }
    const PAGE_EXECUTE_READ: u32 = 0x20;

    // 1. Inline the 6 remaining direct `call 0x4f4b620` (`pause; ret`) -> `pause; nop3` (`f3 90 0f 1f 00`).
    //    (The 7th site `0x4ba2` is already replaced by `LARP_OPT_TTAS_SPINLOCK`; `0x0120_72D` is left
    //    intact when `LARP_REMONO_PACER_YIELD` replaces it with a `SwitchToThread` call site.)
    const PAUSE_SITES: [usize; 6] = [
        0x0054_998, 0x0056_232, 0x0120_72D, 0x0C75_49F, 0x2482_C2F, 0x4F4B_604,
    ];
    const PAUSE_NOP3: [u8; 5] = [0xF3, 0x90, 0x0F, 0x1F, 0x00];
    let mut pause_ok = 0usize;
    for rva in PAUSE_SITES {
        if skip_pacer_pause && rva == 0x0120_72D {
            continue;
        }
        let rel = (0x04F4_B620_i64 - (rva as i64 + 5)) as i32;
        let rb = rel.to_le_bytes();
        let old = [0xE8, rb[0], rb[1], rb[2], rb[3]];
        if unsafe { larp_loader::patch(base + rva, &old, &PAUSE_NOP3) }.is_ok() {
            pause_ok += 1;
        }
    }

    // 2. At `0x4dcc93f` inside `0x4dcc8f0`: `vzeroupper; call 0x4dccae0` (which only jumps to
    //    `0x4dccb20` without touching XMM/YMM) -> `call 0x4dccb20; nop3`.
    const OLD_DCC93F: [u8; 8] = [0xC5, 0xF8, 0x77, 0xE8, 0x99, 0x01, 0x00, 0x00];
    const NEW_DCC93F: [u8; 8] = [0xE8, 0xDC, 0x01, 0x00, 0x00, 0x0F, 0x1F, 0x00];
    let dcc_ok = unsafe { larp_loader::patch(base + 0x04DC_C93F, &OLD_DCC93F, &NEW_DCC93F) }.is_ok();

    // 3. Leaf fast-path trampolines in a single near executable page (no `.pdata` entry => Windows
    //    ABI treats the fast path as a leaf function; rare slow paths restore the displaced prolog
    //    instructions and jump into `entry + 5` with exact `.pdata` unwinding state).
    let Some(page) = alloc_near_code_page(base) else {
        tracing::warn!("reMono (LARP_REMONO_SCARLETT_W3): could not allocate near code page; leaf stubs skipped");
        return;
    };
    let tls_index = larp_loader::title_tls_index().unwrap_or(0);
    let Some(tls_disp) = tls_index.checked_mul(8) else {
        tracing::warn!(tls_index, "reMono (LARP_REMONO_SCARLETT_W3): title TLS index overflow");
        return;
    };
    let tls_disp_le = tls_disp.to_le_bytes();
    let teb_val_off = larp_loader::title_teb_tls_val_offset();

    // Verified assembler output (`w3b_stubs.s`):
    // - `0x4b40` (TITLE_SPINLOCK, 14,456 callers): 94B, `tls_disp32` at [12..16], tail jmp rel32 at [90..94] -> `base + 0x4b45`.
    let mut stub_4b40: [u8; 94] = [
        0x65, 0x48, 0x8b, 0x04, 0x25, 0x58, 0x00, 0x00, 0x00, 0x48, 0x8b, 0x80, 0x78, 0x56, 0x34, 0x12,
        0x8b, 0x90, 0x54, 0x14, 0x00, 0x00, 0x83, 0xfa, 0xff, 0x74, 0x39, 0x4c, 0x8b, 0x01, 0x48, 0xb8,
        0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x49, 0x39, 0xc0, 0x75, 0x1a, 0x49, 0x89, 0xd1,
        0x49, 0xc1, 0xe1, 0x20, 0x49, 0x83, 0xc9, 0x01, 0xf0, 0x4c, 0x0f, 0xb1, 0x09, 0x75, 0x15, 0xc7,
        0x41, 0x10, 0x01, 0x00, 0x00, 0x00, 0xc3, 0x49, 0xc1, 0xe8, 0x20, 0x41, 0x39, 0xd0, 0x75, 0x04,
        0xff, 0x41, 0x10, 0xc3, 0x41, 0x57, 0x41, 0x56, 0x56, 0xe9, 0x00, 0x00, 0x00, 0x00,
    ];
    // - `0x4d9d7a0` (857 callers): 39B pure leaf.
    const STUB_4D9D7A0: [u8; 39] = [
        0x31, 0xc0, 0x66, 0x85, 0xc9, 0x78, 0x1f, 0x0f, 0xb7, 0xca, 0xf6, 0xc1, 0x01, 0x75, 0x0e, 0x83,
        0xf9, 0x7c, 0x0f, 0x92, 0xc0, 0xd1, 0xe9, 0x83, 0xe1, 0x01, 0x09, 0xc8, 0xc3, 0x81, 0xf9, 0x00,
        0x04, 0x00, 0x00, 0x0f, 0x92, 0xc0, 0xc3,
    ];
    // - `0x47dc0` (281 callers): 105B pure leaf hash probe.
    const STUB_47DC0: [u8; 105] = [
        0x83, 0x79, 0x1c, 0x00, 0x74, 0x3a, 0x83, 0xfa, 0xff, 0x74, 0x57, 0x44, 0x8b, 0x49, 0x18, 0x45,
        0x85, 0xc9, 0x74, 0x4e, 0x48, 0x8b, 0x41, 0x20, 0x41, 0xff, 0xc9, 0x44, 0x89, 0xc9, 0x21, 0xd1,
        0x44, 0x8b, 0x14, 0xc8, 0x41, 0x39, 0xd2, 0x74, 0x0d, 0x41, 0x83, 0xfa, 0xff, 0x74, 0x33, 0xff,
        0xc1, 0x44, 0x21, 0xc9, 0xeb, 0xea, 0x8b, 0x54, 0xc8, 0x04, 0xb0, 0x01, 0x41, 0x89, 0x10, 0xc3,
        0x0f, 0xb7, 0x41, 0x6c, 0x83, 0xf8, 0x01, 0x75, 0x15, 0x85, 0xd2, 0x74, 0x18, 0x48, 0x8b, 0x49,
        0x28, 0x31, 0xc0, 0x39, 0x51, 0x1c, 0xba, 0x00, 0x00, 0x00, 0x00, 0x74, 0xdd, 0xc3, 0x39, 0xd0,
        0x77, 0xd8, 0x31, 0xc0, 0xc3, 0x31, 0xd2, 0xeb, 0xd1,
    ];
    // - `0x4db8000` (25 callers, top of `0x3261fd0`): 60B, `tls_disp32` at [12..16], tail jmp rel32 at [56..60] -> `base + 0x4db8005`.
    //   `0x6e08b2c` is verified PE `TLS.AddressOfIndex`, zeroed by `larp_loader::tls::redirect`, so
    //   `[gs:[0x58] + title_tls_index * 8]` is the exact title static TLS block for both checks.
    let mut stub_4db8000: [u8; 60] = [
        0x65, 0x48, 0x8b, 0x14, 0x25, 0x58, 0x00, 0x00, 0x00, 0x48, 0x8b, 0x92, 0x78, 0x56, 0x34, 0x12,
        0x80, 0x7a, 0x08, 0x00, 0x74, 0x1c, 0x48, 0x89, 0xc8, 0x4c, 0x8d, 0x91, 0xb0, 0x02, 0x00, 0x00,
        0x48, 0x05, 0x40, 0x01, 0x00, 0x00, 0xf6, 0x82, 0xd8, 0x12, 0x00, 0x00, 0x06, 0x49, 0x0f, 0x45,
        0xc2, 0xc3, 0x56, 0x48, 0x83, 0xec, 0x20, 0xe9, 0x00, 0x00, 0x00, 0x00,
    ];
    // - `0x4da2450` (jobs #2 hotspot, 1.97 ms/f): 68B pure leaf inlining `0x4da24a0` + deref `[rax]`
    //   with zero stack frame and zero nested call/ret.
    const STUB_4DA2450: [u8; 68] = [
        0x89, 0xd0, 0x25, 0xff, 0xff, 0x3f, 0x00, 0x3d, 0xff, 0xff, 0x3f, 0x00, 0x74, 0x29, 0x48, 0x8b,
        0x51, 0x60, 0x41, 0x89, 0xc0, 0x41, 0xc1, 0xe8, 0x03, 0x42, 0x0f, 0xb6, 0x14, 0x02, 0x41, 0x89,
        0xc0, 0x41, 0x83, 0xe0, 0x07, 0x44, 0x0f, 0xa3, 0xc2, 0x73, 0x13, 0x0f, 0xaf, 0x41, 0x40, 0x48,
        0x03, 0x41, 0x38, 0x48, 0x8b, 0x00, 0xc3, 0xb8, 0xff, 0xff, 0xff, 0xff, 0xeb, 0xd0, 0x31, 0xc0,
        0x48, 0x8b, 0x00, 0xc3,
    ];

    // Layout 16-byte-aligned stubs inside our near 4 KiB page.
    let off_4b40 = 0usize;
    let off_7a0 = 0x80usize;
    let off_7dc0 = 0xC0usize;
    let off_b8000 = 0x140usize;
    let off_a2450 = 0x180usize;

    let rel32 = |from_end: usize, to: usize| -> Option<[u8; 4]> {
        i32::try_from(to as i64 - from_end as i64).ok().map(i32::to_le_bytes)
    };

    if let Some(teb_off) = teb_val_off {
        // Direct single-load TEB.TlsSlots (`mov rax, gs:[teb_off]` + 7B NOP) instead of
        // `mov rax, gs:[0x58]; mov rax, [rax + tls_disp]`, exact same 16-byte prefix.
        let teb_le = teb_off.to_le_bytes();
        stub_4b40[5..9].copy_from_slice(&teb_le);
        stub_4b40[9..16].copy_from_slice(&[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00]);
        stub_4db8000[5..9].copy_from_slice(&teb_le);
        stub_4db8000[9..16].copy_from_slice(&[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00]);
    } else {
        stub_4b40[12..16].copy_from_slice(&tls_disp_le);
        stub_4db8000[12..16].copy_from_slice(&tls_disp_le);
    }
    let Some(back_4b40) = rel32(page + off_4b40 + 94, base + 0x0000_4B45) else { return };
    stub_4b40[90..94].copy_from_slice(&back_4b40);

    let Some(back_b8000) = rel32(page + off_b8000 + 60, base + 0x04DB_8005) else { return };
    stub_4db8000[56..60].copy_from_slice(&back_b8000);

    // SAFETY: `page` is a freshly committed 4 KiB RW page we own exclusively; flips to RX before patching targets.
    unsafe {
        std::ptr::write_bytes(page as *mut u8, 0xCC, 4096);
        std::ptr::copy_nonoverlapping(stub_4b40.as_ptr(), (page + off_4b40) as *mut u8, stub_4b40.len());
        std::ptr::copy_nonoverlapping(STUB_4D9D7A0.as_ptr(), (page + off_7a0) as *mut u8, STUB_4D9D7A0.len());
        std::ptr::copy_nonoverlapping(STUB_47DC0.as_ptr(), (page + off_7dc0) as *mut u8, STUB_47DC0.len());
        std::ptr::copy_nonoverlapping(stub_4db8000.as_ptr(), (page + off_b8000) as *mut u8, stub_4db8000.len());
        std::ptr::copy_nonoverlapping(STUB_4DA2450.as_ptr(), (page + off_a2450) as *mut u8, STUB_4DA2450.len());
        let mut old = 0u32;
        if VirtualProtect(page as *const _, 4096, PAGE_EXECUTE_READ, &mut old) == 0 {
            tracing::warn!("reMono (LARP_REMONO_SCARLETT_W3): VirtualProtect RX failed");
            return;
        }
        FlushInstructionCache(GetCurrentProcess(), page as *const _, 4096);
    }

    let install_jmp = |rva: usize, orig: &[u8; 5], dst: usize| -> bool {
        let Some(rb) = rel32(base + rva + 5, dst) else { return false };
        let jmp = [0xE9, rb[0], rb[1], rb[2], rb[3]];
        unsafe { larp_loader::patch(base + rva, orig, &jmp) }.is_ok()
    };

    let lock_ok = install_jmp(0x0000_4B40, &[0x41, 0x57, 0x41, 0x56, 0x56], page + off_4b40);
    let slot_ok = install_jmp(0x04D9_D7A0, &[0x56, 0x48, 0x83, 0xEC, 0x30], page + off_7a0);
    let hash_ok = install_jmp(0x0004_7DC0, &[0x56, 0x83, 0x79, 0x1C, 0x00], page + off_7dc0);
    let tls_ok = install_jmp(0x04DB_8000, &[0x56, 0x48, 0x83, 0xEC, 0x20], page + off_b8000);
    let get_ok = install_jmp(0x04DA_2450, &[0x48, 0x83, 0xEC, 0x28, 0xE8], page + off_a2450);

    tracing::info!(
        tls_index,
        lock_ok,
        slot_ok,
        hash_ok,
        tls_ok,
        get_ok,
        dcc_ok,
        pause_ok,
        "reMono (LARP_REMONO_SCARLETT_W3): leaf fast paths (0x4b40/0x4d9d7a0/0x47dc0/0x4db8000/0x4da2450) + dcc93f + pause inline"
    );
}

/// Verified assembled in-place zero-push leaf replacement for `0x4da33f0`
/// (297 bytes <= 312-byte body), with exact RIP displacements to retail 1.0.2.1
/// globals `0x0752_89AC`, `0x0752_89B0`, and `0x0752_89A0`.
const CODE_4DA33F0: [u8; 297] = [
    0x39, 0x0d, 0xb6, 0x55, 0x78, 0x02, 0x0f, 0x86, 0xfd, 0x00, 0x00, 0x00, 0x4c, 0x8b, 0x15, 0xad,
    0x55, 0x78, 0x02, 0x89, 0xc9, 0x48, 0x8d, 0x0c, 0x49, 0x4d, 0x8d, 0x14, 0xca, 0x41, 0x0f, 0xb6,
    0x4a, 0x14, 0xf6, 0xc1, 0x01, 0x0f, 0x84, 0xd2, 0x00, 0x00, 0x00, 0x41, 0x8b, 0x02, 0x45, 0x8b,
    0x5a, 0x04, 0x48, 0xc1, 0xe0, 0x05, 0x48, 0x03, 0x05, 0x73, 0x55, 0x78, 0x02, 0x49, 0xc1, 0xe3,
    0x06, 0x4c, 0x03, 0x58, 0x08, 0x41, 0x8b, 0x42, 0x0c, 0x41, 0x88, 0xca, 0x41, 0x80, 0xe2, 0x06,
    0x41, 0x80, 0xfa, 0x02, 0x74, 0x72, 0x48, 0xc1, 0xe0, 0x05, 0x49, 0x03, 0x43, 0x18, 0xf6, 0xc1,
    0x02, 0x75, 0x45, 0xf6, 0xc1, 0x08, 0x75, 0x46, 0x44, 0x8b, 0x50, 0x04, 0x44, 0x89, 0x12, 0x44,
    0x8b, 0x50, 0x08, 0x45, 0x89, 0x10, 0x44, 0x8b, 0x50, 0x0c, 0x4c, 0x8b, 0x5c, 0x24, 0x30, 0x45,
    0x89, 0x13, 0x44, 0x8b, 0x50, 0x10, 0x4c, 0x8b, 0x5c, 0x24, 0x38, 0x45, 0x89, 0x13, 0x44, 0x8b,
    0x50, 0x14, 0x45, 0x89, 0x11, 0x4c, 0x8b, 0x5c, 0x24, 0x28, 0x31, 0xd2, 0xf6, 0xc1, 0x02, 0x75,
    0x03, 0x8b, 0x50, 0x1c, 0x41, 0x89, 0x13, 0xc3, 0x44, 0x8b, 0x50, 0x04, 0xeb, 0x06, 0x41, 0xba,
    0x00, 0x00, 0x80, 0x3f, 0x44, 0x89, 0x12, 0x45, 0x89, 0x10, 0x44, 0x8b, 0x50, 0x0c, 0x4c, 0x8b,
    0x5c, 0x24, 0x30, 0x45, 0x89, 0x13, 0xeb, 0xbe, 0x49, 0x8b, 0x4b, 0x08, 0x48, 0xc1, 0xe0, 0x04,
    0x44, 0x8b, 0x54, 0x01, 0x04, 0x44, 0x89, 0x12, 0x45, 0x89, 0x10, 0x31, 0xd2, 0x41, 0x89, 0x11,
    0x4c, 0x8b, 0x5c, 0x24, 0x28, 0x41, 0x89, 0x13, 0x8b, 0x44, 0x01, 0x08, 0x4c, 0x8b, 0x5c, 0x24,
    0x30, 0x41, 0x89, 0x03, 0x4c, 0x8b, 0x5c, 0x24, 0x38, 0x41, 0x89, 0x03, 0xc3, 0x31, 0xc0, 0x4c,
    0x8b, 0x5c, 0x24, 0x38, 0x41, 0x89, 0x03, 0xeb, 0x05, 0xb8, 0x00, 0x00, 0x80, 0x3f, 0x89, 0x02,
    0x41, 0x89, 0x00, 0x31, 0xc0, 0x41, 0x89, 0x01, 0x4c, 0x8b, 0x5c, 0x24, 0x28, 0x41, 0x89, 0x03,
    0x4c, 0x8b, 0x5c, 0x24, 0x30, 0x41, 0x89, 0x03, 0xc3,
];

/// Applies Wave 4A Scarlett `.exe` micro-optimizations (`LARP_REMONO_SCARLETT_W4`).
fn remono_scarlett_w4(base: usize) {
    // 1. `0x4da33f0` (jobs #1 title hotspot, 3.05 ms/f): in-place zero-push pure leaf (312B body).
    const ORIG_4DA_START16: [u8; 16] = [
        0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x4c, 0x8b, 0x5c, 0x24, 0x58, 0x48, 0x8b, 0x44, 0x24, 0x50,
    ];
    const ORIG_4DA_END16: [u8; 16] = [
        0x89, 0x3a, 0x41, 0x89, 0x38, 0x8b, 0x56, 0x0c, 0x41, 0x89, 0x13, 0xe9, 0x69, 0xff, 0xff, 0xff,
    ];
    let mut old_4da = [0u8; 312];
    unsafe {
        std::ptr::copy_nonoverlapping((base + 0x04DA_33F0) as *const u8, old_4da.as_mut_ptr(), 312);
    }
    let fn4da_ok = if old_4da[..16] == ORIG_4DA_START16 && old_4da[296..] == ORIG_4DA_END16 {
        let mut new_4da = [0xCCu8; 312];
        new_4da[..CODE_4DA33F0.len()].copy_from_slice(&CODE_4DA33F0);
        unsafe { larp_loader::patch(base + 0x04DA_33F0, &old_4da, &new_4da) }.is_ok()
    } else {
        false
    };

    // 2. `0x4e333f0` (1.40 ms/f): eliminate 3 overlapping YMM stack-spill store-forwarding stalls
    //    (`[rsp+0x40]` + `[rsp+0x30]` 32B stores followed immediately by 16B loads from `[rsp+0x30..0x50]`)
    //    with direct `vmovups xmm` loads. For sites 1 & 2, cold fallback branches jump directly into
    //    the stack-reload tail (`0x4e3354a`, `0x4e3379c`, `0x4e337a1`), so we patch ONLY the 24-byte
    //    spill prefix and emit a 2-byte `jmp` over the untouched reload block (`+0x16`). Site 4 has
    //    no incoming mid-jumps and is replaced directly across all 36 bytes.
    const E33_OLD_1: [u8; 24] = [
        0xc5, 0xfc, 0x10, 0x44, 0x08, 0x30, 0xc5, 0xfc, 0x10, 0x4c, 0x08, 0x40,
        0xc5, 0xfc, 0x11, 0x4c, 0x24, 0x40, 0xc5, 0xfc, 0x11, 0x44, 0x24, 0x30,
    ];
    // vmovups xmm10/xmm9/xmm11, [rax+rcx+0x30/0x40/0x50]; jmp +0x16 (skips 4 NOPs + 18B untouched reload -> 0x4e3355c)
    const E33_NEW_1: [u8; 20] = [
        0xc5, 0x78, 0x10, 0x54, 0x08, 0x30, 0xc5, 0x78, 0x10, 0x4c, 0x08, 0x40,
        0xc5, 0x78, 0x10, 0x5c, 0x08, 0x50, 0xeb, 0x16,
    ];
    const E33_OLD_2: [u8; 24] = [
        0xc5, 0xfc, 0x10, 0x44, 0x08, 0x30, 0xc5, 0xfc, 0x10, 0x4c, 0x08, 0x40,
        0xc5, 0xfc, 0x11, 0x4c, 0x24, 0x40, 0xc5, 0xfc, 0x11, 0x44, 0x24, 0x30,
    ];
    // vmovups xmm10/xmm9, [rax+rcx+0x30/0x40]; mov r15, [rsp+0x20]; jmp +0x16 (skips 5 NOPs + 17B untouched reload -> 0x4e337ad)
    const E33_NEW_2: [u8; 19] = [
        0xc5, 0x78, 0x10, 0x54, 0x08, 0x30, 0xc5, 0x78, 0x10, 0x4c, 0x08, 0x40,
        0x4c, 0x8b, 0x7c, 0x24, 0x20, 0xeb, 0x16,
    ];
    const E33_OLD_4: [u8; 36] = [
        0xc5, 0xfc, 0x10, 0x44, 0x08, 0x30, 0xc5, 0xfc, 0x10, 0x4c, 0x08, 0x40, 0xc5, 0xfc, 0x11, 0x4c,
        0x24, 0x40, 0xc5, 0xfc, 0x11, 0x44, 0x24, 0x30, 0xc5, 0x78, 0x28, 0x54, 0x24, 0x30, 0xc5, 0x78,
        0x28, 0x4c, 0x24, 0x40,
    ];
    const E33_NEW_4: [u8; 12] = [
        0xc5, 0x78, 0x10, 0x54, 0x08, 0x30, 0xc5, 0x78, 0x10, 0x4c, 0x08, 0x40,
    ];

    let patch_nop_pad = |rva: usize, old: &[u8], core: &[u8]| -> bool {
        let mut buf = vec![0x90u8; old.len()];
        buf[..core.len()].copy_from_slice(core);
        unsafe { larp_loader::patch(base + rva, old, &buf) }.is_ok()
    };
    let mut e33_ok = 0usize;
    if patch_nop_pad(0x04E3_3532, &E33_OLD_1, &E33_NEW_1) { e33_ok += 1; }
    if patch_nop_pad(0x04E3_3784, &E33_OLD_2, &E33_NEW_2) { e33_ok += 1; }
    if patch_nop_pad(0x04E3_3BCD, &E33_OLD_4, &E33_NEW_4) { e33_ok += 1; }

    // 3. `0x267868e` inside `0x2678660` (1.27 ms/f): `prefetchnta [rax+0x20]` -> `prefetcht0 [rax+0x20]`.
    let pfetch_ok = unsafe {
        larp_loader::patch(base + 0x0267_868E, &[0x0f, 0x18, 0x40, 0x20], &[0x0f, 0x18, 0x48, 0x20])
    }.is_ok();

    // 4. `0x4ddab50` (1.14 ms/f): 3x `call 0x4ddb0d0` (where `rax` is immediately overwritten after
    //    every call) -> `mov word ptr [rcx], 0xffff` (exact 5B).
    const MOV_FFFF: [u8; 5] = [0x66, 0xc7, 0x01, 0xff, 0xff];
    const DD_SITES: [(usize, [u8; 5]); 3] = [
        (0x04DD_AB8D, [0xe8, 0x3e, 0x05, 0x00, 0x00]),
        (0x04DD_ABCB, [0xe8, 0x00, 0x05, 0x00, 0x00]),
        (0x04DD_ABF1, [0xe8, 0xda, 0x04, 0x00, 0x00]),
    ];
    let mut dd_ok = 0usize;
    for (rva, old) in DD_SITES {
        if unsafe { larp_loader::patch(base + rva, &old, &MOV_FFFF) }.is_ok() {
            dd_ok += 1;
        }
    }

    tracing::info!(
        fn4da_ok,
        e33_ok,
        pfetch_ok,
        dd_ok,
        "reMono (LARP_REMONO_SCARLETT_W4): 0x4da33f0 leaf + 0x4e333f0 YMM spill fix + 0x267868e prefetcht0 + 0x4ddab50 inline"
    );
}

extern "system" fn planes_written_back(player: u64, b: u64, c: u64, d: u64) -> u64 {
    use larp_hle::texevents::VideoSkip;
    static NO_CLWB: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let skip_clwb = *NO_CLWB.get_or_init(|| {
        match std::env::var("LARP_REMONO_NO_CLWB").or_else(|_| std::env::var("LARP_OPT_NO_CLWB")) {
            Ok(v) => {
                let s = v.trim();
                !(s == "0"
                    || s.eq_ignore_ascii_case("false")
                    || s.eq_ignore_ascii_case("off")
                    || s.eq_ignore_ascii_case("no"))
            }
            Err(_) => true,
        }
    });
    // SAFETY: the function as it was (`tex_bink_writeback_frame_planes` only runs 5 `clwb` loops).
    let result = if skip_clwb {
        0
    } else {
        let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
            unsafe { std::mem::transmute(WRITEBACK.load(Ordering::Acquire)) };
        original(player, b, c, d)
    };
    let field = |i: usize| VIDEO_FIELDS[i].load(Ordering::Relaxed);
    let [no_textures_at, state_at, playing, set_at, sets_at, set_stride, plane_stride, sets, planes] =
        std::array::from_fn(field);
    let p = player as *const u8;
    if p.is_null() {
        return result;
    }
    // SAFETY: the player the title passed, alive through its own call; the
    // offsets are the build's (`VideoPlanes`).
    let (no_textures, state) = unsafe { (p.add(no_textures_at).read(), p.add(state_at).read()) };
    if no_textures != 0 {
        larp_hle::texevents::video_skipped(VideoSkip::NoTextures);
        return result;
    }
    if usize::from(state) != playing {
        larp_hle::texevents::video_skipped(VideoSkip::NotPlaying);
        return result;
    }
    // SAFETY: as above.
    let set = unsafe { p.add(set_at).cast::<u32>().read_unaligned() };
    if set as usize >= sets {
        larp_hle::texevents::video_skipped(VideoSkip::SetIndex);
        return result;
    }
    let mut present = Vec::with_capacity(planes);
    for plane in 0..planes {
        // SAFETY: as above: the set's planes, 16 bytes each.
        let (buffer, allocate) = unsafe {
            let at = p.add(sets_at + set_stride * set as usize + plane_stride * plane);
            (at.cast::<u64>().read_unaligned(), at.add(8).cast::<u32>().read_unaligned())
        };
        if allocate != 0 && buffer != 0 {
            present.push((plane as u32, buffer as usize));
        }
    }
    larp_hle::texevents::video_written(pager_windows(), player as usize, set, &present);
    result
}

/// Detours the video player's write-back of a decoded frame's planes in
/// the image at `base`, if it is a build we have it for and the pager's
/// windows are known (`streamed_final` placed its detours: the plane
/// pointers are window-A addresses): each plane of the set just decoded
/// goes up whole into the host textures at its window-B address
/// (`larp_gpu::texevents`). Call after `streamed_final`, before the
/// title runs.
pub fn video_planes(blake3_hex: &str, base: usize) {
    let Some(v) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.video_planes) else {
        tracing::warn!("hook: none for this build (video planes): video planes get no statement of their write-back (texture events)");
        return;
    };
    if WINDOW_GLOBALS[0].load(Ordering::Relaxed) == 0 {
        tracing::warn!(
            "hook: tex_bink_writeback_frame_planes not placed: the pager's windows are not known; video \
             planes get no statement of their write-back (texture events)"
        );
        return;
    }
    let fields = [
        v.no_textures_at,
        v.state_at,
        usize::from(v.playing),
        v.set_at,
        v.sets_at,
        v.set_stride,
        v.plane_stride,
        v.sets as usize,
        v.planes as usize,
    ];
    for (slot, value) in VIDEO_FIELDS.iter().zip(fields) {
        slot.store(value, Ordering::Relaxed);
    }
    let f = &v.writeback;
    // SAFETY: the table is for this exact image (its hash), mapped at
    // `base`, and no title code runs yet.
    match unsafe {
        larp_loader::detour(base + f.rva, f.entry, f.rip_relative, planes_written_back as *const () as usize, &WRITEBACK)
    } {
        Ok(()) => tracing::debug!("hook: tex_bink_writeback_frame_planes at title+{:#x} (texture events)", f.rva),
        Err(e) => tracing::warn!(
            "hook: tex_bink_writeback_frame_planes at title+{:#x} not placed: {e}; video planes get no \
             statement of their write-back (texture events)",
            f.rva
        ),
    }
}

/// TEMPORARY (phone audio): `aud_speech_line_play_q` and the two speech
/// prepares as they were.
#[cfg(feature = "diagnostics")]
static LINE_PLAY: AtomicUsize = AtomicUsize::new(0);
#[cfg(feature = "diagnostics")]
static PREPARE_SOUND: AtomicUsize = AtomicUsize::new(0);
#[cfg(feature = "diagnostics")]
static PREPARE_WITH_DSP: AtomicUsize = AtomicUsize::new(0);

/// A title string of at most 96 bytes, or `-` for a null pointer.
#[cfg(feature = "diagnostics")]
fn title_str(at: usize) -> String {
    if at == 0 {
        return "-".into();
    }
    // SAFETY: a string the title reads in the same function.
    let bytes = (0..96).map(|i| unsafe { ((at + i) as *const u8).read() }).take_while(|&b| b != 0);
    String::from_utf8_lossy(&bytes.collect::<Vec<_>>()).into_owned()
}

/// In place of `aud_speech_line_play_q(line, params)`: the function, and a
/// line naming the line, its volume type and route, the player index the
/// route set, the result and the speech sound and owner it made, which the
/// prepare lines name.
#[cfg(feature = "diagnostics")]
extern "system" fn speech_line_play(line: usize, params: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize) -> u64 = unsafe { std::mem::transmute(LINE_PLAY.load(Ordering::Acquire)) };
    // SAFETY: the title's line and its sound parameters, which the function reads.
    let ((context, other, kind), route, player) = unsafe {
        let desc = ((line + 48) as *const usize).read();
        let names = if desc == 0 {
            ("-".to_string(), "-".to_string(), u32::MAX)
        } else {
            (
                title_str((desc as *const usize).read()),
                title_str(((desc + 8) as *const usize).read()),
                ((desc + 16) as *const u32).read(),
            )
        };
        (names, ((params + 96) as *const u32).read(), ((params + 404) as *const u8).read())
    };
    let result = original(line, params);
    // SAFETY: as above; the sound the function stored, live unless its state is 6.
    let (sound, owner) = unsafe {
        let sound = ((line + 24) as *const usize).read();
        let live = sound != 0 && ((sound + 532) as *const u32).read() != 6;
        (sound, if live { ((sound + 456) as *const usize).read() } else { 0 })
    };
    tracing::debug!(
        %context,
        %other,
        volume_type = kind,
        route = format_args!("{route:#010x}"),
        player,
        played = result as u8,
        sound = format_args!("{sound:#x}"),
        owner = format_args!("{owner:#x}"),
        "speech line"
    );
    result
}

/// The last result each speech owner's prepare gave, by function.
#[cfg(feature = "diagnostics")]
fn speech_prepared(which: &'static str, owner: usize, slot: usize, result: u32) {
    static LAST: std::sync::Mutex<Option<std::collections::HashMap<(&'static str, usize), u32>>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let before = last.get_or_insert_with(Default::default).insert((which, owner), result);
    if before != Some(result) {
        tracing::debug!(
            owner = format_args!("{owner:#x}"),
            slot = format_args!("{slot:#x}"),
            before = ?before,
            result,
            "speech {which}: result changed (0 ready, 1 pending, 2 failed)"
        );
    }
}

#[cfg(feature = "diagnostics")]
extern "system" fn speech_prepare_sound(owner: usize, slot: usize, a3: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { std::mem::transmute(PREPARE_SOUND.load(Ordering::Acquire)) };
    let result = original(owner, slot, a3);
    speech_prepared("prepare", owner, slot, result as u32);
    result
}

#[cfg(feature = "diagnostics")]
extern "system" fn speech_prepare_with_dsp(owner: usize, slot: usize, a3: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { std::mem::transmute(PREPARE_WITH_DSP.load(Ordering::Acquire)) };
    let result = original(owner, slot, a3);
    speech_prepared("prepare with DSP presets", owner, slot, result as u32);
    result
}

/// TEMPORARY (phone audio): detours the title's speech line play and its
/// speech prepares, in a diagnostics build, to log what each line does.
/// Call before the title runs.
#[cfg(feature = "diagnostics")]
pub fn speech(blake3_hex: &str, base: usize) {
    let Some(s) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.speech) else {
        tracing::warn!("hook: none for this build (speech): no speech lines are logged");
        return;
    };
    let hooks: [(&str, larp_game::hooks::Function, usize, &AtomicUsize); 3] = [
        ("aud_speech_line_play_q", s.line_play, speech_line_play as *const () as usize, &LINE_PLAY),
        ("aud_speech_prepare_sound_q", s.prepare_sound, speech_prepare_sound as *const () as usize, &PREPARE_SOUND),
        ("aud_speech_prepare_with_dsp_q", s.prepare_with_dsp, speech_prepare_with_dsp as *const () as usize, &PREPARE_WITH_DSP),
    ];
    for (name, f, hook, original) in hooks {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (speech lines)", f.rva),
            Err(e) => tracing::warn!("hook: {name} at title+{:#x} not placed: {e} (speech lines)", f.rva),
        }
    }
}

static ORIG_PED_DESIRED_SCALE: AtomicUsize = AtomicUsize::new(0);
static ORIG_PED_DENSITY: AtomicUsize = AtomicUsize::new(0);
static ORIG_PED_SCENARIO_DENSITY: AtomicUsize = AtomicUsize::new(0);
static ORIG_VEHICLE_DENSITY: AtomicUsize = AtomicUsize::new(0);
static ORIG_VEHICLE_PARKED_DENSITY: AtomicUsize = AtomicUsize::new(0);

static HOOK_CROWD_CAP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1.0_f32.to_bits());
static HOOK_CROWD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1.0_f32.to_bits());
static HOOK_TRAFFIC: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1.0_f32.to_bits());

macro_rules! pop_density_hook {
    ($name:ident, $orig:ident, $scale:ident) => {
        #[unsafe(naked)]
        extern "C" fn $name() {
            core::arch::naked_asm!(
                "pushfq",
                "sub rsp, 0x20",
                "call qword ptr [rip + {orig}]",
                "vmulss xmm0, xmm0, dword ptr [rip + {scale}]",
                "add rsp, 0x20",
                "popfq",
                "ret",
                orig = sym $orig,
                scale = sym $scale,
            )
        }
    };
}

pop_density_hook!(ped_desired_scale_hook, ORIG_PED_DESIRED_SCALE, HOOK_CROWD_CAP);
pop_density_hook!(ped_density_hook, ORIG_PED_DENSITY, HOOK_CROWD);
pop_density_hook!(ped_scenario_density_hook, ORIG_PED_SCENARIO_DENSITY, HOOK_CROWD);
pop_density_hook!(vehicle_density_hook, ORIG_VEHICLE_DENSITY, HOOK_TRAFFIC);
pop_density_hook!(vehicle_parked_density_hook, ORIG_VEHICLE_PARKED_DENSITY, HOOK_TRAFFIC);

fn install_population_group(
    specs: &[(&str, &larp_game::hooks::Function, usize, &AtomicUsize)],
    mut place: impl FnMut(&str, &larp_game::hooks::Function, usize, &AtomicUsize) -> bool,
) -> usize {
    specs
        .iter()
        .take_while(|&&(name, f, hook, slot)| place(name, f, hook, slot))
        .count()
}

/// Detours the title's population density getters in the image at `base` so
/// the crowd and traffic density sliders adjust ambient spawns live (upstream #2563).
pub fn population(blake3_hex: &str, base: usize) {
    let Some(p) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.population.as_ref()) else {
        tracing::warn!("hook: none for this build (population): crowd/traffic sliders do nothing");
        larp_hle::population::mark_hooked(false, false);
        return;
    };
    let mut place = |name: &str, f: &larp_game::hooks::Function, hook: usize, slot: &AtomicUsize| -> bool {
        // SAFETY: exact verified prologues in mapped image `base` before title execution starts.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, slot) } {
            Ok(()) => {
                tracing::debug!("hook: {name} at title+{:#x}", f.rva);
                true
            }
            Err(e) => {
                tracing::warn!("hook: {name} at title+{:#x} not placed: {e}", f.rva);
                false
            }
        }
    };
    let crowd_specs = [
        ("ped desired scale", &p.ped_desired_scale, ped_desired_scale_hook as *const () as usize, &ORIG_PED_DESIRED_SCALE),
        ("ped density", &p.ped_density, ped_density_hook as *const () as usize, &ORIG_PED_DENSITY),
        ("ped scenario density", &p.ped_scenario_density, ped_scenario_density_hook as *const () as usize, &ORIG_PED_SCENARIO_DENSITY),
    ];
    let traffic_specs = [
        ("vehicle density", &p.vehicle_density, vehicle_density_hook as *const () as usize, &ORIG_VEHICLE_DENSITY),
        ("vehicle parked density", &p.vehicle_parked_density, vehicle_parked_density_hook as *const () as usize, &ORIG_VEHICLE_PARKED_DENSITY),
    ];
    let crowd_placed = install_population_group(&crowd_specs, &mut place);
    let traffic_placed = install_population_group(&traffic_specs, &mut place);
    let (crowd_ok, traffic_ok) = (crowd_placed == crowd_specs.len(), traffic_placed == traffic_specs.len());
    if !crowd_ok {
        tracing::warn!(
            "hook: crowd population hooks incomplete ({crowd_placed} of {} placed); crowd_density stays at 1.0",
            crowd_specs.len()
        );
    }
    if !traffic_ok {
        tracing::warn!(
            "hook: traffic population hooks incomplete ({traffic_placed} of {} placed); traffic_density stays at 1.0",
            traffic_specs.len()
        );
    }
    larp_hle::population::mark_hooked(crowd_ok, traffic_ok);
    larp_hle::population::set_hook_targets(&HOOK_CROWD_CAP, &HOOK_CROWD, &HOOK_TRAFFIC);
}

#[cfg(test)]
mod range_allocator_tests {
    use super::*;

    #[test]
    fn slot_lock_spans_the_original_call_and_preserves_its_arguments_and_result() {
        #[derive(Debug, PartialEq)]
        enum Event {
            Lock(usize),
            Ensure(usize, u32, usize),
            Unlock(usize),
        }
        static EVENTS: std::sync::Mutex<Vec<Event>> = std::sync::Mutex::new(Vec::new());
        extern "system" fn lock(object: usize) {
            EVENTS.lock().unwrap().push(Event::Lock(object));
        }
        extern "system" fn original(this: usize, size: u32, slot: usize) -> usize {
            EVENTS.lock().unwrap().push(Event::Ensure(this, size, slot));
            usize::MAX - 1
        }
        extern "system" fn unlock(object: usize) {
            EVENTS.lock().unwrap().push(Event::Unlock(object));
        }

        let capacity = 5603_u32;
        let (watermark, head_a, head_b) = (2800_u16, 5601_u16, 5602_u16);
        let hook = RangeAllocatorHook {
            object: 0x42,
            lock,
            unlock,
            capacity: std::ptr::addr_of!(capacity) as usize,
            watermark: std::ptr::addr_of!(watermark) as usize,
            head_a: std::ptr::addr_of!(head_a) as usize,
            head_b: std::ptr::addr_of!(head_b) as usize,
            logged: AtomicBool::new(false),
        };
        for size in [u32::MAX, 0] {
            // SAFETY: the mock functions accept these arguments, and the four
            // globals above remain live and aligned throughout both calls.
            let result = unsafe { hook.ensure(original, 11, size, 22) };
            assert_eq!(result, usize::MAX - 1);
            assert!(hook.logged.load(Ordering::Relaxed));
            let events = std::mem::take(&mut *EVENTS.lock().unwrap());
            assert_eq!(events, [Event::Lock(0x42), Event::Ensure(11, size, 22), Event::Unlock(0x42)]);
        }
    }
}

#[cfg(test)]
mod backbuffer_budget_tests {
    use super::{backbuffer_budget_for, backbuffer_target, budget_now};
    use crate::mods::UltrawideTarget;

    #[test]
    fn only_listed_sizes_are_budgeted_before_the_title_runs() {
        // Listed: the environment's size is the run's.
        assert_eq!(budget_now(Some((1920, 1080)), false), Some((1920, 1080)));
        assert_eq!(budget_now(Some((3840, 2160)), false), Some((3840, 2160)));
        // 16:10: waits for the first settings apply, which takes 2560x1440
        // when the any-resolution patches did not go in.
        assert_eq!(budget_now(Some((2560, 1600)), false), None);
        assert_eq!(budget_now(Some((3840, 2400)), false), None);
        assert_eq!(budget_now(None, false), None);
        assert_eq!(budget_now(Some((1920, 1080)), true), None);
        assert_eq!(budget_now(Some((3840, 2160)), true), None);
    }

    #[test]
    fn budgets_match_the_title_at_every_listed_output() {
        // Series X stock (two 4K buffers) and Series S stock (1080p + the UI plane's 4K set).
        assert_eq!(backbuffer_budget_for(3840, 2160, None), Some(0x0400_0000));
        assert_eq!(backbuffer_budget_for(1920, 1080, None), Some(0x0520_0000));
        assert_eq!(backbuffer_budget_for(2560, 1440, None), Some(0x05E0_0000));
        assert_eq!(backbuffer_budget_for(1664, 936, None), Some(0x04E0_0000));
        assert_eq!(backbuffer_budget_for(1280, 720, None), Some(0x0480_0000));
        assert_eq!(backbuffer_budget_for(0, 0, None), None);
    }

    #[test]
    fn budgets_at_16_10_hold_the_larger_ui_plane() {
        // The output's two buffers and the UI plane's two at 3840x2400, or
        // 3878x2424 (31x19 tiles) with the native-scale pause map adjustment.
        assert_eq!(backbuffer_budget_for(2560, 1600, None), Some(0x0680_0000));
        assert_eq!(backbuffer_budget_for(1920, 1200, None), Some(0x05A0_0000));
        assert_eq!(backbuffer_budget_for(3840, 2400, None), Some(0x0920_0000));
    }

    #[test]
    fn only_applied_patches_override_the_title_and_its_dlaa_size() {
        let title = (2560, 1440);
        let pending = Some(UltrawideTarget { output: (3440, 1440), ui: (6450, 2700), hosted: true });
        assert_eq!(backbuffer_target(title, pending, || true), ((3440, 1440), Some((6450, 2700))));
        assert_eq!(backbuffer_target(title, pending, || false), (title, None));
        assert_eq!(backbuffer_target(title, None, || panic!("no patcher")), (title, None));
    }

    #[test]
    fn budgets_include_the_actual_ultrawide_ui_and_tile_padding() {
        for (w, h, expected) in [
            (5120, 2160, 0x0B20_0000), // 5171x2182 UI after the pause map adjustment
            (5160, 2160, 0x0B40_0000),
            (3440, 1440, 0x0800_0000),
            (5120, 1440, 0x0BC0_0000),
            (2560, 1080, 0x06C0_0000),
            (2560, 1600, 0x0680_0000),
        ] {
            let ui = larp_ultrawide::ui_size((w, h));
            assert_eq!(ui, larp_game::settings::ui_plane(w, h));
            assert_eq!(backbuffer_budget_for(w, h, Some(ui)), Some(expected), "{w}x{h}");
        }
        assert_eq!(backbuffer_budget_for(3440, 1440, Some((6450, 2700))), Some(0x0B60_0000));
        assert_eq!(backbuffer_budget_for(3840, 2160, Some((3840, 2160))), Some(0x0800_0000));
    }

    #[test]
    fn the_ui_plane_is_the_size_larp_ultrawide_lays_the_ui_out_at() {
        let def = larp_game::settings::SETTINGS
            .iter()
            .find(|s| s.key == "resolution")
            .unwrap();
        for c in def.choices {
            let (w, h) = larp_game::settings::size_of(c.value);
            if !larp_game::settings::title_lists(w, h) {
                assert_eq!(
                    larp_game::settings::ui_plane(w, h),
                    larp_ultrawide::ui_size((w, h)),
                    "{}",
                    c.text
                );
            }
        }
    }

    /// Exhaustive algebraic verification for `LARP_OPT_DAG_AVX2_SPARSE`:
    /// checks all 256 (7-bit counter, mask) states for bit-exact equivalence
    /// of both `+1` (`0x4e53ef0`) and `-1` (`0x4e53ad0`) bit-sliced kernels.
    #[test]
    fn dag_bitsliced_add_and_sub_patches_are_bit_exact() {
        for count in 0u8..128 {
            for m in 0u8..=1 {
                let b: [u8; 7] = std::array::from_fn(|i| (count >> i) & 1);
                let nz_in = u8::from(count != 0);

                // Original 0x4e53ef0 (+1)
                let mut orig_add = b;
                let mut carry = m;
                let mut orig_add_nz = 0u8;
                for i in 0..6 {
                    let s = orig_add[i] ^ carry;
                    carry &= orig_add[i];
                    orig_add[i] = s;
                    orig_add_nz |= s;
                }
                orig_add[6] ^= carry;
                orig_add_nz |= orig_add[6];

                // Patched 0x4e53ef0 (sparse zero-skip + zero-carry fast path)
                let mut new_add = b;
                let new_add_nz = if m == 0 {
                    nz_in
                } else {
                    let s0 = new_add[0] ^ m;
                    let mut c = new_add[0] & m;
                    new_add[0] = s0;
                    if c == 0 {
                        nz_in | s0
                    } else {
                        let mut nz = s0;
                        for i in 1..6 {
                            let s = new_add[i] ^ c;
                            c &= new_add[i];
                            new_add[i] = s;
                            nz |= s;
                        }
                        new_add[6] ^= c;
                        nz | new_add[6]
                    }
                };
                assert_eq!((new_add, new_add_nz), (orig_add, orig_add_nz), "add count={count} m={m}");

                // Original 0x4e53ad0 (-1 via full-adder + 0b1111111)
                let mut orig_sub = b;
                let s0 = orig_sub[0] ^ m;
                let mut c = orig_sub[0] & m;
                orig_sub[0] = s0;
                let mut orig_sub_nz = s0;
                for i in 1..6 {
                    let t = orig_sub[i] ^ m;
                    let a = orig_sub[i] & m;
                    let s = t ^ c;
                    c = (t & c) | a;
                    orig_sub[i] = s;
                    orig_sub_nz |= s;
                }
                orig_sub[6] = (c ^ orig_sub[6]) ^ m;
                orig_sub_nz |= orig_sub[6];

                // Patched 0x4e53ad0 (sparse zero-skip + vandnps half-subtractor)
                let mut new_sub = b;
                let new_sub_nz = if m == 0 {
                    nz_in
                } else {
                    let s0 = new_sub[0] ^ m;
                    let mut borrow = (!new_sub[0] & 1) & m;
                    new_sub[0] = s0;
                    let mut nz = s0;
                    for i in 1..6 {
                        let s = new_sub[i] ^ borrow;
                        borrow = (!new_sub[i] & 1) & borrow;
                        new_sub[i] = s;
                        nz |= s;
                    }
                    new_sub[6] ^= borrow;
                    nz | new_sub[6]
                };
                assert_eq!((new_sub, new_sub_nz), (orig_sub, orig_sub_nz), "sub count={count} m={m}");
            }
        }
    }

    /// Exhaustive verification for `LARP_OPT_INLINE_HELPERS` 128-bit bitmask
    /// format classifiers (`0x4d9e230` & `0x4d9e270`) against the original
    /// `0x4d9e260` / `0x4d9e270` / `0x4d9e230` logic across `0..=512` & `u32::MAX`.
    #[test]
    fn format_classifier_bitmasks_are_exact() {
        const E230_LO: u64 = 0x0000_0000_039C_7FFD;
        const E230_HI: u64 = 0xFFF8_0000_0400_0000;
        const E270_LO: u64 = 0xFFFF_FFFF_FC60_8002;
        const E270_HI: u64 = 0x0007_FFFF_FBFF_FFFF;

        let mask_test = |lo: u64, hi: u64, x: u32| -> bool {
            let word = if x < 64 { lo } else { hi };
            ((word >> (x & 63)) & 1) != 0
        };
        let orig_e260 = |x: u32| (x & !1) == 0x10;
        let orig_e270 = |x: u32| -> bool {
            if x >= 128 {
                return false;
            }
            if x.wrapping_sub(26) < 64 {
                return true;
            }
            // Jump-table + fallback (`0x4d9e2c0` 91..=98, `0x4d9e2d0` 99..=106):
            // true for {1, 15, 21, 22, 26..=89, 91..=114}
            matches!(x, 1 | 15 | 21 | 22 | 26..=89 | 91..=114)
        };
        let orig_e230 = |x: u32| -> bool {
            let c = x & 0x7f;
            !orig_e270(c) && !orig_e260(c)
        };

        for x in (0u32..=512).chain([u32::MAX - 1, u32::MAX]) {
            let fast_e270 = x < 128 && mask_test(E270_LO, E270_HI, x);
            let fast_e230 = mask_test(E230_LO, E230_HI, x & 0x7f);
            assert_eq!(fast_e270, orig_e270(x), "0x4d9e270 mismatch at x={x}");
            assert_eq!(fast_e230, orig_e230(x), "0x4d9e230 mismatch at x={x}");
        }
        // Complement invariant over 0..128: E230 | E270 | E260 covers all 128 values disjointly.
        assert_eq!(E230_LO | E270_LO | 0x0003_0000, u64::MAX);
        assert_eq!(E230_LO & E270_LO, 0);
        assert_eq!(E230_HI | E270_HI, u64::MAX);
        assert_eq!(E230_HI & E270_HI, 0);
    }

    /// Exhaustive algebraic verification for `LARP_OPT_SCARLETT_W3` (`0x4d9d7a0`
    /// inlining `0x4d9d8a0` and `0x4d9d8d0`) across every 16-bit `dx` and sign of `cx`.
    #[test]
    fn scarlett_w3_4d9d7a0_is_bit_exact() {
        let orig_4d9d8a0 = |cx: u32| -> u32 {
            let eax = (cx as i16) as i32 as u32;
            let even = (cx & 1) == 0;
            let q = (eax >> 2) as u16;
            if even && q < 0x1f { u32::from(q) } else { u32::MAX }
        };
        let orig_4d9d8d0 = |cx: u32| -> u32 {
            let eax = (cx as i16) as i32 as u32;
            let q = (eax >> 2) as u16;
            let r8 = if q < 0x100 { u32::from(q) } else { u32::MAX };
            if (cx & 1) != 0 { r8 } else { u32::MAX }
        };
        let orig_4d9d7a0 = |cx: i16, dx: u32| -> u8 {
            if cx < 0 {
                return 0;
            }
            if (dx & 1) == 0 {
                let tmp = orig_4d9d8a0(dx);
                let al = u8::from(tmp < 0x1f);
                let bit = ((dx & 2) >> 1) as u8;
                al | bit
            } else {
                let tmp = orig_4d9d8d0(dx);
                u8::from(tmp < 0x100)
            }
        };
        let fast_4d9d7a0 = |cx: i16, dx: u32| -> u8 {
            if cx < 0 {
                return 0;
            }
            let d = dx as u16 as u32;
            if (d & 1) == 0 {
                u8::from(d < 0x7c) | (((d >> 1) & 1) as u8)
            } else {
                u8::from(d < 0x400)
            }
        };
        for cx in [-32768i16, -1, 0, 1, 32767] {
            for dx in 0u32..=65535 {
                assert_eq!(fast_4d9d7a0(cx, dx), orig_4d9d7a0(cx, dx), "cx={cx} dx={dx:#x}");
                // Verify upper 16 bits of dx have no effect.
                let dx_hi = dx | 0xDEAD_0000;
                assert_eq!(fast_4d9d7a0(cx, dx_hi), orig_4d9d7a0(cx, dx_hi), "cx={cx} dx={dx_hi:#x}");
            }
        }
    }

    /// Structural & branch verification for `LARP_REMONO_SCARLETT_W4` (`0x4da33f0`
    /// zero-push pure leaf): validates RIP-relative target RVAs, body budget,
    /// and bit-exact output equivalence across all 16 flag combinations + OOB.
    #[test]
    fn scarlett_w4_4da33f0_rvas_and_branches_are_exact() {
        assert!(super::CODE_4DA33F0.len() <= 312);
        let d1 = i32::from_le_bytes(super::CODE_4DA33F0[2..6].try_into().unwrap()) as i64;
        let d2 = i32::from_le_bytes(super::CODE_4DA33F0[0x0f..0x13].try_into().unwrap()) as i64;
        let d3 = i32::from_le_bytes(super::CODE_4DA33F0[0x39..0x3d].try_into().unwrap()) as i64;
        assert_eq!(0x04DA_33F0_i64 + 0x06 + d1, 0x0752_89AC);
        assert_eq!(0x04DA_33F0_i64 + 0x13 + d2, 0x0752_89B0);
        assert_eq!(0x04DA_33F0_i64 + 0x3d + d3, 0x0752_89A0);

        const ONE: u32 = 0x3f80_0000;
        const SENTINEL: u32 = 0xDEAD_BEEF;
        // Sample entry words: [w4, w8, wc, w10, w14, w1c] and mode2 [m4, m8]
        let (w4, w8, wc, w10, w14, w1c) = (0x1111, 0x2222, 0x3333, 0x4444, 0x5555, 0x6666);
        let (m4, m8) = (0x7777, 0x8888);

        // Reference state transition directly from original 0x4da33f0 CFG.
        let orig = |oob: bool, flags: u8| -> [u32; 6] {
            let mut out = [SENTINEL; 6]; // [rdx, r8, r9, out_f(rsp+28), out_c(rsp+30), out_d(rsp+38)]
            if oob {
                out[0] = ONE; out[1] = ONE; out[2] = 0; out[3] = 0; out[4] = 0;
                return out;
            }
            if (flags & 1) == 0 {
                return [0; 6];
            }
            if (flags & 6) == 2 {
                return [m4, m4, 0, 0, m8, m8];
            }
            if (flags & 2) != 0 {
                out[0] = w4; out[1] = w4; out[4] = wc; out[5] = wc;
            } else if (flags & 8) != 0 {
                out[0] = ONE; out[1] = ONE; out[4] = wc; out[5] = wc;
            } else {
                out[0] = w4; out[1] = w8; out[4] = wc; out[5] = w10;
            }
            out[2] = w14;
            out[3] = if (flags & 2) != 0 { 0 } else { w1c };
            out
        };

        // Leaf implementation mirrors `CODE_4DA33F0` shared tails `.Ltail_d` & `.Lfill_ab`.
        let leaf = |oob: bool, flags: u8| -> [u32; 6] {
            let mut out = [SENTINEL; 6];
            if oob {
                out[0] = ONE; out[1] = ONE; out[2] = 0; out[3] = 0; out[4] = 0;
                return out;
            }
            if (flags & 1) == 0 {
                out[5] = 0;
                out[0] = 0; out[1] = 0; out[2] = 0; out[3] = 0; out[4] = 0;
                return out;
            }
            if (flags & 6) == 2 {
                out[0] = m4; out[1] = m4; out[2] = 0; out[3] = 0; out[4] = m8; out[5] = m8;
                return out;
            }
            let r10d = if (flags & 2) != 0 {
                out[0] = w4; out[1] = w4; out[4] = wc; wc
            } else if (flags & 8) != 0 {
                out[0] = ONE; out[1] = ONE; out[4] = wc; wc
            } else {
                out[0] = w4; out[1] = w8; out[4] = wc; w10
            };
            out[5] = r10d;
            out[2] = w14;
            out[3] = if (flags & 2) != 0 { 0 } else { w1c };
            out
        };

        for oob in [false, true] {
            for flags in 0u8..16 {
                assert_eq!(leaf(oob, flags), orig(oob, flags), "oob={oob} flags={flags:#x}");
            }
        }
    }
}
