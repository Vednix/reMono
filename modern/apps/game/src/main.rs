//! `reMono-modern.exe` — Unified orchestrator CLI for the reMono Modern (v2.0) native D3D12 engine.
//!
//! Subcommands:
//! - `version [--json]` — prints engine version, build ID, and deterministic `pack_abi` hash.
//! - `pc-program <game_exe> <out_exe> [<version_name>]` — generates the local statically-patched PC `.exe`.
//! - `prepare-pack <game_dir|shaders.bin> <out_pack|out_dir> [--raw|--both] [--threads N] [--nvidia|--amd|--rdna2|--rdna2-going-on|--other] [--no-rays] [--before <pack>] [--check]`
//!   — compiles `render.pack` (and optionally `render.raw.pack` for `rr_raw = on`) locally from the player's own game files.
//! - `native-raw <game_dir|game_exe> <out_dir> <card_spec>` — on-demand raw reflection pack builder invoked by the runtime.
//! - `run [--game-dir <dir>] [--cache-dir <dir>] [--data-dir <dir>] [--runtime-dir <dir>] [--version-name <name>] [-- <args...>]`
//!   — ensures `<cache-dir>/remono-game.exe` and `<cache-dir>/D3D12/` are synchronized, wires shared runtimes and PATH to `engines/modern/`, and launches the native PC program.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use remono_pack::{Card, Made, has_raw, hash, make, make_raw, of_game, of_game_raw};
use remono_pc::system::program;
use remono_pc::title;
use remono_shader::emit::validator::Validator;

/// Embedded build marker for release verification (`REMONO-BUILD-ID:<id>;`).
#[unsafe(no_mangle)]
#[used]
pub static REMONO_BUILD_ID_MARKER: &str = concat!("REMONO-BUILD-ID:", env!("REMONO_EFFECTIVE_BUILD_ID"), ";\0");

fn build_id() -> &'static str {
    env!("REMONO_EFFECTIVE_BUILD_ID")
}

/// Deterministic ABI hash for `render.pack` / `render.raw.pack` cache invalidation.
pub fn pack_abi() -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"REMONO2_PACK_ABI_V1\0");
    for src in remono_shader::sources() {
        hasher.update(src.as_bytes());
        hasher.update(b"\0");
    }
    for src in remono_shader::scoped_sources() {
        hasher.update(src.as_bytes());
        hasher.update(b"\0");
    }
    hasher.finalize().to_hex()[..32].to_owned()
}

fn main() -> ExitCode {
    std::hint::black_box(REMONO_BUILD_ID_MARKER);
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(cmd) = args.first().and_then(|s| s.to_str()) else {
        print_usage();
        return ExitCode::from(2);
    };
    let rest = &args[1..];
    let result = match cmd {
        "version" | "--version" | "-V" => cmd_version(rest),
        "pack-abi" => {
            println!("{}", pack_abi());
            Ok(())
        }
        "pc-program" => cmd_pc_program(rest),
        "prepare-pack" | "make-pack" => cmd_prepare_pack(rest),
        "prepare-pipelines" | "warm-pipelines" => match cmd_prepare_pipelines(rest) {
            Ok(code) => return ExitCode::from(code as u8),
            Err(e) => Err(e),
        },
        "native-raw" => cmd_native_raw(rest),
        "nv-profile" | "nvprofile" => match cmd_nv_profile(rest) {
            Ok(code) => return ExitCode::from(code),
            Err(e) => Err(e),
        },
        "run" => match cmd_run(rest) {
            Ok(code) => return ExitCode::from(code as u8),
            Err(e) => Err(e),
        },
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown subcommand `{other}` (expected: version, pc-program, prepare-pack, native-raw, run)")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("reMono-modern: {why}");
            ExitCode::FAILURE
        }
    }
}

