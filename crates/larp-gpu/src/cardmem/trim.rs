//! Proactive age-tiered background VRAM trimmer (`LARP_VRAM_TRIM`, default ON).
//!
//! Runs on a dedicated low-priority `remono-vram-trim` thread (raised to normal
//! priority only across brief `try_lock` scans) so kept mip caches, idle loose
//! shadow windows, and empty D3D12 slabs/heaps are shed smoothly before WDDM
//! paging stalls occur. In `Tier::Calm` (`< 70%` of budget and below target),
//! `rules::goal` returns `0` so large-VRAM GPUs incur zero steady-state lock work.

pub(crate) mod rules;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(crate) use rules::{Load, Tier};

const EMPTY_HEAP_BASE_COOLDOWN_TICKS: u64 = 4;
const EMPTY_HEAP_MAX_COOLDOWN_TICKS: u64 = 120;
const RAM_RELIEF_POLL_TICKS: u64 = 5_000 / rules::TICK_MS;
const RAM_RELIEF_COOLDOWN_TICKS: u64 = 30_000 / rules::TICK_MS;
const RAM_RELIEF_LOW_AVAIL_MIB: u64 = 1536;
const RAM_RELIEF_TIGHT_AVAIL_MIB: u64 = 4096;
const RAM_RELIEF_HIGH_COMMIT_PCT: u64 = 88;
const RAM_RELIEF_CRITICAL_COMMIT_PCT: u64 = 94;

static RAM_RELIEF_HOOK: OnceLock<fn() -> usize> = OnceLock::new();
static RAM_RELIEF_RUNS: AtomicU64 = AtomicU64::new(0);
static RAM_RELIEF_BYTES: AtomicU64 = AtomicU64::new(0);

/// Registers a host callback (typically dropping decoded zlib working-set blocks
/// and forcing a `mimalloc` purge) invoked automatically on the background trim
/// thread whenever host RAM or commit-charge nears paging exhaustion.
pub fn register_ram_relief(hook: fn() -> usize) {
    let _ = RAM_RELIEF_HOOK.set(hook);
}

fn ram_relief_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse_enabled(std::env::var("LARP_RAM_RELIEF").ok().as_deref()))
}

pub(crate) fn ram_pressure_triggered(avail_phys_mib: u64, commit_used_pct: u64) -> bool {
    avail_phys_mib < RAM_RELIEF_LOW_AVAIL_MIB
        || commit_used_pct >= RAM_RELIEF_CRITICAL_COMMIT_PCT
        || (avail_phys_mib < RAM_RELIEF_TIGHT_AVAIL_MIB && commit_used_pct >= RAM_RELIEF_HIGH_COMMIT_PCT)
}

#[cfg(windows)]
fn query_host_memory_pressure() -> Option<(u64, u64)> {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    }
    let mut st = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    // SAFETY: properly sized MEMORYSTATUSEX buffer.
    if unsafe { GlobalMemoryStatusEx(&mut st) } == 0 || st.ull_total_page_file == 0 {
        return None;
    }
    let avail_phys_mib = st.ull_avail_phys >> 20;
    let commit_used = st.ull_total_page_file.saturating_sub(st.ull_avail_page_file);
    let commit_pct = commit_used.saturating_mul(100) / st.ull_total_page_file;
    Some((avail_phys_mib, commit_pct))
}

#[cfg(not(windows))]
fn query_host_memory_pressure() -> Option<(u64, u64)> {
    None
}

