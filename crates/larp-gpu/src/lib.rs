//! D3D12.X on host D3D12.
//!
//! D3D12.X records commands from code inlined into the title, which writes
//! packets into the command list while its put pointer is below a limit and
//! calls the list's method otherwise. Our lists keep the limits at zero, so
//! every command arrives here as a call, to be run on host D3D12. The
//! title's GPU addresses are CPU addresses (console memory is unified).
//!
//! [`device`] is the device object titles create, [`dxgi`] its adapter side,
//! [`resource`] heaps and resources, [`fence`] fences, [`queue`] command
//! queues, [`list`] command allocators and lists, [`descriptor`]
//! descriptor heaps, [`root`] root signatures, [`query`] query heaps,
//! [`signature`] command signatures, [`pipeline`] pipeline states,
//! [`frame`] frame pacing, [`object`] what all console graphics objects
//! share, [`console`] which console model the title sees. Planned:
//! `present` (swap chain).

mod submitzones;
mod submitahead;
pub mod framewaits;
#[cfg(feature = "aftermath")]
mod aftermath;
mod allocators;
mod askwhy;
mod texheap;
mod barriers;
mod byteviews;
mod cullfirst;
mod hairtables;
pub(crate) mod nvapi;
pub mod nvprofile;
mod pix;
mod made;
mod heaps;
mod refill;
mod sparse;
pub mod cardmem;
mod hostmem;
mod poolheap;
mod ownedslab;
mod directslab;
pub mod heapfeed;
/// What ends the host's render passes, counted.
#[cfg(feature = "diagnostics")]
mod passes;
pub mod pager;
pub mod pieces;
/// Streamed mip levels on the card, under handles (in the title's memory's place).
pub mod mips;
pub mod ripsample;
mod detile_gpu;
mod bufobj;
/// The title's freed view slots, held back from its pool while lists in flight can name them.
pub mod slotfree;
/// Diagnostics: what each host descriptor shows, and those that show a destroyed object.
mod shows;
/// Diagnostics: the slots a material's texture-index table names, by what each names.
#[cfg(feature = "diagnostics")]
pub mod tableslots;
pub mod bvh;
pub mod dlss;
pub mod dlssfg;
pub mod framewarp;
pub mod rr;
pub(crate) mod mip_bias;
pub mod ffx;
pub mod fsr;
pub mod xess;
pub mod xefg;
mod fsrfg;
pub mod capture;
mod ftbin;
pub mod console;
pub mod copyback;
#[cfg(feature = "diagnostics")]
mod constcheck;
#[cfg(feature = "diagnostics")]
pub mod passrec;
#[cfg(feature = "diagnostics")]
mod copystat;
/// The diagnostics build's counting allocator, for the binary to wrap its
/// own in.
#[cfg(feature = "diagnostics")]
pub use copystat::Counting;
pub mod descriptor;
pub mod device;
mod draw;

