//! Process-wide state the implementations need.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

static MAIN_IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);

/// Records where the title's main image is mapped. The title expects
/// `GetModuleHandle(NULL)` and friends to return this, not our own exe.
pub fn set_main_image(base: usize) {
    MAIN_IMAGE_BASE.store(base, Ordering::Release);
}

/// The `SizeOfImage` of the image mapped at `base` (from upstream#1525).
pub(crate) fn image_size(base: usize) -> usize {
    // SAFETY: a mapped image keeps its headers: `e_lfanew` at 0x3c, and the
    // 64-bit optional header's `SizeOfImage` at NT headers + 0x50.
    unsafe {
        let nt = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
        ((nt + 0x50) as *const u32).read_unaligned() as usize
    }
}

pub fn main_image() -> Option<usize> {
    match MAIN_IMAGE_BASE.load(Ordering::Acquire) {
        0 => None,
        base => Some(base),
    }
}

/// Resolves a named export directly from the mapped PE32+ export directory at
/// `base`. Works even when `base` was manually mapped onto 2 MiB OS large pages
/// (`LARP_LARGE_IMAGE`) outside the Windows PEB module list where `GetProcAddress`
/// returns NULL.
///
/// # Safety
/// `base` must point to a mapped PE32+ image kept alive for the call.
pub unsafe fn pe_export(base: usize, name: &std::ffi::CStr) -> Option<usize> {
    if base == 0 {
        return None;
    }
    unsafe {
        if (base as *const u16).read_unaligned() != 0x5A4D {
            return None;
        }
        let lfanew = ((base + 0x3c) as *const u32).read_unaligned() as usize;
        let nt = base.checked_add(lfanew)?;
        if (nt as *const u32).read_unaligned() != 0x0000_4550 {
            return None;
        }
        let opt = nt + 24;
        if (opt as *const u16).read_unaligned() != 0x020B {
            return None;
        }
        let size_of_image = ((opt + 56) as *const u32).read_unaligned() as usize;
        let num_dirs = ((opt + 108) as *const u32).read_unaligned() as usize;
        if num_dirs == 0 {
            return None;
        }
        // DataDirectory[0] = Export Directory (RVA at +112, Size at +116)
        let exp_rva = ((opt + 112) as *const u32).read_unaligned() as usize;
        let exp_size = ((opt + 116) as *const u32).read_unaligned() as usize;
        if exp_rva == 0 || exp_size < 40 || exp_rva.saturating_add(exp_size) > size_of_image {
            return None;
        }
        let exp = base + exp_rva;
        let num_funcs = ((exp + 20) as *const u32).read_unaligned() as usize;
        let num_names = ((exp + 24) as *const u32).read_unaligned() as usize;
        let funcs_rva = ((exp + 28) as *const u32).read_unaligned() as usize;
        let names_rva = ((exp + 32) as *const u32).read_unaligned() as usize;
        let ords_rva = ((exp + 36) as *const u32).read_unaligned() as usize;
        if funcs_rva.saturating_add(num_funcs * 4) > size_of_image
            || names_rva.saturating_add(num_names * 4) > size_of_image
            || ords_rva.saturating_add(num_names * 2) > size_of_image
        {
            return None;
        }
        let want = name.to_bytes();
        let names = (base + names_rva) as *const u32;
        let ords = (base + ords_rva) as *const u16;
        let funcs = (base + funcs_rva) as *const u32;
        for i in 0..num_names {
            let n_rva = names.add(i).read_unaligned() as usize;
            if n_rva >= size_of_image {
                continue;
            }
            let cstr = std::ffi::CStr::from_ptr((base + n_rva) as *const std::ffi::c_char);
            if cstr.to_bytes() == want {
                let ord = ords.add(i).read_unaligned() as usize;
                if ord >= num_funcs {
                    return None;
                }
                let f_rva = funcs.add(ord).read_unaligned() as usize;
                // Skip forwarded exports (which lie inside the export directory range).
                if f_rva == 0 || (f_rva >= exp_rva && f_rva < exp_rva + exp_size) {
                    return None;
                }
                return Some(base + f_rva);
            }
        }
        None
    }
}