fn maybe_run_ram_relief(ticks: u64, next_allowed_tick: &mut u64) {
    if !ram_relief_on() || ticks < *next_allowed_tick || !ticks.is_multiple_of(RAM_RELIEF_POLL_TICKS) {
        return;
    }
    let Some(hook) = RAM_RELIEF_HOOK.get() else { return };
    let Some((avail_mib, commit_pct)) = query_host_memory_pressure() else { return };
    if !ram_pressure_triggered(avail_mib, commit_pct) {
        return;
    }
    let freed = hook() as u64;
    RAM_RELIEF_RUNS.fetch_add(1, Ordering::Relaxed);
    RAM_RELIEF_BYTES.fetch_add(freed, Ordering::Relaxed);
    *next_allowed_tick = ticks.saturating_add(RAM_RELIEF_COOLDOWN_TICKS);
    tracing::info!(
        avail_phys_mib = avail_mib,
        commit_pct,
        freed_mb = freed >> 20,
        runs = RAM_RELIEF_RUNS.load(Ordering::Relaxed),
        "ram relief: purged disposable decoded cache & allocator pages under host memory pressure (LARP_RAM_RELIEF=0 disables)"
    );
}

pub(crate) fn parse_enabled(raw: Option<&str>) -> bool {
    !matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_enabled(std::env::var("LARP_VRAM_TRIM").ok().as_deref());
        tracing::info!(
            on,
            "card memory: proactive age-tiered VRAM trim {} (LARP_VRAM_TRIM: calm <75% [0 work], \
             >=75% 60s, >=85% 30s, >=95%/target 5s, >=100% 2s)",
            if on { "on" } else { "off" }
        );
        on
    })
}

pub(crate) trait Sources {
    /// Trims kept mip cache older than `(ms, frames)` up to `(goal, most)` and returns `(dropped_count, dropped_bytes)`.
    fn trim_mips(&mut self, ms: u64, frames: u64, goal: u64, most: usize) -> (u64, u64);
    /// Trims idle loose shadow windows older than `(ms, frames)` up to `(goal, most)`.
    fn trim_windows(&mut self, ms: u64, frames: u64, goal: u64, most: usize) -> (u64, u64);
    /// Releases empty spare slabs/heaps and returns bytes reclaimed (`0` when no-op).
    fn release_empty_heaps(&mut self, tier: Tier, freed_bytes: u64) -> u64;
}

pub(crate) struct State {
    tier: Tier,
    ticks: u64,
    stretch: u64,
    second: [u64; 2],
    window: VecDeque<[u64; 2]>,
    quiet_s: u64,
    empty_heap_next_tick: u64,
    empty_heap_noop_streak: u32,
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

impl State {
    pub(crate) fn new() -> Self {
        Self {
            tier: Tier::Calm,
            ticks: 0,
            stretch: 1,
            second: [0; 2],
            window: VecDeque::new(),
            quiet_s: 0,
            empty_heap_next_tick: 0,
            empty_heap_noop_streak: 0,
        }
    }

