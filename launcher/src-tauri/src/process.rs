use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::{
    config::{self, Config},
    settings::{self, DEFAULT, SETTINGS, Values},
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Play,
    Shaders,
    Profile,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Shaders => "Prepare Shaders",
            Self::Profile => "NVIDIA Shader Profile",
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    kind: Kind,
    active: bool,
    message: String,
    done: Option<u64>,
    total: Option<u64>,
    failed: bool,
}

#[derive(Serialize, Clone)]
pub struct Line {
    pub source: &'static str,
    pub text: String,
}

#[derive(Default)]
struct Active {
    kind: Option<Kind>,
    child: Option<Child>,
    cancelled: bool,
}

#[derive(Clone, Default)]
pub struct Runner {
    active: Arc<Mutex<Active>>,
}

pub fn command(path: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

pub(crate) fn ps_single_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(windows)]
pub(crate) fn run_nvprofile_elevated(
    exe: &Path,
    root: &Path,
    modern: Option<(&Path, &Path)>,
) -> bool {
    let mut inner = Vec::new();
    if exe.is_file() {
        inner.push(format!(
            "& {} nvprofile",
            ps_single_quote(&exe.to_string_lossy()),
        ));
    }
    if let Some((modern_exe, converted_exe)) = modern
        && modern_exe.is_file()
    {
        inner.push(format!(
            "& {} nv-profile --exe {} --mb 2048",
            ps_single_quote(&modern_exe.to_string_lossy()),
            ps_single_quote(&converted_exe.to_string_lossy()),
        ));
    }
    if inner.is_empty() {
        return false;
    }
    let body = inner.join("; ");
    let script = format!(
        "$p = Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-NonInteractive','-WindowStyle','Hidden','-Command',{}) -WorkingDirectory {} -Verb RunAs -Wait -PassThru; exit $p.ExitCode",
        ps_single_quote(&body),
        ps_single_quote(&root.to_string_lossy()),
    );
    command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .status()
        .is_ok_and(|s| s.success() || s.code() == Some(3))
}

#[cfg(not(windows))]
pub(crate) fn run_nvprofile_elevated(_exe: &Path, _root: &Path, _modern: Option<(&Path, &Path)>) -> bool {
    false
}

/// Warns in the launcher console before Play / Prepare Shaders when foreign
/// files (such as third-party or third-party shader packs) are mixed into
/// reMono's `shader-replace/` folder.
fn warn_foreign_shaders(config: &Config, root: &Path, output: &mut Output) {
    let Some(dir) = crate::pcsetup::resolve_shader_replace_dir(config, root) else {
        return;
    };
    let cleaned = crate::pcsetup::clean_stray_shader_sources(&dir);
    if cleaned > 0 {
        output.note(&format!(
            "Auto-cleaned {cleaned} stray source/doc file(s) from shader-replace (only compiled .dxil files belong there)."
        ));
    }
    let audit = crate::pcsetup::audit_shader_replace(&dir);
    if audit.foreign_files.is_empty() {
        return;
    }
    let marker = if audit.has_foreign_marker {
        " (third-party shader pack detected)"
    } else {
        ""
    };
    output.note(&format!(
        "Warning: found {} foreign file(s) in shader-replace{marker} — foreign shader packs can cause missing pipelines or a black 3D world. Open PC Setup -> Remove foreign shaders to clean it.",
        audit.foreign_files.len(),
    ));
}

/// Checks whether the NVIDIA driver shader-heap profile is registered for
/// `reMono.exe` without popping an unannounced UAC prompt. If elevation is
/// needed (exit code 2), logs a clear hint pointing the user to PC Setup.
fn check_nvprofile_hint(exe: &Path, root: &Path, output: &mut Output) {
    let is_nvidia = crate::hardware::detect()
        .gpu
        .is_some_and(|gpu| gpu.to_ascii_lowercase().contains("nvidia"));
    if !is_nvidia || !exe.is_file() {
        return;
    }
    let Ok(status) = command(exe).current_dir(root).arg("nvprofile").status() else {
        return;
    };
    if status.code() == Some(2) {
        output.note(
            "Note: NVIDIA shader heap profile (2 GB) is not applied yet for reMono.exe (requires Admin/UAC). Open PC Setup -> Apply NVIDIA Profile when ready.",
        );
    }
}

pub fn runtime_dir(exe: &Path) -> Result<PathBuf> {
    config::validate_path("larpExe", exe)?;
    Ok(exe
        .parent()
        .context("The LARP executable needs a parent directory")?
        .to_owned())
}

fn resolve_runtime_dir(root: &Path, game_dir: &Path, subdir: &str, marker: &str) -> Option<PathBuf> {
    [root.join(subdir), game_dir.join("bin").join(subdir)]
        .into_iter()
        .find(|dir| dir.join(marker).is_file())
}

fn resolve_mfg_unlocker(
    root: &Path,
    game_dir: &Path,
    launch: &config::LaunchOptions,
    streamline_present: bool,
) -> Result<Option<PathBuf>> {
    if !launch.use_mfg_unlocker || !streamline_present {
        return Ok(None);
    }
    if !launch.mfg_unlocker.as_os_str().is_empty() && launch.mfg_unlocker.is_file() {
        config::validate_path("mfgUnlocker", &launch.mfg_unlocker)?;
        return Ok(Some(launch.mfg_unlocker.clone()));
    }
    Ok([
        root.join("mfg").join("MFGUnlocker.dll"),
        game_dir.join("bin").join("mfg").join("MFGUnlocker.dll"),
    ]
    .into_iter()
    .find(|file| file.is_file()))
}

/// Ensures `D3D12\D3D12Core.dll` (Agility SDK) and `SDL3.dll` from `base` are present
/// beside `engines\legacy\reMono.exe`. Windows resolves `D3D12SDKPath = ".\\D3D12\\"`
/// strictly relative to the `.exe`'s directory, failing with `0x887E0003` otherwise.
pub(crate) fn ensure_legacy_runtime_links(base: &Path, exe_dir: &Path) {
    if base == exe_dir || !exe_dir.is_dir() {
        return;
    }
    let src_d3d12 = base.join("D3D12");
    if src_d3d12.is_dir() {
        let dst_d3d12 = exe_dir.join("D3D12");
        let _ = fs::create_dir_all(&dst_d3d12);
        for dll in ["D3D12Core.dll", "d3d12SDKLayers.dll"] {
            let src = src_d3d12.join(dll);
            let dst = dst_d3d12.join(dll);
            if src.is_file() && !dst.is_file() && fs::hard_link(&src, &dst).is_err() {
                let _ = fs::copy(&src, &dst);
            }
        }
    }
    let src_sdl = base.join("SDL3.dll");
    let dst_sdl = exe_dir.join("SDL3.dll");
    if src_sdl.is_file() && !dst_sdl.is_file() && fs::hard_link(&src_sdl, &dst_sdl).is_err() {
        let _ = fs::copy(&src_sdl, &dst_sdl);
    }
}

/// Marker file tracking reversible ANR + OptiScaler injection inside an engine directory.
const ANR_MARKER: &str = ".remono-anr-active.txt";

/// Safely injects (when `enable` is true) or cleanly removes (when `enable` is false)
/// the isolated `anr-optiscaler` proxy files (`dxgi.dll`, `OptiScaler.ini`, `OptiScaler` junction)
/// inside `target_dir`. Never touches native files when disabled or switching GPUs.
fn sync_anr_dir(
    base: &Path,
    anr_source: &Path,
    target_dir: &Path,
    enable: bool,
    is_rtx: bool,
) -> Result<()> {
    let marker = target_dir.join(ANR_MARKER);
    let dst_dxgi = target_dir.join("dxgi.dll");
    let dst_ini = target_dir.join("OptiScaler.ini");
    let dst_opti = target_dir.join("OptiScaler");

    if !enable {
        if marker.is_file() {
            let _ = fs::remove_file(&dst_dxgi);
            let _ = fs::remove_file(&dst_ini);
            if dst_opti.exists() {
                // `remove_dir` deletes a Windows junction without touching the target directory.
                if fs::remove_dir(&dst_opti).is_err() {
                    let _ = fs::remove_dir_all(&dst_opti);
                }
            }
            let _ = fs::remove_file(&marker);
        }
        return Ok(());
    }

    if !anr_source.join("dxgi.dll").is_file() || !target_dir.is_dir() {
        return Ok(());
    }
    let src_dxgi = anr_source.join("dxgi.dll");
    let src_ini = anr_source.join("OptiScaler.ini");
    let src_opti = anr_source.join("OptiScaler");

    let _ = fs::remove_file(&dst_dxgi);
    if fs::hard_link(&src_dxgi, &dst_dxgi).is_err() {
        fs::copy(&src_dxgi, &dst_dxgi)?;
    }
    if src_ini.is_file() {
        // Keep `Dxgi=false` + `StreamlineSpoofing=true` so reMono always sees the real
        // AMD/Intel GPU (preserving 100% shader cache & AMD workarounds) while Streamline
        // still receives the spoofed adapter for ANR `FGInput=nvngxfg`.
        // On non-RTX GPUs, switch `Dx12Upscaler=fsr31` + explicit `FfxDx12Path` to avoid
        // the `hkvkCreateInstance` Vulkan interop crash (`0xC0000005`) while keeping ANR FG 2x-6x.
        if let Ok(raw) = fs::read_to_string(&src_ini) {
            let mut patched = raw
                .replace("\nDxgi=auto", "\nDxgi=false")
                .replace("\r\nDxgi=auto", "\r\nDxgi=false")
                .replace("\nStreamlineSpoofing=auto", "\nStreamlineSpoofing=true")
                .replace("\r\nStreamlineSpoofing=auto", "\r\nStreamlineSpoofing=true");
            if !is_rtx {
                patched = patched
                    .replace(
                        "\nDx12Upscaler=Apex Neural Rendering",
                        "\nDx12Upscaler=fsr31",
                    )
                    .replace(
                        "\r\nDx12Upscaler=Apex Neural Rendering",
                        "\r\nDx12Upscaler=fsr31",
                    );
                let ffx_loader = base.join("fsr").join("amd_fidelityfx_loader_dx12.dll");
                if ffx_loader.is_file() {
                    let p = ffx_loader.to_string_lossy();
                    patched = patched
                        .replace("\nFfxDx12Path=auto", &format!("\nFfxDx12Path={p}"))
                        .replace("\r\nFfxDx12Path=auto", &format!("\r\nFfxDx12Path={p}"));
                }
            }
            let _ = fs::write(&dst_ini, patched);
        } else if !dst_ini.is_file() {
            let _ = fs::copy(&src_ini, &dst_ini);
        }
    }
    if src_opti.is_dir() && !dst_opti.exists() {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &dst_opti.to_string_lossy(),
                    &src_opti.to_string_lossy(),
                ])
                .creation_flags(0x0800_0000)
                .status();
            if status.is_err() || !dst_opti.exists() {
                let _ = fs::create_dir_all(&dst_opti);
            }
        }
    }
    let _ = fs::write(&marker, "anr-optiscaler-0.2.1\n");
    Ok(())
}

/// The MFG Unlocker's overlay settings, beside the working directory.
const MFG_UI_INI: &str = "RTX40MFG-UI.ini";

/// `text` (an `RTX40MFG-UI.ini`) with `[Overlay] FirstLaunchMenuShown=1`, so
/// the unlocker does not open its menu over the game on the first start, or
/// `None` when it already says so. Users still open it with its hotkey.
fn mfg_menu_marked_seen(text: &str) -> Option<String> {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut section = String::new();
    let mut overlay_end = None;
    for (i, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.to_ascii_lowercase();
            continue;
        }
        if section == "[overlay]" {
            overlay_end = Some(i + 1);
            if let Some((key, value)) = trimmed.split_once('=') {
                if key.trim().eq_ignore_ascii_case("FirstLaunchMenuShown") {
                    if value.trim() == "1" {
                        return None;
                    }
                    *line = "FirstLaunchMenuShown=1".to_owned();
                    return Some(lines.join("\r\n") + "\r\n");
                }
            }
        }
    }
    match overlay_end.or_else(|| lines.iter().position(|l| l.trim().eq_ignore_ascii_case("[overlay]")).map(|i| i + 1)) {
        Some(at) => lines.insert(at, "FirstLaunchMenuShown=1".to_owned()),
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[Overlay]".to_owned());
            lines.push("FirstLaunchMenuShown=1".to_owned());
        }
    }
    Some(lines.join("\r\n") + "\r\n")
}

fn overlay_theme_env(theme: &config::Theme) -> String {
    let mut parts = Vec::with_capacity(1 + theme.colors.len());
    parts.push(theme.preset.clone());
    for (key, value) in &theme.colors {
        parts.push(format!("{key}={value}"));
    }
    parts.join(";")
}

