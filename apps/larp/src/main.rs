//! `larp`: the command-line front end.
//!
//! Every command reads the user's own files and writes only to stdout or to
//! the user's cache directory (outside the repository).

mod agility;
mod census;
mod copyback;
mod first_person_fov;
mod gi_ultra;
mod heap_events;
mod hooks;
mod inspect;
mod mips;
mod mods;
mod native_jobs;
mod occlusion_recomp;
mod pieces;
mod quick_wins;
mod run;
mod script_rate;
mod shader;
mod sticky_keys;
mod subrender;
mod title_opt;
mod translate;
mod water_glass;
mod weather;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};

/// The process's allocator: mimalloc v3 (3.3.2), whose per-thread heaps
/// keep the translation workers and the recording threads from queueing on
/// the system heap's locks. Only Rust's global allocator goes through
/// mimalloc; the title's CRT `malloc`, `XMemVirtualAlloc`, D3D12 and the
/// driver keep the system's heaps and `VirtualAlloc`.
#[cfg(not(feature = "diagnostics"))]
#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(feature = "diagnostics")]
#[global_allocator]
static HEAP: larp_gpu::Counting<mimalloc::MiMalloc> = larp_gpu::Counting(mimalloc::MiMalloc);

/// mimalloc commit tuning, from DarlingLucia `03ad2d8` (on the MiniXS
/// v2.1 base): purge freed pages after 200 ms instead of v3's 1000 ms and
/// commit page memory on demand, part of the lower commit charge of
/// DarlingLucia's v2.1.1 low-spec preset. Enum ids of `mi_option_e` in the mimalloc v3 the
/// `mimalloc` 0.1.52 / `libmimalloc-sys` 0.1.49 crates build (their default;
/// no `v2` feature here), checked against `c_src/mimalloc/v3/include/mimalloc.h`:
/// `mi_option_purge_delay` = 15, `mi_option_page_commit_on_demand` = 40.
/// Recheck both when bumping `libmimalloc-sys` (v2 has no
/// `page_commit_on_demand`; its option list ends at 38).
#[cfg(windows)]
const MI_OPTION_ALLOW_LARGE_OS_PAGES: i32 = 6;
#[cfg(windows)]
const MI_OPTION_PURGE_DELAY: i32 = 15;
#[cfg(windows)]
const MI_OPTION_PAGE_COMMIT_ON_DEMAND: i32 = 40;

#[cfg(windows)]
unsafe extern "C" {
    // Exported by the mimalloc library the `mimalloc` crate links (without
    // its `extended` feature the binding is not re-exported).
    fn mi_option_set_default(option: i32, value: std::ffi::c_long);
    fn mi_collect(force: bool);
}

fn host_ram_relief() -> usize {
    let freed = larp_hle::modules::dstorage::release_decoded_cache();
    #[cfg(windows)]
    // SAFETY: mimalloc v3 `mi_collect(true)` safely purges unused segments back to the OS.
    unsafe {
        mi_collect(true);
    }
    freed
}

/// Total installed physical RAM in bytes (0 if query fails).
#[cfg(windows)]
fn total_physical_ram_bytes() -> u64 {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    }
    let mut st = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    // SAFETY: initialized MEMORYSTATUSEX with exact struct byte size.
    if unsafe { GlobalMemoryStatusEx(&mut st) } != 0 { st.ull_total_phys } else { 0 }
}

/// Sets mimalloc's defaults (aggressive 10 ms purge on <=20 GiB RAM systems
/// without Large Pages to prevent pagefile thrash on 16 GB PCs, 200 ms purge on
/// >20 GiB systems, plus 2 MiB OS large pages when `LARP_LARGE_PAGES` is active
/// and `SeLockMemoryPrivilege` is granted). Defaults only: environment variables
/// (`MIMALLOC_*`) still override.
#[cfg(windows)]
fn tune_allocator() -> bool {
    const LOW_RAM_LIMIT: u64 = 20 << 30;
    let large_pages = larp_hle::modules::xmem::enable_large_pages_for_allocator();
    larp_hle::cardmem::register_ram_relief(host_ram_relief);
    let total_ram = total_physical_ram_bytes();
    let low_ram = total_ram != 0 && total_ram <= LOW_RAM_LIMIT;
    // SAFETY: writes mimalloc's option table for valid v3 option ids only.
    unsafe {
        if large_pages {
            mi_option_set_default(MI_OPTION_ALLOW_LARGE_OS_PAGES, 1);
            mi_option_set_default(MI_OPTION_PURGE_DELAY, 2000);
        } else {
            let purge_ms = if low_ram { 10 } else { 200 };
            mi_option_set_default(MI_OPTION_PURGE_DELAY, purge_ms);
            mi_option_set_default(MI_OPTION_PAGE_COMMIT_ON_DEMAND, 1);
        }
    }
    large_pages
}

