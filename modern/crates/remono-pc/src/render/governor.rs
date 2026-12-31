//! Proactive WDDM local-VRAM governor (`LARP_REMONO_MEMORY_GOVERNOR`, default on, `=0` opts out).
//!
//! Tracks real local-resident vs kernel-demoted bytes and cross-process VRAM pressure so the
//! renderer trims unused texture mips and idle heaps before Windows spills heaps over PCIe.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::residency::{self, Local};

const MIB: u64 = 1 << 20;
const EVERY: Duration = Duration::from_millis(50);
const RETRY: Duration = Duration::from_secs(30);
const CALM: Duration = Duration::from_millis(750);
const FRESH: Duration = Duration::from_millis(500);

fn enabled(setting: Option<&str>) -> bool {
    !setting
        .map(str::trim)
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Reserve headroom kept free for streaming bursts before unused texture mips are trimmed.
fn leaves(effective: u64) -> u64 {
    match effective >> 30 {
        0..=4 => 384 * MIB,
        5..=6 => 512 * MIB,
        10..=13 => 1536 * MIB,
        _ => 960 * MIB,
    }
}

#[derive(Clone, Copy, Debug)]
struct Look {
    local: Local,
    /// Effective ceiling this process can occupy locally once demoted heaps return.
    ceiling: u64,
    reserve: u64,
    free: u64,
}

impl Look {
    fn of(dedicated: u64, [used, budget]: [u64; 2], local: Local) -> Option<Self> {
        if budget == 0 || local.all > dedicated {
            return None;
        }
        // Keep a 5% guard below physical capacity so 32 MiB heaps still land locally.
        let others = local.all.checked_sub(local.resident())?;
        let fits = dedicated / 20 * 19;
        let ceiling = budget.min(fits.saturating_sub(others));
        let free = ceiling.saturating_sub(local.requested.max(used));
        let tier_bytes = if ceiling <= 6144 * MIB {
            dedicated.min(ceiling)
        } else {
            dedicated
        };
        Some(Self {
            local,
            ceiling,
            reserve: leaves(tier_bytes),
            free,
        })
    }

    fn target(self) -> u64 {
        self.ceiling.saturating_sub(self.reserve)
    }
}

#[derive(Default)]
struct Rule {
    tight: bool,
    urgent: bool,
    calm: Option<Instant>,
}

impl Rule {
    fn step(&mut self, now: Instant, look: Look) {
        let hyst = if look.ceiling <= 4096 * MIB {
            128 * MIB
        } else {
            256 * MIB
        };
        let near_full = look.free < look.reserve.saturating_add(hyst);
        // AMD drivers with FSR FG 2x keep ~24-32 MiB of small persistent demoted allocations
        // even with 2-3+ GiB of free local VRAM. Only trigger tight/urgent on modest demotions
        // when headroom is actually near the reserve ceiling, or on large real spills (>=192/256 MiB).
        let demoted_tight = (near_full && look.local.demoted >= 48 * MIB) || look.local.demoted >= 192 * MIB;
        let demoted_urgent = (near_full && look.local.demoted >= 64 * MIB) || look.local.demoted >= 256 * MIB;
        if look.free < look.reserve || demoted_tight {
            self.tight = true;
            self.calm = None;
        } else if near_full {
            self.calm = None;
        } else if self.tight && now.saturating_duration_since(*self.calm.get_or_insert(now)) >= CALM {
            self.tight = false;
            self.calm = None;
        }
        // Second stage also releases idle buffer/RT heaps early.
        let least = if look.ceiling <= 4096 * MIB {
            if self.urgent { 384 } else { 224 }
        } else if self.urgent {
            750
        } else {
            400
        };
        self.urgent = demoted_urgent || look.free < least * MIB;
    }
}

#[derive(Default)]
struct Watch {
    next: Option<Instant>,
    last: Option<(Instant, Local)>,
    rule: Rule,
    look: Option<Look>,
}

impl Watch {
    fn start(setting: Option<&str>, supported: impl FnOnce() -> bool) -> Option<Mutex<Self>> {
        (enabled(setting) && supported()).then(Mutex::default)
    }

    fn update(
        &mut self,
        now: Instant,
        dedicated: u64,
        memory: Option<[u64; 2]>,
        read: impl FnOnce() -> Result<Option<Local>, i32>,
    ) {
        if memory.is_some_and(|[_, room]| room != 0) && self.next.is_none_or(|at| now >= at) {
            if self
                .last
                .is_some_and(|(at, _)| now.saturating_duration_since(at) > FRESH)
            {
                self.rule.calm = None;
            }
            self.next = Some(now + EVERY);
            self.last = match read() {
                Ok(local) => local.map(|s| (now, s)),
                Err(status) => {
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| {
                        tracing::info!(
                            "reMono (LARP_REMONO_MEMORY_GOVERNOR): WDDM residency unavailable ({status:#x}), using DXGI pressure"
                        )
                    });
                    self.next = Some(now + RETRY);
                    None
                }
            };
        }
        self.look = memory
            .zip(self.last)
            .and_then(|(m, (_, local))| Look::of(dedicated, m, local));
        if let Some(look) = self.look {
            self.rule.step(now, look);
        } else {
            self.rule = Rule::default();
        }
    }
}