    pub(crate) fn stretch(&self) -> u64 {
        self.stretch
    }
}

#[derive(Debug, Default)]
pub(crate) struct Tick {
    pub(crate) tier: Option<Tier>,
    pub(crate) was: Option<Tier>,
    pub(crate) passed: bool,
    pub(crate) goal: u64,
    pub(crate) mips_gone: [u64; 2],
    pub(crate) windows_gone: [u64; 2],
    pub(crate) heaps_reclaimed: u64,
}

impl Tick {
    pub(crate) fn total_bytes(&self) -> u64 {
        self.mips_gone[1]
            .saturating_add(self.windows_gone[1])
            .saturating_add(self.heaps_reclaimed)
    }
}

pub(crate) fn step(
    state: &mut State,
    load: Option<Load>,
    sources: &mut impl Sources,
    at_once: bool,
    back: u64,
) -> Tick {
    state.ticks = state.ticks.saturating_add(1);
    state.second[1] = state.second[1].saturating_add(back);
    if state.ticks.is_multiple_of(1000 / rules::TICK_MS) {
        state.window.push_back(state.second);
        if state.window.len() > rules::WINDOW_S {
            state.window.pop_front();
        }
        state.quiet_s = if state.second[1] > 0 { 0 } else { state.quiet_s.saturating_add(1) };
        let [let_go, back_soon] = state
            .window
            .iter()
            .fold([0u64, 0u64], |s, w| [s[0].saturating_add(w[0]), s[1].saturating_add(w[1])]);
        let (next_stretch, eased) = rules::stretch(state.stretch, let_go, back_soon, state.quiet_s);
        state.stretch = next_stretch;
        if eased {
            state.quiet_s = 0;
        }
        state.second = [0; 2];
    }

    let was = state.tier;
    let tier = load.map_or(Tier::Calm, |l| rules::tier(&l, was));
    state.tier = tier;
    if tier < Tier::Critical {
        state.empty_heap_noop_streak = 0;
        state.empty_heap_next_tick = 0;
    }
    let mut out = Tick {
        tier: Some(tier),
        was: Some(was),
        ..Tick::default()
    };
    let Some(load) = load else { return out };

    let regular = state.ticks.is_multiple_of(u64::from(tier.pass().every));
    let due = at_once || tier > was || regular;
    if !due {
        return out;
    }

    let goal = rules::goal(&load, tier);
    out.goal = goal;
    if goal == 0 {
        return out;
    }

    out.passed = true;
    let pass = tier.pass();
    let cap_bytes = goal.min(pass.most_bytes);
    let stretch = rules::effective_stretch(state.stretch);

    let (m_obj, m_bytes) = sources.trim_mips(
        pass.idle_ms.saturating_mul(stretch),
        pass.idle_frames.saturating_mul(stretch),
        cap_bytes,
        pass.most,
    );
    out.mips_gone = [m_obj, m_bytes];
    let left_bytes = cap_bytes.saturating_sub(m_bytes);
    let left_obj = pass.most.saturating_sub(m_obj as usize);
    let (w_obj, w_bytes) = if left_bytes > 0 && left_obj > 0 {
        sources.trim_windows(
            pass.idle_ms.saturating_mul(stretch),
            pass.idle_frames.saturating_mul(stretch),
            left_bytes,
            left_obj,
        )
    } else {
        (0, 0)
    };
    out.windows_gone = [w_obj, w_bytes];

    let freed_bytes = m_bytes.saturating_add(w_bytes);
    state.second[0] = state.second[0].saturating_add(m_obj.saturating_add(w_obj));

    let escalated = tier > was && tier >= Tier::Warm;
    let should_release = if freed_bytes > 0 || escalated {
        true
    } else if tier >= Tier::Warm {
        state.ticks >= state.empty_heap_next_tick
    } else {
        false
    };
    if should_release {
        let reclaimed = sources.release_empty_heaps(tier, freed_bytes);
        out.heaps_reclaimed = reclaimed;
        if freed_bytes > 0 || reclaimed > 0 {
            state.empty_heap_noop_streak = 0;
            state.empty_heap_next_tick = state.ticks.saturating_add(EMPTY_HEAP_BASE_COOLDOWN_TICKS);
        } else {
            state.empty_heap_noop_streak = state.empty_heap_noop_streak.saturating_add(1).min(5);
            let backoff = (EMPTY_HEAP_BASE_COOLDOWN_TICKS << state.empty_heap_noop_streak)
                .min(EMPTY_HEAP_MAX_COOLDOWN_TICKS);
            state.empty_heap_next_tick = state.ticks.saturating_add(backoff);
        }
    }
    out
}

static TIER: AtomicU8 = AtomicU8::new(Tier::Calm as u8);
static STRETCH_NOW: AtomicU64 = AtomicU64::new(1);
static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::new()));
static AT_ONCE: AtomicBool = AtomicBool::new(false);
static THREAD: OnceLock<std::thread::Thread> = OnceLock::new();
/// `[passes, wakes, max_pass_us, mips_objs, mips_bytes, win_objs, win_bytes, heaps_bytes]`.
static TOTALS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

#[cfg(windows)]
struct Raised;