fn print_usage() {
    eprintln!(
        "reMono-modern ({}) — Native PC D3D12 Engine CLI\n\
         Usage:\n\
         \treMono-modern version [--json]\n\
         \treMono-modern pack-abi\n\
         \treMono-modern pc-program <{}> <out_exe> [<version_name>]\n\
         \treMono-modern prepare-pack <game_dir|shaders.bin> <out_pack|out_dir> [--raw|--both] [--threads N] [--nvidia|--amd|--rdna2|--rdna2-going-on|--other] [--no-rays] [--before <pack>] [--check]\n\
         \treMono-modern prepare-pipelines [--game-dir <dir>] [--cache-dir <dir>] [--data-dir <dir>] [--runtime-dir <dir>] [--threads N]\n\
         \treMono-modern native-raw <game_dir|game_exe> <out_dir> <card_spec>\n\
         \treMono-modern nv-profile [--exe <path>] [--mb <1024|2048>] [--check]\n\
         \treMono-modern run [--game-dir <dir>] [--cache-dir <dir>] [--data-dir <dir>] [--runtime-dir <dir>] [--card <spec>] [--] [extra_args...]",
        build_id(),
        title::PROGRAM,
    );
}

fn cmd_version(args: &[OsString]) -> Result<(), String> {
    let as_json = args.iter().any(|a| a == "--json");
    let ver = env!("CARGO_PKG_VERSION");
    let abi = pack_abi();
    let bid = build_id();
    if as_json {
        println!(
            "{{\"engine\":\"modern\",\"version\":\"{ver}\",\"build_id\":\"{bid}\",\"pack_abi\":\"{abi}\",\"title_build\":\"{}\"}}",
            title::BUILD
        );
    } else {
        println!("reMono Modern {ver} ({bid}) pack_abi={abi}");
    }
    Ok(())
}

fn cmd_nv_profile(args: &[OsString]) -> Result<u8, String> {
    let mut target_exe: Option<PathBuf> = None;
    let mut mib: Option<u32> = Some(2048);
    let mut check_only = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].to_string_lossy();
        match a.as_ref() {
            "--exe" => {
                i += 1;
                target_exe = Some(PathBuf::from(args.get(i).ok_or("--exe expects a path")?));
            }
            "--mb" => {
                i += 1;
                let v = args.get(i).ok_or("--mb expects a number")?.to_string_lossy();
                let n: u32 = v.parse().map_err(|_| format!("invalid --mb `{v}`"))?;
                mib = Some(n.clamp(512, 4096));
            }
            "--check" => check_only = true,
            _ => {}
        }
        i += 1;
    }
    let exe = match target_exe {
        Some(p) => p,
        None => {
            let self_exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
            let engine_dir = self_exe.parent().ok_or("missing engine dir")?;
            let root = if engine_dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("modern"))
                && let Some(engines) = engine_dir.parent()
                && engines.file_name().is_some_and(|n| n.eq_ignore_ascii_case("engines"))
                && let Some(r) = engines.parent()
            {
                r.to_path_buf()
            } else {
                engine_dir.to_path_buf()
            };
            root.join("cache-modern").join("remono-game.exe")
        }
    };
    let wanted = if check_only { None } else { mib.map(|m| m << 20) };
    match remono_pc::render::driver_profile::set_for_exe(&exe, wanted) {
        Ok((before, now)) => {
            let before_mb = if before == 0 { 512 } else { before >> 20 };
            let now_mb = if now == 0 { 512 } else { now >> 20 };
            println!("nv-profile: {} -> {} MiB (was {} MiB)", exe.display(), now_mb, before_mb);
            if check_only && before < (1024 << 20) {
                Ok(2)
            } else {
                Ok(0)
            }
        }
        Err((why, -137)) => {
            eprintln!("nv-profile: administrator rights required ({why})");
            Ok(2)
        }
        Err((why, _)) => Err(why),
    }
}

fn cmd_pc_program(args: &[OsString]) -> Result<(), String> {
    let (exe, out, name) = match args {
        [exe, out] => (Path::new(exe), Path::new(out), build_id().to_owned()),
        [exe, out, name] => (Path::new(exe), Path::new(out), name.to_string_lossy().into_owned()),
        _ => {
            return Err(format!(
                "usage: reMono-modern pc-program <{}> <out_exe> [<version_name>]",
                title::PROGRAM
            ));
        }
    };
    make_pc_program(exe, out, &name)
}

