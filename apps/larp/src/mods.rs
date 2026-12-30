//! Native mods: every `.dll` and `.asi` in the `mods` folder beside
//! `reMono.exe` (and in `LARP_MODS_DIR`, when set) is loaded before the title
//! starts. Ported from upstream's `apps/larp/src/mods.rs` (the `mods\`
//! loader; its MFG Unlocker, `winmm.dll` and host-name parts are not part of
//! this port). `LARP_NO_MODS=1` turns it off.
//!
//! `LARP_ULTRAWIDE=1` (the launcher's Ultrawide toggle) starts the built-in
//! the built-in ultrawide module (crate
//! `larp-ultrawide`), its options in `ultrawide\uw-options.ini`. Choosing 3440x1440
//! or a 16:10 preset through `LARP_RESOLUTION` starts only the resolution,
//! aspect and UI patches at the requested size.
//!
//! The `.asi` files beside a plugin host ([`ASI_HOSTS`], ViceHook) are left
//! to that host, which loads them itself once it has loaded; if it fails to
//! load, they are loaded here as without it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Plugin hosts that load the `.asi` files beside them themselves.
const ASI_HOSTS: &[&str] = &["vicehook.dll"];

/// Companion multiplayer host DLL (`sixm_host.dll`) that loads `sixm.dll`
/// after the title image is mapped (with `SIXM_TITLE_BASE` set).
const SIXM_HOST: &str = "sixm_host.dll";
const SIXM_CLIENT: &str = "sixm.dll";

/// What happened to one mod file in [`load_folders`].
#[derive(Debug, PartialEq, Eq)]
enum ModEvent {
    /// Loaded.
    Loaded(PathBuf),
    /// `LoadLibraryW` failed with this Windows error.
    Failed(PathBuf, u32),
    /// An `.asi` beside a plugin host that loaded: the host loads it. Loaded
    /// here as well, it would run twice, or fail with error 126 when it sorts
    /// before the host DLL it imports.
    LeftToHost { asi: PathBuf, host: PathBuf },
}

#[cfg(windows)]
fn load_library(path: &Path) -> Result<(), u32> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
        fn GetLastError() -> u32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated UTF-16 path; the module stays loaded for the process.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    if handle.is_null() {
        // SAFETY: plain query of this thread's last error.
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn load_library(_path: &Path) -> Result<(), u32> {
    Err(0)
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn file_stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Loads the mods of `folders` (each one's `.dll` and `.asi` files, the
/// folders in search order) with `load`, by file name within a folder, a file
/// name already seen in an earlier folder skipped, and tells `event` what
/// happened to each. In a folder with a plugin host, the `.asi` files wait
/// for the host's result: left to the host once it has loaded, else loaded
/// after it, as without a host.
fn load_folders(folders: Vec<Vec<PathBuf>>, mut load: impl FnMut(&Path) -> Result<(), u32>, mut event: impl FnMut(ModEvent)) {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    let mut seen: HashSet<String> = HashSet::new();
    let mut load_one = |path: PathBuf, event: &mut dyn FnMut(ModEvent)| -> bool {
        match load(&path) {
            Ok(()) => {
                event(ModEvent::Loaded(path));
                true
            }
            Err(code) => {
                event(ModEvent::Failed(path, code));
                false
            }
        }
    };
    for mut files in folders {
        files.sort();
        let host = files
            .iter()
            .find(|p| lower(p).is_some_and(|n| ASI_HOSTS.contains(&n.as_str()) && !seen.contains(&n)))
            .cloned();
        let sixm_host = files
            .iter()
            .find(|p| lower(p).is_some_and(|n| n == SIXM_HOST && !seen.contains(&n)))
            .cloned();
        let mut waiting: Vec<PathBuf> = Vec::new();
        let mut waiting_sixm: Vec<PathBuf> = Vec::new();
        let mut host_loaded = false;
        let mut sixm_host_loaded = false;
        // Load `sixm_host.dll` strictly before `sixm.dll` or any other alphabetical sibling.
        if let Some(sh) = sixm_host.clone()
            && let Some(name) = lower(&sh)
            && seen.insert(name)
        {
            sixm_host_loaded = load_one(sh, &mut event);
        }
        for path in files {
            let Some(name) = lower(&path) else { continue };
            if !seen.insert(name.clone()) {
                continue;
            }
            if sixm_host.is_some() && name == SIXM_CLIENT {
                waiting_sixm.push(path);
            } else if host.is_some() && has_ext(&path, "asi") {
                waiting.push(path);
            } else if host.as_ref() == Some(&path) {
                host_loaded = load_one(path, &mut event);
            } else {
                load_one(path, &mut event);
            }
        }
        for client in waiting_sixm {
            match &sixm_host {
                Some(sh) if sixm_host_loaded => event(ModEvent::LeftToHost { asi: client, host: sh.clone() }),
                _ => {
                    load_one(client, &mut event);
                }
            }
        }
        for asi in waiting {
            match &host {
                Some(host) if host_loaded => event(ModEvent::LeftToHost { asi, host: host.clone() }),
                _ => {
                    load_one(asi, &mut event);
                }
            }
        }
    }
}

/// The folders mods are read from, in order: `LARP_MODS_DIR`, `LARP_MODS`
/// when set, then `mods` beside the executable.
fn mod_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for var in ["LARP_MODS_DIR", "LARP_MODS"] {
        if let Some(dir) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            let p = PathBuf::from(dir);
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("mods"))) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// Pending resolution patches. The title can still report a listed size
/// when the mod renders to a different output and UI target.
#[derive(Clone, Copy)]
pub struct UltrawideTarget {
    pub output: (u32, u32),
    pub ui: (u32, u32),
    pub hosted: bool,
}

static ULTRAWIDE_TARGET: std::sync::OnceLock<UltrawideTarget> = std::sync::OnceLock::new();

pub fn ultrawide_target() -> Option<UltrawideTarget> {
    ULTRAWIDE_TARGET.get().copied()
}

/// Starts the built-in ultrawide module ([`larp_ultrawide`]) when
/// `LARP_ULTRAWIDE=1`, its options in `ultrawide\uw-options.ini` beside the
/// executable; or, for a Resolution the title does not list
/// ([`unlisted_resolution`], 3440x1440 or 16:10), only its resolution, aspect and UI
/// patches at that size, whatever the toggle says: the ini is not used
/// then, and the back-buffer block, heaps and page pool stay this layer's
/// (`hooks` capacities and `backbuffer_budget`, sized from that output).
/// `game_dir` is the title's folder (its version check).
pub fn start_ultrawide(game_dir: Option<&Path>) {
    let toggled = std::env::var("LARP_ULTRAWIDE").is_ok_and(|v| v.trim() == "1");
    let custom = unlisted_resolution();
    if !toggled && custom.is_none() {
        return;
    }
    let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("ultrawide"))) else {
        return;
    };
    let started = larp_ultrawide::start_at(dir, game_dir.map(Path::to_path_buf), custom);
    if started.patching
        && let Some(output) = started.res
    {
        let _ = ULTRAWIDE_TARGET.set(UltrawideTarget {
            output,
            ui: started.ui.unwrap_or(output),
            hosted: started.hosted,
        });
        larp_hle::settings::any_size_patches(larp_ultrawide::settle);
    }
    let res = started.res.map_or("the title's own".to_string(), |(w, h)| format!("{w}x{h}"));
    tracing::info!(res = %res, patching = started.patching, toggled, hosted = started.hosted, "ultrawide on");
    match custom {
        Some(_) => eprintln!(
            "Resolution {res} requests the built-in ultrawide patches. This preset ignores uw-options.ini."
        ),
        None => eprintln!(
            "Ultrawide on (built-in module): {res} resolution; options in {}.",
            started.ini.display()
        ),
    }
}

