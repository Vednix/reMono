//! PC Setup: checks of the PC that the usual crashes and slowdowns come from
//! (pagefile, NVIDIA shader heap profile, GPU choice, hardware scheduling,
//! driver, game files, remappers and overlays, RAM and disk), each with its
//! fix where one can be applied from here, and the import of saves from a
//! upstream install.
//!
//! The graphics preset by VRAM is decided here ([`recommended_preset`]) but
//! applied by the frontend, which owns the launcher config and settings.ini.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{config::Config, process::command};

include!(concat!(env!("OUT_DIR"), "/shipped_shaders.rs"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ok,
    Warn,
    Bad,
    Info,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    pub status: Status,
    pub detail: String,
    /// Label of the button that fixes it, when it can be fixed from here.
    pub fix: Option<&'static str>,
    /// The fix asks for administrator rights (one UAC prompt).
    pub admin: bool,
    /// The fix takes effect after a restart of Windows.
    pub reboot: bool,
}

impl Check {
    fn new(id: &'static str, title: &'static str, status: Status, detail: impl Into<String>) -> Self {
        Self { id, title, status, detail: detail.into(), fix: None, admin: false, reboot: false }
    }
    fn fix(mut self, label: &'static str, admin: bool, reboot: bool) -> Self {
        if self.status != Status::Ok {
            self.fix = Some(label);
            self.admin = admin;
            self.reboot = reboot;
        }
        self
    }
}

/// Recommended console profile and texture detail for a card with
/// `vram_gb` GB: Series S up to 10 GB; Texture Detail −1 on 6 GB cards (`5.0..7.0 GB`)
/// and −2 on 4 GB cards (`< 5.0 GB`) (suggested, never forced: Setup applies on request).
pub fn recommended_preset(vram_gb: f64) -> Option<(&'static str, &'static str)> {
    if vram_gb <= 0.0 {
        None
    } else if vram_gb < 5.0 {
        Some(("series-s", "2 levels down"))
    } else if vram_gb < 7.0 {
        Some(("series-s", "1 level down"))
    } else if vram_gb < 11.0 {
        Some(("series-s", "default"))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Small Windows readers, through the tools every Windows has (reg, tasklist).
// ---------------------------------------------------------------------------

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = command(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The data of value `name` under `key` as `reg query` prints it.
fn reg_value(key: &str, name: &str) -> Option<String> {
    let text = run("reg.exe", &["query", key, "/v", name])?;
    parse_reg_value(&text, name)
}

fn parse_reg_value(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix(name)?;
        let rest = rest.trim_start();
        let (_kind, data) = rest.split_once(char::is_whitespace)?;
        Some(data.trim().to_owned())
    })
}

fn dword(data: &str) -> Option<u32> {
    u32::from_str_radix(data.trim().trim_start_matches("0x"), 16).ok()
}

/// Lower-case image names of the running processes.
fn processes() -> Vec<String> {
    run("tasklist.exe", &["/FO", "CSV", "/NH"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix('"')?.split('"').next().map(str::to_ascii_lowercase))
        .collect()
}

/// Zero-dependency Base64 encoder for PowerShell `-EncodedCommand` (UTF-16LE).
fn encode_powershell_utf16le_b64(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3F) as usize] as char } else { '=' });
    }
    out
}

/// Persisted local verification stamp for elevated PC Setup fixes whose status
/// Windows hides from un-elevated queries (Windows 11 Defender `ExclusionPath`
/// redaction) or defers until sign-out/reboot (`SeLockMemoryPrivilege`).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PcSetupState {
    #[serde(default)]
    defender_excluded_paths: Vec<String>,
    #[serde(default)]
    large_pages_granted_sid: Option<String>,
}

fn pcsetup_state_path(root: &Path) -> PathBuf {
    root.join("remono-pcsetup-state.json")
}

fn load_pcsetup_state(root: &Path) -> PcSetupState {
    fs::read_to_string(pcsetup_state_path(root))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_pcsetup_state(root: &Path, state: &PcSetupState) {
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = fs::write(pcsetup_state_path(root), json);
    }
}

fn normalize_win_path(path: &Path) -> String {
    path.to_string_lossy().trim().trim_end_matches('\\').to_ascii_lowercase()
}

fn path_covered_by(target: &str, exclusions: &[String]) -> bool {
    if target.is_empty() {
        return true;
    }
    exclusions
        .iter()
        .any(|p| !p.is_empty() && (target == p || target.starts_with(&format!("{p}\\"))))
}

/// Runs `script` in an elevated PowerShell via UTF-16LE `-EncodedCommand`
/// (eliminating Windows PowerShell 5.1 nested-quote corruption) and returns
/// any captured script error verbatim if elevation is canceled or fails.
fn elevated_powershell(script: &str) -> Result<()> {
    let err_path = std::env::temp_dir().join(format!(
        "remono_elev_{}_{}.err",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let err_escaped = err_path.to_string_lossy().replace('\'', "''");
    let wrapped = format!(
        "$ErrorActionPreference='Stop'; try {{ {script} }} catch {{ $_ | Out-String | Set-Content -LiteralPath '{err_escaped}' -Encoding UTF8; exit 1 }}"
    );
    let encoded = encode_powershell_utf16le_b64(&wrapped);
    let outer = format!(
        "$p = Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList '-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-EncodedCommand','{encoded}'; exit $p.ExitCode"
    );
    let status = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &outer])
        .status()
        .context("Starting PowerShell")?;
    let err_detail = fs::read_to_string(&err_path)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let _ = fs::remove_file(&err_path);
    if !status.success() {
        if let Some(detail) = err_detail {
            bail!("Failed to apply elevated change: {detail}");
        }
        bail!("The change was not made (administrator approval canceled or failed).");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Hardware facts
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Facts {
    gpu: String,
    vendor: u32,
    vram_gb: f64,
    /// NVIDIA's driver version (e.g. 572.16), from the user-mode driver version.
    nvidia_driver: Option<(u32, u32)>,
    /// Physical hardware (non-software, non-virtual) adapters.
    adapters: usize,
    ram_gb: f64,
    win_build: u32,
    rebar_bios_enabled: Option<bool>,
    rebar_bar_bytes: Option<u64>,
    supports_mesh_shaders: bool,
    supports_rebar: bool,
    is_intel_arc: bool,
}

#[cfg(windows)]
fn facts() -> Facts {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIFactory6, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE},
            System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX, OSVERSIONINFOW},
        },
        core::Interface,
    };
    let mut facts = Facts::default();
    // SAFETY: plain DXGI and OS queries; descriptors are filled by Windows.
    unsafe {
        let mut ver = OSVERSIONINFOW { dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
        if RtlGetVersion(&mut ver).is_ok() {
            facts.win_build = ver.dwBuildNumber;
        }
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut adapters: Vec<IDXGIAdapter1> = Vec::new();
            if let Ok(f6) = factory.cast::<IDXGIFactory6>() {
                let mut i = 0;
                while let Ok(a) = f6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) {
                    adapters.push(a);
                    i += 1;
                }
            } else {
                let mut i = 0;
                while let Ok(a) = factory.EnumAdapters1(i) {
                    adapters.push(a);
                    i += 1;
                }
            }
            let mut seen_gpus: std::collections::HashSet<(u32, u32, String)> =
                std::collections::HashSet::new();
            let hardware: Vec<_> = adapters
                .into_iter()
                .filter_map(|a| a.GetDesc1().ok().map(|d| (a, d)))
                .filter(|(_, d)| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
                // Real physical GPUs only: exclude virtual display drivers (Parsec, Sunshine, IDD, etc.)
                // and deduplicate identical physical GPUs exposed under multiple LUIDs by virtual displays.
                .filter(|(_, d)| {
                    let name = String::from_utf16_lossy(&d.Description);
                    let trimmed = name.trim_end_matches('\0');
                    if crate::hardware::is_virtual_gpu(trimmed) {
                        return false;
                    }
                    if !(d.DedicatedVideoMemory > 0 || matches!(d.VendorId, 0x10de | 0x1002 | 0x8086)) {
                        return false;
                    }
                    seen_gpus.insert((d.VendorId, d.DeviceId, trimmed.to_ascii_lowercase()))
                })
                .collect();
            facts.adapters = hardware.len();
            if let Some((adapter, desc)) = hardware.first() {
                facts.gpu = String::from_utf16_lossy(&desc.Description).trim_end_matches('\0').to_owned();
                facts.vendor = desc.VendorId;
                facts.vram_gb = desc.DedicatedVideoMemory as f64 / (1u64 << 30) as f64;
                let (rebar_on, rebar_bytes) =
                    crate::hardware::detect_rebar_bios(desc.VendorId, desc.DeviceId);
                facts.rebar_bios_enabled = rebar_on;
                facts.rebar_bar_bytes = rebar_bytes;
                let hw = crate::hardware::detect();
                facts.supports_mesh_shaders = hw.supports_mesh_shaders;
                facts.supports_rebar = hw.supports_rebar;
                facts.is_intel_arc = hw.is_intel_arc;
                if desc.VendorId == 0x10de {
                    if let Ok(umd) = adapter.CheckInterfaceSupport(&IDXGIDevice::IID) {
                        facts.nvidia_driver = Some(nvidia_version(umd as u64));
                    }
                }
            }
        }
        let mut memory = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut memory).is_ok() {
            facts.ram_gb = memory.ullTotalPhys as f64 / (1u64 << 30) as f64;
        }
    }
    facts
}

#[cfg(not(windows))]
fn facts() -> Facts {
    Facts::default()
}

/// NVIDIA's version from the user-mode driver version `a.b.c.d` (e.g.
/// 32.0.15.7216 → 572.16): the last digit of `c` and the four of `d`.
fn nvidia_version(umd: u64) -> (u32, u32) {
    let c = ((umd >> 16) & 0xffff) as u32;
    let d = (umd & 0xffff) as u32;
    let joined = (c % 10) * 10000 + d;
    (joined / 100, joined % 100)
}

/// The oldest NVIDIA driver the Setup tab is happy with.
const MIN_NVIDIA_DRIVER: (u32, u32) = (572, 16);

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

const MEMORY_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
const GRAPHICS_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
const GPU_PREFS_KEY: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";

/// How the pagefile is set, from the `PagingFiles` value.
#[derive(Debug, PartialEq)]
enum Pagefile {
    None,
    /// System managed (on some drive, or on all of them).
    Managed,
    /// Fixed sizes: the largest maximum in MB.
    Custom(u64),
}