/// The `LARP_*` variables `prepare_command` sets (or leaves unset on purpose) from the
/// launcher's settings. The settings page's own launch keys (`SETTINGS` entries with an `env`,
/// such as `LARP_RESOLUTION`) are managed too, through [`is_managed_larp_env`].
const MANAGED_LARP_ENV_KEYS: &[&str] = &[
    "LARP_LOG",
    "LARP_GAME_DIR",
    "LARP_CACHE_DIR",
    "LARP_SHADER_REPLACE",
    "LARP_DATA_DIR",
    "LARP_ADAPTER",
    "LARP_SDL_PATH",
    "LARP_DLSS_PATH",
    "LARP_FSR_PATH",
    "LARP_XESS_PATH",
    "LARP_STREAMLINE_DIR",
    "LARP_MNK_BINDINGS",
    "LARP_OVERLAY_THEME",
    "LARP_XESS_FG",
    "LARP_MFG_UNLOCKER",
    "LARP_DLSS_PRESET",
    "LARP_DLSS_INT8",
    "LARP_DLSS_INT8_DIR",
    "LARP_OWNED",
    "LARP_RT",
    "LARP_RR_TOKSVIG",
    "LARP_VRS",
    "LARP_SUBRENDER_WORKERS",
    "LARP_LAZY_PIPELINES",
    "LARP_PRELOAD_NO_DEPTH",
    "LARP_PREWARM_TIER",
    "LARP_DEFERRED_DRAIN",
    "LARP_PERF_OVERLAY",
    "LARP_HOTKEY_MODIFIER",
    "LARP_RAM_TARGET_MB",
    "LARP_LOADING_ART",
    "LARP_PERF_CORNER",
    "LARP_PERF_MEM_UNIT",
    "LARP_PERF_GRAPH_STYLE",
    "LARP_ONE_QUEUE",
    "LARP_HEAP_SCATTER",
    "LARP_SEND_AS_PREPARED",
    "LARP_FRAME_LATENCY",
    "LARP_MESH_EMU",
    "LARP_MESH_EMU_MB",
    "LARP_NO_MODS",
    "LARP_MODS",
    "LARP_CARD_TIMES",
    "LARP_ULTRAWIDE",
    "LARP_NO_TEARING",
    "LARP_VSYNC",
    "LARP_ASYNC_COMPUTE",
    "LARP_AUDIO_ASYNC",
    "LARP_WEATHER_FIX",
    "LARP_DUALSENSE",
    "LARP_DS_SDL",
    "LARP_DS_TRIGGERS",
    "LARP_DS_HAPTICS",
    "LARP_HAPTICS_GAIN_DB",
    "LARP_DS_TRIGGER_STRENGTH",
    "LARP_DS_TRIGGER_RUMBLE",
    "LARP_DS_TOUCHPAD",
    "LARP_DS_LIGHTBAR",
    "LARP_MIP_BIAS",
    "LARP_DSTORAGE_CACHE_GB",
    "LARP_STREAM_TIMING",
    "LARP_LANGUAGE",
    "LARP_HEAP_DIRECT",
    "LARP_OBJECT_DIRECT",
    "LARP_LOW_VRAM_FG",
    "LARP_MODS_DIR",
    "LARP_MFG_UNLOCKER_DLL",
    "LARP_CONSOLE",
    "LARP_STREAM_BUDGET_MB",
    "LARP_CARD_BUDGET_MB",
    "LARP_FPS_LINE",
    "LARP_REMONO_HOME",
    "LARP_REMONO_RENDER_PREPARE",
];

/// A `LARP_*` variable (its name in upper case) the launcher owns: cleared before each launch
/// so a value from an earlier run or the launcher's own environment cannot leak into this one.
/// Any other `LARP_*` variable is a user's diagnostic or tuning override and passes through.
fn is_managed_larp_env(upper_name: &str) -> bool {
    MANAGED_LARP_ENV_KEYS.contains(&upper_name)
        || config::REMONO_OPT_KEYS.contains(&upper_name)
        || SETTINGS
            .iter()
            .filter_map(|def| def.env)
            .any(|key| key.eq_ignore_ascii_case(upper_name))
}

/// Background deferred shader drain (2 extra low-priority worker threads compiling the remaining
/// map catalog while playing) is great on 8C/16T+ systems with >= 20 GiB RAM, where those spare
/// threads sit idle. On 6C/12T CPUs (especially 8 MB L3 parts) or 16 GB RAM PCs, running background
/// DXIL->PSO compilation alongside gameplay spikes thin-thread waits (+10-25 ms) and triggers RAM
/// relief trims; disabling deferred drain there keeps gameplay threads and RAM free while on-demand
/// pipelines still compile smoothly when first seen.
pub fn should_enable_deferred_drain(logical_cores: usize, total_ram_bytes: Option<u64>) -> bool {
    const MIN_RAM_BYTES: u64 = 20 * (1u64 << 30);
    logical_cores >= 16 && total_ram_bytes.is_none_or(|b| b >= MIN_RAM_BYTES)
}

fn rebar_direct_enabled(mode: &str, rebar_recommended: bool) -> bool {
    match mode {
        "on" => true,
        "off" => false,
        _ => rebar_recommended,
    }
}

pub(crate) fn apply_mesh_options(child: &mut Command, launch: &config::LaunchOptions) {
    if launch.force_mesh_emulation {
        child.env("LARP_MESH_EMU", "1");
    }
    if let Some(size) = launch.mesh_ring_mb.filter(|size| (8..=512).contains(size)) {
        child.env("LARP_MESH_EMU_MB", size.to_string());
    }
}

fn prepare_modern_command(
    base: &Path,
    config: &Config,
    root: &Path,
    modern_exe: &Path,
    cache_dir: &Path,
    hw: &crate::hardware::Hardware,
) -> Result<Command> {
    let paths = &config.paths;
    config::validate_path("gameDir", &paths.game_dir)?;
    fs::create_dir_all(cache_dir).context("Creating the Modern cache directory")?;
    let data = config::data_dir(&paths.data_dir)?;
    fs::create_dir_all(&data).context("Creating the shared data directory")?;
    crate::engines::ensure_engine_runtime_links(base, modern_exe);
    crate::engines::ensure_engine_runtime_links(base, cache_dir);

    let mut child = command(modern_exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        match config.launch.process_priority.as_str() {
            "high" => {
                child.creation_flags(0x0800_0000 | 0x0000_0080);
            }
            "above-normal" => {
                child.creation_flags(0x0800_0000 | 0x0000_8000);
            }
            _ => {}
        }
    }
    child.current_dir(root);
    child
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if is_managed_larp_env(&name) {
            child.env_remove(key);
        }
    }

    let launch = &config.launch;
    child
        .env("LARP_LOG", "info")
        .env("NO_COLOR", "1")
        .env("LARP_GAME_DIR", &paths.game_dir)
        .env("LARP_CACHE_DIR", cache_dir)
        .env("LARP_DATA_DIR", &data)
        .env("LARP_CONSOLE", &launch.console)
        .env("LARP_RT", &launch.rt);

    if !launch.gpu_adapter.trim().is_empty() && !launch.gpu_adapter.eq_ignore_ascii_case("auto") {
        let token = hw
            .active_gpu_index
            .map(|i| format!("#{i}"))
            .unwrap_or_else(|| launch.gpu_adapter.trim().to_owned());
        child.env("LARP_ADAPTER", token);
    }

    if let Some(resolved_res) = resolve_output_resolution(
        &launch.resolution,
        launch.ultrawide,
        &launch.console,
        crate::hardware::desktop_resolution(),
    ) {
        child.env("LARP_RESOLUTION", resolved_res);
    }
    if launch.dlss_preset != DEFAULT {
        child.env("LARP_DLSS_PRESET", &launch.dlss_preset);
    }
    let perf_val = match launch.perf_overlay_mode.as_str() {
        "mini" | "mini-larp" => "mini-larp",
        "mini-remono" | "mini-reMono" => "mini-remono",
        "summary" => "summary",
        "full" | "detailed" => "1",
        "advanced" => "advanced",
        "off" if launch.perf_overlay => "1",
        _ => "0",
    };
    let theme_spec = if config.theme.colors.is_empty() {
        launch.overlay_theme.clone()
    } else {
        overlay_theme_env(&config.theme)
    };
    let rr_toksvig_val = match launch.rr_toksvig.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => "0",
        "0.5" | "soft" | "suave" => "0.5",
        _ => "1.0",
    };
    let vrs_val = match launch.vrs_mode.trim().to_ascii_lowercase().as_str() {
        "foveated" | "on" | "1" | "true" | "tier2" => "foveated",
        "off" | "0" | "false" | "no" => "off",
        _ => "auto",
    };
    child
        .env("LARP_PERF_OVERLAY", perf_val)
        .env("LARP_PERF_CORNER", &launch.perf_overlay_corner)
        .env("LARP_HOTKEY_MODIFIER", &launch.hotkey_modifier)
        .env("LARP_PERF_MEM_UNIT", &launch.perf_mem_unit)
        .env("LARP_PERF_GRAPH_STYLE", &launch.perf_graph_style)
        .env("LARP_OVERLAY_THEME", theme_spec)
        .env("LARP_LOADING_ART", if launch.loading_art { "1" } else { "0" })
        .env("LARP_RR_TOKSVIG", rr_toksvig_val)
        .env("LARP_VRS", vrs_val)
        .env("LARP_FPS_LINE", "0")
        .env("LARP_REMONO_HOME", root)
        .env("LARP_ULTRAWIDE", if launch.ultrawide { "1" } else { "0" })
        // Shader & pipeline preparation always happens inside reMono Launcher's Shaders tab,
        // and NVIDIA shader heap elevation is managed cleanly via PC Setup (no surprise UAC mid-boot).
        .env("LARP_REMONO_RENDER_PREPARE", "0")
        .env("LARP_NV_HEAP_OFFER", "0");
    if let Some(mb) = launch.stream_budget {
        child.env("LARP_STREAM_BUDGET_MB", mb.to_string());
    }
    if let Some(mb) = launch.card_budget {
        child.env("LARP_CARD_BUDGET_MB", mb.to_string());
    }

    if !launch.language.trim().is_empty() {
        child.env("LARP_LANGUAGE", launch.language.trim());
    }
    if !launch.allow_tearing {
        child.env("LARP_NO_TEARING", "1");
    }
    if launch.vsync {
        child.env("LARP_VSYNC", "1");
    }
    if let Some(cap) = launch.dstorage_cache_gb {
        child.env("LARP_DSTORAGE_CACHE_GB", cap.to_string());
    }
    if launch.no_mods {
        child.env("LARP_NO_MODS", "1");
    } else {
        let mods_dir = base.join("mods");
        if mods_dir.is_dir() {
            child.env("LARP_MODS_DIR", &mods_dir);
        }
    }
    let explicit_bindings = (!paths.bindings.as_os_str().is_empty() && paths.bindings.is_file())
        .then(|| paths.bindings.clone());
    if let Some(bindings) = explicit_bindings.or_else(|| {
        [base.join("bindings.ini"), paths.game_dir.join("bindings.ini"), data.join("bindings.ini")]
            .into_iter()
            .find(|p| p.is_file())
    }) {
        child.env("LARP_MNK_BINDINGS", bindings);
    }

    match launch.ps_driver_mode.as_str() {
        "off" => {
            child.env("LARP_DUALSENSE", "0");
        }
        "sdl" => {
            child.env("LARP_DS_SDL", "1");
        }
        _ => {}
    }
    match launch.ds_triggers_mode.as_str() {
        "off" => {
            child.env("LARP_DS_TRIGGERS", "0");
        }
        "on" => {
            child.env("LARP_DS_TRIGGERS", "1");
        }
        _ if !launch.ds_triggers => {
            child.env("LARP_DS_TRIGGERS", "0");
        }
        _ => {}
    }
    match launch.ds_haptics_mode.as_str() {
        "off" => {
            child.env("LARP_DS_HAPTICS", "0");
        }
        "on" => {
            child.env("LARP_DS_HAPTICS", "1");
        }
        _ if !launch.ds_haptics => {
            child.env("LARP_DS_HAPTICS", "0");
        }
        _ => {}
    }
    if let Some(db) = launch.haptics_gain_db {
        child.env("LARP_HAPTICS_GAIN_DB", db.to_string());
    }
    if let Some(streamline_dir) = resolve_runtime_dir(root, &paths.game_dir, "streamline", "sl.interposer.dll") {
        child.env("LARP_STREAMLINE_DIR", &streamline_dir);
        if let Ok(Some(mfg)) = resolve_mfg_unlocker(root, &paths.game_dir, launch, true) {
            child.env("LARP_MFG_UNLOCKER_DLL", mfg);
        }
    }
    for (key, &enabled) in &launch.remono_opt_overrides {
        if config::REMONO_OPT_KEYS.contains(&key.as_str()) {
            if enabled && matches!(key.as_str(), "LARP_REMONO_MIPS_BUDGET" | "LARP_TREE_FADE") {
                continue;
            }
            child.env(key, if enabled { "1" } else { "0" });
        }
    }

    let card_spec = crate::engines::modern_card_spec(hw);
    child
        .arg("run")
        .args(["--game-dir", &paths.game_dir.to_string_lossy()])
        .args(["--cache-dir", &cache_dir.to_string_lossy()])
        .args(["--data-dir", &data.to_string_lossy()])
        .args(["--runtime-dir", &root.to_string_lossy()])
        .args(["--card", &card_spec])
        .arg("--")
        .arg("-skipToIIS");
    Ok(child)
}

