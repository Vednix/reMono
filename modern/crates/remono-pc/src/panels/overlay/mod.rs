//! Canonical reMono F9 Performance Overlay (Neon Sunset Glass, 6 modes):
//! `Off (0) -> MiniLarp (1) -> MiniStrip (2) -> Summary (3) -> Full (4) -> Advanced (5) -> Off (0)`.
//! `F3` toggles `Off <-> Full`.
//!
//! Pixel-identical to reMono v1.3.5 (`perf_ui.rs` + `perf.rs` + `limiter.rs` + `sensors.rs`).

#[allow(dead_code)]
mod draw;
pub(super) mod line;
mod look;
#[allow(dead_code)]
mod small;
mod specs;
#[allow(dead_code)]
mod stats;
pub(super) mod temps;

pub(super) fn pc() -> String {
    specs::line()
}

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use super::Pane;
use super::figures::Figures;
use super::remono_ui::{
    self,
    limiter::{self, Readings},
    perf_ui::{self, GpuVendor, GraphStyle, PerfRow, PerfTone, PerfView, StackedBar},
    sensors,
};
use crate::render::figures::{Counted, Kept, Made};
use crate::render::rr::State;
use crate::render::slow::On;
use crate::{render, settings};
#[allow(unused_imports, reason = "for reMono's menu, which has these options")]
pub(crate) use look::set;

/// Refresh interval for the F9 overlay (250 ms matching v1.3.5).
pub(super) const EVERY: Duration = Duration::from_millis(250);

/// The 6 canonical F9 HUD modes (matching reMono v1.3.5 `perf::Size`).
pub(super) const NOTHING: u8 = 0;
pub(super) const MINI_LARP: u8 = 1;
pub(super) const MINI_STRIP: u8 = 2;
pub(super) const SUMMARY: u8 = 3;
pub(super) const FULL: u8 = 4;
pub(super) const ADVANCED: u8 = 5;

/// Compatibility alias used by `panels/mod.rs` to decide when to poll system load.
pub(super) const MEDIUM: u8 = MINI_STRIP;

/// F3 toggles Off <-> Full.
pub(super) fn shown_or_not(now: u8) -> u8 {
    if now == NOTHING { FULL } else { NOTHING }
}

/// F9 cycles Off -> MiniLarp -> MiniStrip -> Summary -> Full -> Advanced -> Off.
pub(super) fn next_size(now: u8) -> u8 {
    if now >= ADVANCED { NOTHING } else { now + 1 }
}

/// Parses `LARP_PERF_OVERLAY` identically to reMono v1.3.5.
pub(super) fn size_named(name: &str) -> u8 {
    match name.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" => NOTHING,
        "larp" | "mini-larp" | "compact" => MINI_LARP,
        "mini" | "small" | "simple" | "remono" | "mini-remono" => MINI_STRIP,
        "summary" | "medium" => SUMMARY,
        "advanced" => ADVANCED,
        _ => FULL,
    }
}

/// Latest rolling native FPS / frametime packed as f32 bits (consumed by F10 live card).
static LIVE_FPS: AtomicU32 = AtomicU32::new(0);
static LIVE_MS: AtomicU32 = AtomicU32::new(0);

#[allow(dead_code)]
pub(crate) fn live_fps_ms() -> Option<(f32, f32)> {
    let fps = f32::from_bits(LIVE_FPS.load(Relaxed));
    let ms = f32::from_bits(LIVE_MS.load(Relaxed));
    (fps.is_finite() && fps > 0.5 && ms.is_finite() && ms > 0.1).then_some((fps, ms))
}

fn bench_footer_note() -> Option<String> {
    static NOTE: OnceLock<Option<String>> = OnceLock::new();
    NOTE.get_or_init(|| {
        std::env::var("LARP_REMONO_BENCH_NOTE")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    })
    .clone()
}

fn graph_style() -> GraphStyle {
    static STYLE: OnceLock<GraphStyle> = OnceLock::new();
    *STYLE.get_or_init(|| {
        match std::env::var("LARP_PERF_GRAPH_STYLE")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "sparkline" | "line" | "a" => GraphStyle::Sparkline,
            _ => GraphStyle::Equalizer,
        }
    })
}

fn perf_corner_left() -> bool {
    if let Ok(raw) = std::env::var("LARP_PERF_CORNER") {
        let low = raw.trim().to_ascii_lowercase();
        if low == "left" {
            return true;
        }
        if low == "right" {
            return false;
        }
    }
    // Canonical reMono default: top-right (below balance), or left if user explicitly set panel_side=left.
    settings::wanted(remono_game::settings::Target::PanelSide) == Some(0.0)
}

fn mem_unit_gb() -> bool {
    static USE_GB: OnceLock<bool> = OnceLock::new();
    *USE_GB.get_or_init(|| {
        !matches!(
            std::env::var("LARP_PERF_MEM_UNIT")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "mb" | "mib"
        )
    })
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

fn fmt_mem_bytes(bytes: u64, use_gb: bool) -> String {
    if use_gb && bytes >= (1u64 << 30) {
        format!("{:.1} GB", gb(bytes))
    } else {
        format!("{} MB", bytes >> 20)
    }
}

fn fmt_mem_pair(used: u64, total: u64, use_gb: bool) -> String {
    if use_gb && (used >= (1u64 << 30) || total >= (1u64 << 30)) {
        format!("{:.1} / {:.1} GB", gb(used), gb(total))
    } else {
        format!("{} / {} MB", used >> 20, total >> 20)
    }
}

fn rate_and_time(ms: f32) -> String {
    let time = if ms < 99.95 { format!("{ms:.1}") } else { format!("{ms:.0}") };
    format!("{:>3.0} FPS {time:>6} ms", 1000.0 / ms.max(0.001))
}

fn gameplay_time(seconds: u64) -> String {
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

/// Canonical reMono top-right console badge (`REMONO-X 2.0.0` or `REMONO-S 2.0.0`),
/// matching Legacy `larp_gpu::overlay::perf::build_label` (never `-M`; the Modern
/// engine identity is displayed inside the Advanced column).
fn build_badge_text(model: &str, raw_id: &str) -> String {
    let console = if model.to_ascii_lowercase().contains("series s") { 'S' } else { 'X' };
    let id = raw_id.strip_prefix("reMono-").unwrap_or(raw_id);
    let id = id.strip_prefix('v').unwrap_or(id);
    let ver = id.split('-').next().unwrap_or_default();
    let mut parts = ver.split('.');
    let numeric = (0..3).all(|_| parts.next().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())));
    let ver = if numeric && parts.next().is_none() && ver.len() <= 21 { ver } else { "2.0.0" };
    let suffix = id.strip_prefix(ver).unwrap_or_default();
    let tag = ["-pre.", "-beta.", "-rc.", "-preview.", "-alpha.", "-dev."].into_iter().find_map(|prefix| {
        let rest = suffix.strip_prefix(prefix)?;
        let n = rest.split('-').next()?.parse::<u16>().ok()?;
        let base = format!("{prefix}{n}");
        let tail = rest.strip_prefix(&n.to_string()).unwrap_or_default();
        if tail == "-dev" || tail.starts_with("-dev-") {
            Some(format!("{base}-dev"))
        } else {
            Some(base)
        }
    }).or_else(|| {
        ["-preview", "-dev", "-alpha", "-beta", "-rc"].into_iter().find_map(|prefix| {
            let rest = suffix.strip_prefix(prefix)?;
            (rest.is_empty() || rest.starts_with('-')).then(|| prefix.to_owned())
        })
    });
    match tag {
        Some(t) => format!("REMONO-{console} {ver}{t}").to_ascii_uppercase(),
        None => format!("REMONO-{console} {ver}").to_ascii_uppercase(),
    }
}