fn parse_pagefile(data: &str) -> Pagefile {
    let entries: Vec<&str> = data.split("\\0").map(str::trim).filter(|e| !e.is_empty()).collect();
    if entries.is_empty() {
        return Pagefile::None;
    }
    let mut largest = 0;
    for entry in entries {
        let parts: Vec<&str> = entry.split_whitespace().collect();
        let sizes: Vec<u64> = parts.iter().skip(1).filter_map(|p| p.parse().ok()).collect();
        if entry.starts_with('?') || sizes.is_empty() || sizes.iter().all(|&s| s == 0) {
            return Pagefile::Managed;
        }
        largest = largest.max(*sizes.last().unwrap_or(&0));
    }
    Pagefile::Custom(largest)
}

fn check_pagefile(facts: &Facts) -> Check {
    let title = "Windows pagefile";
    let state = reg_value(MEMORY_KEY, "PagingFiles").map(|d| parse_pagefile(&d));
    let ram_mb = (facts.ram_gb.max(0.0) * 1024.0) as u64;
    let min_commit_mb: u64 = 36 * 1024;
    let wanted_mb = min_commit_mb.saturating_sub(ram_mb).max(16 * 1024);
    let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let sys_free_gb = free_gb(Path::new(&format!("{sys_drive}\\")));
    match state {
        Some(Pagefile::Managed) => {
            if let Some(free) = sys_free_gb
                && free < 20.0
            {
                Check::new(
                    "pagefile",
                    title,
                    Status::Warn,
                    format!(
                        "System managed, but only {free:.1} GB free on {sys_drive} — Windows needs ~20 GB free to grow the pagefile or the game can crash with os error 1455."
                    ),
                )
            } else {
                Check::new("pagefile", title, Status::Ok, "System managed: Windows grows it when the game needs more memory.")
            }
        }
        Some(Pagefile::Custom(mb)) if mb >= wanted_mb => {
            Check::new("pagefile", title, Status::Ok, format!("Custom, up to {} GB.", mb / 1024))
        }
        Some(Pagefile::Custom(mb)) => Check::new(
            "pagefile",
            title,
            Status::Bad,
            format!(
                "Custom and small (up to {} GB; commit limit ~{} GB). The game and shader compiler can crash with os error 1455 / 0xC0000409 when commit runs out.",
                mb / 1024,
                (ram_mb + mb) / 1024
            ),
        )
        .fix("Set to System Managed", true, true),
        Some(Pagefile::None) => Check::new("pagefile", title, Status::Bad, "Turned off. The game needs one: crashes with os error 1455 are likely.")
            .fix("Set to System Managed", true, true),
        None => Check::new("pagefile", title, Status::Info, "Could not be read."),
    }
}

fn check_gpu(facts: &Facts) -> Check {
    let title = "Graphics card";
    if facts.gpu.is_empty() {
        return Check::new("gpu", title, Status::Info, "Could not be read.");
    }
    let vram = format!("{} · {:.0} GB VRAM", facts.gpu, facts.vram_gb);
    match facts.vendor {
        0x10de => Check::new("gpu", title, Status::Ok, vram),
        0x1002 => Check::new(
            "gpu",
            title,
            Status::Ok,
            format!("{vram}. Native AMD DX12 support active (FSR 3.1 + RDNA shader & stability fixes)."),
        ),
        0x8086 => Check::new(
            "gpu",
            title,
            Status::Ok,
            format!("{vram}. Native Intel DX12 support active (XeSS SR & Frame Generation ready)."),
        ),
        _ => Check::new("gpu", title, Status::Ok, vram),
    }
}

fn check_driver(facts: &Facts) -> Option<Check> {
    let (major, minor) = facts.nvidia_driver?;
    let title = "NVIDIA driver";
    let detail = format!("Version {major}.{minor:02}.");
    Some(if (major, minor) >= MIN_NVIDIA_DRIVER {
        Check::new("driver", title, Status::Ok, detail)
    } else {
        Check::new(
            "driver",
            title,
            Status::Warn,
            format!("{detail} Older than {}.{:02}: update for DLSS 4 / Frame Generation and fewer driver resets.", MIN_NVIDIA_DRIVER.0, MIN_NVIDIA_DRIVER.1),
        )
        .fix("Get the latest driver", false, false)
    })
}

fn check_preset(facts: &Facts, console: &str, texture: &str) -> Option<Check> {
    let (want_console, want_texture) = recommended_preset(facts.vram_gb)?;
    let title = "Settings for your VRAM";
    let tex_ok = match want_texture {
        "default" => true,
        "1 level down" => matches!(texture, "1 level down" | "2 levels down"),
        _ => texture == want_texture,
    };
    let ok = console == want_console && tex_ok;
    let wanted = match want_texture {
        "default" => "Series S".to_owned(),
        "1 level down" => "Series S and Texture Detail −1 level (prevents VRAM spill on 6 GB cards)".to_owned(),
        _ => "Series S and Texture Detail −2 levels (fixes textures staying black or blurry on 4 GB cards)".to_owned(),
    };
    Some(if ok {
        Check::new("preset", title, Status::Ok, format!("Matches the recommendation for {:.0} GB: {wanted}.", facts.vram_gb))
    } else {
        Check::new("preset", title, Status::Warn, format!("Recommended for {:.0} GB: {wanted}.", facts.vram_gb))
            .fix("Apply recommended", false, false)
    })
}

fn check_nvprofile(facts: &Facts, exe: &Path, root: &Path) -> Option<Check> {
    if facts.vendor != 0x10de || !exe.is_file() {
        return None;
    }
    let title = "NVIDIA shader cache profile";
    let code = command(exe).current_dir(root).arg("nvprofile").status().ok()?.code();
    Some(match code {
        Some(0) => Check::new("nvprofile", title, Status::Ok, "The driver's shader heap is raised for reMono.exe (fewer 0x887A0005 device resets). Tip: keep NVIDIA Control Panel -> Shader Cache Size set to Unlimited."),
        Some(2) => Check::new("nvprofile", title, Status::Warn, "The driver's shader heap is at its default 512 MB: raises reMono.exe heap to 2 GB to avoid 0x887A0005 device resets (requires Administrator / UAC).")
            .fix("Apply NVIDIA profile", true, false),
        _ => Check::new("nvprofile", title, Status::Info, "Could not be checked."),
    })
}

fn defender_realtime_disabled() -> bool {
    const DEFENDER_POL: &str = r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender";
    const DEFENDER_RT: &str = r"HKLM\SOFTWARE\Microsoft\Windows Defender\Real-Time Protection";
    const DEFENDER_RT_POL: &str = r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender\Real-Time Protection";
    if reg_value(DEFENDER_POL, "DisableAntiSpyware").and_then(|d| dword(&d)) == Some(1)
        || reg_value(DEFENDER_RT, "DisableRealtimeMonitoring").and_then(|d| dword(&d)) == Some(1)
        || reg_value(DEFENDER_RT_POL, "DisableRealtimeMonitoring").and_then(|d| dword(&d)) == Some(1)
    {
        return true;
    }
    let out = run(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "try { (Get-MpComputerStatus).RealTimeProtectionEnabled } catch { 'ERR' }",
        ],
    )
    .unwrap_or_default();
    out.trim().eq_ignore_ascii_case("false")
}

fn parse_defender_exclusion_paths(raw: &str) -> Vec<String> {
    raw.lines()
        .map(|l| l.trim().trim_end_matches('\\').to_ascii_lowercase())
        // Windows 11 22H2–24H2 redacts un-elevated ExclusionPath to "N/A" or empty;
        // ignore redacted / non-path placeholders so the verified state fallback works.
        .filter(|l| l.contains(":\\") || l.starts_with("\\\\"))
        .collect()
}

fn check_defender_exclusion(root: &Path, game_dir: &Path) -> Check {
    let title = "Windows Defender exclusion";
    if defender_realtime_disabled() {
        return Check::new(
            "defender",
            title,
            Status::Ok,
            "Windows Defender Real-Time Protection is disabled — no antivirus overhead on the shader cache.",
        );
    }
    let out = run(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-MpPreference).ExclusionPath | ForEach-Object { $_ }",
        ],
    )
    .unwrap_or_default();
    let paths = parse_defender_exclusion_paths(&out);
    let root_norm = normalize_win_path(root);
    let game_norm = normalize_win_path(game_dir);
    let has_root = !root_norm.is_empty() && path_covered_by(&root_norm, &paths);
    let has_game = path_covered_by(&game_norm, &paths);
    if has_root && has_game {
        return Check::new(
            "defender",
            title,
            Status::Ok,
            "Windows Defender excludes the reMono and game folders (faster shader cache I/O & fewer loading stutters).",
        );
    }
    // Windows 11 22H2+ redacts `(Get-MpPreference).ExclusionPath` to empty for
    // un-elevated processes. Trust the local stamp written ONLY after our elevated
    // apply script verified those exact folders.
    if paths.is_empty() {
        let saved = load_pcsetup_state(root);
        if !root_norm.is_empty()
            && path_covered_by(&root_norm, &saved.defender_excluded_paths)
            && path_covered_by(&game_norm, &saved.defender_excluded_paths)
        {
            return Check::new(
                "defender",
                title,
                Status::Ok,
                "Windows Defender folder exclusions verified for reMono, cache, and game folder (faster shader cache I/O).",
            );
        }
    }
    Check::new(
        "defender",
        title,
        Status::Warn,
        "Real-time antivirus scanning of shader/pipeline files can slow loading and compilation. Add folder exclusions to Windows Defender (requires Administrator / UAC).",
    )
    .fix("Add Defender exclusion", true, false)
}

fn gpu_pref_value(exe: &Path) -> Option<String> {
    reg_value(GPU_PREFS_KEY, &exe.to_string_lossy())
}

fn check_gpu_preference(facts: &Facts, exe: &Path) -> Option<Check> {
    if facts.adapters < 2 || !exe.is_file() {
        return None;
    }
    let title = "GPU used by reMono.exe";
    Some(if gpu_pref_value(exe).is_some_and(|v| v.contains("GpuPreference=2")) {
        Check::new("gpupref", title, Status::Ok, "Set to High performance.")
    } else {
        Check::new(
            "gpupref",
            title,
            Status::Warn,
            "This PC has more than one GPU. Windows may run the game on the integrated one (very slow, or 0xC0000409 crashes).",
        )
        .fix("Use High performance GPU", false, false)
    })
}