/// The build's identity (`build.rs` `build_id`), kept in the executable as
/// `reMono-BUILD-ID:<id>;` for the release script to check and logged at start.
#[used]
static BUILD_ID: &str = concat!("REMONO-BUILD-ID:", env!("REMONO_BUILD_ID"), ";");

#[derive(Parser)]
#[command(
    name = "reMono",
    version,
    about = "reMono — High-FPS native Windows x64 runtime for The Game (GPL-3.0)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Summarise one PE image: headers, sections, imports, TLS, build id.
    Inspect {
        file: PathBuf,
        /// List every imported function.
        #[arg(long)]
        imports: bool,
        /// List every exported function.
        #[arg(long)]
        exports: bool,
    },
    /// Aggregate the imports of every PE image under the given paths and
    /// show which ones our runtime covers. Defaults to the game directory
    /// (`LARP_GAME_DIR`).
    Census {
        paths: Vec<PathBuf>,
        /// Do not count host pass-through as covered.
        #[arg(long)]
        strict: bool,
        /// List every missing `dll!function`, most used first.
        #[arg(long)]
        missing: bool,
    },
    /// List the `dll!export` pairs an import library describes.
    LibExports {
        lib: PathBuf,
        /// List every export, not just per-DLL counts.
        #[arg(long)]
        list: bool,
    },
    /// Find shader containers in files or directories (also inside engine
    /// archives, if uncompressed) and report their layout.
    ShaderInfo {
        paths: Vec<PathBuf>,
        /// Print one line per container found.
        #[arg(long)]
        verbose: bool,
        /// Also list the decoded native instructions (implies --verbose).
        #[arg(long)]
        disasm: bool,
    },
    /// Run every shader found (containers, SGD5 files) through the
    /// translator and report what it cannot handle yet.
    Translate {
        paths: Vec<PathBuf>,
        /// Check emitted DXIL with dxil.dll's validator (`LARP_DXIL`,
        /// else the newest Windows SDK's).
        #[arg(long)]
        validate: bool,
        /// Also create a host D3D12 pipeline for each emitted shader.
        #[arg(long)]
        pipelines: bool,
        /// Print one line per program and outcome.
        #[arg(long)]
        list: bool,
        /// Worker threads (default: every logical core; with --pipelines
        /// 3/4 of them, 2 to 24, fewer on low commit headroom).
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Pre-warm the gameplay disk shader cache (`LARP_CACHE_DIR/shaders`)
    /// using the exact same host device limits and cache key as `larp run`.
    PrepareShaders {
        paths: Vec<PathBuf>,
        /// Also warm host D3D12 pipelines for each translated shader (alias for full).
        #[arg(long, conflicts_with = "prepare_mode")]
        pipelines: bool,
        /// Choose offline preparation. Without either flag, only translate shaders.
        #[arg(long, value_enum)]
        prepare_mode: Option<translate::PrepareMode>,
        /// Worker threads. Pipeline checks default to 3/4 of logical CPUs,
        /// capped at 24 (8 on AMD). Low memory can reduce concurrency.
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Offline pre-warm D3D12 pipeline blobs from `created-pipelines.bin`
    /// without opening a game window (used by the reMono Launcher 3-tier shader compiler).
    WarmPipelines {
        /// Worker threads (default: auto-scaled by CPU and RAM).
        #[arg(long)]
        jobs: Option<usize>,
        /// Skip quad-mask pipeline variants.
        #[arg(long)]
        no_quad_masks: bool,
        /// Ultra-Fast essential tier: warm only compute, bake, cull, embedded
        /// prologue/city seed, and previously drawn pipelines (~8k-11k).
        #[arg(long)]
        essential: bool,
        /// Optional directory holding predicted `created-pipelines.bin` / `created-shaders.bin`
        /// so offline warming fills the live blob cache without bloating boot preload lists.
        #[arg(long)]
        catalog: Option<PathBuf>,
    },
    /// Prepare, map and bind a title executable; with --execute, run it.
    Run {
        exe: PathBuf,
        /// What unimplemented imports do when called.
        #[arg(long, value_enum, default_value_t = Unimplemented::Trap)]
        unimplemented: Unimplemented,
        /// Disable host pass-through (everything must be implemented by us).
        #[arg(long)]
        strict: bool,
        /// Actually start the title. Without it, stop after binding.
        #[arg(long)]
        execute: bool,
        /// The console model the title sees (device type, memory).
        #[arg(long, value_enum, default_value_t = Console::SeriesX)]
        console: Console,
        /// Target in MB for texture and geometry streaming. Increases expand
        /// the pool within arena and adapter limits. Reductions affect only
        /// categories, preserving the native pool for required loads.
        #[arg(long, value_name = "MB")]
        stream_budget: Option<u64>,
        /// The budget of the card's memory the layer goes by, in MB, in
        /// place of the system's where it is lower: for a card other
        /// programs share, or to run as a smaller card.
        #[arg(long, value_name = "MB")]
        card_budget: Option<u64>,
        /// Arguments for the title, after `--` (it reads the whole command
        /// line; a title that relaunches itself passes some).
        #[arg(last = true)]
        title_args: Vec<String>,
    },
    /// Show the paths the environment gives (`LARP_GAME_DIR`,
    /// `LARP_CACHE_DIR`, `LARP_DATA_DIR`) and check them.
    Config,
    /// Put NVIDIA's shader heap setting into this program's driver profile
    /// (`larp-gpu` `nvprofile.rs`). Exit code 0 set, 1 failed, 2 needs
    /// administrator rights, 3 nothing to do here.
    // VILauncher reports the hyphenated spelling (#668).
    #[command(visible_alias = "nv-profile")]
    Nvprofile,
    /// Print the identity of the shader translator, so a launcher can tell
    /// whether its shader cache was prepared by a translator like this one.
    TranslatorId,
}

#[derive(Clone, Copy, ValueEnum)]
enum Unimplemented {
    Trap,
    Zero,
}

#[derive(Clone, Copy, ValueEnum)]
enum Console {
    SeriesX,
    SeriesS,
}

fn main() -> Result<()> {
    #[cfg(windows)]
    let alloc_large_pages = tune_allocator();
    larp_core::logging::init();
    #[cfg(windows)]
    if alloc_large_pages {
        tracing::info!("allocator: mimalloc 2 MiB OS large pages enabled (LARP_LARGE_PAGES)");
    }
    // The baseline launcher inspects this marker before starting a v3 binary
    // on older CPUs. Leave custom builds targeting a lower baseline alone.
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "avx2",
        target_feature = "bmi1",
        target_feature = "bmi2",
        target_feature = "f16c",
        target_feature = "fma",
        target_feature = "lzcnt",
        target_feature = "movbe",
        target_feature = "popcnt",
        target_feature = "sse4.2",
        target_feature = "cmpxchg16b",
    ))]
    std::hint::black_box("REMONO-CPU:x86-64-v3;");
    // Logs the whole marker so link-time optimisation cannot drop its text.
    tracing::info!(build = std::hint::black_box(BUILD_ID), "reMono build");
    larp_tracy::thread_name("larp-main");
    larp_tracy::wait_for_profiler();
    let cli = Cli::parse();
    match cli.command {
        Command::Inspect {
            file,
            imports,
            exports,
        } => inspect::run(&file, imports, exports),
        Command::Census {
            paths,
            strict,
            missing,
        } => census::run(paths, strict, missing),
        Command::LibExports { lib, list } => inspect::lib_exports(&lib, list),
        Command::ShaderInfo {
            paths,
            verbose,
            disasm,
        } => shader::run(paths, verbose || disasm, disasm),
        Command::Translate {
            paths,
            validate,
            pipelines,
            list,
            jobs,
        } => {
            // `LARP_VIEW_LIMIT=<null slot>`: translate as on a host whose view heap is capped
            // there, with the end of the title's slots that follows from it.
            if let Some(n) = std::env::var("LARP_VIEW_LIMIT").ok().and_then(|v| v.parse().ok()) {
                larp_hle::translate_as_host(n);
            }
            if pipelines {
                larp_loader::report_unhandled_crashes();
            }
            translate::run(paths, validate, pipelines, list, jobs)
        }
        Command::PrepareShaders {
            paths,
            pipelines,
            prepare_mode,
            jobs,
        } => {
            use translate::PrepareMode;
            // Include the faulting module in the launcher's current-run diagnostics.
            larp_loader::report_unhandled_crashes();
            let mode = prepare_mode.unwrap_or(if pipelines { PrepareMode::Full } else { PrepareMode::Fast });
            translate::prepare_shaders(paths, mode, jobs)
        }
        Command::WarmPipelines {
            jobs,
            no_quad_masks,
            essential,
            catalog,
        } => warm_pipelines_cmd(jobs, !no_quad_masks, essential, catalog.as_deref()),
        Command::Run {
            exe,
            unimplemented,
            strict,
            execute,
            console,
            stream_budget,
            card_budget,
            title_args,
        } => {
            // Mods load before the title is mapped and started, as upstream's do.
            if execute {
                mods::set_game_exe_env(&exe);
                mods::start_ultrawide(exe.parent());
                mods::load_mods();
            }
            run::run(&exe, unimplemented, strict, execute, console, stream_budget, card_budget, &title_args)
        }
        Command::Config => show_config(),
        Command::Nvprofile => std::process::exit(larp_hle::nvprofile::command()),
        Command::TranslatorId => {
            println!("{}", larp_gpu::translator_source_id());
            Ok(())
        }
    }
}