/// The Resolution option's size (`LARP_RESOLUTION`) when the title's own
/// mode list lacks it (3440x1440 or a 16:10 preset). These sizes need
/// [`larp_ultrawide`]'s any-resolution patches, which this then starts
/// with that size whatever the Ultrawide toggle says.
fn unlisted_resolution() -> Option<(u32, u32)> {
    let text = std::env::var("LARP_RESOLUTION").ok()?;
    let (w, h) = larp_game::settings::output_choice(&text)?;
    (!larp_game::settings::title_lists(w, h)).then_some((w, h))
}

/// Whether any configured mod directory contains `sixm_host.dll` (FasterMP),
/// so `run.rs` can defer loading until after the title image is mapped and
/// `SIXM_TITLE_BASE` is exported.
pub fn has_sixm_host() -> bool {
    mod_dirs().into_iter().any(|dir| dir.join(SIXM_HOST).is_file())
}

/// Sets `LARP_GAME_EXE` for mod hosts before loading mods.
pub fn set_game_exe_env(exe: &Path) {
    // SAFETY: called single-threaded before title threads or mods start.
    unsafe {
        std::env::set_var("LARP_GAME_EXE", exe);
    }
}

/// Loads deferred `sixm_host.dll` (FasterMP) after the title image is mapped,
/// exporting `SIXM_TITLE_BASE` first and automatically remapping reMono's HUD
/// from `F9` to `Shift+F9`.
pub fn load_sixm_host_after_map(title_base: usize) {
    if std::env::var("LARP_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        return;
    }
    let Some(host_path) = mod_dirs().into_iter().map(|d| d.join(SIXM_HOST)).find(|p| p.is_file()) else {
        return;
    };
    // SAFETY: called before title main thread starts.
    unsafe {
        std::env::set_var("SIXM_TITLE_BASE", format!("{title_base:#x}"));
    }
    match load_library(&host_path) {
        Ok(()) => {
            larp_loader::set_external_mods_loaded(true);
            larp_gpu::overlay::perf::set_fastermp_loaded(true);
            tracing::info!(path = %host_path.display(), title_base = format_args!("{title_base:#x}"), "FasterMP host loaded; HUD remapped F9 -> Shift+F9");
            eprintln!("Mod sixm_host loaded ({}); reMono HUD remapped to Shift+F9.", host_path.display());
        }
        Err(code) => {
            tracing::warn!(path = %host_path.display(), error = code, "FasterMP host failed to load");
            eprintln!("Mod sixm_host did not load (Windows error {code}): running without it.");
        }
    }
}