#[cfg(windows)]
impl Raised {
    fn enter() -> Self {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_NORMAL};
        // SAFETY: plain priority boost on the current background worker thread.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL) };
        Self
    }
}

#[cfg(windows)]
impl Drop for Raised {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        // SAFETY: restoring background worker priority.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    }
}

struct Live;

impl Sources for Live {
    fn trim_mips(&mut self, ms: u64, frames: u64, goal: u64, most: usize) -> (u64, u64) {
        #[cfg(windows)]
        let _raised = Raised::enter();
        crate::mips::trim_kept_goal(ms, frames, goal, most)
    }

    fn trim_windows(&mut self, ms: u64, frames: u64, goal: u64, most: usize) -> (u64, u64) {
        #[cfg(windows)]
        let _raised = Raised::enter();
        crate::shadow::trim_idle_windows_goal(ms, frames, goal, most)
    }

    fn release_empty_heaps(&mut self, tier: Tier, freed_bytes: u64) -> u64 {
        let mut reclaimed = crate::directslab::reclaim();
        if tier >= Tier::Warm || freed_bytes > 0 {
            reclaimed = reclaimed.saturating_add(crate::ownedslab::sweep_now());
            reclaimed = reclaimed.saturating_add(crate::heaps::trim_idle_card_spare_now());
        } else {
            reclaimed = reclaimed.saturating_add(crate::ownedslab::sweep());
            reclaimed = reclaimed.saturating_add(crate::heaps::trim_idle_card_spare());
        }
        if tier >= Tier::Critical {
            reclaimed = reclaimed.saturating_add(crate::directslab::reclaim());
        }
        reclaimed
    }
}

/// Starts the dedicated `remono-vram-trim` thread once when `LARP_VRAM_TRIM` is enabled.
pub(crate) fn start() {
    if !on() || THREAD.get().is_some() {
        return;
    }
    let made = std::thread::Builder::new().name("remono-vram-trim".to_owned()).spawn(|| {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::{
                GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
            };
            // SAFETY: lowering our own background trimmer thread priority.
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        }
        let mut ticks_since_log = 0u64;
        let mut ram_ticks = 0u64;
        let mut ram_next_allowed = 0u64;
        loop {
            std::thread::park_timeout(Duration::from_millis(rules::TICK_MS));
            ram_ticks = ram_ticks.saturating_add(1);
            maybe_run_ram_relief(ram_ticks, &mut ram_next_allowed);
            live_tick(AT_ONCE.swap(false, Ordering::AcqRel), &mut ticks_since_log);
        }
    });
    match made {
        Ok(handle) => {
            let _ = THREAD.set(handle.thread().clone());
        }
        Err(e) => tracing::warn!(error = %e, "card memory: could not spawn remono-vram-trim worker"),
    }
}

pub(crate) fn wake() {
    if !on() {
        return;
    }
    AT_ONCE.store(true, Ordering::Release);
    if let Some(thread) = THREAD.get() {
        thread.unpark();
    }
}