fn warm_pipelines_cmd(
    jobs: Option<usize>,
    include_quads: bool,
    essential: bool,
    catalog_dir: Option<&std::path::Path>,
) -> Result<()> {
    use std::io::Write as _;
    let cfg = larp_core::Config::load()?;
    let shaders_dir = cfg.cache_subdir("shaders")?;
    let pipelines_dir = cfg.cache_subdir("pipelines")?;
    larp_hle::modules::d3d12x::use_shader_cache(shaders_dir);
    larp_gpu::pipeline::use_pipeline_cache(pipelines_dir);
    larp_gpu::pipeline::set_early_seed(larp_game::early_pipelines::seed_drawn());
    larp_gpu::shader_replace::open().map_err(anyhow::Error::msg)?;
    // Probe the exact host D3D12 device limits (`wave32`, `view_heap_limit`) so
    // warmed PSO blobs share the exact same cache key as `reMono run`.
    larp_hle::modules::d3d12x::prepare_host_for_cache();
    larp_gpu::pipeline::warm_listed(jobs, include_quads, essential, catalog_dir)
        .map_err(anyhow::Error::msg)?;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    // All blobs and the warm manifest are already flushed synchronously on disk.
    // Exit immediately so driver/D3D12 static teardown never hangs the Launcher at 100%.
    std::process::exit(0);
}

