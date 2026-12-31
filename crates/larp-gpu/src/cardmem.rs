//! The card's memory as one budget for the whole layer: what the system
//! allows, what the layer aims to stay under, and what each pool may be
//! asked to give up for it.
//!
//! The system accounts a budget of the card's own memory to the process and
//! does not refuse what goes past it: it moves the excess to the PC's
//! memory, the card then reads it from there, and frames take seconds until
//! the device is removed (two release runs on a card with a budget of
//! 7.1 GB, as a Series S: 11.8 and 13.6 GB in use at the removal). Nothing
//! of the title's sizes itself by the host's card (its budgets are constants
//! by console), so the bound is the layer's to keep. `crate::hostmem` is
//! the account of what each pool holds; this module is what is done with it.
//!
//! **The figures.** The system's budget and use ([`figures`]) are asked once
//! a frame and held: every reader in a frame goes by the same figures, and
//! a copy made on a title thread costs no call into the system. The launch
//! may name a lower budget (`larp run --card-budget`, [`ask`]): for a
//! card other programs share, and for a run on a large card that is to
//! behave as a small one.
//!
//! **The target** is the budget less a margin ([`Figures::target`]): the
//! system's budget moves by hundreds of MB while a title runs, and what no
//! pool names (the runtime's and the driver's own) grows with it. The layer
//! aims to keep the use at or under the target.
//!
//! **The classes.** A pool is of one class ([`Class`]), which says what is
//! done with it when the use nears the target, in this order:
//! - a cache is dropped (the kept mip textures, `crate::mips` `Store::trim`;
//!   free space of the layer's heaps);
//! - what can be placed in the PC's memory instead is placed there
//!   ([`may_place`], asked when a copy is made);
//! - the title's own demand is left to the title, which bounds it by its
//!   stream budget: that budget stepped down while the world ran had the
//!   title retry refused loads tens of thousands of times a frame and shed
//!   slowly, so nothing here moves it; the player can ask for coarser
//!   streamed textures (the texture detail, [`ask_texture_drop`]), and the
//!   streaming pressure ([`Pressure`]) thins far textures first while the
//!   pool refuses or the card is past its target, which the title then
//!   streams by its own level choice;
//! - the rest is required and is never refused.
//!
//! What was given up is counted in every build and said with the account's
//! line ([`line`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

pub(crate) mod governor;
pub(crate) mod placeline;
pub(crate) mod trim;

pub use trim::register_ram_relief;

/// What may be done with a pool's memory when the use nears the target
/// (module comment), in the order it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// Held to save work, made again from what the title or the layer still
    /// has: dropped first.
    Cache = 0,
    /// On the card for speed, with a variant in the PC's memory.
    Placeable,
    /// What the title streams, bounded by its own stream budget.
    TitleDemand,
    /// What the title's frame cannot do without.
    Required,
}

/// Every class, in [`Class`]'s order, with its name in the line.
pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

/// The class of `pool`'s memory on the card. The streamed textures are two
/// classes in one pool: the kept ones are a cache, counted apart by the
/// caller (`crate::mips::kept_bytes`).
pub(crate) fn class(pool: Pool) -> Class {
    match pool {
        Pool::Streamed | Pool::Geometry => Class::TitleDemand,
        Pool::Copies | Pool::Bind => Class::Placeable,
        Pool::Textures
        | Pool::FedHeap
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::Sharpen
        | Pool::RayReconstruction
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics
        | Pool::AliasPool => Class::Required,
    }
}

/// The budget the launch asked for, in bytes; 0: the system's.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The launch names a budget of the card's memory (`larp run
/// --card-budget`), in bytes: it takes the place of the system's where it
/// is lower. Call before the title runs.
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!("card memory: budget {} MB (--card-budget); the lower of it and the system's holds", b >> 20);
    }
}

/// The card's memory as the layer goes by it, in bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Figures {
    /// The budget: the system's, or the launch's where that is lower.
    pub(crate) budget: u64,
    /// The system's own budget.
    pub(crate) system: u64,
    /// The card's own memory in use, by the system's count.
    pub(crate) used: u64,
}

impl Figures {
    /// What the layer aims to stay under: the budget less a thirty-second
    /// of it, at least [`MARGIN_LEAST`].
    /// - On 4 GB-class cards (`< 5 GiB`) with Frame Generation active, reserves
    ///   an extra [`ULTRA_TIGHT_FG_EXTRA_MARGIN`] (`256 MiB`).
    /// - On 6-8 GB-class cards (`5..10 GiB`) with Frame Generation active, reserves
    ///   an extra [`EIGHT_GB_FG_EXTRA_MARGIN`] (`192 MiB`, `LARP_8GB_FG_MARGIN=0`
    ///   opts out) so FG swapchain/optical-flow allocations do not push VRAM past
    ///   target into `level=2` streaming thrash and `gpu_wait` hitches.
    /// - On 10-18 GiB cards with DLSS 5 Neural Rendering active, reserves an extra
    ///   [`NR_EXTRA_MARGIN`] (`384 MiB`) to offset unpooled NGX model VRAM and
    ///   keep 4K + RR + NR + FG out of Shared VRAM spill.
    pub(crate) fn target_for_mode(budget: u64, fg_active: bool, nr_active: bool) -> u64 {
        let base = (budget / 32).max(MARGIN_LEAST);
        let mut margin = base;
        if budget > 0 && budget < (5 << 30) && fg_active {
            margin = margin.saturating_add(ULTRA_TIGHT_FG_EXTRA_MARGIN);
        } else if budget >= (5 << 30) && budget < SHARE_UNDER && fg_active && eight_gb_fg_margin_on() {
            margin = margin.saturating_add(EIGHT_GB_FG_EXTRA_MARGIN);
        } else if budget >= SHARE_UNDER && budget <= (18 << 30) && nr_active {
            margin = margin.saturating_add(NR_EXTRA_MARGIN);
        }
        budget.saturating_sub(margin)
    }

    pub(crate) fn target_for(budget: u64, fg_active: bool) -> u64 {
        Self::target_for_mode(budget, fg_active, false)
    }

    /// What the layer aims to stay under: the budget less a thirty-second
    /// of it, at least [`MARGIN_LEAST`].
    /// (upstream PR #5691.)
    pub(crate) fn target(&self) -> u64 {
        Self::target_for_mode(self.budget, fg_pressure_for(self.budget), crate::dlss::nr::asked())
    }

    /// Respect a lower launch budget. A zero DXGI budget gives no usable limit.
    pub(crate) fn over_budget(&self) -> bool {
        self.budget != 0 && self.used > self.budget
    }

    /// Keep the nearest band whole within the margin. Past the budget, allow
    /// both near-band drops even without refusals.
    fn pressure_floor(&self) -> u32 {
        if self.over_budget() {
            MOST_PRESSURE
        } else if self.budget != 0 && self.used > self.target() {
            CARD_OVER_MOST
        } else {
            0
        }
    }

    /// The free space the streamed textures' heaps are held at while the
    /// use is near the target (`crate::mips` `Store::trim`): what the
    /// textures of the next frames take with no heap made. A sixteenth of
    /// the budget, between [`RESERVE_LEAST`] and [`RESERVE_MOST`].
    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }
}

/// The least margin between the budget and the target. (A sixteenth of the
/// budget, at least 256 MB, held a 6 GB card at 4.7-4.8 GB of a budget of
/// 5226 MB that never moved, with streamed textures thinned for want of
/// room.)
/// (upstream PR #5691.)
const MARGIN_LEAST: u64 = 160 << 20;
/// Extra target margin on 4 GB-class cards (`< 5 GiB`) when Frame Generation is active.
const ULTRA_TIGHT_FG_EXTRA_MARGIN: u64 = 256 << 20;
/// Extra target margin on 6-8 GB-class cards (`5..10 GiB`) when Frame Generation is active.
const EIGHT_GB_FG_EXTRA_MARGIN: u64 = 192 << 20;
/// Extra target margin on 10-18 GiB cards when DLSS 5 Neural Rendering is active.
const NR_EXTRA_MARGIN: u64 = 384 << 20;

fn eight_gb_fg_margin_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::enabled_by_default("LARP_8GB_FG_MARGIN"))
}
/// The bounds of [`Figures::reserve`].
const RESERVE_LEAST: u64 = 256 << 20;
const RESERVE_MOST: u64 = 1 << 30;

/// How long figures are held when no frame begins (a load).
const HELD: Duration = Duration::from_millis(50);

/// The last look at the system: the frame and the time of it, what it
/// gave, the bytes of the streamed textures' heaps, and the lock-free
/// non-streamed card pools' bytes then (so multi-hundred-MiB world-load
/// bursts between DXGI samples are counted immediately).
struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
    non_streamed: u64,
    placed: u64,
}

static LOOK: Mutex<Look> = Mutex::new(Look { frame: 0, at: None, figures: None, heaps: 0, non_streamed: 0, placed: 0 });

/// The figures of this frame and the streamed textures' heaps' bytes at the
/// look that gave them; the system is asked at the first call of a frame
/// (and after [`HELD`] where none begins). `None`: the system reports none.
fn look() -> (Option<Figures>, u64) {
    // Enforce global lock order (`HOST` before `LOOK`) so `host::create()` never
    // runs while `LOOK` is held.
    let _ = crate::host::host();
    let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut l);
    (l.figures, l.heaps)
}

/// Live figures adding any layer card allocations (both non-streamed pools
/// like `Copies`/`Textures` and streamed `texheap` growth) made since the
/// last DXGI sample, preventing world-load allocation bursts from overshooting
/// a 4 GB card's DXGI budget before the next sample.
fn live_figures() -> Option<Figures> {
    let _ = crate::host::host();
    let (f, heaps_at, non_streamed_at, placed) = {
        let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        refresh_look(&mut l);
        (l.figures?, l.heaps, l.non_streamed, l.placed)
    };
    let non_streamed_delta = crate::hostmem::card_non_streamed_bytes().saturating_sub(non_streamed_at);
    let streamed_delta = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(heaps_at));
    let used = f.used.saturating_add(non_streamed_delta.max(placed)).saturating_add(streamed_delta);
    Some(Figures { used, ..f })
}

fn refresh_look(l: &mut Look) {
    let frame = crate::frame::current();
    if l.at.is_some_and(|at| l.frame == frame && at.elapsed() < HELD) {
        return;
    }
    l.figures = fresh_figures();
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    l.non_streamed = crate::hostmem::card_non_streamed_bytes();
    l.placed = 0;
    (l.frame, l.at) = (frame, Some(Instant::now()));
    add(LOOKS, 1);
    if l.figures.is_some_and(|f| f.used > f.target()) {
        add(LOOKS_OVER, 1);
    }
}

/// Sample after a large allocation without resetting this frame's placement accounting.
pub(crate) fn fresh_figures() -> Option<Figures> {
    let asked = ASKED.load(Relaxed);
    crate::host::host().and_then(|h| h.video_memory()).map(|[system, used, ..]| Figures {
        budget: if asked == 0 { system } else { system.min(asked) },
        system,
        used,
    })
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    look().0
}

/// The texture detail the player asked for (`larp_game` `settings.rs`
/// `Target::TextureDetail`): how many levels below the title's choice every
/// streamed texture is asked for, 0 to 2. The title's own band choice is
/// replaced whole by one that takes this many bands off its answer
/// (`apps/larp` `hooks.rs` `stream_band`); the title then drops the
/// levels through its own jobs and sets its own views. Textures loaded
/// whole with their resource have no bands and keep every level.
static TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);

/// Whether the title's band choice is the layer's (`stream_band` placed).
static TEXTURE_DROP_PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The player's texture detail: `levels` below the title's choice.
pub fn ask_texture_drop(levels: u32) {
    let levels = levels.min(MOST_TEXTURE_DROP);
    if TEXTURE_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: streamed textures {levels} levels below the title's choice");
    }
}