fn format_texture_detail(raw: &str, pt: bool) -> String {
    let k = raw.trim().to_ascii_lowercase();
    if k.contains('2') {
        if pt { "-2 Níveis".into() } else { "-2 Levels".into() }
    } else if k.contains('1') {
        if pt { "-1 Nível".into() } else { "-1 Level".into() }
    } else if pt {
        "Máximo (Full)".into()
    } else {
        "Full".into()
    }
}

fn format_quality_short(raw: &str, pt: bool) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" | "0" => if pt { "Baixo" } else { "Low" },
        "medium" | "med" | "1" => if pt { "Médio" } else { "Med" },
        "high" | "2" => if pt { "Alto" } else { "High" },
        "ultra" | "3" => "Ultra",
        _ => if pt { "Padrão" } else { "Def" },
    }
}

fn format_fg_summary(fg_pill: Option<&str>, generator: &str, off_label: &str) -> String {
    let Some(pill) = fg_pill else {
        return off_label.to_owned();
    };
    if generator.is_empty() {
        return pill.to_owned();
    }
    let mult = pill.strip_prefix("FG ").unwrap_or(pill);
    format!("{generator} {mult}")
}

/// Computes estimated extra input latency (ms) introduced by Frame Generation
/// pacing hold-back (`(M - 1) / M * native_ft_ms`) plus FG dispatch overhead.
/// Returns `None` when FG is off (`fg_mult <= 1`) or frametime is non-positive.
pub(crate) fn fg_extra_input_lag_ms(native_ft_ms: f32, fg_mult: u32, dispatch_ms: f32) -> Option<f32> {
    if fg_mult <= 1 || !native_ft_ms.is_finite() || native_ft_ms <= 0.0 {
        return None;
    }
    let k = (fg_mult - 1) as f32;
    let m = fg_mult as f32;
    let disp = if dispatch_ms.is_finite() && dispatch_ms >= 0.0 { dispatch_ms } else { 0.0 };
    Some((k / m) * native_ft_ms + disp)
}

fn fg_latency_tone(lag_ms: f32) -> PerfTone {
    if lag_ms < 25.0 {
        PerfTone::Ok
    } else if lag_ms < 45.0 {
        PerfTone::Warn
    } else {
        PerfTone::Alert
    }
}

fn format_rt_summary(rays: bool, rr_active: bool, rr_raw: bool, cfg: &settings::OverlayConfigSummary, pt: bool) -> String {
    if !rays {
        return if pt { "Desligado".into() } else { "Off".into() };
    }
    if rr_active || cfg.rr_on {
        if rr_raw {
            "RT + RR Ultra".into()
        } else {
            "RT + RR".into()
        }
    } else if cfg.rt_light {
        if pt { "RT Leve".into() } else { "RT Light".into() }
    } else {
        "RT Console".into()
    }
}

