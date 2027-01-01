use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    sync::{OnceLock, RwLock},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::settings::{self, DEFAULT, SETTINGS};

pub const DEFAULT_FLUXER_URL: &str = "https://fluxer.name/vednix";
pub const DEFAULT_GIT_URL: &str = "https://github.com/Vednix/reMono";

/// Maps a Windows LANGID to a supported initial launcher language.
/// Primary language 0x16 (`LANG_PORTUGUESE`) selects `"pt-BR"`; all other locales default to `"en"`.
pub fn language_from_win_lang_id(lang_id: u16) -> &'static str {
    if (lang_id & 0x3ff) == 0x16 {
        "pt-BR"
    } else {
        "en"
    }
}

/// Auto-detects the initial UI language from the OS locale (English default for non-Portuguese PCs).
pub fn detect_system_language() -> &'static str {
    #[cfg(windows)]
    {
        let lang_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        return language_from_win_lang_id(lang_id);
    }
    #[cfg(not(windows))]
    {
        for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = env::var(key) {
                if val.to_ascii_lowercase().starts_with("pt") {
                    return "pt-BR";
                }
            }
        }
        "en"
    }
}

/// All curated `LARP_REMONO_*` optimization flags managed by the reMono Optimizations tab.
pub const REMONO_OPT_KEYS: &[&str] = &[
    // CPU In-Memory Micro-Optimizations
    "LARP_REMONO_INLINE_TLS",
    "LARP_REMONO_NO_CLWB",
    "LARP_REMONO_AUDIO_NO_NTSTORE",
    "LARP_REMONO_NTSTORE_MEMSET",
    "LARP_REMONO_NO_REDUNDANT_MFENCE",
    "LARP_REMONO_TTAS_SPINLOCK",
    "LARP_REMONO_TEST_BEFORE_LOCK_AND",
    "LARP_REMONO_COALESCE_LOCK_BITSET",
    "LARP_REMONO_LOCAL_XCHG_MOV",
    "LARP_REMONO_DAG_AVX2_SPARSE",
    "LARP_REMONO_INLINE_HELPERS",
    "LARP_REMONO_SCARLETT_W3",
    "LARP_REMONO_SCARLETT_W4",
    "LARP_REMONO_RECYCLE_BUCKETS",
    "LARP_REMONO_SPHERE_SELECT",
    "LARP_REMONO_AT_POOL_GROW",
    "LARP_REMONO_SIMD_VIEWFINISH",
    "LARP_REMONO_FAST_MATBIND",
    // D3D12 Draw, Streaming & Anti-Stutter Engine
    "LARP_REMONO_DRAW_FAST",
    "LARP_REMONO_DRAW_FAST2",
    "LARP_REMONO_OBJECT_DIRECT_SLAB",
    "LARP_REMONO_BATCH_GPU_DETILE",
    "LARP_REMONO_BURST_TEX_PREMAKE",
    "LARP_REMONO_MIPS_BUDGET",
    "LARP_REMONO_HEAPFEED_FAST",
    // v1.3.4/v1.3.5 GPU, Ambient, Filtering & Compatibility Toggles (canonical LARP_REMONO_* names)
    "LARP_REMONO_FOLIAGE_PBR_REPLACE",
    "LARP_REMONO_VRS_DISTANT_WINDOWS",
    "LARP_REMONO_AMBIENT_CANYON_RECOVERY",
    "LARP_REMONO_TREE_FADE",
    "LARP_REMONO_ANISO_16X",
    "LARP_REMONO_MENU_FPS_UNLOCK",
    "LARP_REMONO_HEAP_SCATTER",
    "LARP_REMONO_GI_ULTRA_FIX",
    "LARP_REMONO_RR_SPEC_MV",
    "LARP_REMONO_NR_COLOR_TONE",
    "LARP_REMONO_FG_SYNC",
    "LARP_REMONO_FG_DEFERRED_FREE",
    "LARP_REMONO_FG_RESET_CUTS",
    "LARP_REMONO_HAIR_SHADOW",
    "LARP_REMONO_NAMED_ROOM",
    "LARP_REMONO_TREE_REFLECTIONS",
    "LARP_REMONO_NEAR_TEX_DETAIL",
    "LARP_REMONO_RT_ABSENT_SCENE",
    "LARP_REMONO_CAR_DETAIL",
    "LARP_REMONO_PAUSE_MENU",
    // v1.3.6–v2.0 Modern & Legado shared flags
    "LARP_REMONO_CPU_OPTS",
    "LARP_REMONO_JOB_LOOK",
    "LARP_REMONO_VEHICLE_AUTO_CENTER",
    "LARP_REMONO_RECORD_PRIORITY",
    "LARP_REMONO_MEMORY_GOVERNOR",
    "LARP_REMONO_NATIVE_SHADERS",
    "LARP_REMONO_NON_RT_DESPIKE",
    "LARP_REMONO_RT_STEADY_OBJECTS",
    "LARP_REMONO_BVH_LARGE_POOL",
    "LARP_REMONO_CSM_NO_HALFRES",
    "LARP_REMONO_TREE_REACH",
    "LARP_REMONO_TREE_CHANGE",
    "LARP_REMONO_TREE_FADE",
    "LARP_REMONO_RR_ULTRA",
    "LARP_REMONO_RR_HIT_COPY",
    "LARP_REMONO_RR_SPARK_REACTIVE",
    "LARP_REMONO_RR_TOKSVIG_WET",
    "LARP_REMONO_SEAL_DRAIN_BUDGET",
    "LARP_REMONO_STATIC_ANISO_16X",
    "LARP_REMONO_MESH_VS",
    "LARP_REMONO_WET_FIREFLY_CLAMP",
    "LARP_REMONO_MESH_NO_OVERFLOW",
    "LARP_REMONO_MESH_WAVE_512",
    "LARP_REMONO_SOFT_SUN_SHADOWS",
    // Legacy v1.3.4 keys kept recognized for existing saved configs
    "LARP_FOLIAGE_PBR_REPLACE",
    "LARP_VRS_DISTANT_WINDOWS",
    "LARP_AMBIENT_CANYON_RECOVERY",
    "LARP_TREE_FADE",
    "LARP_ANISO_16X",
    "LARP_MENU_FPS_UNLOCK",
    "LARP_HEAP_SCATTER",
];