static WATCH: OnceLock<Option<Mutex<Watch>>> = OnceLock::new();
// Worker and allocation paths read relaxed atomics without kernel calls or locks.
static TARGET: AtomicU64 = AtomicU64::new(u64::MAX);
static TIGHT: AtomicBool = AtomicBool::new(false);
static URGENT: AtomicBool = AtomicBool::new(false);

/// Sampled at frame end from `card::look()`.
pub(super) fn frame(now: Instant, memory: Option<[u64; 2]>) {
    let Some(card) = super::card::get() else { return };
    let Some(watch) = WATCH.get_or_init(|| {
        let env = std::env::var("LARP_REMONO_MEMORY_GOVERNOR").ok();
        let w = Watch::start(env.as_deref(), || {
            card.memory != 0
                && !crate::panels::on_wine()
                && !card.uma
                // SAFETY: plain device query.
                && unsafe { card.device.GetNodeCount() } == 1
        });
        tracing::info!(
            "reMono (LARP_REMONO_MEMORY_GOVERNOR): WDDM local-VRAM governor active={} ok=true",
            w.is_some()
        );
        w
    }) else {
        return;
    };
    let Ok(mut watch) = watch.try_lock() else {
        return;
    };
    watch.update(now, card.memory, memory, || residency::read(&card.device));
    TARGET.store(watch.look.map_or(u64::MAX, Look::target), Relaxed);
    TIGHT.store(watch.rule.tight, Relaxed);
    URGENT.store(watch.rule.urgent, Relaxed);
}

pub(in crate::render) fn target() -> u64 {
    TARGET.load(Relaxed)
}

pub(in crate::render) fn tight() -> bool {
    TIGHT.load(Relaxed)
}

pub(super) fn urgent() -> bool {
    URGENT.load(Relaxed)
}