fn show_config() -> Result<()> {
    let cfg = larp_core::Config::load()?;
    let game = match &cfg.game_dir {
        Some(p) if p.exists() => format!("{}", p.display()),
        Some(p) => format!("{}  (does not exist)", p.display()),
        None => "(not set)".to_owned(),
    };
    println!("game_dir    : {game}");
    println!("cache_dir   : {}", cfg.cache_dir.display());
    println!("data_dir    : {}", cfg.data_dir.display());
    for p in cfg.game_dir.iter().chain([&cfg.cache_dir, &cfg.data_dir]) {
        if let Err(e) = larp_core::ensure_outside_repo(p) {
            println!("POLICY VIOLATION: {e}");
        }
    }
    Ok(())
}

/// Paths given on the command line, or the game directory (`LARP_GAME_DIR`).
pub(crate) fn default_paths(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    if !paths.is_empty() {
        return Ok(paths);
    }
    let game = larp_core::Config::load()?.game_dir;
    anyhow::ensure!(game.is_some(), "no paths given and LARP_GAME_DIR is not set");
    Ok(game.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    #[test]
    fn nvprofile_answers_to_nv_profile_too() {
        for name in ["nvprofile", "nv-profile"] {
            let cli = Cli::try_parse_from(["reMono", name]).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(matches!(cli.command, Command::Nvprofile), "{name}");
            let help = Cli::try_parse_from(["reMono", name, "--help"]).err().expect("subcommand help");
            assert_eq!(help.kind(), ErrorKind::DisplayHelp, "{name}");
        }
        assert!(Cli::try_parse_from(["reMono", "nv_profile"]).is_err());
    }

    #[test]
    fn nvprofile_alias_is_visible_in_help() {
        let help = Cli::try_parse_from(["reMono", "--help"]).err().expect("top-level help");
        assert_eq!(help.kind(), ErrorKind::DisplayHelp);
        let text = help.to_string();
        assert!(text.split_whitespace().any(|word| word == "nvprofile"), "{text}");
        assert!(text.contains("nv-profile"), "{text}");
    }
}