fn prepare_command(config: &Config, root: &Path, kind: Kind) -> Result<Command> {
    let paths = &config.paths;
    ensure!(
        !config::is_launcher_exe(&paths.larp_exe),
        "Executável reMono está apontando para o próprio launcher (reMono-Launcher.exe). Selecione reMono.exe em Configurações -> Avançado."
    );
    crate::engines::ensure_engine_runtime_links(root, &paths.larp_exe);
    let mut child = command(&paths.larp_exe);
    #[cfg(windows)]
    if kind == Kind::Play {
        use std::os::windows::process::CommandExt;
        match config.launch.process_priority.as_str() {
            "high" => {
                // CREATE_NO_WINDOW | HIGH_PRIORITY_CLASS
                child.creation_flags(0x0800_0000 | 0x0000_0080);
            }
            "above-normal" => {
                // CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS
                child.creation_flags(0x0800_0000 | 0x0000_8000);
            }
            _ => {}
        }
    }
    child.current_dir(root);
    child
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Clear only the launcher's own `LARP_*` keys: user diagnostic overrides pass through.
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if is_managed_larp_env(&name) {
            child.env_remove(key);
        }
    }
    child.env("LARP_LOG", "info").env("NO_COLOR", "1");
    if kind == Kind::Profile {
        return Ok(child);
    }

    config::validate_path("gameDir", &paths.game_dir)?;
    config::validate_path("cacheDir", &paths.cache_dir)?;
    config::validate_path("shaderReplace", &paths.shader_replace)?;

    fs::create_dir_all(&paths.cache_dir).context("Creating the shader cache directory")?;
    child
        .env("LARP_GAME_DIR", &paths.game_dir)
        .env("LARP_CACHE_DIR", &paths.cache_dir);
    let source_shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
    let shader_replace = if !paths.shader_replace.as_os_str().is_empty() {
        if !paths.shader_replace.is_dir() {
            anyhow::bail!(
                "A pasta shader-replace configurada não existe: {}. Extraia o pacote completo do reMono ou corrija em Configurações -> Avançado.",
                paths.shader_replace.display()
            );
        }
        Some(paths.shader_replace.clone())
    } else {
        [root.join("shader-replace"), source_shaders]
            .into_iter()
            .find(|path| path.is_dir())
    };
    let Some(dir) = shader_replace else {
        anyhow::bail!(
            "Pasta 'shader-replace' não encontrada ao lado do reMono.exe ({}). Extraia o pacote completo do reMono na mesma pasta.",
            root.join("shader-replace").display()
        );
    };
    child.env("LARP_SHADER_REPLACE", dir);
    if kind == Kind::Shaders {
        return Ok(child);
    }

    // `bindings.ini` is optional: only validate an explicit path when it actually exists;
    // if a stale path from another PC/drive is left over, gracefully fall back to local/default bindings.
    let explicit_bindings = if !paths.bindings.as_os_str().is_empty() && paths.bindings.is_file() {
        config::validate_path("bindings", &paths.bindings)?;
        Some(paths.bindings.clone())
    } else {
        None
    };
    let data = config::data_dir(&paths.data_dir)?;
    child.env("LARP_DATA_DIR", data);
    if let Some(sdl_dir) = [root.to_path_buf(), paths.game_dir.join("bin")]
        .into_iter()
        .find(|d| d.join("SDL3.dll").is_file())
    {
        child.env("LARP_SDL_PATH", sdl_dir);
    }
    let dlss_dir = resolve_runtime_dir(root, &paths.game_dir, "dlss", "nvngx_dlss.dll")
        .unwrap_or_else(|| root.join("dlss"));
    let fsr_dir = resolve_runtime_dir(
        root,
        &paths.game_dir,
        "fsr",
        "amd_fidelityfx_loader_dx12.dll",
    )
    .unwrap_or_else(|| root.join("fsr"));
    let xess_dir = resolve_runtime_dir(root, &paths.game_dir, "xess", "libxess.dll")
        .or_else(|| resolve_runtime_dir(root, &paths.game_dir, "xess", "libxess_fg.dll"))
        .unwrap_or_else(|| root.join("xess"));
    let streamline_dir =
        resolve_runtime_dir(root, &paths.game_dir, "streamline", "sl.interposer.dll");
    child
        .env("LARP_DLSS_PATH", dlss_dir)
        .env("LARP_FSR_PATH", fsr_dir)
        .env("LARP_XESS_PATH", &xess_dir);
    if let Some(ref dir) = streamline_dir {
        child.env("LARP_STREAMLINE_DIR", dir);
    }
    let bindings_file = if let Some(explicit) = explicit_bindings {
        Some(explicit)
    } else {
        let local_beside = root.join("bindings.ini");
        let candidate = paths.game_dir.join("bindings.ini");
        if local_beside.is_file() {
            Some(local_beside)
        } else if candidate.is_file() {
            Some(candidate)
        } else if crate::bindings::save(&candidate, crate::bindings::Bindings::default()).is_ok() {
            Some(candidate)
        } else {
            let fallback = paths.data_dir.join("bindings.ini");
            if fallback.is_file()
                || crate::bindings::save(&fallback, crate::bindings::Bindings::default()).is_ok()
            {
                Some(fallback)
            } else {
                None
            }
        }
    };
    if let Some(bindings) = bindings_file {
        child.env("LARP_MNK_BINDINGS", bindings);
    }
    let theme_spec = if config.theme.colors.is_empty() {
        config.launch.overlay_theme.clone()
    } else {
        overlay_theme_env(&config.theme)
    };
    child.env("LARP_OVERLAY_THEME", theme_spec);

    let launch = &config.launch;
    let saved_settings = crate::settings::load(&paths.data_dir).unwrap_or_default();
    let fg_setting = saved_settings
        .get("frame_generation")
        .map(|s| s.trim().to_ascii_lowercase());
    let fg_gen = saved_settings
        .get("frame_generator")
        .map(|s| s.trim().to_ascii_lowercase());
    let dlss_fg_requested = matches!(fg_setting.as_deref(), Some("2x" | "3x" | "4x" | "5x" | "6x"))
        && !matches!(fg_gen.as_deref(), Some("fsr" | "xess"));
    // XeSS FG is driven live from `settings.ini` (`frame_generator = xess` + `frame_generation`)
    // so users can toggle it in F10 without restarting; only attach MFG Unlocker for DLSS FG.
    if dlss_fg_requested {
        if let Some(mfg) =
            resolve_mfg_unlocker(root, &paths.game_dir, launch, streamline_dir.is_some())?
        {
            child.env("LARP_MFG_UNLOCKER", mfg);
            // reMono configures the unlocker automatically: keep its first-launch menu closed.
            let ini = root.join(MFG_UI_INI);
            let text = fs::read_to_string(&ini).unwrap_or_default();
            if let Some(seen) = mfg_menu_marked_seen(&text) {
                if let Err(error) = fs::write(&ini, seen) {
                    eprintln!("could not write {}: {error}", ini.display());
                }
            }
        }
    }
    // Always keep boot prewarm fast (~8k-10k essential pipelines). Enable silent background
    // deferred drain only on systems with >= 16 logical threads and >= 20 GiB RAM so 6C/12T
    // or 16 GB RAM PCs never suffer background compiler contention or RAM trims mid-gameplay.
    let hw = crate::hardware::detect();
    let deferred_drain = should_enable_deferred_drain(hw.logical_cores, hw.total_ram_bytes);
    child
        .env("LARP_PREWARM_TIER", "essential")
        .env("LARP_DEFERRED_DRAIN", if deferred_drain { "1" } else { "0" });
    if let Some(resolved_res) = resolve_output_resolution(
        &launch.resolution,
        launch.ultrawide,
        &launch.console,
        crate::hardware::desktop_resolution(),
    ) {
        let resolution = SETTINGS.iter().find(|def| def.key == "resolution").unwrap();
        child.env(resolution.env.unwrap(), resolved_res);
    }
    if launch.dlss_preset != DEFAULT {
        child.env("LARP_DLSS_PRESET", &launch.dlss_preset);
    }
    if launch.dlss_int8 != "off" {
        let dir = resolve_runtime_dir(root, &paths.game_dir, "dlss-int8", "dlssg_sm86.dll")
            .unwrap_or_else(|| root.join("dlss-int8"));
        child
            .env("LARP_DLSS_INT8", &launch.dlss_int8)
            .env("LARP_DLSS_INT8_DIR", dir);
    }
    let perf_val = match launch.perf_overlay_mode.as_str() {
        "mini" | "mini-larp" => "mini-larp",
        "mini-remono" | "mini-reMono" => "mini-remono",
        "summary" => "summary",
        "full" => "1",
        "advanced" => "advanced",
        "off" if launch.perf_overlay => "1",
        _ => "0",
    };

    let rr_toksvig_val = match launch.rr_toksvig.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => "0",
        "0.5" | "soft" | "suave" => "0.5",
        _ => "1.0",
    };
    let vrs_val = match launch.vrs_mode.trim().to_ascii_lowercase().as_str() {
        "foveated" | "on" | "1" | "true" | "tier2" => "foveated",
        "off" | "0" | "false" | "no" => "off",
        _ => "auto",
    };

    child
        .env("LARP_RT", &launch.rt)
        .env("LARP_RR_TOKSVIG", rr_toksvig_val)
        .env("LARP_VRS", vrs_val)
        .env(
            "LARP_LAZY_PIPELINES",
            if launch.lazy_pipelines { "1" } else { "0" },
        )
        .env("LARP_PRELOAD_NO_DEPTH", &launch.preload_no_depth)
        .env("LARP_PERF_OVERLAY", perf_val)
        .env("LARP_PERF_CORNER", &launch.perf_overlay_corner)
        .env("LARP_HOTKEY_MODIFIER", &launch.hotkey_modifier)
        .env("LARP_PERF_MEM_UNIT", &launch.perf_mem_unit)
        .env("LARP_PERF_GRAPH_STYLE", &launch.perf_graph_style)
        .env("LARP_ONE_QUEUE", if launch.one_queue { "1" } else { "0" })
        .env(
            "LARP_SEND_AS_PREPARED",
            if launch.send_as_prepared { "1" } else { "0" },
        )
        .env("LARP_ULTRAWIDE", if launch.ultrawide { "1" } else { "0" });
    if !launch.heap_scatter {
        child.env("LARP_HEAP_SCATTER", "0");
    }
    if launch.subrender_workers > 0 {
        child.env(
            "LARP_SUBRENDER_WORKERS",
            launch.subrender_workers.to_string(),
        );
    }
    if launch.frame_latency == 2 {
        child.env("LARP_FRAME_LATENCY", "2");
    }
    if launch.low_vram_fg {
        child.env("LARP_LOW_VRAM_FG", "1");
    }
    apply_mesh_options(&mut child, launch);
    child.env("LARP_LOADING_ART", if launch.loading_art { "1" } else { "0" });
    if !launch.language.trim().is_empty() {
        child.env("LARP_LANGUAGE", launch.language.trim());
    }
    if let Some(mb) = launch.ram_target_mb {
        child.env("LARP_RAM_TARGET_MB", mb.to_string());
    }
    if launch.no_mods {
        child.env("LARP_NO_MODS", "1");
    } else {
        let root_mods = root.join("mods");
        let mods_dir = if root_mods.is_dir() {
            Some(root_mods)
        } else {
            paths.larp_exe.parent().map(|d| d.join("mods")).filter(|d| d.is_dir())
        };
        if let Some(mods_dir) = mods_dir {
            child.env("LARP_MODS", &mods_dir);
        }
    }
    if launch.card_times {
        child.env("LARP_CARD_TIMES", "1");
    }
    if !launch.allow_tearing {
        child.env("LARP_NO_TEARING", "1");
    }
    if launch.vsync {
        child.env("LARP_VSYNC", "1");
    }
    if !launch.async_compute {
        child.env("LARP_ASYNC_COMPUTE", "0");
    }
    if !launch.audio_async {
        child.env("LARP_AUDIO_ASYNC", "0");
    }
    if launch.weather_fix {
        child.env("LARP_WEATHER_FIX", "1");
    }
    // PlayStation (PS4 DualShock / PS5 DualSense) controls:
    match launch.ps_driver_mode.as_str() {
        "off" => {
            child.env("LARP_DUALSENSE", "0");
        }
        "sdl" => {
            child.env("LARP_DS_SDL", "1");
        }
        _ => {}
    }
    match launch.ds_triggers_mode.as_str() {
        "off" => {
            child.env("LARP_DS_TRIGGERS", "0");
        }
        "on" => {
            child.env("LARP_DS_TRIGGERS", "1");
        }
        "test" => {
            child.env("LARP_DS_TRIGGERS", "2");
        }
        "demo" => {
            child.env("LARP_DS_TRIGGERS", "3");
        }
        _ if !launch.ds_triggers => {
            child.env("LARP_DS_TRIGGERS", "0");
        }
        _ => {}
    }
    match launch.ds_haptics_mode.as_str() {
        "off" => {
            child.env("LARP_DS_HAPTICS", "0");
        }
        "on" => {
            child.env("LARP_DS_HAPTICS", "1");
        }
        _ if !launch.ds_haptics => {
            child.env("LARP_DS_HAPTICS", "0");
        }
        _ => {}
    }
    if let Some(db) = launch.haptics_gain_db {
        child.env("LARP_HAPTICS_GAIN_DB", db.to_string());
    }
    if matches!(launch.ds_trigger_strength.as_str(), "strong" | "medium" | "weak" | "off") {
        child.env("LARP_DS_TRIGGER_STRENGTH", &launch.ds_trigger_strength);
    }
    if launch.ds_trigger_rumble == "wall" {
        child.env("LARP_DS_TRIGGER_RUMBLE", "wall");
    }
    if matches!(launch.ds_touchpad.as_str(), "split" | "map" | "off") {
        child.env("LARP_DS_TOUCHPAD", &launch.ds_touchpad);
    }
    if launch.ds_lightbar != "dynamic" && !launch.ds_lightbar.is_empty() {
        child.env("LARP_DS_LIGHTBAR", &launch.ds_lightbar);
    }
    if let Some(bias) = launch.mip_bias {
        child.env("LARP_MIP_BIAS", bias.to_string());
    }
    if let Some(cap) = launch.dstorage_cache_gb {
        child.env("LARP_DSTORAGE_CACHE_GB", cap.to_string());
    }
    if launch.diagnostic_capture {
        child.env("LARP_STREAM_TIMING", "1");
    }

    if !launch.gpu_adapter.trim().is_empty() && !launch.gpu_adapter.eq_ignore_ascii_case("auto") {
        let hw_sel = crate::hardware::detect_for_adapter(&launch.gpu_adapter);
        let token = hw_sel
            .active_gpu_index
            .map(|i| format!("#{i}"))
            .unwrap_or_else(|| launch.gpu_adapter.trim().to_owned());
        child.env("LARP_ADAPTER", token);
    }
    // reMono Optimizations: ReBAR Direct Slab (`LARP_HEAP_DIRECT` + `LARP_OBJECT_DIRECT`)
    // and per-flag `LARP_REMONO_*` overrides.
    let rebar_on = rebar_direct_enabled(
        &launch.rebar_direct_mode,
        crate::hardware::detect_for_adapter(&launch.gpu_adapter).rebar_recommended,
    );
    if rebar_on {
        child
            .env("LARP_HEAP_DIRECT", "1")
            .env("LARP_OBJECT_DIRECT", "1");
        if !launch.remono_opt_overrides.contains_key("LARP_REMONO_OBJECT_DIRECT_SLAB") {
            child.env("LARP_REMONO_OBJECT_DIRECT_SLAB", "1");
        }
    } else if launch.rebar_direct_mode == "off" {
        child
            .env("LARP_HEAP_DIRECT", "0")
            .env("LARP_OBJECT_DIRECT", "0");
    }
    for (key, &enabled) in &launch.remono_opt_overrides {
        if config::REMONO_OPT_KEYS.contains(&key.as_str()) {
            // Numeric budget flags use their engine-tuned default (256 / 10m) when enabled;
            // only emit "0" to disable them so we never accidentally throttle them to 1 op.
            if enabled && matches!(key.as_str(), "LARP_REMONO_MIPS_BUDGET" | "LARP_TREE_FADE") {
                continue;
            }
            child.env(key, if enabled { "1" } else { "0" });
        }
    }

    let game_exe = config::resolve_game_exe(&paths.game_dir)
        .context("Select the folder containing MicrosoftGame.config and the title executable")?;
    child
        .arg("run")
        .arg(game_exe)
        .arg("--execute")
        .args(["--console", &launch.console]);
    for (flag, value) in [
        ("--stream-budget", launch.stream_budget),
        ("--card-budget", launch.card_budget),
    ] {
        if let Some(value) = value {
            child.arg(flag).arg(value.to_string());
        }
    }
    child.arg("--").arg("-skipToIIS");
    Ok(child)
}

