//! The F9 "Limiter" line: what holds the frame rate back right now, or that
//! nothing does, with a short tip. It is read from figures the panel already
//! has once a refresh (plus ~1 Hz cached background hardware sensors);
//! [`verdict`] keeps it from flickering between readings.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::perf_ui::PerfTone;

/// What holds the frame rate back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Not enough frames yet.
    Waiting,
    /// The frame cap is held and the slow frames are rare.
    Smooth,
    Pacing,
    /// Frame generation output is hitting VSync or an external output FPS cap,
    /// pacing native FPS down to `output / fg_mult`.
    FgCap,
    /// GPU thermal throttling (NVML thermal slowdown or >= 87 C under load).
    GpuThermal,
    /// CPU thermal / clock-drop throttling (>= 92 C or effective clock < 88% base under load).
    CpuThermal,
    /// Laptop on battery or Windows Power Saver plan capping clocks.
    PowerSaver,
    /// GPU running on a degraded PCIe link (e.g. x4/x1 on an x16 card or Gen1/2 under load).
    PcieLink,
    /// Physical RAM exhausted (< 1.2 GiB free) or commit charge >= 92% (pagefile thrashing).
    RamPressure,
    /// VRAM spilling heavily to shared system RAM over PCIe.
    VramSpill,
    Vram,
    Shaders,
    /// GPU saturated while hitting power / TDP limit.
    GpuPower,
    /// GPU engine reports >= 90% busy while drawing well below TDP (memory/PCIe/barrier stall).
    GpuStall,
    Gpu,
    /// Another background app is stealing >= 20% PC CPU while CPU-bound.
    BgCpu,
    /// The title's own threads, with the card not busy.
    Cpu,
    /// The whole PC is busy, not only this process.
    PcCpu,
    /// The card and the processor are both close to their limits.
    Balanced,
}

/// The figures a reading is made from.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Readings {
    /// Frames a second the title makes, over the last second.
    pub fps: Option<f32>,
    /// Final presented frames a second when Frame Generation is active.
    pub output_fps: Option<f32>,
    /// Active Frame Generation multiplier (`1` = off, `2` = 2x, `3` = 3x, `4` = 4x).
    pub fg_mult: u32,
    /// Whether explicit VSync (`LARP_VSYNC=1`) is enabled.
    pub vsync: bool,
    /// The frame cap (the title's native frame interval), frames a second.
    pub cap: Option<f32>,
    /// Longest frame in the same recent window as the native FPS.
    pub longest_ms: f32,
    /// The card's busy share, percent.
    pub gpu: Option<f32>,
    /// This game process's CPU usage, percent of whole PC.
    pub own_cpu: Option<f32>,
    /// The whole PC's processor use, percent.
    pub pc: Option<f32>,
    /// Card local memory in use and the DXGI budget, bytes.
    pub vram: Option<(u64, u64)>,
    /// Shared (system-RAM) video memory currently used by this process, bytes.
    pub shared_vram: Option<u64>,
    /// Pipelines being made or waiting to be.
    pub compiling: u32,
    pub busiest: Option<f32>,
    /// Live GPU sensors (cached off-present ~1 Hz).
    pub gpu_temp_c: Option<u32>,
    pub gpu_power_w: Option<f32>,
    pub gpu_limit_w: Option<f32>,
    pub gpu_thermal_throttle: bool,
    pub gpu_power_throttle: bool,
    pub pcie_degraded: bool,
    pub pcie_width: Option<u32>,
    pub pcie_max_width: Option<u32>,
    /// Live CPU sensors (cached off-present ~1 Hz).
    pub cpu_effective_mhz: Option<u32>,
    pub cpu_temp_c: Option<u32>,
    pub cpu_clock_throttle: bool,
    pub on_battery: bool,
    pub power_saver: bool,
    /// System RAM headroom & commit charge pressure.
    pub ram_avail_bytes: Option<u64>,
    pub commit_pct: Option<f32>,
}

