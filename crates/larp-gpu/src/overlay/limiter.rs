//! The F9 "Limiter" line: what holds the frame rate back right now, or that
//! nothing does, with a short tip. It is read from figures the panel already
//! has once a refresh; [`verdict`] keeps it from flickering between readings.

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
    Gpu,
    /// The title's own threads, with the card not busy.
    Cpu,
    /// The whole PC is busy, not only this process.
    PcCpu,
    Vram,
    Shaders,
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
    /// The whole PC's processor use, percent.
    pub pc: Option<f32>,
    /// Card local memory in use and the DXGI budget, bytes.
    pub vram: Option<(u64, u64)>,
    /// Shared (system-RAM) video memory currently used by this process, bytes.
    pub shared_vram: Option<u64>,
    /// Pipelines being made or waiting to be.
    pub compiling: u32,
    pub busiest: Option<f32>,
}

/// The cap is held from this share of it up.
const HELD: f32 = 0.97;
const GPU_BOUND: f32 = 90.0;
const GPU_NEAR: f32 = 85.0;
const PC_BUSY: f32 = 92.0;
const PC_CLEAR: f32 = 80.0;
const VRAM_FULL: f32 = 0.94;
const VRAM_SPILL_LOCAL: f32 = 0.90;
const SHARED_VRAM_SPILL: u64 = 512 << 20;

/// One reading, from the figures of this moment alone.
pub(crate) fn classify(r: &Readings) -> Kind {
    let Some(fps) = r.fps.filter(|f| f.is_finite() && *f > 0.0) else {
        return Kind::Waiting;
    };
    let Some(cap) = r.cap.filter(|c| c.is_finite() && *c > 0.0) else {
        return Kind::Waiting;
    };
    let uneven = r.longest_ms > 1_500.0 / fps;
    if fps >= cap * HELD && !uneven {
        return Kind::Smooth;
    }
    if r.compiling > 0 && uneven {
        return Kind::Shaders;
    }
    let shared_spilling = r.shared_vram.is_some_and(|s| s >= SHARED_VRAM_SPILL);
    if r.vram.is_some_and(|(used, budget)| {
        budget > 0
            && (used >= budget
                || (uneven && used as f32 >= budget as f32 * VRAM_FULL)
                || (shared_spilling && used as f32 >= budget as f32 * VRAM_SPILL_LOCAL))
    }) {
        return Kind::Vram;
    }
    if fps >= cap * HELD {
        return Kind::Pacing;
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
        return Kind::Gpu;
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

/// Hints describe the native frame rate, with explicit awareness of Frame Generation output caps.
pub(super) fn describe(kind: Kind, r: &Readings, pt: bool) -> (String, PerfTone, Option<&'static str>) {
    let tr = |en: &'static str, br: &'static str| if pt { br } else { en };
    let gpu = r.gpu.unwrap_or_default();
    let (value, tip) = match kind {
        Kind::Waiting => return (tr("Measuring", "Medindo").into(), PerfTone::Muted, None),
        Kind::Smooth => return (format!("{} ({:.0} FPS)", tr("Smooth", "Fluido"), r.cap.unwrap_or_default()), PerfTone::Ok,
            Some(tr("On target. Keep your settings.", "Na meta. Mantenha os ajustes."))),
        Kind::Pacing => (tr("Uneven frames", "Quadros irregulares").into(),
            tr("Check the spikes in the graph.", "Veja os picos no gráfico.")),
        Kind::FgCap => (
            format!(
                "{} ({:.0} FPS)",
                tr("FG / VSync Cap", "Limite FG / VSync"),
                r.output_fps.or(r.cap).unwrap_or_default()
            ),
            tr("Disable VSync/driver cap or use FG 2x.", "Desative VSync/limite externo ou FG 2x."),
        ),
        Kind::Gpu => (format!("GPU ({gpu:.0}%)"),
            tr("Check GPU clocks and power in Advanced.", "Confira clock e potência no Avançado.")),
        Kind::Cpu => (format!("CPU (GPU {gpu:.0}%)"),
            tr("Close CPU-heavy apps first.", "Feche apps que usam muita CPU.")),
        Kind::PcCpu => (format!("CPU / PC ({:.0}%)", r.pc.unwrap_or_default()),
            tr("Check background tasks.", "Confira os apps em segundo plano.")),
        Kind::Vram => ("VRAM".into(), tr("Lower resolution, textures, or FG.", "Reduza resolução, texturas ou FG.")),
        Kind::Shaders => ("Shaders".into(), tr("Let compilation finish.", "Aguarde o fim da compilação.")),
        Kind::Balanced => (tr("Mixed", "Misto").into(), tr("Compare GPU and busiest thread.", "Compare a GPU e a thread mais ativa.")),
    };
    (value, PerfTone::Warn, Some(tip))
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
            pc: Some(50.0),
            vram: Some((8 << 30, 15 << 30)),
            shared_vram: Some(128 << 20),
            compiling: 0,
            busiest: Some(68.0),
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
        assert_eq!(classify(&Readings { gpu: Some(87.0), ..base() }), Kind::Balanced);
    }

    #[test]
    fn an_idle_card_below_the_cap_points_at_the_processor() {
        assert_eq!(classify(&base()), Kind::Cpu);
        assert_eq!(classify(&Readings { pc: Some(95.0), ..base() }), Kind::PcCpu);
    }

    #[test]
    fn memory_and_shaders_come_before_the_processor() {
        let full = Readings { vram: Some((15 << 30, 15 << 30)), ..base() };
        assert_eq!(classify(&full), Kind::Vram);
        assert_eq!(classify(&Readings { compiling: 12, longest_ms: 80.0, ..full }), Kind::Shaders);
    }

    #[test]
    fn shared_vram_spill_triggers_vram_limiter_before_cpu() {
        let spilling = Readings {
            fps: Some(20.0),
            output_fps: Some(59.0),
            fg_mult: 3,
            gpu: Some(82.0),
            pc: Some(60.0),
            busiest: Some(35.0),
            vram: Some((6_500 << 20, 6_800 << 20)),
            shared_vram: Some(1_100 << 20),
            longest_ms: 51.0,
            ..base()
        };
        assert_eq!(classify(&spilling), Kind::Vram);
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
        // 500ms later, PC CPU dropped to 60%: must not hold contradictory "CPU / PC (60%)"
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
        // A passing blip does not change it.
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
            Kind::Gpu,
            Kind::Cpu,
            Kind::PcCpu,
            Kind::Vram,
            Kind::Shaders,
            Kind::Balanced,
        ] {
            let (value, _, tip) = describe(kind, &r, false);
            assert!(!value.is_empty());
            assert!(tip.is_some_and(|t| t.len() <= 48), "{kind:?}");
            assert_ne!(tip, describe(kind, &r, true).2);
        }
    }
}