/// Writes the locally-converted PC program atomically unless it is already up-to-date.
fn make_pc_program(exe: &Path, out: &Path, name: &str) -> Result<(), String> {
    let of = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| of(parent, e))?;
    }
    let bytes = std::fs::read(exe).map_err(|e| of(exe, e))?;
    let file_hash = blake3::hash(&bytes);
    if file_hash.to_hex().as_str() != title::BUILD {
        return Err(format!(
            "{} does not match expected title build (BLAKE3 {file_hash}, expected {})",
            exe.display(),
            title::BUILD
        ));
    }
    let made = program::make(&bytes, *file_hash.as_bytes(), name, &program::windows_has)?;
    println!("pc-program: {} Windows imports, {} runtime imports", made.from_windows, made.from_us);
    if std::fs::read(out).is_ok_and(|there| there == made.bytes) {
        println!("pc-program: {} is up to date", out.display());
        return Ok(());
    }
    let new = out.with_extension("exe.new");
    std::fs::write(&new, &made.bytes).map_err(|e| of(&new, e))?;
    if out.exists() {
        let _ = std::fs::remove_file(out);
    }
    std::fs::rename(&new, out).map_err(|e| of(out, e))?;
    println!("pc-program: wrote {} ({} bytes)", out.display(), made.bytes.len());
    Ok(())
}

fn collected(data: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut rest = data.strip_prefix(b"VICPSHD1").ok_or("not a collected shader container file")?;
    let mut out = Vec::new();
    while let Some((len, behind)) = rest.split_first_chunk::<4>() {
        let Some((one, behind)) = behind.split_at_checked(u32::from_le_bytes(*len) as usize) else {
            break;
        };
        out.push(one);
        rest = behind;
    }
    Ok(out)
}

fn validator_path() -> Option<PathBuf> {
    Validator::default_path().or_else(|| {
        let kits = std::fs::read_dir(r"C:\Program Files (x86)\Windows Kits\10\bin").ok()?;
        kits.flatten()
            .map(|v| v.path().join(r"x64\dxcompiler.dll"))
            .filter(|p| p.is_file())
            .max()
    })
}

fn default_card() -> Card {
    Card {
        nvidia: true,
        amd: false,
        rdna2: false,
        going_on: false,
        lanes: 32,
        rays: true,
    }
}

fn parse_card_spec(spec: &str) -> Result<Card, String> {
    // Support either bare `nvidia-32` or `<hex_prefix> nvidia-32` (as passed by `rr::made`).
    let token = spec.split_whitespace().last().unwrap_or(spec);
    token
        .parse::<Card>()
        .map_err(|()| format!("invalid card spec `{spec}` (expected e.g. nvidia-32, amd-64-later, amd-64-rdna2)"))
}

fn cmd_native_raw(args: &[OsString]) -> Result<(), String> {
    let [game_arg, folder_arg, spec_arg] = args else {
        return Err("usage: reMono-modern native-raw <game_dir|game_exe> <out_dir> <card_spec>".into());
    };
    let mut game = PathBuf::from(game_arg);
    if game.is_file() {
        game = game.parent().unwrap_or(Path::new(".")).to_path_buf();
    }
    let folder = PathBuf::from(folder_arg);
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let card = parse_card_spec(&spec_arg.to_string_lossy())?;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    build_pack(&game, &folder.join("render.raw.pack"), card, true, None, threads, false)
}

