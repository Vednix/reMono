//! Proactive WDDM 3.1 local-VRAM residency governor (`LARP_REMONO_MEMORY_GOVERNOR`, default ON, `=0` opts out).
//!
//! Queries real process-local (`Requested`, `Demoted`) and adapter-wide local VRAM
//! allocations via `D3DKMTQueryStatistics` so the renderer engages selective `L0`
//! spillover and trim pressure *before* Windows demotes heaps over PCIe.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Device;

const MIB: u64 = 1 << 20;
const EVERY: Duration = Duration::from_millis(50);
const RETRY: Duration = Duration::from_secs(30);
const CALM: Duration = Duration::from_millis(750);
const FRESH: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Local {
    pub(crate) requested: u64,
    pub(crate) demoted: u64,
    /// Local VRAM allocations across all processes, including our resident bytes.
    pub(crate) all: u64,
}

impl Local {
    fn from_counters(requested: u64, by_priority: [u64; 5], all: u64) -> Option<Self> {
        let demoted = by_priority.into_iter().try_fold(0u64, u64::checked_add)?;
        // Non-atomic pair: discard torn snapshots rather than inventing headroom.
        (requested != 0 && all != 0 && requested.checked_sub(demoted)? <= all).then_some(Self {
            requested,
            demoted,
            all,
        })
    }

    pub(crate) fn resident(self) -> u64 {
        self.requested - self.demoted
    }
}

#[cfg(windows)]
fn read_local(device: &ID3D12Device) -> Result<Option<Local>, i32> {
    use windows_sys::Wdk::Graphics::Direct3D::{
        D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_0,
        D3DKMT_QUERYSTATISTICS_PROCESS_SEGMENT_GROUP2,
        D3DKMT_QUERYSTATISTICS_QUERY_PROCESS_SEGMENT_GROUP2,
        D3DKMT_QUERYSTATISTICS_QUERY_SEGMENT_GROUP_USAGE,
        D3DKMT_QUERYSTATISTICS_SEGMENT_GROUP_USAGE, D3DKMTQueryStatistics,
    };
    use windows_sys::Win32::Foundation::LUID;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // SAFETY: plain query on the live host device.
    let id = unsafe { device.GetAdapterLuid() };
    let query = |kind, process, input| {
        let mut q = D3DKMT_QUERYSTATISTICS {
            Type: kind,
            AdapterLuid: LUID {
                LowPart: id.LowPart,
                HighPart: id.HighPart,
            },
            hProcess: process,
            Anonymous: input,
            ..Default::default()
        };
        // SAFETY: `q` is valid and writable; the kernel populates `QueryResult`.
        let status = unsafe { D3DKMTQueryStatistics(&raw mut q) };
        if status < 0 {
            Err(status)
        } else {
            Ok(q.QueryResult)
        }
    };
    const LOCAL: u16 = D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL as u16;
    // SAFETY: pseudo-handle valid for this process; must not be closed.
    let process = unsafe { GetCurrentProcess() };
    let ours = query(
        D3DKMT_QUERYSTATISTICS_PROCESS_SEGMENT_GROUP2,
        process,
        D3DKMT_QUERYSTATISTICS_0 {
            QueryProcessSegmentGroup2: D3DKMT_QUERYSTATISTICS_QUERY_PROCESS_SEGMENT_GROUP2 {
                PhysicalAdapterIndex: 0,
                SegmentGroup: LOCAL,
            },
        },
    )?;
    let total = query(
        D3DKMT_QUERYSTATISTICS_SEGMENT_GROUP_USAGE,
        std::ptr::null_mut(),
        D3DKMT_QUERYSTATISTICS_0 {
            QuerySegmentGroupUsage: D3DKMT_QUERYSTATISTICS_QUERY_SEGMENT_GROUP_USAGE {
                PhysicalAdapterIndex: 0,
                SegmentGroup: LOCAL,
            },
        },
    )?;
    // SAFETY: the query types above select these exact union variants.
    let (ours, all) = unsafe {
        (
            ours.ProcessSegmentGroupInformation,
            total.SegmentGroupUsageInformation.AllocatedBytes,
        )
    };
    Ok(Local::from_counters(ours.Requested, ours.Demoted, all))
}