pub const THEME_TOKENS: &[&str] = &[
    "bg",
    "bg-elevated",
    "surface",
    "surface-hover",
    "border",
    "border-strong",
    "fg",
    "fg-muted",
    "fg-subtle",
    "accent",
    "accent-fg",
    "ok",
    "warn",
    "danger",
];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Paths {
    pub game_dir: PathBuf,
    pub larp_exe: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub bindings: PathBuf,
    pub shader_replace: PathBuf,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CommunityConfig {
    pub fluxer_url: String,
    pub git_url: String,
    pub mods_registry_url: String,
}

impl Default for CommunityConfig {
    fn default() -> Self {
        Self {
            fluxer_url: DEFAULT_FLUXER_URL.to_owned(),
            git_url: DEFAULT_GIT_URL.to_owned(),
            mods_registry_url: mods_registry_for(DEFAULT_GIT_URL),
        }
    }
}

/// The mods registry follows the update repository: `mods-registry.json` on
/// its default branch. Neither it nor the community link is set by the user.
pub fn mods_registry_for(git_url: &str) -> String {
    let repo = crate::updater::parse_github_repo(git_url).unwrap_or_else(|| crate::updater::DEFAULT_REPO.to_owned());
    format!("https://raw.githubusercontent.com/{repo}/main/mods-registry.json")
}

impl CommunityConfig {
    /// Puts back the links the launcher fixes, keeping the update repository.
    fn fix_links(&mut self) -> bool {
        let registry = mods_registry_for(&self.git_url);
        let changed = self.fluxer_url != DEFAULT_FLUXER_URL || self.mods_registry_url != registry;
        self.fluxer_url = DEFAULT_FLUXER_URL.to_owned();
        self.mods_registry_url = registry;
        changed
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchOptions {
    /// Active engine selection: `"auto"` (Modern on hardware Mesh Shaders, Legado on GTX 10 / RX 5000) | `"modern"` | `"legacy"`.
    pub engine_mode: String,
    /// Active GPU adapter for multi-GPU PCs/laptops: `"auto"` (best discrete GPU) or `"#1"`, `"#2"`, ... (`LARP_ADAPTER`).
    pub gpu_adapter: String,
    pub console: String,
    pub resolution: String,
    pub skip_intro: bool,
    pub loading_art: bool,
    pub stream_budget: Option<u64>,
    pub card_budget: Option<u64>,
    /// Process resident memory warning threshold; never blocks an allocation.
    pub ram_target_mb: Option<u64>,
    pub dlss_preset: String,
    pub dlss_int8: String,
    pub rt: String,
    /// Plane-aware Toksvig normal-variance roughness filter for DLSS Ray Reconstruction (`LARP_RR_TOKSVIG`):
    /// `"1.0"` (default ON, eliminates glossy floor/road/paint specular shimmer at 0 FPS cost), `"0.5"` (soft), `"off"` (`0`).
    pub rr_toksvig: String,
    /// Host-side D3D12 Variable Rate Shading Tier 2 Foveated (`LARP_VRS`):
    /// `"auto"` (default: auto-foveated on 4 GB Tier 2 GPUs, off on >= 6 GB), `"foveated"`, `"off"`.
    pub vrs_mode: String,
    pub mip_bias: Option<f32>,
    pub subrender_workers: u8,
    pub lazy_pipelines: bool,
    /// Opt-in 4 GB VRAM headroom reservation before world load (`LARP_LOW_VRAM_FG=1`).
    pub low_vram_fg: bool,
    pub force_mesh_emulation: bool,
    pub mesh_ring_mb: Option<u32>,
    /// Controls how many graphics_no_depth PSOs are preloaded into RAM at startup:
    /// "off" | "drawn" | "auto" | "all" | "force".
    pub preload_no_depth: String,
    /// Preferred offline shader compilation tier: `"essential"` (default, ~10k) | `"basic"` | `"recommended"` | `"complete"`.
    pub shader_tier: String,
    /// RAM / batch-size profile for offline shader pre-compilation (`warm-pipelines`):
    /// "auto" | "conservative" | "balanced" | "aggressive" | "max".
    pub shader_warm_profile: String,
    /// Legacy bool kept for backwards compatibility; `process_priority` is authoritative.
    pub high_priority: bool,
    /// Windows process priority: "normal" (default, safest for FG/audio/Parsec) | "above-normal" | "high".
    pub process_priority: String,
    pub perf_overlay: bool,
    /// "off" | "mini-larp" | "mini-remono" | "summary" | "full" | "advanced"
    pub perf_overlay_mode: String,
    /// "right" | "left"
    pub perf_overlay_corner: String,
    /// Memory display unit on the F9 HUD: "gb" (default: >=1024 MB shows as 1.0 GB) | "mb" (always megabytes).
    pub perf_mem_unit: String,
    /// F9 HUD frametime graph visual style: "equalizer" (default soft gradient bars) | "sparkline" (neon glass curve).
    pub perf_graph_style: String,
    /// "remono" | "larp" | "ember" | ...
    pub overlay_theme: String,
    /// Modifier key required alongside F5–F10 in-game hotkeys: "none" (default) | "shift" | "insert"
    pub hotkey_modifier: String,
    pub one_queue: bool,
    pub heap_scatter: bool,
    pub send_as_prepared: bool,
    /// Swap-chain frame latency mode: `1` (default, 2 backbuffers / lowest latency) or
    /// `2` (3 backbuffers -> `LARP_FRAME_LATENCY=2` for extra GPU overlap when DLSS FG is off).
    pub frame_latency: u8,
    /// ReBAR Direct Slab acceleration (`LARP_HEAP_DIRECT` + `LARP_OBJECT_DIRECT` + slab):
    /// `"auto"` (active automatically on GPUs with >= 12 GB VRAM) | `"on"` | `"off"`.
    pub rebar_direct_mode: String,
    /// Per-optimization overrides for `LARP_REMONO_*` keys (`false` explicitly disables a flag with `=0`).
    /// Empty map = all reMono default-ON optimizations enabled.
    pub remono_opt_overrides: BTreeMap<String, bool>,
    pub no_mods: bool,
    pub ultrawide: bool,
    pub allow_tearing: bool,
    pub vsync: bool,
    pub async_compute: bool,
    pub audio_async: bool,
    pub weather_fix: bool,
    /// PlayStation controller driver mode: "hid" (native PS4/PS5) | "sdl" (LARP_DS_SDL=1) | "off" (LARP_DUALSENSE=0).
    pub ps_driver_mode: String,
    /// DualSense adaptive trigger mode: "auto" | "on" | "off" | "test" | "demo".
    pub ds_triggers_mode: String,
    pub ds_triggers: bool,
    pub ds_trigger_strength: String,
    /// "default" | "wall"
    pub ds_trigger_rumble: String,
    pub ds_lightbar: String,
    /// "auto" | "on" | "off"
    pub ds_haptics_mode: String,
    pub ds_haptics: bool,
    pub haptics_gain_db: Option<i8>,
    /// "auto" | "split" | "map" | "off"
    pub ds_touchpad: String,
    pub dstorage_cache_gb: Option<u64>,
    pub use_mfg_unlocker: bool,
    pub mfg_unlocker: PathBuf,
    #[serde(default)]
    pub use_anr_optiscaler: bool,
    pub keep_gameplay_logs: bool,
    /// Advanced per-session diagnostics (LARP_STREAM_TIMING=1 + profile.json + metrics.csv RAM/CPU 1 Hz).
    /// Zero Admin/UAC required; ~0.5–1.5% CPU overhead.
    pub diagnostic_capture: bool,
    /// Per-pass GPU frametime profiler (`LARP_CARD_TIMES=1`) for diagnosing `ms/f` bottlenecks.
    /// Off by default (~1–2 ms overhead while active).
    pub card_times: bool,
    /// Optional PresentMon ETW per-frame CSV capture beside diagnostic_capture.
    /// Requires Windows Administrator (UAC) and PresentMon.exe; ~1–2% CPU overhead.
    pub diagnostic_presentmon: bool,
    pub first_boot_done: bool,
    pub language: String,
    /// Launcher interface mode: "simple" (clean presets & plain explanations) | "advanced" (all engine knobs).
    pub ui_mode: String,
    /// Number of automatic save backups retained when closing the game (0 = disabled, default = 20).
    pub auto_save_backup_count: u32,
    /// Opt-in to beta/pre-release GitHub builds in the auto-updater (default: false = stable releases only).
    pub include_prereleases: bool,
    /// Optional built-in clean-room Discord Rich Presence over Windows Named Pipe (default: false).
    pub discord_rpc: bool,
    /// User-supplied Discord Application ID for optional clean-room Rich Presence (default: empty).
    pub discord_rpc_app_id: String,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            engine_mode: "auto".into(),
            gpu_adapter: "auto".into(),
            console: "series-x".into(),
            resolution: "default".into(),
            skip_intro: true,
            loading_art: true,
            stream_budget: None,
            card_budget: None,
            ram_target_mb: None,
            dlss_preset: DEFAULT.into(),
            dlss_int8: "off".into(),
            rt: "hardware".into(),
            rr_toksvig: "1.0".into(),
            vrs_mode: "auto".into(),
            mip_bias: None,
            subrender_workers: 0,
            lazy_pipelines: false,
            low_vram_fg: false,
            force_mesh_emulation: false,
            mesh_ring_mb: None,
            preload_no_depth: "auto".into(),
            shader_tier: "essential".into(),
            shader_warm_profile: "auto".into(),
            high_priority: false,
            process_priority: "normal".into(),
            perf_overlay: true,
            perf_overlay_mode: "mini-larp".into(),
            perf_overlay_corner: "right".into(),
            perf_mem_unit: "gb".into(),
            perf_graph_style: "equalizer".into(),
            overlay_theme: "larp".into(),
            hotkey_modifier: "none".into(),
            one_queue: true,
            heap_scatter: true,
            send_as_prepared: true,
            frame_latency: 1,
            rebar_direct_mode: "auto".into(),
            remono_opt_overrides: BTreeMap::new(),
            no_mods: false,
            ultrawide: false,
            allow_tearing: true,
            vsync: false,
            async_compute: false,
            audio_async: true,
            weather_fix: false,
            ps_driver_mode: "hid".into(),
            ds_triggers_mode: "auto".into(),
            ds_triggers: true,
            ds_trigger_strength: "strong".into(),
            ds_trigger_rumble: "default".into(),
            ds_lightbar: "dynamic".into(),
            ds_haptics_mode: "auto".into(),
            ds_haptics: true,
            haptics_gain_db: None,
            ds_touchpad: "auto".into(),
            dstorage_cache_gb: None,
            use_mfg_unlocker: true,
            mfg_unlocker: PathBuf::new(),
            use_anr_optiscaler: false,
            keep_gameplay_logs: true,
            diagnostic_capture: false,
            card_times: false,
            diagnostic_presentmon: false,
            first_boot_done: false,
            language: detect_system_language().into(),
            ui_mode: "simple".into(),
            auto_save_backup_count: 20,
            include_prereleases: false,
            discord_rpc: false,
            discord_rpc_app_id: String::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Theme {
    pub preset: String,
    pub colors: settings::Values,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            preset: "remono".into(),
            colors: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub paths: Paths,
    pub launch: LaunchOptions,
    pub theme: Theme,
    pub community: CommunityConfig,
    /// User-overridden GitHub repo URLs per mod id (e.g. "vise" -> "https://github.com/fork/VISE").
    /// Empty/missing entries automatically follow the default or remote manifest URL.
    pub mod_repo_overrides: BTreeMap<String, String>,
}

fn read_game_dir_txt(dir: &Path) -> Option<PathBuf> {
    let txt = fs::read_to_string(dir.join("game-dir.txt")).ok()?;
    let line = txt.lines().next()?.trim();
    if line.is_empty() {
        return None;
    }
    let candidate = PathBuf::from(line);
    resolve_game_exe(&candidate).is_some().then_some(candidate)
}

impl Config {
    pub fn initial(base: &Path) -> Self {
        let from_env = |key| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let cwd = env::current_dir().ok();
        let launcher = env::current_exe().ok();
        let beside = launcher.as_deref().and_then(Path::parent);
        let game_dir = from_env("LARP_GAME_DIR")
            .or_else(|| {
                [Some(base), beside, cwd.as_deref()]
                    .into_iter()
                    .flatten()
                    .find_map(read_game_dir_txt)
            })
            .or_else(|| {
                [cwd.as_deref(), beside, beside.and_then(Path::parent), beside.and_then(Path::parent).and_then(Path::parent)]
                    .into_iter()
                    .flatten()
                    .find(|dir| resolve_game_exe(dir).is_some())
                    .map(Path::to_owned)
            })
            .unwrap_or_default();
        let larp_exe = [beside, Some(base), cwd.as_deref(), Some(game_dir.as_path())]
            .into_iter()
            .flatten()
            .filter(|dir| !dir.as_os_str().is_empty())
            .flat_map(|dir| {
                [
                    dir.join("reMono.exe"),
                    dir.join("bin").join("reMono.exe"),
                    dir.join("larp.exe"),
                    dir.join("bin").join("larp.exe"),
                ]
            })
            .find(|file| file.is_file())
            .unwrap_or_default();
        let bindings = from_env("LARP_MNK_BINDINGS").unwrap_or_else(|| {
            [base.join("bindings.ini"), game_dir.join("bindings.ini")]
                .into_iter()
                .find(|f| f.is_absolute() && f.is_file())
                .unwrap_or_default()
        });
        let data_dir = from_env("LARP_DATA_DIR").unwrap_or_else(|| base.join("data"));
        let shader_replace = from_env("LARP_SHADER_REPLACE").unwrap_or_else(|| {
            let local = base.join("shader-replace");
            if local.is_dir() { local } else { PathBuf::new() }
        });
        let hw = crate::hardware::detect();
        let launch = factory_reset_launch(&LaunchOptions::default(), &hw);
        let cfg = Self {
            paths: Paths {
                game_dir,
                larp_exe,
                data_dir,
                bindings,
                cache_dir: from_env("LARP_CACHE_DIR").unwrap_or_else(|| base.join("cache")),
                shader_replace,
            },
            launch,
            ..Self::default()
        };
        remember_title_id_from_game_dir(&cfg.paths.game_dir);
        cfg
    }

    pub fn load(base: &Path) -> Result<Self> {
        let path = base.join("launcher-config.json");
        let bak_path = base.join("launcher-config.json.bak");
        match fs::read(&path) {
            Ok(bytes) => {
                let mut recovered_from_bak = false;
                let mut config: Self = match serde_json::from_slice(&bytes) {
                    Ok(cfg) => cfg,
                    Err(err) => {
                        if let Ok(bak_bytes) = fs::read(&bak_path)
                            && let Ok(cfg) = serde_json::from_slice::<Self>(&bak_bytes)
                        {
                            recovered_from_bak = true;
                            cfg
                        } else {
                            return Err(err).with_context(|| format!("Reading {}", path.display()));
                        }
                    }
                };
                let beside = env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(Path::to_owned));
                let mut dirty = recovered_from_bak || migrate_core_exe(&mut config.paths, beside.as_deref());
                dirty |= normalize_perf_overlay_mode(&mut config.launch.perf_overlay_mode);
                dirty |= config.community.fix_links();
                if config.paths.game_dir.as_os_str().is_empty()
                    && let Some(found) = read_game_dir_txt(base).or_else(|| beside.as_deref().and_then(read_game_dir_txt))
                {
                    config.paths.game_dir = found;
                    dirty = true;
                }
                // Auto-heal stale optional/portable paths (e.g. folder moved to another PC/drive or imported config).
                if !config.paths.bindings.as_os_str().is_empty() && !config.paths.bindings.is_file() {
                    config.paths.bindings = [base.join("bindings.ini"), config.paths.game_dir.join("bindings.ini")]
                        .into_iter()
                        .find(|f| f.is_absolute() && f.is_file())
                        .unwrap_or_default();
                    dirty = true;
                }
                if !config.paths.shader_replace.as_os_str().is_empty() && !config.paths.shader_replace.is_dir() {
                    let local = base.join("shader-replace");
                    config.paths.shader_replace = if local.is_dir() { local } else { PathBuf::new() };
                    dirty = true;
                }
                if !config.launch.mfg_unlocker.as_os_str().is_empty() && !config.launch.mfg_unlocker.is_file() {
                    config.launch.mfg_unlocker = PathBuf::new();
                    dirty = true;
                }
                if writable_dir(&config.paths.data_dir).is_err() {
                    config.paths.data_dir = base.join("data");
                    dirty = true;
                }
                if writable_dir(&config.paths.cache_dir).is_err() {
                    config.paths.cache_dir = base.join("cache");
                    dirty = true;
                }
                let logical_cores = std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(16);
                let normalized_workers = if config.launch.subrender_workers == 0 {
                    0
                } else if config.launch.subrender_workers == 8 && logical_cores < 14 {
                    // Migrate the legacy hardcoded default (8) to Auto (0) on <= 6-core CPUs
                    // so reMono scales recording workers without oversubscribing CPU cores.
                    0
                } else {
                    config.launch.subrender_workers.clamp(5, 8)
                };
                if normalized_workers != config.launch.subrender_workers {
                    config.launch.subrender_workers = normalized_workers;
                    dirty = true;
                }
                remember_title_id_from_game_dir(&config.paths.game_dir);
                if dirty {
                    let _ = config.save(base);
                }
                Ok(config)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::initial(base)),
            Err(error) => Err(error).with_context(|| format!("Opening {}", path.display())),
        }
    }

    pub fn save(&self, base: &Path) -> Result<()> {
        self.validate()?;
        remember_title_id_from_game_dir(&self.paths.game_dir);
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        let target = base.join("launcher-config.json");
        if target.is_file()
            && let Ok(existing) = fs::read(&target)
            && serde_json::from_slice::<Self>(&existing).is_ok()
        {
            let _ = settings::atomic_write(&base.join("launcher-config.json.bak"), &existing);
        }
        settings::atomic_write(&target, &bytes)
    }

    pub fn validate(&self) -> Result<()> {
        let options = &self.launch;
        ensure!(
            matches!(options.engine_mode.as_str(), "auto" | "modern" | "legacy"),
            "Choose a valid engine mode (auto, modern, or legacy)"
        );
        ensure!(
            matches!(options.console.as_str(), "series-x" | "series-s"),
            "Choose a console profile (series-x or series-s)"
        );
        ensure!(
            options.resolution == DEFAULT
                || SETTINGS.iter().any(|def| {
                    def.key == "resolution"
                        && def
                            .choices
                            .iter()
                            .any(|choice| choice.text == options.resolution)
                }),
            "Choose a supported resolution"
        );
        ensure!(
            matches!(
                options.dlss_preset.as_str(),
                "default" | "M" | "L" | "K" | "J" | "E" | "D" | "C" | "B" | "A"
            ),
            "Choose a supported DLSS preset"
        );
        ensure!(
            matches!(
                options.dlss_int8.as_str(),
                "off"
                    | "auto-precision"
                    | "auto-performance"
                    | "m-int8"
                    | "m-perf"
                    | "l-int8"
                    | "l-perf"
            ),
            "Choose a supported DLSS INT8 mode"
        );
        ensure!(
            matches!(options.rt.as_str(), "hardware" | "off"),
            "Choose a ray tracing mode"
        );
        ensure!(
            matches!(
                options.preload_no_depth.as_str(),
                "off" | "drawn" | "auto" | "all" | "force"
            ),
            "Choose a valid RAM PSO preload mode"
        );
        ensure!(
            matches!(
                options.shader_warm_profile.as_str(),
                "auto" | "conservative" | "balanced" | "aggressive" | "max"
            ),
            "Choose a valid shader pre-compilation RAM/batch profile"
        );
        ensure!(
            matches!(
                options.process_priority.as_str(),
                "normal" | "above-normal" | "high"
            ),
            "Choose a valid Windows process priority"
        );
        ensure!(
            matches!(options.ps_driver_mode.as_str(), "hid" | "sdl" | "off"),
            "Choose a valid PlayStation controller driver mode"
        );
        ensure!(
            matches!(
                options.ds_triggers_mode.as_str(),
                "auto" | "on" | "off" | "test" | "demo"
            ),
            "Choose a valid DualSense trigger mode"
        );
        ensure!(
            matches!(options.ds_trigger_rumble.as_str(), "default" | "wall"),
            "Choose a valid trigger rumble mode"
        );
        ensure!(
            matches!(options.ds_haptics_mode.as_str(), "auto" | "on" | "off"),
            "Choose a valid DualSense haptics mode"
        );
        ensure!(
            options.haptics_gain_db.is_none_or(|db| (-24..=24).contains(&db)),
            "Haptics gain must be between -24 and +24 dB"
        );
        ensure!(
            matches!(options.ds_touchpad.as_str(), "auto" | "split" | "map" | "off"),
            "Choose a valid touchpad mode"
        );
        ensure!(
            matches!(
                options.perf_overlay_mode.as_str(),
                "off" | "mini" | "mini-larp" | "mini-remono" | "mini-reMono" | "summary" | "full" | "detailed" | "advanced"
            ),
            "Choose a valid F9 HUD mode"
        );
        ensure!(
            matches!(options.perf_overlay_corner.as_str(), "right" | "left"),
            "Choose a valid F9 HUD corner"
        );
        ensure!(
            matches!(options.perf_mem_unit.as_str(), "gb" | "mb"),
            "Choose a valid F9 memory unit"
        );
        ensure!(
            matches!(options.hotkey_modifier.as_str(), "none" | "shift" | "insert"),
            "Choose a valid hotkey modifier (none, shift, or insert)"
        );
        ensure!(
            matches!(options.perf_graph_style.as_str(), "equalizer" | "sparkline"),
            "Choose a valid F9 graph style"
        );
        ensure!(
            matches!(options.rebar_direct_mode.as_str(), "auto" | "on" | "off"),
            "Choose a valid ReBAR Direct Slab mode"
        );
        for key in options.remono_opt_overrides.keys() {
            ensure!(
                REMONO_OPT_KEYS.contains(&key.as_str()),
                "Unknown reMono optimization key: {key}"
            );
        }
        ensure!(
            matches!(options.overlay_theme.as_str(), "remono" | "larp" | "ember" | "obsidian" | "paper" | "zinc" | "chalk" | "ink"),
            "Choose a valid overlay theme"
        );
        ensure!(
            options.auto_save_backup_count <= 100,
            "Auto save backup retention must be between 0 and 100"
        );
        ensure!(
            options.mip_bias.is_none_or(f32::is_finite),
            "Mip bias must be a finite number"
        );
        ensure!(
            options.subrender_workers == 0 || (5..=8).contains(&options.subrender_workers),
            "Subrender workers must be 0 (auto) or between 5 and 8"
        );
        ensure!(
            matches!(options.frame_latency, 1 | 2),
            "Frame latency must be 1 (default / 2 buffers) or 2 (3 buffers)"
        );
        for (label, value) in [
            ("Stream budget", options.stream_budget),
            ("Card budget", options.card_budget),
            ("RAM goal", options.ram_target_mb),
        ] {
            ensure!(
                value.is_none_or(|amount| (1..=(u64::MAX >> 20)).contains(&amount)),
                "{label} must be a positive number of MB"
            );
        }
        ensure!(
            options
                .dstorage_cache_gb
                .is_none_or(|amount| amount <= (u64::MAX >> 30)),
            "DirectStorage cache cap is too large"
        );
        ensure!(
            matches!(
                self.theme.preset.as_str(),
                "remono" | "ember" | "obsidian" | "paper" | "zinc" | "chalk"
            ),
            "Unknown theme"
        );
        for (key, value) in &self.theme.colors {
            let digits = value.strip_prefix('#').unwrap_or("");
            ensure!(
                THEME_TOKENS.contains(&key.as_str())
                    && digits.len() == 6
                    && digits.bytes().all(|digit| digit.is_ascii_hexdigit()),
                "Invalid theme color {key}"
            );
        }
        Ok(())
    }
}

pub fn absolute(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "Choose an absolute path");
    Ok(path.to_owned())
}

fn is_in_source_tree(path: &Path) -> bool {
    path.ancestors().any(|dir| dir.join(".larp-root").is_file())
}

pub fn writable_dir(path: &Path) -> Result<PathBuf> {
    let path = absolute(path)?;
    let parent = path
        .ancestors()
        .find(|dir| dir.exists())
        .context("This drive does not exist")?;
    let resolved = parent.canonicalize()?;
    ensure!(resolved.is_dir(), "{} is a file", parent.display());
    ensure!(
        !is_in_source_tree(&resolved),
        "Choose a folder outside the reMono source tree"
    );
    Ok(path)
}

static ACTIVE_TITLE_ID: OnceLock<RwLock<Option<String>>> = OnceLock::new();

pub fn is_hex_title_id(name: &str) -> bool {
    name.len() == 8 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Extracts `<Executable Name="..." />` from a GDK `MicrosoftGame.config` manifest
/// so the launcher never hardcodes any title executable filename.
pub fn parse_game_exe_from_manifest(xml: &str) -> Option<String> {
    let lower = xml.to_ascii_lowercase();
    let mut offset = 0usize;
    while let Some(pos) = lower[offset..].find("<executable") {
        let abs = offset + pos;
        let tail = &xml[abs..];
        let tag_end = tail.find('>')?;
        let tag = &tail[..tag_end];
        let tag_lower = tag.to_ascii_lowercase();
        if let Some(n_pos) = tag_lower.find("name=") {
            let after = tag[n_pos + 5..].trim_start();
            let quote = after.bytes().next()?;
            if quote == b'"' || quote == b'\'' {
                let inner = &after[1..];
                if let Some(end) = inner.find(quote as char) {
                    let name = inner[..end].trim();
                    if !name.is_empty() && name.to_ascii_lowercase().ends_with(".exe") {
                        return Some(name.to_owned());
                    }
                }
            }
        }
        offset = abs + tag_end + 1;
    }
    None
}

/// Resolves the title executable inside `game_dir` from `MicrosoftGame.config`.
pub fn resolve_game_exe(game_dir: &Path) -> Option<PathBuf> {
    if game_dir.as_os_str().is_empty() {
        return None;
    }
    let xml = fs::read_to_string(game_dir.join("MicrosoftGame.config")).ok()?;
    let exe_name = parse_game_exe_from_manifest(&xml)?;
    let exe = game_dir.join(exe_name);
    exe.is_file().then_some(exe)
}

#[cfg(test)]
pub fn write_test_game_dir(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("MicrosoftGame.config"),
        "<Game><TitleId>1234ABCD</TitleId><ExecutableList><Executable Name=\"test_title.exe\" /></ExecutableList></Game>",
    )
    .unwrap();
    let exe = dir.join("test_title.exe");
    fs::write(&exe, b"mz").unwrap();
    exe
}

/// Extracts `<TitleId>XXXXXXXX</TitleId>` from a GDK `MicrosoftGame.config` manifest,
/// matching the exact uppercase 8-hex format used by `reMono.exe` at runtime.
pub fn parse_title_id_from_manifest(xml: &str) -> Option<String> {
    let lower = xml.to_ascii_lowercase();
    let start_tag = lower.find("<titleid")?;
    let open_end = lower[start_tag..].find('>')? + start_tag + 1;
    let close_rel = lower[open_end..].find("</titleid>")?;
    let raw = xml[open_end..open_end + close_rel].trim();
    let hex = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    let parsed = u32::from_str_radix(hex, 16).ok()?;
    (parsed != 0).then(|| format!("{parsed:08X}"))
}

/// Reads `MicrosoftGame.config` inside `game_dir` and caches the active Title ID in memory.
pub fn remember_title_id_from_game_dir(game_dir: &Path) -> Option<String> {
    if game_dir.as_os_str().is_empty() {
        return None;
    }
    let manifest = fs::read_to_string(game_dir.join("MicrosoftGame.config")).ok()?;
    let id = parse_title_id_from_manifest(&manifest)?;
    let lock = ACTIVE_TITLE_ID.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = lock.write() {
        *guard = Some(id.clone());
    }
    Some(id)
}

/// Discovers an existing 8-hex Title ID folder inside `data_dir` (preferring folders that
/// already hold `saves`, `settings.ini`, `storage`, or `crashes.log`).
pub fn discover_title_id_in_data(data_dir: &Path) -> Option<String> {
    let entries = fs::read_dir(data_dir).ok()?;
    let mut best: Option<(u8, String)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !is_hex_title_id(name) {
            continue;
        }
        let mut score = 0u8;
        if p.join("saves").is_dir() {
            score += 4;
        }
        if p.join("settings.ini").is_file() {
            score += 3;
        }
        if p.join("storage").is_dir() {
            score += 2;
        }
        if p.join("crashes.log").is_file() {
            score += 1;
        }
        let upper = name.to_ascii_uppercase();
        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score > *best_score)
        {
            best = Some((score, upper));
        }
    }
    best.map(|(_, id)| id)
}