/// The most levels [`ask_texture_drop`] takes: the bands are four, and the
/// coarsest stays.
const MOST_TEXTURE_DROP: u32 = 2;

/// The levels below the title's choice; read at every band the title
/// chooses.
pub fn texture_drop() -> u32 {
    TEXTURE_DROP.load(Relaxed) as u32
}

/// The levels below the title's choice for a texture the title put in
/// `band` (0 the coarsest, 3 the finest and nearest): the player's texture
/// detail, or the streaming pressure's where that asks for more
/// ([`Pressure`]). Called at every band the title chooses; the pressure is
/// stepped by the frame ([`pressure_tick`]), not here: the title chooses
/// bands only when it looks at a texture again, which may be seldom.
/// (upstream PR #5691.)
pub fn band_drop(band: u32) -> u32 {
    BAND_CALLS.fetch_add(1, Relaxed);
    texture_drop().max(adaptive_drop(PRESSURE_LEVEL.load(Relaxed) as u32, band))
}

/// Bands chosen since the start, for the pressure's periodic line.
static BAND_CALLS: AtomicU64 = AtomicU64::new(0);

/// The levels the streaming pressure `level` takes off a texture in `band`:
/// the farthest bands first, the nearest last, so what is in front of the
/// camera keeps its detail longest.
///
/// | level | bands 0-1 (far) | band 2 | band 3 (near) |
/// |-------|-----------------|--------|---------------|
/// | 0     | 0               | 0      | 0             |
/// | 1     | 1               | 0      | 0             |
/// | 2     | 1               | 1      | 0             |
/// | 3     | 2               | 1      | 1             |
/// | 4     | 2               | 2      | 2             |
/// (upstream PR #5691.)
pub(crate) fn adaptive_drop(level: u32, band: u32) -> u32 {
    let far = band <= 1;
    match level {
        0 => 0,
        1 => u32::from(far),
        2 => u32::from(band <= 2),
        3 => 1 + u32::from(far),
        _ => MOST_TEXTURE_DROP,
    }
}

/// The streaming pressure: how far the streamed textures are thinned below
/// the title's choice, by distance ([`adaptive_drop`]), so the title's
/// streamed pool and the card hold what is near and needed now.
///
/// The title's streaming is sized for a console's memory. On a small card
/// its pool fills, and the title then retries the loads refused at the
/// pool's budget without end: tens of millions of refusals a minute, each
/// under its pager's lock, the CPU spent on them and the refused models
/// (roads, faces) and their lighting left out (#3080). Thinning far textures
/// gives that room back to what is near, which the title then streams by its
/// own jobs; its own priorities and prefetch by motion stay its own.
///
/// Stepped once a frame: up one level after [`RAISE_FRAMES`] frames in a row
/// with refusals the elastic budget cannot absorb or below the card's
/// [pressure floor](Figures::pressure_floor). Down one after a calm of
/// [`LOWER_FRAMES`] frames (no refusals, the pool under nine tenths of its
/// budget, pressure above the card's floor), the calm
/// asked for doubling each time a lowering is undone soon after
/// ([`BOUNCE_FRAMES`]), up to [`MOST_BOUNCES`] doublings. A card with room
/// stays at level 0: nothing changes there.
/// (upstream PR #5691.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pressure {
    pub(crate) level: u32,
    /// Frames in a row under pressure, and calm.
    hot: u32,
    calm: u32,
    /// Lowerings undone soon after, which lengthen the calm asked for.
    bounces: u32,
    /// Frames since the last lowering (saturating).
    since_lower: u32,
}

/// One frame's figures for [`Pressure::step`].
/// (upstream PR #5691.)
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    /// Refusals remaining after accounting for an increase in the pool budget.
    pub(crate) refused: u64,
    /// The pool's use in thousandths of its budget.
    pub(crate) pool_milli: u64,
    /// The level the card alone asks for, or zero without a usable budget.
    pub(crate) card_floor: u32,
}

pub(crate) const MOST_PRESSURE: u32 = 4;
/// The most the card past its target but within budget asks for (far and middle
/// bands thinned, the nearest whole).
const CARD_OVER_MOST: u32 = 2;
const RAISE_FRAMES: u32 = 8;
const LOWER_FRAMES: u32 = 450;
const BOUNCE_FRAMES: u32 = 300;
const MOST_BOUNCES: u32 = 3;

impl Default for Pressure {
    fn default() -> Self {
        Self::NEW
    }
}

impl Pressure {
    /// At level 0, with no lowering behind it.
    const NEW: Pressure = Pressure { level: 0, hot: 0, calm: 0, bounces: 0, since_lower: u32::MAX };

    /// Steps by one frame's figures; the new level if it changed.
    pub(crate) fn step(&mut self, s: Sample) -> Option<u32> {
        self.since_lower = self.since_lower.saturating_add(1);
        // Use the same floor for raising and recovery. A return to the
        // margin allows levels 4 and 3 to unwind while still holding 2.
        let floor = if s.refused > 0 { MOST_PRESSURE } else { s.card_floor };
        if self.level < floor {
            self.calm = 0;
            self.hot += 1;
            if self.hot >= RAISE_FRAMES {
                self.hot = 0;
                if self.since_lower <= BOUNCE_FRAMES {
                    self.bounces = (self.bounces + 1).min(MOST_BOUNCES);
                }
                self.level += 1;
                return Some(self.level);
            }
            return None;
        }
        self.hot = 0;
        if s.pool_milli >= 900 || self.level == floor {
            self.calm = 0;
            return None;
        }
        self.calm += 1;
        if self.level > 0 && self.calm >= LOWER_FRAMES << self.bounces {
            self.calm = 0;
            self.level -= 1;
            self.since_lower = 0;
            if self.level == 0 {
                self.bounces = self.bounces.saturating_sub(1);
            }
            return Some(self.level);
        }
        None
    }
}

/// [`Pressure::level`], read at every band.
static PRESSURE_LEVEL: AtomicU64 = AtomicU64::new(0);
/// The frame the pressure was last stepped in.
static PRESSURE_FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
/// The pressure, cumulative refusal counts and observations since the last summary.
static PRESSURE: Mutex<(Pressure, Refusals, BudgetWindow)> =
    Mutex::new((Pressure::NEW, Refusals { budget: 0, space: 0 }, BudgetWindow::EMPTY));

/// A brief spike or budget cut can be gone by the next summary (#1236, #1239).
/// Adapted from hodenbaer's reMono #1201 (1d8e69f1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BudgetWindow {
    samples: u64,
    over_target: u64,
    at_budget: u64,
    min_headroom_mb: Option<i64>,
    refused: u64,
}

impl BudgetWindow {
    const EMPTY: Self = Self { samples: 0, over_target: 0, at_budget: 0, min_headroom_mb: None, refused: 0 };

    fn observe(&mut self, frame: u64, card: Option<Figures>, refused: u64) -> Option<(Figures, Self)> {
        // Count all pool refusals, including ones the elastic budget can absorb.
        // Keep the interval if DXGI has no usable budget on the summary frame.
        self.refused = self.refused.saturating_add(refused);
        let f = card.filter(|f| f.budget != 0)?;
        self.samples += 1;
        self.over_target += u64::from(f.used > f.target());
        self.at_budget += u64::from(f.used >= f.budget);
        // Pair usage with this sample's effective budget. Subtract before
        // rounding down to MiB so even a one-byte overrun stays negative.
        let room = ((i128::from(f.budget) - i128::from(f.used)) >> 20) as i64;
        self.min_headroom_mb = Some(self.min_headroom_mb.map_or(room, |min| min.min(room)));
        frame.is_multiple_of(SUMMARY_FRAMES).then(|| (f, std::mem::replace(self, Self::EMPTY)))
    }
}

#[derive(Default)]
struct Refusals {
    budget: u64,
    space: u64,
}

impl Refusals {
    // The same budget delta drives the elastic step and its pressure decision.
    fn sample(&mut self, budget: u64, space: u64) -> Self {
        let delta = Self { budget: budget.saturating_sub(self.budget), space: space.saturating_sub(self.space) };
        *self = Self { budget, space };
        delta
    }
}

/// A budget refusal while the pool is growing can be retried with more room.
/// An allocation that did not fit the arena still needs relief. Use the actual
/// increase, including the last step to the ceiling (adapted from Ki4o112's
/// reMono #1174 and #1199 for #962).
fn shortage(refused: u64, space: u64, budget: u64, next_budget: Option<u64>) -> u64 {
    if next_budget.is_some_and(|next| next > budget) { space } else { refused }
}

/// Steps the pressure once for the title's frame `frame`; called as the
/// frame begins (`crate::frame`). A second call for the same frame does
/// nothing.
/// (upstream PR #5691: compaction cadence hook.)
pub(crate) fn pressure_tick(frame: u64) {
    let last = PRESSURE_FRAME.load(Relaxed);
    if last == frame || PRESSURE_FRAME.compare_exchange(last, frame, Relaxed, Relaxed).is_err() {
        return;
    }
    trim::start();
    let card = figures();
    governor::frame(Instant::now(), card);
    // Only this function accesses PRESSURE, always by try_lock. Serialize
    // the sample and elastic step so two ticks cannot consume the same event.
    let Ok(mut g) = PRESSURE.try_lock() else { return };
    let Some((budget_total, space_total, used, budget)) = crate::pager::pressure_sample() else { return };
    let (p, seen, window) = &mut *g;
    let delta = seen.sample(budget_total, space_total);
    let refused = delta.budget.saturating_add(delta.space);
    let next_budget = card.and_then(|f| {
        crate::pager::elastic_tick(f.used, f.budget, texture_heap_room(), f.target(), delta.budget)
    });
    let card_floor = card.as_ref().map_or(0, Figures::pressure_floor);
    let pool_milli = if budget == 0 { 0 } else { (u128::from(used) * 1000 / u128::from(budget)) as u64 };
    let shortage = shortage(refused, delta.space, budget, next_budget);
    if let Some(level) = p.step(Sample { refused: shortage, pool_milli, card_floor }) {
        PRESSURE_LEVEL.store(u64::from(level), Relaxed);
        if level > 0 {
            trim::wake();
        }
        tracing::info!(
            level,
            pool_mb = used >> 20,
            budget_mb = budget >> 20,
            refused,
            shortage,
            card_over = card_floor != 0,
            card_over_budget = card_floor == MOST_PRESSURE,
            "streaming pressure: far streamed textures thinned to level {level} of {MOST_PRESSURE} (0: as the title \
             chooses); the nearest keep their detail longest"
        );
    }
    if let Some((f, interval)) = window.observe(frame, card, refused) {
        let level = p.level;
        drop(g);
        summary(level, used, budget, refused, f, interval);
    }
}

/// Free space in the texture heaps the pool's next textures are placed in,
/// less one heap (the allocator keeps one empty): room under the card's
/// target for the elastic budget (`crate::pager`).
/// (upstream PR #5691.)
fn texture_heap_room() -> u64 {
    crate::texheap::bytes().map_or(0, |[heaps, taken]| {
        heaps.saturating_sub(taken).saturating_sub(crate::texheap::block())
    })
}

/// Frames between two [`summary`] lines (about half a minute at 30).
const SUMMARY_FRAMES: u64 = 900;

// Sample host memory only for the periodic summary. Missing counters must not
// look like zero headroom when a query is unsupported.
#[cfg(windows)]
fn host_memory_mb() -> [Option<u64>; 4] {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut process = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let mut system = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: our current process and two writable structures of the declared sizes.
    let process_ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut process, process.cb) } != 0;
    // SAFETY: dwLength names the size of the provided output structure.
    let system_ok = unsafe { GlobalMemoryStatusEx(&mut system) } != 0;
    [
        process_ok.then_some(process.WorkingSetSize as u64 >> 20),
        process_ok.then_some(process.PagefileUsage as u64 >> 20),
        system_ok.then_some(system.ullAvailPhys >> 20),
        system_ok.then_some(system.ullAvailPageFile >> 20),
    ]
}