fn short_cpu_name(name: &str) -> String {
    let name = name.split('@').next().unwrap_or(name);
    name.replace("(R)", "")
        .replace("(TM)", "")
        .split_whitespace()
        .filter(|w| {
            let lower = w.to_ascii_lowercase();
            !matches!(lower.as_str(), "amd" | "intel" | "cpu" | "processor" | "with" | "radeon" | "graphics")
                && !lower.ends_with("-core")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn short_gpu_name(name: &str) -> String {
    let name = name.replace("(R)", "").replace("(TM)", "");
    name.split_whitespace()
        .filter(|w| !matches!(w.to_ascii_lowercase().as_str(), "nvidia" | "geforce" | "amd" | "intel"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Sustained 1-second sliding-window minimum and maximum native FPS over the
/// rolling 60 s frame-time history (ported from v1.3.5 `perf.rs`).
fn window_min_max_fps(minute: &[f32]) -> Option<(f32, f32)> {
    const WINDOW_MS: f64 = 1000.0;
    const MIN_FULL_WINDOW_MS: f64 = 950.0;
    if minute.is_empty() {
        return None;
    }
    let (mut left, mut win_ms, mut win_frames) = (0usize, 0.0f64, 0usize);
    let (mut lo, mut hi) = (f64::INFINITY, 0.0f64);
    let (mut total_ms, mut total_frames) = (0.0f64, 0usize);
    for right in 0..minute.len() {
        let ms = f64::from(minute[right]);
        if !ms.is_finite() || ms <= 0.0 {
            continue;
        }
        total_ms += ms;
        total_frames += 1;
        win_ms += ms;
        win_frames += 1;
        while win_frames > 1 && left < right {
            let lms = f64::from(minute[left]);
            if !lms.is_finite() || lms <= 0.0 {
                left += 1;
                continue;
            }
            if win_ms - lms >= WINDOW_MS {
                win_ms -= lms;
                win_frames -= 1;
                left += 1;
            } else {
                break;
            }
        }
        if win_ms >= MIN_FULL_WINDOW_MS && win_frames > 0 {
            let fps = win_frames as f64 * 1000.0 / win_ms;
            lo = lo.min(fps);
            hi = hi.max(fps);
        }
    }
    if lo.is_finite() && hi > 0.0 {
        return Some((lo as f32, hi as f32));
    }
    if total_ms >= 250.0 && total_frames > 0 {
        let fps = (total_frames as f64 * 1000.0 / total_ms) as f32;
        return Some((fps, fps));
    }
    None
}

/// Process private resident bytes (`PrivateUsage`).
fn private_ram_bytes() -> u64 {
    let mut mem = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    unsafe {
        let own = windows::Win32::Foundation::HANDLE(GetCurrentProcess());
        if K32GetProcessMemoryInfo(own, (&raw mut mem).cast::<PROCESS_MEMORY_COUNTERS>(), mem.cb).as_bool() {
            mem.PrivateUsage as u64
        } else {
            0
        }
    }
}

/// Computes the busiest thread's single-core CPU usage (%) via `NtQuerySystemInformation`
/// once per second (identical zero-snapshot approach to reMono v1.3.5 `perf.rs`).
#[cfg(all(windows, target_arch = "x86_64"))]
fn busiest_thread_pct() -> Option<f32> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;

    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, ret_len: *mut u32) -> i32;
    }

    type ThreadSnap = (u32, u64, u64); // (tid, total_100ns, created)
    static STATE: Mutex<(Option<Instant>, Option<f32>, Vec<ThreadSnap>)> = Mutex::new((None, None, Vec::new()));
    static BUF: Mutex<Vec<u8>> = Mutex::new(Vec::new());

    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if let Some(prev) = st.0
        && now.duration_since(prev) < Duration::from_millis(950)
    {
        return st.1;
    }

    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = -1073741820;
    let mut buf = BUF.lock().unwrap_or_else(|e| e.into_inner());
    if buf.len() < 256 * 1024 {
        buf.resize(256 * 1024, 0);
    }
    let mut ret_len = 0u32;
    let mut ok = false;
    for _ in 0..4 {
        let rc = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buf.as_mut_ptr().cast(), buf.len() as u32, &mut ret_len) };
        if rc >= 0 {
            ok = true;
            break;
        }
        if rc == STATUS_INFO_LENGTH_MISMATCH {
            let next_len = (ret_len as usize).max(buf.len() * 2).min(32 * 1024 * 1024);
            buf.resize(next_len, 0);
        } else {
            break;
        }
    }
    let mut threads = Vec::new();
    if ok {
        let me = unsafe { GetCurrentProcessId() } as usize;
        let slice = &buf[..(ret_len as usize).min(buf.len())];
        let mut off = 0usize;
        while off + 0x100 <= slice.len() {
            let next_off = u32::from_ne_bytes(slice[off..off + 4].try_into().unwrap()) as usize;
            let num_threads = u32::from_ne_bytes(slice[off + 4..off + 8].try_into().unwrap()) as usize;
            let pid = usize::from_ne_bytes(slice[off + 0x50..off + 0x58].try_into().unwrap());
            if pid == me {
                let avail = if next_off == 0 { slice.len() - off } else { next_off.min(slice.len() - off) };
                if num_threads <= avail.saturating_sub(0x100) / 0x50 {
                    threads.reserve(num_threads);
                    let base = off + 0x100;
                    for i in 0..num_threads {
                        let t = base + i * 0x50;
                        if t + 0x50 > slice.len() {
                            break;
                        }
                        let kernel = i64::from_ne_bytes(slice[t..t + 8].try_into().unwrap()).max(0) as u64;
                        let user = i64::from_ne_bytes(slice[t + 8..t + 16].try_into().unwrap()).max(0) as u64;
                        let created = u64::from_ne_bytes(slice[t + 16..t + 24].try_into().unwrap());
                        let tid = usize::from_ne_bytes(slice[t + 0x30..t + 0x38].try_into().unwrap()) as u32;
                        if tid != 0 {
                            threads.push((tid, kernel.saturating_add(user), created));
                        }
                    }
                }
                break;
            }
            if next_off < 0x100 {
                break;
            }
            off = off.saturating_add(next_off);
        }
    }
    threads.sort_unstable_by_key(|t| t.0);
    if let Some(prev) = st.0 {
        let wall = now.duration_since(prev).as_secs_f64() * 1e7;
        if wall > 0.0 {
            let max_delta = threads
                .iter()
                .filter_map(|&(tid, ticks, created)| {
                    let i = st.2.binary_search_by_key(&tid, |x| x.0).ok()?;
                    (st.2[i].2 == created).then(|| ticks.saturating_sub(st.2[i].1))
                })
                .max()
                .unwrap_or(0);
            st.1 = Some((max_delta as f64 * 100.0 / wall).clamp(0.0, 100.0) as f32);
        }
    }
    st.0 = Some(now);
    st.2 = threads;
    st.1
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn busiest_thread_pct() -> Option<f32> {
    None
}

/// Complete telemetry snapshot used to build the canonical Neon Sunset Glass F9 view.
#[derive(Clone, Debug, Default)]
pub(super) struct Snapshot {
    pub(super) numbers: Figures,
    pub(super) minute: Vec<f32>,
    pub(super) picture: [u32; 2],
    pub(super) model: &'static str,
    pub(super) made: Made,
    pub(super) counted: Counted,
    pub(super) card: Option<[[u64; 2]; 2]>,
    pub(super) kept: Kept,
    pub(super) vram_target: Option<u64>,
    pub(super) stream_pool: Option<(u64, u64, u64)>,
    pub(super) private_ram: u64,
    pub(super) ram_goal_mb: Option<u64>,
    pub(super) busiest_thread: Option<f32>,
    pub(super) vendor: Option<GpuVendor>,
    pub(super) gpu_sensors: Option<sensors::GpuSensors>,
    pub(super) cpu_live: sensors::CpuLiveSensors,
    pub(super) sys_mem: Option<sensors::SystemMemory>,
    pub(super) cap_fps: Option<f32>,
    pub(super) fg_each: u32,
    pub(super) fg_dispatch_ms: f32,
    pub(super) gameplay_secs: u64,
    pub(super) gameplay_total_avg: Option<f64>,
    pub(super) submit_ms: Option<f32>,
    pub(super) gpu_wait_ms: Option<f32>,
    pub(super) copied_mb_per_frame: Option<f32>,
    pub(super) config: settings::OverlayConfigSummary,
}

fn prow(label: &str, value: String, value_tone: PerfTone) -> PerfRow {
    PerfRow {
        label: label.to_owned(),
        value,
        label_tone: PerfTone::Muted,
        value_tone,
        bar: None,
        bar_mark: None,
        bar_gradient: false,
        dot: None,
        note: None,
    }
}

impl Snapshot {
    pub(super) fn perf_view(&self, mode: u8, now: Instant) -> PerfView {
        let compact = mode == MINI_STRIP;
        let detailed = matches!(mode, FULL | ADVANCED);
        let use_gb = mem_unit_gb();
        let pt = limiter::portuguese();
        let tr = |en: &'static str, br: &'static str| if pt { br } else { en };

        let native_fps = self.numbers.frame.filter(|&ms| ms > 0.001).map(|ms| 1000.0 / ms);
        let fg_mult = if self.fg_each > 0 { self.fg_each + 1 } else { 1 };
        let shown_fg = self.numbers.shown.map(f64::from);

        let (fps_text, native_fps_text, fg_pill) = if let Some(fg_rate) = shown_fg {
            let mult_lbl = if fg_mult > 1 { format!("FG {fg_mult}x") } else { "FG On".to_owned() };
            (format!("{fg_rate:.0}"), native_fps.map(|f| format!("({f:.0})")), Some(mult_lbl))
        } else {
            (native_fps.map_or_else(|| "--".to_owned(), |f| format!("{f:.0}")), None, None)
        };
        let frametime_text = self.numbers.frame.map_or_else(|| "- ms".to_owned(), |ms| format!("{ms:.1} ms"));
        let badge_text = build_badge_text(self.model, option_env!("REMONO_BUILD_ID").unwrap_or("2.0.0-dev"));

        let render_line = match self.made.upscaler {
            Some((_, drawn)) => Some(format!("{}x{} > {}x{}", drawn[0], drawn[1], self.made.output[0], self.made.output[1])),
            None if self.made.output[0] > 0 => Some(format!("{}x{} (TAAU)", self.made.output[0], self.made.output[1])),
            None => None,
        };

        let minute_ms: f64 = self.minute.iter().map(|&ms| f64::from(ms)).sum();
        let minute_avg = (!self.minute.is_empty() && minute_ms > 0.0).then(|| self.minute.len() as f64 * 1000.0 / minute_ms);
        let recent_peak = self.numbers.last.iter().rev().take(60).copied().fold(0.0f32, f32::max);
        let commit_pct = self.sys_mem.and_then(|m| {
            (m.commit_limit > 0).then(|| (m.commit_used as f64 * 100.0 / m.commit_limit as f64) as f32)
        });
        let readings = Readings {
            fps: native_fps,
            output_fps: shown_fg.map(|v| v as f32),
            fg_mult,
            vsync: crate::render::refresh::interval() > 0,
            cap: self.cap_fps,
            longest_ms: recent_peak,
            gpu: self.numbers.card,
            own_cpu: self.numbers.processor.map(|p| p[0]),
            pc: self.numbers.processor.map(|p| p[1]),
            busiest: self.busiest_thread,
            vram: self.card.map(|c| (c[0][0], c[0][1])),
            shared_vram: self.card.map(|c| c[1][0]),
            compiling: self.numbers.waiting.min(u32::MAX as u64) as u32,
            gpu_temp_c: self.gpu_sensors.and_then(|s| s.temp_c),
            gpu_power_w: self.gpu_sensors.and_then(|s| s.power_w),
            gpu_limit_w: self.gpu_sensors.and_then(|s| s.limit_w),
            gpu_thermal_throttle: self.gpu_sensors.is_some_and(|s| s.is_thermal_throttling()),
            gpu_power_throttle: self.gpu_sensors.is_some_and(|s| s.is_power_throttling()),
            pcie_degraded: self.gpu_sensors.is_some_and(|s| s.pcie_degraded(self.numbers.card)),
            pcie_width: self.gpu_sensors.and_then(|s| s.pcie_width),
            pcie_max_width: self.gpu_sensors.and_then(|s| s.pcie_max_width),
            cpu_effective_mhz: self.cpu_live.effective_mhz,
            cpu_temp_c: self.cpu_live.temp_c,
            cpu_clock_throttle: self.cpu_live.is_clock_throttling(self.numbers.processor.map(|p| p[0]), self.numbers.processor.map(|p| p[1])),
            on_battery: self.cpu_live.on_battery,
            power_saver: self.cpu_live.power_saver,
            ram_avail_bytes: self.sys_mem.map(|m| m.available),
            commit_pct,
        };
        let lim_kind = limiter::verdict(&readings, now);
        let (lim_val, lim_tone, lim_tip) = limiter::describe(lim_kind, &readings, pt);
        let diagnosis = PerfRow {
            label: "Limiter".to_owned(),
            value: lim_val,
            label_tone: PerfTone::Muted,
            value_tone: lim_tone,
            bar: None,
            bar_mark: None,
            bar_gradient: false,
            dot: None,
            note: lim_tip.map(str::to_owned),
        };

        let mut rows = Vec::new();
        let mut vram_stack = None;
        let mut pool_rows = Vec::new();
        let mut advanced = Vec::new();

        if compact {
            if let Some(avg) = minute_avg {
                let secs = (minute_ms / 1000.0).min(60.0);
                rows.push(prow(&format!("FPS Native AVG {secs:.0}s"), format!("{avg:.1} FPS"), PerfTone::Normal));
                if fg_mult > 1 {
                    rows.push(prow("FPS AVG (With FG)", format!("{:.1} FPS", avg * f64::from(fg_mult)), PerfTone::Ok));
                }
            }
            if let Some([one, _, _]) = self.numbers.slow.filter(|_| self.minute.len() >= 100) {
                rows.push(prow("1% Low", rate_and_time(one).trim().to_owned(), PerfTone::Accent));
            } else {
                rows.push(prow("1% Low", "-".to_owned(), PerfTone::Muted));
            }
            rows.push(diagnosis);
            if let Some(busy) = self.numbers.card {
                rows.push(prow("GPU", format!("{busy:.0}%"), if busy >= 95.0 { PerfTone::Ok } else { PerfTone::Accent }));
            }
            if let Some([own, pc]) = self.numbers.processor {
                let thr = self.busiest_thread.unwrap_or(own);
                let tone = if pc >= 90.0 || thr >= 90.0 { PerfTone::Warn } else { PerfTone::Accent };
                rows.push(prow("CPU", format!("{own:.0}% | Thr {thr:.0}%"), tone));
            }
            return PerfView {
                compact: true,
                advanced,
                gpu_vendor: self.vendor,
                badge_text,
                fps_text,
                native_fps_text,
                frametime_text,
                fg_pill,
                render_line,
                graph_style: graph_style(),
                graph_top_ms: 33.3,
                graph: Vec::new(),
                rows,
                vram_stack,
                pool_rows,
                footer_note: bench_footer_note(),
            };
        }

        // Frametime graph (last 120 frames, matching v1.3.5)
        let recent_slice = &self.numbers.last[self.numbers.last.len().saturating_sub(120)..];
        let longest_win = recent_slice.iter().copied().fold(0.0f32, f32::max);
        let mut sorted: Vec<f32> = recent_slice.to_vec();
        sorted.sort_by(f32::total_cmp);
        let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
        let top_ms = longest_win.max(1000.0 / 30.0);
        let graph: Vec<(f32, bool)> = recent_slice
            .iter()
            .map(|&ms| ((ms / top_ms).clamp(0.0, 1.0), median > 0.0 && ms > 1.5 * median))
            .collect();

        if detailed {
            rows.push(prow("Gameplay", gameplay_time(self.gameplay_secs), PerfTone::Accent));
        }
        if let Some(avg) = minute_avg {
            let secs = (minute_ms / 1000.0).min(60.0);
            rows.push(prow(&format!("FPS Native AVG {secs:.0}s"), format!("{avg:.1} FPS"), PerfTone::Normal));
            if detailed {
                match self.gameplay_total_avg {
                    Some(tavg) => rows.push(prow("FPS Native AVG Total", format!("{tavg:.1} FPS"), PerfTone::Normal)),
                    None => rows.push(prow("FPS Native AVG Total", "-".to_owned(), PerfTone::Muted)),
                }
            }
            if fg_mult > 1 {
                rows.push(prow("FPS AVG (With FG)", format!("{:.1} FPS", avg * f64::from(fg_mult)), PerfTone::Ok));
                let native_ft_ms = if avg > 0.0 { (1000.0 / avg) as f32 } else { 0.0 };
                if let Some(lag_ms) = fg_extra_input_lag_ms(native_ft_ms, fg_mult, self.fg_dispatch_ms) {
                    rows.push(prow(
                        tr("FG Latency", "Latência FG"),
                        format!("+{lag_ms:.1} ms"),
                        fg_latency_tone(lag_ms),
                    ));
                }
            }
        } else {
            rows.push(prow("FPS Native AVG", "-".to_owned(), PerfTone::Muted));
            if detailed {
                rows.push(prow("FPS Native AVG Total", "-".to_owned(), PerfTone::Muted));
            }
        }

        if let Some([one, tenth, longest]) = self.numbers.slow.filter(|_| self.minute.len() >= 100) {
            if detailed && let Some((lo_fps, hi_fps)) = window_min_max_fps(&self.minute) {
                let fmt_ms = |ms: f32| if ms >= 1000.0 { format!("{ms:.0}") } else { format!("{ms:.1}") };
                let (lo_ms, hi_ms) = (1000.0 / lo_fps, 1000.0 / hi_fps);
                rows.push(prow(
                    "Min / Max (60s)",
                    format!("{lo_fps:.0} / {hi_fps:.0} FPS ({} / {} ms)", fmt_ms(lo_ms), fmt_ms(hi_ms)),
                    PerfTone::Normal,
                ));
                if fg_mult > 1 {
                    let (fg_lo, fg_hi) = (lo_fps * fg_mult as f32, hi_fps * fg_mult as f32);
                    rows.push(prow(
                        "Min / Max FG (60s)",
                        format!("{fg_lo:.0} / {fg_hi:.0} FPS ({} / {} ms)", fmt_ms(1000.0 / fg_lo), fmt_ms(1000.0 / fg_hi)),
                        PerfTone::Ok,
                    ));
                }
            }
            rows.push(prow("1% Low", rate_and_time(one).trim().to_owned(), PerfTone::Accent));
            rows.push(prow("0.1% Low", rate_and_time(tenth).trim().to_owned(), PerfTone::Accent));
            rows.push(prow("Longest Frame", rate_and_time(longest).trim().to_owned(), PerfTone::Muted));
        } else {
            for lbl in ["1% Low", "0.1% Low", "Longest Frame"] {
                rows.push(prow(lbl, "-".to_owned(), PerfTone::Muted));
            }
        }
        rows.push(diagnosis);

        if let Some(busy) = self.numbers.card {
            let gpu_val = match self.copied_mb_per_frame {
                Some(mb) if mb.is_finite() => format!("{busy:.0}%  {mb:.2} MB/f"),
                _ => format!("{busy:.0}%"),
            };
            rows.push(prow("GPU", gpu_val, PerfTone::Accent));
        }
        if let Some([own, pc]) = self.numbers.processor {
            rows.push(prow("CPU", format!("{own:.0}% Game | {pc:.0}% PC"), if pc >= 90.0 { PerfTone::Warn } else { PerfTone::Accent }));
            if let Some(thr) = self.busiest_thread {
                rows.push(prow("Busiest Thread", format!("{thr:.0}%"), if thr >= 90.0 { PerfTone::Warn } else { PerfTone::Accent }));
            }
        }
        if self.private_ram > 0 {
            let ram_mib = self.private_ram >> 20;
            rows.push(prow(
                "RAM Private",
                fmt_mem_bytes(self.private_ram, use_gb),
                if self.ram_goal_mb.is_some_and(|lim| ram_mib > lim) { PerfTone::Warn } else { PerfTone::Accent },
            ));
            if let Some(mib) = self.ram_goal_mb {
                rows.push(prow("RAM Goal", fmt_mem_bytes(mib << 20, use_gb), PerfTone::Muted));
            }
        }

        if let Some((used, budget, refused)) = self.stream_pool
            && budget > 0
        {
            let frac = (used as f32 / budget as f32).clamp(0.0, 1.0);
            rows.push(PerfRow {
                label: "Stream Pool".to_owned(),
                value: fmt_mem_pair(used, budget, use_gb),
                label_tone: PerfTone::Muted,
                value_tone: if frac > 0.92 { PerfTone::Warn } else { PerfTone::Accent },
                bar: Some((frac, if frac > 0.92 { [251, 191, 36] } else { [56, 189, 248] })),
                bar_mark: None,
                bar_gradient: false,
                dot: None,
                note: None,
            });
            if detailed && refused > 0 {
                rows.push(prow("Pool Refusals", refused.to_string(), PerfTone::Warn));
            }
        }

        if let Some([[used, budget], [shared_used, shared_budget]]) = self.card {
            let effective = used.saturating_sub(self.kept.later);
            let warn = self.vram_target.is_some_and(|t| effective > t) || (budget > 0 && used > budget);
            let frac = if budget > 0 { (used as f32 / budget as f32).clamp(0.0, 1.0) } else { 0.0 };
            rows.push(PerfRow {
                label: "VRAM Used".to_owned(),
                value: fmt_mem_pair(used, budget, use_gb),
                label_tone: PerfTone::Muted,
                value_tone: if warn { PerfTone::Warn } else { PerfTone::Accent },
                bar: Some((frac, if warn { [251, 191, 36] } else { [244, 114, 182] })),
                bar_mark: None,
                bar_gradient: false,
                dot: None,
                note: None,
            });
            if let Some(target) = self.vram_target.filter(|&t| t > 0) {
                rows.push(prow("VRAM Target", fmt_mem_bytes(target, use_gb), PerfTone::Muted));
            }
            if detailed {
                if shared_used >= (512 << 20) || mode == ADVANCED {
                    rows.push(prow(
                        "Shared VRAM",
                        fmt_mem_pair(shared_used, shared_budget, use_gb),
                        if shared_used > shared_budget { PerfTone::Warn } else { PerfTone::Muted },
                    ));
                }
                let k = &self.kept;
                let unnamed_c = remono_ui::unnamed_rgb();
                let mut parts: Vec<(&str, u64, [u8; 3])> = vec![
                    ("Streamed Textures", k.files + k.later, [0x60, 0xa5, 0xfa]),
                    ("Texture Objects", k.drawn, [0xf5, 0x9e, 0x0b]),
                    ("Geometry Buffers", k.buffers, [0xc0, 0x84, 0xfc]),
                    ("Heaps Free Space", k.free, remono_ui::free_rgb()),
                ];
                parts.retain(|p| p.1 > 0);
                parts.sort_by_key(|&(_, b, _)| std::cmp::Reverse(b));
                let named: u64 = parts.iter().map(|p| p.1).sum();
                let unnamed = used.saturating_sub(named);
                let scale = budget.max(used).max(named).max(1) as f32;
                let mut stacked: Vec<(f32, [u8; 3])> = parts.iter().map(|&(_, b, c)| (b as f32 / scale, c)).collect();
                if unnamed > 0 {
                    stacked.push((unnamed as f32 / scale, unnamed_c));
                }
                vram_stack = Some(StackedBar { parts: stacked, mark: Some((budget as f32 / scale).clamp(0.0, 1.0)) });
                if unnamed > 0 {
                    let at = parts.iter().position(|p| p.1 < unnamed).unwrap_or(parts.len());
                    parts.insert(at, ("Driver / Unpooled", unnamed, unnamed_c));
                }
                const ROW_LEAST: u64 = 64 << 20;
                let small: u64 = parts.iter().filter(|p| p.1 < ROW_LEAST).map(|p| p.1).sum();
                parts.retain(|p| p.1 >= ROW_LEAST);
                if small > 0 {
                    parts.push(("Other Pools", small, remono_ui::other_rgb()));
                }
                for (name, bytes, col) in parts {
                    pool_rows.push(PerfRow {
                        label: name.to_owned(),
                        value: fmt_mem_bytes(bytes, use_gb),
                        label_tone: if col == unnamed_c { PerfTone::Muted } else { PerfTone::Rgb(col) },
                        value_tone: PerfTone::Normal,
                        bar: Some(((bytes as f32 / scale).clamp(0.0, 1.0), col)),
                        bar_mark: None,
                        bar_gradient: false,
                        dot: None,
                        note: None,
                    });
                }
            }
        }

        let pipe_total = self.counted.pipelines.max(self.counted.pipelines_made + self.counted.pipelines_loaded);
        rows.push(prow("Pipelines", pipe_total.to_string(), PerfTone::Accent));
        if detailed {
            rows.push(prow(
                "Made / Loaded",
                format!("{} / {}", self.counted.pipelines_made, self.counted.pipelines_loaded),
                PerfTone::Muted,
            ));
        }
        let waiting = self.numbers.waiting.max(self.counted.pipelines_waiting);
        if waiting > 0 {
            rows.push(prow("Compiling", format!("{waiting} Queued"), PerfTone::Warn));
        }

        if mode == ADVANCED {
            advanced.push(prow("HARDWARE", String::new(), PerfTone::Accent));
            if let Some(cpu) = sensors::cpu() {
                advanced.push(prow("CPU", format!("{}  {}C/{}T", short_cpu_name(&cpu.name), cpu.cores, cpu.threads), PerfTone::Muted));
            }
            let cpu_throttling = self.cpu_live.is_clock_throttling(self.numbers.processor.map(|p| p[0]), self.numbers.processor.map(|p| p[1]));
            if let Some(eff) = self.cpu_live.effective_mhz {
                let val = match self.cpu_live.base_mhz {
                    Some(base) if cpu_throttling => format!("{eff} MHz (base {base})"),
                    _ => format!("{eff} MHz"),
                };
                advanced.push(prow("CPU Clock", val, if cpu_throttling { PerfTone::Alert } else { PerfTone::Accent }));
            }
            if let Some(temp) = self.cpu_live.temp_c {
                let tone = if temp >= 90 { PerfTone::Alert } else if temp >= 82 { PerfTone::Warn } else { PerfTone::Accent };
                advanced.push(prow("CPU Temp", format!("{temp} °C"), tone));
            }
            if self.cpu_live.on_battery || self.cpu_live.power_saver {
                let lbl = if self.cpu_live.on_battery { tr("Battery", "Bateria") } else { tr("Power Saver", "Economia de energia") };
                advanced.push(prow(tr("Power Plan", "Plano energia"), lbl.to_owned(), PerfTone::Alert));
            }
            if let Some(gpu) = sensors::gpu_identity() {
                let val = match &gpu.driver {
                    Some(drv) => format!("{}  {drv}", short_gpu_name(&gpu.name)),
                    None => short_gpu_name(&gpu.name),
                };
                advanced.push(prow("GPU", val, PerfTone::Normal));
            }
            if let (Some(submit), Some(wait)) = (self.submit_ms, self.gpu_wait_ms) {
                advanced.push(prow(tr("Submit / GPU wait", "Envio / espera GPU"), format!("{submit:.1} / {wait:.1} ms"), PerfTone::Accent));
            } else if let Some(wait) = self.gpu_wait_ms {
                advanced.push(prow(tr("Submit / GPU wait", "Envio / espera GPU"), format!("0.0 / {wait:.1} ms"), PerfTone::Accent));
            }
            if let Some(s) = self.gpu_sensors {
                if let Some(temp) = s.temp_c {
                    let tone = if temp >= 87 { PerfTone::Alert } else if temp >= 82 { PerfTone::Warn } else { PerfTone::Accent };
                    advanced.push(prow("GPU Temp", format!("{temp} °C"), tone));
                }
                if let Some(core) = s.core_mhz {
                    let val = match s.memory_mhz {
                        Some(mem) => format!("{core} MHz  mem {mem}"),
                        None => format!("{core} MHz"),
                    };
                    advanced.push(prow("GPU Clock", val, PerfTone::Accent));
                }
                if let Some(power) = s.power_w {
                    let near = s.limit_w.is_some_and(|lim| lim > 0.0 && power >= lim * 0.98);
                    let val = match s.limit_w {
                        Some(lim) if lim > 0.0 => {
                            let pct = (power / lim * 100.0).clamp(0.0, 200.0);
                            format!("{power:.0} / {lim:.0} W ({pct:.0}%)")
                        }
                        Some(lim) => format!("{power:.0} / {lim:.0} W"),
                        None => format!("{power:.0} W"),
                    };
                    let tone = if s.is_severe_throttle() { PerfTone::Alert } else if near || s.is_power_throttling() { PerfTone::Warn } else { PerfTone::Accent };
                    advanced.push(prow(tr("GPU Power", "Potência GPU"), val, tone));
                }
                if let Some(pcie) = s.pcie_text(self.numbers.card) {
                    advanced.push(prow("PCIe Link", pcie, if s.pcie_degraded(self.numbers.card) { PerfTone::Alert } else { PerfTone::Accent }));
                }
                if let Some(reason) = s.throttle_text() {
                    advanced.push(prow(tr("Clock limit", "Limite do clock"), reason.to_owned(), if s.is_severe_throttle() { PerfTone::Alert } else { PerfTone::Warn }));
                }
            }
            if let (Some(gpu), Some([[_, budget], _])) = (sensors::gpu_identity(), self.card)
                && budget > 0
                && gpu.dedicated > 0
            {
                advanced.push(prow(tr("DXGI / physical", "DXGI / física"), fmt_mem_pair(budget, gpu.dedicated, use_gb), PerfTone::Accent));
            }
            if let Some(m) = self.sys_mem {
                let used = m.total.saturating_sub(m.available);
                let tone = if m.available < (1_200 << 20) { PerfTone::Alert } else if used * 100 >= m.total * 90 { PerfTone::Warn } else { PerfTone::Accent };
                advanced.push(prow(tr("PC RAM", "RAM do PC"), fmt_mem_pair(used, m.total, use_gb), tone));
                if m.commit_limit > 0 {
                    let ct = if m.commit_used * 100 >= m.commit_limit * 92 { PerfTone::Alert } else if m.commit_used * 100 >= m.commit_limit * 86 { PerfTone::Warn } else { PerfTone::Muted };
                    advanced.push(prow(tr("Commit Charge", "Comprometida"), fmt_mem_pair(m.commit_used, m.commit_limit, use_gb), ct));
                }
            }

            advanced.push(prow(tr("CONFIGURATION", "CONFIGURAÇÃO"), String::new(), PerfTone::Accent));
            let cfg = &self.config;
            let console_short = if cfg.ps5_pro && !self.model.to_ascii_lowercase().contains("series s") {
                "PS5 Pro"
            } else {
                self.model.trim_start_matches("Xbox ")
            };
            let cap_str = self.cap_fps.map_or_else(|| "—".to_owned(), |c| format!("{c:.0} FPS"));
            advanced.push(prow(tr("Profile / cap", "Perfil / limite"), format!("{console_short}  ·  {cap_str}"), PerfTone::Normal));

            let upsc = match self.made.upscaler {
                Some((name, drawn)) if self.made.output[0] > 0 => {
                    let pct = 100.0 * drawn[0] as f32 / self.made.output[0] as f32;
                    if !cfg.upscaler_mode.is_empty() {
                        format!("{name} {} ({pct:.0}%)", cfg.upscaler_mode)
                    } else {
                        format!("{name}  {pct:.1}%")
                    }
                }
                Some((name, _)) => {
                    if !cfg.upscaler_mode.is_empty() {
                        format!("{name} {}", cfg.upscaler_mode)
                    } else {
                        name.to_owned()
                    }
                }
                None => tr("Game default", "Padrão do jogo").to_owned(),
            };
            advanced.push(prow("Upscaling", upsc, PerfTone::Normal));

            let rr_active = matches!(self.made.reconstruction, State::Makes);
            let rt_lbl = format_rt_summary(self.made.rays, rr_active, render::rr::raw(), cfg, pt);
            advanced.push(prow("Ray Tracing", rt_lbl, if self.made.rays { PerfTone::Normal } else { PerfTone::Muted }));

            let is_nvidia = self.vendor == Some(GpuVendor::Nvidia);
            if is_nvidia || cfg.nr_on {
                let nr_val = if cfg.nr_on {
                    let sc = if cfg.nr_scale.is_empty() { "100%" } else { &cfg.nr_scale };
                    format!("On ({sc})")
                } else {
                    tr("Off", "Desligado").to_owned()
                };
                advanced.push(prow("DLSS 5 Neural", nr_val, if cfg.nr_on { PerfTone::Accent } else { PerfTone::Muted }));
            }

            let off_lbl = tr("Off", "Desligado");
            let fg_val = format_fg_summary(fg_pill.as_deref(), &cfg.fg_generator, off_lbl);
            advanced.push(prow(tr("Frame Gen", "Geração quadros"), fg_val, if fg_pill.is_some() { PerfTone::Ok } else { PerfTone::Normal }));
            let reflex_lbl = match self.made.reflex {
                0 => off_lbl,
                1 => tr("On", "Ligado"),
                2 => tr("On + Boost", "Ligado + Boost"),
                _ => "XeSS",
            };
            advanced.push(prow("Reflex", reflex_lbl.to_owned(), PerfTone::Normal));

            advanced.push(prow(tr("Textures", "Texturas"), format_texture_detail(&cfg.texture_detail, pt), PerfTone::Normal));
            let draw = if cfg.draw_scale.is_empty() { "100%" } else { &cfg.draw_scale };
            let traf = if cfg.traffic_density.is_empty() { "100%" } else { &cfg.traffic_density };
            let crowd = if cfg.crowd_density.is_empty() { "100%" } else { &cfg.crowd_density };
            advanced.push(prow(tr("Draw / Traf / Crowd", "Dist / Trâns / Mult"), format!("{draw} / {traf} / {crowd}"), PerfTone::Normal));
            if !cfg.reflection_quality.is_empty() || !cfg.mirror_quality.is_empty() || !cfg.gi_quality.is_empty() {
                advanced.push(prow(
                    tr("Refl / Mir / GI", "Refl / Esp / GI"),
                    format!(
                        "{} / {} / {}",
                        format_quality_short(&cfg.reflection_quality, pt),
                        format_quality_short(&cfg.mirror_quality, pt),
                        format_quality_short(&cfg.gi_quality, pt),
                    ),
                    PerfTone::Normal,
                ));
            }
            if !cfg.sun_shadow_quality.is_empty() || !cfg.local_shadow_quality.is_empty() || !cfg.rt_shadow_quality.is_empty() {
                let rt_sh = if self.made.rays { format_quality_short(&cfg.rt_shadow_quality, pt) } else { "Off" };
                advanced.push(prow(
                    tr("Shadows (S/L/RT)", "Sombras (S/L/RT)"),
                    format!(
                        "{} / {} / {rt_sh}",
                        format_quality_short(&cfg.sun_shadow_quality, pt),
                        format_quality_short(&cfg.local_shadow_quality, pt),
                    ),
                    PerfTone::Normal,
                ));
            }
            advanced.push(prow(tr("Engine", "Motor"), "Modern (D3D12 Native)".to_owned(), PerfTone::Accent));

            if !self.minute.is_empty() && minute_ms > 0.0 {
                let mut samples = self.minute.clone();
                let mid = samples.len() / 2;
                let (lower, middle, _) = samples.select_nth_unstable_by(mid, f32::total_cmp);
                let median = if mid > 0 && self.minute.len().is_multiple_of(2) {
                    (lower.iter().copied().fold(0.0f32, f32::max) + *middle) * 0.5
                } else {
                    *middle
                };
                let held = |fps: f32| {
                    (samples.iter().filter(|&&ms| ms <= 1010.0 / fps).map(|&ms| f64::from(ms)).sum::<f64>() * 100.0 / minute_ms)
                        .clamp(0.0, 100.0)
                };
                let hitches = samples.iter().filter(|&&ms| ms > 50.0).count();
                let (min_ms, max_ms) = samples.iter().fold((f32::INFINITY, 0.0f32), |(lo, hi), &ms| (lo.min(ms), hi.max(ms)));
                let lo_fps = if max_ms > 0.0 { (1000.0 / max_ms).round() as u32 } else { 0 };
                let hi_fps = if min_ms.is_finite() && min_ms > 0.0 { (1000.0 / min_ms).round() as u32 } else { 0 };
                advanced.push(prow(tr("FRAME PACING", "FLUIDEZ"), String::new(), PerfTone::Accent));
                advanced.push(prow(tr("Window", "Janela"), format!("{:.1} s  ·  {} fr", minute_ms / 1000.0, samples.len()), PerfTone::Normal));
                advanced.push(prow(tr("Median", "Mediana"), format!("{median:.1} ms"), PerfTone::Normal));
                if fg_mult > 1 {
                    advanced.push(prow(
                        "Min / Max",
                        format!("{lo_fps}/{hi_fps} · FG {}/{} FPS", lo_fps * fg_mult, hi_fps * fg_mult),
                        PerfTone::Normal,
                    ));
                } else {
                    advanced.push(prow("Min / Max", format!("{lo_fps} / {hi_fps} FPS ({max_ms:.1} / {min_ms:.1} ms)"), PerfTone::Normal));
                }
                advanced.push(prow(tr("Frames > 50 ms", "Quadros > 50 ms"), hitches.to_string(), if hitches > 0 { PerfTone::Warn } else { PerfTone::Ok }));
                advanced.push(prow(tr("Held 30 / 60 FPS", "Meta 30 / 60 FPS"), format!("{:.0}% / {:.0}%", held(30.0), held(60.0)), PerfTone::Accent));
                if fg_mult > 1
                    && let Some(lag_ms) = fg_extra_input_lag_ms(median, fg_mult, self.fg_dispatch_ms)
                {
                    advanced.push(prow(
                        tr("FG Latency", "Latência FG"),
                        format!("+{lag_ms:.1} ms (disp {:.1})", self.fg_dispatch_ms),
                        fg_latency_tone(lag_ms),
                    ));
                }
            }
        }

        PerfView {
            compact: false,
            advanced,
            gpu_vendor: self.vendor,
            badge_text,
            fps_text,
            native_fps_text,
            frametime_text,
            fg_pill,
            render_line,
            graph_style: graph_style(),
            graph_top_ms: top_ms,
            graph,
            rows,
            vram_stack,
            pool_rows,
            footer_note: bench_footer_note(),
        }
    }
}

/// Live F9 Neon Sunset Glass overlay state (runs on the panels thread, zero cost on present).
#[derive(Default)]
pub(super) struct Overlay {
    counted_prev: Option<Counted>,
    submit_ms: Option<f32>,
    gpu_wait_ms: Option<f32>,
    copied_mb_per_frame: Option<f32>,
    before_mode: u8,
    before_picture: [u32; 2],
    before_pane: Option<Arc<Pane>>,
    _unused: VecDeque<f32>,
}

impl Overlay {
    pub(super) fn pane(&mut self, numbers: &Figures, how: u8, picture: [u32; 2], now: Instant) -> Option<Arc<Pane>> {
        if how == NOTHING || picture[0] == 0 || picture[1] == 0 {
            return None;
        }
        let minute = render::frames::last_minute_gameplay();
        let counted = render::figures::counted();
        if let Some(ms) = numbers.frame.filter(|&m| m > 0.1 && m < 2000.0) {
            LIVE_FPS.store((1000.0 / ms).to_bits(), Relaxed);
            LIVE_MS.store(ms.to_bits(), Relaxed);
        }
        if let Some(prev) = self.counted_prev.replace(counted) {
            let df = counted.frames.saturating_sub(prev.frames);
            if df > 0 {
                let submit_ns = counted.held[On::Lists as usize].saturating_sub(prev.held[On::Lists as usize]);
                let wait_ns = counted.held[On::Card as usize].saturating_sub(prev.held[On::Card as usize]);
                let copied_b = counted.copied_bytes.saturating_sub(prev.copied_bytes);
                self.submit_ms = Some((submit_ns as f64 / 1_000_000.0 / df as f64) as f32);
                self.gpu_wait_ms = Some((wait_ns as f64 / 1_000_000.0 / df as f64) as f32);
                self.copied_mb_per_frame = Some((copied_b as f64 / (1024.0 * 1024.0) / df as f64) as f32);
            }
        }

        let [w, h] = picture;
        let inset = ((h as f32 * 16.0 / 1080.0).round() as u32).clamp(8, 32);
        let left = perf_corner_left();

        if how == MINI_LARP {
            let native_fps = numbers.frame.filter(|&ms| ms > 0.001).map(|ms| 1000.0 / ms);
            let fg_fps = numbers.shown.map(f64::from);
            let one_pct = numbers.slow.filter(|_| minute.len() >= 100).map(|s| s[0]);
            let k = (h as f32 / 941.0) * settings::panel_scale();
            let pic = remono_ui::render_mini_larp(native_fps, fg_fps, numbers.frame, one_pct, k)?;
            let x = if left { inset } else { w.saturating_sub(pic.width + inset) };
            let y = inset;
            let pane = Arc::new(remono_ui::to_pane([x, y], pic));
            self.before_mode = how;
            self.before_picture = picture;
            self.before_pane = Some(pane.clone());
            return Some(pane);
        }

        let card = render::figures::memory();
        let vram_target = card.map(|[[_, budget], _]| render::files::target_for(budget));
        let ram_goal_mb = std::env::var("LARP_RAM_TARGET_MB")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&v| v > 0);
        let snap = Snapshot {
            numbers: numbers.clone(),
            minute,
            picture,
            model: crate::system::model(),
            made: render::figures::made(picture),
            counted,
            card,
            kept: render::figures::kept(),
            vram_target,
            stream_pool: crate::system::stream_stats(),
            private_ram: private_ram_bytes(),
            ram_goal_mb,
            busiest_thread: busiest_thread_pct(),
            vendor: render::figures::card_ids().and_then(|(v, _, _)| GpuVendor::from_pci_id(v)),
            gpu_sensors: sensors::gpu(),
            cpu_live: sensors::cpu_live(),
            sys_mem: sensors::system_memory(),
            cap_fps: render::frames::most().map(|c| c as f32),
            fg_each: render::generate::to_a_frame(),
            fg_dispatch_ms: render::generate::last_dispatch_ms(),
            gameplay_secs: render::frames::gameplay_secs(),
            gameplay_total_avg: render::frames::gameplay_total_avg(),
            submit_ms: self.submit_ms,
            gpu_wait_ms: self.gpu_wait_ms,
            copied_mb_per_frame: self.copied_mb_per_frame,
            config: settings::overlay_config_summary(),
        };
        let view = snap.perf_view(how, now);
        let panel_percent = (settings::panel_scale() * 100.0).round().clamp(75.0, 200.0) as u32;
        let pic = perf_ui::render(&view, w, h, panel_percent);
        let x = if left { inset } else { w.saturating_sub(pic.width + inset) };
        let y = (h / 8).max(inset);
        let pane = Arc::new(remono_ui::to_pane([x, y], pic));
        self.before_mode = how;
        self.before_picture = picture;
        self.before_pane = Some(pane.clone());
        Some(pane)
    }
}

#[cfg(test)]
mod tests;