fn cmd_prepare_pack(args: &[OsString]) -> Result<(), String> {
    let mut positional: Vec<String> = Vec::new();
    let mut check = false;
    let mut raw_only = false;
    let mut both = false;
    let mut before: Option<PathBuf> = None;
    let mut threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut card = default_card();

    let mut i = 0;
    while i < args.len() {
        let a = args[i].to_string_lossy();
        match a.as_ref() {
            "--check" => check = true,
            "--raw" => raw_only = true,
            "--both" => both = true,
            "--before" => {
                i += 1;
                let v = args.get(i).ok_or("--before expects a path")?;
                before = Some(PathBuf::from(v));
            }
            "--threads" => {
                i += 1;
                let v = args.get(i).ok_or("--threads expects a number")?;
                threads = v.to_string_lossy().parse().map_err(|_| "--threads expects a positive integer")?;
            }
            "--nvidia" => card = Card { nvidia: true, amd: false, rdna2: false, going_on: false, lanes: 32, ..card },
            "--amd" => card = Card { nvidia: false, amd: true, rdna2: false, going_on: false, lanes: 64, ..card },
            "--rdna2" => card = Card { nvidia: false, amd: true, rdna2: true, going_on: false, lanes: 64, ..card },
            "--rdna2-going-on" => card = Card { nvidia: false, amd: true, rdna2: true, going_on: true, lanes: 64, ..card },
            "--other" => card = Card { nvidia: false, amd: false, rdna2: false, going_on: false, lanes: 32, ..card },
            "--no-rays" => card.rays = false,
            "--card" => {
                i += 1;
                let v = args.get(i).ok_or("--card expects a card spec")?;
                card = parse_card_spec(&v.to_string_lossy())?;
            }
            other if other.starts_with('-') => return Err(format!("unknown flag `{other}`")),
            _ => positional.push(a.into_owned()),
        }
        i += 1;
    }

    let [from_s, to_s] = positional.as_slice() else {
        return Err("usage: reMono-modern prepare-pack <game_dir|shaders.bin> <out_pack|out_dir> [--raw|--both] [--threads N]".into());
    };
    let from = Path::new(from_s);
    let to = Path::new(to_s);

    if both {
        let out_dir = if to.extension().is_some_and(|e| e.eq_ignore_ascii_case("pack")) {
            to.parent().unwrap_or(Path::new("."))
        } else {
            to
        };
        std::fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
        let main_pack = out_dir.join("render.pack");
        let raw_pack = out_dir.join("render.raw.pack");
        build_pack(from, &main_pack, card, false, before.as_deref(), threads, check)?;
        build_pack(from, &raw_pack, card, true, None, threads, check)?;
        Ok(())
    } else {
        let out_path = if to.is_dir() || (!to.exists() && to.extension().is_none()) {
            std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
            to.join(if raw_only { "render.raw.pack" } else { "render.pack" })
        } else {
            if let Some(p) = to.parent()
                && !p.as_os_str().is_empty()
            {
                std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
            }
            to.to_path_buf()
        };
        build_pack(from, &out_path, card, raw_only, before.as_deref(), threads, check)
    }
}

fn build_pack(
    from: &Path,
    out: &Path,
    card: Card,
    raw: bool,
    before: Option<&Path>,
    threads: usize,
    check: bool,
) -> Result<(), String> {
    let of = |e: std::io::Error| format!("{}: {e}", from.display());
    let kind = if raw { "raw" } else { "main" };
    println!("PACK_START kind={kind} card={card} threads={threads} out={}", out.display());
    let containers = if from.is_dir() {
        if raw { of_game_raw(from, threads) } else { of_game(from, threads) }.map_err(of)?
    } else {
        collected(&std::fs::read(from).map_err(of)?)?
            .into_iter()
            .map(|c| (hash(c), c.to_vec()))
            .filter(|c| !raw || has_raw(c.0))
            .collect()
    };

    let validators: Vec<Mutex<Validator>> = if check {
        (0..threads)
            .map(|_| Validator::load(validator_path().as_deref()).map(Mutex::new))
            .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };
    let turn = AtomicUsize::new(0);
    let refused = Mutex::new(Vec::new());
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));

    let began = Instant::now();
    let work = PathBuf::from(format!("{}.work", out.display()));
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;

    let last_emit = std::cell::Cell::new(Instant::now() - std::time::Duration::from_secs(1));
    let looked_at = |m: &Made| {
        if check {
            let v = &validators[turn.fetch_add(1, Relaxed) % validators.len()];
            if let Err(why) = v.lock().unwrap_or_else(|e| e.into_inner()).validate(&mut m.code.clone()) {
                refused.lock().unwrap_or_else(|e| e.into_inner()).push((m.hash, m.stage, why));
            }
        }
        Ok(())
    };
    let tell = |done: u64, all: u64| {
        let now = Instant::now();
        if done == all || now.duration_since(last_emit.get()) >= std::time::Duration::from_millis(200) {
            last_emit.set(now);
            let pct = (done.saturating_mul(100)) / all.max(1);
            println!("PACK_PROGRESS kind={kind} done={done} total={all} pct={pct} elapsed_s={:.1}", began.elapsed().as_secs_f64());
        }
    };

    let went = if raw {
        make_raw(&containers, card, &work, out, threads, &looked_at, &tell)
    } else {
        make(&containers, card, before, &work, out, threads, &looked_at, &tell)
    };
    std::panic::set_hook(prev_hook);
    let went = went?;
    let _ = std::fs::remove_dir_all(&work);

    println!(
        "PACK_DONE kind={kind} containers={} elapsed_s={:.1} quad={} vertex={} pixel={} compute={} mesh={} ours={} joined={} kept={} taken={} missing={}",
        containers.len(),
        began.elapsed().as_secs_f64(),
        went.made[0],
        went.made[1],
        went.made[2],
        went.made[3],
        went.made[4],
        went.ours,
        went.joined,
        went.kept,
        went.taken,
        went.missing.len(),
    );
    if !went.missing.is_empty() {
        let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
        for m in &went.missing {
            *reasons.entry(&m.why).or_default() += 1;
        }
        for (why, n) in reasons {
            eprintln!("  missing {n}: {why}");
        }
    }
    let refused = refused.into_inner().unwrap_or_else(|e| e.into_inner());
    if check {
        println!("PACK_VALIDATED kind={kind} refused={}", refused.len());
    }
    Ok(())
}