fn progress(text: &str) -> Option<(u64, u64)> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("PROGRESS ") {
        let (done, total) = rest.split_whitespace().next()?.split_once('/')?;
        let (done, total): (u64, u64) = (done.parse().ok()?, total.parse().ok()?);
        return (total > 0).then_some((done.min(total), total));
    }
    if let Some(rest) = text.strip_prefix("programs ") {
        let (done, total) = rest.trim().split_once(" translated of ")?;
        let (done, total): (u64, u64) = (
            done.parse().ok()?,
            total.split_whitespace().next()?.parse().ok()?,
        );
        return (total > 0).then_some((done.min(total), total));
    }
    None
}

fn read_lines(stream: impl Read, source: &'static str, output: mpsc::Sender<Line>) {
    let mut reader = BufReader::new(stream);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&bytes)
                    .trim_end_matches(['\n', '\r'])
                    .to_owned();
                if output.send(Line { source, text }).is_err() {
                    break;
                }
            }
            Err(error) => {
                let _ = output.send(Line {
                    source,
                    text: format!("Reading process output: {error}"),
                });
                break;
            }
        }
    }
}

struct RunReport {
    exit: ExitStatus,
    unknown_prepare: bool,
    compatibility_mode: bool,
    /// The first Rust panic reMono printed (`panicked at <file>:<line>`), if any.
    panic: Option<String>,
    /// reMono's own crash report lines (`larp: unhandled exception …` and the
    /// `title said:` lines after it), when the run ended on a fault.
    fault: Vec<String>,
}

struct Output {
    app: AppHandle,
    log: Option<File>,
    session_log: Option<File>,
    status: Status,
}

impl Output {
    fn message(&mut self, message: impl Into<String>) {
        self.status.message = message.into();
        let _ = self.app.emit("process-status", &self.status);
    }

    fn lines(&mut self, lines: &[Line]) {
        for line in lines {
            if let Some(file) = self.log.as_mut() {
                let _ = writeln!(file, "[{}] {}", line.source, line.text);
            }
            if let Some(file) = self.session_log.as_mut() {
                let _ = writeln!(file, "[{}] {}", line.source, line.text);
            }
        }
        let _ = self.app.emit("process-log", lines);
    }

    fn note(&mut self, text: impl Into<String>) {
        self.lines(&[Line {
            source: "launcher",
            text: text.into(),
        }]);
    }
}

impl Runner {
    pub fn busy(&self) -> bool {
        self.active.lock().unwrap().kind.is_some()
    }