fn check_hags(facts: &Facts) -> Option<Check> {
    if facts.vendor != 0x10de {
        return None;
    }
    let title = "Hardware-accelerated GPU scheduling";
    let mode = reg_value(GRAPHICS_KEY, "HwSchMode").and_then(|d| dword(&d));
    Some(match mode {
        Some(2) => Check::new("hags", title, Status::Ok, "On (needed for DLSS Frame Generation)."),
        // On Windows 11 (build >= 22000), HAGS is enabled by default when HwSchMode is not overridden in the registry.
        None if facts.win_build >= 22000 => Check::new(
            "hags",
            title,
            Status::Ok,
            "On by default on Windows 11 (needed for DLSS Frame Generation).",
        ),
        _ => Check::new("hags", title, Status::Warn, "Off: DLSS Frame Generation cannot run without it.").fix("Turn on", true, true),
    })
}

fn check_mesh_shaders(facts: &Facts) -> Option<Check> {
    if facts.gpu.is_empty() || facts.supports_mesh_shaders {
        return None;
    }
    Some(Check::new(
        "meshshaders",
        "Mesh Shader emulation active",
        Status::Info,
        format!(
            "{} uses compute shaders to render mesh geometry. This can increase GPU time and video memory use.",
            facts.gpu
        ),
    ))
}

fn check_rebar(facts: &Facts) -> Option<Check> {
    let detected_large = facts.rebar_bios_enabled == Some(true)
        || facts.rebar_bar_bytes.is_some_and(|b| b >= 512 * 1024 * 1024);
    if !facts.supports_rebar && !detected_large {
        // Show informational UEFI BAR1 guidance on Turing / RX 400-5000 (never GTX 1060).
        let gpu_l = facts.gpu.to_ascii_lowercase();
        let uefi_candidate = gpu_l.contains("gtx 16")
            || gpu_l.contains("rtx 20")
            || gpu_l.contains("rx 5")
            || gpu_l.contains("rx 4");
        if uefi_candidate && facts.rebar_bios_enabled == Some(false) {
            return Some(Check::new(
                "rebar",
                "Resizable BAR (BIOS)",
                Status::Info,
                "256 MB BAR1 detected. Desktop Turing/RX 400–5000 cards may benefit from UEFI BAR1 resize (not supported on GTX 1060; avoid on laptops due to RTD3 BSOD risk; disable Fast Startup & keep BitLocker recovery key handy).",
            ));
        }
        return None;
    }
    let enabled = detected_large || facts.rebar_bios_enabled?;
    let title = "Resizable BAR (BIOS)";
    let bar_label = facts
        .rebar_bar_bytes
        .map(|b| {
            let gb = b as f64 / (1u64 << 30) as f64;
            if b >= (1u64 << 30) {
                if facts.vram_gb > 0.0 && gb + 0.5 < facts.vram_gb {
                    format!("{gb:.0} GB BAR (Partial)")
                } else {
                    format!("{gb:.0} GB BAR (Full)")
                }
            } else {
                format!("{:.0} MB BAR", b as f64 / (1u64 << 20) as f64)
            }
        })
        .unwrap_or_else(|| if enabled { "Large BAR".into() } else { "256 MB BAR".into() });
    let high_vram = facts.vram_gb >= 11.5;
    Some(if enabled {
        if high_vram {
            Check::new(
                "rebar",
                title,
                Status::Ok,
                format!(
                    "Active in BIOS ({bar_label}). Unlocks reMono's ReBAR Direct Slab acceleration for higher FPS, lower CPU overhead, and lower VRAM usage."
                ),
            )
        } else {
            Check::new(
                "rebar",
                title,
                Status::Ok,
                format!(
                    "Active in BIOS ({bar_label}). Works fine with 6-core and 8-core+ CPUs. On 4–10 GB GPUs, reMono keeps Direct Slab off in Auto to preserve VRAM headroom."
                ),
            )
        }
    } else if facts.is_intel_arc {
        Check::new(
            "rebar",
            title,
            Status::Bad,
            format!(
                "Off in BIOS ({bar_label}). Intel Arc GPUs critically require 'Above 4G Decoding' + 'Resizable BAR' in BIOS — without it, FPS drops severely and stutters are heavy."
            ),
        )
    } else if high_vram {
        Check::new(
            "rebar",
            title,
            Status::Warn,
            format!(
                "Off in BIOS ({bar_label}). Enable 'Above 4G Decoding' + 'Resizable BAR' in your motherboard BIOS to unlock reMono's Direct GPU Upload Slab (+FPS, smoother 1% lows, lower CPU load)."
            ),
        )
    } else {
        Check::new(
            "rebar",
            title,
            Status::Info,
            format!(
                "Off in BIOS ({bar_label}). Optional on 6–10 GB GPUs (reMono keeps Direct Slab off in Auto to protect VRAM headroom; if your GPU is already near its VRAM limit, monitor Shared VRAM after enabling)."
            ),
        )
    })
}

fn check_game_files(game_dir: &Path) -> Check {
    let title = "Game files";
    if game_dir.as_os_str().is_empty() {
        return Check::new("gamefiles", title, Status::Info, "Choose the game folder in Settings → Game & Paths first.");
    }
    let mut missing: Vec<String> = Vec::new();
    if !game_dir.join("MicrosoftGame.config").is_file() {
        missing.push("MicrosoftGame.config".into());
    } else if crate::config::resolve_game_exe(game_dir).is_none() {
        missing.push("title executable declared in MicrosoftGame.config".into());
    }
    if missing.is_empty() {
        Check::new("gamefiles", title, Status::Ok, "Title manifest and executable are present.")
    } else {
        Check::new("gamefiles", title, Status::Bad, format!("Missing: {}. Verify your game folder.", missing.join(", ")))
    }
}

/// Summary of files inside `shader-replace/` compared against reMono's own shipped list.
#[derive(Debug, Default)]
pub struct ShaderPackAudit {
    pub remono_files: usize,
    pub foreign_files: Vec<PathBuf>,
    pub foreign_dxil: usize,
    pub has_foreign_marker: bool,
    pub is_source_tree: bool,
}

/// Resolves the active `shader-replace` directory the same way `process.rs` does.
pub fn resolve_shader_replace_dir(config: &Config, root: &Path) -> Option<PathBuf> {
    if !config.paths.shader_replace.as_os_str().is_empty() {
        return config.paths.shader_replace.is_dir().then(|| config.paths.shader_replace.clone());
    }
    let source_shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
    [root.join("shader-replace"), source_shaders]
        .into_iter()
        .find(|p| p.is_dir())
}

/// True only when `dir` is a developer checkout's `shaders/replace` source folder
/// (never a runtime `shader-replace/` install folder that happens to contain a stray `.hlsl`).
pub fn is_dev_source_tree(dir: &Path) -> bool {
    let ends_with_shaders_replace = dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("replace"))
        && dir
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("shaders"));
    ends_with_shaders_replace
        && dir
            .parent()
            .and_then(|p| p.parent())
            .is_some_and(|repo| repo.join("Cargo.toml").is_file())
}