fn live_tick(at_once: bool, ticks_since_log: &mut u64) {
    if !on() {
        return;
    }
    let Some(f) = super::cached_figures() else { return };
    if f.budget == 0 {
        return;
    }
    let load = Load { used: f.used, budget: f.budget, target: f.target() };
    let back = crate::mips::take_trim_thrash_back();
    let began = Instant::now();
    let (tick, stretch) = {
        let Ok(mut state) = STATE.try_lock() else { return };
        let mut sources = Live;
        let tick = step(&mut state, Some(load), &mut sources, at_once, back);
        (tick, state.stretch())
    };
    let elapsed_us = began.elapsed().as_micros() as u64;
    let tier = tick.tier.unwrap_or(Tier::Calm);
    let was = tick.was.unwrap_or(Tier::Calm);
    TIER.store(tier as u8, Ordering::Relaxed);
    STRETCH_NOW.store(stretch, Ordering::Relaxed);
    if tick.passed {
        TOTALS[0].fetch_add(1, Ordering::Relaxed);
        TOTALS[2].fetch_max(elapsed_us, Ordering::Relaxed);
    }
    if at_once {
        TOTALS[1].fetch_add(1, Ordering::Relaxed);
    }
    if tick.mips_gone[0] > 0 {
        TOTALS[3].fetch_add(tick.mips_gone[0], Ordering::Relaxed);
        TOTALS[4].fetch_add(tick.mips_gone[1], Ordering::Relaxed);
    }
    if tick.windows_gone[0] > 0 {
        TOTALS[5].fetch_add(tick.windows_gone[0], Ordering::Relaxed);
        TOTALS[6].fetch_add(tick.windows_gone[1], Ordering::Relaxed);
    }
    if tick.heaps_reclaimed > 0 {
        TOTALS[7].fetch_add(tick.heaps_reclaimed, Ordering::Relaxed);
    }

    *ticks_since_log += 1;
    let changed = tick.was != tick.tier;
    if changed || (*ticks_since_log >= 30_000 / rules::TICK_MS && (tick.total_bytes() > 0 || tier != Tier::Calm)) {
        *ticks_since_log = 0;
        tracing::info!(
            "vram trim: tier {}{}; use {}% ({} / {} MB); evicted kept-mips {} ({} MB), windows {} ({} MB), slabs {} MB",
            tier.name(),
            if changed { format!(" (was {})", was.name()) } else { String::new() },
            load.used_pct(),
            load.used >> 20,
            load.budget >> 20,
            TOTALS[3].load(Ordering::Relaxed),
            TOTALS[4].load(Ordering::Relaxed) >> 20,
            TOTALS[5].load(Ordering::Relaxed),
            TOTALS[6].load(Ordering::Relaxed) >> 20,
            TOTALS[7].load(Ordering::Relaxed) >> 20,
        );
    }
}

