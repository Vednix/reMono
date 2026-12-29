//! Proactive age-tiered VRAM trim policy rules: 5-tier pressure curve,
//! downward hysteresis, precise byte goal, candidate selection, and thrash
//! backoff (`stretch`).

/// 5-tier VRAM pressure curve over card VRAM usage vs effective OS budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum Tier {
    /// `< 75%` of budget (below target: `goal == 0`, zero work).
    Calm = 0,
    /// `>= 75%` of budget: trim items untouched for `60 s`.
    Steady,
    /// `>= 85%` of budget (below target): trim items untouched for `30 s`.
    Warm,
    /// `>= 95%` of budget or `used >= target`: trim items untouched for `5 s`.
    Critical,
    /// `>= 100%` of budget (or draining back to target): trim items untouched
    /// for `2 s`.
    Over,
}

impl Tier {
    pub(crate) const ALL: [Tier; 5] = [
        Tier::Calm,
        Tier::Steady,
        Tier::Warm,
        Tier::Critical,
        Tier::Over,
    ];

    pub(crate) fn of(level: u8) -> Tier {
        Tier::ALL[usize::from(level).min(Tier::ALL.len() - 1)]
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Tier::Calm => "calm",
            Tier::Steady => "steady",
            Tier::Warm => "warm",
            Tier::Critical => "critical",
            Tier::Over => "over-budget",
        }
    }

    pub(crate) const fn entry(self) -> u64 {
        match self {
            Tier::Calm => 0,
            Tier::Steady => 75,
            Tier::Warm => 85,
            Tier::Critical => 95,
            Tier::Over => 100,
        }
    }

    pub(crate) const fn pass(self) -> Pass {
        const MB: u64 = 1 << 20;
        match self {
            Tier::Calm => Pass {
                idle_ms: 300_000,
                idle_frames: 9_000,
                most: 4,
                most_bytes: 64 * MB,
                every: 4,
            },
            Tier::Steady => Pass {
                idle_ms: 60_000,
                idle_frames: 1_800,
                most: 8,
                most_bytes: 64 * MB,
                every: 4,
            },
            Tier::Warm => Pass {
                idle_ms: 30_000,
                idle_frames: 900,
                most: 16,
                most_bytes: 128 * MB,
                every: 2,
            },
            Tier::Critical => Pass {
                idle_ms: 5_000,
                idle_frames: 150,
                most: 32,
                most_bytes: 256 * MB,
                every: 1,
            },
            Tier::Over => Pass {
                idle_ms: 2_000,
                idle_frames: 60,
                most: 64,
                most_bytes: 512 * MB,
                every: 1,
            },
        }
    }
}

/// Downward hysteresis margin in percentage points.
pub(crate) const GAP: u64 = 4;

/// Background worker park interval in milliseconds.
pub(crate) const TICK_MS: u64 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pass {
    pub(crate) idle_ms: u64,
    pub(crate) idle_frames: u64,
    pub(crate) most: usize,
    pub(crate) most_bytes: u64,
    pub(crate) every: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Load {
    pub(crate) used: u64,
    pub(crate) budget: u64,
    pub(crate) target: u64,
}

impl Load {
    pub(crate) fn used_pct(&self) -> u64 {
        if self.budget == 0 {
            return 0;
        }
        (u128::from(self.used).saturating_mul(100) / u128::from(self.budget)) as u64
    }
}

#[inline]
fn pct_bytes(budget: u64, pct: u64) -> u64 {
    (u128::from(budget).saturating_mul(u128::from(pct)) / 100) as u64
}

/// Computes the next pressure tier with 4% downward hysteresis.
pub(crate) fn tier(load: &Load, was: Tier) -> Tier {
    if load.budget == 0 {
        return Tier::Calm;
    }
    if load.used >= load.budget || (was == Tier::Over && load.used > load.target) {
        return Tier::Over;
    }
    let pct = load.used_pct();
    // Respect `load.target` so 4 GB cards with tighter target ratios still escalate
    // to Critical once VRAM reaches target, while healthy 6–8 GB cards at 88–94%
    // (still hundreds of MiB below target) stay gently in Warm instead of panic-evicting.
    let reached = if load.target > 0 && load.used >= load.target {
        Tier::Critical
    } else {
        [Tier::Critical, Tier::Warm, Tier::Steady]
            .into_iter()
            .find(|t| pct >= t.entry())
            .unwrap_or(Tier::Calm)
    };
    let held = was.min(Tier::Critical);
    if reached < held && pct.saturating_add(GAP) >= held.entry() {
        held
    } else {
        reached
    }
}

/// Computes bytes to reclaim toward the tier's hysteresis line.
/// In `Tier::Calm` below target, returns `0` so large-VRAM cards do zero work.
pub(crate) fn goal(load: &Load, tier: Tier) -> u64 {
    if load.budget == 0 {
        return 0;
    }
    let line = |pct: u64| load.used.saturating_sub(pct_bytes(load.budget, pct));
    match tier {
        Tier::Calm => load.used.saturating_sub(load.target),
        Tier::Steady | Tier::Warm | Tier::Critical => line(tier.entry().saturating_sub(GAP)),
        Tier::Over => load
            .used
            .saturating_sub(load.target)
            .max(line(Tier::Critical.entry().saturating_sub(GAP))),
    }
}

pub(crate) const STRETCH_MOST: u64 = 4;
pub(crate) const WINDOW_S: usize = 10;
pub(crate) const EASE_S: u64 = 30;

pub(crate) fn effective_stretch(stretch: u64) -> u64 {
    stretch.clamp(1, STRETCH_MOST)
}

/// Updates thrash-backoff stretch (`1x -> 2x -> 4x`) from rolling counts.
pub(crate) fn stretch(was: u64, let_go: u64, back: u64, quiet_s: u64) -> (u64, bool) {
    let was = was.clamp(1, STRETCH_MOST);
    if back >= 4 && back.saturating_mul(4) >= let_go {
        ((was.saturating_mul(2)).min(STRETCH_MOST), false)
    } else if quiet_s >= EASE_S && was > 1 {
        ((was / 2).max(1), true)
    } else {
        (was, false)
    }
}