/// Concise residency status appended to periodic frame memory logs.
pub(super) fn line() -> Option<String> {
    let (look, tight) = {
        let watch = WATCH.get()?.as_ref()?.try_lock().ok()?;
        if watch.last?.0.elapsed() > FRESH {
            return None;
        }
        (watch.look?, watch.rule.tight)
    };
    Some(format!(
        "WDDM {} MiB req, {} res, {} demoted, {} all-procs, {} allowed, {} free, pressure={}",
        look.local.requested >> 20,
        look.local.resident() >> 20,
        look.local.demoted >> 20,
        look.local.all >> 20,
        look.ceiling >> 20,
        look.free >> 20,
        tight,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(requested: u64, demoted: u64, all: u64) -> Local {
        Local {
            requested: requested * MIB,
            demoted: demoted * MIB,
            all: all * MIB,
        }
    }

    #[test]
    fn rollback_skips_device_probes_and_unsupported_devices_stay_on_dxgi() {
        for setting in ["0", " OFF ", "false", "no"] {
            assert!(Watch::start(Some(setting), || panic!("device probed")).is_none());
        }
        assert!(Watch::start(None, || true).is_some());
        assert!(Watch::start(Some("1"), || false).is_none());
    }

    #[test]
    fn competing_processes_and_demotions_count_once() {
        let look = |s: Local| Look::of(15_977 * MIB, [s.requested, 14_662 * MIB], s).unwrap();
        let full = look(local(14_589, 311, 15_178));
        let resident = look(local(14_589, 0, 15_489));
        assert_eq!(full.ceiling, resident.ceiling);
        assert_eq!((full.ceiling / MIB, full.free), (14_278, 0));
        let good = look(local(13_700, 0, 14_600));
        assert_eq!(good.free / MIB, 578);
        assert_eq!(good.target() / MIB, 13_318);
    }

    #[test]
    fn pressure_precedes_demotion_and_recovery_requires_sustained_room() {
        let now = Instant::now();
        let mut rule = Rule::default();
        let mut step = |ms, free, demoted| {
            let s = local(12_000, demoted, 12_900 - demoted);
            let look = Look::of(16_045 * MIB, [s.requested, (12_000 + free) * MIB], s).unwrap();
            rule.step(now + Duration::from_millis(ms), look);
            (rule.tight, rule.urgent)
        };
        assert_eq!(step(0, 1500u64, 0), (false, false));
        assert_eq!(step(50, 959, 0), (true, false));
        assert_eq!(step(100, 399, 0), (true, true));
        assert_eq!(step(150, 749, 0), (true, true));
        assert_eq!(step(200, 750, 0), (true, false));
        assert_eq!(step(1000, 1216, 0), (true, false));
        assert_eq!(step(1749, 1216, 0), (true, false));
        assert_eq!(step(1750, 1216, 0), (false, false));
        // Small AMD/FSR FG persistent demotions (~27 MiB) with ample free VRAM must NOT false-trigger.
        assert_eq!(step(1780, 2000, 27), (false, false));
        // Real demotion while near reserve ceiling triggers tight/urgent cleanly.
        assert_eq!(step(1800, 1050, 48), (true, false));
        assert_eq!(step(1820, 1050, 64), (true, true));
        // Large real spill triggers even with nominal free headroom.
        assert_eq!(step(1850, 2000, 192), (true, false));
        assert_eq!(step(1880, 2000, 353), (true, true));
    }

    #[test]
    fn small_budget_scales_headroom_to_effective_budget() {
        let now = Instant::now();
        let mut rule = Rule::default();
        let s = local(2_500, 0, 2_700);
        let look = Look::of(16_045 * MIB, [s.requested, 3_250 * MIB], s).unwrap();
        assert_eq!(look.reserve, 384 * MIB);
        assert_eq!(look.free, 750 * MIB);
        assert_eq!(look.target(), (3_250 - 384) * MIB);
        rule.step(now, look);
        assert_eq!((rule.tight, rule.urgent), (false, false));

        let tight_s = local(2_900, 0, 3_050);
        let tight_look = Look::of(16_045 * MIB, [tight_s.requested, 3_250 * MIB], tight_s).unwrap();
        rule.step(now + Duration::from_millis(50), tight_look);
        assert_eq!((rule.tight, rule.urgent), (true, false));

        let urg_s = local(3_050, 0, 3_150);
        let urg_look = Look::of(16_045 * MIB, [urg_s.requested, 3_250 * MIB], urg_s).unwrap();
        rule.step(now + Duration::from_millis(100), urg_look);
        assert_eq!((rule.tight, rule.urgent), (true, true));
    }
}