/// Night-windows state word (`larp_shader::emit::USER_WINDOW_NIGHT`): lit-room share in bits `17..=23`.
const WINDOWS_LIT: u32 = 15 << 17;
/// Same bits when the option is off (keeps the title's original windows).
const WINDOWS_OFF: u32 = larp_shader::emit::WINDOWS_OFF << 17;
pub(crate) static WINDOW_NIGHT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(WINDOWS_OFF);
static NIGHT_WINDOWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Enables or disables the experimental `night_windows` room-lighting option.
pub fn ask_night_windows(on: bool) {
    NIGHT_WINDOWS.store(on, std::sync::atomic::Ordering::Relaxed);
    if !on {
        WINDOW_NIGHT.store(WINDOWS_OFF, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether `night_windows` is currently active.
pub fn night_windows() -> bool {
    NIGHT_WINDOWS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Updates the evening seed (bits `0..=16`) and distant-window blend (`24..=31`) from the title's clock.
pub fn set_window_night(night: u32) {
    WINDOW_NIGHT.store(window_word(night_windows(), night), std::sync::atomic::Ordering::Relaxed);
}

fn window_word(on: bool, night: u32) -> u32 {
    if on { (night & 0xff01_ffff) | WINDOWS_LIT } else { WINDOWS_OFF }
}

#[cfg(test)]
#[test]
fn night_windows_leave_titles_own_while_off() {
    assert_eq!((window_word(false, 0xff01_ffff) >> 17) & 0x7f, larp_shader::emit::WINDOWS_OFF);
    assert_eq!(window_word(true, 0x80ff_ffff), 0x8001_ffff | (15 << 17));
}
mod drivercache;
pub mod dxgi;
pub mod fence;
pub mod frame;
pub mod hdr;
mod finals;
pub mod cardzones;
mod fillclose;
mod formatviews;
mod halves;
mod host;
mod indirect;
mod mesh_emu;
pub mod list;
#[cfg(feature = "diagnostics")]
mod loopreport;
pub mod object;
pub mod overlay;
mod perf_flags;
pub mod pipeline;
mod primitive;
pub mod query;
pub mod queue;
mod queues;
pub mod reflex;
pub mod streamline;
pub mod regions;
pub(crate) mod vrs;
mod residency;
pub mod resource;
pub mod root;
pub mod rootsize;
mod renderopt;
mod rt;
mod sampler;
pub mod shader_cache;
pub mod shader_replace;
pub mod sharpen;
mod memory;
mod shadow;
mod safecopy;
mod staging;
mod ambient;
#[cfg(feature = "diagnostics")]
mod nullviews;
#[cfg(feature = "diagnostics")]
mod skinstat;
pub mod signature;
pub mod texevents;
#[cfg(feature = "diagnostics")]
mod pickwatch;
#[cfg(feature = "diagnostics")]
mod texlevels;
mod texture;
mod titleviews;
mod planes;
mod stall;
pub mod streamed;
pub mod tablefill;
mod vmcalls;
mod watch;
pub mod wcheap;
pub mod wcdemand;
#[cfg(feature = "diagnostics")]
mod writers;

pub use host::{
    alt_enter, ask_display_mode, closes_game_window, display_mode_status, on_background_thread,
    on_every_report, on_failure, on_frame_thread, on_report, on_window_gone, on_window_input,
    set_frame_threads, window_input,
};
pub use hostmem::title_wc_heap;
pub use titleviews::title_memory_view;
/// For the runtime's changes of mapping (`larp-hle` xmem): `f`, a call
/// that maps (`unmap` false) or takes away (true) a view of title memory,
/// timed with our own memory-map calls in diagnostics builds.
pub fn mapping_call<T>(unmap: bool, f: impl FnOnce() -> T) -> T {
    let _zone = if unmap {
        larp_tracy::zone!("title memory: unmap a view")
    } else {
        larp_tracy::zone!("title memory: map a view")
    };
    vmcalls::timed(f, |_| if unmap { vmcalls::Vm::Unmap } else { vmcalls::Vm::Map })
}
/// The runtime's memory-map calls other than mapping a view into a
/// placeholder and taking one away ([`mapping_call`]).
#[derive(Clone, Copy)]
pub enum MappingCall {
    /// Splitting a placeholder around a range before mapping a view there,
    /// or joining the placeholders a range lies over.
    Split,
}
/// For the runtime's other memory-map calls: `f`, a call of kind `kind`,
/// timed with our own memory-map calls in diagnostics builds; `ok` says
/// whether it did what it was asked (a split that failed is counted apart).
pub fn mapping_call_of<T>(kind: MappingCall, f: impl FnOnce() -> T, ok: impl FnOnce(&T) -> bool) -> T {
    let _zone = match kind {
        MappingCall::Split => larp_tracy::zone!("title memory: split a placeholder"),
    };
    vmcalls::timed(f, |r| match kind {
        MappingCall::Split if ok(r) => vmcalls::Vm::Split,
        MappingCall::Split => vmcalls::Vm::SplitFailed,
    })
}
/// Diagnostics, for the runtime's changes of mapping: counts `n` under
/// `what` (0 scattered mappings, 1 their pages, 2 their runs of addresses
/// that follow one another, 3 pages mapped where they are shown already,
/// 4 placeholder splits not made as the range was known to be one
/// placeholder, 5 of those mappings failing all the same).
pub fn mapping_note(what: usize, n: u64) {
    #[cfg(feature = "diagnostics")]
    vmcalls::mapping_note(what, n);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (what, n);
}
/// Where a change of title memory's mapping comes from ([`mapping_change`]).
#[derive(Clone, Copy)]
pub enum MappingOrigin {
    /// `XMemMapPhysicalPages` called by `XMemMapPhysicalPagesScatter`, page
    /// by page.
    Scatter,
    /// `XMemMapPhysicalPages` called by the title, returning to `at`; the
    /// title's image is at `image` (0 unknown).
    Title { at: usize, image: usize },
}
/// Diagnostics: one change of title memory's mapping from `origin`, mapping
/// (`map`) or clearing `pages` pages.
pub fn mapping_change(origin: MappingOrigin, map: bool, pages: u64) {
    #[cfg(feature = "diagnostics")]
    vmcalls::mapping_change(origin, map, pages);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (origin, map, pages);
}
pub use watch::{
    ViewShort, kernel_write_begins, kernel_wrote, title_memory_reading, title_memory_remapped,
    title_memory_remapping,
    title_memory_view_again, title_memory_view_call, title_memory_view_cut, title_memory_view_short,
};

pub(crate) fn remono_env(canonical: &str, legacy: Option<&str>) -> Option<String> {
    std::env::var(canonical)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            legacy
                .and_then(|k| std::env::var(k).ok())
                .filter(|v| !v.trim().is_empty())
        })
}

pub(crate) fn remono_enabled_by_default(canonical: &str, legacy: Option<&str>) -> bool {
    !remono_env(canonical, legacy).is_some_and(|value| {
        let value = value.trim();
        value == "0"
            || value.eq_ignore_ascii_case("off")
            || value.eq_ignore_ascii_case("false")
            || value.eq_ignore_ascii_case("no")
    })
}

pub(crate) fn enabled_by_default(name: &str) -> bool {
    remono_enabled_by_default(name, None)
}

/// True when host ray tracing is currently disabled (e.g. `LARP_RT=off` or non-RT GPU).
pub fn rt_off() -> bool {
    rt::off()
}

/// The identity of the shader translator's sources (the translation cache's
/// uild without the host's probed limits), for a launcher that records
/// which build prepared the shader cache. It changes with the translator.
pub fn translator_source_id() -> String {
    let mut hash = blake3::Hasher::new();
    for source in larp_shader::sources().iter().copied().chain([include_str!("shader_cache.rs")]) {
        hash.update(&(source.len() as u64).to_le_bytes());
        hash.update(source.as_bytes());
    }
    hash.finalize().to_hex()[..32].to_owned()
}