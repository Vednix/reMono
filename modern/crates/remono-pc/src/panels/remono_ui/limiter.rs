//! The F9 "Limiter" line: what holds the frame rate back right now, or that
//! nothing does, with a short tip. Ported directly from reMono v1.3.5.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::perf_ui::PerfTone;

/// What holds the frame rate back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Waiting,
    Smooth,
    Pacing,
    FgCap,
    GpuThermal,
    CpuThermal,
    PowerSaver,
    PcieLink,
    RamPressure,
    VramSpill,
    Vram,
    Shaders,
    GpuPower,
    GpuStall,
    Gpu,
    BgCpu,
    Cpu,
    PcCpu,
    Balanced,
}

/// The figures a reading is made from.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Readings {
    pub fps: Option<f32>,
    pub output_fps: Option<f32>,
    pub fg_mult: u32,
    pub vsync: bool,
    pub cap: Option<f32>,
    pub longest_ms: f32,
    pub gpu: Option<f32>,
    pub own_cpu: Option<f32>,
    pub pc: Option<f32>,
    pub vram: Option<(u64, u64)>,
    pub shared_vram: Option<u64>,
    pub compiling: u32,
    pub busiest: Option<f32>,
    pub gpu_temp_c: Option<u32>,
    pub gpu_power_w: Option<f32>,
    pub gpu_limit_w: Option<f32>,
    pub gpu_thermal_throttle: bool,
    pub gpu_power_throttle: bool,
    pub pcie_degraded: bool,
    pub pcie_width: Option<u32>,
    pub pcie_max_width: Option<u32>,
    pub cpu_effective_mhz: Option<u32>,
    pub cpu_temp_c: Option<u32>,
    pub cpu_clock_throttle: bool,
    pub on_battery: bool,
    pub power_saver: bool,
    pub ram_avail_bytes: Option<u64>,
    pub commit_pct: Option<f32>,
}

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

const GPU_STALL_MIN_LIMIT_W: f32 = 40.0;
const GPU_STALL_MIN_POWER_W: f32 = 5.0;
const GPU_STALL_TDP_RATIO: f32 = 0.68;

fn gpu_stall_detect_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        // Opt-in only (`LARP_REMONO_GPU_STALL_DETECT=1`): high-TDP GPUs (e.g. RTX 5070 Ti 300-350W)
        // routinely saturate at 98% GPU while drawing ~50-55% TDP under DLSS/FG, causing false stall alerts.
        std::env::var("LARP_REMONO_GPU_STALL_DETECT")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
    })
}

pub(crate) fn classify(r: &Readings) -> Kind {
    let Some(fps) = r.fps.filter(|f| f.is_finite() && *f > 0.0) else {
        return Kind::Waiting;
    };
    let cap = r.cap.filter(|c| c.is_finite() && *c > 0.0);
    let uneven = r.longest_ms > 1_500.0 / fps;
    let holding_cap = cap.is_some_and(|c| fps >= c * HELD);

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
    if r.fg_mult > 1
        && gpu < GPU_BOUND
        && let Some(out) = r.output_fps.filter(|o| o.is_finite() && *o > 0.0)
    {
        let hit_output_cap = cap.is_some_and(|c| out >= c * HELD)
            || (r.vsync && out >= 58.0 && (out - (fps * r.fg_mult as f32)).abs() <= 4.0);
        if hit_output_cap && r.pc.is_none_or(|pc| pc < PC_BUSY) {
            return Kind::FgCap;
        }
    }
    if gpu >= GPU_BOUND {
        if r.gpu_power_throttle {
            return Kind::GpuPower;
        }
        if gpu_stall_detect_enabled()
            && let (Some(power_w), Some(limit_w)) = (r.gpu_power_w, r.gpu_limit_w)
            && limit_w >= GPU_STALL_MIN_LIMIT_W
            && power_w > GPU_STALL_MIN_POWER_W
            && (power_w / limit_w) < GPU_STALL_TDP_RATIO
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

const HOLD: Duration = Duration::from_millis(2000);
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

pub(crate) fn verdict(r: &Readings, now: Instant) -> Kind {
    let seen = classify(r);
    let mut held = STABLE.lock().unwrap_or_else(|e| e.into_inner());
    settle(&mut held, now, seen, r.pc)
}

pub(crate) fn portuguese() -> bool {
    static PT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PT.get_or_init(|| {
        std::env::var("LARP_LANGUAGE")
            .ok()
            .is_some_and(|s| s.trim().to_ascii_lowercase().starts_with("pt"))
            || remono_core::i18n::language().to_ascii_lowercase().starts_with("pt")
    })
}

pub(crate) fn describe(kind: Kind, r: &Readings, pt: bool) -> (String, PerfTone, Option<&'static str>) {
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
            tr("RAM full (paging). Close apps or lower cache.", "RAM cheia (pagefile). Feche apps em 2º plano."),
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
                (Some(w), Some(lim)) if lim > 0.0 => {
                    let pct = (w / lim * 100.0).clamp(0.0, 100.0);
                    format!("GPU STALL ({pct:.0}% TDP)")
                }
                _ => "GPU STALL".into(),
            };
            (
                val,
                PerfTone::Warn,
                tr("GPU waiting on PCIe/barriers (below TDP).", "GPU em espera (PCIe/barreiras, abaixo do TDP)."),
            )
        }
        Kind::BgCpu => {
            let delta = (r.pc.unwrap_or_default() - r.own_cpu.unwrap_or_default()).max(0.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Readings {
        Readings {
            fps: Some(40.0),
            cap: Some(60.0),
            longest_ms: 26.0,
            gpu: Some(60.0),
            own_cpu: Some(45.0),
            pc: Some(50.0),
            vram: Some((8 << 30, 15 << 30)),
            shared_vram: Some(128 << 20),
            busiest: Some(68.0),
            ram_avail_bytes: Some(12 << 30),
            commit_pct: Some(50.0),
            ..Default::default()
        }
    }

    #[test]
    fn limiter_verdicts_and_hysteresis_match_canonical_rules() {
        assert_eq!(classify(&Readings { fps: Some(59.5), longest_ms: 18.0, ..base() }), Kind::Smooth);
        assert_eq!(classify(&Readings { gpu: Some(97.0), ..base() }), Kind::Gpu);
        assert_eq!(classify(&Readings { gpu_thermal_throttle: true, ..base() }), Kind::GpuThermal);
        assert_eq!(classify(&Readings { vram: Some((15 << 30, 15 << 30)), shared_vram: Some(800 << 20), ..base() }), Kind::VramSpill);
        let t0 = Instant::now();
        let mut s = None;
        assert_eq!(settle(&mut s, t0, Kind::Cpu, Some(50.0)), Kind::Cpu);
        assert_eq!(settle(&mut s, t0 + Duration::from_millis(1000), Kind::Gpu, Some(50.0)), Kind::Cpu);
        assert_eq!(settle(&mut s, t0 + Duration::from_millis(3100), Kind::Gpu, Some(50.0)), Kind::Gpu);
    }
}
