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
use serde::Serialize;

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
/// `vram_gb` GB: Series S up to 10 GB, textures two levels down up to 6 GB
/// (suggested, never forced: the Setup tab applies it on request).
pub fn recommended_preset(vram_gb: f64) -> Option<(&'static str, &'static str)> {
    if vram_gb <= 0.0 {
        None
    } else if vram_gb < 7.0 {
        Some(("series-s", "2 levels down"))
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

/// Runs `script` in an elevated PowerShell (one UAC prompt) and waits for it.
fn elevated_powershell(script: &str) -> Result<()> {
    let inner = script.replace('\'', "''");
    let outer = format!(
        "$p = Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList '-NoProfile','-NonInteractive','-Command','{inner}'; exit $p.ExitCode"
    );
    let status = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &outer])
        .status()
        .context("Starting PowerShell")?;
    if !status.success() {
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
            Status::Warn,
            format!("{vram}. reMono is primarily tuned on NVIDIA DX12; AMD cards may need driver updates or separate shader builds."),
        )
        .fix("Open upstream releases", false, false),
        _ => Check::new("gpu", title, Status::Warn, format!("{vram}. reMono is primarily tuned on NVIDIA DX12.")),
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
    let ok = console == want_console && (want_texture == "default" || texture == want_texture);
    let wanted = if want_texture == "default" {
        "Series S".to_owned()
    } else {
        "Series S and Texture Detail −2 levels (fixes textures staying black or blurry on 6 GB cards)".to_owned()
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

fn check_defender_exclusion(root: &Path, game_dir: &Path) -> Check {
    let title = "Windows Defender exclusion";
    let root_str = root.to_string_lossy().to_ascii_lowercase();
    let game_str = game_dir.to_string_lossy().to_ascii_lowercase();
    let out = run(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-MpPreference).ExclusionPath -join \"`n\"",
        ],
    )
    .unwrap_or_default();
    let paths: Vec<String> = out
        .lines()
        .map(|l| l.trim().trim_end_matches('\\').to_ascii_lowercase())
        .filter(|l| !l.is_empty())
        .collect();
    let root_norm = root_str.trim_end_matches('\\');
    let game_norm = game_str.trim_end_matches('\\');
    let has_root = !root_norm.is_empty() && paths.iter().any(|p| root_norm == p || root_norm.starts_with(&format!("{p}\\")));
    let has_game = game_norm.is_empty() || paths.iter().any(|p| game_norm == p || game_norm.starts_with(&format!("{p}\\")));
    if has_root && has_game {
        Check::new(
            "defender",
            title,
            Status::Ok,
            "Windows Defender excludes the reMono and game folders (faster shader cache I/O & fewer loading stutters).",
        )
    } else {
        Check::new(
            "defender",
            title,
            Status::Warn,
            "Real-time antivirus scanning of ~350k shader/pipeline files can slow loading and compilation. Add folder exclusions to Windows Defender (requires Administrator / UAC).",
        )
        .fix("Add Defender exclusion", true, false)
    }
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
        "Hardware Mesh Shaders (DX12)",
        Status::Bad,
        format!(
            "{} does not support DirectX 12 Mesh Shaders / Shader Model 6.6 (missing on NVIDIA GTX 1000 Pascal and AMD RX 5000 RDNA 1). World 3D geometry cannot render on this GPU — minimum required is GTX 1650/1660 (Turing), RTX 20+, RX 6000+, or Intel Arc.",
            facts.gpu
        ),
    ))
}

fn check_rebar(facts: &Facts) -> Option<Check> {
    if !facts.supports_rebar {
        return None;
    }
    let enabled = facts.rebar_bios_enabled?;
    let title = "Resizable BAR (BIOS)";
    let bar_label = facts
        .rebar_bar_bytes
        .map(|b| {
            if b >= (1u64 << 30) {
                format!("{:.0} GB BAR", b as f64 / (1u64 << 30) as f64)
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
                    "Active in BIOS ({bar_label}). Works fine with 6-core and 8-core+ CPUs. On 6–10 GB GPUs, reMono keeps Direct Slab off in Auto to preserve VRAM headroom."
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

/// Audits `dir` for foreign shader-pack files (e.g. third-party or third-party packs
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
    // Dev checkouts pointing directly at `shaders/replace` contain `.hlsl` sources.
    if files.iter().any(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("hlsl"))) {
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
    let audit = audit_shader_replace(&dir);
    if !audit.foreign_files.is_empty() {
        let n = audit.foreign_files.len();
        let detail = if audit.has_foreign_marker {
            format!(
                "Found {n} foreign file(s) in shader-replace (third-party shader pack detected via .shader-pack-version). Foreign shader packs use a different layout and cause missing pipelines / a black 3D world."
            )
        } else if audit.foreign_dxil > 0 {
            format!(
                "Found {n} unrecognized file(s) in shader-replace ({} foreign .dxil). Mixing shader packs from other forks causes missing pipelines and a black 3D world.",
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
    Check::new(
        "shaders",
        title,
        Status::Ok,
        format!("Clean ({} reMono shader files, no foreign shader packs).", audit.remono_files),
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
const OVERLAYS: &[(&str, &str)] = &[("rtss.exe", "RivaTuner Statistics Server"), ("msiafterburner.exe", "MSI Afterburner")];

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
    let found = running(OVERLAYS, procs);
    (!found.is_empty()).then(|| {
        Check::new(
            "overlays",
            "Overlays",
            Status::Warn,
            format!("{} running: its overlay can crash Frame Generation or cost frames. Close it if you have problems.", found.join(", ")),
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
            if crate::process::run_nvprofile_elevated(exe, root) {
                Ok("NVIDIA shader cache profile applied for reMono.exe.".into())
            } else {
                bail!("The NVIDIA profile was not applied (administrator approval canceled or failed).")
            }
        }
        "defender" => {
            let mut cmds = vec![format!(
                "Add-MpPreference -ExclusionPath '{}'",
                root.to_string_lossy().replace('\'', "''")
            )];
            if !config.paths.game_dir.as_os_str().is_empty() {
                cmds.push(format!(
                    "Add-MpPreference -ExclusionPath '{}'",
                    config.paths.game_dir.to_string_lossy().replace('\'', "''")
                ));
            }
            if !config.paths.cache_dir.as_os_str().is_empty() {
                cmds.push(format!(
                    "Add-MpPreference -ExclusionPath '{}'",
                    config.paths.cache_dir.to_string_lossy().replace('\'', "''")
                ));
            }
            elevated_powershell(&cmds.join("; "))?;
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
        assert_eq!(recommended_preset(5.9), Some(("series-s", "2 levels down")));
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

        // Pascal / RDNA1 GPUs without Mesh Shaders emit a critical Bad check
        f.gpu = "NVIDIA GeForce GTX 1060 6GB".into();
        f.supports_mesh_shaders = false;
        let mesh_bad = check_mesh_shaders(&f).unwrap();
        assert_eq!(mesh_bad.status, Status::Bad);
    }
}