/// Mirrors `remono_modern.dll` from `engines/modern/` into `cache-modern/` via NTFS hardlink
/// (falling back to copy-if-changed) so `remono-game.exe` always resolves its static import
/// from its own directory even when elevated via UAC (`runas`) or launched directly.
fn sync_engine_dll(engine_dir: &Path, cache_dir: &Path) -> Result<(), String> {
    let sp = engine_dir.join(program::LIBRARY);
    if !sp.is_file() {
        return Err(format!("missing {} in {}", program::LIBRARY, engine_dir.display()));
    }
    let dp = cache_dir.join(program::LIBRARY);
    if sp == dp {
        return Ok(());
    }
    let same = std::fs::metadata(&sp)
        .ok()
        .zip(std::fs::metadata(&dp).ok())
        .is_some_and(|(a, b)| a.len() == b.len() && a.modified().ok() == b.modified().ok());
    if same {
        return Ok(());
    }
    if dp.exists() {
        let _ = std::fs::remove_file(&dp);
    }
    if std::fs::hard_link(&sp, &dp).is_err() {
        std::fs::copy(&sp, &dp).map_err(|e| format!("copy {} -> {}: {e}", sp.display(), dp.display()))?;
    }
    Ok(())
}

/// Mirrors Agility SDK DLLs (`D3D12/`) into `<cache_dir>/D3D12/` using hardlinks (falling back to copy-if-changed)
/// so the converted PC `.exe` satisfies D3D12's strict relative `.\D3D12\` path rule without parent traversal.
fn sync_d3d12_dir(runtime_root: &Path, cache_dir: &Path) -> Result<(), String> {
    let src_dir = runtime_root.join("D3D12");
    if !src_dir.is_dir() {
        return Ok(());
    }
    let dst_dir = cache_dir.join("D3D12");
    std::fs::create_dir_all(&dst_dir).map_err(|e| format!("{}: {e}", dst_dir.display()))?;
    for entry in std::fs::read_dir(&src_dir).map_err(|e| format!("{}: {e}", src_dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let sp = entry.path();
        if !sp.is_file() {
            continue;
        }
        let dp = dst_dir.join(entry.file_name());
        let same_size = std::fs::metadata(&sp)
            .ok()
            .zip(std::fs::metadata(&dp).ok())
            .is_some_and(|(a, b)| a.len() == b.len() && a.modified().ok() == b.modified().ok());
        if same_size {
            continue;
        }
        let _ = std::fs::remove_file(&dp);
        if std::fs::hard_link(&sp, &dp).is_err() {
            std::fs::copy(&sp, &dp).map_err(|e| format!("copy {} -> {}: {e}", sp.display(), dp.display()))?;
        }
    }
    Ok(())
}

/// Headless D3D12 pipeline pre-compilation invoked by the reMono Launcher's Shaders tab.
/// Synchronizes `remono-game.exe` + `D3D12/` in `cache-modern/` and runs `compile_everything`
/// directly with zero popup window, streaming `PIPE_PROGRESS` lines to stdout.
fn cmd_prepare_pipelines(args: &[OsString]) -> Result<i32, String> {
    let mut game_dir: Option<PathBuf> = std::env::var_os("LARP_GAME_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut cache_dir: Option<PathBuf> = std::env::var_os("LARP_CACHE_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut data_dir: Option<PathBuf> = std::env::var_os("LARP_DATA_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut runtime_dir: Option<PathBuf> = None;
    let mut threads: Option<usize> = None;
    let mut tier: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].to_string_lossy();
        match a.as_ref() {
            "--game-dir" => {
                i += 1;
                game_dir = Some(PathBuf::from(args.get(i).ok_or("--game-dir expects a path")?));
            }
            "--cache-dir" => {
                i += 1;
                cache_dir = Some(PathBuf::from(args.get(i).ok_or("--cache-dir expects a path")?));
            }
            "--data-dir" => {
                i += 1;
                data_dir = Some(PathBuf::from(args.get(i).ok_or("--data-dir expects a path")?));
            }
            "--runtime-dir" => {
                i += 1;
                runtime_dir = Some(PathBuf::from(args.get(i).ok_or("--runtime-dir expects a path")?));
            }
            "--threads" | "--jobs" => {
                i += 1;
                let v = args.get(i).ok_or("--threads expects a number")?;
                threads = Some(v.to_string_lossy().parse().map_err(|_| "--threads expects a positive integer")?);
            }
            "--tier" => {
                i += 1;
                let v = args.get(i).ok_or("--tier expects essential|basic|recommended|complete")?;
                tier = Some(v.to_string_lossy().into_owned());
            }
            other => return Err(format!("unknown flag `{other}` for prepare-pipelines")),
        }
        i += 1;
    }
    let self_exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let engine_dir = self_exe.parent().ok_or("cannot determine engines/modern directory")?.to_path_buf();
    let dll_path = engine_dir.join(program::LIBRARY);
    if !dll_path.is_file() {
        return Err(format!("missing {} beside {}", program::LIBRARY, self_exe.display()));
    }
    let runtime_root = runtime_dir.unwrap_or_else(|| {
        if engine_dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("modern"))
            && let Some(engines) = engine_dir.parent()
            && engines.file_name().is_some_and(|n| n.eq_ignore_ascii_case("engines"))
            && let Some(root) = engines.parent()
        {
            return root.to_path_buf();
        }
        engine_dir.clone()
    });
    let game_dir = game_dir.ok_or("missing --game-dir (or LARP_GAME_DIR)")?;
    let game_exe = game_dir.join(title::PROGRAM);
    if !game_exe.is_file() {
        return Err(format!("title executable not found at {}", game_exe.display()));
    }
    let cache_dir = cache_dir.unwrap_or_else(|| runtime_root.join("cache-modern"));
    let data_dir = data_dir.unwrap_or_else(|| runtime_root.join("data"));
    std::fs::create_dir_all(&cache_dir).map_err(|e| format!("{}: {e}", cache_dir.display()))?;
    std::fs::create_dir_all(&data_dir).map_err(|e| format!("{}: {e}", data_dir.display()))?;
    let pack_path = std::env::var_os("LARP_REMONO_RENDER_PACK")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_dir.join("render.pack"));
    if !pack_path.is_file() {
        return Err(format!("missing {} — run prepare-pack first", pack_path.display()));
    }
    let converted_exe = cache_dir.join("remono-game.exe");
    make_pc_program(&game_exe, &converted_exe, build_id())?;
    sync_engine_dll(&engine_dir, &cache_dir)?;
    sync_d3d12_dir(&runtime_root, &cache_dir)?;

    let mut path_parts: Vec<PathBuf> = vec![engine_dir, runtime_root];
    if let Some(old_path) = std::env::var_os("PATH") {
        path_parts.extend(std::env::split_paths(&old_path));
    }
    let joined_path = std::env::join_paths(path_parts).map_err(|e| format!("PATH join: {e}"))?;
    // `1` means auto (all cores - 2), `"one"` means single-threaded, N >= 2 means N threads.
    let compile_val = match threads {
        None | Some(0) => "1".to_owned(),
        Some(1) => "one".to_owned(),
        Some(n) => n.to_string(),
    };
    let mut cmd = Command::new(&converted_exe);
    cmd.current_dir(&cache_dir)
        .env("PATH", joined_path)
        .env("LARP_GAME_DIR", &game_dir)
        .env("LARP_CACHE_DIR", &cache_dir)
        .env("LARP_DATA_DIR", &data_dir)
        .env("LARP_REMONO_RENDER_PACK", &pack_path)
        .env("LARP_REMONO_RENDER_COMPILE", compile_val)
        .env("LARP_NV_HEAP_OFFER", "0");
    if let Some(ref t) = tier {
        cmd.env("LARP_REMONO_PIPELINE_TIER", t);
    }
    let status = cmd
        .status()
        .map_err(|e| format!("failed to launch {} for prepare-pipelines: {e}", converted_exe.display()))?;
    Ok(status.code().unwrap_or(1))
}