#[cfg(not(windows))]
fn read_local(_device: &ID3D12Device) -> Result<Option<Local>, i32> {
    Ok(None)
}

fn enabled(setting: Option<&str>) -> bool {
    !setting
        .map(str::trim)
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Reserve headroom kept free for streaming bursts before selective L0 spill / trim engages.
fn reserve_bytes(effective: u64) -> u64 {
    match effective >> 30 {
        0..=4 => 384 * MIB,
        5..=6 => 512 * MIB,
        7..=9 => 640 * MIB,
        10..=13 => 1536 * MIB,
        _ => 960 * MIB,
    }
}

#[derive(Clone, Copy, Debug)]
struct Look {
    local: Local,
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
            reserve: reserve_bytes(tier_bytes),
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
        // AMD FSR FG / driver-managed staging can report a small constant `demoted` counter
        // (e.g. ~27 MiB on RX 5700) even while >2.5 GiB of local VRAM is completely free.
        // Only treat modest demotions as active VRAM pressure once local headroom is actually
        // approaching the reserve+hysteresis band, or when demotions grow large (>= 192/256 MiB).
        let near_full = look.free < look.reserve.saturating_add(hyst);
        let demoted_tight =
            (near_full && look.local.demoted >= 48 * MIB) || look.local.demoted >= 192 * MIB;
        let demoted_urgent =
            (near_full && look.local.demoted >= 64 * MIB) || look.local.demoted >= 256 * MIB;

        if look.free < look.reserve || demoted_tight {
            self.tight = true;
            self.calm = None;
        } else if look.free < look.reserve + hyst {
            self.calm = None;
        } else if self.tight && now.saturating_duration_since(*self.calm.get_or_insert(now)) >= CALM {
            self.tight = false;
            self.calm = None;
        }
        let least = if look.ceiling <= 4096 * MIB {
            if self.urgent { 384 } else { 224 }
        } else if self.urgent {
            640
        } else {
            352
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
static TARGET: AtomicU64 = AtomicU64::new(u64::MAX);
static DEMOTED: AtomicU64 = AtomicU64::new(0);
static TIGHT: AtomicBool = AtomicBool::new(false);
static URGENT: AtomicBool = AtomicBool::new(false);

/// Sampled once per frame from `cardmem::pressure_tick`.
pub(crate) fn frame(now: Instant, figures: Option<super::Figures>) {
    let Some(host) = crate::host::host() else { return };
    let dedicated = host.adapter_memory();
    let Some(watch) = WATCH.get_or_init(|| {
        let env = std::env::var("LARP_REMONO_MEMORY_GOVERNOR").ok();
        let w = Watch::start(env.as_deref(), || {
            dedicated != 0
                && !crate::host::on_wine()
                && !crate::host::is_uma()
                // SAFETY: plain device query.
                && unsafe { host.device.GetNodeCount() } == 1
        });
        tracing::info!(
            active = w.is_some(),
            dedicated_mb = dedicated >> 20,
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
    let mem = figures.map(|f| [f.used, f.budget]);
    watch.update(now, dedicated, mem, || read_local(&host.device));
    TARGET.store(watch.look.map_or(u64::MAX, Look::target), Relaxed);
    DEMOTED.store(watch.look.map_or(0, |l| l.local.demoted), Relaxed);
    TIGHT.store(watch.rule.tight, Relaxed);
    URGENT.store(watch.rule.urgent, Relaxed);
}

#[allow(dead_code)]
pub(crate) fn target() -> u64 {
    TARGET.load(Relaxed)
}

#[allow(dead_code)]
pub(crate) fn demoted_bytes() -> u64 {
    DEMOTED.load(Relaxed)
}

pub(crate) fn tight() -> bool {
    TIGHT.load(Relaxed)
}

pub(crate) fn urgent() -> bool {
    URGENT.load(Relaxed)
}

/// Concise residency status appended to periodic `card memory summary` logs.
pub(crate) fn line() -> Option<String> {
    let (look, tight, urgent) = {
        let watch = WATCH.get()?.as_ref()?.try_lock().ok()?;
        if watch.last?.0.elapsed() > FRESH {
            return None;
        }
        (watch.look?, watch.rule.tight, watch.rule.urgent)
    };
    Some(format!(
        "WDDM {} MiB req, {} res, {} demoted, {} all-procs, {} allowed, {} free, tight={}, urgent={}",
        look.local.requested >> 20,
        look.local.resident() >> 20,
        look.local.demoted >> 20,
        look.local.all >> 20,
        look.ceiling >> 20,
        look.free >> 20,
        tight,
        urgent,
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
    fn demotions_across_priorities_are_part_of_the_local_request() {
        let sample = Local::from_counters(1000, [1, 2, 4, 8, 16], 990).unwrap();
        assert_eq!((sample.resident(), sample.demoted), (969, 31));
        assert_eq!(Local::from_counters(0, [0; 5], 100), None);
        assert_eq!(Local::from_counters(100, [21; 5], 150), None);
    }

    #[test]
    fn opt_out_skips_device_probe() {
        for setting in ["0", " OFF ", "false", "no"] {
            assert!(Watch::start(Some(setting), || panic!("device probed")).is_none());
        }
        assert!(Watch::start(None, || true).is_some());
    }

    #[test]
    fn eight_gb_card_engages_tight_and_urgent_before_pcie_collapse() {
        let now = Instant::now();
        let mut rule = Rule::default();
        // 8 GB RX 5700: 8176 MiB dedicated, 7028 MiB DXGI budget, 350 MiB other procs
        let s_ok = local(5800, 0, 6150);
        let look_ok = Look::of(8176 * MIB, [5800 * MIB, 7028 * MIB], s_ok).unwrap();
        assert_eq!(look_ok.reserve, 640 * MIB);
        rule.step(now, look_ok);
        assert_eq!((rule.tight, rule.urgent), (false, false));

        // Approaches ceiling (free < 640 MiB) -> tight engages proactively
        let s_tight = local(6450, 0, 6800);
        let look_tight = Look::of(8176 * MIB, [6450 * MIB, 7028 * MIB], s_tight).unwrap();
        rule.step(now + Duration::from_millis(50), look_tight);
        assert_eq!((rule.tight, rule.urgent), (true, false));

        // Kernel starts demoting 72 MiB over PCIe while near ceiling -> urgent engages immediately
        let s_dem = local(6500, 72, 6810);
        let look_dem = Look::of(8176 * MIB, [6500 * MIB, 7028 * MIB], s_dem).unwrap();
        rule.step(now + Duration::from_millis(100), look_dem);
        assert_eq!((rule.tight, rule.urgent), (true, true));
    }

    #[test]
    fn small_idle_driver_demotion_with_ample_vram_does_not_latch_tight() {
        let now = Instant::now();
        let mut rule = Rule::default();
        // Exact RX 5700 + AMD FSR 3.1.6 FG 2x telemetry: 8151 MiB dedicated, 7383 MiB DXGI budget,
        // 4448 MiB requested, 27 MiB driver-demoted, ~2.8 GiB local VRAM still free.
        let sample = local(4448, 27, 4892);
        let look = Look::of(8151 * MIB, [4448 * MIB, 7383 * MIB], sample).unwrap();
        assert!(look.free > 2000 * MIB);
        rule.step(now, look);
        assert_eq!(
            (rule.tight, rule.urgent),
            (false, false),
            "27 MiB idle driver demotion with >2 GiB free must never latch tight/urgent"
        );
    }
}