/// The cap is held from this share of it up.
const HELD: f32 = 0.97;
const GPU_BOUND: f32 = 90.0;
const GPU_NEAR: f32 = 85.0;
const PC_BUSY: f32 = 92.0;
const PC_CLEAR: f32 = 80.0;
const VRAM_FULL: f32 = 0.94;
const VRAM_SPILL_HEAVY_LOCAL: f32 = 0.92;
const SHARED_VRAM_SPILL: u64 = 512 << 20;
const SHARED_VRAM_UNEVEN_SPILL: u64 = 1024 << 20;
const SHARED_VRAM_HEAVY_SPILL: u64 = 2048 << 20;
const RAM_LOW_BYTES: u64 = 1_200 << 20;
const COMMIT_HIGH_PCT: f32 = 92.0;
const BG_CPU_DELTA: f32 = 20.0;

const GPU_STALL_MAX_TDP_RATIO: f32 = 0.68;
const GPU_STALL_MIN_LIMIT_W: f32 = 40.0;

#[inline]
fn gpu_stall_detect_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::remono_enabled_by_default("LARP_REMONO_GPU_STALL_DETECT", None))
}

/// One reading, from the figures of this moment alone.
pub(crate) fn classify(r: &Readings) -> Kind {
    let Some(fps) = r.fps.filter(|f| f.is_finite() && *f > 0.0) else {
        return Kind::Waiting;
    };
    let Some(cap) = r.cap.filter(|c| c.is_finite() && *c > 0.0) else {
        return Kind::Waiting;
    };
    let uneven = r.longest_ms > 1_500.0 / fps;
    let holding_cap = fps >= cap * HELD;

    // Hardware thermal throttling is critical even if near cap.
    if r.gpu_thermal_throttle || (r.gpu_temp_c.is_some_and(|t| t >= 87) && r.gpu.is_some_and(|g| g >= 80.0)) {
        return Kind::GpuThermal;
    }
    if r.cpu_temp_c.is_some_and(|t| t >= 92) || r.cpu_clock_throttle {
        return Kind::CpuThermal;
    }

    if holding_cap && !uneven {
        return Kind::Smooth;
    }
    if r.compiling > 0 && uneven {
        return Kind::Shaders;
    }
    if r.ram_avail_bytes.is_some_and(|a| a < RAM_LOW_BYTES) || r.commit_pct.is_some_and(|p| p >= COMMIT_HIGH_PCT) {
        return Kind::RamPressure;
    }

    let shared = r.shared_vram.unwrap_or(0);
    if let Some((used, budget)) = r.vram
        && budget > 0
    {
        // Only flag red PCIe VRAM spill when local VRAM actually hits budget
        // (with >=512 MiB shared), hitches near budget (>=95% + >=1 GiB shared),
        // or spills >=2 GiB to shared RAM at >=92% local. Healthy 4/6 GB cards
        // sitting smoothly below budget with intentional ~0.8-1.2 GiB L0 staging
        // must never false-alarm.
        if used >= budget {
            return if shared >= SHARED_VRAM_SPILL { Kind::VramSpill } else { Kind::Vram };
        }
        let ratio = used as f32 / budget as f32;
        if (ratio >= VRAM_SPILL_HEAVY_LOCAL && shared >= SHARED_VRAM_HEAVY_SPILL)
            || (uneven && ratio >= 0.95 && shared >= SHARED_VRAM_UNEVEN_SPILL)
        {
            return Kind::VramSpill;
        }
        if uneven && ratio >= VRAM_FULL {
            return Kind::Vram;
        }
    }

    if holding_cap {
        return Kind::Pacing;
    }
    if r.on_battery || r.power_saver {
        return Kind::PowerSaver;
    }
    if r.pcie_degraded {
        return Kind::PcieLink;
    }

    let Some(gpu) = r.gpu.filter(|v| (0.0..=100.0).contains(v)) else {
        return Kind::Waiting;
    };
    // With Frame Generation active, VSync or an external output FPS cap (e.g.
    // 60 Hz VSync with FG 3x) can hold the presented output at the cap while
    // pacing native FPS down to `output / fg_mult`, leaving both CPU and GPU
    // below saturation.
    if r.fg_mult > 1
        && gpu < GPU_BOUND
        && let Some(out) = r.output_fps.filter(|o| o.is_finite() && *o > 0.0)
    {
        let hit_output_cap = out >= cap * HELD || (r.vsync && out >= 58.0 && (out - (fps * r.fg_mult as f32)).abs() <= 4.0);
        if hit_output_cap && r.pc.is_none_or(|pc| pc < PC_BUSY) {
            return Kind::FgCap;
        }
    }
    if gpu >= GPU_BOUND {
        if r.gpu_power_throttle {
            return Kind::GpuPower;
        }
        if gpu_stall_detect_enabled()
            && let (Some(w), Some(lim)) = (r.gpu_power_w, r.gpu_limit_w)
            && lim >= GPU_STALL_MIN_LIMIT_W
            && w > 5.0
            && (w / lim) < GPU_STALL_MAX_TDP_RATIO
        {
            return Kind::GpuStall;
        }
        return Kind::Gpu;
    }
    if let (Some(own), Some(pc)) = (r.own_cpu, r.pc)
        && pc >= 65.0
        && (pc - own) >= BG_CPU_DELTA
    {
        return Kind::BgCpu;
    }
    if r.pc.is_some_and(|pc| pc >= PC_BUSY) {
        return Kind::PcCpu;
    }
    if gpu >= GPU_NEAR {
        return Kind::Balanced;
    }
    if r.busiest.is_some_and(|v| v >= 60.0) || r.pc.is_some_and(|v| v >= 70.0) {
        Kind::Cpu
    } else {
        Kind::Balanced
    }
}