/// Companion source/doc/backup extensions that must never sit in a runtime
/// `shader-replace/` folder (only compiled `.dxil` / `.views` / `.interface` belong there).
pub fn is_stray_shader_companion(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".hlsl", ".hlsli", ".md", ".txt", ".bak", ".pdb", ".orig", ".tmp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// Removes stray `.hlsl`/`.hlsli`/`.md`/`.txt`/`.bak`/`.pdb`/`.orig`/`.tmp`
/// files from a runtime `shader-replace/` folder (no-op on dev `shaders/replace`).
/// Returns the number of stray files removed.
pub fn clean_stray_shader_sources(dir: &Path) -> usize {
    if !dir.is_dir() || is_dev_source_tree(dir) {
        return 0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_stray_shader_companion(name) && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Audits `dir` for foreign shader-pack files (e.g. third-party packs
/// mixed into reMono's `shader-replace/`).
pub fn audit_shader_replace(dir: &Path) -> ShaderPackAudit {
    let mut audit = ShaderPackAudit::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return audit;
    };
    let files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    // Only treat the repo's own `shaders/replace` checkout as a source tree.
    if is_dev_source_tree(dir) {
        audit.is_source_tree = true;
        audit.remono_files = files.len();
        return audit;
    }
    for path in files {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if SHIPPED_SHADERS.binary_search(&lower.as_str()).is_ok() {
            audit.remono_files += 1;
        } else {
            if lower == ".shader-pack-version" {
                audit.has_foreign_marker = true;
            }
            if lower.ends_with(".dxil") {
                audit.foreign_dxil += 1;
            }
            audit.foreign_files.push(path);
        }
    }
    audit.foreign_files.sort();
    audit
}

fn check_shader_replace(config: &Config, root: &Path) -> Check {
    let title = "Shader replacements";
    let Some(dir) = resolve_shader_replace_dir(config, root) else {
        return Check::new(
            "shaders",
            title,
            Status::Bad,
            "Missing shader-replace folder next to reMono.exe. Extract the full reMono release archive (including shader-replace) into one folder.",
        );
    };
    let cleaned = clean_stray_shader_sources(&dir);
    let audit = audit_shader_replace(&dir);
    if !audit.foreign_files.is_empty() {
        let n = audit.foreign_files.len();
        let detail = if audit.has_foreign_marker {
            format!(
                "Found {n} foreign file(s) in shader-replace (third-party shader pack detected via .shader-pack-version). Foreign shader packs use a different layout and cause missing pipelines / a black 3D world."
            )
        } else if audit.foreign_dxil > 0 {
            format!(
                "Found {n} unrecognized file(s) in shader-replace ({} foreign .dxil). Mixing shader packs from other builds causes missing pipelines and a black 3D world.",
                audit.foreign_dxil
            )
        } else {
            format!(
                "Found {n} unrecognized extra file(s) in shader-replace. Clean them so only reMono's shipped shaders remain."
            )
        };
        let status = if audit.has_foreign_marker || audit.foreign_dxil > 0 {
            Status::Bad
        } else {
            Status::Warn
        };
        return Check::new("shaders", title, status, detail).fix("Remove foreign shaders", false, false);
    }
    if audit.remono_files == 0 && !audit.is_source_tree {
        return Check::new(
            "shaders",
            title,
            Status::Bad,
            "The shader-replace folder has no reMono shader files. Re-extract shader-replace from reMono-win64.zip.",
        );
    }
    let clean_note = if cleaned > 0 {
        format!(" (auto-cleaned {cleaned} stray source/doc file(s))")
    } else {
        String::new()
    };
    Check::new(
        "shaders",
        title,
        Status::Ok,
        format!("Clean ({} reMono shader files, no foreign shader packs){clean_note}.", audit.remono_files),
    )
}

/// Programs that remap controllers (and can swap or double buttons) and
/// overlays that hook the game's presentation.
const REMAPPERS: &[(&str, &str)] = &[
    ("ds4windows.exe", "DS4Windows"),
    ("dsx.exe", "DSX"),
    ("rewasd.exe", "reWASD"),
    ("rewasdengine.exe", "reWASD"),
    ("x360ce.exe", "x360ce"),
    ("joytokey.exe", "JoyToKey"),
    ("antimicrox.exe", "AntiMicroX"),
];

fn running(list: &[(&str, &'static str)], procs: &[String]) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = list.iter().filter(|(exe, _)| procs.iter().any(|p| p == exe)).map(|(_, n)| *n).collect();
    found.dedup();
    found
}

fn check_controllers(procs: &[String]) -> Check {
    let title = "Controller remappers";
    let found = running(REMAPPERS, procs);
    if found.is_empty() {
        Check::new(
            "remappers",
            title,
            Status::Ok,
            "None running. If buttons still feel swapped, turn off Steam Input for reMono and any third-party controller remap app.",
        )
    } else {
        Check::new(
            "remappers",
            title,
            Status::Warn,
            format!(
                "{} running: it can swap triggers and bumpers or send each button twice. Close it while playing (reMono reads Xbox, PlayStation and most pads directly).",
                found.join(", ")
            ),
        )
    }
}

fn check_overlays(procs: &[String]) -> Option<Check> {
    let has_rtss = procs.iter().any(|p| p == "rtss.exe");
    let has_ab = procs.iter().any(|p| p == "msiafterburner.exe");
    if has_rtss {
        let names = if has_ab {
            "RivaTuner Statistics Server (RTSS) + MSI Afterburner"
        } else {
            "RivaTuner Statistics Server (RTSS)"
        };
        Some(Check::new(
            "overlays",
            "Overlays",
            Status::Warn,
            format!(
                "{names} running: RTSS overlay hooks can crash Frame Generation or cost frames. Close RTSS (or set its Application Detection Level to None for reMono.exe); MSI Afterburner alone is safe and feeds live CPU temperature to reMono's F9 HUD."
            ),
        ))
    } else if has_ab {
        Some(Check::new(
            "overlays",
            "Overlays & Sensors",
            Status::Info,
            "MSI Afterburner running (without RTSS): safe for Frame Generation and automatically provides live CPU temperature to reMono's F9 Advanced HUD.",
        ))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Extended hardware & OS performance checks (Large Pages, RAM Dual-Channel/XMP,
// Storage NVMe/SSD/HDD/USB, Power Plan, VBS/HVCI) — 100% read-only / zero UAC.
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn has_lock_memory_privilege() -> Option<bool> {
    use windows::{
        Win32::{
            Foundation::{CloseHandle, HANDLE, LUID},
            Security::{
                GetTokenInformation, LookupPrivilegeValueW, SE_LOCK_MEMORY_NAME, TOKEN_PRIVILEGES,
                TOKEN_QUERY, TokenPrivileges,
            },
            System::Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return None;
        }
        let mut target = LUID::default();
        if LookupPrivilegeValueW(None, SE_LOCK_MEMORY_NAME, &mut target).is_err() {
            let _ = CloseHandle(token);
            return None;
        }
        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenPrivileges, None, 0, &mut needed);
        if needed == 0 {
            let _ = CloseHandle(token);
            return None;
        }
        let mut buf = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenPrivileges,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
        .is_ok();
        let _ = CloseHandle(token);
        if !ok || buf.len() < std::mem::size_of::<u32>() {
            return None;
        }
        let tp = &*(buf.as_ptr().cast::<TOKEN_PRIVILEGES>());
        let count = tp.PrivilegeCount as usize;
        let entries = std::slice::from_raw_parts(tp.Privileges.as_ptr(), count);
        let found = entries.iter().any(|p| p.Luid.LowPart == target.LowPart && p.Luid.HighPart == target.HighPart);
        Some(found)
    }
}

#[cfg(not(windows))]
fn has_lock_memory_privilege() -> Option<bool> {
    None
}

fn parse_whoami_sid(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split(',').map(|c| c.trim().trim_matches('"')).collect();
        if let Some(sid) = cols.last().copied().filter(|s| s.starts_with("S-1-")) {
            return Some(sid.to_owned());
        }
    }
    None
}

fn current_user_sid() -> Option<String> {
    let who = run("whoami.exe", &["/user", "/fo", "csv", "/nh"])?;
    parse_whoami_sid(&who)
}

fn check_large_pages(root: &Path) -> Check {
    let title = "Windows Large Pages (2 MiB)";
    match has_lock_memory_privilege() {
        Some(true) => {
            let mut saved = load_pcsetup_state(root);
            if saved.large_pages_granted_sid.take().is_some() {
                save_pcsetup_state(root, &saved);
            }
            Check::new(
                "largepages",
                title,
                Status::Ok,
                "Enabled (SeLockMemoryPrivilege granted). Reduces CPU TLB misses and unlocks 2 MiB page-table backing for reMono's allocator (+FPS and smoother 1% lows).",
            )
        }
        Some(false) => {
            let saved = load_pcsetup_state(root);
            if let Some(granted_sid) = saved.large_pages_granted_sid.as_deref()
                && current_user_sid().as_deref() == Some(granted_sid)
            {
                return Check::new(
                    "largepages",
                    title,
                    Status::Info,
                    "Granted to your Windows account (SeLockMemoryPrivilege) — restart or sign out of Windows for 2 MiB Large Pages to become active.",
                );
            }
            Check::new(
                "largepages",
                title,
                Status::Warn,
                "Not granted to your Windows account (SeLockMemoryPrivilege). Enabling 2 MiB Large Pages lowers TLB miss overhead in CPU-limited scenes (one UAC prompt + Windows restart/sign-out).",
            )
            .fix("Enable Large Pages", true, true)
        }
        None => Check::new("largepages", title, Status::Info, "Could not query token privileges."),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DimmInfo {
    size_mb: u64,
    speed_mt: u16,
    configured_mt: u16,
    mem_type: u8,
    device_locator: String,
    bank_locator: String,
}

impl DimmInfo {
    fn type_name(&self) -> &'static str {
        match self.mem_type {
            24 => "DDR3",
            26 => "DDR4",
            34 => "DDR5",
            29 | 30 => "LPDDR4",
            35 => "LPDDR5",
            _ => "RAM",
        }
    }

    fn effective_mt(&self) -> u16 {
        if self.configured_mt > 0 && self.configured_mt != 0xFFFF {
            self.configured_mt
        } else if self.speed_mt > 0 && self.speed_mt != 0xFFFF {
            self.speed_mt
        } else {
            0
        }
    }
}

fn smbios_string(strings: &[u8], idx: u8) -> String {
    if idx == 0 {
        return String::new();
    }
    strings
        .split(|&b| b == 0)
        .nth(usize::from(idx - 1))
        .map(|s| String::from_utf8_lossy(s).trim().to_owned())
        .unwrap_or_default()
}

/// Pure SMBIOS Type 17 (Memory Device) parser over raw `RSMB` firmware table bytes.
fn parse_smbios_type17(raw: &[u8]) -> Vec<DimmInfo> {
    if raw.len() < 8 {
        return Vec::new();
    }
    let table_len = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]) as usize;
    let table = raw.get(8..8 + table_len).unwrap_or(&raw[8..]);
    let mut dimms = Vec::new();
    let mut i = 0usize;
    while i + 4 <= table.len() {
        let kind = table[i];
        let len = table[i + 1] as usize;
        if len < 4 || i + len > table.len() {
            break;
        }
        let body = &table[i..i + len];
        let str_start = i + len;
        let mut str_end = str_start;
        while str_end + 1 < table.len() {
            if table[str_end] == 0 && table[str_end + 1] == 0 {
                break;
            }
            str_end += 1;
        }
        let strings = &table[str_start..str_end.min(table.len())];
        i = (str_end + 2).min(table.len());

        if kind == 127 {
            break;
        }
        if kind != 17 || body.len() < 0x17 {
            continue;
        }
        let raw_size = u16::from_le_bytes([body[0x0C], body[0x0D]]);
        let size_mb = if raw_size == 0 || raw_size == 0xFFFF {
            0
        } else if raw_size == 0x7FFF && body.len() >= 0x20 {
            u64::from(u32::from_le_bytes([body[0x1C], body[0x1D], body[0x1E], body[0x1F]]) & 0x7FFF_FFFF)
        } else if (raw_size & 0x8000) != 0 {
            u64::from(raw_size & 0x7FFF) / 1024
        } else {
            u64::from(raw_size)
        };
        if size_mb == 0 {
            continue;
        }
        let mem_type = body[0x12];
        let speed_mt = u16::from_le_bytes([body[0x15], body[0x16]]);
        let configured_mt = if body.len() >= 0x22 {
            u16::from_le_bytes([body[0x20], body[0x21]])
        } else {
            0
        };
        let device_locator = smbios_string(strings, body[0x10]);
        let bank_locator = smbios_string(strings, body[0x11]);
        dimms.push(DimmInfo {
            size_mb,
            speed_mt,
            configured_mt,
            mem_type,
            device_locator,
            bank_locator,
        });
    }
    dimms
}

#[cfg(windows)]
fn read_smbios_dimms() -> Vec<DimmInfo> {
    use windows::Win32::System::SystemInformation::{FIRMWARE_TABLE_PROVIDER, GetSystemFirmwareTable};
    const RSMB: FIRMWARE_TABLE_PROVIDER = FIRMWARE_TABLE_PROVIDER(0x5253_4D42);
    unsafe {
        let len = GetSystemFirmwareTable(RSMB, 0, None) as usize;
        if len < 8 || len > 4 * 1024 * 1024 {
            return Vec::new();
        }
        let mut buf = vec![0u8; len];
        let got = GetSystemFirmwareTable(RSMB, 0, Some(&mut buf)) as usize;
        if got < 8 {
            return Vec::new();
        }
        parse_smbios_type17(&buf[..got])
    }
}

#[cfg(not(windows))]
fn read_smbios_dimms() -> Vec<DimmInfo> {
    Vec::new()
}

fn channel_key(d: &DimmInfo) -> String {
    let raw = format!("{} {}", d.bank_locator, d.device_locator).to_ascii_uppercase();
    for pat in ["CHANNEL A", "CHANNEL B", "CHANNEL C", "CHANNEL D", "CH A", "CH B", "CH0", "CH1", "DIMM_A", "DIMM_B", "BANK 0", "BANK 2"] {
        if raw.contains(pat) {
            return pat.to_owned();
        }
    }
    if !d.bank_locator.is_empty() {
        return d.bank_locator.to_ascii_uppercase();
    }
    d.device_locator.to_ascii_uppercase()
}

fn evaluate_ram_dimms(dimms: &[DimmInfo]) -> Option<Check> {
    if dimms.is_empty() {
        return None;
    }
    let title = "RAM channels & speed (XMP/DOCP/EXPO)";
    let count = dimms.len();
    let kind = dimms[0].type_name();
    let per_stick_gb = dimms[0].size_mb / 1024;
    let uniform = dimms.iter().all(|d| d.size_mb == dimms[0].size_mb);
    let total_gb: u64 = dimms.iter().map(|d| d.size_mb).sum::<u64>() / 1024;
    let eff_mt = dimms.iter().map(DimmInfo::effective_mt).filter(|&m| m > 0).min().unwrap_or(0);
    let rated_mt = dimms
        .iter()
        .map(|d| d.speed_mt)
        .filter(|&m| m > 0 && m != 0xFFFF)
        .max()
        .unwrap_or(0);

    let layout = if uniform && per_stick_gb > 0 {
        format!("{count}x{per_stick_gb} GB {kind}")
    } else {
        format!("{count} sticks ({total_gb} GB {kind})")
    };
    let speed_str = if eff_mt > 0 { format!(" @ {eff_mt} MT/s") } else { String::new() };

    let mut channels: std::collections::HashSet<String> = dimms.iter().map(channel_key).collect();
    channels.retain(|c| !c.is_empty());
    let single_channel = count == 1 || (count == 2 && channels.len() == 1);

    let xmp_likely_off = match dimms[0].mem_type {
        26 => (eff_mt > 0 && rated_mt > eff_mt && eff_mt <= 2666) || (eff_mt > 0 && eff_mt <= 2133),
        34 => eff_mt > 0 && rated_mt > eff_mt && eff_mt <= 4800,
        _ => eff_mt > 0 && rated_mt > eff_mt && rated_mt - eff_mt >= 400,
    };

    if single_channel {
        let hint = if count == 1 {
            "Single-channel memory cuts memory bandwidth in half and severely bottlenecks CPU-bound FPS and 1% lows. Installing a second matched stick in Dual Channel is one of the highest-impact upgrades."
        } else {
            "Both sticks appear in the same memory channel (Single Channel). Check your motherboard manual (usually slots A2 + B2) to enable Dual Channel."
        };
        return Some(Check::new("ramconfig", title, Status::Warn, format!("{layout}{speed_str} — {hint}")));
    }
    if xmp_likely_off {
        let rated_note = if rated_mt > eff_mt {
            format!(" (modules rated {rated_mt} MT/s)")
        } else {
            " (JEDEC base clock)".to_owned()
        };
        return Some(Check::new(
            "ramconfig",
            title,
            Status::Warn,
            format!(
                "Dual Channel ({layout}{speed_str}{rated_note}). Enable XMP / DOCP / EXPO in your motherboard BIOS for higher CPU throughput and smoother 1% lows."
            ),
        ));
    }
    Some(Check::new(
        "ramconfig",
        title,
        Status::Ok,
        format!("Dual Channel active: {layout}{speed_str}."),
    ))
}

fn check_ram_config() -> Option<Check> {
    let dimms = read_smbios_dimms();
    evaluate_ram_dimms(&dimms)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DriveMedia {
    Nvme,
    SataSsd,
    Usb,
    Hdd,
    OtherSsd,
}

impl DriveMedia {
    fn label(self) -> &'static str {
        match self {
            Self::Nvme => "NVMe SSD",
            Self::SataSsd => "SATA SSD",
            Self::Usb => "External USB drive",
            Self::Hdd => "Mechanical HDD",
            Self::OtherSsd => "SSD",
        }
    }
}

#[cfg(windows)]
fn probe_drive_media(path: &Path) -> Option<(String, DriveMedia)> {
    use windows::{
        Win32::{
            Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
            System::{
                IO::DeviceIoControl,
                Ioctl::{
                    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY,
                    PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY,
                    StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
                },
            },
        },
        core::PCWSTR,
    };
    const BUS_TYPE_USB: i32 = 7;
    const BUS_TYPE_SATA: i32 = 11;
    const BUS_TYPE_NVME: i32 = 17;
    let comp = path.components().next()?.as_os_str().to_string_lossy();
    let letter = comp.trim_end_matches('\\');
    if letter.len() != 2 || !letter.ends_with(':') {
        return None;
    }
    let vol: Vec<u16> = format!(r"\\.\{letter}").encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let handle = CreateFileW(
            PCWSTR(vol.as_ptr()),
            0, // zero access: metadata-only query requires NO administrator rights
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .ok()?;
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut q = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut dev_buf = [0u8; 512];
        let mut returned = 0u32;
        let bus = if DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&q as *const STORAGE_PROPERTY_QUERY).cast()),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(dev_buf.as_mut_ptr().cast()),
            dev_buf.len() as u32,
            Some(&mut returned),
            None,
        )
        .is_ok()
            && (returned as usize) >= std::mem::size_of::<STORAGE_DEVICE_DESCRIPTOR>()
        {
            Some((&*(dev_buf.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>())).BusType.0)
        } else {
            None
        };

        q.PropertyId = StorageDeviceSeekPenaltyProperty;
        let mut sp = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        let mut sp_ret = 0u32;
        let seek_penalty = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&q as *const STORAGE_PROPERTY_QUERY).cast()),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some((&mut sp as *mut DEVICE_SEEK_PENALTY_DESCRIPTOR).cast()),
            std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            Some(&mut sp_ret),
            None,
        )
        .is_ok()
            && sp.IncursSeekPenalty;
        let _ = CloseHandle(handle);

        let media = if bus == Some(BUS_TYPE_USB) {
            DriveMedia::Usb
        } else if seek_penalty {
            DriveMedia::Hdd
        } else if bus == Some(BUS_TYPE_NVME) {
            DriveMedia::Nvme
        } else if bus == Some(BUS_TYPE_SATA) {
            DriveMedia::SataSsd
        } else {
            DriveMedia::OtherSsd
        };
        Some((letter.to_ascii_uppercase(), media))
    }
}