/// Resolves the active Title ID directory name without hardcoding any title-specific ID:
/// 1. Existing 8-hex title folder inside `data_dir` (preserves per-folder/test isolation).
/// 2. Cached Title ID parsed from `<game_dir>/MicrosoftGame.config` (clean install before first run).
/// 3. Neutral `"00000000"` fallback (matches `reMono.exe` when no manifest is present).
pub fn resolve_title_id(data_dir: &Path) -> String {
    if let Some(found) = discover_title_id_in_data(data_dir) {
        return found;
    }
    if let Some(lock) = ACTIVE_TITLE_ID.get()
        && let Ok(guard) = lock.read()
        && let Some(cached) = guard.as_deref()
    {
        return cached.to_owned();
    }
    "00000000".to_owned()
}

pub fn title_data_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(resolve_title_id(data_dir))
}

pub fn data_dir(path: &Path) -> Result<PathBuf> {
    let dir = writable_dir(path)?;
    if let Some(id) = discover_title_id_in_data(&dir) {
        writable_dir(&dir.join(id))?;
    }
    Ok(dir)
}

pub fn is_launcher_exe(path: &Path) -> bool {
    let by_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| {
            n.eq_ignore_ascii_case("reMono-Launcher.exe")
                || n.eq_ignore_ascii_case("remono-launcher.exe")
                || n.eq_ignore_ascii_case("larp-launcher.exe")
        });
    if by_name {
        return true;
    }
    if let (Ok(given), Ok(current)) = (
        path.canonicalize(),
        std::env::current_exe().and_then(|p| p.canonicalize()),
    ) {
        return given == current;
    }
    false
}

pub fn validate_path(key: &str, path: &Path) -> Result<()> {
    match key {
        "gameDir" => {
            let abs = absolute(path)?;
            ensure!(
                resolve_game_exe(&abs).is_some(),
                "Select the folder containing MicrosoftGame.config and the title executable"
            );
            remember_title_id_from_game_dir(&abs);
        }
        "larpExe" => {
            ensure!(
                absolute(path)?.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
                "Select the reMono executable (reMono.exe)"
            );
            ensure!(
                !is_launcher_exe(path),
                "That is the launcher itself (reMono-Launcher.exe). Select reMono.exe instead."
            );
        }
        "dataDir" => {
            data_dir(path)?;
        }
        "cacheDir" => {
            writable_dir(path)?;
        }
        "shaderReplace" => {
            ensure!(
                path.as_os_str().is_empty() || absolute(path)?.is_dir(),
                "Select a shader replacement folder"
            );
        }
        "bindings" | "mfgUnlocker" => {
            let (ext, label) = if key == "bindings" {
                ("ini", "bindings.ini")
            } else {
                ("dll", "MFGUnlocker.dll")
            };
            ensure!(
                path.as_os_str().is_empty()
                    || (absolute(path)?.is_file()
                        && path
                            .extension()
                            .is_some_and(|given| given.eq_ignore_ascii_case(ext))),
                "{label} not found or invalid ({}): select an existing .{ext} file or leave empty for default",
                path.display()
            );
        }
        _ => anyhow::bail!("Unknown path field"),
    }
    Ok(())
}

pub fn migrate_core_exe(paths: &mut Paths, beside: Option<&Path>) -> bool {
    if (paths.larp_exe.as_os_str().is_empty() || !paths.larp_exe.is_file())
        && let Some(dir) = beside
    {
        for name in ["reMono.exe", "larp.exe"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                paths.larp_exe = candidate;
                return true;
            }
        }
    }
    false
}

/// Fast, bounded (<= 3 s) auto-detection of the game folder (`MicrosoftGame.config` + title executable)
/// across common local drives and user directories for the First-Boot Wizard.
pub fn auto_detect_game_dir(base: &Path, max_ms: u64) -> Option<PathBuf> {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_millis(max_ms.clamp(250, 3000));
    let beside = env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_owned));
    let cwd = env::current_dir().ok();

    // 1. Instant local checks (< 1 ms): env, game-dir.txt, parent/grandparent folders.
    if let Some(env_dir) = env::var_os("LARP_GAME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        && resolve_game_exe(&env_dir).is_some()
    {
        remember_title_id_from_game_dir(&env_dir);
        return Some(env_dir);
    }
    for root in [Some(base), beside.as_deref(), cwd.as_deref()].into_iter().flatten() {
        if let Some(found) = read_game_dir_txt(root)
            && resolve_game_exe(&found).is_some()
        {
            remember_title_id_from_game_dir(&found);
            return Some(found);
        }
        for anc in root.ancestors().take(4) {
            if resolve_game_exe(anc).is_some() {
                let p = anc.to_path_buf();
                remember_title_id_from_game_dir(&p);
                return Some(p);
            }
        }
    }

    // 2. Prioritize dedicated game folders across ALL drives first (< 20 ms), then Downloads/Desktop,
    //    then shallow drive roots — so `D:\Games\...` or `C:\Users\...\Downloads\...` is found immediately.
    let mut high_priority_roots: Vec<PathBuf> = Vec::new();
    let mut user_roots: Vec<PathBuf> = Vec::new();
    let mut drive_roots: Vec<PathBuf> = Vec::new();

    for letter in b'C'..=b'Z' {
        if Instant::now() >= deadline {
            break;
        }
        let drive = PathBuf::from(format!("{}:\\", letter as char));
        if !drive.is_dir() {
            continue;
        }
        for sub in ["Games", "XboxGames", "Jogos", "Program Files\\ModifiableWindowsApps"] {
            let p = drive.join(sub);
            if p.is_dir() {
                high_priority_roots.push(p);
            }
        }
        drive_roots.push(drive);
    }
    if let Some(home) = env::var_os("USERPROFILE").map(PathBuf::from) {
        for sub in ["Games", "Downloads", "Desktop"] {
            let p = home.join(sub);
            if p.is_dir() {
                user_roots.push(p);
            }
        }
    }

    let skip_dir = |name: &str| -> bool {
        let lower = name.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "$recycle.bin"
                | "system volume information"
                | "appdata"
                | "recovery"
                | "perflogs"
                | "msocache"
                | "node_modules"
                | "target"
                | "cache"
                | ".git"
                | "blobs"
                | "shaders"
        ) || lower.starts_with('.')
    };

    let scan_roots = |roots: &[PathBuf], max_depth: u8| -> Option<PathBuf> {
        for root in roots {
            if Instant::now() >= deadline {
                return None;
            }
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            let mut sub_dirs: Vec<PathBuf> = Vec::new();
            for entry in entries.flatten() {
                if Instant::now() >= deadline {
                    return None;
                }
                if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                if skip_dir(&entry.file_name().to_string_lossy()) {
                    continue;
                }
                let path = entry.path();
                if resolve_game_exe(&path).is_some() {
                    remember_title_id_from_game_dir(&path);
                    return Some(path);
                }
                if max_depth >= 2 {
                    sub_dirs.push(path);
                }
            }
            if max_depth >= 2 {
                for dir in sub_dirs {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    let Ok(sub_entries) = fs::read_dir(&dir) else {
                        continue;
                    };
                    for sub in sub_entries.flatten() {
                        if Instant::now() >= deadline {
                            return None;
                        }
                        if !sub.file_type().is_ok_and(|t| t.is_dir()) {
                            continue;
                        }
                        if skip_dir(&sub.file_name().to_string_lossy()) {
                            continue;
                        }
                        let sub_path = sub.path();
                        if resolve_game_exe(&sub_path).is_some() {
                            remember_title_id_from_game_dir(&sub_path);
                            return Some(sub_path);
                        }
                    }
                }
            }
        }
        None
    };

    if let Some(found) = scan_roots(&high_priority_roots, 2) {
        return Some(found);
    }
    if let Some(found) = scan_roots(&user_roots, 2) {
        return Some(found);
    }
    scan_roots(&drive_roots, 1)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSnapshot {
    pub saved_at: u64,
    pub reason: String,
    pub launch: LaunchOptions,
    pub settings: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSnapshotInfo {
    pub saved_at: u64,
    pub reason: String,
    pub console: String,
    pub resolution: String,
}

impl ConfigSnapshot {
    pub fn info(&self) -> ConfigSnapshotInfo {
        ConfigSnapshotInfo {
            saved_at: self.saved_at,
            reason: self.reason.clone(),
            console: self.launch.console.clone(),
            resolution: self.launch.resolution.clone(),
        }
    }
}

pub fn snapshot_path(base: &Path) -> PathBuf {
    base.join("config-backup.json")
}

pub fn save_snapshot(
    base: &Path,
    launch: &LaunchOptions,
    settings: &BTreeMap<String, String>,
    reason: &str,
) -> Result<ConfigSnapshotInfo> {
    let saved_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let snap = ConfigSnapshot {
        saved_at,
        reason: reason.to_owned(),
        launch: launch.clone(),
        settings: settings.clone(),
    };
    let path = snapshot_path(base);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&snap)?;
    fs::write(&tmp, bytes)?;
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path)?;
    }
    Ok(snap.info())
}

pub fn load_snapshot(base: &Path) -> Result<ConfigSnapshot> {
    let path = snapshot_path(base);
    let raw = fs::read_to_string(&path)
        .with_context(|| format!("No saved configuration backup found at {}", path.display()))?;
    serde_json::from_str(&raw).context("Parsing saved configuration backup")
}

pub fn snapshot_info(base: &Path) -> Option<ConfigSnapshotInfo> {
    load_snapshot(base).ok().map(|s| s.info())
}

