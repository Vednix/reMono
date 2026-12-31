//! The performance panel, below the balance on the right by default
//! ([`super::show_in_corner`]): the title's frame rate and frame time over
//! the last second (with the rate frame generation presents at, while it
//! runs, in brackets after the title's) and a graph of the last frames'
//! times, the same pair
//! for the slowest hundredth and thousandth of the last minute's frames and
//! for its longest frame, how busy the card is and what a frame copies, how
//! busy the processors are (this process and the whole PC), the
//! process's and the card's memory (the card's as use / the limit of the
//! kept textures / budget), what of the card's memory each of the layer's
//! pools holds (`crate::hostmem`), and the host pipelines made and being
//! made. Toggled with F9 (`larp_hle`'s
//! gameinput), shown from the start with `LARP_PERF_OVERLAY=1`. The
//! settings menu, in the middle, shows beside it.
//!
//! Hidden, a present reads one atomic here. Shown, each of the title's
//! frames at the host's present notes its time ([`frame`]), and four times a
//! second a worker makes and draws the panel from the recorded times, the
//! frame line's figures ([`second`]), and the system's memory queries.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

static BUILD_LABEL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// Set when FasterMP (`sixm_host.dll` / `sixm.dll`) is loaded so `F9` stays free
/// for FasterMP's console and reMono's HUD automatically moves to `Shift+F9`.
static FASTERMP_LOADED: AtomicBool = AtomicBool::new(false);

pub fn set_fastermp_loaded(on: bool) {
    FASTERMP_LOADED.store(on, Ordering::Relaxed);
}

#[inline]
pub fn fastermp_loaded() -> bool {
    FASTERMP_LOADED.load(Ordering::Relaxed)
}

/// Live snapshot of active graphics & engine settings published by `larp-hle::settings`
/// (at boot, after the title's first settings apply, and on every F10 change) so the
/// F9 Advanced overlay displays the full active profile (including PS5 Pro) and every
/// Home-screen graphics setting with zero per-frame overhead.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverlayConfigSummary {
    pub ps5_pro: bool,
    pub upscaler_mode: String,
    pub rr_on: bool,
    pub rt_light: bool,
    pub nr_on: bool,
    pub nr_scale: String,
    pub fg_generator: String,
    pub texture_detail: String,
    pub draw_scale: String,
    pub traffic_density: String,
    pub crowd_density: String,
    pub reflection_quality: String,
    pub mirror_quality: String,
    pub gi_quality: String,
    pub sun_shadow_quality: String,
    pub local_shadow_quality: String,
    pub rt_shadow_quality: String,
}

static CONFIG_SUMMARY: std::sync::RwLock<Option<OverlayConfigSummary>> = std::sync::RwLock::new(None);

fn bench_note() -> Option<String> {
    static NOTE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NOTE.get_or_init(|| {
        std::env::var("LARP_REMONO_BENCH_NOTE")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    })
    .clone()
}

/// Publishes the latest active graphics configuration for the F9 Advanced panel.
pub fn set_config_summary(summary: OverlayConfigSummary) {
    if let Ok(mut guard) = CONFIG_SUMMARY.write() {
        *guard = Some(summary);
    }
}

fn config_summary() -> OverlayConfigSummary {
    CONFIG_SUMMARY
        .read()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default()
}

/// The executable supplies its build ID before the title starts. The GPU
/// crate may be reused across builds with different release numbers.
pub fn set_build_id(id: &'static str) {
    BUILD_LABEL.get_or_init(|| build_label(crate::console::current(), id));
}

fn build_label(console: crate::console::Console, id: &str) -> String {
    let model = match console {
        crate::console::Console::SeriesX => 'X',
        crate::console::Console::SeriesS => 'S',
    };
    let id = id.strip_prefix("reMono-").unwrap_or(id);
    let id = id.strip_prefix('v').unwrap_or(id);
    let version = id.split('-').next().unwrap_or_default();
    let mut parts = version.split('.');
    let numeric = (0..3).all(|_| {
        parts.next().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    let version = if numeric && parts.next().is_none() && version.len() <= 21 { version } else { "dev" };
    let suffix = id.strip_prefix(version).unwrap_or_default();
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
        Some(t) => format!("reMono-{model} {version}{t}"),
        None => format!("reMono-{model} {version}"),
    }
}

#[test]
fn panel_identity_uses_console_and_release_not_arch_or_nonce() {
    use crate::console::Console::{SeriesS, SeriesX};
    assert_eq!(build_label(SeriesX, "reMono-1.0.42-x86-64-v3"), "reMono-X 1.0.42");
    assert_eq!(build_label(SeriesS, "reMono-v1.2.123-znver3"), "reMono-S 1.2.123");
    assert_eq!(build_label(SeriesS, "abcdef123456-20261213000000"), "reMono-S dev");
    assert_eq!(build_label(SeriesX, "1.1.0-pre.8"), "reMono-X 1.1.0-pre.8");
    assert_eq!(build_label(SeriesS, "reMono-1.2.2-beta.1"), "reMono-S 1.2.2-beta.1");
    assert_eq!(build_label(SeriesX, "reMono-1.2.3-dev"), "reMono-X 1.2.3-dev");
    assert_eq!(build_label(SeriesS, "reMono-1.2.3-preview.2"), "reMono-S 1.2.3-preview.2");
    assert_eq!(build_label(SeriesX, "reMono-1.2.2-beta.2-dev"), "reMono-X 1.2.2-beta.2-dev");
}

pub(crate) fn in_gameplay() -> bool {
    sampler::in_gameplay()
}

/// The panel's size: off, Mini LARP (clean FPS/ms strip), Mini reMono
/// (FPS/ms + 1% low + CPU/GPU), Summary, Full with memory pools, or Advanced
/// (Full plus the processor, the card's sensors and the PC's memory).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Off = 0,
    MiniLarp = 1,
    MiniStrip = 2,
    Summary = 3,
    Full = 4,
    Advanced = 5,
}

/// How many panels F9 cycles through, Off included.
const PANELS: u32 = 6;

impl Size {
    pub fn of(n: u32) -> Size {
        match n % PANELS {
            1 => Size::MiniLarp,
            2 => Size::MiniStrip,
            3 => Size::Summary,
            4 => Size::Full,
            5 => Size::Advanced,
            _ => Size::Off,
        }
    }
}

/// Host GPU PCI vendor ID (`0` until detected), used to show the vendor badge on F9.
static GPU_VENDOR_ID: AtomicU32 = AtomicU32::new(0);

pub(crate) fn set_gpu_vendor(vendor_id: u32) {
    GPU_VENDOR_ID.store(vendor_id, Ordering::Release);
}

fn gpu_vendor() -> Option<super::perf_ui::GpuVendor> {
    super::perf_ui::GpuVendor::from_pci_id(GPU_VENDOR_ID.load(Ordering::Acquire))
}

/// Presses of F9 so far (`Size::of(TOGGLES)` cycles through the five panels);
/// [`UNREAD`] until the environment was read.
static TOGGLES: AtomicU32 = AtomicU32::new(UNREAD);
const UNREAD: u32 = u32::MAX;

/// [`TOGGLES`], read from the environment the first time.
fn toggles() -> u32 {
    let t = TOGGLES.load(Ordering::Acquire);
    if t != UNREAD {
        return t;
    }
    let start = match std::env::var("LARP_PERF_OVERLAY").unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" => Size::Off,
        "larp" | "mini-larp" | "compact" => Size::MiniLarp,
        "mini" | "small" | "simple" | "remono" | "mini-remono" => Size::MiniStrip,
        "summary" => Size::Summary,
        "advanced" => Size::Advanced,
        _ => Size::Full,
    };
    let _ = TOGGLES.compare_exchange(UNREAD, start as u32, Ordering::AcqRel, Ordering::Acquire);
    TOGGLES.load(Ordering::Acquire)
}

/// Frametime graph style for F9 HUD: `0` = Equalizer (Option B default), `1` = Sparkline (Option A), `u32::MAX` = unread.
static GRAPH_STYLE: AtomicU32 = AtomicU32::new(UNREAD);

pub fn graph_style() -> super::perf_ui::GraphStyle {
    let raw = GRAPH_STYLE.load(Ordering::Acquire);
    let val = if raw != UNREAD {
        raw
    } else {
        let initial = match std::env::var("LARP_PERF_GRAPH_STYLE")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "sparkline" | "line" | "a" => 1u32,
            _ => 0u32,
        };
        let _ = GRAPH_STYLE.compare_exchange(UNREAD, initial, Ordering::AcqRel, Ordering::Acquire);
        GRAPH_STYLE.load(Ordering::Acquire)
    };
    if val == 1 {
        super::perf_ui::GraphStyle::Sparkline
    } else {
        super::perf_ui::GraphStyle::Equalizer
    }
}

/// Switches F9 frametime graph style live (called from F10 Controls & HUD).
pub fn set_graph_style(style: super::perf_ui::GraphStyle) {
    let v = match style {
        super::perf_ui::GraphStyle::Equalizer => 0u32,
        super::perf_ui::GraphStyle::Sparkline => 1u32,
    };
    GRAPH_STYLE.store(v, Ordering::Release);
    let mut held = sampler::lock();
    if let Some(s) = held.as_mut() {
        let cur = toggles();
        s.switch_session(cur);
    }
}

/// Current active F9 Perf HUD size mode.
pub fn current_mode() -> Size {
    Size::of(toggles())
}

/// Switches F9 Perf HUD mode live to `target` (called from F10 Controls & HUD).
pub fn set_mode(target: Size) {
    toggles();
    let mut held = sampler::lock();
    let cur = TOGGLES.load(Ordering::Acquire);
    let cur_mod = cur % PANELS;
    let want = target as u32;
    if cur_mod == want {
        return;
    }
    let delta = (want + PANELS - cur_mod) % PANELS;
    let next = TOGGLES.fetch_add(delta, Ordering::AcqRel).wrapping_add(delta);
    match target {
        Size::Off => {
            *held = None;
            sampler::clear();
            super::hide_corner();
        }
        _ => {
            if let Some(s) = held.as_mut() {
                s.switch_session(next);
            }
        }
    }
}

/// Latest rolling native FPS and frametime (ms) packed as f32 bits (`0` until measured),
/// used by F10's live header telemetry strip.
static LIVE_FPS: AtomicU32 = AtomicU32::new(0);
static LIVE_MS: AtomicU32 = AtomicU32::new(0);

pub fn live_fps_ms() -> Option<(f32, f32)> {
    let fps = f32::from_bits(LIVE_FPS.load(Ordering::Relaxed));
    let ms = f32::from_bits(LIVE_MS.load(Ordering::Relaxed));
    (fps.is_finite() && fps > 0.5 && ms.is_finite() && ms > 0.1).then_some((fps, ms))
}

/// Cycles the performance overlay: Off -> MiniLarp -> MiniStrip -> Summary -> Full -> Advanced -> Off.
pub fn toggle() {
    toggles();
    // Under the sampler's lock, so that a panel being made as it is hidden
    // is not shown after.
    let mut held = sampler::lock();
    let next = TOGGLES.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    match Size::of(next) {
        Size::Off => {
            *held = None;
            sampler::clear();
            super::hide_corner();
        }
        Size::MiniLarp | Size::MiniStrip | Size::Summary | Size::Full | Size::Advanced => {
            // Preserve collected frame history when cycling between visible modes
            // and force an immediate redraw on the next frame.
            if let Some(s) = held.as_mut() {
                s.switch_session(next);
            }
        }
    }
}

/// Swap chain presents so far, on either path (the title's frames, and
/// frame generation's own with them).
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// A swap chain present was made.
pub(crate) fn presented() {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
}

/// Frames shown by a present beyond the one it was given: those Streamline's
/// frame generation adds to it.
pub(crate) fn presented_more(n: u64) {
    PRESENTS.fetch_add(n, Ordering::Relaxed);
}

/// The frame line's figures of its last second, as f32 bits (NaN before
/// the first): the card's busy share in percent, and the megabytes of title
/// memory a frame copied.
static BUSY: AtomicU32 = AtomicU32::new(u32::MAX);
static COPIED: AtomicU32 = AtomicU32::new(u32::MAX);
static SUBMIT_MS: AtomicU32 = AtomicU32::new(u32::MAX);
static GPU_WAIT_MS: AtomicU32 = AtomicU32::new(u32::MAX);

/// The frame line's figures of the second just counted (`host`'s meter).
pub(crate) fn second(busy_percent: f64, copied_mb: f64, submit_ms: f64, gpu_wait_ms: f64) {
    SUBMIT_MS.store((submit_ms as f32).to_bits(), Ordering::Relaxed);
    GPU_WAIT_MS.store((gpu_wait_ms as f32).to_bits(), Ordering::Relaxed);
    BUSY.store((busy_percent as f32).to_bits(), Ordering::Relaxed);
    COPIED.store((copied_mb as f32).to_bits(), Ordering::Relaxed);
}