    pub fn stop(&self) -> Result<()> {
        let mut active = self.active.lock().unwrap();
        if active.kind.is_some() {
            active.cancelled = true;
            if let Some(child) = active.child.as_mut()
                && child.try_wait()?.is_none()
            {
                let pid = child.id();
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    // Kill the entire process tree (`/T`) so `reMono-modern.exe` also terminates
                    // its child game process (`remono-game.exe`) instead of leaving it orphaned.
                    let _ = std::process::Command::new("taskkill")
                        .args(["/PID", &pid.to_string(), "/T", "/F"])
                        .creation_flags(0x0800_0000)
                        .status();
                }
                let _ = child.kill();
            }
        }
        Ok(())
    }

    pub fn start(
        &self,
        app: AppHandle,
        base: &Path,
        config: Config,
        kind: Kind,
        changes: Values,
    ) -> Result<()> {
        let mut active = self.active.lock().unwrap();
        ensure!(active.kind.is_none(), "An operation is already running");
        config.validate()?;
        let hw = crate::hardware::detect_for_adapter(&config.launch.gpu_adapter);
        let inv = crate::engines::detect_inventory(base, &config, &hw);
        let use_modern = kind == Kind::Play && inv.effective == crate::engines::EngineKind::Modern;
        let anr_source_dir = base.join("anr-optiscaler");
        let anr_enabled = kind == Kind::Play
            && config.launch.use_anr_optiscaler
            && anr_source_dir.join("dxgi.dll").is_file();
        let modern_anr_dir = inv.modern.cache_dir.clone();
        let legacy_anr_dir = inv
            .legacy
            .exe_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        if kind == Kind::Play {
            // Always clean stale ANR injection on the inactive engine (and on both when ANR is off)
            // so switching back to DLSS/FSR/XeSS or upgrading to an RTX GPU leaves zero proxy DLLs.
            let _ = sync_anr_dir(base, &anr_source_dir, &modern_anr_dir, anr_enabled && use_modern, hw.supports_dlss);
            if let Some(ref leg_dir) = legacy_anr_dir {
                let _ = sync_anr_dir(base, &anr_source_dir, leg_dir, anr_enabled && !use_modern, hw.supports_dlss);
            }
        }
        let (root, mut first, launch_exe_label) = if use_modern {
            let modern_exe = inv
                .modern
                .exe_path
                .clone()
                .context("Motor Modern não instalado (engines\\modern\\reMono-modern.exe ausente).")?;
            let root = base.to_path_buf();
            let cmd = prepare_modern_command(base, &config, &root, &modern_exe, &inv.modern.cache_dir, &hw)?;
            (root, cmd, modern_exe)
        } else {
            let mut effective_cfg = config.clone();
            if let Some(ref leg_exe) = inv.legacy.exe_path {
                effective_cfg.paths.larp_exe = leg_exe.clone();
            }
            effective_cfg.paths.cache_dir = inv.legacy.cache_dir.clone();
            let root = if effective_cfg
                .paths
                .larp_exe
                .parent()
                .and_then(Path::file_name)
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("legacy"))
            {
                base.to_path_buf()
            } else {
                runtime_dir(&effective_cfg.paths.larp_exe)?
            };
            let cmd = if let Some(exe_dir) = effective_cfg.paths.larp_exe.parent() {
                ensure_legacy_runtime_links(base, exe_dir);
                prepare_command(&effective_cfg, &root, kind)?
            } else {
                prepare_command(&effective_cfg, &root, kind)?
            };
            let label = effective_cfg.paths.larp_exe.clone();
            (root, cmd, label)
        };
        if kind == Kind::Play {
            let mut effective_changes = changes.clone();
            if anr_enabled {
                // Both Legacy (`settings.ini`) and Modern (`LARP_*` env) need DLSS selected so
                // ANR + OptiScaler can intercept the DLSS / Streamline (`nvngxfg`) hooks.
                effective_changes.insert("upscaler".into(), "dlss".into());
                effective_changes.insert("frame_generator".into(), "dlss".into());
                first.env("LARP_UPSCALER", "dlss");
                first.env("LARP_FRAME_GENERATOR", "dlss");
                first.env("LARP_STREAMLINE_ANY_VENDOR", "1");
                if use_modern {
                    first.env("LARP_FG_BACKEND", "streamline");
                }
            }
            settings::save(&config.paths.data_dir, &effective_changes)?;
        }
        let write_disk_logs = kind != Kind::Play
            || config.launch.keep_gameplay_logs
            || config.launch.diagnostic_capture;
        if kind == Kind::Play {
            prune_old_logs(base);
        }
        let mut diag_session_dir: Option<PathBuf> = None;
        let mut ftbin_path: Option<PathBuf> = None;
        let play_stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let (log, session_log) = if write_disk_logs {
            let logs = base.join("logs");
            fs::create_dir_all(&logs)?;
            let main_log = OpenOptions::new()
                .create(true)
                .append(true)
                .open(logs.join("launcher.log"))?;
            let sess = if kind == Kind::Play {
                let sessions_dir = logs.join("sessions");
                fs::create_dir_all(&sessions_dir)?;
                if config.launch.diagnostic_capture {
                    let sdir = sessions_dir.join(format!("session-{play_stamp}-{}", config.launch.console));
                    fs::create_dir_all(&sdir)?;
                    write_diagnostic_profile(&sdir, &config, &changes);
                    ftbin_path = Some(sdir.join("frametimes.ftbin"));
                    diag_session_dir = Some(sdir.clone());
                    OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(sdir.join("game.log"))
                        .ok()
                } else {
                    ftbin_path = Some(sessions_dir.join(format!(
                        "ftbin-{play_stamp}-{}.ftbin",
                        config.launch.console
                    )));
                    OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(sessions_dir.join(format!("reMono-{play_stamp}-{}.log", config.launch.console)))
                        .ok()
                }
            } else {
                None
            };
            (Some(main_log), sess)
        } else {
            if kind == Kind::Play {
                let sessions_dir = base.join("logs").join("sessions");
                if fs::create_dir_all(&sessions_dir).is_ok() {
                    ftbin_path = Some(sessions_dir.join(format!(
                        "ftbin-{play_stamp}-{}.ftbin",
                        config.launch.console
                    )));
                }
            }
            (None, None)
        };
        if let Some(ref ft) = ftbin_path {
            first.env("LARP_FTBIN_PATH", ft);
        }
        let mut output = Output {
            app,
            log,
            session_log,
            status: Status {
                kind,
                active: true,
                message: String::new(),
                done: None,
                total: None,
                failed: false,
            },
        };
        *active = Active {
            kind: Some(kind),
            child: None,
            cancelled: false,
        };
        drop(active);
        let runner = self.clone();
        let base_owned = base.to_path_buf();
        output.message(format!("Starting {}", kind.label()));
        thread::spawn(move || {
            output.note(format!(
                "{} • {}",
                kind.label(),
                launch_exe_label.display()
            ));
            let result = runner.run(first, &config, &root, diag_session_dir.as_deref(), &mut output);
            if kind == Kind::Play && config.launch.auto_save_backup_count > 0 {
                match crate::saves::auto_backup_on_exit(&base_owned, &config) {
                    Ok(Some(slot)) => {
                        output.note(format!(
                            "Auto-backup saved: {slot} (keeping last {} exit backups + bundled config)",
                            config.launch.auto_save_backup_count
                        ));
                        let _ = output.app.emit("saves-updated", &slot);
                    }
                    Ok(None) => {}
                    Err(err) => {
                        output.note(format!("Auto-backup skipped: {err:#}"));
                    }
                }
            }
            let mut active = runner.active.lock().unwrap();
            output.status.active = false;
            let message = if active.cancelled {
                if kind == Kind::Play {
                    "Game stopped".into()
                } else {
                    "Operation canceled".into()
                }
            } else {
                match result {
                    Ok(report) if report.exit.success() && report.compatibility_mode => {
                        "Shader translation finished in compatibility mode".into()
                    }
                    Ok(report) if report.exit.success() => format!("{} finished", kind.label()),
                    Ok(report) if kind == Kind::Profile && report.exit.code() == Some(3) => {
                        "NVIDIA shader profile needs no changes".into()
                    }
                    Ok(report) => {
                        output.status.failed = true;
                        if kind == Kind::Profile && report.exit.code() == Some(2) {
                            "NVIDIA shader profile requires administrator rights".into()
                        } else {
                            diagnose_exit(kind, &report, &root, &config.paths.data_dir)
                        }
                    }
                    Err(error) => {
                        output.status.failed = true;
                        format!("{error:#}")
                    }
                }
            };
            output.note(&message);
            output.message(message);
            *active = Active::default();
        });
        Ok(())
    }

    fn run(
        &self,
        mut first: Command,
        config: &Config,
        root: &Path,
        diag_dir: Option<&Path>,
        output: &mut Output,
    ) -> Result<RunReport> {
        let kind = output.status.kind;
        match kind {
            Kind::Play => {
                warn_foreign_shaders(config, root, output);
                check_nvprofile_hint(&config.paths.larp_exe, root, output);
                if let Some(dir) = diag_dir {
                    output.note(format!(
                        "Advanced Diagnostics active (LARP_STREAM_TIMING=1 + profile.json + metrics.csv, no Admin) -> {}",
                        dir.display()
                    ));
                }
            }
            Kind::Shaders => {
                warn_foreign_shaders(config, root, output);
                first
                    .arg("prepare-shaders")
                    .arg(&config.paths.game_dir)
                    .arg("--pipelines");
            }
            Kind::Profile => {
                first.arg("nvprofile");
            }
        };
        let report = self.execute(first, config, root, diag_dir, output)?;
        if kind == Kind::Profile
            && report.exit.code() == Some(2)
            && !self.active.lock().unwrap().cancelled
        {
            output.message("Applying NVIDIA shader profile (UAC prompt)…");
            let modern_exe = crate::engines::resolve_engine_exe(root, config, crate::engines::EngineKind::Modern);
            let modern_converted = crate::engines::effective_cache_dir(root, config, crate::engines::EngineKind::Modern)
                .join("remono-game.exe");
            let modern_pair = modern_exe.as_deref().map(|m| (m, modern_converted.as_path()));
            if run_nvprofile_elevated(&config.paths.larp_exe, root, modern_pair) {
                let mut recheck = prepare_command(config, root, kind)?;
                recheck.arg("nvprofile");
                return self.execute(recheck, config, root, None, output);
            }
        }
        if kind == Kind::Shaders
            && !report.exit.success()
            && report.unknown_prepare
            && !self.active.lock().unwrap().cancelled
        {
            output.status.done = None;
            output.status.total = None;
            output.message("Translating shaders in compatibility mode");
            output.note("This LARP build uses translate --pipelines. Compatibility mode reports shader and pipeline results, and may leave the gameplay cache unchanged.");
            let mut fallback = prepare_command(config, root, kind)?;
            fallback
                .arg("translate")
                .arg(&config.paths.game_dir)
                .arg("--pipelines");
            let mut report = self.execute(fallback, config, root, None, output)?;
            report.compatibility_mode = true;
            return Ok(report);
        }
        Ok(report)
    }

    fn execute(
        &self,
        mut command: Command,
        config: &Config,
        root: &Path,
        diag_dir: Option<&Path>,
        output: &mut Output,
    ) -> Result<RunReport> {
        let mut active = self.active.lock().unwrap();
        ensure!(!active.cancelled, "Operation canceled");
        let mut child = command.spawn().context("Starting reMono.exe")?;
        let child_pid = child.id();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        active.child = Some(child);
        drop(active);

        let diag_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut metrics_handle: Option<thread::JoinHandle<()>> = None;
        if output.status.kind == Kind::Play
            && let Some(dir) = diag_dir
        {
            let csv_path = dir.join("metrics.csv");
            let stop_flag = diag_stop.clone();
            metrics_handle = Some(thread::spawn(move || {
                sample_process_metrics(child_pid, &csv_path, &stop_flag);
            }));
            if config.launch.diagnostic_presentmon {
                if let Some(pm_exe) = find_presentmon_exe(root) {
                    let frames_csv = dir.join("frames.csv");
                    output.note(format!(
                        "PresentMon ETW enabled (Admin/UAC · ~1–2% CPU) -> {}",
                        frames_csv.display()
                    ));
                    spawn_presentmon_elevated(&pm_exe, child_pid, &frames_csv);
                } else {
                    output.note(
                        "Warning: PresentMon.exe not found beside launcher or in tools/ — collecting game.log + profile.json + metrics.csv only.",
                    );
                }
            }
        }

        if output.status.kind == Kind::Play {
            output.message("Game running");
        } else if output.status.kind == Kind::Profile {
            output.message("Applying NVIDIA shader profile");
        } else if !output.status.message.starts_with("Translating") {
            output.message("Preparing shaders");
        }
        let (send, receive) = mpsc::channel();
        let error_send = send.clone();
        thread::spawn(move || read_lines(stdout, "stdout", send));
        thread::spawn(move || read_lines(stderr, "stderr", error_send));
        let mut unknown_prepare = false;
        let mut panic: Option<String> = None;
        let mut fault: Vec<String> = Vec::new();
        let mut exit = None;
        let mut disconnected = false;
        let mut exited_at = None;
        while exit.is_none() || !disconnected {
            let mut lines = Vec::new();
            match receive.recv_timeout(Duration::from_millis(60)) {
                Ok(line) => lines.push(line),
                Err(mpsc::RecvTimeoutError::Disconnected) => disconnected = true,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            for _ in 0..255 {
                match receive.try_recv() {
                    Ok(line) => lines.push(line),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
            let mut update = None;
            for line in &lines {
                let lower = line.text.to_ascii_lowercase();
                if panic.is_none()
                    && let Some(at) = lower.find("panicked at ")
                {
                    panic = Some(line.text[at..].trim().to_owned());
                }
                if (fault.is_empty() && lower.contains("larp: unhandled exception"))
                    || (!fault.is_empty() && fault.len() < 4 && lower.trim_start().starts_with("title said:"))
                {
                    fault.push(line.text.trim().trim_start_matches("larp: ").to_owned());
                }
                unknown_prepare |= lower.contains("prepare-shaders")
                    && (lower.contains("unrecognized subcommand")
                        || lower.contains("unknown command")
                        || lower.contains("unexpected argument")
                        || lower.contains("unknown subcommand"));
                if output.status.kind == Kind::Shaders {
                    if let Some((done, total)) = progress(&line.text) {
                        output.status.done = Some(done);
                        output.status.total = Some(total);
                        update = Some(line.text.clone());
                    } else if lower.starts_with("containers ") || lower.starts_with("programs ") {
                        update = Some(line.text.clone());
                    }
                }
            }
            if !lines.is_empty() {
                output.lines(&lines);
            }
            if let Some(message) = update {
                output.message(message);
            }
            if exit.is_none() {
                exit = self
                    .active
                    .lock()
                    .unwrap()
                    .child
                    .as_mut()
                    .unwrap()
                    .try_wait()?;
                if exit.is_some() {
                    exited_at = Some(Instant::now());
                }
            }
            if exited_at.is_some_and(|time| time.elapsed() > Duration::from_secs(1)) {
                break;
            }
            if disconnected && exit.is_none() {
                thread::sleep(Duration::from_millis(60));
            }
        }
        diag_stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(h) = metrics_handle {
            let _ = h.join();
        }
        self.active.lock().unwrap().child = None;
        Ok(RunReport {
            exit: exit.unwrap(),
            unknown_prepare,
            compatibility_mode: false,
            panic,
            fault,
        })
    }
}

fn read_recent_crash_tail(root: &Path, data_dir: &Path) -> String {
    let mut candidates = Vec::new();
    if !data_dir.as_os_str().is_empty() {
        candidates.push(config::title_data_dir(data_dir).join("crashes.log"));
    }
    if let Ok(default_dir) = config::data_dir(root) {
        candidates.push(config::title_data_dir(&default_dir).join("crashes.log"));
    }
    let Some(path) = candidates.into_iter().find(|p| p.is_file()) else {
        return String::new();
    };
    let Ok(meta) = fs::metadata(&path) else {
        return String::new();
    };
    if let Ok(modified) = meta.modified()
        && modified.elapsed().is_ok_and(|age| age > Duration::from_secs(120))
    {
        return String::new();
    }
    let Ok(text) = fs::read_to_string(&path) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(24);
    lines[start..].join("\n")
}

fn diagnose_exit(kind: Kind, report: &RunReport, root: &Path, data_dir: &Path) -> String {
    if let Some(panic) = &report.panic {
        return diagnose_panic(kind, report.exit.code(), panic);
    }
    let mut tail = read_recent_crash_tail(root, data_dir);
    for line in &report.fault {
        tail.push('\n');
        tail.push_str(line);
    }
    diagnose_exit_code(kind, report.exit.code(), &tail)
}

/// reMono stopped on an internal error of its own (a Rust panic). Those also
/// end with 0xC0000409 (a panic on a thread that cannot unwind) or exit code
/// 101, which must not be reported as a VRAM, pagefile or GPU problem.
fn diagnose_panic(kind: Kind, code: Option<i32>, panic: &str) -> String {
    let code = code.map(|raw| format!(" ({:#010x})", raw as u32)).unwrap_or_default();
    let mut at: String = panic.chars().take(160).collect();
    if at.len() < panic.len() {
        at.push('…');
    }
    format!(
        "{} stopped on an internal reMono error{code}: {at}. Update reMono to the latest version; if it still happens, report it on GitHub with your logs (Console → Open Logs Folder).",
        kind.label()
    )
}

fn diagnose_exit_code(kind: Kind, code: Option<i32>, crash_tail: &str) -> String {
    let Some(raw) = code else {
        return format!("{} ended unexpectedly", kind.label());
    };
    let hex = raw as u32;
    let lower = crash_tail.to_ascii_lowercase();
    if lower.contains("os error 1455")
        || lower.contains("paging file is too small")
        || lower.contains("llvm error: out of memory")
    {
        return "Windows ran out of virtual memory / pagefile (os error 1455): Your Windows commit limit was exhausted. Set Windows pagefile to System Managed in PC Setup (with 20+ GB free on your Windows drive), close heavy background apps, and restart Windows.".into();
    }
    match hex {
        0xC000_0005 if kind == Kind::Shaders => {
            "Shader preparation crashed (0xC0000005). Click Prepare Shaders again: finished shaders are kept, so it continues where it stopped. If it keeps crashing, update your GPU driver, set your Windows pagefile to System Managed, and close other heavy apps.".into()
        }
        0xC000_0005 => {
            if lower.contains("+0x2215c35") || lower.contains("+0x23cf683") {
                "30-Second Hang Watchdog (0xC0000005): A game frame or shader/pipeline compile stalled for over 30s. Click Play again — compiled shaders are already saved. If it happens mid-game, close heavy background apps and check crashes.log.".into()
            } else if lower.contains("amdxc64.dll") {
                "Crash (0xC0000005 in AMD shader compiler): Update your AMD Radeon driver, delete the cache folder, and try Series S.".into()
            } else if lower.contains("nvwgf2umx.dll") || lower.contains("sl.interposer") || lower.contains("mfgunlocker") {
                "Crash (0xC0000005 in NVIDIA / Frame Gen driver): Try turning off Built-in MFG-Unlocker or Frame Generation, and update your NVIDIA driver.".into()
            } else if lower.contains("larp-image-") {
                "Crash (0xC0000005 inside game code): Check that your Windows pagefile is System Managed (at least 2x RAM) and verify your game archive files are not corrupted.".into()
            } else {
                "Crash (0xC0000005 access violation): Try disabling Built-in MFG-Unlocker in Settings -> Upscaling, ensure Windows pagefile is System Managed, and check crashes.log in Open Logs Folder.".into()
            }
        }
        0x887A_0005 | 0x887A_0006 => {
            "GPU Driver Reset / Device Removed (0x887A0005): On NVIDIA, run Apply NVIDIA Profile in Settings -> Advanced (sets 2 GB shader heap). On 8 GB GPUs, use Series S and close browsers/overlays.".into()
        }
        0xC000_0409 => {
            "Out of VRAM / Pagefile or Integrated GPU selected (0xC0000409): Set reMono.exe to High Performance GPU in Windows Graphics Settings, use Series S, and ensure Windows Virtual Memory (pagefile) is System Managed.".into()
        }
        0x8000_0003 => {
            if lower.contains("+0x3e42541") {
                "Game Assertion (0x80000003): Missing data\\ttdb\\graphics\\ttdb_graphics.ttpf in your game folder. Re-verify your game dump.".into()
            } else if lower.contains("+0x2237178") || lower.contains("+0x2237320") {
                "Game Assertion (0x80000003): Missing or corrupted game data archive. Verify that MicrosoftGame.config, the title executable, and all game archives are intact.".into()
            } else if lower.contains("+0x2219650") {
                "Game Assertion (0x80000003): Series S does not support Native/DLAA upscaler mode. Set Upscaler Mode to Quality or Performance.".into()
            } else if lower.contains("+0x1ce6e13") || lower.contains("+0x29defb1") {
                "Game Assertion (0x80000003): Corrupted or truncated game archive in your game folder. Re-copy your game files.".into()
            } else if lower.contains("+0x2215c35") || lower.contains("+0x23cf683") {
                "30-Second Hang Watchdog (0x80000003): First-time shader/pipeline compile took over 30s. Simply click Play again — compiled shaders are already saved!".into()
            } else {
                "Game Assertion / Breakpoint (0x80000003): Check data\\<TitleId>\\crashes.log for the +0x offset, or verify your game files.".into()
            }
        }
        0xE06D_7363 => diagnose_cpp_exception(kind, crash_tail),
        78 => {
            "Unsupported GPU (exit 78): Your GPU does not support DirectX 12 Hardware Ray Tracing (DXR), which The Game requires (RTX 20-series / RX 6000-series or newer).".into()
        }
        _ => format!("{} ended with exit code {raw} ({hex:#010x})", kind.label()),
    }
}

/// An unhandled C++ exception (0xE06D7363): thrown by the game or by a graphics
/// component (driver, Streamline, frame generation). reMono's crash line names
/// what was thrown; it is shown, with a hint for the causes it points to.
fn diagnose_cpp_exception(kind: Kind, crash_tail: &str) -> String {
    let lower = crash_tail.to_ascii_lowercase();
    let thrown = crash_tail
        .lines()
        .find(|l| l.contains("0xe06d7363") || l.contains("0xE06D7363"))
        .and_then(|l| l.split_once("(C++ "))
        .map(|(_, rest)| rest.trim_end_matches(')').trim_end_matches(" thrown").to_owned());
    let said = crash_tail
        .lines()
        .filter_map(|l| l.trim().strip_prefix("title said:"))
        .map(str::trim)
        .find(|l| !l.is_empty());
    let mut message = format!(
        "{} stopped on an error the game or a graphics component did not handle (0xE06D7363)",
        kind.label()
    );
    if let Some(said) = said {
        let said: String = said.chars().take(140).collect();
        message.push_str(&format!(": the game said \"{said}\""));
    } else if let Some(thrown) = thrown {
        message.push_str(&format!(" ({thrown})"));
    }
    message.push_str(". ");
    let hint = if lower.contains("887a0005") || lower.contains("887a0006") || lower.contains("887a0007") {
        "The GPU driver reset: run Apply NVIDIA Profile in Settings -> Advanced, use Series S on 8 GB cards, and close browsers and overlays."
    } else if lower.contains("d3d12 xdxr error") || lower.contains("887e0003") {
        "D3D12 / Agility SDK initialization failed: open PC Setup & Runtimes -> verify Direct3D 12 Agility SDK, set reMono.exe to High Performance NVIDIA GPU in Windows Graphics Settings, and close overlays (RivaTuner/MSI Afterburner)."
    } else if lower.contains("8007000e") || lower.contains("bad_alloc") || lower.contains("out of memory") {
        "Windows ran out of memory: set your pagefile to System Managed and close other heavy apps."
    } else if lower.contains("sl.") || lower.contains("mfgunlocker") || lower.contains("nvngx") {
        "It came from DLSS / Frame Generation: turn off Built-in MFG-Unlocker or Frame Generation and update your NVIDIA driver."
    } else {
        "Update your GPU driver, try with Frame Generation and Built-in MFG-Unlocker off, and click Play again. If it keeps happening, report it on GitHub with your logs (Console -> Open Logs Folder)."
    };
    message.push_str(hint);
    message
}

pub fn zip_logs(base: &Path, config: &Config) -> Result<PathBuf> {
    use zip::write::SimpleFileOptions;
    let logs_dir = base.join("logs");
    fs::create_dir_all(&logs_dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let out_path = logs_dir.join(format!("reMono-logs-{stamp}.zip"));
    let file = File::create(&out_path)?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let mut add_file = |src: &Path, arc_name: &str| {
        if let Ok(bytes) = fs::read(src)
            && zip.start_file(arc_name, opts).is_ok()
        {
            let _ = zip.write_all(&bytes);
        }
    };

    add_file(&logs_dir.join("launcher.log"), "launcher.log");
    add_file(&base.join("launcher-config.json"), "launcher-config.json");
    let title_dir = config::title_data_dir(&config.paths.data_dir);
    add_file(&title_dir.join("settings.ini"), "settings.ini");
    add_file(&title_dir.join("crashes.log"), "crashes.log");

    let sessions_dir = logs_dir.join("sessions");
    if let Ok(rd) = fs::read_dir(&sessions_dir) {
        let mut sessions: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        sessions.sort_by_key(|p| {
            std::cmp::Reverse(
                p.metadata()
                    .and_then(|m| m.modified())
                    .ok(),
            )
        });
        for p in sessions.into_iter().take(5) {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if p.is_file() {
                    add_file(&p, &format!("sessions/{name}"));
                } else if p.is_dir()
                    && let Ok(sub) = fs::read_dir(&p)
                {
                    for f in sub.flatten().map(|e| e.path()).filter(|x| x.is_file()) {
                        if let Some(fname) = f.file_name().and_then(|n| n.to_str()) {
                            add_file(&f, &format!("sessions/{name}/{fname}"));
                        }
                    }
                }
            }
        }
    }

    // Include up to 2 recent standalone PresentMon CSVs from benchmarks/ when present.
    let bench_dir = base.join("benchmarks");
    if let Ok(rd) = fs::read_dir(&bench_dir) {
        let mut csvs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
            })
            .collect();
        csvs.sort_by_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
        for csv in csvs.into_iter().take(2) {
            if let Some(name) = csv.file_name().and_then(|n| n.to_str()) {
                add_file(&csv, &format!("benchmarks/{name}"));
            }
        }
    }

    drop(add_file);
    // Include compact drawn-pipeline telemetry (capped at 192 KiB) so users on
    // diverse GPUs (AMD/Intel/GTX) can share newly discovered pipeline patterns
    // without exporting multi-GB shader caches.
    for sub in ["series-x", "series-s"] {
        let drawn_path = config
            .paths
            .cache_dir
            .join(sub)
            .join("pipelines")
            .join("drawn-pipelines.txt");
        if let Ok(text) = fs::read_to_string(&drawn_path)
            && !text.is_empty()
        {
            let cap = 192 * 1024;
            let slice = if text.len() > cap {
                let start = text.len() - cap;
                let cut = text[start..].find('\n').map_or(start, |i| start + i + 1);
                &text[cut..]
            } else {
                text.as_str()
            };
            if zip
                .start_file(format!("pipelines-{sub}-drawn-tail.txt"), opts)
                .is_ok()
            {
                let _ = zip.write_all(slice.as_bytes());
            }
        }
    }

    // Always include the exact version's Launcher & AI Tuning Guide so offline
    // assistants (ChatGPT) have the complete menu map and Dual-Engine rules.
    const LAUNCHER_GUIDE_MD: &str = include_str!("../../../docs/LAUNCHER-GUIDE.md");
    if zip.start_file("LAUNCHER-GUIDE.md", opts).is_ok() {
        let _ = zip.write_all(LAUNCHER_GUIDE_MD.as_bytes());
    }

    // Always include a live hardware/launcher snapshot so support bundles remain
    // actionable even if Advanced Diagnostics was not enabled prior to launch.
    let hw = crate::hardware::detect_for_adapter(&config.launch.gpu_adapter);
    let engines_inv = crate::engines::detect_inventory(base, config, &hw);
    let hw_payload = serde_json::json!({
        "launcherVersion": crate::updater::CURRENT_VERSION,
        "timestampEpoch": stamp,
        "hardware": hw,
        "engines": engines_inv,
        "launch": config.launch,
    });
    if let Ok(bytes) = serde_json::to_vec_pretty(&hw_payload)
        && zip.start_file("hardware.json", opts).is_ok()
    {
        let _ = zip.write_all(&bytes);
    }

    // Embed the exact version-matched Launcher & AI Tuning manual directly inside
    // the diagnostic bundle so assistants can read it even without web access.
    const EMBEDDED_LAUNCHER_GUIDE: &str = include_str!("../../../docs/LAUNCHER-GUIDE.md");
    if zip.start_file("LAUNCHER-GUIDE.md", opts).is_ok() {
        let _ = zip.write_all(EMBEDDED_LAUNCHER_GUIDE.as_bytes());
    }

    zip.finish()?;
    Ok(out_path)
}