/// Returns `true` if `addr` is already committed with `PAGE_EXECUTE_READWRITE`
/// (e.g. inside a 2 MiB `MEM_LARGE_PAGES` title image where `VirtualProtect` on
/// 4 KiB sub-ranges returns `ERROR_INVALID_PARAMETER`).
pub(crate) fn is_already_rwx(addr: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, VirtualQuery,
    };
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let n = unsafe { VirtualQuery(addr as *const _, &mut mbi, size_of::<MEMORY_BASIC_INFORMATION>()) };
    n != 0 && mbi.State == MEM_COMMIT && (mbi.Protect & 0xff) == PAGE_EXECUTE_READWRITE
}

/// Original file of each title image we mapped, by base address.
static IMAGE_PATHS: Mutex<Vec<(usize, PathBuf)>> = Mutex::new(Vec::new());

/// Records the file a title image was mapped from: the title asks for its
/// own path (`GetModuleFileName`) to find its data, and must not get our
/// cache copy.
pub fn set_image_path(base: usize, path: &Path) {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths.retain(|(b, _)| *b != base);
    paths.push((base, path));
}

/// Forgets a title image that was unmapped again.
pub fn forget_image(base: usize) {
    let mut paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths.retain(|(b, _)| *b != base);
}

pub fn image_path(base: usize) -> Option<PathBuf> {
    let paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths
        .iter()
        .find(|(b, _)| *b == base)
        .map(|(_, p)| p.clone())
}

/// The title image whose original file is called `file` (any case).
pub fn image_named(file: &str) -> Option<usize> {
    let paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths
        .iter()
        .find(|(_, p)| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(file)))
        .map(|(b, _)| *b)
}

/// Maps a title DLL the title loads itself (`LoadLibrary`) and returns its
/// base; `Ok(None)` if `file` is not one of the title's DLLs.
pub type TitleDllLoader = Box<dyn Fn(&str) -> Result<Option<usize>, String> + Send + Sync>;

static TITLE_DLL_LOADER: std::sync::OnceLock<TitleDllLoader> = std::sync::OnceLock::new();

/// Set once, by whoever mapped the title (it knows the folders and the
/// resolver); later calls are ignored.
pub fn set_title_dll_loader(loader: TitleDllLoader) {
    let _ = TITLE_DLL_LOADER.set(loader);
}

pub fn load_title_dll(file: &str) -> Result<Option<usize>, String> {
    TITLE_DLL_LOADER.get().map_or(Ok(None), |load| load(file))
}

/// What the title's manifest (`MicrosoftGame.config` beside its executable)
/// says about it, and where its persistent local storage lives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Title {
    pub id: u32,
    /// The store's product id (empty if the manifest has none).
    pub store_id: String,
    /// Persistent local storage: our folder for it and the title's quota.
    /// Game saves live beside it ([`Title::saves`]).
    pub storage: PathBuf,
    pub storage_bytes: u64,
}

impl Title {
    /// Id, store id and storage quota from the manifest (zero or empty
    /// where it has none); the storage folder is left for the caller.
    pub fn from_manifest(text: &str) -> Title {
        let elements = elements(text);
        let get = |path: &str| {
            elements
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, text)| text.as_str())
        };
        let id = get("Game/TitleId").and_then(|v| u32::from_str_radix(v, 16).ok());
        let storage_mb = get("Game/PersistentLocalStorage/SizeMB").and_then(|v| v.parse().ok());
        Title {
            id: id.unwrap_or(0),
            store_id: get("Game/StoreId").unwrap_or_default().to_owned(),
            storage: PathBuf::new(),
            storage_bytes: storage_mb.unwrap_or(0) << 20,
        }
    }

    /// Where game saves live: next to persistent local storage, under the
    /// data directory, never the cache.
    pub fn saves(&self) -> PathBuf {
        self.storage.with_file_name("saves")
    }

    /// The layer's settings file for the title (`crate::settings`): beside
    /// the saves.
    pub fn settings_file(&self) -> PathBuf {
        self.storage.with_file_name("settings.ini")
    }
}