fn cmd_run(args: &[OsString]) -> Result<i32, String> {
    let mut game_dir: Option<PathBuf> = std::env::var_os("LARP_GAME_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut cache_dir: Option<PathBuf> = std::env::var_os("LARP_CACHE_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut data_dir: Option<PathBuf> = std::env::var_os("LARP_DATA_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut runtime_dir: Option<PathBuf> = None;
    let mut version_name = build_id().to_owned();
    let mut card_spec = "nvidia-32".to_owned();
    let mut passthrough: Vec<OsString> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let a = args[i].to_string_lossy();
        match a.as_ref() {
            "--game-dir" => {
                i += 1;
                game_dir = Some(PathBuf::from(args.get(i).ok_or("--game-dir expects a path")?));
            }
            "--cache-dir" => {
                i += 1;
                cache_dir = Some(PathBuf::from(args.get(i).ok_or("--cache-dir expects a path")?));
            }
            "--data-dir" => {
                i += 1;
                data_dir = Some(PathBuf::from(args.get(i).ok_or("--data-dir expects a path")?));
            }
            "--runtime-dir" => {
                i += 1;
                runtime_dir = Some(PathBuf::from(args.get(i).ok_or("--runtime-dir expects a path")?));
            }
            "--version-name" => {
                i += 1;
                version_name = args.get(i).ok_or("--version-name expects a value")?.to_string_lossy().into_owned();
            }
            "--card" => {
                i += 1;
                card_spec = args.get(i).ok_or("--card expects a card spec")?.to_string_lossy().into_owned();
            }
            "--" => {
                passthrough.extend_from_slice(&args[i + 1..]);
                break;
            }
            _ => passthrough.push(args[i].clone()),
        }
        i += 1;
    }

    let self_exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let engine_dir = self_exe.parent().ok_or("cannot determine engines/modern directory")?.to_path_buf();
    let dll_path = engine_dir.join(program::LIBRARY);
    if !dll_path.is_file() {
        return Err(format!("missing {} beside {}", program::LIBRARY, self_exe.display()));
    }

    // Infer shared reMono root (`engines/modern/` -> `../..`, or engine_dir itself in dev runs).
    let runtime_root = runtime_dir.unwrap_or_else(|| {
        if engine_dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("modern"))
            && let Some(engines) = engine_dir.parent()
            && engines.file_name().is_some_and(|n| n.eq_ignore_ascii_case("engines"))
            && let Some(root) = engines.parent()
        {
            return root.to_path_buf();
        }
        engine_dir.clone()
    });

    let game_dir = game_dir.ok_or("missing --game-dir (or LARP_GAME_DIR)")?;
    let game_exe = game_dir.join(title::PROGRAM);
    if !game_exe.is_file() {
        return Err(format!("title executable not found at {}", game_exe.display()));
    }

    let cache_dir = cache_dir.unwrap_or_else(|| runtime_root.join("cache-modern"));
    let data_dir = data_dir.unwrap_or_else(|| runtime_root.join("data"));
    std::fs::create_dir_all(&cache_dir).map_err(|e| format!("{}: {e}", cache_dir.display()))?;
    std::fs::create_dir_all(&data_dir).map_err(|e| format!("{}: {e}", data_dir.display()))?;

    let pack_path = std::env::var_os("LARP_REMONO_RENDER_PACK")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_dir.join("render.pack"));
    if !pack_path.is_file() {
        return Err(format!(
            "missing {} — run `reMono-modern prepare-pack \"{}\" \"{}\" --both` first",
            pack_path.display(),
            game_dir.display(),
            cache_dir.display()
        ));
    }

    let converted_exe = cache_dir.join("remono-game.exe");
    make_pc_program(&game_exe, &converted_exe, &version_name)?;
    sync_engine_dll(&engine_dir, &cache_dir)?;
    sync_d3d12_dir(&runtime_root, &cache_dir)?;

    // Build child PATH with `engines/modern/` and `runtime_root` first so Windows loads `remono_modern.dll`
    // and shared DLLs (`SDL3.dll`, etc.) directly without leaving stale duplicate copies in `cache-modern/`.
    let mut path_parts: Vec<PathBuf> = vec![engine_dir.clone(), runtime_root.clone()];
    if let Some(old_path) = std::env::var_os("PATH") {
        path_parts.extend(std::env::split_paths(&old_path));
    }
    let joined_path = std::env::join_paths(path_parts).map_err(|e| format!("PATH join: {e}"))?;

    let mut child = Command::new(&converted_exe);
    child.args(&passthrough);
    child.current_dir(&cache_dir);
    child.env("PATH", joined_path);
    child.env("LARP_GAME_DIR", &game_dir);
    child.env("LARP_CACHE_DIR", &cache_dir);
    child.env("LARP_DATA_DIR", &data_dir);
    child.env("LARP_REMONO_RENDER_PACK", &pack_path);
    child.env(
        "LARP_NATIVE_RAW_BY",
        format!("{}|{}|{}", self_exe.display(), game_dir.display(), card_spec),
    );

    let set_if_unset = |cmd: &mut Command, key: &str, candidate: PathBuf| {
        if std::env::var_os(key).is_none_or(|v| v.is_empty()) && candidate.exists() {
            cmd.env(key, candidate);
        }
    };
    set_if_unset(&mut child, "LARP_DLSS_PATH", runtime_root.join("dlss"));
    set_if_unset(&mut child, "LARP_FSR_PATH", runtime_root.join("fsr"));
    set_if_unset(&mut child, "LARP_XESS_PATH", runtime_root.join("xess"));
    set_if_unset(&mut child, "LARP_STREAMLINE_DIR", runtime_root.join("streamline"));
    set_if_unset(&mut child, "LARP_SDL_PATH", runtime_root.join("SDL3.dll"));
    set_if_unset(&mut child, "LARP_MODS_DIR", runtime_root.join("mods"));
    if std::env::var_os("LARP_MFG_UNLOCKER_DLL").is_none_or(|v| v.is_empty())
        && let Some(mfg) = std::env::var_os("LARP_MFG_UNLOCKER").filter(|v| !v.is_empty())
    {
        child.env("LARP_MFG_UNLOCKER_DLL", mfg);
    }

    let status = child
        .status()
        .map_err(|e| format!("failed to launch {}: {e}", converted_exe.display()))?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_abi_is_deterministic_32_hex() {
        let a = pack_abi();
        let b = pack_abi();
        assert_eq!(a, b);
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn card_spec_parses_plain_and_prefixed_forms() {
        let nv = parse_card_spec("nvidia-32").unwrap();
        assert!(nv.nvidia && nv.lanes == 32 && nv.rays);
        let nv_pref = parse_card_spec("0f nvidia-32").unwrap();
        assert_eq!(nv, nv_pref);
        let amd = parse_card_spec("amd-64-rdna2").unwrap();
        assert!(amd.amd && amd.rdna2 && amd.lanes == 64);
        assert!(parse_card_spec("invalid-card").is_err());
    }
}