pub(crate) fn summary_line() -> String {
    if !on() {
        return "; vram trim (LARP_VRAM_TRIM): off".to_owned();
    }
    let tier = Tier::of(TIER.load(Ordering::Relaxed));
    format!(
        "; vram trim (LARP_VRAM_TRIM): tier {}, stretch x{}, {} passes (max {} us), kept-mips {} ({} MB), windows {} ({} MB), slabs {} MB",
        tier.name(),
        STRETCH_NOW.load(Ordering::Relaxed),
        TOTALS[0].load(Ordering::Relaxed),
        TOTALS[2].load(Ordering::Relaxed),
        TOTALS[3].load(Ordering::Relaxed),
        TOTALS[4].load(Ordering::Relaxed) >> 20,
        TOTALS[5].load(Ordering::Relaxed),
        TOTALS[6].load(Ordering::Relaxed) >> 20,
        TOTALS[7].load(Ordering::Relaxed) >> 20,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockSources {
        mips_calls: u32,
        win_calls: u32,
        heap_calls: u32,
        mips_free: u64,
        win_free: u64,
        heap_free: u64,
    }

    impl Sources for MockSources {
        fn trim_mips(&mut self, _ms: u64, _frames: u64, goal: u64, most: usize) -> (u64, u64) {
            self.mips_calls += 1;
            let bytes = self.mips_free.min(goal);
            let objs = if bytes > 0 { (most as u64).min(2) } else { 0 };
            (objs, bytes)
        }

        fn trim_windows(&mut self, _ms: u64, _frames: u64, goal: u64, most: usize) -> (u64, u64) {
            self.win_calls += 1;
            let bytes = self.win_free.min(goal);
            let objs = if bytes > 0 { (most as u64).min(1) } else { 0 };
            (objs, bytes)
        }

        fn release_empty_heaps(&mut self, _tier: Tier, _freed_bytes: u64) -> u64 {
            self.heap_calls += 1;
            self.heap_free
        }
    }

    #[test]
    fn calm_tier_below_target_does_zero_work() {
        let mut state = State::new();
        let mut src = MockSources { mips_calls: 0, win_calls: 0, heap_calls: 0, mips_free: 10 << 20, win_free: 0, heap_free: 4 << 20 };
        let load = Load { used: 8 << 30, budget: 15 << 30, target: 14 << 30 };
        for _ in 0..8 {
            let tick = step(&mut state, Some(load), &mut src, true, 0);
            assert_eq!(tick.tier, Some(Tier::Calm));
            assert_eq!(tick.goal, 0);
            assert!(!tick.passed);
        }
        assert_eq!((src.mips_calls, src.win_calls, src.heap_calls), (0, 0, 0));
    }

    #[test]
    fn tier_hysteresis_and_active_reclaim_on_tight_vram() {
        let mut state = State::new();
        let mut src = MockSources {
            mips_calls: 0,
            win_calls: 0,
            heap_calls: 0,
            mips_free: 32 << 20,
            win_free: 16 << 20,
            heap_free: 8 << 20,
        };
        let budget = 4u64 << 30;
        let target = budget - (budget / 32).max(256 << 20);
        // 86% -> Warm, immediate reclaim on escalation.
        let warm = Load { used: (budget * 86) / 100, budget, target };
        let tick = step(&mut state, Some(warm), &mut src, false, 0);
        assert_eq!(tick.tier, Some(Tier::Warm));
        assert!(tick.passed);
        assert_eq!(tick.mips_gone[1], 32 << 20);
        assert_eq!(tick.windows_gone[1], 16 << 20);
        assert_eq!(tick.heaps_reclaimed, 8 << 20);

        // Drop to 82% (within 4% GAP of 85%) -> holds Warm without chattering.
        let hold = Load { used: (budget * 82) / 100, budget, target };
        assert_eq!(rules::tier(&hold, Tier::Warm), Tier::Warm);
        // Drop to 79% -> drops cleanly to Steady.
        let drop_steady = Load { used: (budget * 79) / 100, budget, target };
        assert_eq!(rules::tier(&drop_steady, Tier::Warm), Tier::Steady);

        // Healthy 6 GB card at 92% (below target 5,093 MiB / 5,257 MiB) stays Warm, never Critical!
        let gtx6 = Load { used: 4860 << 20, budget: 5257 << 20, target: 5093 << 20 };
        assert_eq!(rules::tier(&gtx6, Tier::Warm), Tier::Warm);
        // Crossing target enters Critical cleanly.
        let gtx6_target = Load { used: 5100 << 20, budget: 5257 << 20, target: 5093 << 20 };
        assert_eq!(rules::tier(&gtx6_target, Tier::Warm), Tier::Critical);
    }

    #[test]
    fn thrash_backoff_doubles_and_eases_down() {
        assert_eq!(rules::stretch(1, 8, 4, 0), (2, false));
        assert_eq!(rules::stretch(2, 8, 4, 0), (4, false));
        assert_eq!(rules::stretch(4, 8, 4, 0), (4, false));
        assert_eq!(rules::stretch(4, 0, 0, rules::EASE_S), (2, true));
        assert_eq!(rules::stretch(2, 0, 0, rules::EASE_S), (1, true));
    }

    #[test]
    fn ram_pressure_thresholds_protect_16gb_systems() {
        assert!(!ram_pressure_triggered(4096, 65));
        assert!(!ram_pressure_triggered(1536, 87));
        // 64 GB host with 25 GiB free physical RAM should not purge at 90% virtual commit.
        assert!(!ram_pressure_triggered(25877, 90));
        // Critical commit exhaustion still triggers on any host.
        assert!(ram_pressure_triggered(25877, 94));
        assert!(ram_pressure_triggered(1200, 60));
        assert!(ram_pressure_triggered(3200, 88));
        assert!(ram_pressure_triggered(512, 95));
    }
}