/// Automatically prunes old gameplay session logs and exported log archives older than
/// 7 days so disk usage stays bounded while keeping the newest sessions for crash reports.
pub fn prune_old_logs(base: &Path) {
    const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
    const KEEP_MIN_SESSIONS: usize = 3;
    const KEEP_MAX_SESSIONS: usize = 15;
    const KEEP_MIN_ZIPS: usize = 2;
    const MAX_LAUNCHER_LOG_BYTES: u64 = 2 * 1024 * 1024;
    const TRIM_LAUNCHER_LOG_KEEP: usize = 1024 * 1024;
    const MAX_SESSION_LOG_BYTES: u64 = 25 * 1024 * 1024;
    const TRIM_SESSION_LOG_KEEP: usize = 5 * 1024 * 1024;

    let trim_tail = |path: &Path, max_bytes: u64, keep_bytes: usize| {
        if let Ok(meta) = fs::metadata(path)
            && meta.len() > max_bytes
            && let Ok(bytes) = fs::read(path)
            && bytes.len() > keep_bytes
        {
            let start = bytes.len() - keep_bytes;
            let slice = match bytes[start..].iter().position(|&b| b == b'\n') {
                Some(off) => &bytes[start + off + 1..],
                None => &bytes[start..],
            };
            let _ = fs::write(path, slice);
        }
    };

    let logs_dir = base.join("logs");
    if !logs_dir.is_dir() {
        return;
    }

    // 1. Prune sessions older than 7 days or beyond the 15 newest entries
    //    (always preserve the 3 newest sessions, and cap oversized .log files).
    let sessions_dir = logs_dir.join("sessions");
    if let Ok(rd) = fs::read_dir(&sessions_dir) {
        let mut entries: Vec<(PathBuf, Option<std::time::SystemTime>)> = rd
            .flatten()
            .map(|e| {
                let p = e.path();
                let m = p.metadata().and_then(|meta| meta.modified()).ok();
                (p, m)
            })
            .collect();
        entries.sort_by_key(|(_, m)| std::cmp::Reverse(*m));
        for (idx, (path, modified)) in entries.into_iter().enumerate() {
            let expired = idx >= KEEP_MIN_SESSIONS
                && (idx >= KEEP_MAX_SESSIONS
                    || modified.is_some_and(|t| t.elapsed().is_ok_and(|age| age > MAX_AGE)));
            if expired {
                if path.is_dir() {
                    let _ = fs::remove_dir_all(&path);
                } else {
                    let _ = fs::remove_file(&path);
                }
            } else if path.is_file()
                && path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("log"))
            {
                trim_tail(&path, MAX_SESSION_LOG_BYTES, TRIM_SESSION_LOG_KEEP);
            } else if path.is_dir() {
                trim_tail(&path.join("game.log"), MAX_SESSION_LOG_BYTES, TRIM_SESSION_LOG_KEEP);
            }
        }
    }

    // 2. Prune exported reMono-logs-*.zip archives older than 7 days (keep newest 2).
    if let Ok(rd) = fs::read_dir(&logs_dir) {
        let mut zips: Vec<(PathBuf, Option<std::time::SystemTime>)> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("reMono-logs-") && n.ends_with(".zip"))
            })
            .map(|p| {
                let m = p.metadata().and_then(|meta| meta.modified()).ok();
                (p, m)
            })
            .collect();
        zips.sort_by_key(|(_, m)| std::cmp::Reverse(*m));
        for (idx, (path, modified)) in zips.into_iter().enumerate() {
            if idx < KEEP_MIN_ZIPS {
                continue;
            }
            if modified.is_some_and(|t| t.elapsed().is_ok_and(|age| age > MAX_AGE)) {
                let _ = fs::remove_file(&path);
            }
        }
    }

    // 3. Cap launcher.log at 2 MiB (retain newest 1 MiB tail).
    trim_tail(&logs_dir.join("launcher.log"), MAX_LAUNCHER_LOG_BYTES, TRIM_LAUNCHER_LOG_KEEP);
}