/// The card's memory in one line, in every build: the use against the
/// budget and target, the streamed textures' heaps and what they hold, the
/// compaction (`crate::mips` `compact`), the pool and the pressure. The
/// figures a run on a small card is judged by.
/// (upstream PR #5691.)
fn summary(level: u32, pool: u64, pool_budget: u64, refused: u64, f: Figures, interval: BudgetWindow) {
    let mb = |b: u64| b >> 20;
    let (heaps, taken) = crate::texheap::blocks()
        .zip(crate::texheap::bytes())
        .map_or((0, 0), |([_, pooled, all], [_, taken])| (pooled, taken.saturating_sub(all.saturating_sub(pooled))));
    let [moved, moved_bytes, dropped, no_room] = crate::mips::compacted();
    let a = crate::hostmem::now();
    let pools = a
        .largest(crate::hostmem::Place::Card)
        .iter()
        .map(|(pool, bytes)| format!("{pool:?} {}", mb(*bytes)))
        .collect::<Vec<_>>()
        .join(", ");
    let free = mb(a.free[crate::hostmem::Place::Card as usize]);
    #[cfg(windows)]
    let [ram_mb, committed_mb, pc_ram_free_mb, pc_commit_free_mb] = host_memory_mb();
    #[cfg(not(windows))]
    let [ram_mb, committed_mb, pc_ram_free_mb, pc_commit_free_mb] = [None::<u64>; 4];
    let shared_mb = crate::host::host()
        .and_then(|h| h.video_memory())
        .map_or(0, |v| mb(v[3]));
    let wddm = governor::line().unwrap_or_default();
    let geometry_l1_mb = mb(crate::hostmem::card_pool_bytes(Pool::Geometry));
    let geometry_l0_mb = mb(crate::hostmem::pc_pool_bytes(Pool::Geometry));
    let copies_l1_mb = mb(crate::hostmem::card_pool_bytes(Pool::Copies));
    let copies_l0_mb = mb(crate::hostmem::pc_pool_bytes(Pool::Copies));
    let streamed_l0_mb = mb(crate::texheap::l0_bytes());
    let physical_tier = physical_vram_tier_for(f.budget).label();
    let fg_requested = crate::dlssfg::requested();
    let fg_active = fg_pressure_for(f.budget);
    tracing::info!(
        pools = %pools,
        ram_mb,
        committed_mb,
        pc_ram_free_mb,
        pc_commit_free_mb,
        free_in_layer_heaps_mb = free,
        card_mb = mb(f.used),
        shared_mb,
        budget_mb = mb(f.budget),
        target_mb = mb(f.target()),
        physical_tier,
        fg_requested,
        fg_active,
        geometry_l1_mb,
        geometry_l0_mb,
        copies_l1_mb,
        copies_l0_mb,
        streamed_l0_mb,
        budget_samples = interval.samples,
        over_target_samples = interval.over_target,
        at_budget_samples = interval.at_budget,
        min_headroom_mb = interval.min_headroom_mb,
        window_refused = interval.refused,
        heaps_mb = mb(heaps),
        taken_mb = mb(taken),
        kept_mb = mb(crate::mips::kept_bytes()),
        moved,
        moved_mb = mb(moved_bytes),
        dropped,
        no_room,
        pool_mb = mb(pool),
        pool_budget_mb = mb(pool_budget),
        refused,
        level,
        wddm = %wddm,
        // (Each host pipeline's code lies in the card's memory in no pool:
        // what the driver holds grows with them.)
        pipelines = { let [made, loaded, ..] = crate::pipeline::host_counts(); made + loaded },
        "card memory summary"
    );
}

/// The streaming pressure's level now, for the menu and the panel.
/// (upstream PR #5691.)
pub fn pressure_level() -> u32 {
    PRESSURE_LEVEL.load(Relaxed) as u32
}

/// The title's band choice is the layer's: [`ask_texture_drop`] reaches it.
pub fn texture_drop_placed() {
    TEXTURE_DROP_PLACED.store(true, Relaxed);
}

/// The texture detail's line for the menu: empty when it takes effect.
pub fn texture_drop_status() -> String {
    if TEXTURE_DROP_PLACED.load(Relaxed) {
        String::new()
    } else {
        "not in effect: the title's band choice is not the layer's on this build".to_owned()
    }
}

/// Whether the streamed textures' heaps may grow by `bytes`: the live use
/// (including any card heap growth since the frame's look) stays at or under
/// the target. With no figures, they may.
pub(crate) fn may_grow(bytes: u64) -> bool {
    let Some(f) = live_figures() else { return true };
    f.used.saturating_add(bytes) <= f.target()
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under four fifths of the budget ([`placement_cap`]). Copies are made as
/// the world loads, before its textures and targets are on the card: the
/// fifth is theirs.
/// With no figures, it may. What was allowed since the frame's look is
/// counted with the use: a load makes many copies between two looks.
pub(crate) fn may_place(bytes: u64) -> bool {
    let _ = crate::host::host();
    let mut look = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut look);
    let Some(f) = look.figures else { return true };
    if bytes > placement_room_since(f, look.placed, upscaler_on_for(f.budget)) {
        return false;
    }
    look.placed += bytes;
    true
}

fn placement_room_since(f: Figures, placed: u64, upscaler: bool) -> u64 {
    placement_cap(f.budget, upscaler).saturating_sub(f.used.saturating_add(placed))
}

/// What the copies leave on a card under [`SHARE_UNDER`] for Ray
/// Reconstruction or frame generation, past the fifth: their own targets
/// and input copies, and what NGX and Streamline make for themselves, which
/// no pool names. An estimate, not a measurement: at a 1440p render the
/// guides are about 100 MB and frame generation's input copies 30 to 45 MB
/// a frame held, and the runtimes' own share is not reported.
const UPSCALER_ROOM: u64 = 512 << 20;

/// The use the copies placed on the card may bring the card's to: four
/// fifths of the budget, less [`UPSCALER_ROOM`] on a card under
/// [`SHARE_UNDER`] with Ray Reconstruction or frame generation on. A copy
/// past it is placed in the PC's memory, which costs reads over the bus;
/// past the budget the system pages and the device is removed.
fn placement_cap(budget: u64, upscaler: bool) -> u64 {
    let cap = budget / 10 * 8;
    if upscaler && budget < SHARE_UNDER { cap.saturating_sub(UPSCALER_ROOM) } else { cap }
}

/// Whether Ray Reconstruction, Frame Generation, or prospective 4 GB
/// `LARP_LOW_VRAM_FG=1` reservation is active for `budget`, so takes card
/// memory of its own ([`placement_cap`]). Safe to call while `LOOK` is held.
fn upscaler_on_for(budget: u64) -> bool {
    crate::rr::ready() || fg_pressure_for(budget)
}

/// Start checking for stranded texture memory once sampled use passes the
/// copy placement cap, or sooner if the card is within 256 MiB of its target.
/// A copy can still spill earlier because [`may_place`] also counts the
/// request and placements since the sample.
pub(crate) fn compaction_threshold(f: Figures) -> u64 {
    compaction_threshold_for(f, upscaler_on_for(f.budget))
}

pub(crate) fn compaction_threshold_for(f: Figures, upscaler: bool) -> u64 {
    f.target().saturating_sub(256 << 20).min(placement_cap(f.budget, upscaler))
}