/// CPU use over the last second or more: this process's and the whole PC's,
/// in percent of all the PC's logical processors, and the busiest thread of
/// this process, in percent of one processor (near 100% that thread is what
/// holds the frame rate back). `None` until two readings a second apart.
fn cpu_percent() -> Option<(f32, f32, f32)> {
    use std::sync::Mutex;
    use std::time::Instant;

    /// One reading: when, this process's kernel + user time, and the PC's
    /// idle and kernel + user time (all in 100 ns units).
    #[derive(Clone, Copy)]
    struct Reading {
        at: Instant,
        process: u64,
        idle: u64,
        total: u64,
    }
    /// The last reading, the figures of the last full second, and each
    /// thread's kernel + user time at the last reading.
    // TID, CPU ticks, kernel ticks, switches, creation time, dynamic/base
    // priorities, state and wait reason from SYSTEM_THREAD_INFORMATION.
    type ThreadRow = (u32, u64, u64, u32, u64, i32, i32, u32, u32);
    static LAST: Mutex<(Option<Reading>, Option<(f32, f32, f32)>, Vec<ThreadRow>)> = Mutex::new((None, None, Vec::new()));

    /// Each thread of this process: its id and kernel + user time (100 ns units).
    /// Uses `NtQuerySystemInformation(SystemProcessInformation)` directly instead
    /// of `CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD)` so it avoids mapping and
    /// unmapping a kernel section (`ZwUnmapViewOfSection`) and ~100 OpenThread
    /// syscalls every second while the F9 overlay is open.
    #[cfg(all(windows, target_arch = "x86_64"))]
    fn threads() -> Vec<ThreadRow> {
        use std::ffi::c_void;
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;

        #[link(name = "ntdll", kind = "raw-dylib")]
        unsafe extern "system" {
            fn NtQuerySystemInformation(
                class: u32,
                info: *mut c_void,
                len: u32,
                ret_len: *mut u32,
            ) -> i32;
        }

        const SYSTEM_PROCESS_INFORMATION: u32 = 5;
        const STATUS_INFO_LENGTH_MISMATCH: i32 = -1073741820; // 0xC0000004
        static BUF: Mutex<Vec<u8>> = Mutex::new(Vec::new());
        let mut buf = BUF.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if buf.len() < 256 * 1024 {
            buf.resize(256 * 1024, 0);
        }
        let mut ret_len = 0u32;
        let mut ok = false;
        for _ in 0..4 {
            // SAFETY: querying SystemProcessInformation into a reusable buffer.
            let st = unsafe {
                NtQuerySystemInformation(
                    SYSTEM_PROCESS_INFORMATION,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut ret_len,
                )
            };
            if st >= 0 {
                ok = true;
                break;
            }
            if st == STATUS_INFO_LENGTH_MISMATCH {
                let next_len = (ret_len as usize).max(buf.len() * 2).min(32 * 1024 * 1024);
                buf.resize(next_len, 0);
            } else {
                break;
            }
        }
        let mut out = Vec::new();
        if !ok {
            return out;
        }
        // SAFETY: plain process ID query.
        let me = unsafe { GetCurrentProcessId() } as usize;
        let mut off = 0usize;
        let buf = &buf[..(ret_len as usize).min(buf.len())];
        while off + 0x100 <= buf.len() {
            let next_off = u32::from_ne_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
            let num_threads = u32::from_ne_bytes(buf[off + 4..off + 8].try_into().unwrap()) as usize;
            // SYSTEM_PROCESS_INFORMATION x64: UniqueProcessId at 0x50.
            let pid = usize::from_ne_bytes(buf[off + 0x50..off + 0x58].try_into().unwrap());
            if pid == me {
                let available = if next_off == 0 { buf.len() - off } else { next_off.min(buf.len() - off) };
                if num_threads > available.saturating_sub(0x100) / 0x50 {
                    break;
                }
                out.reserve(num_threads);
                let threads_base = off + 0x100;
                for i in 0..num_threads {
                    let t_off = threads_base + i * 0x50;
                    if t_off + 0x50 > buf.len() {
                        break;
                    }
                    let kernel = i64::from_ne_bytes(buf[t_off..t_off + 8].try_into().unwrap()).max(0) as u64;
                    let user = i64::from_ne_bytes(buf[t_off + 8..t_off + 16].try_into().unwrap()).max(0) as u64;
                    let tid = usize::from_ne_bytes(buf[t_off + 0x30..t_off + 0x38].try_into().unwrap()) as u32;
                    let switches = u32::from_ne_bytes(buf[t_off + 0x40..t_off + 0x44].try_into().unwrap());
                    if tid != 0 {
                        let row = &buf[t_off..t_off + 0x50];
                        let created = u64::from_ne_bytes(row[16..24].try_into().unwrap());
                        let priority = i32::from_ne_bytes(row[56..60].try_into().unwrap());
                        let base = i32::from_ne_bytes(row[60..64].try_into().unwrap());
                        let state = u32::from_ne_bytes(row[68..72].try_into().unwrap());
                        let reason = u32::from_ne_bytes(row[72..76].try_into().unwrap());
                        out.push((tid, kernel.saturating_add(user), kernel, switches, created, priority, base, state, reason));
                    }
                }
                break;
            }
            if next_off < 0x100 {
                break;
            }
            off = off.saturating_add(next_off);
        }
        out
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    fn threads() -> Vec<ThreadRow> {
        Vec::new()
    }

    #[cfg(windows)]
    fn read() -> Option<Reading> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
        let ticks = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let (mut idle, mut sys_kernel, mut sys_user) = (zero, zero, zero);
        // SAFETY: plain queries filling the FILETIMEs given.
        let ok = unsafe {
            GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) != 0
                && GetSystemTimes(&mut idle, &mut sys_kernel, &mut sys_user) != 0
        };
        // The PC's kernel time includes its idle time.
        ok.then(|| Reading {
            at: Instant::now(),
            process: ticks(kernel) + ticks(user),
            idle: ticks(idle),
            total: ticks(sys_kernel) + ticks(sys_user),
        })
    }
    #[cfg(not(windows))]
    fn read() -> Option<Reading> {
        None
    }

    let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = read()?;
    match last.0 {
        Some(before) if now.at.duration_since(before.at).as_secs_f32() >= 1.0 => {
            let total = now.total.saturating_sub(before.total);
            let wall = now.at.duration_since(before.at).as_secs_f64() * 1e7;
            let mut threads = threads();
            threads.sort_unstable_by_key(|p| p.0);
            if total > 0 {
                let busy = total.saturating_sub(now.idle.saturating_sub(before.idle));
                let process = now.process.saturating_sub(before.process);
                let pct = |part: u64| (part as f64 * 100.0 / total as f64).clamp(0.0, 100.0) as f32;
                let mut ranked = Vec::new();
                let mut detail = Vec::new();
                let mut rows = Vec::new();
                let (mut kernel_all, mut switches_all) = (0u64, 0u64);
                let profile = thread_profile();
                if path_profile() {
                    crate::ripsample::identify(threads.iter().map(|r| (r.0, r.4)));
                }
                let counters = profile || job_profile();
                let busiest = threads
                    .iter()
                    .filter_map(|&(id, t, k, s, created, priority, base, state, reason)| {
                        let i = last.2.binary_search_by_key(&id, |p| p.0).ok()?;
                        if created != last.2[i].4 {
                            return None;
                        }
                        let delta = t.checked_sub(last.2[i].1)?;
                        if counters {
                            let kernel = k.saturating_sub(last.2[i].2);
                            let switches = s.wrapping_sub(last.2[i].3);
                            kernel_all += kernel;
                            switches_all += u64::from(switches);
                            // A wait reason is meaningful only for a waiting thread.
                            let wait = (state == 5).then_some(reason);
                            if profile || delta != 0 || switches != 0 {
                                rows.push((id, delta.saturating_sub(kernel), kernel, switches, priority, base, state, wait));
                            }
                            if profile && delta > 0 {
                                let permille = (delta as f64 * 1000.0 / wall).round() as u32;
                                ranked.push((permille, id));
                                detail.push((permille, (kernel as f64 * 1000.0 / wall).round() as u32,
                                    (f64::from(switches) * 1e7 / wall).round() as u32, id));
                            }
                        }
                        Some(delta)
                    })
                    .max()
                    .unwrap_or(0);
                if !rows.is_empty() {
                    tracing::info!(wall_100ns = wall as u64, process_100ns = process,
                        tid_user100ns_kernel100ns_switches_priority_base_state_wait = ?rows, "cpu thread counters");
                }
                if !ranked.is_empty() {
                    ranked.sort_unstable_by(|a, b| b.cmp(a));
                    crate::ripsample::busy(ranked.iter().map(|r| r.1));
                    ranked.truncate(32);
                    tracing::info!(process_pct = pct(process), system_pct = pct(busy), core_permille_tid = ?ranked, "cpu interval");
                    detail.sort_unstable_by(|a, b| b.cmp(a));
                    detail.truncate(24);
                    let kernel_share = (kernel_all as f64 * 100.0 / process.max(1) as f64) as f32;
                    let switches_per_s = (switches_all as f64 * 1e7 / wall).round() as u64;
                    tracing::info!(kernel_share_pct = kernel_share, switches_per_s,
                        core_kernel_switches_tid = ?detail, "cpu kernel and switches");
                    crate::framewaits::waits(wall / 1e7);
                    let (made, waiting) = crate::pipeline::made_since_last();
                    tracing::info!(made, waiting, "pipelines made in the interval");
                }
                let one_core = (busiest as f64 * 100.0 / wall).clamp(0.0, 100.0) as f32;
                last.1 = Some((pct(process), pct(busy), one_core));
            }
            last.0 = Some(now);
            last.2 = threads;
        }
        Some(_) => {}
        None => {
            last.0 = Some(now);
            last.2 = threads();
            last.2.sort_unstable_by_key(|p| p.0);
        }
    }
    last.1
}

pub fn thread_profile() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("LARP_CPU_PROFILE").as_deref() == Ok("1"))
}

/// Reuse F9's once-a-second OS counters without suspending workers for
/// stack samples or enabling the full hot-path CPU profiler.
pub fn job_profile() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| path_profile() || std::env::var("LARP_JOB_TIMING").as_deref() == Ok("1"))
}

/// Deep capture is separate from normal timing: stack sampling perturbs execution.
pub fn path_profile() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("LARP_PATH_PROFILE").as_deref() == Ok("1"))
}