fn write_diagnostic_profile(dir: &Path, config: &Config, changes: &Values) {
    let hw = crate::hardware::detect();
    let payload = serde_json::json!({
        "launcherVersion": crate::updater::CURRENT_VERSION,
        "timestampEpoch": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        "hardware": hw,
        "launch": config.launch,
        "settings": changes,
    });
    if let Ok(bytes) = serde_json::to_vec_pretty(&payload) {
        let _ = fs::write(dir.join("profile.json"), bytes);
    }
}

pub(crate) fn find_presentmon_exe(root: &Path) -> Option<PathBuf> {
    let mut candidates = vec![
        root.join("tools").join("PresentMon-2.6.1-x64.exe"),
        root.join("tools").join("PresentMon.exe"),
        root.join("PresentMon-2.6.1-x64.exe"),
        root.join("PresentMon.exe"),
    ];
    if let Some(parent) = root.parent() {
        candidates.push(parent.join("PresentMon-2.6.1-x64.exe"));
        candidates.push(parent.join("PresentMon.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(windows)]
fn spawn_presentmon_elevated(pm_exe: &Path, pid: u32, frames_csv: &Path) {
    let args = format!(
        "--process_id {pid} --output_file \"{}\" --stop_existing_session --terminate_on_proc_exit --no_console_stats",
        frames_csv.display()
    );
    let script = format!(
        "Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -WindowStyle Hidden",
        ps_single_quote(&pm_exe.to_string_lossy()),
        ps_single_quote(&args),
    );
    let _ = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .spawn();
}

#[cfg(not(windows))]
fn spawn_presentmon_elevated(_pm_exe: &Path, _pid: u32, _frames_csv: &Path) {}

#[cfg(windows)]
fn sample_process_metrics(pid: u32, csv_path: &Path, stop: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering;
    use windows::Win32::{
        Foundation::{CloseHandle, FILETIME},
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    let Ok(mut file) = File::create(csv_path) else {
        return;
    };
    let _ = writeln!(file, "t_s,working_set_mb,private_mb,cpu_pct");
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };
    let Ok(handle) = handle else {
        return;
    };
    let cores = std::thread::available_parallelism()
        .map(|n| n.get() as f64)
        .unwrap_or(1.0)
        .max(1.0);
    let start = Instant::now();
    let mut prev_cpu_100ns: Option<u64> = None;
    let mut prev_wall = Instant::now();

    let ft_to_u64 = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);

    while !stop.load(Ordering::Relaxed) {
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
        let ok_mem = unsafe {
            K32GetProcessMemoryInfo(
                handle,
                (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            )
            .as_bool()
        };
        let mut c = FILETIME::default();
        let mut e = FILETIME::default();
        let mut k = FILETIME::default();
        let mut u = FILETIME::default();
        let ok_time = unsafe { GetProcessTimes(handle, &mut c, &mut e, &mut k, &mut u).is_ok() };
        if !ok_mem && !ok_time {
            break;
        }
        let now = Instant::now();
        let cpu_100ns = ft_to_u64(k).saturating_add(ft_to_u64(u));
        let cpu_pct = if let Some(prev) = prev_cpu_100ns {
            let dt_s = now.duration_since(prev_wall).as_secs_f64().max(0.05);
            let dcpu_s = (cpu_100ns.saturating_sub(prev) as f64) / 10_000_000.0;
            (dcpu_s / (dt_s * cores) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        prev_cpu_100ns = Some(cpu_100ns);
        prev_wall = now;
        let ws_mb = pmc.WorkingSetSize as f64 / (1024.0 * 1024.0);
        let priv_mb = pmc.PrivateUsage as f64 / (1024.0 * 1024.0);
        let _ = writeln!(
            file,
            "{:.1},{ws_mb:.1},{priv_mb:.1},{cpu_pct:.1}",
            start.elapsed().as_secs_f64()
        );
        for _ in 0..10 {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    unsafe {
        let _ = CloseHandle(handle);
    }
}

#[cfg(not(windows))]
fn sample_process_metrics(_pid: u32, _csv_path: &Path, _stop: &std::sync::atomic::AtomicBool) {}

/// Resolves the `LARP_RESOLUTION` value to pass to `reMono.exe`.
///
/// - Explicit choices (anything other than `"default"`) are always forwarded verbatim.
/// - `"default"` (`Auto / Monitor`) with `ultrawide == true` leaves `LARP_RESOLUTION`
///   unset so `ultrawide\uw-options.ini` controls the custom resolution.
/// - `"default"` (`Auto / Monitor`) otherwise resolves to the closest supported output
///   choice matching the primary monitor's native dimensions (capped at 2560x1440 for
///   Series S), avoiding the Series X console default of 3840x2160 on 1080p/1440p screens.
pub(crate) fn resolve_output_resolution(
    configured: &str,
    ultrawide: bool,
    console: &str,
    desktop: Option<(u32, u32)>,
) -> Option<String> {
    let trimmed = configured.trim();
    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(DEFAULT) {
        return Some(trimmed.to_owned());
    }
    if ultrawide {
        return None;
    }
    let (dw, dh) = desktop?;
    if dw == 0 || dh == 0 {
        return None;
    }
    let (tw, th) = if console.eq_ignore_ascii_case("series-s") {
        (dw.min(2560), dh.min(1440))
    } else {
        (dw, dh)
    };
    let choices: Vec<(&str, u32, u32)> = SETTINGS
        .iter()
        .find(|def| def.key == "resolution")
        .map(|def| {
            def.choices
                .iter()
                .filter_map(|c| {
                    let (w, h) = c.text.split_once('x')?;
                    Some((c.text, w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some((text, _, _)) = choices.iter().find(|&&(_, w, h)| w == tw && h == th) {
        return Some((*text).to_owned());
    }
    let target_aspect = tw as f64 / th as f64;
    let fitting: Vec<(&str, u32, u32)> = choices
        .iter()
        .copied()
        .filter(|&(_, w, h)| w <= tw && h <= th)
        .collect();
    if let Some((text, _, _)) = fitting
        .iter()
        .filter(|&&(_, w, h)| {
            let aspect = w as f64 / h as f64;
            ((aspect - target_aspect).abs() / target_aspect) <= 0.06
        })
        .max_by_key(|&&(_, w, h)| u64::from(w) * u64::from(h))
    {
        return Some((*text).to_owned());
    }
    if let Some((text, _, _)) = fitting
        .iter()
        .max_by_key(|&&(_, w, h)| u64::from(w) * u64::from(h))
    {
        return Some((*text).to_owned());
    }
    Some("1280x720".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpp_exceptions_show_what_was_thrown() {
        let tail = "unhandled exception 0xe06d7363 at KERNELBASE.dll+0xc569a (C++ .J = 0x887e0003 thrown)\ntitle said: D3D12 XDXR Error:";
        let message = diagnose_exit_code(Kind::Play, Some(0xE06D_7363_u32 as i32), tail);
        assert!(message.contains("0xE06D7363"), "{message}");
        assert!(message.contains("D3D12 XDXR Error:"), "{message}");
        let message = diagnose_exit_code(Kind::Play, Some(0xE06D_7363_u32 as i32), "");
        assert!(message.contains("Update your GPU driver"), "{message}");
        assert!(!message.contains("exit code"), "{message}");
    }

    #[test]
    fn shader_prepare_crashes_get_their_own_advice() {
        let message = diagnose_exit_code(Kind::Shaders, Some(0xC000_0005_u32 as i32), "");
        assert!(message.contains("Prepare Shaders again"), "{message}");
        assert!(!message.contains("MFG"), "{message}");
    }

    #[test]
    fn panics_are_not_reported_as_vram_problems() {
        let text = diagnose_panic(
            Kind::Shaders,
            Some(101),
            "panicked at crates\\larp-shader\\src\\emit\\bitcode\\opt.rs:4211:27:",
        );
        assert!(text.contains("internal reMono error (0x00000065)"));
        assert!(text.contains("opt.rs:4211"));
        assert!(!text.contains("VRAM"));
    }

    #[test]
    fn shader_progress_accepts_both_cli_formats() {
        assert_eq!(progress("PROGRESS 4/12 compiling"), Some((4, 12)));
        assert_eq!(
            progress("programs     59 translated of 60 (600 IR instructions)"),
            Some((59, 60))
        );
        assert_eq!(progress("PROGRESS 0/0"), None);
        assert_eq!(progress("containers   10 (1 duplicates skipped)"), None);
    }

    #[test]
    fn summary_and_memory_goals_reach_the_runtime() {
        use std::ffi::OsStr;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        config::write_test_game_dir(root);
        let mut config = Config::default();
        config.paths.game_dir = root.to_owned();
        config.paths.larp_exe = root.join("reMono.exe");
        config.paths.data_dir = root.join("data");
        config.paths.cache_dir = root.join("cache");
        config.launch.perf_overlay_mode = "summary".into();
        config.launch.card_budget = Some(6800);
        config.launch.ram_target_mb = Some(12288);
        let child = prepare_command(&config, root, Kind::Play).unwrap();
        let env: std::collections::HashMap<_, _> = child.get_envs().collect();
        assert_eq!(env[OsStr::new("LARP_PERF_OVERLAY")], Some(OsStr::new("summary")));
        config.launch.perf_overlay_mode = "advanced".into();
        let advanced = prepare_command(&config, root, Kind::Play).unwrap();
        assert!(advanced.get_envs().any(|(k, v)| k == "LARP_PERF_OVERLAY" && v == Some(OsStr::new("advanced"))));
        assert_eq!(env[OsStr::new("LARP_RAM_TARGET_MB")], Some(OsStr::new("12288")));
        assert_eq!(env[OsStr::new("LARP_LOADING_ART")], Some(OsStr::new("1")));
        let args: Vec<_> = child.get_args().collect();
        assert!(args.windows(2).any(|a| a == [OsStr::new("--card-budget"), OsStr::new("6800")]));
        assert!(!args.contains(&OsStr::new("--stream-budget")));
        assert!(args.contains(&OsStr::new("-skipToIIS")));
        config.launch.loading_art = false;
        let no_art = prepare_command(&config, root, Kind::Play).unwrap();
        assert!(no_art.get_envs().any(|(k, v)| k == "LARP_LOADING_ART" && v == Some(OsStr::new("0"))));
        assert!(no_art.get_args().any(|arg| arg == OsStr::new("-skipToIIS")));
    }

    #[test]
    fn play_sets_dlss_int8_environment_only_when_enabled() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("launcher");
        let game = temp.path().join("game");
        let runtime = game.join("bin").join("dlss-int8");
        fs::create_dir_all(&runtime).unwrap();
        fs::write(runtime.join("dlssg_sm86.dll"), b"marker").unwrap();
        config::write_test_game_dir(&game);
        let mut config = Config {
            paths: config::Paths {
                game_dir: game,
                larp_exe: root.join("reMono.exe"),
                data_dir: temp.path().join("data"),
                cache_dir: temp.path().join("cache"),
                ..Default::default()
            },
            ..Default::default()
        };

        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert!(child.get_envs().all(|(key, value)| {
            !key.to_string_lossy().starts_with("LARP_DLSS_INT8") || value.is_none()
        }));

        config.launch.dlss_int8 = "m-int8".into();
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        let env: std::collections::HashMap<_, _> = child.get_envs().collect();
        assert_eq!(
            env[std::ffi::OsStr::new("LARP_DLSS_INT8")],
            Some(std::ffi::OsStr::new("m-int8"))
        );
        assert_eq!(
            env[std::ffi::OsStr::new("LARP_DLSS_INT8_DIR")],
            Some(runtime.as_os_str())
        );
    }

    #[test]
    fn mfg_first_launch_menu_is_marked_seen() {
        assert_eq!(mfg_menu_marked_seen("").unwrap(), "[Overlay]\r\nFirstLaunchMenuShown=1\r\n");
        assert_eq!(
            mfg_menu_marked_seen("[Overlay]\nLayoutScale=1.5\n[Diagnostics]\nLogging=0\n").unwrap(),
            "[Overlay]\r\nLayoutScale=1.5\r\nFirstLaunchMenuShown=1\r\n[Diagnostics]\r\nLogging=0\r\n"
        );
        assert_eq!(
            mfg_menu_marked_seen("[Overlay]\r\nFirstLaunchMenuShown=0\r\n").unwrap(),
            "[Overlay]\r\nFirstLaunchMenuShown=1\r\n"
        );
        assert_eq!(mfg_menu_marked_seen("[overlay]\nFirstLaunchMenuShown = 1\n"), None);
        assert_eq!(
            mfg_menu_marked_seen("[Diagnostics]\nLogging=0").unwrap(),
            "[Diagnostics]\r\nLogging=0\r\n\r\n[Overlay]\r\nFirstLaunchMenuShown=1\r\n"
        );
    }

    #[test]
    fn mfg_unlocker_auto_resolves_and_requires_streamline() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        let mfg = root.join("mfg").join("MFGUnlocker.dll");
        fs::create_dir_all(mfg.parent().unwrap()).unwrap();
        fs::write(&mfg, b"dll").unwrap();

        let mut launch = config::LaunchOptions::default();
        assert!(launch.use_mfg_unlocker);
        assert_eq!(
            resolve_mfg_unlocker(&root, &game, &launch, false).unwrap(),
            None
        );
        assert_eq!(
            resolve_mfg_unlocker(&root, &game, &launch, true).unwrap(),
            Some(mfg.clone())
        );

        launch.use_mfg_unlocker = false;
        assert_eq!(
            resolve_mfg_unlocker(&root, &game, &launch, true).unwrap(),
            None
        );
    }

    /// Every `"LARP_*"` key literal in `prepare_command`'s source, so a key added there later
    /// without adding it to [`MANAGED_LARP_ENV_KEYS`] fails this test.
    fn prepare_command_literal_keys() -> Vec<String> {
        let source = include_str!("process.rs");
        let start = source.find("fn prepare_command(").expect("prepare_command in process.rs");
        // (up to its closing brace, the first line that is only `}`, whatever the line endings)
        let mut keys = Vec::new();
        let mut closed = false;
        for line in source[start..].lines() {
            if line.trim_end() == "}" {
                closed = true;
                break;
            }
            let mut rest = line;
            while let Some(at) = rest.find("\"LARP_") {
                let tail = &rest[at + 1..];
                let end = tail.find('"').expect("closing quote");
                keys.push(tail[..end].to_owned());
                rest = &tail[end + 1..];
            }
        }
        assert!(closed, "end of prepare_command");
        keys
    }

    #[test]
    fn every_key_prepare_command_sets_is_managed() {
        let literals = prepare_command_literal_keys();
        // (a sanity check that the scan found the body: these are set on every launch)
        for key in ["LARP_LOG", "LARP_GAME_DIR", "LARP_RT", "LARP_NO_TEARING", "LARP_XESS_PATH"] {
            assert!(literals.iter().any(|k| k == key), "{key} not found in prepare_command");
        }
        for key in &literals {
            assert!(is_managed_larp_env(key), "{key} is set by prepare_command but not managed");
        }
        for def in SETTINGS {
            if let Some(key) = def.env {
                assert!(is_managed_larp_env(&key.to_ascii_uppercase()), "SETTINGS env key {key} not managed");
            }
        }

        // And what a launch with every optional key turned on really sets.
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("launcher");
        let game = temp.path().join("game");
        let runtime = game.join("bin").join("dlss-int8");
        fs::create_dir_all(&runtime).unwrap();
        fs::write(runtime.join("dlssg_sm86.dll"), b"marker").unwrap();
        config::write_test_game_dir(&game);
        let mut config = Config {
            paths: config::Paths {
                game_dir: game,
                larp_exe: root.join("reMono.exe"),
                data_dir: temp.path().join("data"),
                cache_dir: temp.path().join("cache"),
                ..Default::default()
            },
            ..Default::default()
        };
        let launch = &mut config.launch;
        launch.resolution = "1920x1080".into();
        launch.dlss_preset = "k".into();
        launch.dlss_int8 = "m-int8".into();
        launch.allow_tearing = false;
        launch.ds_triggers = false;
        launch.ds_haptics = false;
        launch.ds_trigger_strength = "weak".into();
        launch.ds_lightbar = "off".into();
        launch.mip_bias = Some(-0.5);
        launch.dstorage_cache_gb = Some(4);
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        let set: Vec<String> = child
            .get_envs()
            .filter(|(_, value)| value.is_some())
            .map(|(key, _)| key.to_string_lossy().to_ascii_uppercase())
            .filter(|key| key.starts_with("LARP_"))
            .collect();
        for key in ["LARP_RESOLUTION", "LARP_NO_TEARING", "LARP_MIP_BIAS", "LARP_DSTORAGE_CACHE_GB"] {
            assert!(set.iter().any(|k| k == key), "{key} not set by the test launch");
        }
        for key in &set {
            assert!(is_managed_larp_env(key), "{key} is set by prepare_command but not managed");
        }
    }

    #[test]
    fn unmanaged_larp_overrides_pass_through() {
        for key in [
            "LARP_PIPELINE_WORKERS",
            "LARP_SL_BUFFERS",
            "LARP_RT_FAST_TRACE",
            "LARP_SLFG_NO_CAMERA",
            "LARP_SHADER_OPT",
        ] {
            assert!(!is_managed_larp_env(key), "{key} is a user override and must not be cleared");
        }
        // (a managed key matches whatever case the variable was set in)
        assert!(is_managed_larp_env("LARP_RESOLUTION"));
        assert!(is_managed_larp_env("LARP_CACHE_DIR"));
        assert!(is_managed_larp_env("LARP_PRELOAD_NO_DEPTH"));
        assert!(is_managed_larp_env("LARP_STREAM_TIMING"));
        assert!(is_managed_larp_env("LARP_HEAP_DIRECT"));
        assert!(is_managed_larp_env("LARP_OBJECT_DIRECT"));
        assert!(is_managed_larp_env("LARP_REMONO_INLINE_TLS"));
        assert!(is_managed_larp_env("LARP_REMONO_OBJECT_DIRECT_SLAB"));
    }

    #[test]
    fn remono_optimizations_wire_rebar_direct_and_individual_overrides() {
        assert!(rebar_direct_enabled("auto", true));
        assert!(!rebar_direct_enabled("auto", false));
        assert!(rebar_direct_enabled("on", false));
        assert!(!rebar_direct_enabled("off", true));

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&game).unwrap();
        config::write_test_game_dir(&game);
        let mut config = Config::default();
        config.paths.game_dir = game;
        config.paths.larp_exe = root.join("reMono.exe");
        config.paths.data_dir = temp.path().join("data");
        config.paths.cache_dir = temp.path().join("cache");
        config.launch.rebar_direct_mode = "on".into();
        config
            .launch
            .remono_opt_overrides
            .insert("LARP_REMONO_NO_CLWB".into(), false);

        let cmd = prepare_command(&config, &root, Kind::Play).unwrap();
        assert!(cmd.get_envs().any(|(k, v)| k == "LARP_HEAP_DIRECT" && v == Some(std::ffi::OsStr::new("1"))));
        assert!(cmd.get_envs().any(|(k, v)| k == "LARP_OBJECT_DIRECT" && v == Some(std::ffi::OsStr::new("1"))));
        assert!(cmd.get_envs().any(|(k, v)| k == "LARP_REMONO_OBJECT_DIRECT_SLAB" && v == Some(std::ffi::OsStr::new("1"))));
        assert!(cmd.get_envs().any(|(k, v)| k == "LARP_REMONO_NO_CLWB" && v == Some(std::ffi::OsStr::new("0"))));

        config.launch.rebar_direct_mode = "off".into();
        let cmd_off = prepare_command(&config, &root, Kind::Play).unwrap();
        assert!(cmd_off.get_envs().any(|(k, v)| k == "LARP_HEAP_DIRECT" && v == Some(std::ffi::OsStr::new("0"))));
        assert!(cmd_off.get_envs().any(|(k, v)| k == "LARP_OBJECT_DIRECT" && v == Some(std::ffi::OsStr::new("0"))));
    }

    #[test]
    fn diagnostic_capture_sets_stream_timing_and_writes_profile() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&game).unwrap();
        config::write_test_game_dir(&game);
        let mut config = Config::default();
        config.paths.game_dir = game;
        config.paths.larp_exe = root.join("reMono.exe");
        config.paths.data_dir = temp.path().join("data");
        config.paths.cache_dir = temp.path().join("cache");

        // Off by default: LARP_STREAM_TIMING is not enabled
        let normal = prepare_command(&config, &root, Kind::Play).unwrap();
        assert!(!normal.get_envs().any(|(k, v)| k == "LARP_STREAM_TIMING" && v.is_some()));

        // Enabled: LARP_STREAM_TIMING=1 and profile.json created cleanly
        config.launch.diagnostic_capture = true;
        let diag = prepare_command(&config, &root, Kind::Play).unwrap();
        assert!(
            diag.get_envs()
                .any(|(k, v)| k == "LARP_STREAM_TIMING" && v == Some(std::ffi::OsStr::new("1")))
        );
        let sdir = temp.path().join("session-test");
        fs::create_dir_all(&sdir).unwrap();
        write_diagnostic_profile(&sdir, &config, &Values::new());
        let text = fs::read_to_string(sdir.join("profile.json")).unwrap();
        assert!(text.contains("launcherVersion"));
        assert!(text.contains("diagnosticCapture"));
    }

    #[test]
    fn auto_monitor_resolution_matches_desktop_without_forcing_4k() {
        // Series X on 1440p / 1080p / 4K / ultrawide monitors
        assert_eq!(
            resolve_output_resolution("default", false, "series-x", Some((2560, 1440))).as_deref(),
            Some("2560x1440")
        );
        assert_eq!(
            resolve_output_resolution("default", false, "series-x", Some((1920, 1080))).as_deref(),
            Some("1920x1080")
        );
        assert_eq!(
            resolve_output_resolution("default", false, "series-x", Some((3840, 2160))).as_deref(),
            Some("3840x2160")
        );
        assert_eq!(
            resolve_output_resolution("default", false, "series-x", Some((3440, 1440))).as_deref(),
            Some("3440x1440")
        );
        assert_eq!(
            resolve_output_resolution("default", false, "series-x", Some((1366, 768))).as_deref(),
            Some("1280x720")
        );
        // 16:10 monitor (1440x900) picks native 16:10 preset (1280x800) without black bars or 4K
        assert_eq!(
            resolve_output_resolution("default", false, "series-s", Some((1440, 900))).as_deref(),
            Some("1280x800")
        );
        // Series S caps Auto/Monitor at 1440p on 4K displays
        assert_eq!(
            resolve_output_resolution("default", false, "series-s", Some((3840, 2160))).as_deref(),
            Some("2560x1440")
        );
        // Ultrawide toggle with default leaves LARP_RESOLUTION unset for uw-options.ini
        assert_eq!(
            resolve_output_resolution("default", true, "series-x", Some((3440, 1440))),
            None
        );
        // Explicit user selection always wins
        assert_eq!(
            resolve_output_resolution("3840x2160", false, "series-x", Some((2560, 1440))).as_deref(),
            Some("3840x2160")
        );
    }

    #[test]
    fn deferred_drain_requires_16_threads_and_20gb_ram() {
        const GIB: u64 = 1 << 30;
        // 6C/12T + 16 GB RAM (e.g. Ryzen 5 4500/5600 + 16 GB): must be OFF
        assert!(!should_enable_deferred_drain(12, Some(16 * GIB)));
        // 6C/12T + 32 GB RAM: still OFF to protect CPU headroom
        assert!(!should_enable_deferred_drain(12, Some(32 * GIB)));
        // 8C/16T + 16 GB RAM: OFF to avoid RAM relief pressure
        assert!(!should_enable_deferred_drain(16, Some(16 * GIB)));
        // 8C/16T + 32 GB RAM (e.g. Ryzen 7 5700X + 32/64 GB): ON
        assert!(should_enable_deferred_drain(16, Some(32 * GIB)));
        // 8C/16T + unknown RAM: defaults ON
        assert!(should_enable_deferred_drain(16, None));
    }

    #[test]
    fn rr_toksvig_env_maps_default_soft_and_off() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&game).unwrap();
        config::write_test_game_dir(&game);
        let mut config = Config::default();
        config.paths.game_dir = game;
        config.paths.larp_exe = root.join("reMono.exe");
        config.paths.data_dir = temp.path().join("data");
        config.paths.cache_dir = temp.path().join("cache");

        for (mode, expected) in [("1.0", "1.0"), ("0.5", "0.5"), ("off", "0"), ("invalid", "1.0")] {
            config.launch.rr_toksvig = mode.into();
            let cmd = prepare_command(&config, &root, Kind::Play).unwrap();
            assert!(
                cmd.get_envs()
                    .any(|(k, v)| k == "LARP_RR_TOKSVIG" && v == Some(std::ffi::OsStr::new(expected))),
                "expected LARP_RR_TOKSVIG={expected} for mode={mode}"
            );
        }
        for (mode, expected) in [("auto", "auto"), ("foveated", "foveated"), ("off", "off"), ("bogus", "auto")] {
            config.launch.vrs_mode = mode.into();
            let cmd = prepare_command(&config, &root, Kind::Play).unwrap();
            assert!(
                cmd.get_envs()
                    .any(|(k, v)| k == "LARP_VRS" && v == Some(std::ffi::OsStr::new(expected))),
                "expected LARP_VRS={expected} for mode={mode}"
            );
        }
    }
}