fn placement_room() -> u64 {
    let _ = crate::host::host();
    let mut look = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut look);
    look.figures.map_or(0, |f| placement_room_since(f, look.placed, upscaler_on_for(f.budget)))
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`): on a card whose
/// budget is under [`SHARE_UNDER`]. Sharing saves memory and nothing else,
/// so a card with room keeps a host copy of its own for each resource.
/// `LARP_ALIAS_SHARE=1` or `0` says it for the run, whatever the card.
pub(crate) fn share_pool() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match std::env::var("LARP_ALIAS_SHARE").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => None,
        });
    // By the first figures there are, and then for the run: the budget
    // moves while the title runs, and a pool laid out is not taken apart.
    static BY_BUDGET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_BUDGET.get() {
        Some(&share) => share,
        None => figures().is_some_and(|f| *BY_BUDGET.get_or_init(|| f.budget < SHARE_UNDER)),
    })
}

/// Whether the card's budget is under [`SHARE_UNDER`] (e.g. 8 GB GPUs),
/// independent of `LARP_ALIAS_SHARE`: used to pick smaller streamed-texture
/// pool blocks to curb heap slack and WDDM paging near the VRAM budget.
pub(crate) fn tight_budget() -> bool {
    static TIGHT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    match TIGHT.get() {
        Some(&tight) => tight,
        None => figures().is_some_and(|f| *TIGHT.get_or_init(|| f.budget < SHARE_UNDER)),
    }
}

/// Explicit `--card-budget` override in bytes (0 when unset).
pub(crate) fn asked_budget() -> u64 {
    ASKED.load(Relaxed)
}

/// Last cached DXGI figures without ever blocking or initializing D3D12
/// (used by the background `remono-vram-trim` thread).
pub(crate) fn cached_figures() -> Option<Figures> {
    LOOK.try_lock().ok()?.figures
}

/// Last cached effective card budget in bytes without ever creating a D3D12
/// host device (safe in unit tests and lock-light hot paths), falling back to
/// `--card-budget` when no DXGI sample has been taken yet.
pub(crate) fn cached_budget() -> Option<u64> {
    let cached = LOOK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .figures
        .map(|f| f.budget)
        .filter(|&b| b > 0);
    cached.or_else(|| {
        let asked = ASKED.load(Relaxed);
        (asked > 0).then_some(asked)
    })
}

/// Effective card budget in bytes (lowest of DXGI budget and `--card-budget`),
/// falling back to `--card-budget` before the first DXGI query.
pub(crate) fn effective_budget() -> Option<u64> {
    if let Some(f) = figures()
        && f.budget > 0
    {
        return Some(f.budget);
    }
    let asked = ASKED.load(Relaxed);
    (asked > 0).then_some(asked)
}

/// Opt-in 4 GB Frame Generation headroom reservation (`LARP_LOW_VRAM_FG=1`).
/// Engages FG spill thresholds prospectively before world load on 4 GB-class
/// discrete GPUs without spoofing `dlssfg::generated_each()`.
pub fn low_vram_fg_reserved() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_LOW_VRAM_FG")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"));
        if on {
            tracing::info!("card memory: LARP_LOW_VRAM_FG=1 active (prospective 4 GB Frame Generation headroom reservation)");
        }
        on
    })
}

/// Physical dedicated VRAM capacity class, kept distinct from live DXGI budget
/// fluctuations so a 6 GB card (6,029 MiB) does not flip into the 4 GB `ultra_tight`
/// branch when Windows temporarily reports a 4.7–5.0 GiB DXGI budget mid-gameplay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VramTier {
    Gb4,
    Gb6,
    Gb8,
    Gb10Plus,
}

impl VramTier {
    pub(crate) fn from_bytes(bytes: u64) -> Self {
        if bytes > 0 && bytes < (5 << 30) {
            Self::Gb4
        } else if bytes >= (5 << 30) && bytes < SIX_GB_UNDER {
            Self::Gb6
        } else if bytes >= SIX_GB_UNDER && bytes < SHARE_UNDER {
            Self::Gb8
        } else {
            Self::Gb10Plus
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Gb4 => "4gb",
            Self::Gb6 => "6gb",
            Self::Gb8 => "8gb",
            Self::Gb10Plus => "10gb+",
        }
    }
}

/// Whether `fg_pressure_for` uses actual active Frame Generation state instead
/// of the raw INI `frame_generation` request on >= 6 GB cards
/// (`LARP_REMONO_FG_ACTIVE_PRESSURE`, default ON, `=0` restores legacy behavior).
#[inline]
pub(crate) fn fg_active_pressure_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::remono_enabled_by_default("LARP_REMONO_FG_ACTIVE_PRESSURE", None))
}

/// Whether VRAM tier classification uses physical dedicated VRAM (respecting
/// explicit `--card-budget`) rather than dynamic DXGI budget dips
/// (`LARP_REMONO_PHYSICAL_VRAM_TIER`, default ON, `=0` restores live DXGI tiering).
#[inline]
pub(crate) fn physical_vram_tier_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::remono_enabled_by_default("LARP_REMONO_PHYSICAL_VRAM_TIER", None))
}

/// Whether 6 GB cards may conditionally expand `Pool::Geometry` L1 from 448/384 MiB
/// up to 768/512 MiB when live VRAM and WDDM headroom allow
/// (`LARP_REMONO_GEOMETRY_HEADROOM`, default ON, `=0` restores v1.3.11 caps).
#[inline]
pub(crate) fn geometry_headroom_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::remono_enabled_by_default("LARP_REMONO_GEOMETRY_HEADROOM", None))
}

/// Physical dedicated VRAM clamped by explicit `--card-budget` (for simulation).
pub(crate) fn physical_vram_bytes() -> u64 {
    let phys = crate::host::host().map_or(0, |h| h.adapter_memory());
    let asked = ASKED.load(Relaxed);
    match (phys, asked) {
        (0, a) => a,
        (p, 0) => p,
        (p, a) => p.min(a),
    }
}

/// Resolves the VRAM tier for `live_budget`. When `LARP_REMONO_PHYSICAL_VRAM_TIER`
/// is enabled and physical adapter VRAM is known, classifies by physical VRAM
/// (respecting `--card-budget`) rather than transient DXGI budget dips.
#[inline]
pub(crate) fn physical_vram_tier_for(live_budget: u64) -> VramTier {
    if physical_vram_tier_enabled() {
        let phys = physical_vram_bytes();
        if phys > 0 {
            return VramTier::from_bytes(phys);
        }
    }
    VramTier::from_bytes(live_budget)
}

/// Pure budget-aware check (never calls `figures()` / `LAST.lock()`, safe inside
/// `Figures::target()` while `LAST` is held): true when Frame Generation is
/// actively generating frames, or on a physical 4 GB-class (`< 5 GiB`) card when
/// `frame_generation != off` was requested or `LARP_LOW_VRAM_FG=1` is set.
#[inline]
pub(crate) fn fg_pressure_for(budget: u64) -> bool {
    if !fg_active_pressure_enabled() {
        return crate::dlssfg::generated_each() > 0
            || (budget > 0 && budget < SHARE_UNDER && crate::dlssfg::requested())
            || (budget > 0 && budget < (5 << 30) && low_vram_fg_reserved());
    }
    let active = (crate::dlssfg::running().is_some() && crate::dlssfg::generated_each() > 0)
        || (crate::xefg::presents() && crate::xefg::shown_each() > 1);
    if active {
        return true;
    }
    if budget > 0 && physical_vram_tier_for(budget) == VramTier::Gb4 {
        return low_vram_fg_reserved() || crate::dlssfg::requested();
    }
    false
}

/// True when FG VRAM reservation policies should apply.
#[inline]
#[allow(dead_code)]
pub(crate) fn fg_pressure_active() -> bool {
    let budget = effective_budget().unwrap_or(0);
    fg_pressure_for(budget)
}

/// True on 4 GB-class GPUs (physical dedicated VRAM or explicit `--card-budget`
/// under 5 GiB when `LARP_REMONO_PHYSICAL_VRAM_TIER` is active, else live DXGI budget).
pub fn ultra_tight_budget() -> bool {
    if physical_vram_tier_enabled() {
        let phys = physical_vram_bytes();
        if phys > 0 {
            return phys < (5 << 30);
        }
    }
    effective_budget().is_some_and(|b| b < (5 << 30))
}

static L0_PLACED_COUNT: AtomicU64 = AtomicU64::new(0);
static L0_PLACED_BYTES: AtomicU64 = AtomicU64::new(0);

/// Records a streamed texture placed in the PC RAM (`L0`) overflow pool.
pub(crate) fn note_l0_placed(bytes: u64) {
    let n = L0_PLACED_COUNT.fetch_add(1, Relaxed);
    L0_PLACED_BYTES.fetch_add(bytes, Relaxed);
    if n == 0 {
        tracing::info!(
            first_kib = bytes >> 10,
            "card memory: VRAM at ceiling, spilling overflow streamed textures to PC RAM (L0)"
        );
    }
}

/// Maximum local VRAM (`L1`) allocated to `Pool::Copies` (Title Memory Copies)
/// on 4 GB-class discrete GPUs:
/// - `448 MiB` with FG off (`LARP_COPIES_CAP_MB` overrides; `0` disables cap),
///   preventing `Copies` from growing to 500–638 MiB and displacing hot active
///   streamed textures (`-1`) out of fast local VRAM.
/// - `384 MiB` when Frame Generation (`fg_active`) reserves extra swapchain and
///   optical-flow VRAM headroom.
const ULTRA_TIGHT_COPIES_CARD_CAP_NO_FG: u64 = 448 << 20;
const ULTRA_TIGHT_COPIES_CARD_CAP_FG: u64 = 384 << 20;
/// Preventive `Pool::Copies` local VRAM cap for 6–8 GB-class discrete GPUs
/// (`5 GiB <= budget < 10 GiB`): stops `Copies` from crowding out streamed
/// textures (`Full`) or FSR/XeSS Frame Generation swapchain headroom.
/// Upper effective-budget boundary for 6 GB-class discrete GPUs (DXGI budget
/// typically `5.0–5.5 GiB`, e.g. GTX 1060 / 1660 / 1660S / RTX 2060 6 GB).
const SIX_GB_UNDER: u64 = (6 << 30) + (256 << 20);

const SIX_GB_COPIES_CARD_CAP_NO_FG: u64 = 384 << 20;
const SIX_GB_COPIES_CARD_CAP_FG: u64 = 320 << 20;
const MID_VRAM_COPIES_CARD_CAP_NO_FG: u64 = 512 << 20;
const MID_VRAM_COPIES_CARD_CAP_FG: u64 = 448 << 20;

/// Explicit `LARP_COPIES_CAP_MB` override in bytes:
/// - `None` (default / `auto`): `448 MiB` on 4 GB FG-off, `384 MiB` on 4 GB FG-on, uncapped on `>= 6 GB`.
/// - `Some(0)` (`0` / `off`): disables the per-pool `Copies` cap (spills only at `target()`).
/// - `Some(bytes)`: caps `Pool::Copies` L1 VRAM at `bytes` on any discrete GPU.
fn copies_cap_override_bytes() -> Option<u64> {
    static CAP: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        let raw = std::env::var("LARP_COPIES_CAP_MB").ok()?;
        let s = raw.trim().to_ascii_lowercase();
        if s.is_empty() || s == "auto" {
            return None;
        }
        if matches!(s.as_str(), "0" | "off" | "false" | "no" | "none") {
            tracing::info!("card memory: Pool::Copies L1 cap disabled (LARP_COPIES_CAP_MB=0)");
            return Some(0);
        }
        let mb = s.parse::<u64>().ok()?;
        tracing::info!(cap_mb = mb, "card memory: explicit Pool::Copies L1 cap (LARP_COPIES_CAP_MB)");
        Some(mb.saturating_mul(1 << 20))
    })
}

/// True when the user explicitly set a non-zero `LARP_COPIES_CAP_MB`.
#[inline]
pub(crate) fn copies_cap_explicit() -> bool {
    copies_cap_override_bytes().is_some_and(|b| b > 0)
}

/// Effective `Pool::Copies` local VRAM cap in bytes (`0` = uncapped).
pub(crate) fn effective_copies_cap_for(
    budget_bytes: u64,
    ultra_tight: bool,
    fg_active: bool,
    override_bytes: Option<u64>,
) -> u64 {
    if let Some(cap) = override_bytes {
        return cap;
    }
    if ultra_tight {
        return if fg_active {
            ULTRA_TIGHT_COPIES_CARD_CAP_FG
        } else {
            ULTRA_TIGHT_COPIES_CARD_CAP_NO_FG
        };
    }
    if budget_bytes >= (5 << 30) && budget_bytes < SIX_GB_UNDER {
        return if fg_active {
            SIX_GB_COPIES_CARD_CAP_FG
        } else {
            SIX_GB_COPIES_CARD_CAP_NO_FG
        };
    }
    if budget_bytes >= SIX_GB_UNDER && budget_bytes < (10 << 30) {
        return if fg_active {
            MID_VRAM_COPIES_CARD_CAP_FG
        } else {
            MID_VRAM_COPIES_CARD_CAP_NO_FG
        };
    }
    0
}

/// Maximum local VRAM (`L1`) held by D3D12MA streamed-texture heaps (`Pool::Streamed`)
/// on 4 GB-class discrete GPUs: `416 MiB` with FG off (leaves ~200 MiB breathing room
/// under dynamic ~3.25 GiB DXGI budgets while keeping hot streets in fast L1), and
/// `224 MiB` with FG on to preserve +300+ MiB free headroom for FSR/XeSS Frame Generation.
const ULTRA_TIGHT_STREAMED_CARD_CAP_NO_FG: u64 = 416 << 20;
const ULTRA_TIGHT_STREAMED_CARD_CAP_FG: u64 = 224 << 20;
/// Preventive local VRAM (`L1`) cap for streamed-texture heaps on 6–8 GB discrete GPUs
/// (`5 GiB <= budget < 10 GiB`) once card usage reaches 86% of budget: existing L1 heaps
/// continue to be reused first (`NEVER_ALLOCATE` in `d3d12ma/shim.cpp`), while overflow
/// spills cleanly to `L0` before `card_mb` crosses `target()` into `level=2` thrash.
const SIX_GB_STREAMED_CARD_CAP_NO_FG: u64 = 768 << 20;
const SIX_GB_STREAMED_CARD_CAP_FG: u64 = 640 << 20;
const MID_VRAM_STREAMED_CARD_CAP_NO_FG: u64 = 1152 << 20;
const MID_VRAM_STREAMED_CARD_CAP_FG: u64 = 1024 << 20;

/// Maximum local VRAM (`L1`) held by streamed geometry tile heaps (`Pool::Geometry`)
/// on 4 GB-class discrete GPUs: keeps hot active meshes in fast local VRAM (`224 MiB`
/// with FG off and `192 MiB` with FG on) while spilling distant overflow geometry
/// to L0 so total VRAM stays strictly below the ~3.0–3.25 GiB dynamic DXGI budget
/// of a physical 4 GB card.
const ULTRA_TIGHT_GEOMETRY_CARD_CAP_NO_FG: u64 = 224 << 20;
const ULTRA_TIGHT_GEOMETRY_CARD_CAP_FG: u64 = 192 << 20;
/// Preventive local VRAM (`L1`) cap for `Pool::Geometry` on 6 GB (`5..6.25 GiB`) and
/// 8 GB (`6.25..10 GiB`) discrete GPUs (override via `LARP_REMONO_GEOM_L1_CAP_MB`, `0`
/// disables): stops unbounded `Geometry` growth from pushing total VRAM over `target_mb`.
/// When `LARP_REMONO_GEOMETRY_HEADROOM=1` (default), 6 GB cards may expand conditionally
/// from the conservative `448 / 384 MiB` base up to `768 / 512 MiB` while local VRAM
/// maintains >= 128 MiB operational margin below `target()` and WDDM governor is clean.
const SIX_GB_GEOMETRY_CARD_CAP_NO_FG: u64 = 448 << 20;
const SIX_GB_GEOMETRY_CARD_CAP_FG: u64 = 384 << 20;
const SIX_GB_GEOMETRY_HEADROOM_CAP_NO_FG: u64 = 768 << 20;
const SIX_GB_GEOMETRY_HEADROOM_CAP_FG: u64 = 512 << 20;
const GEOMETRY_HEADROOM_MARGIN: u64 = 128 << 20;
const MID_VRAM_GEOMETRY_CARD_CAP_NO_FG: u64 = 768 << 20;
const MID_VRAM_GEOMETRY_CARD_CAP_FG: u64 = 640 << 20;

fn geom_cap_override_bytes() -> Option<u64> {
    static CAP: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        let raw = std::env::var("LARP_REMONO_GEOM_L1_CAP_MB").ok()?;
        let s = raw.trim().to_ascii_lowercase();
        if s.is_empty() || s == "auto" {
            return None;
        }
        if matches!(s.as_str(), "0" | "off" | "false" | "no" | "none") {
            tracing::info!("reMono (LARP_REMONO_GEOM_L1_CAP_MB): Pool::Geometry L1 cap disabled");
            return Some(0);
        }
        let mb = s.parse::<u64>().ok()?;
        tracing::info!(cap_mb = mb, "reMono (LARP_REMONO_GEOM_L1_CAP_MB): explicit Pool::Geometry L1 cap");
        Some(mb.saturating_mul(1 << 20))
    })
}

/// Pure threshold check for spilling streamed textures into PC RAM (`L0`).
///
/// On 4 GB-class discrete GPUs with Frame Generation OFF (`ultra_tight && !fg_active`),
/// hot streamed textures stay in fast local VRAM (`DEFAULT`) up to `416 MiB` and `90%`
/// of DXGI budget / `target()`, spilling overflow cleanly to `L0` so real physical
/// 4 GB GPUs stay under dynamic ~3.25 GiB DXGI budgets with zero VRAM warnings.
/// When Frame Generation is active or requested (`fg_active`), tighter `192 MiB` / `75%`
/// caps reserve ~600+ MiB for FSR/XeSS swapchain & optical-flow resources.
/// On 6–8 GB GPUs (`5..10 GiB`), also spills overflow once WDDM governor reports tight
/// pressure or once `streamed_card_heaps` hits `1024/1152 MiB` at `>= 86%` budget.
#[cfg(test)]
pub(crate) fn streamed_l0_spill_needed(f: Figures, ultra_tight: bool, fg_active: bool) -> bool {
    streamed_l0_spill_needed_with_pool(f, 0, ultra_tight, fg_active)
}

pub(crate) fn streamed_l0_spill_needed_with_pool(
    f: Figures,
    streamed_card_heaps: u64,
    ultra_tight: bool,
    fg_active: bool,
) -> bool {
    streamed_l0_spill_needed_with_governor(f, streamed_card_heaps, ultra_tight, fg_active, false)
}

pub(crate) fn streamed_l0_spill_needed_with_governor(
    f: Figures,
    streamed_card_heaps: u64,
    ultra_tight: bool,
    fg_active: bool,
    wddm_tight: bool,
) -> bool {
    if f.budget == 0 {
        return false;
    }
    // Never empty hot L1 pools purely on a WDDM governor flag while >= 25% of DXGI budget is free.
    let wddm_spill = wddm_tight && u128::from(f.used) * 100 >= u128::from(f.budget) * 75;
    if ultra_tight {
        if fg_active {
            return f.used >= f.target()
                || wddm_spill
                || streamed_card_heaps >= ULTRA_TIGHT_STREAMED_CARD_CAP_FG
                || u128::from(f.used) * 100 >= u128::from(f.budget) * 75;
        }
        return f.used >= f.target()
            || wddm_spill
            || streamed_card_heaps >= ULTRA_TIGHT_STREAMED_CARD_CAP_NO_FG
            || u128::from(f.used) * 100 >= u128::from(f.budget) * 90;
    }
    if f.budget >= (5 << 30) && f.budget < SIX_GB_UNDER {
        let cap = if fg_active {
            SIX_GB_STREAMED_CARD_CAP_FG
        } else {
            SIX_GB_STREAMED_CARD_CAP_NO_FG
        };
        let high_pct = u128::from(f.used) * 100 >= u128::from(f.budget) * 84;
        return f.used >= f.target() || wddm_spill || (high_pct && streamed_card_heaps >= cap);
    }
    if f.budget >= SIX_GB_UNDER && f.budget < SHARE_UNDER {
        let cap = if fg_active {
            MID_VRAM_STREAMED_CARD_CAP_FG
        } else {
            MID_VRAM_STREAMED_CARD_CAP_NO_FG
        };
        let high_pct = u128::from(f.used) * 100 >= u128::from(f.budget) * 86;
        return f.used >= f.target() || wddm_spill || (high_pct && streamed_card_heaps >= cap);
    }
    f.used >= f.target() || wddm_spill
}

/// Pure threshold check for spilling active geometry tile heaps (`CardGeometryTiles`)
/// into PC RAM (`L0`) on 4–8 GB-class discrete GPUs.
#[cfg(test)]
pub(crate) fn geometry_l0_spill_needed(f: Figures, ultra_tight: bool, fg_active: bool) -> bool {
    geometry_l0_spill_needed_with_pool(f, 0, ultra_tight, fg_active)
}

pub(crate) fn geometry_l0_spill_needed_with_pool(
    f: Figures,
    geometry_card_bytes: u64,
    ultra_tight: bool,
    fg_active: bool,
) -> bool {
    geometry_l0_spill_needed_with_governor(f, geometry_card_bytes, ultra_tight, fg_active, false, None)
}

pub(crate) fn geometry_l0_spill_needed_with_governor(
    f: Figures,
    geometry_card_bytes: u64,
    ultra_tight: bool,
    fg_active: bool,
    wddm_tight: bool,
    cap_override: Option<u64>,
) -> bool {
    if f.budget == 0 {
        return false;
    }
    let wddm_spill = wddm_tight && u128::from(f.used) * 100 >= u128::from(f.budget) * 75;
    if ultra_tight {
        let cap = cap_override.unwrap_or(if fg_active {
            ULTRA_TIGHT_GEOMETRY_CARD_CAP_FG
        } else {
            ULTRA_TIGHT_GEOMETRY_CARD_CAP_NO_FG
        });
        let over_cap = cap > 0 && geometry_card_bytes >= cap;
        if fg_active {
            return f.used >= f.target()
                || wddm_spill
                || over_cap
                || u128::from(f.used) * 100 >= u128::from(f.budget) * 88;
        }
        return f.used >= f.target() || wddm_spill || over_cap;
    }
    if !ultra_tight && (f.budget < SIX_GB_UNDER || physical_vram_tier_for(f.budget) == VramTier::Gb6) {
        let base_cap = if fg_active {
            SIX_GB_GEOMETRY_CARD_CAP_FG
        } else {
            SIX_GB_GEOMETRY_CARD_CAP_NO_FG
        };
        let cap = cap_override.unwrap_or_else(|| {
            if geometry_headroom_enabled()
                && !wddm_tight
                && f.used.saturating_add(GEOMETRY_HEADROOM_MARGIN) <= f.target()
            {
                if fg_active {
                    SIX_GB_GEOMETRY_HEADROOM_CAP_FG
                } else {
                    SIX_GB_GEOMETRY_HEADROOM_CAP_NO_FG
                }
            } else {
                base_cap
            }
        });
        let over_cap = cap > 0 && geometry_card_bytes >= cap;
        return f.used >= f.target() || wddm_spill || over_cap;
    }
    if f.budget >= SIX_GB_UNDER && f.budget < SHARE_UNDER {
        let cap = cap_override.unwrap_or(if fg_active {
            MID_VRAM_GEOMETRY_CARD_CAP_FG
        } else {
            MID_VRAM_GEOMETRY_CARD_CAP_NO_FG
        });
        let over_cap = cap > 0 && geometry_card_bytes >= cap;
        return f.used >= f.target() || wddm_spill || over_cap;
    }
    false
}

/// Pure threshold check for spilling read-only texture objects into PC RAM (`L0`)
/// on 4 GB-class discrete GPUs: spills only past `target()` when FG is off, or at
/// `85%` of budget when FG is active.
pub(crate) fn texture_object_l0_spill_needed(f: Figures, ultra_tight: bool, fg_active: bool) -> bool {
    if f.budget == 0 || !ultra_tight {
        return false;
    }
    if fg_active {
        return f.used >= f.target() || u128::from(f.used) * 100 >= u128::from(f.budget) * 85;
    }
    f.used >= f.target()
}

/// Pure threshold check for spilling hot Title Memory Copies into PC RAM (`L0`).
/// On 4 GB-class GPUs with FG off, caps L1 `Copies` at `448 MiB` (configurable
/// via `LARP_COPIES_CAP_MB`; `0` disables) so `Copies` never crowds out active
/// streamed textures (`-1`) in local VRAM. With FG on (`fg_active`), caps L1
/// `Copies` at `384 MiB` / `82%` to protect FG swapchain/optical-flow headroom.
#[cfg(test)]
pub(crate) fn copies_l0_spill_needed(f: Figures, size: u64, ultra_tight: bool, fg_active: bool) -> bool {
    copies_l0_spill_needed_with_cap(
        f,
        size,
        0,
        ultra_tight,
        fg_active,
        effective_copies_cap_for(f.budget, ultra_tight, fg_active, None),
    )
}

#[cfg(test)]
pub(crate) fn copies_l0_spill_needed_with_pool(
    f: Figures,
    size: u64,
    copies_card_bytes: u64,
    ultra_tight: bool,
    fg_active: bool,
) -> bool {
    copies_l0_spill_needed_with_cap(
        f,
        size,
        copies_card_bytes,
        ultra_tight,
        fg_active,
        effective_copies_cap_for(f.budget, ultra_tight, fg_active, None),
    )
}

pub(crate) fn copies_l0_spill_needed_with_cap(
    f: Figures,
    size: u64,
    copies_card_bytes: u64,
    ultra_tight: bool,
    fg_active: bool,
    cap_bytes: u64,
) -> bool {
    if f.budget == 0 {
        return false;
    }
    if cap_bytes > 0 && copies_card_bytes.saturating_add(size) > cap_bytes {
        return true;
    }
    if ultra_tight && fg_active {
        return f.used.saturating_add(size) >= f.target()
            || u128::from(f.used.saturating_add(size)) * 100 >= u128::from(f.budget) * 82;
    }
    f.used.saturating_add(size) >= f.target()
}

/// Whether overflow streamed textures may spill to PC RAM (`L0`) instead of
/// growing VRAM heaps past budget (`LARP_STREAM_L0_SPILL=0` disables, `=1` forces
/// at `target()`; default: active at `target()` on all discrete cards and earlier
/// on 4 GB cards when FG is active).
pub(crate) fn should_spill_streamed_l0() -> bool {
    static MODE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let mode = *MODE.get_or_init(|| {
        std::env::var("LARP_STREAM_L0_SPILL").ok().and_then(|v| {
            match v.trim().to_ascii_lowercase().as_str() {
                "0" | "off" | "false" | "no" => Some(false),
                "1" | "on" | "true" | "yes" => Some(true),
                _ => None,
            }
        })
    });
    if mode == Some(false) || crate::host::is_uma() {
        return false;
    }
    let Some(f) = live_figures() else { return false };
    let tier = physical_vram_tier_for(f.budget);
    let ultra = tier == VramTier::Gb4;
    if mode == Some(true) {
        return f.budget != 0 && f.used >= f.target();
    }
    let fg = fg_pressure_for(f.budget);
    let streamed_heaps = if ultra || f.budget < SHARE_UNDER || tier != VramTier::Gb10Plus {
        crate::texheap::bytes().map_or(0, |[heaps, _]| heaps)
    } else {
        0
    };
    streamed_l0_spill_needed_with_governor(f, streamed_heaps, ultra, fg, governor::tight())
}

/// Whether active geometry tile heaps on a 4–8 GB-class discrete GPU should spill
/// to PC RAM (`L0`) because local VRAM, WDDM pressure, or the per-pool geometry cap is at ceiling.
pub(crate) fn should_spill_geometry_l0() -> bool {
    if crate::host::is_uma() {
        return false;
    }
    let Some(f) = live_figures() else { return false };
    let ultra = physical_vram_tier_for(f.budget) == VramTier::Gb4;
    let geom_card = crate::hostmem::card_pool_bytes(crate::hostmem::Pool::Geometry);
    geometry_l0_spill_needed_with_governor(
        f,
        geom_card,
        ultra,
        fg_pressure_for(f.budget),
        governor::tight(),
        geom_cap_override_bytes(),
    )
}

/// Whether read-only texture objects on a 4 GB-class discrete GPU should spill
/// to PC RAM (`L0`) to protect local VRAM headroom for render targets.
pub(crate) fn should_spill_texture_object_l0() -> bool {
    if crate::host::is_uma() {
        return false;
    }
    let Some(f) = live_figures() else { return false };
    let ultra = physical_vram_tier_for(f.budget) == VramTier::Gb4;
    texture_object_l0_spill_needed(f, ultra, fg_pressure_for(f.budget))
}

/// Whether a Title Memory Copy of `size` bytes should spill to PC shared memory (`L0`)
/// instead of staying in fast local VRAM.
pub(crate) fn should_spill_copies_l0(size: u64) -> bool {
    if crate::host::is_uma() {
        return false;
    }
    let Some(f) = live_figures() else { return false };
    let tier = physical_vram_tier_for(f.budget);
    let ultra = tier == VramTier::Gb4;
    let fg = fg_pressure_for(f.budget);
    let tier_budget = match tier {
        VramTier::Gb4 => f.budget.min((4 << 30) + (512 << 20)),
        VramTier::Gb6 => f.budget.max(5 << 30).min(SIX_GB_UNDER - 1),
        VramTier::Gb8 => f.budget.max(SIX_GB_UNDER).min(SHARE_UNDER - 1),
        VramTier::Gb10Plus => f.budget.max(SHARE_UNDER),
    };
    let cap = effective_copies_cap_for(tier_budget, ultra, fg, copies_cap_override_bytes());
    if cap > 0 {
        static LOGGED: std::sync::Once = std::sync::Once::new();
        LOGGED.call_once(|| {
            tracing::info!(
                cap_mb = cap >> 20,
                budget_mb = f.budget >> 20,
                fg,
                ultra,
                "card memory: Pool::Copies L1 VRAM cap active (LARP_COPIES_CAP_MB=0 disables)"
            );
        });
    }
    let copies_card = crate::hostmem::card_pool_bytes(crate::hostmem::Pool::Copies);
    copies_l0_spill_needed_with_cap(f, size, copies_card, ultra, fg, cap)
}

/// Percentage of DXGI card budget above which `LARP_OBJECT_DIRECT` backs off
/// to avoid pushing 6–8 GB cards over the WDDM paging cliff (`LARP_DIRECT_BACKOFF_PCT`,
/// default `88`; `0` disables automatic back-off).
fn direct_backoff_pct() -> u64 {
    static PCT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *PCT.get_or_init(|| {
        std::env::var("LARP_DIRECT_BACKOFF_PCT")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|p| p.min(100))
            .unwrap_or(88)
    })
}

/// Pure threshold check for [`direct_upload_pressure_ok`].
pub(crate) fn direct_pressure_ok_for(f: Figures, bytes: u64, pct: u64) -> bool {
    if pct == 0 || f.budget == 0 {
        return true;
    }
    u128::from(f.used.saturating_add(bytes)) * 100 < u128::from(f.budget) * u128::from(pct)
}

/// Whether `LARP_OBJECT_DIRECT` may place another `bytes` in CPU-mapped
/// `GPU_UPLOAD` card memory without risking WDDM VRAM paging.
pub(crate) fn direct_upload_pressure_ok(bytes: u64) -> bool {
    let pct = direct_backoff_pct();
    if pct == 0 {
        return true;
    }
    let Some(f) = figures() else { return true };
    let ok = direct_pressure_ok_for(f, bytes, pct);
    if !ok {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::info!(
                used_mb = f.used >> 20,
                budget_mb = f.budget >> 20,
                threshold_pct = pct,
                "card memory: backing off direct GPU_UPLOAD object copies under VRAM pressure"
            );
        });
    }
    ok
}

/// Percentage of effective card budget at which proactive cache/slab reclamation
/// begins: 85% on 4 GB-class cards (`< 5 GiB`), 95% on 6+ GB cards so 8 GB cards
/// avoid premature eviction churn when >1 GB of VRAM is still free.
pub(crate) fn proactive_trim_pct(budget: u64) -> u64 {
    if budget > 0 && budget < (5 << 30) { 85 } else { 95 }
}

/// Whether proactive cache/slab reclamation should start ahead of the
/// `target()` ceiling where WDDM starts paging.
pub(crate) fn proactive_trim_needed(f: Figures) -> bool {
    let pct = proactive_trim_pct(f.budget);
    f.budget != 0 && u128::from(f.used) * 100 >= u128::from(f.budget) * u128::from(pct)
}

/// The budget under which the alias pool's host copies share memory
/// ([`share_pool`]): as a Series S, with a host copy each, the layer held
/// 9.4 to 9.7 GB on the card. (The system's budget is under the card's
/// size: a card of 10 GB has about 9.)
const SHARE_UNDER: u64 = 10 << 30;

// What was given up and what went past the target, since the last line.
const LOOKS: usize = 0;
const LOOKS_OVER: usize = 1;
/// Kept textures dropped for the target, and their bytes.
pub(crate) const KEPT_DROPPED: usize = 2;
pub(crate) const KEPT_DROPPED_BYTES: usize = 3;
/// Textures placed in a heap made past the target (no room in the heaps
/// there were), and textures larger than a heap, given one of their own.
pub(crate) const PAST_TARGET: usize = 4;
pub(crate) const OWN_HEAP: usize = 5;
/// Streamed textures placed; those of them placed on 4 KiB, and the bytes
/// that took less than the default alignment would have
/// (`crate::texheap`).
pub(crate) const PLACED: usize = 6;
pub(crate) const PLACED_SMALL: usize = 7;
pub(crate) const PLACED_SMALL_SAVED: usize = 8;
const COUNTS: usize = 9;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// The budget's part of the account's line (`crate::hostmem` `line`), with
/// `kept` bytes of kept textures and the account `a`; the counts are since
/// the last call.
pub(crate) fn line(a: &crate::hostmem::Account, kept: u64) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let Some(f) = figures() else {
        return "; the card's budget: the system reports no figures, so nothing is bounded".to_owned();
    };
    let mut by = [0u64; CLASSES.len()];
    for (pool, bytes) in a.largest(crate::hostmem::Place::Card) {
        by[class(pool) as usize] += bytes;
    }
    // The kept textures are the streamed pool's cache; the heaps' free
    // space is nobody's.
    let kept = kept.min(by[Class::TitleDemand as usize]);
    by[Class::TitleDemand as usize] -= kept;
    by[Class::Cache as usize] += kept + a.free[crate::hostmem::Place::Card as usize];
    let named: u64 = by.iter().sum();
    by[Class::Required as usize] += f.used.saturating_sub(named);
    let classes = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(by[class as usize]))).collect::<Vec<_>>().join(", ");
    let heaps = crate::texheap::blocks().map_or(String::new(), |[blocks, pooled, all]| {
        let taken = crate::texheap::bytes().map_or(0, |[_, taken]| taken.saturating_sub(all.saturating_sub(pooled)));
        let [moved, moved_bytes, dropped, no_room] = crate::mips::compacted();
        format!(
            "; the streamed textures' heaps: {blocks} blocks ({} MB pooled, {} MB of them taken), {} MB in heaps of one \
             texture; compacted since the start: {moved} textures moved ({} MB), {dropped} kept ones dropped from \
             sparse heaps, {no_room} moves with no room",
            mb(pooled),
            mb(taken),
            mb(all.saturating_sub(pooled)),
            mb(moved_bytes)
        )
    });
    let trim_info = trim::summary_line();
    format!(
        "; the card's budget: target {} of a budget of {}{}, the use {} it by {}; by class: {classes} (what no pool names \
         is with the required){heaps}; since the last line: {} of {} looks over the target, {} kept textures dropped for \
         it ({} MB), {} textures placed in a heap made past it, {} given a heap of their own; of {} streamed textures \
         placed {} on 4 KiB, {} MB less than at 64 KiB{trim_info}",
        mb(f.target()),
        mb(f.budget),
        if f.budget < f.system { " (--card-budget)" } else { "" },
        if f.used > f.target() { "over" } else { "under" },
        mb(f.used.abs_diff(f.target())),
        c[LOOKS_OVER],
        c[LOOKS],
        c[KEPT_DROPPED],
        mb(c[KEPT_DROPPED_BYTES]),
        c[PAST_TARGET],
        c[OWN_HEAP],
        c[PLACED],
        c[PLACED_SMALL],
        mb(c[PLACED_SMALL_SAVED]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    /// A Series S-like budget: what the system gives an 8 GB card.
    const EIGHT_GB_BUDGET: u64 = 71 * GIB / 10;

    #[cfg(windows)]
    #[test]
    fn summary_samples_process_and_system_memory() {
        let [ram, committed, ram_free, commit_free] = host_memory_mb();
        assert!(ram.is_some_and(|mb| mb > 0));
        assert!(committed.is_some());
        assert!(ram_free.is_some());
        assert!(commit_free.is_some());
    }

    #[test]
    fn budget_window_pairs_each_use_with_its_effective_budget_and_resets_after_reporting() {
        let mut window = BudgetWindow::EMPTY;
        let f = Figures { budget: 7 * GIB, system: 8 * GIB, used: 7 * GIB - (16 << 20) };
        assert!(window.observe(1, Some(f), 2).is_none());
        assert_eq!(window.min_headroom_mb, Some(16));
        let capped = Figures { budget: 5 * GIB, used: 5 * GIB, ..f };
        assert!(window.observe(2, Some(capped), 0).is_none());
        assert_eq!(window.min_headroom_mb, Some(0));
        assert!(window.observe(3, Some(Figures { used: capped.used + 1, ..capped }), 4).is_none());
        let recovered = Figures { used: f.target(), ..f };
        let (last, report) = window.observe(SUMMARY_FRAMES, Some(recovered), 1).unwrap();
        assert_eq!(last.used, f.target());
        assert_eq!(report.min_headroom_mb, Some(-1));
        assert_eq!((report.samples, report.over_target, report.at_budget, report.refused), (4, 3, 2, 7));
        assert_eq!(window, BudgetWindow::EMPTY);
        let (_, next) = window.observe(2 * SUMMARY_FRAMES, Some(f), 0).unwrap();
        assert_eq!((next.samples, next.min_headroom_mb, next.refused), (1, Some(16), 0));
    }

    #[test]
    fn budget_window_retains_refusals_and_prior_samples_until_a_valid_summary() {
        let mut window = BudgetWindow::EMPTY;
        let f = Figures { budget: 7 * GIB, system: 8 * GIB, used: 7 * GIB + 1 };
        assert!(window.observe(1, Some(f), 0).is_none());
        assert!(window.observe(SUMMARY_FRAMES, None, 12).is_none());
        assert!(window.observe(2 * SUMMARY_FRAMES, Some(Figures { budget: 0, ..f }), 3).is_none());
        let (_, report) = window.observe(3 * SUMMARY_FRAMES, Some(Figures { used: 0, ..f }), 0).unwrap();
        assert_eq!((report.samples, report.over_target, report.at_budget, report.refused), (2, 1, 1, 15));
        assert_eq!(report.min_headroom_mb, Some(-1));
    }

    #[test]
    fn an_eight_gb_card_keeps_room_for_the_upscaler_and_frame_generation() {
        let plain = placement_cap(EIGHT_GB_BUDGET, false);
        let upscaled = placement_cap(EIGHT_GB_BUDGET, true);
        assert_eq!(plain, EIGHT_GB_BUDGET / 10 * 8, "with neither on, as before");
        assert_eq!(plain - upscaled, UPSCALER_ROOM);
        let f = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 4 * GIB };
        assert_eq!(placement_room_since(f, 0, true), upscaled - 4 * GIB);
        assert_eq!(placement_room_since(f, 0, false), plain - 4 * GIB);
        // A placement that fits under four fifths but eats the upscaler's room is refused.
        let f = Figures { used: upscaled, ..f };
        assert_eq!(placement_room_since(f, 0, true), 0);
        assert!(placement_room_since(f, 0, false) >= UPSCALER_ROOM);
    }

    #[test]
    fn cards_with_room_place_as_before_with_the_upscaler_on() {
        for budget in [SHARE_UNDER, 15 * GIB, 16 * GIB, 22 * GIB, 24 * GIB] {
            assert_eq!(placement_cap(budget, true), budget / 10 * 8, "budget {} MB", budget >> 20);
            assert_eq!(placement_cap(budget, false), budget / 10 * 8);
        }
    }

    #[test]
    fn the_target_is_unchanged_by_the_upscaler_room() {
        // (upstream PR #5691: the margin is a thirty-second now.)
        let f = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 0 };
        assert_eq!(f.target(), EIGHT_GB_BUDGET - EIGHT_GB_BUDGET / 32);
    }

    #[test]
    fn compaction_threshold_aligns_with_placement_cap() {
        let card = |budget| Figures { budget, system: budget, used: 0 };
        let f = card(EIGHT_GB_BUDGET);
        let plain = compaction_threshold_for(f, false);
        assert_eq!(plain, placement_cap(f.budget, false));
        assert!(plain < f.target() - (256 << 20));
        assert_eq!(compaction_threshold_for(f, true), plain - UPSCALER_ROOM);
        for budget in [SHARE_UNDER, 16 * GIB] {
            assert_eq!(compaction_threshold_for(card(budget), true), placement_cap(budget, false));
        }
        // On a small budget the existing target margin can be tighter.
        let tiny = card(2 * GIB);
        assert_eq!(compaction_threshold_for(tiny, false), tiny.target() - (256 << 20));
        assert_eq!(compaction_threshold_for(card(256 << 20), false), 0);
    }

    // upstream PR #5691: the streaming pressure.
    const PRESSED: Sample = Sample { refused: 1000, pool_milli: 1000, card_floor: 0 };
    const CALM: Sample = Sample { refused: 0, pool_milli: 700, card_floor: 0 };
    const OVER_TARGET: Sample = Sample { card_floor: CARD_OVER_MOST, ..CALM };

    fn run(p: &mut Pressure, s: Sample, frames: u32) -> Vec<u32> {
        (0..frames).filter_map(|_| p.step(s)).collect()
    }

    #[test]
    fn far_bands_are_thinned_first_and_the_nearest_last() {
        for level in 0..=MOST_PRESSURE {
            for band in 0..3 {
                assert!(adaptive_drop(level, band) >= adaptive_drop(level, band + 1), "level {level} band {band}");
            }
            if level < MOST_PRESSURE {
                for band in 0..=3 {
                    assert!(adaptive_drop(level, band) <= adaptive_drop(level + 1, band));
                }
            }
        }
        assert_eq!((0..=3).map(|b| adaptive_drop(0, b)).collect::<Vec<_>>(), [0, 0, 0, 0]);
        assert_eq!((0..=3).map(|b| adaptive_drop(1, b)).collect::<Vec<_>>(), [1, 1, 0, 0]);
        assert_eq!((0..=3).map(|b| adaptive_drop(2, b)).collect::<Vec<_>>(), [1, 1, 1, 0]);
        assert_eq!((0..=3).map(|b| adaptive_drop(3, b)).collect::<Vec<_>>(), [2, 2, 1, 1]);
        assert_eq!((0..=3).map(|b| adaptive_drop(MOST_PRESSURE, b)).collect::<Vec<_>>(), [2, 2, 2, 2]);
    }

    #[test]
    fn a_card_with_room_is_never_thinned() {
        let mut p = Pressure::default();
        assert!(run(&mut p, CALM, 10_000).is_empty());
        assert!(run(&mut p, Sample { pool_milli: 950, ..CALM }, 10_000).is_empty());
        assert_eq!(p.level, 0);
    }

    #[test]
    fn budget_growth_prevents_thinning_until_the_pool_stops_growing() {
        let mut p = Pressure::default();
        let mut budget = 3977 << 20;
        for _ in 0..RAISE_FRAMES * MOST_PRESSURE {
            let next = budget + (32 << 20);
            let refused = shortage(102, 0, budget, Some(next));
            assert_eq!(p.step(Sample { refused, ..PRESSED }), None);
            budget = next;
        }
        assert_eq!(p.level, 0);
        let refused = shortage(102, 0, budget, None);
        assert_eq!(run(&mut p, Sample { refused, ..PRESSED }, RAISE_FRAMES), [1]);
        assert_eq!(shortage(102, 0, budget, Some(budget)), 102);
        assert_eq!(shortage(102, 0, budget, Some(budget - 1)), 102);
    }

    #[test]
    fn a_space_refusal_is_counted_once_across_growing_and_steady_frames() {
        for grows_first in [true, false] {
            let mut seen = Refusals::default();
            for delayed in [false, true] {
                let mut charges = 0;
                for i in 0..2 {
                    let grows = grows_first == (i == 0);
                    let budget = seen.budget + u64::from(grows);
                    let space = seen.space + u64::from(delayed == (i == 1));
                    let d = seen.sample(budget, space);
                    let next = (d.budget > 0).then_some(2);
                    charges += shortage(d.budget + d.space, d.space, 1, next);
                }
                assert_eq!(charges, 1);
            }
        }
    }

    #[test]
    fn pool_growth_does_not_hide_arena_or_card_pressure() {
        let mut p = Pressure::default();
        let mixed = shortage(102, 2, 4 * GIB, Some(4 * GIB + (32 << 20)));
        assert_eq!(mixed, 2);
        assert_eq!(run(&mut p, Sample { refused: mixed, ..PRESSED }, RAISE_FRAMES), [1]);
        let covered = shortage(102, 0, 4 * GIB, Some(4 * GIB + (32 << 20)));
        let over = Sample { refused: covered, card_floor: CARD_OVER_MOST, ..PRESSED };
        assert_eq!(run(&mut p, over, RAISE_FRAMES * MOST_PRESSURE), [CARD_OVER_MOST]);
    }

    #[test]
    fn refusals_raise_fast_and_calm_lowers_slowly() {
        let mut p = Pressure::default();
        assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
        // Held at the most.
        assert!(run(&mut p, PRESSED, 1000).is_empty());
        // A full pool that takes what it asks for holds the level.
        assert!(run(&mut p, Sample { pool_milli: 990, ..CALM }, 10_000).is_empty());
        assert_eq!(run(&mut p, CALM, LOWER_FRAMES - 1), Vec::<u32>::new());
        assert_eq!(run(&mut p, CALM, 1), [3]);
        // The card past its target presses as refusals do.
        let mut q = Pressure::default();
        assert_eq!(run(&mut q, OVER_TARGET, RAISE_FRAMES), [1]);
    }

    #[test]
    fn a_small_cards_target_leaves_a_thirty_second_of_its_budget() {
        let f = |budget: u64| Figures { budget, system: budget, used: 0 };
        // A 6 GB laptop's budget: 5226 MB, the target 163 MB under it.
        assert_eq!(f(5226 << 20).target() >> 20, 5226 - 5226 / 32 - 1);
        // A small budget keeps the least margin.
        assert_eq!(f(4096 << 20).target(), (4096 - 160) << 20);
        // A large one a thirty-second.
        assert_eq!(f(16 << 30).target(), (16 << 30) - (512 << 20));
    }

    #[test]
    fn the_card_past_its_target_thins_far_bands_only_and_holds() {
        let mut p = Pressure::default();
        // Raised to the card's most and held there, however long.
        assert_eq!(run(&mut p, OVER_TARGET, 100_000), (1..=CARD_OVER_MOST).collect::<Vec<_>>());
        // Refusals raise past it; the card past its target alone then
        // lowers back to its most, not below.
        let hot = Sample { refused: 5, pool_milli: 1000, ..OVER_TARGET };
        assert_eq!(run(&mut p, hot, RAISE_FRAMES * 2), [3, 4]);
        let levels = run(&mut p, OVER_TARGET, 1_000_000);
        assert_eq!(levels.last(), Some(&CARD_OVER_MOST));
        assert!(levels.iter().all(|&l| l >= CARD_OVER_MOST));
    }

    #[test]
    fn only_usage_past_a_valid_budget_can_thin_near_bands_without_refusals() {
        for budget in [EIGHT_GB_BUDGET, 16 * GIB] {
            let f = Figures { budget, system: budget, used: 0 };
            for (used, floor) in [
                (0, 0),
                (f.target(), 0),
                (f.target() + 1, 2),
                (budget, 2),
                (budget + 1, 4),
            ] {
                assert_eq!(Figures { used, ..f }.pressure_floor(), floor);
            }
        }
        assert_eq!(Figures { budget: 0, system: 0, used: GIB }.pressure_floor(), 0);
    }

    #[test]
    fn sustained_card_overruns_raise_to_four_then_recover_through_the_margin() {
        // #1905: both the moving DXGI budget and a lower launch cap.
        for (budget, used) in [(6629_u64, 6813_u64), (5800, 6377)] {
            let f = Figures { budget: budget << 20, system: 6629 << 20, used: used << 20 };
            let over = Sample { card_floor: f.pressure_floor(), ..CALM };
            let mut p = Pressure::default();
            for level in 1..=4 {
                assert!(run(&mut p, over, RAISE_FRAMES - 1).is_empty());
                assert_eq!(p.step(over), Some(level));
            }
            assert!(run(&mut p, over, 10_000).is_empty());
            let margin = Sample { card_floor: Figures { used: f.budget, ..f }.pressure_floor(), ..CALM };
            assert_eq!(run(&mut p, margin, LOWER_FRAMES * 3), [3, 2]);
            assert_eq!(run(&mut p, CALM, LOWER_FRAMES * 2), [1, 0]);
        }
    }

    #[test]
    fn brief_budget_crossings_reset_the_raise_and_recovery_timers() {
        let mut p = Pressure::default();
        assert_eq!(run(&mut p, OVER_TARGET, RAISE_FRAMES * 2), [1, 2]);
        let over = Sample { card_floor: MOST_PRESSURE, ..CALM };
        for _ in 0..10 {
            assert!(run(&mut p, over, RAISE_FRAMES - 1).is_empty());
            assert_eq!(p.step(OVER_TARGET), None);
        }
        assert_eq!(run(&mut p, over, RAISE_FRAMES * 2), [3, 4]);
        assert!(run(&mut p, OVER_TARGET, LOWER_FRAMES - 1).is_empty());
        assert_eq!(p.step(over), None);
        assert!(run(&mut p, OVER_TARGET, LOWER_FRAMES - 1).is_empty());
        assert_eq!(p.step(OVER_TARGET), Some(3));
        assert_eq!(run(&mut p, over, RAISE_FRAMES), [4]);
        assert!(run(&mut p, OVER_TARGET, LOWER_FRAMES * 2 - 1).is_empty());
        assert_eq!(p.step(OVER_TARGET), Some(3));
    }

    #[test]
    fn a_lowering_undone_soon_after_asks_for_a_longer_calm() {
        let mut p = Pressure::default();
        run(&mut p, PRESSED, RAISE_FRAMES * 2);
        assert_eq!(p.level, 2);
        assert_eq!(run(&mut p, CALM, LOWER_FRAMES), [1]);
        // Pressed again at once: a bounce.
        assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES), [2]);
        assert_eq!(p.bounces, 1);
        assert!(run(&mut p, CALM, LOWER_FRAMES * 2 - 1).is_empty());
        assert_eq!(run(&mut p, CALM, 1), [1]);
        // Bounces are bounded.
        for _ in 0..10 {
            run(&mut p, PRESSED, RAISE_FRAMES);
            run(&mut p, CALM, LOWER_FRAMES << MOST_BOUNCES);
        }
        assert!(p.bounces <= MOST_BOUNCES);
    }

    #[test]
    fn direct_upload_backoff_and_proactive_trim_thresholds_work() {
        let budget = 6800 << 20;
        let low = Figures { budget, system: budget, used: 5000 << 20 };
        let at85 = Figures { budget, system: budget, used: 5780 << 20 };
        let at88 = Figures { budget, system: budget, used: 5984 << 20 };
        let at95 = Figures { budget, system: budget, used: 6460 << 20 };
        assert!(!proactive_trim_needed(low));
        assert!(!proactive_trim_needed(at85), "8 GB cards must not churn cache at 85%");
        assert!(proactive_trim_needed(at95), "8 GB cards start proactive trim at 95%");
        assert!(direct_pressure_ok_for(low, 16 << 20, 88));
        assert!(!direct_pressure_ok_for(at88, 16 << 20, 88));
        assert!(direct_pressure_ok_for(at88, 16 << 20, 0));

        // 4 GB-class cards keep the earlier 85% proactive trim and tighten target by +256 MiB under FG.
        let small_budget = 3150 << 20;
        let small_at85 = Figures { budget: small_budget, system: small_budget, used: 2678 << 20 };
        assert!(proactive_trim_needed(small_at85));
        let t_no_fg = Figures::target_for(small_budget, false);
        let t_fg = Figures::target_for(small_budget, true);
        assert_eq!(t_no_fg - t_fg, ULTRA_TIGHT_FG_EXTRA_MARGIN);
        // 8 GB cards reserve EIGHT_GB_FG_EXTRA_MARGIN (192 MiB) when FG is active,
        // and 16 GB cards reserve NR_EXTRA_MARGIN (384 MiB) when DLSS 5 NR is active.
        assert_eq!(
            Figures::target_for(budget, false) - Figures::target_for(budget, true),
            EIGHT_GB_FG_EXTRA_MARGIN
        );
        let b16 = 15200 << 20;
        assert_eq!(
            Figures::target_for_mode(b16, true, false) - Figures::target_for_mode(b16, true, true),
            NR_EXTRA_MARGIN
        );

        // 4 GB-class cards with FG OFF keep hot Copies, Textures, up to 416 MiB of
        // Streamed (<90% budget), and up to 224 MiB of Geometry in fast local VRAM
        // (`DEFAULT`) while spilling overflow to `L0` so physical 4 GB VRAM stays
        // strictly below ~3.25 GiB dynamic DXGI budgets; when FG is ON/requested
        // (`fg_active`), tighter `192/160/256 MiB` caps reserve ~600+ MiB for FG.
        let b4 = 3400 << 20;
        let at50 = Figures { budget: b4, system: b4, used: 1700 << 20 };
        let at80 = Figures { budget: b4, system: b4, used: 2720 << 20 };
        let at89 = Figures { budget: b4, system: b4, used: 3026 << 20 };
        let at91 = Figures { budget: b4, system: b4, used: 3094 << 20 };
        let at_target = Figures { budget: b4, system: b4, used: at50.target() };
        assert!(!streamed_l0_spill_needed(at50, true, false));
        assert!(!streamed_l0_spill_needed(at80, true, false));
        assert!(!streamed_l0_spill_needed_with_pool(at50, 384 << 20, true, false));
        assert!(streamed_l0_spill_needed_with_pool(at50, 416 << 20, true, false));
        assert!(streamed_l0_spill_needed(at91, true, false));
        assert!(streamed_l0_spill_needed(at_target, true, false));
        assert!(streamed_l0_spill_needed(at80, true, true));
        assert!(!streamed_l0_spill_needed_with_pool(at50, 192 << 20, true, true));
        assert!(streamed_l0_spill_needed_with_pool(at50, 224 << 20, true, true));
        assert!(!geometry_l0_spill_needed(at50, true, false));
        assert!(!geometry_l0_spill_needed_with_pool(at50, 192 << 20, true, false));
        assert!(geometry_l0_spill_needed_with_pool(at50, 224 << 20, true, false));
        assert!(geometry_l0_spill_needed(at_target, true, false));
        assert!(geometry_l0_spill_needed(at89, true, true));
        assert!(!geometry_l0_spill_needed_with_pool(at50, 160 << 20, true, true));
        assert!(geometry_l0_spill_needed_with_pool(at50, 192 << 20, true, true));
        assert!(!texture_object_l0_spill_needed(at89, true, false));
        assert!(texture_object_l0_spill_needed(at_target, true, false));
        assert!(texture_object_l0_spill_needed(at89, true, true));
        assert!(!copies_l0_spill_needed(at50, 16 << 20, true, false));
        // 4 GB FG-off now caps Pool::Copies L1 VRAM at 448 MiB (prevents 500–638 MiB bloat).
        assert!(!copies_l0_spill_needed_with_pool(at50, 16 << 20, 400 << 20, true, false));
        assert!(copies_l0_spill_needed_with_pool(at50, 16 << 20, 448 << 20, true, false));
        // Opt-out cap (LARP_COPIES_CAP_MB=0) disables the 448 MiB ceiling.
        assert!(!copies_l0_spill_needed_with_cap(at50, 16 << 20, 512 << 20, true, false, 0));
        assert!(copies_l0_spill_needed(at_target, 16 << 20, true, false));
        assert!(copies_l0_spill_needed(at89, 16 << 20, true, true));
        assert!(!copies_l0_spill_needed_with_pool(at50, 16 << 20, 256 << 20, true, true));
        assert!(copies_l0_spill_needed_with_pool(at50, 16 << 20, 384 << 20, true, true));
        // 6 GB cards (5–6.25 GiB, e.g. GTX 1060 6 GB budget ~5176 MiB) use tighter
        // L1 caps (Copies 384/320, Geometry 448/384, Streamed 768/640 @ >=84%) to keep
        // ~1 GiB headroom under target_mb and prevent level=2..4 / kept=0 thrash.
        let b6 = 5176 << 20;
        let g6_low = Figures { budget: b6, system: b6, used: 3800 << 20 };
        let g6_85 = Figures { budget: b6, system: b6, used: 4400 << 20 };
        assert!(!copies_l0_spill_needed_with_pool(g6_low, 16 << 20, 352 << 20, false, false));
        assert!(copies_l0_spill_needed_with_pool(g6_low, 16 << 20, 384 << 20, false, false));
        assert!(copies_l0_spill_needed_with_pool(g6_low, 16 << 20, 320 << 20, false, true));
        // With `LARP_REMONO_GEOMETRY_HEADROOM` (default ON), 6 GB cards with >= 128 MiB
        // margin below `target()` (`g6_low`) expand Geometry L1 up to 768 MiB (FG OFF)
        // and 512 MiB (FG ON), falling back to 448 / 384 MiB once close to `target()`.
        assert!(!geometry_l0_spill_needed_with_pool(g6_low, 448 << 20, false, false));
        assert!(!geometry_l0_spill_needed_with_pool(g6_low, 700 << 20, false, false));
        assert!(geometry_l0_spill_needed_with_pool(g6_low, 768 << 20, false, false));
        assert!(!geometry_l0_spill_needed_with_pool(g6_low, 384 << 20, false, true));
        assert!(geometry_l0_spill_needed_with_pool(g6_low, 512 << 20, false, true));
        let g6_near_target = Figures { used: g6_low.target().saturating_sub(64 << 20), ..g6_low };
        assert!(geometry_l0_spill_needed_with_pool(g6_near_target, 448 << 20, false, false));
        assert!(geometry_l0_spill_needed_with_pool(g6_near_target, 384 << 20, false, true));
        assert_eq!(VramTier::from_bytes(4 << 30), VramTier::Gb4);
        assert_eq!(VramTier::from_bytes(6029 << 20), VramTier::Gb6);
        assert_eq!(VramTier::from_bytes(8192 << 20), VramTier::Gb8);
        assert_eq!(VramTier::from_bytes(16 << 30), VramTier::Gb10Plus);
        assert!(!streamed_l0_spill_needed_with_pool(g6_low, 768 << 20, false, false));
        assert!(streamed_l0_spill_needed_with_pool(g6_85, 768 << 20, false, false));
        assert!(streamed_l0_spill_needed_with_pool(g6_85, 640 << 20, false, true));

        // 8 GB cards (6.25–10 GiB) spill Pool::Copies at 512/448 MiB, Pool::Geometry at
        // 768/640 MiB (or WDDM tight), and overflow Pool::Streamed at 1152/1024 MiB (>=86% budget)
        // or WDDM tight — preventing Geometry/Streamed bloat from triggering level=2/kept=0 thrash.
        assert!(!streamed_l0_spill_needed_with_pool(low, 600 << 20, false, false));
        // Below 75% DXGI budget (`low` = 73.5%), WDDM tight alone must not empty L1; at 85% (`at85`) it does.
        assert!(!streamed_l0_spill_needed_with_governor(low, 600 << 20, false, false, true));
        assert!(streamed_l0_spill_needed_with_governor(at85, 600 << 20, false, false, true));
        assert!(streamed_l0_spill_needed_with_pool(at88, 1152 << 20, false, false));
        assert!(streamed_l0_spill_needed_with_pool(at88, 1024 << 20, false, true));
        assert!(streamed_l0_spill_needed(Figures { used: low.target(), ..low }, false, false));
        assert!(!geometry_l0_spill_needed_with_pool(low, 600 << 20, false, false));
        assert!(geometry_l0_spill_needed_with_pool(low, 768 << 20, false, false));
        assert!(geometry_l0_spill_needed_with_pool(low, 640 << 20, false, true));
        assert!(!geometry_l0_spill_needed_with_governor(low, 400 << 20, false, false, true, None));
        assert!(geometry_l0_spill_needed_with_governor(at85, 400 << 20, false, false, true, None));
        assert!(!geometry_l0_spill_needed_with_governor(low, 900 << 20, false, false, false, Some(0)));
        assert!(!copies_l0_spill_needed_with_pool(low, 16 << 20, 480 << 20, false, false));
        assert!(copies_l0_spill_needed_with_pool(low, 16 << 20, 512 << 20, false, false));
        assert!(!copies_l0_spill_needed_with_pool(low, 16 << 20, 400 << 20, false, true));
        assert!(copies_l0_spill_needed_with_pool(low, 16 << 20, 448 << 20, false, true));
        assert!(!copies_l0_spill_needed_with_cap(low, 16 << 20, 600 << 20, false, false, 0));
        assert!(copies_l0_spill_needed_with_cap(low, 16 << 20, 448 << 20, false, false, 448 << 20));
        assert!(copies_l0_spill_needed(Figures { used: low.target(), ..low }, 16 << 20, false, false));
        // 12+ GB cards keep Pool::Copies uncapped unless overridden.
        assert_eq!(effective_copies_cap_for(12 << 30, false, false, None), 0);
        assert_eq!(effective_copies_cap_for(12 << 30, false, true, None), 0);
    }

    #[test]
    fn target_does_not_reenter_look_lock() {
        // `look()`, `may_place()`, and `placement_room()` run while holding `LOOK`.
        // Verify none of the budget-aware FG helpers re-enter `figures()` / `LOOK.lock()`.
        let _guard = LOOK.lock().unwrap_or_else(|e| e.into_inner());
        let f4 = Figures { budget: 3267 << 20, system: 3267 << 20, used: 2000 << 20 };
        let f16 = Figures { budget: 15200 << 20, system: 15200 << 20, used: 8000 << 20 };
        assert!(f4.target() < f4.budget);
        assert!(f16.target() < f16.budget);
        let _ = placement_room_since(f4, 0, upscaler_on_for(f4.budget));
        let _ = compaction_threshold(f4);
        assert_eq!(placement_cap(f4.budget, false) - placement_cap(f4.budget, true), UPSCALER_ROOM);
    }
}