/// How long a different reading must last before it is shown.
const HOLD: Duration = Duration::from_millis(2000);
/// After this long without a reading (the panel was hidden) it starts anew.
const STALE: Duration = Duration::from_secs(4);

struct Stable {
    shown: Kind,
    candidate: Kind,
    since: Instant,
    last: Instant,
}

static STABLE: Mutex<Option<Stable>> = Mutex::new(None);

fn settle(stable: &mut Option<Stable>, now: Instant, seen: Kind, pc: Option<f32>) -> Kind {
    let renew = stable.as_ref().is_none_or(|s| now.duration_since(s.last) > STALE);
    if renew {
        *stable = Some(Stable { shown: seen, candidate: seen, since: now, last: now });
        return seen;
    }
    let Some(state) = stable.as_mut() else {
        return seen;
    };
    state.last = now;
    // Drop a stale PcCpu badge immediately once system CPU has clearly fallen
    // below 80% so the panel never displays a contradictory "CPU / PC (60%)".
    let pc_cleared = state.shown == Kind::PcCpu && seen != Kind::PcCpu && pc.is_none_or(|v| v < PC_CLEAR);
    if seen == Kind::Waiting || state.shown == Kind::Waiting || seen == state.shown || pc_cleared {
        state.shown = seen;
        state.candidate = state.shown;
        state.since = now;
    } else if seen != state.candidate {
        state.candidate = seen;
        state.since = now;
    } else if now.duration_since(state.since) >= HOLD {
        state.shown = seen;
    }
    state.shown
}

/// The reading to show: a new one only once it has lasted [`HOLD`].
pub(crate) fn verdict(r: &Readings, now: Instant) -> Kind {
    let seen = classify(r);
    let mut held = STABLE.lock().unwrap_or_else(|e| e.into_inner());
    settle(&mut held, now, seen, r.pc)
}

pub(super) fn portuguese() -> bool {
    static PT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PT.get_or_init(|| std::env::var("LARP_LANGUAGE").is_ok_and(|s| s.trim().to_ascii_lowercase().starts_with("pt")))
}