pub const CUSTOM_PROFILE_SLOTS: u8 = 5;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomProfile {
    pub slot: u8,
    pub name: String,
    pub saved_at: u64,
    #[serde(default)]
    pub app_version: Option<String>,
    pub launch: LaunchOptions,
    pub settings: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProfileCompatIssue {
    pub key: String,
    /// `"newer_version" | "unknown" | "reset_default" | "adjusted" | "hardware_adjusted"`
    pub kind: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub reason: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProfileImportReport {
    pub slot: u8,
    pub profile_name: String,
    pub source_version: Option<String>,
    pub newer_version: bool,
    pub applied_settings: usize,
    pub issues: Vec<ProfileCompatIssue>,
}

/// Read-only preview returned BEFORE writing or applying an imported profile
/// (share code or `.json`), so the user can review all settings, compatibility
/// notices, VRAM estimate, and full-slot choices with double confirmation.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileImportPreview {
    pub profile_name: String,
    pub source_version: Option<String>,
    pub newer_version: bool,
    /// `Some(1..=5)` when a specific slot was targeted or an empty slot exists;
    /// `None` when all 5 slots are full and no slot was explicitly targeted
    /// (prevents silently overwriting Slot 1).
    pub suggested_slot: Option<u8>,
    pub all_slots_full: bool,
    pub info: CustomProfileInfo,
    pub launch: LaunchOptions,
    pub settings: BTreeMap<String, String>,
    pub issues: Vec<ProfileCompatIssue>,
}

pub const SHARE_CODE_PREFIX: &str = "REMONO1:";
pub const SHARE_CODE_V2_PREFIX: &str = "REMONO:";
const SHARE_BINARY_VERSION: u8 = 2;
const SHARE_FLAG_DEFLATE: u8 = 0x80;
const MAX_SHARE_CODE_BYTES: usize = 32 * 1024;
const MAX_SHARE_JSON_BYTES: usize = 128 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomProfileInfo {
    pub slot: u8,
    pub name: String,
    pub saved_at: u64,
    pub console: String,
    pub ps5_pro: bool,
    pub resolution: String,
    pub rt: String,
    pub upscaler: String,
    pub fg: String,
    pub fps_cap: String,
}

fn looks_like_ps5_pro(console: &str, settings: &BTreeMap<String, String>) -> bool {
    if console != "series-x" {
        return false;
    }
    const SIG: &[(&str, &str)] = &[
        ("bvh_quality", "ultra"),
        ("reflection_quality", "high"),
        ("global_illumination_quality", "high"),
        ("volumetrics_raymarch_resolution_unclamped", "on"),
        ("map_msaa", "on"),
        ("vrs_enabled", "on"),
        ("shadow_long_shadows", "on"),
        ("rt_lod_light_shadows", "on"),
    ];
    let matched = SIG
        .iter()
        .filter(|&&(k, v)| {
            settings
                .get(k)
                .is_some_and(|s| s.trim().eq_ignore_ascii_case(v))
        })
        .count();
    matched >= SIG.len() - 2
}

impl CustomProfile {
    pub fn info(&self) -> CustomProfileInfo {
        let up = self
            .settings
            .get("upscaler")
            .cloned()
            .unwrap_or_else(|| "default".to_owned());
        let up_mode = self
            .settings
            .get("upscaler_mode")
            .cloned()
            .unwrap_or_else(|| "default".to_owned());
        let upscaler = if up == "off" {
            "TAAU".to_owned()
        } else {
            let u = if up == "default" { "Auto" } else { up.as_str() };
            if up_mode == "default" {
                u.to_ascii_uppercase()
            } else {
                format!("{} {up_mode}", u.to_ascii_uppercase())
            }
        };
        let rr_on = self
            .settings
            .get("ray_reconstruction")
            .is_some_and(|v| v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("ultra"));
        let rt = if self.launch.rt == "off" {
            "RT Off".to_owned()
        } else if rr_on {
            "RT+RR".to_owned()
        } else {
            "RT".to_owned()
        };
        let fg = self
            .settings
            .get("frame_generation")
            .filter(|v| !v.eq_ignore_ascii_case("default") && !v.eq_ignore_ascii_case("off"))
            .map(|v| format!("FG {}", v.to_ascii_uppercase()))
            .unwrap_or_else(|| "FG Off".to_owned());
        let fps_cap = self
            .settings
            .get("frame_rate")
            .filter(|v| !v.eq_ignore_ascii_case("default"))
            .map(|v| format!("{v} FPS"))
            .unwrap_or_else(|| "30 FPS".to_owned());
        CustomProfileInfo {
            slot: self.slot,
            name: self.name.clone(),
            saved_at: self.saved_at,
            console: self.launch.console.clone(),
            ps5_pro: looks_like_ps5_pro(&self.launch.console, &self.settings),
            resolution: self.launch.resolution.clone(),
            rt,
            upscaler,
            fg,
            fps_cap,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CustomProfilesStore {
    profiles: BTreeMap<u8, CustomProfile>,
}

pub fn custom_profiles_path(base: &Path) -> PathBuf {
    base.join("custom-profiles.json")
}

/// Easy-access folder containing standalone `slot-1.json` .. `slot-5.json` files
/// so users can share/drop profile JSON files directly without ZIP scripts.
pub fn custom_profiles_dir(base: &Path) -> PathBuf {
    base.join("profiles")
}

fn custom_profile_slot_path(base: &Path, slot: u8) -> PathBuf {
    custom_profiles_dir(base).join(format!("slot-{slot}.json"))
}

/// Maps `"detailed"` alias -> canonical `"full"` so imported/shared profiles
/// never trip F9 HUD validation.
pub fn normalize_perf_overlay_mode(mode: &mut String) -> bool {
    if mode.trim().eq_ignore_ascii_case("detailed") {
        *mode = "full".to_owned();
        true
    } else {
        false
    }
}

fn write_slot_file(base: &Path, profile: &CustomProfile) -> Result<()> {
    let dir = custom_profiles_dir(base);
    fs::create_dir_all(&dir)?;
    let mut bytes = serde_json::to_vec_pretty(profile)?;
    bytes.push(b'\n');
    settings::atomic_write(&custom_profile_slot_path(base, profile.slot), &bytes)
}

fn load_custom_profiles_store(base: &Path) -> CustomProfilesStore {
    let path = custom_profiles_path(base);
    let mut store: CustomProfilesStore = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<CustomProfilesStore>(&raw).ok())
        .unwrap_or_default();
    let dir = custom_profiles_dir(base);
    let _ = fs::create_dir_all(&dir);
    for slot in 1..=CUSTOM_PROFILE_SLOTS {
        let slot_path = custom_profile_slot_path(base, slot);
        if let Ok(raw) = fs::read_to_string(&slot_path)
            && let Ok(mut profile) = serde_json::from_str::<CustomProfile>(&raw)
        {
            profile.slot = slot;
            normalize_perf_overlay_mode(&mut profile.launch.perf_overlay_mode);
            store.profiles.insert(slot, profile);
        } else if let Some(existing) = store.profiles.get_mut(&slot) {
            normalize_perf_overlay_mode(&mut existing.launch.perf_overlay_mode);
            let _ = write_slot_file(base, existing);
        }
    }
    store
}

fn save_custom_profiles_store(base: &Path, store: &CustomProfilesStore) -> Result<()> {
    let path = custom_profiles_path(base);
    let mut bytes = serde_json::to_vec_pretty(store)?;
    bytes.push(b'\n');
    settings::atomic_write(&path, &bytes)
}

pub fn list_custom_profiles(base: &Path) -> Vec<Option<CustomProfileInfo>> {
    let store = load_custom_profiles_store(base);
    (1..=CUSTOM_PROFILE_SLOTS)
        .map(|slot| store.profiles.get(&slot).map(CustomProfile::info))
        .collect()
}

pub fn save_custom_profile(
    base: &Path,
    slot: u8,
    name: &str,
    launch: &LaunchOptions,
    settings_map: &BTreeMap<String, String>,
) -> Result<Vec<Option<CustomProfileInfo>>> {
    ensure!(
        (1..=CUSTOM_PROFILE_SLOTS).contains(&slot),
        "Profile slot must be between 1 and {CUSTOM_PROFILE_SLOTS}"
    );
    let trimmed = name.trim();
    let final_name: String = if trimmed.is_empty() {
        format!("Profile {slot}")
    } else {
        trimmed.chars().take(32).collect()
    };
    let saved_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut clean_launch = launch.clone();
    normalize_perf_overlay_mode(&mut clean_launch.perf_overlay_mode);
    let profile = CustomProfile {
        slot,
        name: final_name,
        saved_at,
        app_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        launch: clean_launch,
        settings: settings_map.clone(),
    };
    let mut store = load_custom_profiles_store(base);
    write_slot_file(base, &profile)?;
    store.profiles.insert(slot, profile);
    save_custom_profiles_store(base, &store)?;
    Ok((1..=CUSTOM_PROFILE_SLOTS)
        .map(|s| store.profiles.get(&s).map(CustomProfile::info))
        .collect())
}

pub fn load_custom_profile(base: &Path, slot: u8) -> Result<CustomProfile> {
    ensure!(
        (1..=CUSTOM_PROFILE_SLOTS).contains(&slot),
        "Profile slot must be between 1 and {CUSTOM_PROFILE_SLOTS}"
    );
    let store = load_custom_profiles_store(base);
    store
        .profiles
        .get(&slot)
        .cloned()
        .with_context(|| format!("Profile slot {slot} is empty"))
}

pub fn delete_custom_profile(base: &Path, slot: u8) -> Result<Vec<Option<CustomProfileInfo>>> {
    ensure!(
        (1..=CUSTOM_PROFILE_SLOTS).contains(&slot),
        "Profile slot must be between 1 and {CUSTOM_PROFILE_SLOTS}"
    );
    let mut store = load_custom_profiles_store(base);
    store.profiles.remove(&slot);
    let _ = fs::remove_file(custom_profile_slot_path(base, slot));
    save_custom_profiles_store(base, &store)?;
    Ok((1..=CUSTOM_PROFILE_SLOTS)
        .map(|s| store.profiles.get(&s).map(CustomProfile::info))
        .collect())
}

fn encode_base64url(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        }
    }
    out
}

fn decode_base64url(input: &str) -> Result<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'-' | b'+' => Some(62),
            b'_' | b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    ensure!(clean.len() % 4 != 1, "Invalid share code length");
    let mut out = Vec::with_capacity((clean.len() * 3) / 4);
    for chunk in clean.chunks(4) {
        let a = val(chunk[0]).context("Invalid character in share code")?;
        let b = val(chunk[1]).context("Invalid character in share code")?;
        out.push((a << 2) | (b >> 4));
        if chunk.len() > 2 {
            let c = val(chunk[2]).context("Invalid character in share code")?;
            out.push((b << 4) | (c >> 2));
            if chunk.len() > 3 {
                let d = val(chunk[3]).context("Invalid character in share code")?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

fn parse_semver_tuple(v: &str) -> Option<(u32, u32, u32)> {
    let core = v.trim().trim_start_matches(['v', 'V']);
    let core = core.split(['-', '+']).next().unwrap_or(core);
    let mut parts = core.split('.');
    let maj = parts.next()?.parse().ok()?;
    let min = parts.next().unwrap_or("0").parse().ok()?;
    let pat = parts.next().unwrap_or("0").parse().ok()?;
    Some((maj, min, pat))
}

fn gpu_is_nvidia(gpu: Option<&str>) -> bool {
    gpu.is_some_and(|g| {
        let l = g.to_ascii_lowercase();
        l.contains("nvidia") || l.contains("geforce") || l.contains("quadro") || l.contains("rtx")
    })
}

fn gpu_is_rtx50(gpu: Option<&str>) -> bool {
    gpu.is_some_and(|g| {
        let l = g.to_ascii_lowercase();
        l.contains("rtx 50") || l.contains("blackwell")
    })
}

fn sanitize_launch_options(
    raw_launch: Option<&serde_json::Value>,
    hw: Option<&crate::hardware::Hardware>,
    issues: &mut Vec<ProfileCompatIssue>,
) -> LaunchOptions {
    let def = LaunchOptions::default();
    let mut opts = LaunchOptions::default();

    if let Some(obj) = raw_launch.and_then(|v| v.as_object()) {
        // Dynamically derive the exact serialized keys of `LaunchOptions` so this
        // sanitizer never drifts when fields are added in future releases.
        let def_val = serde_json::to_value(&def).unwrap_or(serde_json::Value::Object(Default::default()));
        let known_keys: std::collections::HashSet<&str> = def_val
            .as_object()
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default();
        // Deserialize known valid fields one-by-one via serde with graceful fallback if a single field has a wrong type.
        if let Ok(parsed) = serde_json::from_value::<LaunchOptions>(serde_json::Value::Object(obj.clone())) {
            opts = parsed;
        } else {
            // Merge valid individual fields so one corrupted field never wipes the rest of `launch`.
            let mut base_val = def_val.clone();
            if let Some(base_map) = base_val.as_object_mut() {
                for (k, v) in obj {
                    if !known_keys.contains(k.as_str()) {
                        continue;
                    }
                    let mut probe = base_map.clone();
                    probe.insert(k.clone(), v.clone());
                    if serde_json::from_value::<LaunchOptions>(serde_json::Value::Object(probe)).is_ok() {
                        base_map.insert(k.clone(), v.clone());
                    } else {
                        issues.push(ProfileCompatIssue {
                            key: format!("launch.{k}"),
                            kind: "reset_default".into(),
                            from: Some(v.to_string()),
                            to: Some("default".into()),
                            reason: "Invalid type for this option; reset to default".into(),
                        });
                    }
                }
            }
            opts = serde_json::from_value(base_val).unwrap_or_default();
        }
        for k in obj.keys() {
            if !known_keys.contains(k.as_str()) {
                issues.push(ProfileCompatIssue {
                    key: format!("launch.{k}"),
                    kind: "unknown".into(),
                    from: obj.get(k).map(|v| v.to_string()),
                    to: None,
                    reason: "Option not supported in this reMono version (ignored)".into(),
                });
            }
        }
    }

    // Normalize aliases first.
    if normalize_perf_overlay_mode(&mut opts.perf_overlay_mode) {
        issues.push(ProfileCompatIssue {
            key: "launch.perfOverlayMode".into(),
            kind: "adjusted".into(),
            from: Some("detailed".into()),
            to: Some("full".into()),
            reason: "Normalized alias to canonical HUD mode".into(),
        });
    }

    // Validate every enum/bound in LaunchOptions — reset ONLY invalid fields to default!
    macro_rules! check_str {
        ($field:ident, $name:literal, $valid:expr, $reason:literal) => {
            if !($valid) {
                let prev = opts.$field.clone();
                opts.$field = def.$field.clone();
                issues.push(ProfileCompatIssue {
                    key: format!("launch.{}", $name),
                    kind: "reset_default".into(),
                    from: Some(prev),
                    to: Some(opts.$field.clone()),
                    reason: $reason.into(),
                });
            }
        };
    }

    check_str!(
        console,
        "console",
        matches!(opts.console.as_str(), "series-x" | "series-s"),
        "Unsupported console profile; reset to default"
    );
    let res_ok = opts.resolution == DEFAULT
        || SETTINGS.iter().any(|d| {
            d.key == "resolution" && d.choices.iter().any(|c| c.text == opts.resolution)
        });
    if !res_ok {
        let prev = opts.resolution.clone();
        opts.resolution = DEFAULT.to_owned();
        issues.push(ProfileCompatIssue {
            key: "launch.resolution".into(),
            kind: "reset_default".into(),
            from: Some(prev),
            to: Some(DEFAULT.to_owned()),
            reason: "Unsupported resolution; reset to Auto/Monitor".into(),
        });
    }
    check_str!(
        dlss_preset,
        "dlssPreset",
        matches!(opts.dlss_preset.as_str(), "default" | "M" | "L" | "K" | "J" | "E" | "D" | "C" | "B" | "A"),
        "Unsupported DLSS preset; reset to default"
    );
    check_str!(
        dlss_int8,
        "dlssInt8",
        matches!(
            opts.dlss_int8.as_str(),
            "off" | "auto-precision" | "auto-performance" | "m-int8" | "m-perf" | "l-int8" | "l-perf"
        ),
        "Unsupported DLSS INT8 mode; reset to default"
    );
    check_str!(rt, "rt", matches!(opts.rt.as_str(), "hardware" | "off"), "Unsupported Ray Tracing mode; reset to default");
    check_str!(
        preload_no_depth,
        "preloadNoDepth",
        matches!(opts.preload_no_depth.as_str(), "off" | "drawn" | "auto" | "all" | "force"),
        "Unsupported shader preload mode; reset to default"
    );
    check_str!(
        shader_warm_profile,
        "shaderWarmProfile",
        matches!(opts.shader_warm_profile.as_str(), "auto" | "conservative" | "balanced" | "aggressive" | "max"),
        "Unsupported shader warm profile; reset to default"
    );
    check_str!(
        process_priority,
        "processPriority",
        matches!(opts.process_priority.as_str(), "normal" | "above-normal" | "high"),
        "Unsupported process priority; reset to default"
    );
    check_str!(
        ps_driver_mode,
        "psDriverMode",
        matches!(opts.ps_driver_mode.as_str(), "hid" | "sdl" | "off"),
        "Unsupported PlayStation driver mode; reset to default"
    );
    check_str!(
        ds_triggers_mode,
        "dsTriggersMode",
        matches!(opts.ds_triggers_mode.as_str(), "auto" | "on" | "off" | "test" | "demo"),
        "Unsupported DualSense trigger mode; reset to default"
    );
    check_str!(
        ds_trigger_rumble,
        "dsTriggerRumble",
        matches!(opts.ds_trigger_rumble.as_str(), "default" | "wall"),
        "Unsupported trigger rumble mode; reset to default"
    );
    check_str!(
        ds_haptics_mode,
        "dsHapticsMode",
        matches!(opts.ds_haptics_mode.as_str(), "auto" | "on" | "off"),
        "Unsupported DualSense haptics mode; reset to default"
    );
    check_str!(
        ds_touchpad,
        "dsTouchpad",
        matches!(opts.ds_touchpad.as_str(), "auto" | "split" | "map" | "off"),
        "Unsupported touchpad mode; reset to default"
    );
    check_str!(
        perf_overlay_mode,
        "perfOverlayMode",
        matches!(
            opts.perf_overlay_mode.as_str(),
            "off" | "mini" | "mini-larp" | "mini-remono" | "mini-reMono" | "summary" | "full" | "advanced"
        ),
        "Unsupported F9 HUD mode; reset to default"
    );
    check_str!(
        perf_overlay_corner,
        "perfOverlayCorner",
        matches!(opts.perf_overlay_corner.as_str(), "right" | "left"),
        "Unsupported F9 HUD corner; reset to default"
    );
    check_str!(
        perf_mem_unit,
        "perfMemUnit",
        matches!(opts.perf_mem_unit.as_str(), "gb" | "mb"),
        "Unsupported F9 memory unit; reset to default"
    );
    check_str!(
        hotkey_modifier,
        "hotkeyModifier",
        matches!(opts.hotkey_modifier.as_str(), "none" | "shift" | "insert"),
        "Unsupported hotkey modifier; reset to default"
    );
    check_str!(
        perf_graph_style,
        "perfGraphStyle",
        matches!(opts.perf_graph_style.as_str(), "equalizer" | "sparkline"),
        "Unsupported F9 graph style; reset to default"
    );
    check_str!(
        rebar_direct_mode,
        "rebarDirectMode",
        matches!(opts.rebar_direct_mode.as_str(), "auto" | "on" | "off"),
        "Unsupported ReBAR Direct mode; reset to default"
    );
    check_str!(
        overlay_theme,
        "overlayTheme",
        matches!(opts.overlay_theme.as_str(), "remono" | "larp" | "ember" | "obsidian" | "paper" | "zinc" | "chalk" | "ink"),
        "Unsupported overlay theme; reset to default"
    );

    if !opts.haptics_gain_db.is_none_or(|db| (-24..=24).contains(&db)) {
        let prev = opts.haptics_gain_db.map(|v| v.to_string());
        opts.haptics_gain_db = def.haptics_gain_db;
        issues.push(ProfileCompatIssue {
            key: "launch.hapticsGainDb".into(),
            kind: "reset_default".into(),
            from: prev,
            to: Some("default".into()),
            reason: "Out of range (-24..+24 dB); reset to default".into(),
        });
    }
    if opts.auto_save_backup_count > 100 {
        let prev = opts.auto_save_backup_count.to_string();
        opts.auto_save_backup_count = def.auto_save_backup_count;
        issues.push(ProfileCompatIssue {
            key: "launch.autoSaveBackupCount".into(),
            kind: "reset_default".into(),
            from: Some(prev),
            to: Some(opts.auto_save_backup_count.to_string()),
            reason: "Out of range (0..100); reset to default".into(),
        });
    }
    if !opts.mip_bias.is_none_or(f32::is_finite) {
        opts.mip_bias = None;
        issues.push(ProfileCompatIssue {
            key: "launch.mipBias".into(),
            kind: "reset_default".into(),
            from: Some("NaN".into()),
            to: Some("default".into()),
            reason: "Non-finite mip bias; reset to default".into(),
        });
    }
    if opts.subrender_workers != 0 && !(5..=8).contains(&opts.subrender_workers) {
        let prev = opts.subrender_workers.to_string();
        opts.subrender_workers = 0;
        issues.push(ProfileCompatIssue {
            key: "launch.subrenderWorkers".into(),
            kind: "reset_default".into(),
            from: Some(prev),
            to: Some("0 (Auto)".into()),
            reason: "Must be 0 (Auto) or 5..8; reset to Auto".into(),
        });
    }
    if !matches!(opts.frame_latency, 1 | 2) {
        let prev = opts.frame_latency.to_string();
        opts.frame_latency = 1;
        issues.push(ProfileCompatIssue {
            key: "launch.frameLatency".into(),
            kind: "reset_default".into(),
            from: Some(prev),
            to: Some("1".into()),
            reason: "Must be 1 or 2; reset to 1".into(),
        });
    }
    let bad_opt_keys: Vec<String> = opts
        .remono_opt_overrides
        .keys()
        .filter(|k| !REMONO_OPT_KEYS.contains(&k.as_str()))
        .cloned()
        .collect();
    for k in bad_opt_keys {
        let prev = opts.remono_opt_overrides.remove(&k);
        issues.push(ProfileCompatIssue {
            key: format!("opt.{k}"),
            kind: "unknown".into(),
            from: prev.map(|b| if b { "1" } else { "0" }.into()),
            to: None,
            reason: "Optimization flag not recognized in this reMono version (ignored)".into(),
        });
    }

    // Hardware compatibility adjustments on `launch`.
    if let Some(hw) = hw {
        if opts.rt == "hardware" && !hw.supports_rt {
            opts.rt = "off".into();
            issues.push(ProfileCompatIssue {
                key: "launch.rt".into(),
                kind: "hardware_adjusted".into(),
                from: Some("hardware".into()),
                to: Some("off".into()),
                reason: "Your GPU does not support hardware DXR Ray Tracing".into(),
            });
        }
        if opts.rebar_direct_mode == "on" && !hw.supports_rebar {
            opts.rebar_direct_mode = "auto".into();
            issues.push(ProfileCompatIssue {
                key: "launch.rebarDirectMode".into(),
                kind: "hardware_adjusted".into(),
                from: Some("on".into()),
                to: Some("auto".into()),
                reason: "Your GPU does not support Resizable BAR / SAM".into(),
            });
        }
    }
    opts
}

fn sanitize_settings_map(
    raw_settings: &BTreeMap<String, String>,
    hw: Option<&crate::hardware::Hardware>,
    issues: &mut Vec<ProfileCompatIssue>,
) -> BTreeMap<String, String> {
    let mut clean = BTreeMap::new();
    let mut wants_rr_raw = false;
    for (raw_k, raw_v) in raw_settings {
        // Normalize cross-engine INI aliases seamlessly so imported profiles carry over cleanly.
        if raw_k == "rr_raw" {
            if matches!(raw_v.trim().to_ascii_lowercase().as_str(), "on" | "1" | "true") {
                wants_rr_raw = true;
            }
            continue;
        }
        let mapped_k: &str = match raw_k.as_str() {
            "texture_upgrades_a_frame" => "max_tex_upgrades_per_frame",
            "decoration_texture_shift" => "decoration_resolution_shift",
            "people_texture_limit" => "ped_max_texture_quality",
            "people_props_texture_limit" => "ped_prop_max_texture_quality",
            "vehicle_texture_limit" => "vehicle_max_texture_quality",
            "weapon_texture_limit" => "weapon_max_texture_quality",
            other => other,
        };
        let k = mapped_k.to_owned();
        match settings::check_setting_value(&k, raw_v) {
            settings::SettingCheck::Default => {}
            settings::SettingCheck::Exact(canonical) => {
                clean.insert(k, canonical.to_owned());
            }
            settings::SettingCheck::Adjusted(canonical) => {
                clean.insert(k.clone(), canonical.to_owned());
                issues.push(ProfileCompatIssue {
                    key: k,
                    kind: "adjusted".into(),
                    from: Some(raw_v.clone()),
                    to: Some(canonical.to_owned()),
                    reason: "Adjusted to nearest valid supported value".into(),
                });
            }
            settings::SettingCheck::Unknown => {
                issues.push(ProfileCompatIssue {
                    key: raw_k.clone(),
                    kind: "unknown".into(),
                    from: Some(raw_v.clone()),
                    to: None,
                    reason: "Setting not recognized in this reMono version (ignored)".into(),
                });
            }
            settings::SettingCheck::LaunchOnly => {
                issues.push(ProfileCompatIssue {
                    key: raw_k.clone(),
                    kind: "unknown".into(),
                    from: Some(raw_v.clone()),
                    to: None,
                    reason: "Launch-only option cannot be stored in settings.ini (ignored)".into(),
                });
            }
            settings::SettingCheck::Invalid => {
                issues.push(ProfileCompatIssue {
                    key: raw_k.clone(),
                    kind: "reset_default".into(),
                    from: Some(raw_v.clone()),
                    to: Some("default".into()),
                    reason: "Value unsupported in this version; reset to default".into(),
                });
            }
        }
    }
    if wants_rr_raw
        && clean.get("ray_reconstruction").is_some_and(|v| v == "on")
    {
        clean.insert("ray_reconstruction".into(), "ultra".into());
    }

    if let Some(hw) = hw {
        let is_nvidia = gpu_is_nvidia(hw.gpu.as_deref());
        let is_rtx50 = gpu_is_rtx50(hw.gpu.as_deref());
        if !hw.supports_dlss {
            if clean.get("upscaler").is_some_and(|v| v == "dlss") {
                clean.insert("upscaler".into(), "fsr".into());
                issues.push(ProfileCompatIssue {
                    key: "upscaler".into(),
                    kind: "hardware_adjusted".into(),
                    from: Some("dlss".into()),
                    to: Some("fsr".into()),
                    reason: "DLSS requires an NVIDIA RTX GPU; switched to FSR".into(),
                });
            }
            if clean.get("frame_generator").is_some_and(|v| v == "dlss") {
                clean.insert("frame_generator".into(), "fsr".into());
                issues.push(ProfileCompatIssue {
                    key: "frame_generator".into(),
                    kind: "hardware_adjusted".into(),
                    from: Some("dlss".into()),
                    to: Some("fsr".into()),
                    reason: "DLSS Frame Generation requires an NVIDIA RTX GPU; switched to FSR".into(),
                });
            }
            if let Some(prev) = clean.get("neural_rendering").cloned().filter(|v| v != "off") {
                clean.insert("neural_rendering".into(), "off".into());
                issues.push(ProfileCompatIssue {
                    key: "neural_rendering".into(),
                    kind: "hardware_adjusted".into(),
                    from: Some(prev),
                    to: Some("off".into()),
                    reason: "DLSS 5 Neural Rendering requires an NVIDIA RTX GPU".into(),
                });
            }
        }
        if (!hw.supports_dlss || !hw.supports_rt)
            && let Some(prev) = clean.get("ray_reconstruction").cloned().filter(|v| v != "off")
        {
            clean.insert("ray_reconstruction".into(), "off".into());
            issues.push(ProfileCompatIssue {
                key: "ray_reconstruction".into(),
                kind: "hardware_adjusted".into(),
                from: Some(prev),
                to: Some("off".into()),
                reason: "Ray Reconstruction requires an NVIDIA RTX GPU with DXR".into(),
            });
        }
        if !is_nvidia
            && let Some(prev) = clean.get("reflex").cloned().filter(|v| v != "off")
        {
            clean.insert("reflex".into(), "off".into());
            issues.push(ProfileCompatIssue {
                key: "reflex".into(),
                kind: "hardware_adjusted".into(),
                from: Some(prev),
                to: Some("off".into()),
                reason: "NVIDIA Reflex is NVIDIA-only; switched to off".into(),
            });
        }
        if let Some(fg_val) = clean.get("frame_generation").cloned() {
            let requested = fg_val
                .trim_end_matches(['x', 'X'])
                .parse::<u32>()
                .unwrap_or(0);
            if requested >= 2 {
                let fg_gen = clean
                    .get("frame_generator")
                    .map(String::as_str)
                    .unwrap_or(if hw.supports_dlss { "dlss" } else { "fsr" });
                let max_mult = match fg_gen {
                    "dlss" if hw.supports_dlss && is_rtx50 => 6,
                    "dlss" if hw.supports_dlss => 2,
                    "xess" if hw.is_intel_arc => 4,
                    _ => 2,
                };
                if requested > max_mult {
                    let clamped = format!("{max_mult}x");
                    clean.insert("frame_generation".into(), clamped.clone());
                    issues.push(ProfileCompatIssue {
                        key: "frame_generation".into(),
                        kind: "hardware_adjusted".into(),
                        from: Some(fg_val),
                        to: Some(clamped),
                        reason: format!("Active generator/GPU caps Frame Generation at {max_mult}x"),
                    });
                }
            }
        }
    }

    clean
}

/// Sanitizes an already-stored `CustomProfile` against the current engine table
/// and detected hardware before applying it (`load_custom_profile`), ensuring a
/// manually dropped or older/newer `slot-N.json` never aborts loading.
pub fn sanitize_loaded_profile(
    prof: &CustomProfile,
    hw: Option<&crate::hardware::Hardware>,
) -> (CustomProfile, ProfileImportReport) {
    let mut issues = Vec::new();
    let cur_ver = env!("CARGO_PKG_VERSION");
    let newer_version = prof
        .app_version
        .as_deref()
        .and_then(parse_semver_tuple)
        .zip(parse_semver_tuple(cur_ver))
        .is_some_and(|(src, cur)| src > cur);
    if newer_version {
        issues.push(ProfileCompatIssue {
            key: "version".into(),
            kind: "newer_version".into(),
            from: prof.app_version.clone(),
            to: Some(cur_ver.to_owned()),
            reason: "Profile was exported from a newer reMono version; unsupported fields were ignored or reset".into(),
        });
    }
    let launch_val = serde_json::to_value(&prof.launch).ok();
    let launch = sanitize_launch_options(launch_val.as_ref(), hw, &mut issues);
    let settings = sanitize_settings_map(&prof.settings, hw, &mut issues);
    let clean = CustomProfile {
        slot: prof.slot,
        name: prof.name.clone(),
        saved_at: prof.saved_at,
        app_version: prof.app_version.clone(),
        launch,
        settings: settings.clone(),
    };
    let report = ProfileImportReport {
        slot: clean.slot,
        profile_name: clean.name.clone(),
        source_version: prof.app_version.clone(),
        newer_version,
        applied_settings: settings.len(),
        issues,
    };
    (clean, report)
}

const COMPACT_RES_TABLE: &[&str] = &[
    "default",
    "960x540",
    "1024x576",
    "1152x648",
    "1280x720",
    "1280x800",
    "1366x768",
    "1440x900",
    "1600x900",
    "1664x936",
    "1680x1050",
    "1920x1080",
    "1920x1200",
    "2560x1080",
    "2560x1440",
    "2560x1600",
    "3440x1440",
    "3840x1600",
    "3840x2160",
    "5120x2160",
    "5120x2880",
];

fn write_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(((v as u8) & 0x7F) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_varint(data: &[u8], pos: &mut usize) -> Result<u64> {
    let mut out = 0u64;
    let mut shift = 0u32;
    loop {
        ensure!(*pos < data.len(), "Truncated varint in profile code");
        let b = data[*pos];
        *pos += 1;
        ensure!(shift < 64, "Overflowing varint in profile code");
        out |= u64::from(b & 0x7F) << shift;
        if b & 0x80 == 0 {
            return Ok(out);
        }
        shift += 7;
    }
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    write_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn read_str(data: &[u8], pos: &mut usize) -> Result<String> {
    let len = read_varint(data, pos)? as usize;
    ensure!(len <= MAX_SHARE_JSON_BYTES && *pos + len <= data.len(), "Truncated string in profile code");
    let slice = &data[*pos..*pos + len];
    *pos += len;
    String::from_utf8(slice.to_vec()).context("Invalid UTF-8 string in profile code")
}

fn write_enum_or_str(out: &mut Vec<u8>, val: &str, table: &[&str]) {
    if let Some(idx) = table.iter().position(|t| t.eq_ignore_ascii_case(val)) {
        out.push(idx as u8);
    } else {
        out.push(0xFF);
        write_str(out, val);
    }
}

fn read_enum_or_str(data: &[u8], pos: &mut usize, table: &[&str]) -> Result<String> {
    ensure!(*pos < data.len(), "Truncated enum in profile code");
    let tag = data[*pos];
    *pos += 1;
    if tag == 0xFF {
        read_str(data, pos)
    } else {
        table
            .get(tag as usize)
            .map(|s| (*s).to_owned())
            .context("Unknown enum index in profile code")
    }
}

fn encode_compact_profile_v2(profile: &CustomProfile) -> Result<String> {
    use std::io::Write;
    let ver = profile
        .app_version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(env!("CARGO_PKG_VERSION"));

    let mut body = Vec::with_capacity(128);
    write_str(&mut body, profile.name.trim());

    // Encode ONLY non-default LaunchOptions fields as compact tagged deltas.
    let def_l = LaunchOptions::default();
    let l = &profile.launch;
    let mut launch_buf = Vec::new();
    let mut launch_count = 0u8;

    macro_rules! push_enum {
        ($tag:expr, $cur:expr, $def:expr, $tbl:expr) => {
            if $cur != $def {
                launch_count += 1;
                launch_buf.push($tag);
                write_enum_or_str(&mut launch_buf, $cur, $tbl);
            }
        };
    }
    macro_rules! push_bool {
        ($tag:expr, $cur:expr, $def:expr) => {
            if $cur != $def {
                launch_count += 1;
                launch_buf.push($tag);
                launch_buf.push(u8::from($cur));
            }
        };
    }
    macro_rules! push_u8 {
        ($tag:expr, $cur:expr, $def:expr) => {
            if $cur != $def {
                launch_count += 1;
                launch_buf.push($tag);
                launch_buf.push($cur);
            }
        };
    }
    macro_rules! push_opt_u64 {
        ($tag:expr, $cur:expr, $def:expr) => {
            if $cur != $def {
                launch_count += 1;
                launch_buf.push($tag);
                write_varint(&mut launch_buf, $cur.unwrap_or(0));
            }
        };
    }

    push_enum!(0x01, &l.console, &def_l.console, &["series-x", "series-s"]);
    push_enum!(0x02, &l.resolution, &def_l.resolution, COMPACT_RES_TABLE);
    push_enum!(0x03, &l.rt, &def_l.rt, &["hardware", "off", "software"]);
    push_enum!(0x04, &l.preload_no_depth, &def_l.preload_no_depth, &["auto", "off", "drawn", "all", "force"]);
    push_enum!(0x05, &l.rebar_direct_mode, &def_l.rebar_direct_mode, &["auto", "on", "off"]);
    push_opt_u64!(0x06, l.stream_budget, def_l.stream_budget);
    push_opt_u64!(0x07, l.card_budget, def_l.card_budget);
    push_u8!(0x08, l.frame_latency, def_l.frame_latency);
    push_bool!(0x09, l.low_vram_fg, def_l.low_vram_fg);
    push_bool!(0x0A, l.lazy_pipelines, def_l.lazy_pipelines);
    push_enum!(0x0B, &l.vrs_mode, &def_l.vrs_mode, &["auto", "foveated", "off"]);
    push_enum!(0x0C, &l.rr_toksvig, &def_l.rr_toksvig, &["1.0", "0.5", "off"]);
    if l.dlss_preset != def_l.dlss_preset {
        launch_count += 1;
        launch_buf.push(0x0D);
        write_str(&mut launch_buf, &l.dlss_preset);
    }
    push_enum!(0x0E, &l.engine_mode, &def_l.engine_mode, &["auto", "modern", "legacy"]);
    push_bool!(0x0F, l.async_compute, def_l.async_compute);
    push_bool!(0x10, l.ultrawide, def_l.ultrawide);
    push_bool!(0x11, l.allow_tearing, def_l.allow_tearing);
    push_bool!(0x12, l.vsync, def_l.vsync);
    push_bool!(0x13, l.force_mesh_emulation, def_l.force_mesh_emulation);
    push_u8!(0x14, l.subrender_workers, def_l.subrender_workers);
    push_opt_u64!(0x15, l.mesh_ring_mb.map(u64::from), def_l.mesh_ring_mb.map(u64::from));

    // Catch-all compact JSON delta for any other non-default LaunchOptions fields (100% lossless).
    const PACKED_LAUNCH_KEYS: &[&str] = &[
        "console", "resolution", "rt", "preloadNoDepth", "rebarDirectMode",
        "streamBudget", "cardBudget", "frameLatency", "lowVramFg", "lazyPipelines",
        "vrsMode", "rrToksvig", "dlssPreset", "engineMode", "asyncCompute",
        "ultrawide", "allowTearing", "vsync", "forceMeshEmulation",
        "subrenderWorkers", "meshRingMb",
        // Host/UI-local preferences that do not belong in a shared graphics profile
        "gpuAdapter", "firstBootDone", "language", "uiMode", "autoSaveBackupCount",
        "includePrereleases", "discordRpc", "discordRpcAppId", "keepGameplayLogs",
        "diagnosticCapture", "cardTimes", "diagnosticPresentmon", "shaderTier",
        "shaderWarmProfile", "perfOverlay", "perfOverlayMode", "perfOverlayCorner",
        "perfMemUnit", "perfGraphStyle", "overlayTheme", "skipIntro", "loadingArt",
        "psDriverMode", "dsTriggersMode", "dsTriggers", "dsTriggerStrength",
        "dsTriggerRumble", "dsLightbar", "dsHapticsMode", "dsHaptics", "hapticsGainDb",
        "dsTouchpad", "useMfgUnlocker", "mfgUnlocker", "noMods",
    ];
    let cur_val = serde_json::to_value(l)?;
    let def_val = serde_json::to_value(&def_l)?;
    let mut extra_launch = serde_json::Map::new();
    if let (Some(co), Some(do_)) = (cur_val.as_object(), def_val.as_object()) {
        for (k, v) in co {
            if PACKED_LAUNCH_KEYS.contains(&k.as_str()) {
                continue;
            }
            if do_.get(k) != Some(v) {
                extra_launch.insert(k.clone(), v.clone());
            }
        }
    }
    if !extra_launch.is_empty() {
        launch_count += 1;
        launch_buf.push(0xFE);
        let s = serde_json::to_string(&serde_json::Value::Object(extra_launch))?;
        write_str(&mut launch_buf, &s);
    }

    body.push(launch_count);
    body.extend_from_slice(&launch_buf);

    // Encode ONLY non-default settings: 2 bytes [setting_idx, choice_idx] for known settings!
    let active_settings: Vec<(&String, &String)> = profile
        .settings
        .iter()
        .filter(|(_, v)| !v.is_empty() && !v.eq_ignore_ascii_case("default"))
        .collect();
    write_varint(&mut body, active_settings.len() as u64);
    for (k, v) in active_settings {
        if let Some((s_idx, def)) = crate::settings::SETTINGS
            .iter()
            .enumerate()
            .find(|(idx, d)| *idx < 255 && d.key == k.as_str())
            && let Some(c_idx) = def
                .choices
                .iter()
                .position(|c| c.text.eq_ignore_ascii_case(v.as_str()))
            && c_idx < 255
        {
            body.push(s_idx as u8);
            body.push(c_idx as u8);
        } else {
            body.push(0xFF);
            write_str(&mut body, k);
            write_str(&mut body, v);
        }
    }

    // Raw DEFLATE (zero 18-byte GZIP header) only if it actually shrinks the payload!
    let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(&body)?;
    let deflated = enc.finish()?;

    let mut blob = Vec::with_capacity(1 + body.len().min(deflated.len()));
    if deflated.len() < body.len() {
        blob.push(SHARE_BINARY_VERSION | SHARE_FLAG_DEFLATE);
        blob.extend_from_slice(&deflated);
    } else {
        blob.push(SHARE_BINARY_VERSION);
        blob.extend_from_slice(&body);
    }
    Ok(format!("{SHARE_CODE_V2_PREFIX}{ver}:{}", encode_base64url(&blob)))
}

fn decode_compact_profile_v2_to_json(ver: &str, payload: &str) -> Result<String> {
    use std::io::Read;
    let blob = decode_base64url(payload)?;
    ensure!(!blob.is_empty(), "Empty compact profile code");
    let header = blob[0];
    let codec_ver = header & 0x7F;
    ensure!(
        codec_ver == SHARE_BINARY_VERSION,
        "Unsupported compact profile format version {codec_ver} — update reMono Launcher"
    );
    let body: Vec<u8> = if header & SHARE_FLAG_DEFLATE != 0 {
        let dec = flate2::read::DeflateDecoder::new(&blob[1..]);
        let mut out = Vec::new();
        dec.take((MAX_SHARE_JSON_BYTES + 1) as u64)
            .read_to_end(&mut out)
            .context("Corrupted compressed profile code")?;
        ensure!(
            out.len() <= MAX_SHARE_JSON_BYTES,
            "Decompressed profile exceeds safety limit (128 KiB)"
        );
        out
    } else {
        ensure!(
            blob.len() - 1 <= MAX_SHARE_JSON_BYTES,
            "Profile exceeds safety limit (128 KiB)"
        );
        blob[1..].to_vec()
    };

    let mut pos = 0usize;
    let name = read_str(&body, &mut pos)?;
    ensure!(pos < body.len(), "Truncated launch section in profile code");
    let launch_count = body[pos];
    pos += 1;

    let mut launch_obj = serde_json::Map::new();
    for _ in 0..launch_count {
        ensure!(pos < body.len(), "Truncated launch tag in profile code");
        let tag = body[pos];
        pos += 1;
        let read_bool = |data: &[u8], p: &mut usize| -> Result<bool> {
            ensure!(*p < data.len(), "Truncated bool in profile code");
            let v = data[*p] != 0;
            *p += 1;
            Ok(v)
        };
        let read_u8 = |data: &[u8], p: &mut usize| -> Result<u8> {
            ensure!(*p < data.len(), "Truncated byte in profile code");
            let v = data[*p];
            *p += 1;
            Ok(v)
        };
        match tag {
            0x01 => { launch_obj.insert("console".into(), read_enum_or_str(&body, &mut pos, &["series-x", "series-s"])?.into()); }
            0x02 => { launch_obj.insert("resolution".into(), read_enum_or_str(&body, &mut pos, COMPACT_RES_TABLE)?.into()); }
            0x03 => { launch_obj.insert("rt".into(), read_enum_or_str(&body, &mut pos, &["hardware", "off", "software"])?.into()); }
            0x04 => { launch_obj.insert("preloadNoDepth".into(), read_enum_or_str(&body, &mut pos, &["auto", "off", "drawn", "all", "force"])?.into()); }
            0x05 => { launch_obj.insert("rebarDirectMode".into(), read_enum_or_str(&body, &mut pos, &["auto", "on", "off"])?.into()); }
            0x06 => {
                let n = read_varint(&body, &mut pos)?;
                launch_obj.insert("streamBudget".into(), if n == 0 { serde_json::Value::Null } else { n.into() });
            }
            0x07 => {
                let n = read_varint(&body, &mut pos)?;
                launch_obj.insert("cardBudget".into(), if n == 0 { serde_json::Value::Null } else { n.into() });
            }
            0x08 => { launch_obj.insert("frameLatency".into(), read_u8(&body, &mut pos)?.into()); }
            0x09 => { launch_obj.insert("lowVramFg".into(), read_bool(&body, &mut pos)?.into()); }
            0x0A => { launch_obj.insert("lazyPipelines".into(), read_bool(&body, &mut pos)?.into()); }
            0x0B => { launch_obj.insert("vrsMode".into(), read_enum_or_str(&body, &mut pos, &["auto", "foveated", "off"])?.into()); }
            0x0C => { launch_obj.insert("rrToksvig".into(), read_enum_or_str(&body, &mut pos, &["1.0", "0.5", "off"])?.into()); }
            0x0D => { launch_obj.insert("dlssPreset".into(), read_str(&body, &mut pos)?.into()); }
            0x0E => { launch_obj.insert("engineMode".into(), read_enum_or_str(&body, &mut pos, &["auto", "modern", "legacy"])?.into()); }
            0x0F => { launch_obj.insert("asyncCompute".into(), read_bool(&body, &mut pos)?.into()); }
            0x10 => { launch_obj.insert("ultrawide".into(), read_bool(&body, &mut pos)?.into()); }
            0x11 => { launch_obj.insert("allowTearing".into(), read_bool(&body, &mut pos)?.into()); }
            0x12 => { launch_obj.insert("vsync".into(), read_bool(&body, &mut pos)?.into()); }
            0x13 => { launch_obj.insert("forceMeshEmulation".into(), read_bool(&body, &mut pos)?.into()); }
            0x14 => { launch_obj.insert("subrenderWorkers".into(), read_u8(&body, &mut pos)?.into()); }
            0x15 => {
                let n = read_varint(&body, &mut pos)?;
                launch_obj.insert("meshRingMb".into(), if n == 0 { serde_json::Value::Null } else { n.into() });
            }
            0xFE => {
                let extra_str = read_str(&body, &mut pos)?;
                if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&extra_str) {
                    for (k, v) in map {
                        launch_obj.insert(k, v);
                    }
                }
            }
            other => anyhow::bail!("Unknown launch field tag 0x{other:02x} in profile code"),
        }
    }

    let settings_count = read_varint(&body, &mut pos)? as usize;
    ensure!(settings_count <= 512, "Too many settings in profile code");
    let mut settings_obj = serde_json::Map::new();
    for _ in 0..settings_count {
        ensure!(pos < body.len(), "Truncated setting entry in profile code");
        let s_idx = body[pos];
        pos += 1;
        if s_idx == 0xFF {
            let k = read_str(&body, &mut pos)?;
            let v = read_str(&body, &mut pos)?;
            settings_obj.insert(k, v.into());
        } else {
            ensure!(pos < body.len(), "Truncated setting choice in profile code");
            let c_idx = body[pos] as usize;
            pos += 1;
            let def = crate::settings::SETTINGS
                .get(s_idx as usize)
                .with_context(|| format!("Unknown setting index {s_idx} in profile code"))?;
            let choice = def
                .choices
                .get(c_idx)
                .with_context(|| format!("Unknown choice index {c_idx} for {}", def.key))?;
            settings_obj.insert(def.key.to_owned(), choice.text.into());
        }
    }

    let mut root = serde_json::Map::new();
    root.insert("name".into(), name.into());
    if !ver.is_empty() {
        root.insert("appVersion".into(), ver.into());
    }
    root.insert("launch".into(), serde_json::Value::Object(launch_obj));
    root.insert("settings".into(), serde_json::Value::Object(settings_obj));
    serde_json::to_string(&serde_json::Value::Object(root)).context("Reconstructing profile JSON")
}

fn decode_share_code_to_json(raw_code: &str) -> Result<String> {
    use std::io::Read;
    let trimmed = raw_code
        .trim()
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '<' | '>'))
        .trim();
    ensure!(!trimmed.is_empty(), "Paste a REMONO:... profile code");
    ensure!(
        trimmed.len() <= MAX_SHARE_CODE_BYTES,
        "Share code is too large (max 32 KiB)"
    );
    // New compact format: `REMONO:<VER>:<base64url>`
    if let Some(rest) = trimmed
        .strip_prefix(SHARE_CODE_V2_PREFIX)
        .or_else(|| {
            let up = trimmed.get(..SHARE_CODE_V2_PREFIX.len())?;
            up.eq_ignore_ascii_case(SHARE_CODE_V2_PREFIX)
                .then(|| &trimmed[SHARE_CODE_V2_PREFIX.len()..])
        })
    {
        let (ver, payload) = rest
            .split_once(':')
            .context("Invalid REMONO:<VER>:<payload> profile code")?;
        let ver = ver.trim();
        ensure!(
            !ver.is_empty() && ver.len() <= 24 && ver.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+')),
            "Invalid version segment in REMONO:<VER>:<payload> code"
        );
        return decode_compact_profile_v2_to_json(ver, payload);
    }

    // Legacy v1.3.9 format: `REMONO1:<base64url(gzip(json))>` (kept 100% compatible)
    let payload = trimmed
        .strip_prefix(SHARE_CODE_PREFIX)
        .or_else(|| {
            let up = trimmed.get(..SHARE_CODE_PREFIX.len())?;
            up.eq_ignore_ascii_case(SHARE_CODE_PREFIX)
                .then(|| &trimmed[SHARE_CODE_PREFIX.len()..])
        })
        .context("Invalid profile code (must start with REMONO: or REMONO1:)")?;
    let gz = decode_base64url(payload)?;
    let dec = flate2::read::GzDecoder::new(gz.as_slice());
    let mut json_bytes = Vec::new();
    dec.take((MAX_SHARE_JSON_BYTES + 1) as u64)
        .read_to_end(&mut json_bytes)
        .context("Corrupted or invalid compressed profile code")?;
    ensure!(
        json_bytes.len() <= MAX_SHARE_JSON_BYTES,
        "Decompressed profile exceeds safety limit (128 KiB)"
    );
    String::from_utf8(json_bytes).context("Profile code is not valid UTF-8 JSON")
}

fn preview_profile_from_json_str(
    base: &Path,
    raw: &str,
    fallback_name: &str,
    target_slot: Option<u8>,
    hw: Option<&crate::hardware::Hardware>,
) -> Result<ProfileImportPreview> {
    let val: serde_json::Value =
        serde_json::from_str(raw).context("Parsing profile JSON")?;
    let obj = val
        .as_object()
        .context("Profile JSON must be a JSON object")?;

    let mut issues = Vec::new();
    let source_version = obj
        .get("appVersion")
        .or_else(|| obj.get("app_version"))
        .or_else(|| obj.get("version"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let cur_ver = env!("CARGO_PKG_VERSION");
    let newer_version = source_version
        .as_deref()
        .and_then(parse_semver_tuple)
        .zip(parse_semver_tuple(cur_ver))
        .is_some_and(|(src, cur)| src > cur);
    if newer_version {
        issues.push(ProfileCompatIssue {
            key: "version".into(),
            kind: "newer_version".into(),
            from: source_version.clone(),
            to: Some(cur_ver.to_owned()),
            reason: "Profile was exported from a newer reMono version; newer options may be ignored or reset to default".into(),
        });
    }

    let raw_launch = obj.get("launch");
    let launch = sanitize_launch_options(raw_launch, hw, &mut issues);

    let mut raw_settings = BTreeMap::new();
    if let Some(s_obj) = obj.get("settings").and_then(|v| v.as_object()) {
        for (k, v) in s_obj {
            let s = match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Bool(b) => if *b { "on" } else { "off" }.to_owned(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => {
                    issues.push(ProfileCompatIssue {
                        key: k.clone(),
                        kind: "reset_default".into(),
                        from: Some(v.to_string()),
                        to: Some("default".into()),
                        reason: "Non-scalar setting value; reset to default".into(),
                    });
                    continue;
                }
            };
            raw_settings.insert(k.clone(), s);
        }
    }
    let clean_settings = sanitize_settings_map(&raw_settings, hw, &mut issues);

    let existing = list_custom_profiles(base);
    let first_empty = (1..=CUSTOM_PROFILE_SLOTS)
        .find(|&s| existing.get((s - 1) as usize).is_some_and(Option::is_none));
    let all_slots_full = first_empty.is_none();
    let suggested_slot = target_slot
        .filter(|s| (1..=CUSTOM_PROFILE_SLOTS).contains(s))
        .or(first_empty);

    let raw_name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name);
    let name: String = raw_name.chars().take(32).collect();

    let preview_prof = CustomProfile {
        slot: suggested_slot.unwrap_or(1),
        name: name.clone(),
        saved_at: 0,
        app_version: source_version.clone(),
        launch: launch.clone(),
        settings: clean_settings.clone(),
    };
    let info = preview_prof.info();

    Ok(ProfileImportPreview {
        profile_name: name,
        source_version,
        newer_version,
        suggested_slot,
        all_slots_full,
        info,
        launch,
        settings: clean_settings,
        issues,
    })
}

pub fn preview_custom_profile_code(
    base: &Path,
    raw_code: &str,
    target_slot: Option<u8>,
    hw: Option<&crate::hardware::Hardware>,
) -> Result<ProfileImportPreview> {
    let json_str = decode_share_code_to_json(raw_code)?;
    preview_profile_from_json_str(base, &json_str, "Shared Profile", target_slot, hw)
}

pub fn preview_custom_profile_json(
    base: &Path,
    src_path: &Path,
    target_slot: Option<u8>,
    hw: Option<&crate::hardware::Hardware>,
) -> Result<ProfileImportPreview> {
    let raw = fs::read_to_string(src_path)
        .with_context(|| format!("Reading profile JSON {}", src_path.display()))?;
    ensure!(
        raw.len() <= MAX_SHARE_JSON_BYTES,
        "Profile JSON file exceeds safety limit (128 KiB)"
    );
    let fallback_name = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Profile");
    preview_profile_from_json_str(base, &raw, fallback_name, target_slot, hw)
}

fn import_profile_from_json_str(
    base: &Path,
    raw: &str,
    fallback_name: &str,
    target_slot: Option<u8>,
    hw: Option<&crate::hardware::Hardware>,
) -> Result<(ProfileImportReport, Vec<Option<CustomProfileInfo>>)> {
    let preview = preview_profile_from_json_str(base, raw, fallback_name, target_slot, hw)?;
    let slot = preview
        .suggested_slot
        .unwrap_or(1)
        .clamp(1, CUSTOM_PROFILE_SLOTS);
    let list = save_custom_profile(base, slot, &preview.profile_name, &preview.launch, &preview.settings)?;
    let report = ProfileImportReport {
        slot,
        profile_name: preview.profile_name,
        source_version: preview.source_version,
        newer_version: preview.newer_version,
        applied_settings: preview.settings.len(),
        issues: preview.issues,
    };
    Ok((report, list))
}

pub fn export_custom_profile_json(base: &Path, slot: u8, dst_path: &Path) -> Result<PathBuf> {
    let mut profile = load_custom_profile(base, slot)?;
    if profile.app_version.is_none() {
        profile.app_version = Some(env!("CARGO_PKG_VERSION").to_owned());
    }
    let mut bytes = serde_json::to_vec_pretty(&profile)?;
    bytes.push(b'\n');
    settings::atomic_write(dst_path, &bytes)?;
    Ok(dst_path.to_owned())
}

pub fn export_custom_profile_code(base: &Path, slot: u8) -> Result<String> {
    let mut profile = load_custom_profile(base, slot)?;
    if profile.app_version.is_none() {
        profile.app_version = Some(env!("CARGO_PKG_VERSION").to_owned());
    }
    encode_compact_profile_v2(&profile)
}

pub fn import_custom_profile_code(
    base: &Path,
    raw_code: &str,
    target_slot: Option<u8>,
    hw: Option<&crate::hardware::Hardware>,
) -> Result<(ProfileImportReport, Vec<Option<CustomProfileInfo>>)> {
    let json_str = decode_share_code_to_json(raw_code)?;
    import_profile_from_json_str(base, &json_str, "Shared Profile", target_slot, hw)
}

pub fn import_custom_profile_json(
    base: &Path,
    src_path: &Path,
    target_slot: Option<u8>,
    hw: Option<&crate::hardware::Hardware>,
) -> Result<(ProfileImportReport, Vec<Option<CustomProfileInfo>>)> {
    let raw = fs::read_to_string(src_path)
        .with_context(|| format!("Reading profile JSON {}", src_path.display()))?;
    ensure!(
        raw.len() <= MAX_SHARE_JSON_BYTES,
        "Profile JSON file exceeds safety limit (128 KiB)"
    );
    let fallback_name = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Profile");
    import_profile_from_json_str(base, &raw, fallback_name, target_slot, hw)
}

/// Builds clean factory-default `LaunchOptions` tailored to detected hardware,
/// preserving `first_boot_done` and the user's selected UI language.
pub fn factory_reset_launch(prev: &LaunchOptions, hw: &crate::hardware::Hardware) -> LaunchOptions {
    let mut launch = LaunchOptions::default();
    launch.preload_no_depth = hw.recommended_preload.clone();
    if let Some(vram) = hw.vram_bytes {
        if vram < 10 * 1024 * 1024 * 1024 {
            launch.console = "series-s".to_owned();
        }
        if vram < 12 * 1024 * 1024 * 1024 {
            launch.rebar_direct_mode = "off".to_owned();
        }
    }
    if !hw.supports_rebar {
        launch.rebar_direct_mode = "off".to_owned();
    }
    if !hw.supports_rt {
        launch.rt = "off".to_owned();
    }
    let gpu_lower = hw.gpu.as_deref().unwrap_or("").to_ascii_lowercase();
    launch.use_mfg_unlocker = gpu_lower.contains("rtx 20")
        || gpu_lower.contains("rtx 30")
        || gpu_lower.contains("rtx 40");
    launch.first_boot_done = prev.first_boot_done;
    if !prev.language.trim().is_empty() {
        launch.language = prev.language.clone();
    }
    launch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn community_links_are_fixed_and_the_registry_follows_the_update_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("launcher-config.json");
        let mut config = Config::default();
        config.community.fluxer_url = "https://example.org/mine".to_owned();
        config.community.mods_registry_url = "https://example.org/registry.json".to_owned();
        fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
        let loaded = Config::load(tmp.path()).unwrap().community;
        assert_eq!(loaded.fluxer_url, "https://fluxer.name/vednix");
        assert_eq!(loaded.mods_registry_url, "https://raw.githubusercontent.com/Vednix/reMono/main/mods-registry.json");

        config.community.git_url = "https://github.com/Someone/reMono-fork".to_owned();
        fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
        let loaded = Config::load(tmp.path()).unwrap().community;
        assert_eq!(loaded.git_url, "https://github.com/Someone/reMono-fork");
        assert_eq!(loaded.mods_registry_url, "https://raw.githubusercontent.com/Someone/reMono-fork/main/mods-registry.json");
    }

    #[test]
    fn corrupt_config_json_returns_clear_error_for_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("launcher-config.json"), b"{corrupt json").unwrap();
        assert!(Config::load(tmp.path()).is_err());
    }

    #[test]
    fn launcher_exe_cannot_be_selected_as_core_exe() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_launcher = tmp.path().join("reMono-Launcher.exe");
        fs::write(&fake_launcher, b"mz").unwrap();
        assert!(validate_path("larpExe", &fake_launcher).is_err());

        let core_exe = tmp.path().join("reMono.exe");
        fs::write(&core_exe, b"mz").unwrap();
        assert!(validate_path("larpExe", &core_exe).is_ok());
    }

    #[test]
    fn missing_game_exe_and_invalid_launch_options_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(validate_path("gameDir", tmp.path()).is_err());
        write_test_game_dir(tmp.path());
        assert!(validate_path("gameDir", tmp.path()).is_ok());

        let mut cfg = Config::default();
        cfg.launch.shader_warm_profile = "invalid-tier".into();
        assert!(cfg.validate().is_err());
        cfg.launch.shader_warm_profile = "balanced".into();
        cfg.launch.resolution = "9999x9999".into();
        assert!(cfg.validate().is_err());
        cfg.launch.resolution = "3840x2160".into();
        assert!(cfg.validate().is_ok());

        cfg.launch.subrender_workers = 0;
        assert!(cfg.validate().is_ok());
        cfg.launch.subrender_workers = 4;
        assert!(cfg.validate().is_err());
        cfg.launch.subrender_workers = 9;
        assert!(cfg.validate().is_err());
        cfg.launch.subrender_workers = 6;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn system_language_defaults_to_english_outside_portuguese() {
        assert_eq!(language_from_win_lang_id(0x0416), "pt-BR"); // pt-BR
        assert_eq!(language_from_win_lang_id(0x0816), "pt-BR"); // pt-PT
        assert_eq!(language_from_win_lang_id(0x0409), "en");    // en-US
        assert_eq!(language_from_win_lang_id(0x0809), "en");    // en-GB
        assert_eq!(language_from_win_lang_id(0x040A), "en");    // es-ES
        assert_eq!(language_from_win_lang_id(0x0411), "en");    // ja-JP
    }

    #[test]
    fn title_id_resolves_dynamically_from_manifest_and_data_dir() {
        let xml = r#"<Game configVersion="1"><TitleId>1a2b3c4d</TitleId></Game>"#;
        assert_eq!(parse_title_id_from_manifest(xml).as_deref(), Some("1A2B3C4D"));
        assert_eq!(parse_title_id_from_manifest("<Game><TitleId>00000000</TitleId></Game>"), None);

        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        fs::create_dir_all(data.join("CAFEBABE").join("saves")).unwrap();
        assert_eq!(resolve_title_id(&data), "CAFEBABE");
        assert_eq!(title_data_dir(&data), data.join("CAFEBABE"));
    }

    #[test]
    fn factory_reset_preserves_language_first_boot_and_adapts_hardware() {
        let mut prev = LaunchOptions::default();
        prev.console = "series-s".into();
        prev.resolution = "1280x720".into();
        prev.rt = "off".into();
        prev.rebar_direct_mode = "on".into();
        prev.first_boot_done = true;
        prev.language = "pt-BR".into();
        prev.ui_mode = "advanced".into();

        let hw_50 = crate::hardware::Hardware {
            gpu: Some("NVIDIA GeForce RTX 5070 Ti".into()),
            vram_bytes: Some(16 * (1 << 30)),
            gpus: Vec::new(),
            selected_gpu_token: "auto".into(),
            active_gpu_index: Some(1),
            multi_gpu: false,
            cpu_name: None,
            logical_cores: 16,
            total_ram_bytes: Some(64 * (1 << 30)),
            avail_ram_bytes: None,
            os: "windows".into(),
            os_build: 26100,
            recommended_preload: "all".into(),
            rebar_recommended: true,
            rebar_bios_enabled: Some(true),
            rebar_bar_bytes: Some(16 * (1 << 30)),
            supports_rt: true,
            supports_dlss: true,
            supports_mesh_shaders: true,
            supports_barycentrics: None,
            supports_rebar: true,
            is_intel_arc: false,
            desktop_width: Some(2560),
            desktop_height: Some(1440),
        };
        let reset = factory_reset_launch(&prev, &hw_50);
        assert_eq!(reset.console, "series-x");
        assert_eq!(reset.resolution, "default");
        assert_eq!(reset.rt, "hardware");
        assert_eq!(reset.rebar_direct_mode, "auto");
        assert_eq!(reset.preload_no_depth, "all");
        assert!(!reset.use_mfg_unlocker);
        assert!(reset.first_boot_done);
        assert_eq!(reset.language, "pt-BR");
        assert_eq!(reset.ui_mode, "simple");

        let mut hw_40 = hw_50;
        hw_40.gpu = Some("NVIDIA GeForce RTX 4070".into());
        hw_40.recommended_preload = "auto".into();
        let reset40 = factory_reset_launch(&prev, &hw_40);
        assert!(reset40.use_mfg_unlocker);
        assert_eq!(reset40.preload_no_depth, "auto");
    }

    #[test]
    fn custom_profile_slots_round_trip_detect_ps5_pro_and_validate_bounds() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(list_custom_profiles(tmp.path()), vec![None; 5]);

        let mut launch = LaunchOptions::default();
        launch.console = "series-x".into();
        launch.resolution = "2560x1440".into();
        launch.rt = "hardware".into();
        let mut settings_map = BTreeMap::new();
        for (k, v) in [
            ("bvh_quality", "ultra"),
            ("reflection_quality", "high"),
            ("global_illumination_quality", "high"),
            ("volumetrics_raymarch_resolution_unclamped", "on"),
            ("map_msaa", "on"),
            ("vrs_enabled", "on"),
            ("shadow_long_shadows", "on"),
            ("rt_lod_light_shadows", "on"),
            ("ray_reconstruction", "on"),
            ("upscaler", "dlss"),
            ("upscaler_mode", "quality"),
            ("frame_generation", "2x"),
            ("frame_rate", "60"),
        ] {
            settings_map.insert(k.to_owned(), v.to_owned());
        }

        // Invalid slots rejected
        assert!(save_custom_profile(tmp.path(), 0, "Bad", &launch, &settings_map).is_err());
        assert!(save_custom_profile(tmp.path(), 6, "Bad", &launch, &settings_map).is_err());

        // Save slot 2 and verify summary + PS5 Pro detection
        let list = save_custom_profile(tmp.path(), 2, "  My PS5 Pro  ", &launch, &settings_map).unwrap();
        assert_eq!(list.len(), 5);
        assert!(list[0].is_none());
        let info = list[1].as_ref().unwrap();
        assert_eq!(info.slot, 2);
        assert_eq!(info.name, "My PS5 Pro");
        assert!(info.ps5_pro);
        assert_eq!(info.rt, "RT+RR");
        assert_eq!(info.fg, "FG 2X");
        assert_eq!(info.fps_cap, "60 FPS");

        // Load slot 2 round-trips exact launch + settings
        let loaded = load_custom_profile(tmp.path(), 2).unwrap();
        assert_eq!(loaded.launch.resolution, "2560x1440");
        assert_eq!(loaded.settings.get("bvh_quality").map(String::as_str), Some("ultra"));

        // Delete slot 2 clears it cleanly
        let after = delete_custom_profile(tmp.path(), 2).unwrap();
        assert!(after[1].is_none());
        assert!(load_custom_profile(tmp.path(), 2).is_err());
    }

    #[test]
    fn share_code_round_trip_handles_discord_formatting_and_rejects_gzip_bombs() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let mut launch = LaunchOptions::default();
        launch.console = "series-s".into();
        launch.resolution = "1920x1080".into();
        launch.rt = "off".into();
        launch.stream_budget = Some(3072);
        let settings_map = BTreeMap::from([
            ("upscaler".to_owned(), "fsr".to_owned()),
            ("upscaler_mode".to_owned(), "performance".to_owned()),
            ("draw_scale".to_owned(), "70%".to_owned()),
        ]);
        save_custom_profile(tmp.path(), 1, "RX 5700 Sweetspot", &launch, &settings_map).unwrap();

        let code = export_custom_profile_code(tmp.path(), 1).unwrap();
        let expected_prefix = format!("{SHARE_CODE_V2_PREFIX}{}:", env!("CARGO_PKG_VERSION"));
        assert!(code.starts_with(&expected_prefix), "got: {code}");
        assert!(
            code.len() < 90,
            "compact REMONO:<VER>: code must be ultra-short, got {} chars: {code}",
            code.len()
        );

        // Simulate user pasting from Discord with backticks, lowercase prefix, and wrapped lines.
        let messy = format!("  `remono:{}\n`  ", &code[SHARE_CODE_V2_PREFIX.len()..]);
        let (report, list) = import_custom_profile_code(tmp.path(), &messy, Some(3), None).unwrap();
        assert_eq!(report.slot, 3);
        assert_eq!(report.profile_name, "RX 5700 Sweetspot");
        assert!(report.issues.is_empty(), "expected 0 issues, got {:?}", report.issues);
        assert_eq!(list[2].as_ref().unwrap().name, "RX 5700 Sweetspot");
        let loaded = load_custom_profile(tmp.path(), 3).unwrap();
        assert_eq!(loaded.launch.stream_budget, Some(3072));
        assert_eq!(loaded.settings.get("draw_scale").map(String::as_str), Some("70%"));

        // Legacy REMONO1: gzip codes must remain 100% importable.
        let legacy_json = serde_json::to_vec(&loaded).unwrap();
        let mut l_enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        l_enc.write_all(&legacy_json).unwrap();
        let legacy_code = format!("{SHARE_CODE_PREFIX}{}", encode_base64url(&l_enc.finish().unwrap()));
        let (leg_report, _) = import_custom_profile_code(tmp.path(), &legacy_code, Some(4), None).unwrap();
        assert_eq!(leg_report.profile_name, "RX 5700 Sweetspot");

        // Deflate / Gzip bombs (> 128 KiB decompressed) must be rejected cleanly.
        let big = vec![b'A'; 200 * 1024];
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        enc.write_all(&big).unwrap();
        let bomb_code = format!("{SHARE_CODE_PREFIX}{}", encode_base64url(&enc.finish().unwrap()));
        let err = import_custom_profile_code(tmp.path(), &bomb_code, Some(4), None).unwrap_err();
        assert!(err.to_string().contains("128 KiB"), "unexpected error: {err}");

        let mut d_enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        d_enc.write_all(&big).unwrap();
        let mut v2_bomb = vec![SHARE_BINARY_VERSION | SHARE_FLAG_DEFLATE];
        v2_bomb.extend_from_slice(&d_enc.finish().unwrap());
        let bomb_v2 = format!("REMONO:2.0.0:{}", encode_base64url(&v2_bomb));
        let err2 = import_custom_profile_code(tmp.path(), &bomb_v2, Some(4), None).unwrap_err();
        assert!(err2.to_string().contains("128 KiB"), "unexpected error: {err2}");
    }

    #[test]
    fn cross_version_and_cross_gpu_profile_import_reports_all_incompatible_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let hw_rx5700 = crate::hardware::Hardware {
            gpu: Some("AMD Radeon RX 5700".into()),
            vram_bytes: Some(8 * 1024 * 1024 * 1024),
            gpus: Vec::new(),
            selected_gpu_token: "auto".into(),
            active_gpu_index: Some(1),
            multi_gpu: false,
            cpu_name: Some("AMD Ryzen 5 5500".into()),
            logical_cores: 12,
            total_ram_bytes: Some(32 * 1024 * 1024 * 1024),
            avail_ram_bytes: Some(20 * 1024 * 1024 * 1024),
            os: "Windows 11".into(),
            os_build: 26100,
            recommended_preload: "drawn".into(),
            rebar_recommended: false,
            rebar_bios_enabled: Some(false),
            rebar_bar_bytes: None,
            supports_rt: false,
            supports_dlss: false,
            supports_mesh_shaders: false,
            supports_barycentrics: Some(false),
            supports_rebar: false,
            is_intel_arc: false,
            desktop_width: Some(1920),
            desktop_height: Some(1080),
        };

        // Newer version + unknown launch & settings keys + invalid enum + intermediate % + RTX 50 features
        let foreign_json = r#"{
            "name": "RTX 5090 Ultra Share",
            "appVersion": "2.5.0",
            "launch": {
                "console": "series-x",
                "resolution": "9999x9999",
                "rt": "hardware",
                "rebarDirectMode": "on",
                "perfOverlayMode": "detailed",
                "futureModernField": "enabled",
                "remonoOptOverrides": {
                    "LARP_REMONO_FUTURE_OPT": true
                }
            },
            "settings": {
                "upscaler": "dlss",
                "frame_generator": "dlss",
                "frame_generation": "6x",
                "ray_reconstruction": "ultra",
                "neural_rendering": "on",
                "reflex": "boost",
                "draw_scale": "75%",
                "traffic_density": "60%",
                "water_quality": "hyper_mega_future",
                "future_setting_2099": "on",
                "motion_blur": "off"
            }
        }"#;
        let json_path = tmp.path().join("rtx5090.json");
        fs::write(&json_path, foreign_json).unwrap();

        let (report, _list) =
            import_custom_profile_json(tmp.path(), &json_path, None, Some(&hw_rx5700)).unwrap();
        assert_eq!(report.slot, 1, "first empty slot should be picked");
        assert!(report.newer_version);
        assert_eq!(report.source_version.as_deref(), Some("2.5.0"));

        let loaded = load_custom_profile(tmp.path(), 1).unwrap();
        // Invalid/incompatible launch fields sanitized cleanly
        assert_eq!(loaded.launch.resolution, "default");
        assert_eq!(loaded.launch.rt, "off");
        assert_eq!(loaded.launch.rebar_direct_mode, "auto");
        assert_eq!(loaded.launch.perf_overlay_mode, "full");
        assert!(loaded.launch.remono_opt_overrides.is_empty());

        // Settings sanitized & hardware-adapted cleanly without aborting
        assert_eq!(loaded.settings.get("upscaler").map(String::as_str), Some("fsr"));
        assert_eq!(loaded.settings.get("frame_generator").map(String::as_str), Some("fsr"));
        assert_eq!(loaded.settings.get("frame_generation").map(String::as_str), Some("2x"));
        assert_eq!(loaded.settings.get("ray_reconstruction").map(String::as_str), Some("off"));
        assert_eq!(loaded.settings.get("neural_rendering").map(String::as_str), Some("off"));
        assert_eq!(loaded.settings.get("reflex").map(String::as_str), Some("off"));
        assert_eq!(loaded.settings.get("draw_scale").map(String::as_str), Some("70%"));
        assert_eq!(loaded.settings.get("traffic_density").map(String::as_str), Some("50%"));
        assert_eq!(loaded.settings.get("motion_blur").map(String::as_str), Some("off"));
        assert!(!loaded.settings.contains_key("water_quality"));
        assert!(!loaded.settings.contains_key("future_setting_2099"));

        // Every single skipped/adjusted/reset field MUST be reported to the user!
        let has_issue = |key: &str, kind: &str| {
            report.issues.iter().any(|i| i.key == key && i.kind == kind)
        };
        assert!(has_issue("version", "newer_version"));
        assert!(has_issue("launch.futureModernField", "unknown"));
        assert!(has_issue("opt.LARP_REMONO_FUTURE_OPT", "unknown"));
        assert!(has_issue("launch.resolution", "reset_default"));
        assert!(has_issue("launch.rt", "hardware_adjusted"));
        assert!(has_issue("launch.rebarDirectMode", "hardware_adjusted"));
        assert!(has_issue("upscaler", "hardware_adjusted"));
        assert!(has_issue("frame_generation", "hardware_adjusted"));
        assert!(has_issue("ray_reconstruction", "hardware_adjusted"));
        assert!(has_issue("draw_scale", "adjusted"));
        assert!(has_issue("traffic_density", "adjusted"));
        assert!(has_issue("water_quality", "reset_default"));
        assert!(has_issue("future_setting_2099", "unknown"));

        // Must pass strict Config::validate() after sanitization!
        let mut cfg = Config::initial(tmp.path());
        cfg.launch = loaded.launch;
        cfg.validate().unwrap();
    }

    #[test]
    fn preview_is_read_only_and_detects_all_slots_full_without_overwriting() {
        let tmp = tempfile::tempdir().unwrap();
        let launch = LaunchOptions::default();
        let mut settings = BTreeMap::new();
        settings.insert("upscaler".into(), "fsr".into());
        for s in 1..=CUSTOM_PROFILE_SLOTS {
            save_custom_profile(tmp.path(), s, &format!("Slot {s} Saved"), &launch, &settings)
                .unwrap();
        }
        let code = export_custom_profile_code(tmp.path(), 2).unwrap();

        // Preview when all 5 slots are full must NOT pick slot 1 silently and must NOT touch disk.
        let prev = preview_custom_profile_code(tmp.path(), &code, None, None).unwrap();
        assert!(prev.all_slots_full);
        assert_eq!(prev.suggested_slot, None);
        assert_eq!(prev.profile_name, "Slot 2 Saved");
        assert_eq!(load_custom_profile(tmp.path(), 1).unwrap().name, "Slot 1 Saved");

        // Explicit target_slot is honored in preview without modifying slot 3 on disk.
        let prev_explicit = preview_custom_profile_code(tmp.path(), &code, Some(3), None).unwrap();
        assert!(prev_explicit.all_slots_full);
        assert_eq!(prev_explicit.suggested_slot, Some(3));
        assert_eq!(load_custom_profile(tmp.path(), 3).unwrap().name, "Slot 3 Saved");
    }
}