/// Each element of an XML text as its path from the root (`Game/TitleId`)
/// and its trimmed text up to the first child, the predefined entities
/// decoded; comments, CDATA sections, declarations and attributes are
/// skipped.
fn elements(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut path: Vec<&str> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        rest = &rest[open..];
        let end = if rest.starts_with("<!--") {
            rest.find("-->").map(|e| e + 3)
        } else if rest.starts_with("<![CDATA[") {
            rest.find("]]>").map(|e| e + 3)
        } else {
            rest.find('>').map(|e| e + 1)
        };
        let Some(end) = end else { break };
        let tag = &rest[1..end - 1];
        rest = &rest[end..];
        if tag.starts_with(['!', '?']) {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            if let Some(at) = path.iter().rposition(|n| *n == name.trim()) {
                path.truncate(at);
            }
            continue;
        }
        let closed = tag.ends_with('/');
        let name = tag
            .trim_end_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("");
        path.push(name);
        let body = rest[..rest.find('<').unwrap_or(rest.len())].trim();
        let body = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")]
            .iter()
            .fold(body.to_owned(), |b, (entity, c)| b.replace(entity, c));
        out.push((path.join("/"), body));
        if closed {
            path.pop();
        }
    }
    out
}

static TITLE: Mutex<Option<Title>> = Mutex::new(None);

pub fn set_title(title: Title) {
    *TITLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(title);
}

/// The running title; the default (id 0, no storage) until set.
pub fn title() -> Title {
    TITLE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

/// Titles pace themselves with short waits (about 4 ms per 5.3 ms mixer
/// block). Keep millisecond timers even when the window is occluded.
pub fn use_console_timers() {
    use windows_sys::Win32::Media::timeBeginPeriod;

    disable_ecoqos();
    // SAFETY: process-wide timer resolution request.
    unsafe {
        timeBeginPeriod(1);
    }
}

/// LARP_DISABLE_ECOQOS=0 leaves execution speed to Windows while retaining
/// the timer request. Supply the entire control mask in one process update.
fn disable_ecoqos() {
    let setting = std::env::var("LARP_DISABLE_ECOQOS").ok();
    configure_throttling(setting.as_deref(), set_power_throttling);
}

fn configure_throttling(setting: Option<&str>, mut apply: impl FnMut(u32) -> bool) {
    use windows_sys::Win32::System::Threading::{
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED as SPEED,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION as TIMER,
    };
    if setting.map(str::trim) == Some("0") {
        apply(TIMER);
    } else if !apply(SPEED | TIMER) {
        // If the combined update is rejected, apply each opt-out independently
        // so the 1 ms mixer timer opt-out is never dropped silently.
        apply(SPEED);
        apply(TIMER);
    }
}

fn set_power_throttling(mask: u32) -> bool {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
    };
    let keep = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: mask,
        StateMask: 0,
    };
    // SAFETY: the current process pseudo-handle and state are valid for this call.
    let ok = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const keep).cast(),
            size_of_val(&keep) as u32,
        )
    };
    if ok == 0 {
        let error = std::io::Error::last_os_error();
        tracing::debug!(mask, %error, "could not set process power throttling");
    }
    ok != 0
}

#[cfg(test)]
#[test]
fn ecoqos_opt_out_preserves_timers_and_handles_older_windows() {
    use windows_sys::Win32::System::Threading::{
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED as SPEED,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION as TIMER,
    };
    let masks = |setting, success| {
        let mut calls = Vec::new();
        configure_throttling(setting, |mask| {
            calls.push(mask);
            success
        });
        calls
    };
    assert_eq!(masks(None, true), [SPEED | TIMER]);
    assert_eq!(masks(Some("1"), false), [SPEED | TIMER, SPEED, TIMER]);
    assert_eq!(masks(Some(" 0 "), true), [TIMER]);
    assert_eq!(masks(Some("0"), false), [TIMER]);
}