/// Hints describe the native frame rate, with explicit awareness of Frame Generation
/// output caps and red (`PerfTone::Alert`) hardware throttling/bottleneck warnings.
pub(super) fn describe(kind: Kind, r: &Readings, pt: bool) -> (String, PerfTone, Option<&'static str>) {
    let tr = |en: &'static str, br: &'static str| if pt { br } else { en };
    let gpu = r.gpu.unwrap_or_default();
    let (value, tone, tip) = match kind {
        Kind::Waiting => return (tr("Measuring", "Medindo").into(), PerfTone::Muted, None),
        Kind::Smooth => {
            return (
                format!("{} ({:.0} FPS)", tr("Smooth", "Fluido"), r.cap.unwrap_or_default()),
                PerfTone::Ok,
                Some(tr("On target. Keep your settings.", "Na meta. Mantenha os ajustes.")),
            );
        }
        Kind::GpuThermal => {
            let val = match r.gpu_temp_c {
                Some(t) => format!("GPU THROTTLE ({t}°C)"),
                None => "GPU THROTTLE".into(),
            };
            (
                val,
                PerfTone::Alert,
                tr("GPU overheating. Check fans/airflow.", "GPU superaquecendo. Cheque fans/pasta."),
            )
        }
        Kind::CpuThermal => {
            let val = match (r.cpu_temp_c, r.cpu_effective_mhz) {
                (Some(t), _) if t >= 92 => format!("CPU THROTTLE ({t}°C)"),
                (_, Some(mhz)) => format!("CPU THROTTLE ({:.1} GHz)", mhz as f32 / 1000.0),
                _ => "CPU THROTTLE".into(),
            };
            (
                val,
                PerfTone::Alert,
                tr("CPU clock dropped. Check temp/cooler!", "Clock da CPU caiu. Cheque temp/cooler!"),
            )
        }
        Kind::PowerSaver => (
            tr(
                if r.on_battery { "BATTERY MODE" } else { "POWER SAVER" },
                if r.on_battery { "MODO BATERIA" } else { "ECONOMIA ENERGIA" },
            )
            .into(),
            PerfTone::Alert,
            tr("Plug in / use High Performance plan.", "Plugue na tomada / Alto Desempenho."),
        ),
        Kind::PcieLink => {
            let val = match (r.pcie_width, r.pcie_max_width) {
                (Some(w), Some(mw)) if w < mw => format!("PCIe x{w} (max x{mw})"),
                _ => tr("PCIe REDUCED", "PCIe REDUZIDO").into(),
            };
            (
                val,
                PerfTone::Alert,
                tr("GPU on reduced PCIe link. Check slot.", "GPU em link PCIe reduzido. Cheque slot."),
            )
        }
        Kind::RamPressure => (
            tr("RAM FULL (Pagefile)", "RAM CHEIA (Pagefile)").into(),
            PerfTone::Alert,
            tr("RAM full (paging). Close apps or Preload=Drawn.", "RAM cheia (pagefile). Feche apps/Preload=Essenciais."),
        ),
        Kind::VramSpill => (
            "VRAM SPILL (PCIe)".into(),
            PerfTone::Alert,
            tr("Spilling to RAM. Lower tex/res/FG.", "Vazando p/ RAM. Reduza tex/res/FG."),
        ),
        Kind::Vram => (
            "VRAM".into(),
            PerfTone::Warn,
            tr("Lower resolution, textures, or FG.", "Reduza resolução, texturas ou FG."),
        ),
        Kind::GpuPower => {
            let val = match (r.gpu_power_w, r.gpu_limit_w) {
                (Some(w), Some(lim)) if lim > 0.0 => format!("GPU POWER ({w:.0}/{lim:.0}W)"),
                _ => "GPU POWER LIMIT".into(),
            };
            (
                val,
                PerfTone::Warn,
                tr("GPU hitting power/TDP limit.", "GPU no limite de energia/TDP."),
            )
        }
        Kind::GpuStall => {
            let val = match (r.gpu_power_w, r.gpu_limit_w) {
                (Some(w), Some(lim)) if lim > 0.0 => format!("GPU STALL ({:.0}% TDP)", (w / lim * 100.0).clamp(0.0, 100.0)),
                _ => "GPU STALL".into(),
            };
            (
                val,
                PerfTone::Warn,
                tr(
                    "GPU waiting on PCIe/barriers (below TDP).",
                    "GPU em espera (PCIe/barreiras, abaixo do TDP).",
                ),
            )
        }
        Kind::BgCpu => {
            let delta = r.pc.unwrap_or_default().saturating_sub_f32(r.own_cpu.unwrap_or_default());
            (
                format!("BG CPU (+{delta:.0}% {})", tr("app", "app")),
                PerfTone::Alert,
                tr("Another app is using CPU in background.", "Outro app roubando CPU em 2º plano."),
            )
        }
        Kind::Pacing => (
            tr("Uneven frames", "Quadros irregulares").into(),
            PerfTone::Warn,
            tr("Check the spikes in the graph.", "Veja os picos no gráfico."),
        ),
        Kind::FgCap => (
            format!(
                "{} ({:.0} FPS)",
                tr("FG / VSync Cap", "Limite FG / VSync"),
                r.output_fps.or(r.cap).unwrap_or_default()
            ),
            PerfTone::Accent,
            tr("Disable VSync/driver cap or use FG 2x.", "Desative VSync/limite externo ou FG 2x."),
        ),
        Kind::Gpu => (
            format!("GPU ({gpu:.0}%)"),
            PerfTone::Warn,
            tr("Check GPU clocks and power in Advanced.", "Confira clock e potência no Avançado."),
        ),
        Kind::Cpu => (
            format!("CPU (GPU {gpu:.0}%)"),
            PerfTone::Warn,
            tr("Close CPU-heavy apps first.", "Feche apps que usam muita CPU."),
        ),
        Kind::PcCpu => (
            format!("CPU / PC ({:.0}%)", r.pc.unwrap_or_default()),
            PerfTone::Warn,
            tr("Check background tasks.", "Confira os apps em segundo plano."),
        ),
        Kind::Shaders => (
            "Shaders".into(),
            PerfTone::Warn,
            tr("Let compilation finish.", "Aguarde o fim da compilação."),
        ),
        Kind::Balanced => (
            tr("Mixed", "Misto").into(),
            PerfTone::Warn,
            tr("Compare GPU and busiest thread.", "Compare a GPU e a thread mais ativa."),
        ),
    };
    (value, tone, Some(tip))
}