#[cfg(not(windows))]
fn probe_drive_media(_path: &Path) -> Option<(String, DriveMedia)> {
    None
}

fn check_storage(game_dir: &Path, cache_dir: &Path) -> Option<Check> {
    let title = "Game & cache storage";
    let mut probed: Vec<(String, &'static str, DriveMedia)> = Vec::new();
    if !game_dir.as_os_str().is_empty()
        && let Some((drv, media)) = probe_drive_media(game_dir)
    {
        probed.push((drv, "Game", media));
    }
    if !cache_dir.as_os_str().is_empty()
        && let Some((drv, media)) = probe_drive_media(cache_dir)
    {
        if !probed.iter().any(|(d, _, _)| d == &drv) {
            probed.push((drv, "Cache", media));
        }
    }
    if probed.is_empty() {
        return None;
    }
    let summary: String = probed
        .iter()
        .map(|(drv, role, m)| format!("{role} ({drv} {})", m.label()))
        .collect::<Vec<_>>()
        .join(" · ");
    if probed.iter().any(|(_, _, m)| *m == DriveMedia::Hdd) {
        Some(Check::new(
            "storage",
            title,
            Status::Bad,
            format!(
                "{summary}. Running from a mechanical HDD causes severe world-streaming hitches and very slow shader loading. Move to an NVMe or SATA SSD."
            ),
        ))
    } else if probed.iter().any(|(_, _, m)| *m == DriveMedia::Usb) {
        Some(Check::new(
            "storage",
            title,
            Status::Warn,
            format!(
                "{summary}. External USB storage adds latency and limits DirectStorage streaming bandwidth compared to an internal NVMe/SATA SSD."
            ),
        ))
    } else {
        Some(Check::new(
            "storage",
            title,
            Status::Ok,
            format!("{summary} — optimal for asset streaming and shader cache I/O."),
        ))
    }
}

const POWER_SAVER_GUID: u128 = 0xa1841308_3541_4fab_bc81_f71556f20b4a;
const BALANCED_GUID: u128 = 0x381b4222_f694_41f0_9685_ff5bb260df2e;
const HIGH_PERF_GUID: u128 = 0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c;
const ULTIMATE_PERF_GUID: u128 = 0xe9a42b02_d5df_448d_aa00_03f14749eb61;

#[cfg(windows)]
fn active_power_plan_u128() -> Option<u128> {
    use windows::Win32::{
        Foundation::{HLOCAL, LocalFree},
        System::Power::PowerGetActiveScheme,
    };
    unsafe {
        let mut ptr = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut ptr).is_err() || ptr.is_null() {
            return None;
        }
        let guid = (*ptr).to_u128();
        let _ = LocalFree(Some(HLOCAL(ptr.cast())));
        Some(guid)
    }
}

#[cfg(not(windows))]
fn active_power_plan_u128() -> Option<u128> {
    None
}

fn check_power_plan() -> Option<Check> {
    let guid = active_power_plan_u128()?;
    let title = "Windows power plan";
    Some(match guid {
        POWER_SAVER_GUID => Check::new(
            "powerplan",
            title,
            Status::Warn,
            "Power Saver is active: caps CPU boost clocks and significantly reduces FPS and 1% lows.",
        )
        .fix("Switch to Balanced", false, false),
        BALANCED_GUID => Check::new(
            "powerplan",
            title,
            Status::Ok,
            "Balanced (recommended on modern AMD Ryzen and Intel CPUs for full boost clocks and proper core parking).",
        ),
        HIGH_PERF_GUID => Check::new("powerplan", title, Status::Ok, "High Performance active."),
        ULTIMATE_PERF_GUID => Check::new("powerplan", title, Status::Ok, "Ultimate Performance active."),
        _ => Check::new("powerplan", title, Status::Ok, "Custom Windows power plan active."),
    })
}