pub(crate) fn start_profile() {
    if thread_profile() || path_profile() {
        static START: std::sync::Once = std::sync::Once::new();
        START.call_once(|| {
            crate::ripsample::start();
            if !thread_profile() { return; }
            if let Err(e) = std::thread::Builder::new().name("larp-cpu-profile".into()).spawn(|| loop {
                let _ = cpu_percent();
                std::thread::sleep(std::time::Duration::from_millis(1050));
            }) {
                tracing::warn!(error = %e, "could not start CPU sampler");
            }
        });
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn busiest_thread_detects_cpu_work() {
    let _ = cpu_percent();
    let start = std::time::Instant::now();
    while start.elapsed().as_millis() < 1100 {
        std::hint::spin_loop();
    }
    assert!(cpu_percent().unwrap().2 > 0.0);
}

pub(crate) use sampler::{frame, note_world_draws};
pub(super) use sampler::{drawn, off_present};

/// Frame times (ms) for the 1% low, 0.1% low, and longest frame. Uses
/// `select_nth_unstable_by` for the mean duration of the slowest fraction.
pub(super) fn frame_lows(times: impl ExactSizeIterator<Item = f32>) -> Option<[f32; 3]> {
    let count = times.len();
    if count < 100 {
        return None;
    }
    let mut samples: Vec<_> = times.collect();
    let one = count.div_ceil(100);
    let tenth = count.div_ceil(1000);
    let descending = |a: &f32, b: &f32| b.total_cmp(a);
    samples.select_nth_unstable_by(one - 1, descending);
    let tail = &mut samples[..one];
    tail.sort_unstable_by(descending);
    Some([
        tail.iter().sum::<f32>() / one as f32,
        tail[..tenth].iter().sum::<f32>() / tenth as f32,
        tail[0],
    ])
}

/// Sustained 1-second sliding-window minimum and maximum frame rate (FPS)
/// over the rolling 60 s frame-time history. Using ~1 s windows prevents
/// single-frame present-jitter pairs (e.g. a delayed frame followed by a 4 ms
/// catch-up present) from reporting bogus 200+ FPS maxima or duplicating
/// `Longest Frame` as the minimum.
pub(super) fn window_min_max_fps(minute: &std::collections::VecDeque<f32>) -> Option<(f32, f32)> {
    const WINDOW_MS: f64 = 1000.0;
    const MIN_FULL_WINDOW_MS: f64 = 950.0;
    if minute.is_empty() {
        return None;
    }
    let mut left = 0usize;
    let mut win_ms = 0.0f64;
    let mut win_frames = 0usize;
    let mut lo = f64::INFINITY;
    let mut hi = 0.0f64;
    let mut total_ms = 0.0f64;
    let mut total_frames = 0usize;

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

#[cfg(test)]
#[test]
fn perf_size_cycles_through_all_five_hud_modes() {
    assert_eq!(Size::of(0), Size::Off);
    assert_eq!(Size::of(1), Size::MiniLarp);
    assert_eq!(Size::of(2), Size::MiniStrip);
    assert_eq!(Size::of(3), Size::Summary);
    assert_eq!(Size::of(4), Size::Full);
    assert_eq!(Size::of(5), Size::Advanced);
    assert_eq!(Size::of(6), Size::Off);
    assert_eq!(Size::of(7), Size::MiniLarp);
}

#[cfg(test)]
#[test]
fn frame_lows_match_the_sorted_tail_across_cutoffs_and_ties() {
    for n in [0usize, 99, 100, 101, 200, 999, 1000, 1001, 3600] {
        let mut times: Vec<_> = (0..n).map(|i| (i * 37 % 53 + 5) as f32).collect();
        let got = frame_lows(times.iter().copied());
        if n < 100 {
            assert_eq!(got, None);
            continue;
        }
        times.sort_by(|a, b| b.total_cmp(a));
        let mean = |k: usize| times[..k].iter().sum::<f32>() / k as f32;
        assert_eq!(got, Some([mean(n.div_ceil(100)), mean(n.div_ceil(1000)), times[0]]));
    }
}

#[cfg(test)]
#[test]
fn window_min_max_fps_ignores_single_frame_present_jitter_spikes() {
    use std::collections::VecDeque;
    // Simulate a 60 FPS capped stream with a single delayed frame (29 ms)
    // followed by a 4.3 ms catch-up present (previously reported ~233 FPS max!).
    let mut minute = VecDeque::new();
    for _ in 0..60 {
        minute.push_back(16.666);
    }
    minute.push_back(29.0);
    minute.push_back(4.333);
    for _ in 0..60 {
        minute.push_back(16.666);
    }
    let (lo, hi) = window_min_max_fps(&minute).expect("full 1s windows present");
    assert!(hi <= 61.0, "present catch-up jitter must not inflate max FPS: got {hi}");
    assert!(lo >= 58.0, "single paired jitter must not tank 1s min FPS: got {lo}");

    // Add 2 seconds of 25 FPS (40 ms/frame) to verify real drops are tracked accurately.
    for _ in 0..50 {
        minute.push_back(40.0);
    }
    let (lo2, hi2) = window_min_max_fps(&minute).unwrap();
    assert!((lo2 - 25.0).abs() < 0.6, "expected ~25 FPS sustained min, got {lo2}");
    assert!((hi2 - 60.0).abs() < 1.0, "expected ~60 FPS sustained max, got {hi2}");
}

mod sampler {
    use std::collections::VecDeque;
    use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
    use std::time::{Duration, Instant};

    use super::super::{
        Band, CornerOutput, OverlayItem, Panel, Place as OverlayPlace, Prepared, Row, Span, Tone, limiter, mark_shown,
        perf_ui::{PerfRow, PerfTone, PerfView, StackedBar},
        prepare_corner_item,
    };
    use crate::hostmem::{Place, Pool};
    use super::{BUSY, COPIED, Ordering, PRESENTS, Size, TOGGLES, toggles};

    /// The panel's width in characters. The graph has a bar for each three
    /// pixels of it before scaling ([`GRAPH`] frames).
    const COLUMNS: u16 = 30;
    const GRAPH: usize = COLUMNS as usize * 4;
    /// How often the panel is made anew.
    const REFRESH: Duration = Duration::from_millis(250);
    /// The frames the rate and the time are of: the last second's.
    const RATE_OVER_MS: f32 = 1000.0;
    /// The frames the lows and the longest frame are of: the last minute's.
    const LOWS_OVER_MS: f64 = 60_000.0;
    /// The samples of the presents' count the presented rate is over (the
    /// last second's, at [`REFRESH`]).
    const PRESENT_SAMPLES: usize = 5;

    /// What the panel is made from, kept while it shows.
    pub(super) struct Sampler {
        /// The [`TOGGLES`] it was started at: shown again, it starts anew.
        toggles: u32,
        last: Instant,
        /// The last frames' times, milliseconds, oldest first.
        times: VecDeque<f32>,
        /// The times of the last [`LOWS_OVER_MS`] of frames, oldest first,
        /// and their sum.
        minute: VecDeque<f32>,
        minute_ms: f64,
        // One counter at each interval boundary, including the initial one.
        output_counts: VecDeque<u64>,
        camera_seen: bool,
        refreshed: Option<Instant>,
        /// The presents' count at the last refreshes, oldest first.
        presents: VecDeque<(Instant, u64)>,
        /// Last observed foreground focus transition epoch (`host::focus_epoch()`).
        focus_epoch: u64,
        /// Remaining post-Alt-Tab recovery frames to exclude from rolling low-FPS metrics.
        focus_settle: u8,
    }

    fn framewarp_rows(fw: crate::framewarp::OverlayStats) -> Vec<(&'static str, String, Tone)> {
        let mut out = Vec::with_capacity(2);
        if fw.missing_dll {
            out.push(("frame warp", "no latewarp DLL".into(), Tone::Fixed));
            return out;
        }
        if !fw.trusted {
            out.push(("frame warp", "calibrating".into(), Tone::Dim));
            return out;
        }
        if fw.backend == 0 && fw.warped_frames == 0 {
            out.push(("frame warp", "Reflex 2 ready".into(), Tone::Dim));
            return out;
        }
        out.push(("frame warp", "Reflex 2".into(), Tone::Rgb(super::super::ok_rgb())));
        out.push(("input age", format!("{:.1} ms", fw.age_ms), Tone::Value));
        let gpu_ms = fw.gpu_us as f64 / 1000.0;
        out.push(("warp gpu", format!("{gpu_ms:.2} ms  {:.1} deg", fw.warp_deg), Tone::Value));
        out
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

#[cfg(test)]
#[test]
fn fg_extra_input_lag_scales_with_multiplier_and_frametime() {
    assert_eq!(fg_extra_input_lag_ms(33.3, 1, 1.2), None);
    let lag2 = fg_extra_input_lag_ms(33.3, 2, 1.2).unwrap();
    assert!((lag2 - (16.65 + 1.2)).abs() < 0.05, "got {lag2}");
    let lag4 = fg_extra_input_lag_ms(33.3, 4, 1.2).unwrap();
    assert!((lag4 - (24.975 + 1.2)).abs() < 0.05, "got {lag4}");
    let lag6 = fg_extra_input_lag_ms(20.0, 6, 1.2).unwrap();
    assert!((lag6 - (16.666 + 1.2)).abs() < 0.05, "got {lag6}");
}

    impl Sampler {
        fn new(toggles: u32, now: Instant) -> Self {
            Self {
                toggles,
                last: now,
                times: VecDeque::with_capacity(GRAPH + 1),
                minute: VecDeque::new(),
                minute_ms: 0.0,
                output_counts: VecDeque::new(),
                camera_seen: false,
                refreshed: None,
                presents: VecDeque::with_capacity(PRESENT_SAMPLES + 1),
                focus_epoch: crate::host::focus_epoch(),
                focus_settle: 0,
            }
        }

        pub(super) fn switch_session(&mut self, toggles: u32) {
            self.toggles = toggles;
            // Force refresh on the very next present without discarding samples.
            self.refreshed = Some(self.last.checked_sub(REFRESH * 2).unwrap_or(self.last));
        }

        /// Copies into previously used buffers when the worker has returned them.
        fn copy_from(&mut self, from: &Self) {
            self.toggles = from.toggles;
            self.last = from.last;
            self.minute_ms = from.minute_ms;
            self.output_counts.clone_from(&from.output_counts);
            self.camera_seen = from.camera_seen;
            self.refreshed = from.refreshed;
            self.times.clone_from(&from.times);
            self.minute.clone_from(&from.minute);
            self.presents.clone_from(&from.presents);
            self.focus_epoch = from.focus_epoch;
            self.focus_settle = from.focus_settle;
        }
    }

    static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);

    pub(super) fn lock() -> MutexGuard<'static, Option<Sampler>> {
        SAMPLER.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The latest work and last prepared upload for the current show of F9.
    /// Rasterization, memory queries, and D3D12 allocation all run outside
    /// this lock.
    #[derive(Default)]
    struct Work {
        session: u32,
        output: Option<CornerOutput>,
        pending: Option<Sampler>,
        spare: Option<Sampler>,
        drawn: Option<Prepared>,
        changed: bool,
    }

    static WORK: Mutex<Work> = Mutex::new(Work {
        session: 0,
        output: None,
        pending: None,
        spare: None,
        drawn: None,
        changed: false,
    });
    static WAKE: Condvar = Condvar::new();
    static WORKER: OnceLock<bool> = OnceLock::new();
    static RAM_TARGET: OnceLock<Option<u64>> = OnceLock::new();

    pub(in crate::overlay) fn off_present() -> bool {
        WORKER.get().copied().unwrap_or(false)
    }

    fn start_worker() -> bool {
        *WORKER.get_or_init(|| {
            match std::thread::Builder::new().name("larp-perf-overlay".into()).spawn(draw_panels) {
                Ok(_) => true,
                Err(error) => {
                    tracing::warn!(%error, "performance overlay: falling back to drawing on present");
                    false
                }
            }
        })
    }

    pub(in crate::overlay) fn drawn(output: CornerOutput) -> Option<Prepared> {
        let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
        if Size::of(work.session) == Size::Off {
            return None;
        }
        if work.output == Some(output) {
            return work.drawn.clone();
        }
        work.output = Some(output);
        let previous = work.drawn.take();
        work.changed = true;
        WAKE.notify_one();
        drop(work);
        drop(previous);
        None
    }

    pub(super) fn clear() {
        let previous = {
            let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *work)
        };
        drop(previous);
    }

    fn stage(sampler: &Sampler) {
        let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
        let new_session = work.session != sampler.toggles;
        work.session = sampler.toggles;
        let mut figures = work.pending.take().or_else(|| work.spare.take())
            .unwrap_or_else(|| Sampler::new(sampler.toggles, sampler.last));
        figures.copy_from(sampler);
        work.pending = Some(figures);
        work.changed = true;
        WAKE.notify_one();
        drop(work);
        if new_session {
            mark_shown(OverlayPlace::Corner);
        }
    }

    fn draw_panels() {
        let mut panel = None;
        loop {
            let (session, output, figures) = {
                let work = WORK.lock().unwrap_or_else(|e| e.into_inner());
                let mut work = WAKE.wait_while(work, |work| !work.changed).unwrap_or_else(|e| e.into_inner());
                work.changed = false;
                (work.session, work.output, work.pending.take())
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(figures) = &figures {
                    panel = Some((session, figures.overlay_item()));
                }
                let (made_for, item) = panel.as_ref()?;
                if *made_for != session {
                    return None;
                }
                prepare_corner_item(item, output?)
            }));
            let ready = result.unwrap_or_else(|_| {
                tracing::warn!("performance overlay: drawing panicked");
                None
            });
            let previous = {
                let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(figures) = figures
                    && work.spare.is_none()
                {
                    work.spare = Some(figures);
                }
                match ready {
                    Some(ready) if work.session == session && work.output == output => work.drawn.replace(ready),
                    other => other,
                }
            };
            drop(previous);
        }
    }

    /// A processor's name without the words that only take room: the vendor,
    /// "(R)" and "(TM)", "CPU", "Processor", the clock after "@" and the
    /// "8-Core" count.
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

    /// A card's name without its vendor and family prefix: `RTX 5070 Ti`.
    fn short_gpu_name(name: &str) -> String {
        let name = name.replace("(R)", "").replace("(TM)", "");
        name.split_whitespace()
            .filter(|w| !matches!(w.to_ascii_lowercase().as_str(), "nvidia" | "geforce" | "amd" | "intel"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The "Advanced" panel's own rows: processor, live clocks/temps, card sensors,
    /// PCIe link, power plan and PC memory. Each is left out when its source is absent.
    fn advanced_rows(
        rows: &mut Vec<PerfRow>,
        use_gb: bool,
        gpu_busy: Option<f32>,
        cpu_pct: Option<(f32, f32, f32)>,
        memory: Option<[[u64; 4]; 2]>,
        fg: Option<&str>,
    ) {
        use super::super::sensors;
        let pt = limiter::portuguese();
        let tr = |en: &'static str, br: &'static str| if pt { br } else { en };
        let row = |label: &str, value: String, tone: PerfTone| PerfRow {
            label: label.to_owned(),
            value,
            label_tone: PerfTone::Muted,
            value_tone: tone,
            bar: None,
            bar_mark: None,
            bar_gradient: false,
            dot: None,
            note: None,
        };
        rows.push(row("HARDWARE", String::new(), PerfTone::Accent));
        if let Some(cpu) = sensors::cpu() {
            rows.push(row(
                "CPU",
                format!("{}  {}C/{}T", short_cpu_name(&cpu.name), cpu.cores, cpu.threads),
                PerfTone::Muted,
            ));
        }
        if off_present() {
            let cl = sensors::cpu_live();
            let cpu_throttling = cl.is_clock_throttling(cpu_pct.map(|v| v.0), cpu_pct.map(|v| v.1));
            if let Some(eff) = cl.effective_mhz {
                let value = match cl.base_mhz {
                    Some(base) if cpu_throttling => format!("{eff} MHz (base {base})"),
                    _ => format!("{eff} MHz"),
                };
                rows.push(row(
                    "CPU Clock",
                    value,
                    if cpu_throttling { PerfTone::Alert } else { PerfTone::Accent },
                ));
            }
            if let Some(temp) = cl.temp_c {
                let tone = if temp >= 90 {
                    PerfTone::Alert
                } else if temp >= 82 {
                    PerfTone::Warn
                } else {
                    PerfTone::Accent
                };
                rows.push(row("CPU Temp", format!("{temp} °C"), tone));
            }
            if cl.on_battery || cl.power_saver {
                let lbl = if cl.on_battery {
                    tr("Battery", "Bateria")
                } else {
                    tr("Power Saver", "Economia de energia")
                };
                rows.push(row(tr("Power Plan", "Plano energia"), lbl.to_owned(), PerfTone::Alert));
            }
        }
        if let Some(gpu) = sensors::gpu_identity() {
            let value = match &gpu.driver {
                Some(driver) => format!("{}  {driver}", short_gpu_name(&gpu.name)),
                None => short_gpu_name(&gpu.name),
            };
            rows.push(row("GPU", value, PerfTone::Normal));
        }
        let submit = f32::from_bits(super::SUBMIT_MS.load(Ordering::Relaxed));
        let wait = f32::from_bits(super::GPU_WAIT_MS.load(Ordering::Relaxed));
        if submit.is_finite() && wait.is_finite() {
            rows.push(row(tr("Submit / GPU wait", "Envio / espera GPU"), format!("{submit:.1} / {wait:.1} ms"), PerfTone::Accent));
        }
        if off_present() && let Some(s) = sensors::gpu() {
            if let Some(temp) = s.temp_c {
                let tone = if temp >= 87 {
                    PerfTone::Alert
                } else if temp >= 82 {
                    PerfTone::Warn
                } else {
                    PerfTone::Accent
                };
                rows.push(row("GPU Temp", format!("{temp} °C"), tone));
            }
            if let Some(core) = s.core_mhz {
                let value = match s.memory_mhz {
                    Some(memory) => format!("{core} MHz  mem {memory}"),
                    None => format!("{core} MHz"),
                };
                rows.push(row("GPU Clock", value, PerfTone::Accent));
            }
            if let Some(power) = s.power_w {
                let near_limit = s.limit_w.is_some_and(|limit| limit > 0.0 && power >= limit * 0.98);
                let value = match s.limit_w {
                    Some(limit) if limit > 0.0 => {
                        let pct = (power / limit * 100.0).clamp(0.0, 999.0);
                        format!("{power:.0} / {limit:.0} W ({pct:.0}%)")
                    }
                    Some(limit) => format!("{power:.0} / {limit:.0} W"),
                    None => format!("{power:.0} W"),
                };
                let tone = if s.is_severe_throttle() {
                    PerfTone::Alert
                } else if near_limit || s.is_power_throttling() {
                    PerfTone::Warn
                } else {
                    PerfTone::Accent
                };
                rows.push(row(tr("GPU Power", "Potência GPU"), value, tone));
            }
            if let Some(pcie) = s.pcie_text(gpu_busy) {
                let tone = if s.pcie_degraded(gpu_busy) { PerfTone::Alert } else { PerfTone::Accent };
                rows.push(row("PCIe Link", pcie, tone));
            }
            if let Some(reason) = s.throttle_text() {
                let tone = if s.is_severe_throttle() { PerfTone::Alert } else { PerfTone::Warn };
                rows.push(row(tr("Clock limit", "Limite do clock"), reason.to_owned(), tone));
            }
        }
        if let (Some(gpu), Some(g)) = (
            sensors::gpu_identity(),
            memory,
        ) {
            if g[0][0] > 0 && gpu.dedicated > 0 {
                rows.push(row(tr("DXGI / physical", "DXGI / física"), fmt_mem_pair(g[0][0], gpu.dedicated, use_gb), PerfTone::Accent));
            }
        }
        if let Some(m) = sensors::system_memory() {
            let used = m.total.saturating_sub(m.available);
            let ram_tone = if m.available < (1_200 << 20) {
                PerfTone::Alert
            } else if used * 100 >= m.total * 90 {
                PerfTone::Warn
            } else {
                PerfTone::Accent
            };
            rows.push(row(tr("PC RAM", "RAM do PC"), fmt_mem_pair(used, m.total, use_gb), ram_tone));
            if m.commit_limit > 0 {
                let commit_tone = if m.commit_used * 100 >= m.commit_limit * 92 {
                    PerfTone::Alert
                } else if m.commit_used * 100 >= m.commit_limit * 86 {
                    PerfTone::Warn
                } else {
                    PerfTone::Muted
                };
                rows.push(row(
                    tr("Commit Charge", "Comprometida"),
                    fmt_mem_pair(m.commit_used, m.commit_limit, use_gb),
                    commit_tone,
                ));
            }
        }
        rows.push(row(tr("CONFIGURATION", "CONFIGURAÇÃO"), String::new(), PerfTone::Accent));
        rows.push(row(
            tr("Engine", "Motor"),
            tr("Legacy (DXIL Runtime)", "Legado (DXIL Runtime)").to_owned(),
            PerfTone::Accent,
        ));
        let cfg = super::config_summary();
        let console = crate::console::current();
        let profile = if cfg.ps5_pro && console == crate::console::Console::SeriesX {
            "PS5 Pro"
        } else {
            console.name().trim_start_matches("Xbox ")
        };
        let cap = crate::frame::cap_fps().map_or_else(|| "—".to_owned(), |v| format!("{v:.0} FPS"));
        rows.push(row(tr("Profile / cap", "Perfil / limite"), format!("{profile}  ·  {cap}"), PerfTone::Normal));

        let method = match crate::dlss::upscaler() {
            crate::dlss::DLSS => "DLSS",
            crate::dlss::FSR => "FSR",
            crate::dlss::XESS => "XeSS",
            _ => tr("Game default", "Padrão do jogo"),
        };
        let scale = match crate::dlss::dispatch_sizes() {
            Some([w, _, ow, _]) if ow != 0 && w != 0 => {
                let pct = 100.0 * w as f32 / ow as f32;
                if !cfg.upscaler_mode.is_empty() && method != tr("Game default", "Padrão do jogo") {
                    format!("{method} {} ({pct:.0}%)", cfg.upscaler_mode)
                } else {
                    format!("{method}  {pct:.1}%")
                }
            }
            _ => {
                if !cfg.upscaler_mode.is_empty() && method != tr("Game default", "Padrão do jogo") {
                    format!("{method} {}", cfg.upscaler_mode)
                } else {
                    method.to_owned()
                }
            }
        };
        rows.push(row("Upscaling", scale, PerfTone::Normal));

        let rt_on = crate::rt::overlay_active();
        let rt_text = format_rt_summary(rt_on, &cfg, pt);
        rows.push(row("Ray Tracing", rt_text, if rt_on { PerfTone::Normal } else { PerfTone::Muted }));

        let is_nvidia = super::gpu_vendor() == Some(super::super::perf_ui::GpuVendor::Nvidia);
        if is_nvidia || cfg.nr_on {
            let nr_val = if cfg.nr_on {
                let sc = if cfg.nr_scale.is_empty() { "100%" } else { &cfg.nr_scale };
                format!("On ({sc})")
            } else {
                tr("Off", "Desligado").to_owned()
            };
            rows.push(row("DLSS 5 Neural", nr_val, if cfg.nr_on { PerfTone::Accent } else { PerfTone::Muted }));
        }

        let off = tr("Off", "Desligado");
        let fg_val = format_fg_summary(fg, &cfg.fg_generator, off);
        rows.push(row(tr("Frame Gen", "Geração quadros"), fg_val, if fg.is_some() { PerfTone::Ok } else { PerfTone::Normal }));
        rows.push(row("Reflex", crate::reflex::overlay_mode().unwrap_or(off).into(), PerfTone::Normal));

        let tex_val = format_texture_detail(&cfg.texture_detail, pt);
        rows.push(row(tr("Textures", "Texturas"), tex_val, PerfTone::Normal));

        let draw = if cfg.draw_scale.is_empty() { "100%" } else { &cfg.draw_scale };
        let traf = if cfg.traffic_density.is_empty() { "100%" } else { &cfg.traffic_density };
        let crowd = if cfg.crowd_density.is_empty() { "100%" } else { &cfg.crowd_density };
        rows.push(row(
            tr("Draw / Traf / Crowd", "Dist / Trâns / Mult"),
            format!("{draw} / {traf} / {crowd}"),
            PerfTone::Normal,
        ));

        let fmt_q = |q: &str| format_quality_short(q, pt);
        if !cfg.reflection_quality.is_empty()
            || !cfg.mirror_quality.is_empty()
            || !cfg.gi_quality.is_empty()
        {
            rows.push(row(
                tr("Refl / Mir / GI", "Refl / Esp / GI"),
                format!(
                    "{} / {} / {}",
                    fmt_q(&cfg.reflection_quality),
                    fmt_q(&cfg.mirror_quality),
                    fmt_q(&cfg.gi_quality),
                ),
                PerfTone::Normal,
            ));
        }

        if !cfg.sun_shadow_quality.is_empty()
            || !cfg.local_shadow_quality.is_empty()
            || !cfg.rt_shadow_quality.is_empty()
        {
            let rt_sh = if rt_on {
                fmt_q(&cfg.rt_shadow_quality)
            } else {
                tr("Off", "Off")
            };
            rows.push(row(
                tr("Shadows (S/L/RT)", "Sombras (S/L/RT)"),
                format!(
                    "{} / {} / {rt_sh}",
                    fmt_q(&cfg.sun_shadow_quality),
                    fmt_q(&cfg.local_shadow_quality),
                ),
                PerfTone::Normal,
            ));
        }

        rows.push(row(tr("Engine / RAM", "Motor / RAM"), format_engine_flags(pt), PerfTone::Muted));
    }

    fn toksvig_overlay_label() -> &'static str {
        static LABEL: OnceLock<&'static str> = OnceLock::new();
        *LABEL.get_or_init(|| {
            match std::env::var("LARP_RR_TOKSVIG")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "0" | "off" | "false" | "no" => "Off",
                "0.5" | "soft" | "suave" => "0.5",
                _ => "1.0",
            }
        })
    }

    fn format_rt_summary(rt_on: bool, cfg: &super::OverlayConfigSummary, pt: bool) -> String {
        if !rt_on {
            return if crate::rt::off() {
                if pt { "Desligado".into() } else { "Off".into() }
            } else {
                "Off (SM 6.6)".into()
            };
        }
        if cfg.rr_on || crate::rr::asked() {
            if crate::rr::ultra_asked() {
                format!("RT + RR Ultra (Toksvig {})", toksvig_overlay_label())
            } else {
                format!("RT + RR (Toksvig {})", toksvig_overlay_label())
            }
        } else if cfg.rt_light {
            if pt { "RT Leve".into() } else { "RT Light".into() }
        } else {
            "RT Console".into()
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

    fn format_texture_detail(raw: &str, pt: bool) -> String {
        let k = raw.trim().to_ascii_lowercase();
        if k.contains('2') {
            if pt { "-2 Níveis".into() } else { "-2 Levels".into() }
        } else if k.contains('1') {
            if pt { "-1 Nível".into() } else { "-1 Level".into() }
        } else {
            if pt { "Máximo (Full)".into() } else { "Full".into() }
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

    fn format_engine_flags(pt: bool) -> String {
        let rebar = std::env::var("LARP_HEAP_DIRECT")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true"));
        let preload_raw = std::env::var("LARP_PRELOAD_NO_DEPTH")
            .unwrap_or_else(|_| "auto".to_owned());
        let preload = match preload_raw.trim().to_ascii_lowercase().as_str() {
            "off" | "0" => "Off",
            "drawn" => if pt { "Essenc." } else { "Drawn" },
            "all" => if pt { "Compl." } else { "All" },
            "force" => "Max",
            _ => "Auto",
        };
        let lazy = std::env::var("LARP_LAZY_PIPELINES")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true"));
        let low_vram_fg = std::env::var("LARP_LOW_VRAM_FG")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true"));
        let mut s = format!("ReBAR Direct {} · Preload {preload}", if rebar { "ON" } else { "Off" });
        if lazy {
            s.push_str(" · Lazy");
        }
        if low_vram_fg {
            s.push_str(" · 4GB FG");
        }
        s
    }

    #[cfg(test)]
    #[test]
    fn overlay_config_formatters_cover_ps5_pro_rt_fg_and_quality_triads() {
        let mut cfg = super::OverlayConfigSummary {
            ps5_pro: true,
            rr_on: true,
            fg_generator: "DLSS".into(),
            texture_detail: "1 level down".into(),
            ..Default::default()
        };
        assert_eq!(format_rt_summary(true, &cfg, false), "RT + RR (Toksvig 1.0)");
        cfg.rr_on = false;
        cfg.rt_light = true;
        assert_eq!(format_rt_summary(true, &cfg, true), "RT Leve");
        assert_eq!(format_rt_summary(false, &cfg, false), "Off (SM 6.6)");
        assert_eq!(format_fg_summary(Some("FG 2x"), "DLSS", "Off"), "DLSS 2x");
        assert_eq!(format_fg_summary(None, "DLSS", "Desligado"), "Desligado");
        assert_eq!(format_texture_detail("1 level down", true), "-1 Nível");
        assert_eq!(format_texture_detail("full", false), "Full");
        assert_eq!(format_quality_short("high", true), "Alto");
        assert_eq!(format_quality_short("medium", false), "Med");
    }

    #[cfg(test)]
    #[test]
    fn hardware_names_lose_the_words_that_only_take_room() {
        assert_eq!(short_cpu_name("AMD Ryzen 7 5700X 8-Core Processor"), "Ryzen 7 5700X");
        assert_eq!(short_cpu_name("Intel(R) Core(TM) i7-13700K CPU @ 3.40GHz"), "Core i7-13700K");
        assert_eq!(short_gpu_name("NVIDIA GeForce RTX 5070 Ti"), "RTX 5070 Ti");
        assert_eq!(short_gpu_name("AMD Radeon RX 9070 XT"), "Radeon RX 9070 XT");
    }

    // One session per process, independent of F9's sampler and rolling windows.
    static GAMEPLAY_START: OnceLock<Instant> = OnceLock::new();
    static GAMEPLAY_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static WORLD_DRAWS_SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// True once gameplay has begun (used to keep the 125 FPS menu/loading cap
    /// strictly outside gameplay).
    pub(crate) fn in_gameplay() -> bool {
        GAMEPLAY_START.get().is_some()
    }

    /// Called on each presented frame with that frame's draw count. Once world
    /// rendering begins (>= 500 draws/frame), gameplay timing starts even when
    /// no PC upscaler hook (DLSS/FSR/XeSS) is supplying camera coordinates.
    pub(crate) fn note_world_draws(frame_draws: u64) {
        if frame_draws >= 500 && !WORLD_DRAWS_SEEN.swap(true, Ordering::Relaxed) {
            GAMEPLAY_START.get_or_init(Instant::now);
        }
    }

    fn gameplay_time(seconds: u64) -> String {
        format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    }

    fn gameplay_total_avg_fps(frames: u64, elapsed_secs: f64) -> Option<f64> {
        if frames == 0 || elapsed_secs < 0.25 {
            return None;
        }
        Some(frames as f64 / elapsed_secs)
    }

    /// One of the title's frames reached the host's present (on either
    /// path).
    pub(crate) fn frame() {
        if GAMEPLAY_START.get().is_some() {
            GAMEPLAY_FRAMES.fetch_add(1, Ordering::Relaxed);
        } else if crate::dlssfg::latest_camera_pos().is_some()
            || WORLD_DRAWS_SEEN.load(Ordering::Relaxed)
        {
            GAMEPLAY_START.get_or_init(Instant::now);
        }
        if Size::of(toggles()) == Size::Off {
            return;
        }
        let mut held = lock();
        let t = TOGGLES.load(Ordering::Acquire);
        if Size::of(t) == Size::Off {
            return;
        }
        let now = Instant::now();
        if held.as_ref().is_none_or(|s| s.toggles != t) {
            *held = Some(Sampler::new(t, now));
        }
        let s = held.as_mut().expect("made above");
        // Discard startup/menu samples once at the first valid camera. Do not
        // filter slow frames during gameplay, even during a long streaming stall.
        if !s.camera_seen && GAMEPLAY_START.get().is_some() {
            *s = Sampler::new(t, now);
            s.camera_seen = true;
        }
        let count = PRESENTS.load(Ordering::Relaxed);
        let focused = crate::host::window_focused();
        let epoch = crate::host::focus_epoch();
        if epoch != s.focus_epoch {
            s.focus_epoch = epoch;
            // Skip the focus-transition gap + first 2 recovery presents so Alt-Tab
            // never poisons rolling 1% Low, 0.1% Low, Longest Frame, or graph spikes.
            s.focus_settle = 2;
        }
        let skip_sample = !focused || s.focus_settle > 0;
        if focused && s.focus_settle > 0 {
            s.focus_settle -= 1;
        }
        if !skip_sample {
            s.output_counts.push_back(count);
            if s.refreshed.is_some() {
                let ms = now.duration_since(s.last).as_secs_f32() * 1000.0;
                s.times.push_back(ms);
                if s.times.len() > GRAPH {
                    s.times.pop_front();
                }
                s.minute.push_back(ms);
                s.minute_ms += f64::from(ms);
                while s.minute.len() > 1 && s.minute_ms - f64::from(s.minute[0]) >= LOWS_OVER_MS {
                    s.minute_ms -= f64::from(s.minute.pop_front().unwrap_or(0.0));
                    s.output_counts.pop_front();
                }
                if ms > 0.1 && ms < 2000.0 {
                    super::LIVE_FPS.store((1000.0 / ms).to_bits(), Ordering::Relaxed);
                    super::LIVE_MS.store(ms.to_bits(), Ordering::Relaxed);
                }
            }
        }
        s.last = now;
        // The larger two-column card needs fewer rasterizations and uploads.
        let cadence = if Size::of(t) == Size::Advanced { REFRESH * 2 } else { REFRESH };
        if s.refreshed.is_some_and(|at| now.duration_since(at) < cadence) {
            return;
        }
        s.refreshed = Some(now);
        s.presents.push_back((now, count));
        let limit = if Size::of(t) == Size::Advanced { 3 } else { PRESENT_SAMPLES };
        while s.presents.len() > limit {
            s.presents.pop_front();
        }
        if start_worker() {
            stage(s);
        } else {
            match s.overlay_item() {
                OverlayItem::Classic(p) => super::super::show_in_corner(p),
                OverlayItem::Perf(v) => super::super::show_perf_in_corner(v),
                OverlayItem::Menu(_) | OverlayItem::Toast(_) | OverlayItem::Notice(_) => {}
            }
        }
    }

    fn span(column: u16, text: impl Into<String>, tone: Tone) -> Span {
        Span {
            column,
            text: text.into(),
            tone,
        }
    }

    /// A span that ends at the panel's right edge.
    fn right(text: impl Into<String>, tone: Tone) -> Span {
        let text = text.into();
        span(COLUMNS.saturating_sub(text.chars().count() as u16), text, tone)
    }

    /// A row of a label at the left and its value at the right.
    fn line(label: &str, value: impl Into<String>, tone: Tone) -> Row {
        Row {
            band: Band::Plain,
            spans: vec![span(0, label, Tone::Dim), right(value, tone)],
        }
    }

    /// A frame time as the rate it makes and itself, in the columns every
    /// such row shares: "<rate> fps  <time> ms", the time with a decimal
    /// under 100 ms.
    fn rate_and_time(ms: f32) -> String {
        let time = if ms < 99.95 { format!("{ms:.1}") } else { format!("{ms:.0}") };
        format!("{:>3.0} FPS {time:>6} ms", 1000.0 / ms.max(0.001))
    }

    fn format_pool_label(raw: &str) -> &'static str {
        match raw {
            "streamed textures" => "Streamed Textures",
            "texture objects" => "Texture Objects",
            "title memory copies" => "Title Memory Copies",
            "fed graphics heap" => "Graphics Heap",
            "geometry pieces" => "Geometry Buffers",
            "ray tracing" => "Ray Tracing",
            "bind scratch, tables" => "Descriptor Tables",
            "frame generation" => "Frame Generation",
            "heaps' free space" => "Heaps Free Space",
            "named by no pool" => "Driver / Unpooled",
            "the smaller ones" => "Other Pools",
            _ => "Memory Pool",
        }
    }

    fn gb(bytes: u64) -> f64 {
        bytes as f64 / f64::from(1u32 << 30)
    }

    /// Whether memory values >= 1024 MB should display in GB (`LARP_PERF_MEM_UNIT=gb` default, `mb` for megabytes).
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

    /// A size as the pools' rows give it: GB from 1024 MB on (when enabled), else MB.
    fn size(bytes: u64) -> String {
        fmt_mem_bytes(bytes, mem_unit_gb())
    }

    /// A pool's colour, matching the classic LARP telemetry spectrum.
    fn colour(pool: Pool) -> [u8; 3] {
        match pool {
            Pool::Textures => [0xf5, 0x9e, 0x0b],   // Texture objects (warm orange)
            Pool::Streamed => [0x60, 0xa5, 0xfa],   // Streaming textures (sky blue)
            Pool::Copies => [0x4a, 0xde, 0x80],     // Memory copies (green)
            Pool::Geometry => [0xc0, 0x84, 0xfc],   // Geometry pieces (violet)
            Pool::FedHeap => [0xfa, 0xcc, 0x15],    // Fed graphics heap (gold)
            Pool::RayTracing => [0xf8, 0x71, 0x71], // Ray tracing (coral red)
            Pool::Bind => [0x38, 0xbd, 0xf8],       // Bind scratch/tables (cyan)
            Pool::FrameGen => [0xf4, 0x72, 0xb6],   // Frame gen (rose)
            Pool::Sharpen => [0x86, 0xef, 0xac],    // Sharpen (mint)
            Pool::RayReconstruction => [0x81, 0x8c, 0xf8], // RR (periwinkle)
            Pool::Upload => [0xa3, 0xe6, 0x35],     // Upload (lime)
            Pool::ReadBack => [0xd6, 0xb2, 0x8a],   // Readback (sand)
            Pool::Diagnostics => [0x8d, 0x99, 0xaa],// Diagnostics (slate)
            Pool::AliasPool => [0xfd, 0xe0, 0x47],  // Alias pool (bright gold)
        }
    }

    /// A pool with less than this on the card has no row of its own.
    const ROW_LEAST: u64 = 64 << 20;

    /// The card's memory by the layer's pools, under the `VRAM` row: a bar
    /// of the pools and the free space of the layer's heaps stacked,
    /// largest first, and the memory no pool names after them, on a scale
    /// whose whole width is the larger of `budget` and `used` (or of what
    /// the pools hold), with a mark at the budget; then, largest first, a
    /// row for each of these of [`ROW_LEAST`] or more, its name in its
    /// colour and its size, with a bar of its share of the same scale
    /// under it; the smaller ones, whatever they are, in one row.
    fn memory(rows: &mut Vec<Row>, budget: u64, used: u64) {
        let free = super::super::free_rgb();
        let other = super::super::other_rgb();
        let unnamed_c = super::super::unnamed_rgb();
        let a = crate::hostmem::now();
        let mut parts: Vec<(&str, u64, [u8; 3])> =
            a.largest(Place::Card).into_iter().map(|(p, bytes)| (p.name(), bytes, colour(p))).collect();
        if a.free[Place::Card as usize] > 0 {
            parts.push(("heaps' free space", a.free[Place::Card as usize], free));
        }
        parts.sort_by_key(|&(_, bytes, _)| std::cmp::Reverse(bytes));
        let named = a.total(Place::Card);
        let unnamed = used.saturating_sub(named);
        let scale = budget.max(used).max(named).max(1);
        let share = |bytes: u64| (u128::from(bytes) * u128::from(u16::MAX) / u128::from(scale)) as u16;
        let meter = |parts: Vec<(u16, [u8; 3])>, mark: Option<u16>, thick: u8| Row {
            band: Band::Meter { parts, mark, thick },
            spans: Vec::new(),
        };
        let stacked = parts.iter().map(|&(_, bytes, c)| (share(bytes), c)).chain([(share(unnamed), unnamed_c)]).collect();
        rows.push(meter(stacked, Some(share(budget)), 4));
        if unnamed > 0 {
            let at = parts.iter().position(|p| p.1 < unnamed).unwrap_or(parts.len());
            parts.insert(at, ("named by no pool", unnamed, unnamed_c));
        }
        let small: u64 = parts.iter().filter(|p| p.1 < ROW_LEAST).map(|p| p.1).sum();
        parts.retain(|p| p.1 >= ROW_LEAST);
        if small > 0 {
            parts.push(("the smaller ones", small, other));
        }
        for (name, bytes, c) in parts {
            // The remainder's name in the panel's dim tone: its colour is
            // dimmer, as its bar's place is.
            let tone = if c == unnamed_c { Tone::Dim } else { Tone::Rgb(c) };
            let spans = vec![span(0, name, tone), right(size(bytes), Tone::Text)];
            rows.push(Row { band: Band::Plain, spans });
            rows.push(meter(vec![(share(bytes), c)], None, 2));
        }
    }

    fn mini_larp_panel(
        native_fps: Option<f32>,
        fg_fps: Option<f64>,
        avg_ms: Option<f32>,
        one_pct_ms: Option<f32>,
    ) -> Panel {
        let mut spans = Vec::new();
        let mut col = 0;
        let mut part = |text: String, tone| {
            spans.push(span(col, &text, tone));
            col += text.chars().count() as u16 + 1;
        };
        if let Some(fg_rate) = fg_fps {
            part(format!("{fg_rate:.0}"), Tone::Value);
            part("FPS".into(), Tone::Dim);
            if let Some(nf) = native_fps {
                part(format!("({nf:.0} Native)"), Tone::Rgb([56, 189, 248]));
            }
        } else {
            part(native_fps.map_or_else(|| "--".into(), |f| format!("{f:.0}")), Tone::Value);
            part("FPS".into(), Tone::Dim);
        }
        if let Some(ms) = avg_ms {
            part("|".into(), Tone::Dim);
            part(format!("{ms:.1}"), Tone::Value);
            part("ms".into(), Tone::Dim);
            if let Some(one) = one_pct_ms {
                part("|".into(), Tone::Dim);
                part("1%".into(), Tone::Dim);
                part(format!("{:.0}", 1000.0 / one.max(0.001)), Tone::Rgb([56, 189, 248]));
            }
        }
        Panel {
            columns: col,
            rows: vec![Row { band: Band::Plain, spans }],
            floating: true,
        }
    }

    #[test]
    fn mini_larp_scale_and_alpha() {
        let mut s = Sampler::new(1, Instant::now());
        s.minute.extend([25.0; 120]);
        s.times.clone_from(&s.minute);
        let panel = s.panel();
        assert!(panel.floating);
        assert_eq!(panel.rows[0].spans.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
            ["40", "FPS", "|", "25.0", "ms", "|", "1%", "40"]);

        // With Frame Generation active: FG FPS first, colored "(54 Native)" beside FPS.
        let fg_panel = mini_larp_panel(Some(54.0), Some(108.0), Some(18.5), Some(29.4));
        assert!(fg_panel.floating);
        assert_eq!(
            fg_panel.rows[0].spans.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
            ["108", "FPS", "(54 Native)", "|", "18.5", "ms", "|", "1%", "34"]
        );
        assert_eq!(fg_panel.rows[0].spans[2].tone, Tone::Rgb([56, 189, 248]));

        for height in [720, 1080, 1440, 2160] {
            let strip = super::super::mini_strip(&panel, height as f32 / 941.0).unwrap();
            assert!(strip.width < height && strip.height < height / 20);
            assert!(strip.pixels.iter().any(|p| p[0] > 200 && p[3] > 200));
            assert!(strip.pixels.iter().all(|p| p[..3].iter().all(|&v| v <= p[3])));
            let fg_strip = super::super::mini_strip(&fg_panel, height as f32 / 941.0).unwrap();
            assert!(fg_strip.width < height && fg_strip.height < height / 20);
            if let Ok(dir) = std::env::var("REMONO_OVERLAY_PREVIEW")
                && height == 1440
            {
                let mut image = format!("P6\n{} {}\n255\n", fg_strip.width, fg_strip.height).into_bytes();
                for p in fg_strip.pixels {
                    for (ch, bg) in p[..3].iter().zip([62u16, 92, 110]) {
                        image.push(ch.saturating_add((bg * u16::from(255 - p[3]) / 255) as u8));
                    }
                }
                std::fs::write(std::path::Path::new(&dir).join("f9-mini-larp-fg-1440p.ppm"), image).unwrap();
            }
            if let Ok(dir) = std::env::var("REMONO_HUD_PREVIEW") {
                let mut image = format!("P6\n{} {}\n255\n", strip.width, strip.height).into_bytes();
                for p in strip.pixels {
                    for (ch, bg) in p[..3].iter().zip([62u16, 92, 110]) {
                        image.push(ch.saturating_add((bg * u16::from(255 - p[3]) / 255) as u8));
                    }
                }
                std::fs::write(std::path::Path::new(&dir).join(format!("mini-{height}.ppm")), image).unwrap();
            }
        }
    }

    #[test]
    fn memory_unit_formatting_respects_gb_and_mb_modes() {
        assert_eq!(fmt_mem_bytes(1024 << 20, true), "1.0 GB");
        assert_eq!(fmt_mem_bytes(1024 << 20, false), "1024 MB");
        assert_eq!(fmt_mem_bytes(612 << 20, true), "612 MB");
        assert_eq!(fmt_mem_pair(4820 << 20, 6236 << 20, true), "4.7 / 6.1 GB");
        assert_eq!(fmt_mem_pair(4820 << 20, 6236 << 20, false), "4820 / 6236 MB");
    }

    #[test]
    fn averages_use_elapsed_time_and_actual_output_not_requested_multiplier() {
        let mut s = Sampler::new(1, Instant::now());
        assert_eq!(s.averages(), None);
        s.minute.extend([20.0, 30.0, 50.0]);
        s.minute_ms = 100.0;
        s.output_counts.extend([50, 53, 54, 57]);
        assert_eq!(s.averages(), Some((30.0, 70.0)));
    }

    #[test]
    fn gameplay_total_avg_counts_from_second_zero() {
        assert_eq!(gameplay_total_avg_fps(0, 10.0), None);
        assert_eq!(gameplay_total_avg_fps(5, 0.1), None);
        assert!((gameplay_total_avg_fps(3000, 60.0).unwrap() - 50.0).abs() < 1e-6);
    }

    impl Sampler {
        fn averages(&self) -> Option<(f64, f64)> {
            if self.minute.is_empty() || self.minute_ms <= 0.0 {
                return None;
            }
            let output = self.output_counts.back()?.saturating_sub(*self.output_counts.front()?);
            let secs = self.minute_ms / 1000.0;
            Some((self.minute.len() as f64 / secs, output as f64 / secs))
        }

        fn overlay_item(&self) -> OverlayItem {
            if Size::of(self.toggles) == Size::MiniLarp {
                OverlayItem::Classic(self.panel())
            } else {
                OverlayItem::Perf(self.perf_view())
            }
        }

        /// The "Limiter" row: what holds the frame rate back, or that nothing
        /// does, with a short tip beneath it.
        fn limiter_row(readings: limiter::Readings) -> PerfRow {
            let kind = limiter::verdict(&readings, Instant::now());
            let (value, tone, tip) = limiter::describe(kind, &readings, limiter::portuguese());
            PerfRow {
                label: "Limiter".to_owned(),
                value,
                label_tone: PerfTone::Muted,
                value_tone: tone,
                bar: None,
                bar_mark: None,
                bar_gradient: false,
                dot: None,
                note: tip.map(str::to_owned),
            }
        }

        fn perf_view(&self) -> PerfView {
            let mode = Size::of(self.toggles);
            let compact = mode == Size::MiniStrip;
            let detailed = matches!(mode, Size::Full | Size::Advanced);
            let each = crate::dlssfg::generated_each();
            let xess = crate::xefg::status().map(|(_, shown_each)| shown_each);
            let shown = match (self.presents.front(), self.presents.back()) {
                (Some(&(t0, c0)), Some(&(t1, c1))) if (each > 0 || xess.is_some()) && t1 > t0 => {
                    let rate = (c1 - c0) as f64 / t1.duration_since(t0).as_secs_f64();
                    Some(match xess {
                        Some(shown_each) => rate * f64::from(shown_each),
                        None => rate,
                    })
                }
                _ => None,
            };

            let (mut n, mut sum, mut peak) = (0u32, 0.0f32, 0.0f32);
            for &ms in self.times.iter().rev() {
                if sum >= RATE_OVER_MS {
                    break;
                }
                peak = peak.max(ms);
                (n, sum) = (n + 1, sum + ms);
            }
            let valid = n > 0 && sum > 0.0;
            let native_fps = valid.then(|| n as f32 * 1000.0 / sum);
            let (fps_text, native_fps_text, fg_pill) = if let Some(fg_rate) = shown {
                let mult = if each > 0 {
                    format!("FG {}x", each + 1)
                } else if let Some(m) = xess {
                    format!("FG {m}x")
                } else {
                    "FG On".to_owned()
                };
                (
                    format!("{fg_rate:.0}"),
                    native_fps.map(|f| format!("({f:.0})")),
                    Some(mult),
                )
            } else {
                (
                    native_fps.map_or_else(|| "--".to_owned(), |f| format!("{f:.0}")),
                    None,
                    None,
                )
            };
            let frametime_text = if valid {
                format!("{:.1} ms", sum / n as f32)
            } else {
                "- ms".to_owned()
            };
            let gpu_vendor = super::gpu_vendor();

            let badge_text = super::BUILD_LABEL
                .get()
                .map(|s| s.to_ascii_uppercase())
                .unwrap_or_else(|| {
                    if compact {
                        "COMPACT".to_owned()
                    } else if mode == Size::Summary {
                        "SUMMARY".to_owned()
                    } else if mode == Size::Advanced {
                        "ADVANCED".to_owned()
                    } else {
                        "DETAILED".to_owned()
                    }
                });

            let render_line = crate::dlss::dispatch_sizes()
                .map(|[w, h, ow, oh]| format!("{w}x{h} > {ow}x{oh}"))
                .or_else(|| {
                    crate::host::swapchain_size().map(|[ow, oh]| format!("{ow}x{oh} (TAAU)"))
                });

            let prow = |label: &str, value: String, value_tone: PerfTone| PerfRow {
                label: label.to_owned(),
                value,
                label_tone: PerfTone::Muted,
                value_tone,
                bar: None,
                bar_mark: None,
                bar_gradient: false,
                dot: None,
                note: None,
            };

            let mut rows = Vec::new();
            let mut graph = Vec::new();
            let mut vram_stack = None;
            let mut pool_rows = Vec::new();
            let mut advanced = Vec::new();
            let graph_style = super::graph_style();
            let cpu = super::cpu_percent();
            let memory = crate::host::host().and_then(|h| h.video_memory_groups());
            let [made, loaded, making, waiting] = crate::pipeline::host_counts();
            let [busy, copied] = [&BUSY, &COPIED].map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
            let fg_mult = if let Some(shown_each) = xess {
                shown_each.max(1)
            } else if each > 0 {
                each + 1
            } else {
                1
            };
            let gpu_busy = busy.is_finite().then_some(busy);
            let gpu_sens = if off_present() { super::super::sensors::gpu() } else { None };
            let cpu_live = if off_present() { Some(super::super::sensors::cpu_live()) } else { None };
            let sys_mem = if off_present() { super::super::sensors::system_memory() } else { None };
            let commit_pct = sys_mem.and_then(|m| {
                (m.commit_limit > 0).then(|| (m.commit_used as f64 * 100.0 / m.commit_limit as f64) as f32)
            });
            let diagnosis = Self::limiter_row(limiter::Readings {
                fps: native_fps.filter(|_| sum >= 900.0),
                output_fps: shown.filter(|_| sum >= 900.0).map(|v| v as f32),
                fg_mult,
                vsync: crate::host::vsync_requested(),
                cap: crate::frame::cap_fps(),
                longest_ms: peak,
                gpu: gpu_busy,
                own_cpu: cpu.map(|v| v.0),
                pc: cpu.map(|v| v.1),
                busiest: cpu.map(|v| v.2),
                vram: memory.map(|g| (g[0][1], g[0][0])),
                shared_vram: memory.map(|g| g[1][1]),
                compiling: making.min(u32::MAX as u64) as u32,
                gpu_temp_c: gpu_sens.and_then(|s| s.temp_c),
                gpu_power_w: gpu_sens.and_then(|s| s.power_w),
                gpu_limit_w: gpu_sens.and_then(|s| s.limit_w),
                gpu_thermal_throttle: gpu_sens.is_some_and(|s| s.is_thermal_throttling()),
                gpu_power_throttle: gpu_sens.is_some_and(|s| s.is_power_throttling()),
                pcie_degraded: gpu_sens.is_some_and(|s| s.pcie_degraded(gpu_busy)),
                pcie_width: gpu_sens.and_then(|s| s.pcie_width),
                pcie_max_width: gpu_sens.and_then(|s| s.pcie_max_width),
                cpu_effective_mhz: cpu_live.and_then(|c| c.effective_mhz),
                cpu_temp_c: cpu_live.and_then(|c| c.temp_c),
                cpu_clock_throttle: cpu_live.is_some_and(|c| c.is_clock_throttling(cpu.map(|v| v.0), cpu.map(|v| v.1))),
                on_battery: cpu_live.is_some_and(|c| c.on_battery),
                power_saver: cpu_live.is_some_and(|c| c.power_saver),
                ram_avail_bytes: sys_mem.map(|m| m.available),
                commit_pct,
            });

            if compact {
                if let Some((native, output)) = self.averages() {
                    let secs = self.minute_ms / 1000.0;
                    rows.push(prow(
                        &format!("FPS Native AVG {:.0}s", secs.min(60.0)),
                        format!("{native:.1} FPS"),
                        PerfTone::Normal,
                    ));
                    if each > 0 && xess.is_none() {
                        rows.push(prow("FPS AVG (With FG)", format!("{output:.1} FPS"), PerfTone::Ok));
                    }
                }
                if let Some([one, _, _]) = super::frame_lows(self.minute.iter().copied()) {
                    rows.push(prow("1% Low", rate_and_time(one).trim().to_owned(), PerfTone::Accent));
                } else {
                    rows.push(prow("1% Low", "-".to_owned(), PerfTone::Muted));
                }
                rows.push(diagnosis);
                if !busy.is_nan() {
                    rows.push(prow(
                        "GPU",
                        format!("{busy:.0}%"),
                        if busy >= 95.0 { PerfTone::Ok } else { PerfTone::Accent },
                    ));
                }
                if let Some((own, pc, busiest)) = cpu {
                    let tone = if pc >= 90.0 || busiest >= 90.0 {
                        PerfTone::Warn
                    } else {
                        PerfTone::Accent
                    };
                    rows.push(prow("CPU", format!("{own:.0}% | Thr {busiest:.0}%"), tone));
                }
                return PerfView {
                    compact: true,
                    advanced,
                    gpu_vendor,
                    badge_text,
                    fps_text,
                    native_fps_text,
                    frametime_text,
                    fg_pill,
                    render_line,
                    graph_style,
                    graph_top_ms: 33.3,
                    graph,
                    rows,
                    vram_stack,
                    pool_rows,
                    footer_note: super::bench_note(),
                };
            }

            // Summary & Detailed: build frametime graph
            let longest_win = self.times.iter().copied().fold(0.0f32, f32::max);
            let mut sorted: Vec<f32> = self.times.iter().copied().collect();
            sorted.sort_by(f32::total_cmp);
            let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
            let top = longest_win.max(1000.0 / 30.0);
            graph = self
                .times
                .iter()
                .map(|&ms| ((ms / top).clamp(0.0, 1.0), ms > 1.5 * median))
                .collect();

            if detailed {
                let seconds = GAMEPLAY_START.get().map_or(0, |start| start.elapsed().as_secs());
                rows.push(prow("Gameplay", gameplay_time(seconds), PerfTone::Accent));
            }
            if let Some((native, output)) = self.averages() {
                let secs = self.minute_ms / 1000.0;
                rows.push(prow(
                    &format!("FPS Native AVG {:.0}s", secs.min(60.0)),
                    format!("{native:.1} FPS"),
                    PerfTone::Normal,
                ));
                if detailed {
                    let total_avg = GAMEPLAY_START
                        .get()
                        .and_then(|start| {
                            gameplay_total_avg_fps(
                                GAMEPLAY_FRAMES.load(Ordering::Relaxed),
                                start.elapsed().as_secs_f64(),
                            )
                        });
                    match total_avg {
                        Some(avg) => rows.push(prow(
                            "FPS Native AVG Total",
                            format!("{avg:.1} FPS"),
                            PerfTone::Normal,
                        )),
                        None => rows.push(prow(
                            "FPS Native AVG Total",
                            "-".to_owned(),
                            PerfTone::Muted,
                        )),
                    }
                }
                let fg_mult: f64 = if each > 0 {
                    f64::from(each + 1)
                } else if let Some(shown) = xess {
                    f64::from(shown)
                } else {
                    0.0
                };
                if fg_mult > 1.0 {
                    let fg_avg = if each > 0 { output } else { native * fg_mult };
                    rows.push(prow("FPS AVG (With FG)", format!("{fg_avg:.1} FPS"), PerfTone::Ok));
                    let native_ft_ms = if native > 0.0 { (1000.0 / native) as f32 } else { 0.0 };
                    let disp_ms = crate::dlssfg::last_dispatch_ms();
                    if let Some(lag_ms) = fg_extra_input_lag_ms(native_ft_ms, fg_mult.round() as u32, disp_ms) {
                        let pt = limiter::portuguese();
                        rows.push(prow(
                            if pt { "Latência FG" } else { "FG Latency" },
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
            if let Some([one, tenth, longest]) = super::frame_lows(self.minute.iter().copied()) {
                if detailed {
                    if let Some((lo_fps, hi_fps)) = super::window_min_max_fps(&self.minute) {
                        let lo_ms = 1000.0 / lo_fps;
                        let hi_ms = 1000.0 / hi_fps;
                        let fg_mult: f32 = if each > 0 {
                            (each + 1) as f32
                        } else if let Some(shown) = xess {
                            shown as f32
                        } else {
                            0.0
                        };
                        rows.push(prow(
                            "Min / Max (60s)",
                            format!("{lo_fps:.0} / {hi_fps:.0} FPS ({lo_ms:.1} / {hi_ms:.1} ms)"),
                            PerfTone::Normal,
                        ));
                        if fg_mult > 1.0 {
                            let fg_lo = lo_fps * fg_mult;
                            let fg_hi = hi_fps * fg_mult;
                            let fg_lo_ms = 1000.0 / fg_lo;
                            let fg_hi_ms = 1000.0 / fg_hi;
                            rows.push(prow(
                                "Min / Max FG (60s)",
                                format!("{fg_lo:.0} / {fg_hi:.0} FPS ({fg_lo_ms:.1} / {fg_hi_ms:.1} ms)"),
                                PerfTone::Ok,
                            ));
                        }
                    }
                }
                rows.push(prow("1% Low", rate_and_time(one).trim().to_owned(), PerfTone::Accent));
                rows.push(prow("0.1% Low", rate_and_time(tenth).trim().to_owned(), PerfTone::Accent));
                rows.push(prow("Longest Frame", rate_and_time(longest).trim().to_owned(), PerfTone::Muted));
            } else {
                for label in ["1% Low", "0.1% Low", "Longest Frame"] {
                    rows.push(prow(label, "-".to_owned(), PerfTone::Muted));
                }
            }
            rows.push(diagnosis);
            if !busy.is_nan() {
                rows.push(prow("GPU", format!("{busy:.0}%  {copied:.2} MB/f"), PerfTone::Accent));
            }
            if let Some((own, pc, busiest)) = cpu {
                rows.push(prow(
                    "CPU",
                    format!("{own:.0}% Game | {pc:.0}% PC"),
                    if pc >= 90.0 { PerfTone::Warn } else { PerfTone::Accent },
                ));
                rows.push(prow(
                    "Busiest Thread",
                    format!("{busiest:.0}%"),
                    if busiest >= 90.0 { PerfTone::Warn } else { PerfTone::Accent },
                ));
            }

            let use_gb = mem_unit_gb();
            let ram_bytes = crate::host::private_resident();
            let ram = ram_bytes >> 20;
            let limit = *RAM_TARGET.get_or_init(|| {
                std::env::var("LARP_RAM_TARGET_MB")
                    .ok()
                    .and_then(|v| v.parse::<u64>().ok())
                    .filter(|v| *v > 0)
            });
            rows.push(prow(
                "RAM Private",
                fmt_mem_bytes(ram_bytes, use_gb),
                if limit.is_some_and(|n| ram > n) { PerfTone::Warn } else { PerfTone::Accent },
            ));
            if let Some(mib) = limit {
                rows.push(prow("RAM Goal", fmt_mem_bytes(mib << 20, use_gb), PerfTone::Muted));
            }

            if let Some((used, budget, _, refused)) = crate::pager::stream_stats() {
                let frac = if budget > 0 { (used as f32 / budget as f32).clamp(0.0, 1.0) } else { 0.0 };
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

            if let Some(g) = memory {
                let card = crate::cardmem::figures();
                let warn = card.is_some_and(|f| g[0][1] > f.target()) || g[0][1] > g[0][0];
                let vram_frac = if g[0][0] > 0 { (g[0][1] as f32 / g[0][0] as f32).clamp(0.0, 1.0) } else { 0.0 };
                rows.push(PerfRow {
                    label: "VRAM Used".to_owned(),
                    value: fmt_mem_pair(g[0][1], g[0][0], use_gb),
                    label_tone: PerfTone::Muted,
                    value_tone: if warn { PerfTone::Warn } else { PerfTone::Accent },
                    bar: Some((vram_frac, if warn { [251, 191, 36] } else { [244, 114, 182] })),
                    bar_mark: None,
                    bar_gradient: false,
                    dot: None,
                    note: None,
                });
                if let Some(f) = card {
                    rows.push(prow("VRAM Target", fmt_mem_bytes(f.target(), use_gb), PerfTone::Muted));
                }
                if detailed {
                    let free = super::super::free_rgb();
                    let other = super::super::other_rgb();
                    let unnamed_c = super::super::unnamed_rgb();
                    let a = crate::hostmem::now();
                    let mut parts: Vec<(&str, u64, [u8; 3])> = a
                        .largest(Place::Card)
                        .into_iter()
                        .map(|(p, bytes)| (p.name(), bytes, colour(p)))
                        .collect();
                    if a.free[Place::Card as usize] > 0 {
                        parts.push(("heaps' free space", a.free[Place::Card as usize], free));
                    }
                    parts.sort_by_key(|&(_, bytes, _)| std::cmp::Reverse(bytes));
                    let named = a.total(Place::Card);
                    let unnamed = g[0][1].saturating_sub(named);
                    let scale = g[0][0].max(g[0][1]).max(named).max(1) as f32;
                    let mut stacked: Vec<(f32, [u8; 3])> = parts
                        .iter()
                        .map(|&(_, bytes, col)| (bytes as f32 / scale, col))
                        .collect();
                    if unnamed > 0 {
                        stacked.push((unnamed as f32 / scale, unnamed_c));
                    }
                    vram_stack = Some(StackedBar {
                        parts: stacked,
                        mark: Some((g[0][0] as f32 / scale).clamp(0.0, 1.0)),
                    });
                    if unnamed > 0 {
                        let at = parts.iter().position(|p| p.1 < unnamed).unwrap_or(parts.len());
                        parts.insert(at, ("named by no pool", unnamed, unnamed_c));
                    }
                    let small: u64 = parts.iter().filter(|p| p.1 < ROW_LEAST).map(|p| p.1).sum();
                    parts.retain(|p| p.1 >= ROW_LEAST);
                    if small > 0 {
                        parts.push(("the smaller ones", small, other));
                    }
                    for (name, bytes, col) in parts {
                        pool_rows.push(PerfRow {
                            label: format_pool_label(name).to_owned(),
                            value: size(bytes),
                            label_tone: if col == unnamed_c { PerfTone::Muted } else { PerfTone::Rgb(col) },
                            value_tone: PerfTone::Normal,
                            bar: Some(((bytes as f32 / scale).clamp(0.0, 1.0), col)),
                            bar_mark: None,
                            bar_gradient: false,
                            dot: None,
                            note: None,
                        });
                    }
                    if g[1][1] >= 1 << 29 || mode == Size::Advanced {
                        rows.push(prow(
                            "Shared VRAM",
                            fmt_mem_pair(g[1][1], g[1][0], use_gb),
                            if g[1][1] > g[1][0] { PerfTone::Warn } else { PerfTone::Muted },
                        ));
                    }
                    let l0_tex = crate::texheap::l0_bytes();
                    if l0_tex >= 1 << 20 {
                        rows.push(prow("Textures in RAM", size(l0_tex), PerfTone::Accent));
                    }
                }
            }

            if let Some(fw) = crate::framewarp::overlay_stats() {
                for (label, value, tone) in framewarp_rows(fw) {
                    let pt = match tone {
                        Tone::Fixed => PerfTone::Warn,
                        Tone::Dim => PerfTone::Muted,
                        Tone::Rgb(c) => PerfTone::Rgb(c),
                        _ => PerfTone::Accent,
                    };
                    rows.push(prow(label, value, pt));
                }
            }

            rows.push(prow("Pipelines", format!("{}", made + loaded), PerfTone::Accent));
            if detailed {
                rows.push(prow("Made / Loaded", format!("{made} / {loaded}"), PerfTone::Muted));
            }
            if waiting > 0 {
                rows.push(prow(
                    "Compiling",
                    format!("{making} Now · {} Queued", waiting.saturating_sub(making)),
                    PerfTone::Warn,
                ));
            }
            if mode == Size::Advanced {
                advanced_rows(&mut advanced, use_gb, gpu_busy, cpu, memory, fg_pill.as_deref());
                if !self.minute.is_empty() && self.minute_ms > 0.0 {
                    let pt = limiter::portuguese();
                    let mut samples: Vec<_> = self.minute.iter().copied().collect();
                    let mid = samples.len() / 2;
                    let (lower, middle, _) = samples.select_nth_unstable_by(mid, f32::total_cmp);
                    let median = if mid > 0 && self.minute.len().is_multiple_of(2) {
                        (lower.iter().copied().fold(0.0f32, f32::max) + *middle) * 0.5
                    } else { *middle };
                    let held = |fps: f32| samples.iter().filter(|&&ms| ms <= 1010.0 / fps)
                        .map(|&ms| f64::from(ms)).sum::<f64>() * 100.0 / self.minute_ms;
                    let hitches = samples.iter().filter(|&&ms| ms > 50.0).count();
                    advanced.push(prow(if pt { "FLUIDEZ" } else { "FRAME PACING" }, String::new(), PerfTone::Accent));
                    advanced.push(prow(if pt { "Janela" } else { "Window" }, format!("{:.1} s  ·  {} fr", self.minute_ms / 1000.0, samples.len()), PerfTone::Normal));
                    advanced.push(prow(if pt { "Mediana" } else { "Median" }, format!("{median:.1} ms"), PerfTone::Normal));
                    let (min, max) = samples.iter().fold((f32::INFINITY, 0.0f32), |(lo, hi), &ms| (lo.min(ms), hi.max(ms)));
                    let lo_fps = if max > 0.0 { (1000.0 / max).round() as u32 } else { 0 };
                    let hi_fps = if min.is_finite() && min > 0.0 { (1000.0 / min).round() as u32 } else { 0 };
                    let fg_mult: u32 = if each > 0 {
                        each + 1
                    } else if let Some(shown) = xess {
                        shown
                    } else {
                        0
                    };
                    if fg_mult > 1 {
                        advanced.push(prow(
                            "Min / Max",
                            format!("{lo_fps}/{hi_fps} · FG {}/{} FPS", lo_fps * fg_mult, hi_fps * fg_mult),
                            PerfTone::Normal,
                        ));
                    } else {
                        advanced.push(prow("Min / Max", format!("{lo_fps} / {hi_fps} FPS ({max:.1} / {min:.1} ms)"), PerfTone::Normal));
                    }
                    advanced.push(prow(if pt { "Quadros > 50 ms" } else { "Frames > 50 ms" }, hitches.to_string(), if hitches > 0 { PerfTone::Warn } else { PerfTone::Ok }));
                    advanced.push(prow(if pt { "Meta 30 / 60 FPS" } else { "Held 30 / 60 FPS" }, format!("{:.0}% / {:.0}%", held(30.0), held(60.0)), PerfTone::Accent));
                    if fg_mult > 1 {
                        let disp_ms = crate::dlssfg::last_dispatch_ms();
                        if let Some(lag_ms) = fg_extra_input_lag_ms(median, fg_mult, disp_ms) {
                            advanced.push(prow(
                                if pt { "Latência FG" } else { "FG Latency" },
                                format!("+{lag_ms:.1} ms (disp {disp_ms:.1})"),
                                fg_latency_tone(lag_ms),
                            ));
                        }
                    }
                }
            }

            PerfView {
                compact: false,
                advanced,
                gpu_vendor,
                badge_text,
                fps_text,
                native_fps_text,
                frametime_text,
                fg_pill,
                render_line,
                graph_style,
                graph_top_ms: top,
                graph,
                rows,
                vram_stack,
                pool_rows,
                footer_note: super::bench_note(),
            }
        }

        fn panel(&self) -> Panel {
            // The title's frames: the last second's rate, large, and its
            // frame time; after the rate, in brackets, what the swap chain
            // was given while frame generation runs.
            let each = crate::dlssfg::generated_each();
            let xess = crate::xefg::status().map(|(_, shown_each)| shown_each);
            let shown = match (self.presents.front(), self.presents.back()) {
                (Some(&(t0, c0)), Some(&(t1, c1))) if (each > 0 || xess.is_some()) && t1 > t0 => {
                    let rate = (c1 - c0) as f64 / t1.duration_since(t0).as_secs_f64();
                    Some(match xess {
                        Some(shown_each) => rate * f64::from(shown_each),
                        None => rate,
                    })
                }
                _ => None,
            };
            let (mut n, mut sum) = (0u32, 0.0f32);
            for &ms in self.times.iter().rev() {
                if sum >= RATE_OVER_MS {
                    break;
                }
                (n, sum) = (n + 1, sum + ms);
            }
            let longest = self.times.iter().copied().fold(0.0f32, f32::max);
            let mode = Size::of(self.toggles);
            if mode == Size::MiniLarp {
                let valid = n > 0 && sum > 0.0;
                let native_fps = valid.then(|| n as f32 * 1000.0 / sum);
                let avg_ms = valid.then(|| sum / n as f32);
                let one_pct = valid
                    .then(|| super::frame_lows(self.minute.iter().copied()).map(|[one, _, _]| one))
                    .flatten();
                return mini_larp_panel(native_fps, shown, avg_ms, one_pct);
            }
            let mut head = Vec::new();
            if n > 0 {
                let rate = format!("{:.0}", n as f32 * 1000.0 / sum);
                let mut after = rate.chars().count() as u16 * 2 + 1;
                head.push(span(0, rate, Tone::Heading));
                if let Some(shown) = shown {
                    let shown = format!("({shown:.0})");
                    let width = shown.chars().count() as u16;
                    head.push(span(after, shown, Tone::Rgb(super::super::ok_rgb())));
                    after += width + 1;
                }
                head.push(span(after, "fps", Tone::Dim));
                head.push(right(format!("{:.1} ms", sum / n as f32), Tone::Value));
            } else {
                head.push(span(0, "-", Tone::Dim));
                head.push(span(3, "fps", Tone::Dim));
            }
            let averages = |rows: &mut Vec<Row>| {
                let Some((native, output)) = self.averages() else {
                    rows.push(line("avg native", "-", Tone::Dim));
                    return;
                };
                let secs = self.minute_ms / 1000.0;
                rows.push(line(&format!("avg native {:.0}s", secs.min(60.0)), format!("{native:.1} fps"), Tone::Text));
                // XeSS reports a multiplier rather than a measured output counter.
                if each > 0 && xess.is_none() {
                    rows.push(line("avg incl FG", format!("{output:.1} fps"), Tone::Value));
                }
            };
            let mut rows = vec![Row { band: Band::Head, spans: head }];
            if mode == Size::MiniStrip {
                    // Mode 2 (Mini reMono + technical CPU/GPU): compact card with
                    // rolling avg FPS, 1% low, GPU busy%, and CPU% + hottest thread%.
                    averages(&mut rows);
                    if let Some([one, _, _]) = super::frame_lows(self.minute.iter().copied()) {
                        rows.push(line("1% low", rate_and_time(one), Tone::Value));
                    } else {
                        rows.push(line("1% low", "-", Tone::Dim));
                    }
                    let busy = f32::from_bits(BUSY.load(Ordering::Relaxed));
                    if !busy.is_nan() {
                        rows.push(line("GPU", format!("{busy:.0}%"), Tone::Value));
                    }
                    if let Some((own, pc, busiest)) = super::cpu_percent() {
                        let tone = if pc >= 90.0 || busiest >= 90.0 { Tone::Fixed } else { Tone::Value };
                        rows.push(line("CPU", format!("{own:.0}%  thr {busiest:.0}%"), tone));
                    }
                    return Panel { columns: COLUMNS, rows, floating: false };
            }
            // The frames' times, a bar each, the top of the graph the
            // longest (at least 33.3 ms, a frame at 30 fps); one more than
            // half again as long as the median is a hitch.
            let mut sorted: Vec<f32> = self.times.iter().copied().collect();
            sorted.sort_by(f32::total_cmp);
            let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
            let top = longest.max(1000.0 / 30.0);
            let bars = self
                .times
                .iter()
                .map(|&ms| {
                    let tone = if ms > 1.5 * median { Tone::Fixed } else { Tone::Value };
                    ((ms / top * 255.0).clamp(0.0, 255.0) as u8, tone)
                })
                .collect();
            rows.push(Row {
                band: Band::Bars(bars),
                spans: Vec::new(),
            });
            // Rolling 60s average + lows (1% low, 0.1% low, longest frame).
            if mode == Size::Full {
                if let Some(label) = super::BUILD_LABEL.get() {
                    rows.push(Row {
                        band: Band::Plain,
                        spans: vec![span(0, label.as_str(), Tone::Value)],
                    });
                }
                let seconds = GAMEPLAY_START.get().map_or(0, |start| start.elapsed().as_secs());
                rows.push(line("gameplay", gameplay_time(seconds), Tone::Value));
            }
            averages(&mut rows);
            if let Some([one, tenth, longest]) = super::frame_lows(self.minute.iter().copied()) {
                rows.push(line("1% low", rate_and_time(one), Tone::Value));
                rows.push(line("0.1% low", rate_and_time(tenth), Tone::Value));
                rows.push(line("longest", rate_and_time(longest), Tone::Dim));
            } else {
                for label in ["1% low", "0.1% low", "longest"] {
                    rows.push(line(label, "-", Tone::Dim));
                }
            }
            // The card's last second, from the frame line.
            let [busy, copied] = [&BUSY, &COPIED].map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
            if !busy.is_nan() {
                rows.push(line("GPU", format!("{busy:.0}%  {copied:.2} MB/frame"), Tone::Value));
            }
            // The processors: this process's share of all of them, and the
            // whole PC's (near 100% the PC is the limit, not the card).
            if let Some((own, pc, busiest)) = super::cpu_percent() {
                let tone = if pc >= 90.0 { Tone::Fixed } else { Tone::Value };
                rows.push(line("CPU game", format!("{own:.0}%  PC {pc:.0}%"), tone));
                let tone = if busiest >= 90.0 { Tone::Fixed } else { Tone::Value };
                rows.push(line("busiest thread", format!("{busiest:.0}%"), tone));
            }
            // Memory: the process's private memory in the PC's physical
            // memory (`crate::host::private_resident`); the card's own memory in
            // use, the target the layer aims to stay under
            // (`crate::cardmem`) and the budget, then that memory by the
            // layer's pools ([`memory`]); and the PC's memory shared with
            // the card once it is used.
            if let Some([w, h, ow, oh]) = crate::dlss::dispatch_sizes() {
                rows.push(line("render", format!("{w}x{h} -> {ow}x{oh}"), Tone::Value));
            } else if let Some([ow, oh]) = crate::host::swapchain_size() {
                rows.push(line("render", format!("{ow}x{oh} (TAAU)"), Tone::Value));
            }
            let ram = crate::host::private_resident() >> 20;
            let limit = *RAM_TARGET.get_or_init(|| std::env::var("LARP_RAM_TARGET_MB").ok()
                .and_then(|v| v.parse::<u64>().ok()).filter(|v| *v > 0));
            rows.push(line("RAM private", format!("{ram} MiB"), if limit.is_some_and(|n| ram > n) { Tone::Fixed } else { Tone::Value }));
            if let Some(mib) = limit {
                rows.push(line("RAM goal", format!("{mib} MiB"), Tone::Dim));
            }
            if let Some((used, budget, category, refused)) = crate::pager::stream_stats() {
                rows.push(line("stream used", format!("{} MiB", used >> 20), Tone::Value));
                rows.push(line("stream budget", format!("{} MiB", budget >> 20), Tone::Value));
                if category > 0 && category != budget {
                    rows.push(line("category target", format!("{} MiB", category >> 20), Tone::Dim));
                }
                if mode == Size::Full {
                    rows.push(line("pool refusals", refused.to_string(), Tone::Dim));
                }
            }
            if let Some(g) = crate::host::host().and_then(|h| h.video_memory_groups()) {
                let over = |group: [u64; 4]| if group[1] > group[0] { Tone::Fixed } else { Tone::Value };
                let card = crate::cardmem::figures();
                let value = |bytes: u64| format!("{} MiB", bytes >> 20);
                let warn = card.is_some_and(|f| g[0][1] > f.target());
                rows.push(line("VRAM used", value(g[0][1]), if warn { Tone::Fixed } else { over(g[0]) }));
                if let Some(f) = card {
                    rows.push(line("VRAM target", value(f.target()), Tone::Value));
                    if f.budget < f.system {
                        rows.push(line("card budget", value(f.budget), Tone::Dim));
                    }
                }
                rows.push(line("DXGI budget", value(g[0][0]), Tone::Value));
                if mode == Size::Full {
                    memory(&mut rows, g[0][0], g[0][1]);
                }
                if mode == Size::Full && g[1][1] >= 1 << 29 {
                    rows.push(line("shared", format!("{:.1} / {:.1} GB", gb(g[1][1]), gb(g[1][0])), over(g[1])));
                }
            }
            if let Some(fw) = crate::framewarp::overlay_stats() {
                for (label, value, tone) in framewarp_rows(fw) {
                    rows.push(line(label, value, tone));
                }
            }
            // Host pipelines made and loaded so far; and, while any is being
            // made, those being made now and those queued behind them (the
            // queue's count holds both).
            let [made, loaded, making, waiting] = crate::pipeline::host_counts();
            rows.push(line("pipelines", format!("{}", made + loaded), Tone::Value));
            if mode == Size::Full {
                rows.push(line("made / loaded", format!("{made} / {loaded}"), Tone::Dim));
            }
            if waiting > 0 {
                rows.push(line("compiling", making.to_string(), Tone::Fixed));
                rows.push(line("queued", waiting.saturating_sub(making).to_string(), Tone::Fixed));
            }
            Panel { columns: COLUMNS, rows, floating: false }
        }
    }
}