trait SaturatingSubF32 {
    fn saturating_sub_f32(self, rhs: f32) -> f32;
}
impl SaturatingSubF32 for f32 {
    fn saturating_sub_f32(self, rhs: f32) -> f32 {
        (self - rhs).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Readings {
        Readings {
            fps: Some(40.0),
            output_fps: None,
            fg_mult: 1,
            vsync: false,
            cap: Some(60.0),
            longest_ms: 26.0,
            gpu: Some(60.0),
            own_cpu: Some(45.0),
            pc: Some(50.0),
            vram: Some((8 << 30, 15 << 30)),
            shared_vram: Some(128 << 20),
            compiling: 0,
            busiest: Some(68.0),
            ram_avail_bytes: Some(12 << 30),
            commit_pct: Some(50.0),
            ..Default::default()
        }
    }

    #[test]
    fn waits_without_a_rate() {
        assert_eq!(classify(&Readings::default()), Kind::Waiting);
        assert_eq!(classify(&Readings { gpu: None, ..base() }), Kind::Waiting);
        assert_eq!(classify(&Readings { gpu: Some(f32::NAN), ..base() }), Kind::Waiting);
        assert_eq!(classify(&Readings { busiest: Some(15.0), ..base() }), Kind::Balanced);
        assert_eq!(classify(&Readings { compiling: 8, ..base() }), Kind::Cpu);
    }

    #[test]
    fn holding_the_cap_is_smooth_unless_the_slow_frames_are_many() {
        let held = Readings { fps: Some(59.5), longest_ms: 18.0, ..base() };
        assert_eq!(classify(&held), Kind::Smooth);
        let hitchy = Readings { longest_ms: 46.0, gpu: Some(40.0), ..held };
        assert_eq!(classify(&hitchy), Kind::Pacing);
        let no_cap = Readings { cap: None, ..held };
        assert_ne!(classify(&no_cap), Kind::Smooth);
    }

    #[test]
    fn the_busy_card_is_the_limiter_when_the_cap_is_missed() {
        assert_eq!(classify(&Readings { gpu: Some(97.0), ..base() }), Kind::Gpu);
        assert_eq!(classify(&Readings { gpu: Some(97.0), gpu_power_throttle: true, ..base() }), Kind::GpuPower);
        assert_eq!(classify(&Readings { gpu: Some(87.0), ..base() }), Kind::Balanced);
    }

    #[test]
    fn hardware_throttling_and_pressure_take_top_priority_in_red() {
        let gpu_hot = Readings { gpu_thermal_throttle: true, gpu_temp_c: Some(89), ..base() };
        assert_eq!(classify(&gpu_hot), Kind::GpuThermal);
        assert_eq!(describe(Kind::GpuThermal, &gpu_hot, false).1, PerfTone::Alert);

        let cpu_hot = Readings { cpu_clock_throttle: true, cpu_effective_mhz: Some(2100), ..base() };
        assert_eq!(classify(&cpu_hot), Kind::CpuThermal);
        assert_eq!(describe(Kind::CpuThermal, &cpu_hot, true).1, PerfTone::Alert);

        let pcie = Readings { pcie_degraded: true, pcie_width: Some(4), pcie_max_width: Some(16), ..base() };
        assert_eq!(classify(&pcie), Kind::PcieLink);

        let ram = Readings { ram_avail_bytes: Some(800 << 20), ..base() };
        assert_eq!(classify(&ram), Kind::RamPressure);

        let saver = Readings { power_saver: true, ..base() };
        assert_eq!(classify(&saver), Kind::PowerSaver);

        let bg = Readings { own_cpu: Some(42.0), pc: Some(74.0), ..base() };
        assert_eq!(classify(&bg), Kind::BgCpu);
    }

    #[test]
    fn an_idle_card_below_the_cap_points_at_the_processor() {
        assert_eq!(classify(&base()), Kind::Cpu);
        assert_eq!(classify(&Readings { own_cpu: Some(85.0), pc: Some(95.0), ..base() }), Kind::PcCpu);
    }

    #[test]
    fn memory_and_shaders_come_before_the_processor() {
        let full = Readings { vram: Some((15 << 30, 15 << 30)), ..base() };
        assert_eq!(classify(&full), Kind::Vram);
        assert_eq!(classify(&Readings { compiling: 12, longest_ms: 80.0, ..full }), Kind::Shaders);
    }

    #[test]
    fn shared_vram_spill_triggers_vram_spill_alert_before_cpu() {
        let spilling = Readings {
            fps: Some(20.0),
            output_fps: Some(59.0),
            fg_mult: 3,
            gpu: Some(82.0),
            pc: Some(60.0),
            busiest: Some(35.0),
            vram: Some((6_500 << 20, 6_800 << 20)),
            shared_vram: Some(1_100 << 20),
            longest_ms: 82.0,
            ..base()
        };
        assert_eq!(classify(&spilling), Kind::VramSpill);
        assert_eq!(describe(Kind::VramSpill, &spilling, false).1, PerfTone::Alert);

        // Over budget with >=512 MiB shared also triggers VramSpill even without hitches.
        let over_budget = Readings {
            vram: Some((3_300 << 20, 3_250 << 20)),
            shared_vram: Some(700 << 20),
            longest_ms: 30.0,
            ..base()
        };
        assert_eq!(classify(&over_budget), Kind::VramSpill);
    }

    #[test]
    fn healthy_4gb_and_6gb_near_budget_do_not_false_alarm_vram_spill() {
        // Healthy 4 GB GPU running smoothly at 3,117 / 3,250 MiB with ~1.0 GiB L0 staging.
        let healthy_4gb = Readings {
            fps: Some(34.0),
            cap: Some(60.0),
            longest_ms: 33.0,
            gpu: Some(96.0),
            vram: Some((3_117 << 20, 3_250 << 20)),
            shared_vram: Some(1_050 << 20),
            ..base()
        };
        assert_eq!(classify(&healthy_4gb), Kind::Gpu);

        // Healthy 6 GB GPU running smoothly at 5,005 / 5,200 MiB with ~0.9 GiB shared.
        let healthy_6gb = Readings {
            fps: Some(38.0),
            cap: Some(60.0),
            longest_ms: 32.0,
            gpu: Some(95.0),
            vram: Some((5_005 << 20, 5_200 << 20)),
            shared_vram: Some(920 << 20),
            ..base()
        };
        assert_eq!(classify(&healthy_6gb), Kind::Gpu);
    }

    #[test]
    fn fg_output_cap_does_not_misreport_cpu_bottleneck() {
        let capped = Readings {
            fps: Some(20.0),
            output_fps: Some(59.5),
            fg_mult: 3,
            vsync: true,
            gpu: Some(72.0),
            pc: Some(55.0),
            busiest: Some(40.0),
            vram: Some((5 << 30, 8 << 30)),
            shared_vram: Some(100 << 20),
            longest_ms: 52.0,
            ..base()
        };
        assert_eq!(classify(&capped), Kind::FgCap);
    }

    #[test]
    fn stale_pccpu_clears_immediately_when_pc_cpu_drops() {
        let t0 = Instant::now();
        let mut stable = None;
        assert_eq!(settle(&mut stable, t0, Kind::PcCpu, Some(95.0)), Kind::PcCpu);
        assert_eq!(
            settle(&mut stable, t0 + Duration::from_millis(500), Kind::Vram, Some(60.0)),
            Kind::Vram
        );
    }

    #[test]
    fn a_new_reading_is_shown_only_after_it_lasts() {
        let t0 = Instant::now();
        let mut stable = None;
        assert_eq!(settle(&mut stable, t0, Kind::Cpu, Some(50.0)), Kind::Cpu);
        let step = |ms| t0 + Duration::from_millis(ms);
        assert_eq!(settle(&mut stable, step(500), Kind::Gpu, Some(50.0)), Kind::Cpu);
        assert_eq!(settle(&mut stable, step(1500), Kind::Gpu, Some(50.0)), Kind::Cpu);
        assert_eq!(settle(&mut stable, step(2600), Kind::Gpu, Some(50.0)), Kind::Gpu);
        assert_eq!(settle(&mut stable, step(3000), Kind::Smooth, Some(50.0)), Kind::Gpu);
        assert_eq!(settle(&mut stable, step(3500), Kind::Gpu, Some(50.0)), Kind::Gpu);
        assert_eq!(settle(&mut stable, step(5000), Kind::Gpu, Some(50.0)), Kind::Gpu);
    }

    #[test]
    fn a_hidden_panel_starts_anew() {
        let t0 = Instant::now();
        let mut stable = None;
        settle(&mut stable, t0, Kind::Cpu, Some(50.0));
        assert_eq!(settle(&mut stable, t0 + Duration::from_secs(30), Kind::Gpu, Some(50.0)), Kind::Gpu);
    }

    #[test]
    fn every_verdict_has_a_brief_localized_tip() {
        let r = base();
        for kind in [
            Kind::Smooth,
            Kind::Pacing,
            Kind::FgCap,
            Kind::GpuThermal,
            Kind::CpuThermal,
            Kind::PowerSaver,
            Kind::PcieLink,
            Kind::RamPressure,
            Kind::VramSpill,
            Kind::Vram,
            Kind::GpuPower,
            Kind::GpuStall,
            Kind::Gpu,
            Kind::BgCpu,
            Kind::Cpu,
            Kind::PcCpu,
            Kind::Shaders,
            Kind::Balanced,
        ] {
            let (value, _, tip) = describe(kind, &r, false);
            assert!(!value.is_empty());
            assert!(tip.is_some_and(|t| t.len() <= 48), "{kind:?}: {tip:?}");
            assert_ne!(tip, describe(kind, &r, true).2);
        }
    }

    #[test]
    fn gpu_stall_detected_when_busy_but_far_below_tdp() {
        let mut r = base();
        r.gpu = Some(99.0);
        r.gpu_power_w = Some(64.0);
        r.gpu_limit_w = Some(120.0);
        assert_eq!(classify(&r), Kind::GpuStall);
        let (val, _, _) = describe(Kind::GpuStall, &r, true);
        assert!(val.contains("53% TDP"), "unexpected label: {val}");

        // Near full TDP reports normal GPU bound (or GpuPower if power-throttled).
        r.gpu_power_w = Some(112.0);
        assert_eq!(classify(&r), Kind::Gpu);
        r.gpu_power_throttle = true;
        assert_eq!(classify(&r), Kind::GpuPower);
    }
}