#[cfg(windows)]
fn energy_saver_active() -> Option<(bool, bool)> {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    unsafe extern "system" {
        fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
    }
    let mut status = SystemPowerStatus {
        ac_line_status: 255,
        battery_flag: 255,
        battery_life_percent: 255,
        system_status_flag: 0,
        battery_life_time: u32::MAX,
        battery_full_life_time: u32::MAX,
    };
    // SAFETY: valid initialized SYSTEM_POWER_STATUS struct.
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return None;
    }
    Some((status.system_status_flag == 1, status.ac_line_status == 1))
}

#[cfg(not(windows))]
fn energy_saver_active() -> Option<(bool, bool)> {
    None
}

fn check_energy_saver() -> Option<Check> {
    let (active, on_ac) = energy_saver_active()?;
    if !active {
        return None;
    }
    let detail = if on_ac {
        "Windows Energy Saver is ON (even while plugged into AC power): throttles CPU boost and background scheduling, cutting FPS and 1% lows."
    } else {
        "Windows Energy Saver / Battery Saver is ON: throttles CPU boost and GPU clocks, cutting FPS and 1% lows."
    };
    Some(
        Check::new("energysaver", "Windows Energy Saver", Status::Warn, detail)
            .fix("Open Power Settings", false, false),
    )
}

fn check_vbs() -> Option<Check> {
    const HVCI_KEY: &str =
        r"HKLM\SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity";
    let enabled = reg_value(HVCI_KEY, "Enabled").and_then(|d| dword(&d));
    (enabled == Some(1)).then(|| {
        Check::new(
            "vbs",
            "Memory Integrity (VBS / HVCI)",
            Status::Info,
            "Active (Windows security feature). On CPU-limited PCs, VBS/HVCI adds ~3–5% virtualization overhead; leave on if you prefer maximum OS security.",
        )
    })
}

#[cfg(windows)]
fn free_gb(path: &Path) -> Option<f64> {
    let drive = path.components().next()?.as_os_str().to_string_lossy().into_owned();
    let text = run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", &format!("(Get-PSDrive '{}').Free", drive.trim_end_matches(':'))])?;
    text.trim().parse::<f64>().ok().map(|b| b / (1u64 << 30) as f64)
}

#[cfg(not(windows))]
fn free_gb(_path: &Path) -> Option<f64> {
    None
}

fn check_memory(facts: &Facts, cache_dir: &Path) -> Check {
    let title = "Memory and disk";
    let mut notes = Vec::new();
    let mut status = Status::Ok;
    if facts.ram_gb > 0.0 {
        if facts.ram_gb < 15.0 {
            status = Status::Warn;
            notes.push(format!("{:.0} GB RAM: 16 GB or more is needed; keep the pagefile System Managed and close other apps.", facts.ram_gb));
        } else if facts.ram_gb <= 18.0 {
            notes.push(format!("{:.0} GB RAM (keep Windows pagefile System Managed and close heavy browsers; reMono keeps world Preload off automatically to protect commit headroom).", facts.ram_gb));
        } else {
            notes.push(format!("{:.0} GB RAM.", facts.ram_gb));
        }
    }
    if let Some(free) = (!cache_dir.as_os_str().is_empty()).then(|| free_gb(cache_dir)).flatten() {
        if free < 20.0 {
            status = Status::Warn;
            notes.push(format!("Only {free:.0} GB free on the shader cache drive: keep at least 20 GB free."));
        } else {
            notes.push(format!("{free:.0} GB free on the shader cache drive."));
        }
    }
    Check::new("memory", title, status, notes.join(" "))
}

/// Every check, for the launcher's config and the settings it read.
pub fn run_checks(config: &Config, root: &Path, console: &str, texture: &str) -> Vec<Check> {
    let facts = facts();
    let procs = processes();
    let exe = &config.paths.larp_exe;
    let mut checks = vec![check_gpu(&facts)];
    checks.extend(check_mesh_shaders(&facts));
    checks.extend(check_driver(&facts));
    checks.extend(check_preset(&facts, console, texture));
    checks.push(check_pagefile(&facts));
    checks.push(check_large_pages(root));
    checks.extend(check_ram_config());
    checks.extend(check_storage(&config.paths.game_dir, &config.paths.cache_dir));
    checks.extend(check_power_plan());
    checks.extend(check_energy_saver());
    checks.extend(check_vbs());
    checks.extend(check_nvprofile(&facts, exe, root));
    checks.push(check_defender_exclusion(root, &config.paths.game_dir));
    checks.extend(check_gpu_preference(&facts, exe));
    checks.extend(check_hags(&facts));
    checks.extend(check_rebar(&facts));
    checks.push(check_game_files(&config.paths.game_dir));
    checks.push(check_shader_replace(config, root));
    checks.push(check_controllers(&procs));
    checks.extend(check_overlays(&procs));
    checks.push(check_memory(&facts, &config.paths.cache_dir));
    checks
}

/// Applies the system fix of check `id` (the preset is the frontend's).
pub fn apply(id: &str, config: &Config, root: &Path) -> Result<String> {
    let exe = &config.paths.larp_exe;
    match id {
        "pagefile" => {
            let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            elevated_powershell(&format!(
                "Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management' -Name PagingFiles -Type MultiString -Value '{drive}\\pagefile.sys 0 0'"
            ))?;
            Ok("Pagefile set to System Managed. Restart Windows to apply it.".into())
        }
        "hags" => {
            elevated_powershell(
                "Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers' -Name HwSchMode -Type DWord -Value 2",
            )?;
            Ok("Hardware-accelerated GPU scheduling turned on. Restart Windows to apply it.".into())
        }
        "nvprofile" => {
            let modern_exe = crate::engines::resolve_engine_exe(root, config, crate::engines::EngineKind::Modern);
            let modern_converted = crate::engines::effective_cache_dir(root, config, crate::engines::EngineKind::Modern)
                .join("remono-game.exe");
            let modern_pair = modern_exe.as_deref().map(|m| (m, modern_converted.as_path()));
            if crate::process::run_nvprofile_elevated(exe, root, modern_pair) {
                Ok("NVIDIA shader cache profile (2 GB) applied for reMono Legacy and Modern.".into())
            } else {
                bail!("The NVIDIA profile was not applied (administrator approval canceled or failed).")
            }
        }
        "defender" => {
            let mut folders = vec![root.to_path_buf()];
            if !config.paths.game_dir.as_os_str().is_empty() {
                folders.push(config.paths.game_dir.clone());
            }
            if !config.paths.cache_dir.as_os_str().is_empty() {
                folders.push(config.paths.cache_dir.clone());
            }
            let cmds: Vec<String> = folders
                .iter()
                .map(|p| format!("Add-MpPreference -ExclusionPath '{}'", p.to_string_lossy().replace('\'', "''")))
                .collect();
            elevated_powershell(&cmds.join("; "))?;
            let mut saved = load_pcsetup_state(root);
            for p in &folders {
                let norm = normalize_win_path(p);
                if !norm.is_empty() && !saved.defender_excluded_paths.contains(&norm) {
                    saved.defender_excluded_paths.push(norm);
                }
            }
            save_pcsetup_state(root, &saved);
            Ok("Windows Defender folder exclusions added for reMono, cache, and game folder.".into())
        }
        "gpupref" => {
            let status = command("reg.exe")
                .args(["add", GPU_PREFS_KEY, "/v", &exe.to_string_lossy(), "/t", "REG_SZ", "/d", "GpuPreference=2;", "/f"])
                .status()?;
            if !status.success() {
                bail!("Windows refused the GPU preference.");
            }
            Ok("reMono.exe now runs on the High performance GPU.".into())
        }
        "largepages" => {
            let sid = current_user_sid()
                .context("Could not query current Windows user SID via whoami.exe.")?;
            let script = format!(
                "$inf = Join-Path $env:TEMP ('remono_lp_' + [guid]::NewGuid().ToString('N') + '.inf'); \
                 $inf2 = Join-Path $env:TEMP ('remono_lp_chk_' + [guid]::NewGuid().ToString('N') + '.inf'); \
                 $sdb = Join-Path $env:TEMP ('remono_lp_' + [guid]::NewGuid().ToString('N') + '.sdb'); \
                 try {{ \
                   secedit /export /cfg $inf /areas USER_RIGHTS | Out-Null; \
                   if ($LASTEXITCODE -ne 0) {{ throw ('secedit /export failed with exit code ' + $LASTEXITCODE) }}; \
                   $txt = Get-Content -Raw -Path $inf; \
                   $tok = '*{sid}'; \
                   $usr = $env:USERNAME; \
                   $hasPriv = $txt -match ('(?mi)^SeLockMemoryPrivilege\\s*=[^\\r\\n]*(?:' + [regex]::Escape($tok) + '|(?<![A-Za-z0-9_\\\\-])' + [regex]::Escape($usr) + '(?![A-Za-z0-9_\\\\-]))'); \
                   if ($txt -match '(?m)^SeLockMemoryPrivilege\\s*=') {{ \
                     if (-not $hasPriv) {{ \
                       $txt = [regex]::Replace($txt, '(?m)^(SeLockMemoryPrivilege\\s*=[^\\r\\n]*)', ('$1,' + $tok)); \
                     }} \
                   }} elseif ($txt -match '(?m)^\\[Privilege Rights\\]\\r?\\n') {{ \
                     $txt = [regex]::Replace($txt, '(?m)^(\\[Privilege Rights\\]\\r?\\n)', ('$1SeLockMemoryPrivilege = ' + $tok + \"`r`n\"), 1); \
                   }} else {{ \
                     $txt = \"[Unicode]`r`nUnicode=yes`r`n[Privilege Rights]`r`nSeLockMemoryPrivilege = $tok`r`n[Version]`r`nsignature=`\"`$CHICAGO`$`\"`r`nRevision=1`r`n\"; \
                   }}; \
                   Set-Content -Path $inf -Value $txt -Encoding Unicode; \
                   secedit /configure /db $sdb /cfg $inf /areas USER_RIGHTS | Out-Null; \
                   if ($LASTEXITCODE -ne 0) {{ throw ('secedit /configure failed with exit code ' + $LASTEXITCODE) }}; \
                   secedit /export /cfg $inf2 /areas USER_RIGHTS | Out-Null; \
                   $verify = Get-Content -Raw -Path $inf2; \
                   if ($verify -notmatch ('(?mi)^SeLockMemoryPrivilege\\s*=[^\\r\\n]*(?:' + [regex]::Escape($tok) + '|(?<![A-Za-z0-9_\\\\-])' + [regex]::Escape($usr) + '(?![A-Za-z0-9_\\\\-]))')) {{ \
                     throw 'SeLockMemoryPrivilege verification failed after secedit /configure'; \
                   }}; \
                 }} finally {{ \
                   Remove-Item $inf,$inf2,$sdb -Force -ErrorAction SilentlyContinue; \
                 }}"
            );
            elevated_powershell(&script)?;
            let mut saved = load_pcsetup_state(root);
            saved.large_pages_granted_sid = Some(sid);
            save_pcsetup_state(root, &saved);
            Ok("2 MiB Large Pages (SeLockMemoryPrivilege) granted and verified. Restart or sign out of Windows for it to take effect.".into())
        }
        "powerplan" => {
            #[cfg(windows)]
            {
                use windows::{Win32::System::Power::PowerSetActiveScheme, core::GUID};
                let balanced = GUID::from_u128(BALANCED_GUID);
                // SAFETY: valid built-in Balanced power scheme GUID.
                let res = unsafe { PowerSetActiveScheme(None, Some(&balanced)) };
                if res.is_err() {
                    bail!("Windows refused switching the power plan to Balanced.");
                }
                Ok("Switched Windows power plan to Balanced.".into())
            }
            #[cfg(not(windows))]
            bail!("Power plan switching is only supported on Windows.")
        }
        "energysaver" => {
            #[cfg(windows)]
            {
                let _ = command("cmd.exe")
                    .args(["/C", "start", "", "ms-settings:powersleep"])
                    .spawn()
                    .context("Opening Windows Power & Battery Settings")?;
                Ok("Opened Windows Power & Battery Settings — turn off Energy Saver for full CPU boost.".into())
            }
            #[cfg(not(windows))]
            bail!("Windows Power Settings are only supported on Windows.")
        }
        "shaders" => {
            let dir = resolve_shader_replace_dir(config, root)
                .context("Could not find the shader-replace folder to clean.")?;
            let audit = audit_shader_replace(&dir);
            let mut removed = 0usize;
            for file in &audit.foreign_files {
                fs::remove_file(file)
                    .with_context(|| format!("Removing foreign shader file {}", file.display()))?;
                removed += 1;
            }
            if removed == 0 {
                Ok("shader-replace is already clean.".into())
            } else {
                Ok(format!(
                    "Removed {removed} foreign file(s) from shader-replace. Run Prepare Shaders once if needed."
                ))
            }
        }
        other => bail!("Nothing to apply for {other}"),
    }
}