/// Loads the `.dll` and `.asi` mods ([`mod_dirs`], [`load_folders`]), unless
/// `LARP_NO_MODS=1`. When `defer_sixm_host` is true, `sixm_host.dll` and
/// `sixm.dll` wait for [`load_sixm_host_after_map`] so `SIXM_TITLE_BASE` is ready.
pub fn load_mods() {
    if std::env::var("LARP_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        tracing::info!("mods: off (LARP_NO_MODS=1)");
        return;
    }
    let defer_sixm = has_sixm_host();
    let folders: Vec<Vec<PathBuf>> = mod_dirs()
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    if !p.is_file() || (!has_ext(p, "dll") && !has_ext(p, "asi")) {
                        return false;
                    }
                    if defer_sixm
                        && let Some(name) = p.file_name().and_then(|n| n.to_str())
                    {
                        let low = name.to_ascii_lowercase();
                        if low == SIXM_HOST || low == SIXM_CLIENT {
                            return false;
                        }
                    }
                    true
                })
                .collect()
        })
        .collect();
    load_folders(folders, load_library, |event| match event {
        ModEvent::Loaded(dll) => {
            larp_loader::set_external_mods_loaded(true);
            let name = file_stem(&dll);
            if name.eq_ignore_ascii_case("sixm_host") || name.eq_ignore_ascii_case("sixm") {
                larp_gpu::overlay::perf::set_fastermp_loaded(true);
                tracing::info!(mod_name = %name, "FasterMP detected; HUD remapped F9 -> Shift+F9");
            }
            tracing::info!(mod_name = %name, path = %dll.display(), "mod loaded");
            eprintln!("Mod {name} loaded ({}).", dll.display());
        }
        ModEvent::Failed(dll, code) => {
            let name = file_stem(&dll);
            tracing::warn!(mod_name = %name, path = %dll.display(), error = code, "mod failed to load");
            eprintln!("Mod {name} did not load (Windows error {code}): running without it.");
        }
        ModEvent::LeftToHost { asi, host } => {
            let name = file_stem(&asi);
            let host_file = host.file_name().unwrap_or_default().to_string_lossy();
            tracing::info!(mod_name = %name, path = %asi.display(), host = %host.display(), "mod left to its plugin host");
            eprintln!("Mod {name}: left to {host_file}, which loads the .asi files beside it.");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{ModEvent, load_folders};
    use std::path::PathBuf;

    fn run(folders: Vec<Vec<&str>>, fail: &[&str]) -> Vec<ModEvent> {
        let folders = folders.into_iter().map(|f| f.into_iter().map(PathBuf::from).collect()).collect();
        let mut events = Vec::new();
        load_folders(
            folders,
            |p| if fail.iter().any(|f| p.ends_with(f)) { Err(126) } else { Ok(()) },
            |e| events.push(e),
        );
        events
    }

    #[test]
    fn loads_dlls_and_asis_and_skips_duplicate_names() {
        let events = run(vec![vec!["a/menu.dll", "a/trainer.asi"], vec!["b/MENU.dll", "b/other.dll"]], &[]);
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded("a/menu.dll".into()),
                ModEvent::Loaded("a/trainer.asi".into()),
                ModEvent::Loaded("b/other.dll".into()),
            ]
        );
    }

    #[test]
    fn asis_beside_vicehook_are_left_to_it_unless_it_fails() {
        let events = run(vec![vec!["m/x.asi", "m/ViceHook.dll"]], &[]);
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded("m/ViceHook.dll".into()),
                ModEvent::LeftToHost { asi: "m/x.asi".into(), host: "m/ViceHook.dll".into() },
            ]
        );
        let events = run(vec![vec!["m/x.asi", "m/ViceHook.dll"]], &["ViceHook.dll"]);
        assert_eq!(
            events,
            vec![ModEvent::Failed("m/ViceHook.dll".into(), 126), ModEvent::Loaded("m/x.asi".into())]
        );
    }

    #[test]
    fn sixm_host_loads_before_sixm_and_leaves_sixm_to_host() {
        let events = run(vec![vec!["m/sixm.dll", "m/alpha.dll", "m/sixm_host.dll"]], &[]);
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded("m/sixm_host.dll".into()),
                ModEvent::Loaded("m/alpha.dll".into()),
                ModEvent::LeftToHost { asi: "m/sixm.dll".into(), host: "m/sixm_host.dll".into() },
            ]
        );
        let events = run(vec![vec!["m/sixm.dll", "m/sixm_host.dll"]], &["sixm_host.dll"]);
        assert_eq!(
            events,
            vec![ModEvent::Failed("m/sixm_host.dll".into(), 126), ModEvent::Loaded("m/sixm.dll".into())]
        );
    }
}