// ---------------------------------------------------------------------------
// Saves from upstream
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSource {
    /// The `data` folder holding `<TitleId>\saves`.
    pub data_dir: PathBuf,
    pub label: String,
    /// Story save slots (`SARC*`).
    pub slots: usize,
    /// Newest save, seconds since 1970.
    pub newest: u64,
}

fn story_slots(saves: &Path) -> (usize, u64) {
    let mut slots = 0;
    let mut newest = 0;
    let Ok(profiles) = fs::read_dir(saves) else { return (0, 0) };
    for profile in profiles.flatten() {
        let Ok(titles) = fs::read_dir(profile.path()) else { continue };
        for title in titles.flatten() {
            let Ok(items) = fs::read_dir(title.path()) else { continue };
            for item in items.flatten() {
                if item.file_name().to_string_lossy().starts_with("SARC") {
                    slots += 1;
                    let time = item
                        .metadata()
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs());
                    newest = newest.max(time);
                }
            }
        }
    }
    (slots, newest)
}

/// upstream's data folders: `%LOCALAPPDATA%\larp\data`, the folders its
/// launchers keep beside `larp.exe` under `%LOCALAPPDATA%` (two levels), and
/// `extra` (a folder the user picked). reMono's own `current` is left out.
fn friendly_folder_label(path: &Path) -> String {
    let is_generic = |s: &str| {
        let lower = s.to_ascii_lowercase();
        lower == "data"
            || lower == "saves"
            || (s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    for anc in path.ancestors().take(4) {
        if let Some(name) = anc.file_name().and_then(|n| n.to_str())
            && !name.is_empty()
            && !is_generic(name)
        {
            return name.to_owned();
        }
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Pasta selecionada")
        .to_owned()
}

pub fn find_saves(current: &Path, extra: Option<&Path>) -> Vec<SaveSource> {
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        candidates.push((local.join("larp").join("data"), "upstream (AppData)".into()));
        for entry in fs::read_dir(&local).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !(name.contains("larp") || name.contains("remono")) {
                continue;
            }
            for sub in fs::read_dir(entry.path()).into_iter().flatten().flatten() {
                candidates.push((sub.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                for deeper in fs::read_dir(sub.path()).into_iter().flatten().flatten() {
                    candidates.push((deeper.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                }
            }
        }
    }
    if let Some(extra) = extra {
        let label = friendly_folder_label(extra);
        candidates.push((extra.to_owned(), label.clone()));
        candidates.push((extra.join("data"), label.clone()));
        if let Some(parent) = extra.parent() {
            candidates.push((parent.to_owned(), label.clone()));
            if let Some(grand) = parent.parent() {
                candidates.push((grand.to_owned(), label));
            }
        }
    }
    let current = fs::canonicalize(current).unwrap_or_else(|_| current.to_owned());
    let mut found: Vec<SaveSource> = Vec::new();
    for (dir, label) in candidates {
        let Some(title_id) = crate::config::discover_title_id_in_data(&dir) else {
            continue;
        };
        let saves = dir.join(&title_id).join("saves");
        if !saves.is_dir() {
            continue;
        }
        let canonical = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if canonical == current || found.iter().any(|f| fs::canonicalize(&f.data_dir).ok().as_ref() == Some(&canonical)) {
            continue;
        }
        let (slots, newest) = story_slots(&saves);
        if slots > 0 {
            found.push(SaveSource { data_dir: dir, label, slots, newest });
        }
    }
    found.sort_by(|a, b| b.newest.cmp(&a.newest));
    found
}

fn copy_tree(from: &Path, to: &Path) -> Result<u64> {
    fs::create_dir_all(to)?;
    let mut copied = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copied += copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// Copies the saves of `source` (a `data` folder) into reMono's `data_dir`,
/// after moving reMono's own saves to `saves-backup-<time>` beside them.
pub fn import_saves(source: &Path, data_dir: &Path) -> Result<String> {
    let source_id = crate::config::discover_title_id_in_data(source)
        .unwrap_or_else(|| crate::config::resolve_title_id(data_dir));
    let from = source.join(&source_id).join("saves");
    if !from.is_dir() {
        bail!("No saves in {}", source.display());
    }
    let target_id = crate::config::discover_title_id_in_data(data_dir).unwrap_or(source_id);
    let title = data_dir.join(&target_id);
    fs::create_dir_all(&title)?;
    let to = title.join("saves");
    let mut note = String::new();
    if to.exists() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let backup = title.join(format!("saves-backup-{stamp}"));
        fs::rename(&to, &backup).with_context(|| format!("Backing up {}", to.display()))?;
        note = format!(" Your previous reMono saves were kept in {}.", backup.display());
    }
    let copied = copy_tree(&from, &to).context("Copying the saves")?;
    Ok(format!("Imported {copied} save files.{note}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_follow_vram() {
        assert_eq!(recommended_preset(4.0), Some(("series-s", "2 levels down")));
        assert_eq!(recommended_preset(5.9), Some(("series-s", "1 level down")));
        assert_eq!(recommended_preset(8.0), Some(("series-s", "default")));
        assert_eq!(recommended_preset(10.0), Some(("series-s", "default")));
        assert_eq!(recommended_preset(12.0), None);
        assert_eq!(recommended_preset(0.0), None);
    }

    #[test]
    fn pagefile_values_are_read() {
        assert_eq!(parse_pagefile(r"?:\pagefile.sys"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 0 0"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 16 4096"), Pagefile::Custom(4096));
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 1024 2048\0D:\pagefile.sys 8192 32768"), Pagefile::Custom(32768));
        assert_eq!(parse_pagefile(""), Pagefile::None);
    }

    #[test]
    fn reg_query_output_is_parsed() {
        let text = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\...\\GraphicsDrivers\r\n    HwSchMode    REG_DWORD    0x2\r\n\r\n";
        assert_eq!(parse_reg_value(text, "HwSchMode").as_deref(), Some("0x2"));
        assert_eq!(dword("0x2"), Some(2));
        let text = "    C:\\Games\\reMono.exe    REG_SZ    GpuPreference=2;\r\n";
        assert_eq!(parse_reg_value(text, "C:\\Games\\reMono.exe").as_deref(), Some("GpuPreference=2;"));
    }

    #[test]
    fn nvidia_versions_come_from_the_umd_version() {
        // 32.0.15.7216
        let umd = (32u64 << 48) | (15 << 16) | 7216;
        assert_eq!(nvidia_version(umd), (572, 16));
        // 32.0.16.2147 → 621.47
        assert_eq!(nvidia_version((32u64 << 48) | (16 << 16) | 2147), (621, 47));
    }

    #[test]
    fn saves_import_keeps_a_backup() {
        const TEST_TITLE: &str = "1234ABCD";
        let temp = tempfile::tempdir().unwrap();
        let larp = temp.path().join("larp").join("data");
        let slot = larp.join(TEST_TITLE).join("saves").join("0009000000000001").join("t").join("SARC0001~x").join("v1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("0"), b"save").unwrap();
        let remono = temp.path().join("remono");
        let own = remono.join(TEST_TITLE).join("saves").join("old");
        fs::create_dir_all(&own).unwrap();

        let found = find_saves(&remono, Some(&larp));
        let matched = found.iter().find(|s| s.data_dir == larp).expect("expected extra save source");
        assert_eq!(matched.slots, 1);

        let message = import_saves(&larp, &remono).unwrap();
        assert!(message.contains("Imported 1"), "{message}");
        assert!(remono.join(TEST_TITLE).join("saves").join("0009000000000001").is_dir());
        let backups = fs::read_dir(remono.join(TEST_TITLE)).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("saves-backup-")).count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn shader_replace_audit_flags_and_removes_foreign_packs() {
        assert!(!SHIPPED_SHADERS.is_empty(), "build.rs should populate SHIPPED_SHADERS");
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("shader-replace");
        fs::create_dir_all(&dir).unwrap();
        let shipped = SHIPPED_SHADERS[0];
        fs::write(dir.join(shipped), b"remono").unwrap();

        let mut cfg = Config::default();
        cfg.paths.shader_replace = dir.clone();
        let clean = check_shader_replace(&cfg, temp.path());
        assert_eq!(clean.status, Status::Ok);
        assert!(clean.fix.is_none());

        fs::write(dir.join(".shader-pack-version"), b"1").unwrap();
        fs::write(dir.join("a53a7977fe762268.compute.dxil"), b"foreign").unwrap();
        let dirty = check_shader_replace(&cfg, temp.path());
        assert_eq!(dirty.status, Status::Bad);
        assert_eq!(dirty.fix, Some("Remove foreign shaders"));
        assert!(dirty.detail.contains("third-party"), "{}", dirty.detail);

        let msg = apply("shaders", &cfg, temp.path()).unwrap();
        assert!(msg.contains("Removed 2"), "{msg}");
        assert!(dir.join(shipped).is_file(), "reMono's shipped file must remain");
        assert!(!dir.join(".shader-pack-version").exists());
        assert!(!dir.join("a53a7977fe762268.compute.dxil").exists());

        let after = check_shader_replace(&cfg, temp.path());
        assert_eq!(after.status, Status::Ok);
    }

    #[test]
    fn rebar_check_distinguishes_vram_tiers_and_bios_state() {
        let mut f = Facts {
            gpu: "NVIDIA GeForce RTX 5070 Ti".into(),
            vram_gb: 16.0,
            supports_mesh_shaders: true,
            supports_rebar: true,
            rebar_bios_enabled: Some(true),
            rebar_bar_bytes: Some(16u64 << 30),
            ..Default::default()
        };
        let ok = check_rebar(&f).unwrap();
        assert_eq!(ok.status, Status::Ok);
        assert!(ok.detail.contains("16 GB BAR"), "{}", ok.detail);

        f.rebar_bios_enabled = Some(false);
        f.rebar_bar_bytes = Some(256u64 << 20);
        let warn = check_rebar(&f).unwrap();
        assert_eq!(warn.status, Status::Warn);
        assert!(warn.detail.contains("256 MB BAR"), "{}", warn.detail);

        f.vram_gb = 8.0;
        let info = check_rebar(&f).unwrap();
        assert_eq!(info.status, Status::Info);

        // Intel Arc critically needs ReBAR enabled in BIOS
        f.is_intel_arc = true;
        let arc_bad = check_rebar(&f).unwrap();
        assert_eq!(arc_bad.status, Status::Bad);

        // GPUs without ReBAR hardware (GTX 10/16, RTX 20, RX 5000) skip the BIOS ReBAR check
        f.supports_rebar = false;
        assert!(check_rebar(&f).is_none());

        // Native devices need no notice; emulation is informational.
        assert!(check_mesh_shaders(&f).is_none());
        f.gpu = "NVIDIA GeForce GTX 1060 6GB".into();
        f.supports_mesh_shaders = false;
        let notice = check_mesh_shaders(&f).unwrap();
        assert_eq!(notice.status, Status::Info);
    }

    #[test]
    fn smbios_type17_parser_detects_dual_channel_single_channel_and_xmp() {
        // Construct a synthetic RSMB buffer with two Type 17 structures (SMBIOS 2.7+ layout).
        let make_t17 = |size_mb: u32, mem_type: u8, speed: u16, cfg: u16, dev: &str, bank: &str| -> Vec<u8> {
            let mut b = vec![0u8; 0x22];
            b[0] = 17;
            b[1] = 0x22;
            if size_mb >= 0x7FFF {
                b[0x0C..0x0E].copy_from_slice(&0x7FFFu16.to_le_bytes());
                b[0x1C..0x20].copy_from_slice(&size_mb.to_le_bytes());
            } else {
                b[0x0C..0x0E].copy_from_slice(&(size_mb as u16).to_le_bytes());
            }
            b[0x10] = 1; // device_locator = string #1
            b[0x11] = 2; // bank_locator = string #2
            b[0x12] = mem_type;
            b[0x15..0x17].copy_from_slice(&speed.to_le_bytes());
            b[0x20..0x22].copy_from_slice(&cfg.to_le_bytes());
            b.extend_from_slice(dev.as_bytes());
            b.push(0);
            b.extend_from_slice(bank.as_bytes());
            b.push(0);
            b.push(0);
            b
        };
        let wrap = |table: Vec<u8>| -> Vec<u8> {
            let mut out = vec![0u8; 8];
            out[4..8].copy_from_slice(&(table.len() as u32).to_le_bytes());
            out.extend_from_slice(&table);
            out
        };

        // 2x32 GB DDR4-3200 Dual Channel -> OK
        let mut t = make_t17(32768, 26, 3200, 3200, "DIMM 1", "P0 CHANNEL A");
        t.extend(make_t17(32768, 26, 3200, 3200, "DIMM 1", "P0 CHANNEL B"));
        let dimms = parse_smbios_type17(&wrap(t));
        assert_eq!(dimms.len(), 2);
        let ok = evaluate_ram_dimms(&dimms).unwrap();
        assert_eq!(ok.status, Status::Ok);
        assert!(ok.detail.contains("2x32 GB DDR4 @ 3200 MT/s"), "{}", ok.detail);

        // 2x8 GB DDR4 rated 3200 running at 2133 -> Warn (XMP off)
        let mut t2 = make_t17(8192, 26, 3200, 2133, "DIMM A2", "CHANNEL A");
        t2.extend(make_t17(8192, 26, 3200, 2133, "DIMM B2", "CHANNEL B"));
        let xmp = evaluate_ram_dimms(&parse_smbios_type17(&wrap(t2))).unwrap();
        assert_eq!(xmp.status, Status::Warn);
        assert!(xmp.detail.contains("XMP"), "{}", xmp.detail);

        // 1x16 GB DDR4 -> Warn (Single Channel)
        let t1 = make_t17(16384, 26, 3200, 3200, "DIMM A2", "CHANNEL A");
        let sc = evaluate_ram_dimms(&parse_smbios_type17(&wrap(t1))).unwrap();
        assert_eq!(sc.status, Status::Warn);
        assert!(sc.detail.contains("Single-channel"), "{}", sc.detail);
    }

    #[cfg(windows)]
    #[test]
    fn live_host_pc_checks_read_cleanly_without_admin() {
        let lp = check_large_pages(Path::new("."));
        let ram = check_ram_config();
        let storage = check_storage(Path::new("C:\\"), Path::new("D:\\"));
        let pwr = check_power_plan();
        eprintln!("LIVE_PC_CHECK largepages={:?} | {}", lp.status, lp.detail);
        if let Some(c) = &ram {
            eprintln!("LIVE_PC_CHECK ramconfig={:?} | {}", c.status, c.detail);
        }
        if let Some(c) = &storage {
            eprintln!("LIVE_PC_CHECK storage={:?} | {}", c.status, c.detail);
        }
        if let Some(c) = &pwr {
            eprintln!("LIVE_PC_CHECK powerplan={:?} | {}", c.status, c.detail);
        }
        assert!(storage.is_some());
        assert!(pwr.is_some());
    }

    #[test]
    fn amd_gpu_reports_ok_without_dead_upstream_link_and_b64_utf16le_matches() {
        let facts = Facts { gpu: "AMD Radeon RX 5700".into(), vendor: 0x1002, vram_gb: 8.0, ..Facts::default() };
        let c = check_gpu(&facts);
        assert_eq!(c.status, Status::Ok);
        assert!(c.fix.is_none());
        // "hi" in UTF-16LE = [0x68, 0x00, 0x69, 0x00] -> "aABpAA=="
        assert_eq!(encode_powershell_utf16le_b64("hi"), "aABpAA==");
    }

    #[test]
    fn stray_shader_sources_are_cleaned_in_runtime_folder_but_never_in_dev_tree() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = temp.path().join("shader-replace");
        fs::create_dir_all(&runtime).unwrap();
        fs::write(runtime.join(SHIPPED_SHADERS[0]), b"dxil").unwrap();
        fs::write(runtime.join("stray.compute.hlsl"), b"// stray").unwrap();
        fs::write(runtime.join("README.md"), b"doc").unwrap();
        assert!(!is_dev_source_tree(&runtime));
        assert_eq!(clean_stray_shader_sources(&runtime), 2);
        assert!(runtime.join(SHIPPED_SHADERS[0]).is_file());
        assert!(!runtime.join("stray.compute.hlsl").exists());

        // Simulated repo checkout (`Cargo.toml` + `shaders/replace/*.hlsl`) is preserved untouched.
        fs::write(temp.path().join("Cargo.toml"), b"[workspace]\n").unwrap();
        let dev = temp.path().join("shaders").join("replace");
        fs::create_dir_all(&dev).unwrap();
        fs::write(dev.join("keep.compute.hlsl"), b"// src").unwrap();
        assert!(is_dev_source_tree(&dev));
        assert_eq!(clean_stray_shader_sources(&dev), 0);
        assert!(dev.join("keep.compute.hlsl").is_file());
    }

    #[test]
    fn whoami_sid_and_overlay_checks_behave_accurately() {
        let csv = "\"PC\\User\",\"S-1-5-21-1234567890-123456789-1234567890-1001\"\r\n";
        assert_eq!(
            parse_whoami_sid(csv).as_deref(),
            Some("S-1-5-21-1234567890-123456789-1234567890-1001")
        );
        let ab_only = check_overlays(&["msiafterburner.exe".to_owned()]).unwrap();
        assert_eq!(ab_only.status, Status::Info);
        let with_rtss = check_overlays(&["msiafterburner.exe".to_owned(), "rtss.exe".to_owned()]).unwrap();
        assert_eq!(with_rtss.status, Status::Warn);
        assert!(check_overlays(&["explorer.exe".to_owned()]).is_none());
    }

    #[test]
    fn defender_exclusion_parser_ignores_win11_na_and_keeps_valid_paths() {
        assert!(parse_defender_exclusion_paths("N/A\r\n").is_empty());
        assert!(parse_defender_exclusion_paths("   \nN/A\n").is_empty());
        let parsed = parse_defender_exclusion_paths(
            "N/A\r\nC:\\Users\\dev\\GTA\\reMono\\\r\n\\\\NAS\\Games\\GTA6\\\r\n",
        );
        assert_eq!(
            parsed,
            vec!["c:\\users\\dev\\gta\\remono", "\\\\nas\\games\\gta6"]
        );
        assert!(path_covered_by("c:\\users\\dev\\gta\\remono\\cache", &parsed));
    }
}
