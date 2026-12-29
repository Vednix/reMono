use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::{bindings, config::Config, settings};

const MAX_SAVE_ZIP_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SETTINGS_ZIP_BYTES: u64 = 16 * 1024 * 1024;
const SLOT_META_FILE: &str = ".remono-slot.json";
const SLOT_CONFIG_DIR: &str = ".remono-config";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SlotMeta {
    created_epoch: u64,
    game_save_epoch: u64,
    kind: String,
    #[serde(default)]
    has_config: bool,
    #[serde(default)]
    pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content_hash: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSlot {
    pub name: String,
    pub path: PathBuf,
    pub files: u64,
    pub size_bytes: u64,
    /// Mirrors `created_epoch` for backwards compatibility with older callers.
    pub modified_epoch: u64,
    /// Timestamp when this backup/checkpoint was created.
    pub created_epoch: u64,
    /// Newest timestamp of the actual in-game save files stored inside this slot.
    pub game_save_epoch: u64,
    /// `"checkpoint"` | `"auto"` | `"manual"`
    pub kind: String,
    /// Whether this slot also bundles `settings.ini` / `bindings.ini` / `launcher-config.json`.
    pub has_config: bool,
    /// Whether the user pinned/favorited this slot to keep it at the top & protect from auto-pruning.
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSlotsPayload {
    pub active_saves_dir: PathBuf,
    pub active_files: u64,
    pub active_bytes: u64,
    pub active_modified_epoch: u64,
    pub slots: Vec<SaveSlot>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveZipInfo {
    pub save_files: u64,
    pub has_config: bool,
    pub config_files: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportZipReply {
    pub save_files: u64,
    pub config_files: Vec<String>,
}

fn active_saves_dir(data_dir: &Path) -> PathBuf {
    crate::config::title_data_dir(data_dir).join("saves")
}

/// Strips optional `<8-hex-TitleId>/saves/` or `saves/` wrappers so exported zips from other layouts work too.
fn strip_saves_wrapper(rel: &Path) -> &Path {
    let mut comps = rel.components();
    if let (Some(Component::Normal(first)), Some(Component::Normal(second))) =
        (comps.next(), comps.next())
        && first.to_str().is_some_and(crate::config::is_hex_title_id)
        && second.to_str().is_some_and(|s| s.eq_ignore_ascii_case("saves"))
    {
        return comps.as_path();
    }
    rel.strip_prefix("saves").unwrap_or(rel)
}

fn slots_root(base: &Path) -> PathBuf {
    base.join("save-slots")
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Converts a UNIX epoch timestamp (seconds) into `(year, month, day, hour, min, sec)` UTC
/// using Howard Hinnant's civil-from-days algorithm (zero external crate dependencies).
fn utc_ymdhms(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = (secs % 86_400) as u32;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = y + i64::from(m <= 2);
    (year, m, d, hh, mm, ss)
}

fn unique_timestamp_name(root: &Path, prefix: &str, secs: u64) -> String {
    let (y, mo, d, hh, mm, ss) = utc_ymdhms(secs);
    let base = format!("{prefix}-{y:04}{mo:02}{d:02}-{hh:02}{mm:02}{ss:02}");
    if !root.join(&base).exists() {
        return base;
    }
    for idx in 2..=999 {
        let candidate = format!("{base}-{idx}");
        if !root.join(&candidate).exists() {
            return candidate;
        }
    }
    format!("{prefix}-{secs}")
}

fn sanitize_slot_name(raw: &str) -> Result<String> {
    let clean: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim().to_owned();
    ensure!(
        !clean.is_empty() && clean.len() <= 64,
        "Choose a valid slot name (1-64 characters)."
    );
    ensure!(
        clean != "." && clean != ".." && !clean.starts_with('.'),
        "Slot name cannot start with a dot."
    );
    Ok(clean)
}

fn safe_rel_path(name: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for comp in Path::new(name).components() {
        match comp {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn is_internal_entry(name: &OsStr) -> bool {
    name == OsStr::new(SLOT_META_FILE) || name == OsStr::new(SLOT_CONFIG_DIR)
}

/// Skips in-flight atomic save commit (`v<N>.new`) and pending delete (`*.gone`)
/// folders so the Launcher never holds a handle on files `xgamesave` is renaming.
fn is_transient_save_dir(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|s| s.ends_with(".new") || s.ends_with(".gone"))
}

/// Computes `(file_count, total_bytes, newest_mtime_epoch)` for actual save files only,
/// skipping `.remono-slot.json`, `.remono-config/`, and transient `*.new`/`*.gone` commit dirs.
fn save_dir_stats(dir: &Path) -> (u64, u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut latest = 0u64;
    let mut stack = vec![(dir.to_path_buf(), true)];
    while let Some((d, is_root)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let fname = e.file_name();
            if is_root && is_internal_entry(&fname) {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                if is_transient_save_dir(&fname) {
                    continue;
                }
                stack.push((p, false));
            } else if p.is_file() {
                files += 1;
                if let Ok(m) = e.metadata() {
                    bytes += m.len();
                    if let Ok(t) = m
                        .modified()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).map_err(std::io::Error::other))
                    {
                        latest = latest.max(t.as_secs());
                    }
                }
            }
        }
    }
    (files, bytes, latest)
}

fn copy_save_files_only(src: &Path, dst: &Path) -> Result<()> {
    copy_save_files_inner(src, dst, true)
}

fn copy_save_files_inner(src: &Path, dst: &Path, is_root: bool) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let fname = entry.file_name();
        if is_root && is_internal_entry(&fname) {
            continue;
        }
        let sp = entry.path();
        let dp = dst.join(&fname);
        if sp.is_dir() {
            if is_transient_save_dir(&fname) {
                continue;
            }
            copy_save_files_inner(&sp, &dp, false)?;
        } else {
            fs::copy(&sp, &dp)?;
        }
    }
    Ok(())
}

fn snapshot_config_into(base: &Path, config: &Config, dst_cfg: &Path) -> Result<Vec<String>> {
    let mut bundled = Vec::new();
    let mut files: Vec<(&str, PathBuf)> = Vec::new();

    let cfg_path = base.join("launcher-config.json");
    if cfg_path.is_file() {
        files.push(("launcher-config.json", cfg_path));
    }
    let ini_path = settings::path(&config.paths.data_dir);
    if ini_path.is_file() {
        files.push(("settings.ini", ini_path));
    }
    let bind_path = bindings::resolve_path(&config.paths.bindings, &config.paths.game_dir, base);
    if bind_path.is_file() {
        files.push(("bindings.ini", bind_path));
    }

    if !files.is_empty() {
        fs::create_dir_all(dst_cfg)?;
        for (name, path) in files {
            fs::copy(&path, dst_cfg.join(name))
                .with_context(|| format!("Bundling {name} into save slot"))?;
            bundled.push(name.to_owned());
        }
    }
    Ok(bundled)
}

fn apply_config_files(
    base: &Path,
    current: &Config,
    cfg_bytes: Option<Vec<u8>>,
    ini_text: Option<String>,
    bind_text: Option<String>,
) -> Result<Vec<String>> {
    let mut applied = Vec::new();

    if let Some(bytes) = cfg_bytes {
        let mut parsed: Config =
            serde_json::from_slice(&bytes).context("Invalid or corrupted launcher-config.json")?;
        // ALWAYS preserve this PC's local paths when importing a config exported from another PC
        // so stale paths like another drive's `bindings.ini`, `cacheDir`, or `mfgUnlocker` never break Play.
        parsed.paths = current.paths.clone();
        parsed.launch.mfg_unlocker = current.launch.mfg_unlocker.clone();
        parsed
            .validate()
            .context("Imported launcher configuration contains invalid values")?;
        parsed.save(base)?;
        applied.push("launcher-config.json".to_owned());
    }

    if let Some(text) = ini_text {
        let ini_path = settings::path(&current.paths.data_dir);
        if ini_path.is_file() {
            let _ = fs::copy(&ini_path, ini_path.with_extension("ini.bak"));
        }
        settings::atomic_write(&ini_path, text.as_bytes())?;
        let _ = settings::load(&current.paths.data_dir)?;
        applied.push("settings.ini".to_owned());
    }

    if let Some(text) = bind_text {
        let resolved = bindings::resolve_path(&current.paths.bindings, &current.paths.game_dir, base);
        let bind_path = if resolved.parent().is_some_and(|p| p.exists()) {
            resolved
        } else {
            base.join("bindings.ini")
        };
        if bind_path.is_file() {
            let _ = fs::copy(&bind_path, bind_path.with_extension("ini.bak"));
        }
        settings::atomic_write(&bind_path, text.as_bytes())?;
        applied.push("bindings.ini".to_owned());
    }

    Ok(applied)
}

fn apply_config_from_dir(base: &Path, current: &Config, cfg_dir: &Path) -> Result<Vec<String>> {
    if !cfg_dir.is_dir() {
        return Ok(Vec::new());
    }
    let cfg_path = cfg_dir.join("launcher-config.json");
    let cfg_bytes = cfg_path.is_file().then(|| fs::read(&cfg_path)).transpose()?;
    let ini_path = cfg_dir.join("settings.ini");
    let ini_text = ini_path
        .is_file()
        .then(|| fs::read_to_string(&ini_path))
        .transpose()?;
    let bind_path = cfg_dir.join("bindings.ini");
    let bind_text = bind_path
        .is_file()
        .then(|| fs::read_to_string(&bind_path))
        .transpose()?;
    apply_config_files(base, current, cfg_bytes, ini_text, bind_text)
}

fn dir_has_bundled_config(slot_dir: &Path) -> bool {
    let cfg_dir = slot_dir.join(SLOT_CONFIG_DIR);
    cfg_dir.is_dir()
        && ["launcher-config.json", "settings.ini", "bindings.ini"]
            .iter()
            .any(|name| cfg_dir.join(name).is_file())
}

fn read_slot_meta(slot_dir: &Path) -> Option<SlotMeta> {
    let raw = fs::read_to_string(slot_dir.join(SLOT_META_FILE)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_slot_meta(slot_dir: &Path, meta: &SlotMeta) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(meta)?;
    settings::atomic_write(&slot_dir.join(SLOT_META_FILE), &bytes)
}

fn infer_kind(name: &str) -> &'static str {
    if name.starts_with("auto-") || name.starts_with("_auto_backup") {
        "auto"
    } else if name.starts_with("checkpoint-") {
        "checkpoint"
    } else {
        "manual"
    }
}

fn dir_modified_epoch(dir: &Path) -> u64 {
    fs::metadata(dir)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// Deterministic SHA-256 fingerprint over all actual save files in `dir`
/// (relative path + content), used to skip duplicate auto-backups when nothing changed.
fn fingerprint_save_dir(dir: &Path) -> Result<String> {
    let mut rel_files = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), true)];
    while let Some((d, is_root)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let fname = e.file_name();
            if is_root && is_internal_entry(&fname) {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                if is_transient_save_dir(&fname) {
                    continue;
                }
                stack.push((p, false));
            } else if p.is_file() {
                if let Ok(rel) = p.strip_prefix(dir) {
                    rel_files.push((rel.to_string_lossy().replace('\\', "/"), p));
                }
            }
        }
    }
    rel_files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    for (rel, path) in rel_files {
        hasher.update(rel.as_bytes());
        hasher.update([0u8]);
        let mut f = File::open(&path)?;
        let len = f.metadata().map_or(0, |m| m.len());
        hasher.update(len.to_le_bytes());
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn zip_save_files_recursive(
    root: &Path,
    dir: &Path,
    is_root: bool,
    zip: &mut ZipWriter<File>,
    opts: SimpleFileOptions,
) -> Result<u64> {
    let mut count = 0u64;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let fname = entry.file_name();
        if is_root && is_internal_entry(&fname) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if is_transient_save_dir(&fname) {
                continue;
            }
            count += zip_save_files_recursive(root, &path, false, zip, opts)?;
        } else if path.is_file() {
            let rel = path.strip_prefix(root)?;
            let name = rel.to_string_lossy().replace('\\', "/");
            zip.start_file(name, opts)?;
            let mut f = File::open(&path)?;
            std::io::copy(&mut f, zip)?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn list_slots(base: &Path, data_dir: &Path) -> SaveSlotsPayload {
    let active = active_saves_dir(data_dir);
    let (active_files, active_bytes, active_modified_epoch) = save_dir_stats(&active);
    let root = slots_root(base);
    let mut slots = Vec::new();
    if let Ok(rd) = fs::read_dir(&root) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                let (files, size_bytes, save_epoch) = save_dir_stats(&p);
                let meta = read_slot_meta(&p);
                let has_config = dir_has_bundled_config(&p);
                let (created_epoch, game_save_epoch, kind, pinned) = match meta {
                    Some(m) => (
                        m.created_epoch,
                        if m.game_save_epoch > 0 { m.game_save_epoch } else { save_epoch },
                        m.kind,
                        m.pinned,
                    ),
                    None => {
                        let folder_mtime = dir_modified_epoch(&p);
                        let created = if folder_mtime > 0 { folder_mtime } else { save_epoch };
                        (created, save_epoch, infer_kind(name).to_owned(), false)
                    }
                };
                slots.push(SaveSlot {
                    name: name.to_owned(),
                    path: p,
                    files,
                    size_bytes,
                    modified_epoch: created_epoch,
                    created_epoch,
                    game_save_epoch,
                    kind,
                    has_config,
                    pinned,
                });
            }
        }
    }
    slots.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.created_epoch.cmp(&a.created_epoch))
            .then_with(|| a.name.cmp(&b.name))
    });
    SaveSlotsPayload {
        active_saves_dir: active,
        active_files,
        active_bytes,
        active_modified_epoch,
        slots,
    }
}

fn backup_slot_with_kind(
    base: &Path,
    config: &Config,
    name: &str,
    kind: &str,
    content_hash: Option<String>,
) -> Result<SaveSlotsPayload> {
    let clean = sanitize_slot_name(name)?;
    let src = active_saves_dir(&config.paths.data_dir);
    ensure!(
        src.is_dir(),
        "Active saves folder not found: {}. Play and save at least once before creating a backup.",
        src.display()
    );
    let (files, _, game_save_epoch) = save_dir_stats(&src);
    ensure!(
        files > 0,
        "The active saves folder is empty. Create an in-game save before backing up."
    );
    let dst = slots_root(base).join(&clean);
    let was_pinned = read_slot_meta(&dst).is_some_and(|m| m.pinned);
    if dst.exists() {
        fs::remove_dir_all(&dst).context("Removing previous slot with the same name")?;
    }
    copy_save_files_only(&src, &dst).context("Copying save files to slot")?;
    let bundled = snapshot_config_into(base, config, &dst.join(SLOT_CONFIG_DIR))
        .unwrap_or_default();
    let created_epoch = now_epoch();
    let _ = write_slot_meta(
        &dst,
        &SlotMeta {
            created_epoch,
            game_save_epoch,
            kind: kind.to_owned(),
            has_config: !bundled.is_empty(),
            pinned: was_pinned,
            content_hash,
        },
    );
    Ok(list_slots(base, &config.paths.data_dir))
}

pub fn backup_slot(base: &Path, config: &Config, name: &str) -> Result<SaveSlotsPayload> {
    backup_slot_with_kind(base, config, name, "manual", None)
}

pub fn quick_checkpoint(base: &Path, config: &Config) -> Result<(String, SaveSlotsPayload)> {
    let root = slots_root(base);
    let name = unique_timestamp_name(&root, "checkpoint", now_epoch());
    let payload = backup_slot_with_kind(base, config, &name, "checkpoint", None)?;
    Ok((name, payload))
}

/// Renames an existing save slot. If the slot was an automatic exit backup (`kind == "auto"`),
/// renaming it promotes it to `"manual"` so automatic retention pruning will never delete it.
pub fn rename_slot(
    base: &Path,
    data_dir: &Path,
    old_name: &str,
    new_name: &str,
) -> Result<SaveSlotsPayload> {
    let old_clean = sanitize_slot_name(old_name)?;
    let new_clean = sanitize_slot_name(new_name)?;
    ensure!(old_clean != new_clean, "The new name is identical to the current name.");
    let root = slots_root(base);
    let src = root.join(&old_clean);
    let dst = root.join(&new_clean);
    ensure!(src.is_dir(), "Slot not found: {old_clean}");
    ensure!(
        !dst.exists(),
        "A save slot named '{new_clean}' already exists."
    );
    fs::rename(&src, &dst).with_context(|| format!("Renaming slot {old_clean} -> {new_clean}"))?;

    // Preserve dual timestamps and promote renamed auto backups to manual so pruning keeps them.
    let (_, _, save_epoch) = save_dir_stats(&dst);
    let has_config = dir_has_bundled_config(&dst);
    let mut meta = read_slot_meta(&dst).unwrap_or_else(|| SlotMeta {
        created_epoch: dir_modified_epoch(&dst).max(save_epoch),
        game_save_epoch: save_epoch,
        kind: infer_kind(&old_clean).to_owned(),
        has_config,
        pinned: false,
        content_hash: None,
    });
    if meta.kind == "auto" {
        meta.kind = "manual".to_owned();
    }
    meta.has_config = has_config;
    let _ = write_slot_meta(&dst, &meta);

    Ok(list_slots(base, data_dir))
}

/// Toggles the pinned/favorite status of an existing save slot so pinned slots
/// stay at the top of the list and are protected from automatic exit-backup pruning.
pub fn toggle_pin_slot(
    base: &Path,
    data_dir: &Path,
    name: &str,
) -> Result<(bool, SaveSlotsPayload)> {
    let clean = sanitize_slot_name(name)?;
    let dir = slots_root(base).join(&clean);
    ensure!(dir.is_dir(), "Slot not found: {clean}");

    let (_, _, save_epoch) = save_dir_stats(&dir);
    let has_config = dir_has_bundled_config(&dir);
    let mut meta = read_slot_meta(&dir).unwrap_or_else(|| SlotMeta {
        created_epoch: dir_modified_epoch(&dir).max(save_epoch),
        game_save_epoch: save_epoch,
        kind: infer_kind(&clean).to_owned(),
        has_config,
        pinned: false,
        content_hash: None,
    });
    meta.pinned = !meta.pinned;
    meta.has_config = has_config;
    write_slot_meta(&dir, &meta)?;
    Ok((meta.pinned, list_slots(base, data_dir)))
}

/// Creates a safety backup of the current active saves (and configs) before destructive restore/import.
pub(crate) fn write_safety_backup(base: &Path, config: &Config, safety_name: &str) {
    let dst = active_saves_dir(&config.paths.data_dir);
    let (files, _, game_save_epoch) = save_dir_stats(&dst);
    if !dst.is_dir() || files == 0 {
        return;
    }
    let safety = slots_root(base).join(safety_name);
    let _ = fs::remove_dir_all(&safety);
    if copy_save_files_only(&dst, &safety).is_ok() {
        let bundled = snapshot_config_into(base, config, &safety.join(SLOT_CONFIG_DIR))
            .unwrap_or_default();
        let _ = write_slot_meta(
            &safety,
            &SlotMeta {
                created_epoch: now_epoch(),
                game_save_epoch,
                kind: "auto".to_owned(),
                has_config: !bundled.is_empty(),
                pinned: false,
                content_hash: None,
            },
        );
    }
}

pub fn restore_slot(
    base: &Path,
    config: &Config,
    name: &str,
    restore_config: bool,
) -> Result<(Vec<String>, SaveSlotsPayload)> {
    let clean = sanitize_slot_name(name)?;
    let src = slots_root(base).join(&clean);
    ensure!(src.is_dir(), "Slot not found: {clean}");
    let dst = active_saves_dir(&config.paths.data_dir);
    if dst.is_dir() && save_dir_stats(&dst).0 > 0 {
        write_safety_backup(base, config, "_auto_backup_before_restore");
        fs::remove_dir_all(&dst)?;
    }
    copy_save_files_only(&src, &dst).context("Restoring save slot")?;
    let restored_configs = if restore_config {
        apply_config_from_dir(base, config, &src.join(SLOT_CONFIG_DIR))?
    } else {
        Vec::new()
    };
    Ok((restored_configs, list_slots(base, &config.paths.data_dir)))
}

pub fn restore_latest_checkpoint(
    base: &Path,
    config: &Config,
    restore_config: bool,
) -> Result<(String, Vec<String>, SaveSlotsPayload)> {
    let current = list_slots(base, &config.paths.data_dir);
    let latest = current
        .slots
        .iter()
        .find(|s| !s.name.starts_with("_auto_backup"))
        .or_else(|| current.slots.first())
        .context("No checkpoint or save backup found yet.")?;
    let name = latest.name.clone();
    let (restored_configs, payload) = restore_slot(base, config, &name, restore_config)?;
    Ok((name, restored_configs, payload))
}

pub fn delete_slot(base: &Path, data_dir: &Path, name: &str) -> Result<SaveSlotsPayload> {
    let clean = sanitize_slot_name(name)?;
    let target = slots_root(base).join(&clean);
    if target.is_dir() {
        fs::remove_dir_all(&target)?;
    }
    Ok(list_slots(base, data_dir))
}

/// Automatically backs up active saves (plus current config) when the game exits,
/// skipping duplicates when the save folder did not change and retaining the newest
/// `config.launch.auto_save_backup_count` `auto-*` backups (never pruning manual/checkpoint slots).
pub fn auto_backup_on_exit(base: &Path, config: &Config) -> Result<Option<String>> {
    let keep = config.launch.auto_save_backup_count as usize;
    if keep == 0 {
        return Ok(None);
    }
    let src = active_saves_dir(&config.paths.data_dir);
    let (files, _, _) = save_dir_stats(&src);
    if !src.is_dir() || files == 0 {
        return Ok(None);
    }

    let fp = fingerprint_save_dir(&src)?;
    let root = slots_root(base);

    // Collect existing auto-exit backups (`auto-*` with kind == "auto") sorted newest first.
    let mut existing_autos: Vec<(u64, String, PathBuf, Option<String>, bool)> = Vec::new();
    if let Ok(rd) = fs::read_dir(&root) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            let Some(name) = p.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            if !name.starts_with("auto-") {
                continue;
            }
            let meta = read_slot_meta(&p);
            let is_auto = meta
                .as_ref()
                .map_or(true, |m| m.kind == "auto");
            if !is_auto {
                continue;
            }
            let pinned = meta.as_ref().is_some_and(|m| m.pinned);
            let created = meta
                .as_ref()
                .map(|m| m.created_epoch)
                .unwrap_or_else(|| dir_modified_epoch(&p));
            let hash = meta.and_then(|m| m.content_hash);
            existing_autos.push((created, name, p, hash, pinned));
        }
    }
    existing_autos.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    if let Some((_, _, latest_path, latest_hash, _)) = existing_autos.first() {
        let same = match latest_hash.as_deref() {
            Some(h) => h == fp,
            None => fingerprint_save_dir(latest_path).ok().as_deref() == Some(fp.as_str()),
        };
        if same {
            return Ok(None);
        }
    }

    let slot_name = unique_timestamp_name(&root, "auto", now_epoch());
    let _ = backup_slot_with_kind(base, config, &slot_name, "auto", Some(fp))?;

    // Prune oldest *unpinned* `auto-*` slots beyond `keep` (pinned slots are always protected).
    let unpinned_autos: Vec<&PathBuf> = existing_autos
        .iter()
        .filter(|(_, _, _, _, pinned)| !*pinned)
        .map(|(_, _, p, _, _)| p)
        .collect();
    if unpinned_autos.len() + 1 > keep {
        let to_drop = (unpinned_autos.len() + 1) - keep;
        for old_path in unpinned_autos.iter().rev().take(to_drop) {
            let _ = fs::remove_dir_all(old_path);
        }
    }

    Ok(Some(slot_name))
}

/// Exports either the active saves folder (`slot_name == None`) or a specific backup slot
/// into a portable `.zip` archive, bundling `.remono-config/` (`settings.ini`, `bindings.ini`,
/// `launcher-config.json`) alongside the save files.
pub fn export_save_zip(
    base: &Path,
    config: &Config,
    slot_name: Option<&str>,
    out_zip: &Path,
) -> Result<ExportZipReply> {
    let (src, slot_cfg_dir) = match slot_name {
        Some(name) if !name.trim().is_empty() => {
            let clean = sanitize_slot_name(name)?;
            let dir = slots_root(base).join(clean);
            let cfg = dir.join(SLOT_CONFIG_DIR);
            (dir, cfg.is_dir().then_some(cfg))
        }
        _ => (active_saves_dir(&config.paths.data_dir), None),
    };
    ensure!(
        src.is_dir(),
        "Save source not found: {}",
        src.display()
    );
    let (file_count, _, _) = save_dir_stats(&src);
    ensure!(file_count > 0, "No save files available to export.");
    if let Some(parent) = out_zip.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = File::create(out_zip)
        .with_context(|| format!("Creating ZIP file {}", out_zip.display()))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let save_files = zip_save_files_recursive(&src, &src, true, &mut zip, opts)?;

    // Bundle configs: prefer the slot's own `.remono-config/` snapshot if exporting a slot,
    // otherwise snapshot the live configuration files.
    let mut config_files = Vec::new();
    let cfg_candidates: Vec<(&str, PathBuf)> = if let Some(cfg_dir) = slot_cfg_dir {
        ["launcher-config.json", "settings.ini", "bindings.ini"]
            .into_iter()
            .map(|n| (n, cfg_dir.join(n)))
            .collect()
    } else {
        vec![
            ("launcher-config.json", base.join("launcher-config.json")),
            ("settings.ini", settings::path(&config.paths.data_dir)),
            (
                "bindings.ini",
                bindings::resolve_path(&config.paths.bindings, &config.paths.game_dir, base),
            ),
        ]
    };
    for (name, path) in cfg_candidates {
        if path.is_file() {
            zip.start_file(format!("{SLOT_CONFIG_DIR}/{name}"), opts)?;
            zip.write_all(&fs::read(&path)?)?;
            config_files.push(name.to_owned());
        }
    }

    zip.finish()?;
    Ok(ExportZipReply {
        save_files,
        config_files,
    })
}

/// Inspects a save `.zip` archive without extracting it, reporting how many save files it holds
/// and whether it also contains bundled `.remono-config/` settings/controls.
pub fn inspect_save_zip(zip_path: &Path) -> Result<SaveZipInfo> {
    ensure!(
        zip_path.is_file(),
        "ZIP file not found: {}",
        zip_path.display()
    );
    let f = File::open(zip_path)?;
    let mut archive = ZipArchive::new(f).context("File is not a valid ZIP archive")?;
    ensure!(!archive.is_empty(), "The ZIP archive is empty.");

    let mut save_files = 0u64;
    let mut config_files = Vec::new();

    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = safe_rel_path(entry.name()) else {
            bail!("Unsafe path detected in ZIP: {}", entry.name());
        };
        if let Ok(cfg_rel) = rel.strip_prefix(SLOT_CONFIG_DIR) {
            if let Some(fname) = cfg_rel.file_name().and_then(|n| n.to_str()) {
                let lower = fname.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "launcher-config.json" | "settings.ini" | "bindings.ini"
                ) && !config_files.contains(&lower)
                {
                    config_files.push(lower);
                }
            }
            continue;
        }
        if rel.file_name() == Some(OsStr::new(SLOT_META_FILE)) {
            continue;
        }
        let normalized = strip_saves_wrapper(&rel);
        if !normalized.as_os_str().is_empty() {
            save_files += 1;
        }
    }

    Ok(SaveZipInfo {
        save_files,
        has_config: !config_files.is_empty(),
        config_files,
    })
}

/// Imports a save `.zip` archive into active saves, creating an automatic safety backup first.
/// When `restore_config` is true and the archive contains `.remono-config/`, also safely restores
/// `settings.ini`, `bindings.ini`, and `launcher-config.json` (preserving local machine paths).
pub fn import_save_zip(
    base: &Path,
    config: &Config,
    zip_path: &Path,
    restore_config: bool,
) -> Result<(u64, Vec<String>, SaveSlotsPayload)> {
    ensure!(
        zip_path.is_file(),
        "ZIP file not found: {}",
        zip_path.display()
    );
    let f = File::open(zip_path)?;
    let mut archive = ZipArchive::new(f).context("File is not a valid ZIP archive")?;
    ensure!(!archive.is_empty(), "The ZIP archive is empty.");

    let staging = tempfile::tempdir_in(base).or_else(|_| tempfile::tempdir())?;
    let mut extracted = 0u64;
    let mut total_bytes = 0u64;
    let mut cfg_bytes: Option<Vec<u8>> = None;
    let mut ini_text: Option<String> = None;
    let mut bind_text: Option<String> = None;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = safe_rel_path(entry.name()) else {
            bail!("Unsafe path detected in ZIP: {}", entry.name());
        };
        if rel.file_name() == Some(OsStr::new(SLOT_META_FILE)) {
            continue;
        }
        if let Ok(cfg_rel) = rel.strip_prefix(SLOT_CONFIG_DIR) {
            if restore_config {
                let fname = cfg_rel
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let mut buf = Vec::new();
                let n = entry
                    .by_ref()
                    .take(MAX_SETTINGS_ZIP_BYTES + 1)
                    .read_to_end(&mut buf)?;
                ensure!(
                    (n as u64) <= MAX_SETTINGS_ZIP_BYTES,
                    "Bundled config file exceeds 16 MB safety limit."
                );
                match fname.as_str() {
                    "launcher-config.json" => cfg_bytes = Some(buf),
                    "settings.ini" => {
                        ini_text = Some(
                            String::from_utf8(buf).context("Bundled settings.ini is not valid UTF-8")?,
                        )
                    }
                    "bindings.ini" => {
                        bind_text = Some(
                            String::from_utf8(buf).context("Bundled bindings.ini is not valid UTF-8")?,
                        )
                    }
                    _ => {}
                }
            }
            continue;
        }

        let normalized = strip_saves_wrapper(&rel);
        if normalized.as_os_str().is_empty() {
            continue;
        }
        let target = staging.path().join(normalized);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&target)?;
        let n = std::io::copy(&mut entry.by_ref().take(MAX_SAVE_ZIP_BYTES + 1), &mut out)?;
        total_bytes = total_bytes.saturating_add(n);
        ensure!(
            total_bytes <= MAX_SAVE_ZIP_BYTES,
            "ZIP archive exceeds the 256 MB safety limit for saves."
        );
        extracted += 1;
    }
    ensure!(extracted > 0, "No save files found inside the ZIP archive.");

    let dst = active_saves_dir(&config.paths.data_dir);
    if dst.is_dir() && save_dir_stats(&dst).0 > 0 {
        write_safety_backup(base, config, "_auto_backup_before_import");
        fs::remove_dir_all(&dst)?;
    }
    copy_save_files_only(staging.path(), &dst).context("Applying imported saves")?;
    let restored_configs = if restore_config {
        apply_config_files(base, config, cfg_bytes, ini_text, bind_text)?
    } else {
        Vec::new()
    };
    Ok((
        extracted,
        restored_configs,
        list_slots(base, &config.paths.data_dir),
    ))
}

/// Exports `settings.ini`, `launcher-config.json`, and `bindings.ini` (when present) into a single ZIP.
pub fn export_settings_bundle(base: &Path, config: &Config, out_zip: &Path) -> Result<Vec<String>> {
    if let Some(parent) = out_zip.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = File::create(out_zip)
        .with_context(|| format!("Creating archive {}", out_zip.display()))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut included = Vec::new();

    let cfg_path = base.join("launcher-config.json");
    if cfg_path.is_file() {
        zip.start_file("launcher-config.json", opts)?;
        zip.write_all(&fs::read(&cfg_path)?)?;
        included.push("launcher-config.json".to_owned());
    }
    let ini_path = settings::path(&config.paths.data_dir);
    if ini_path.is_file() {
        zip.start_file("settings.ini", opts)?;
        zip.write_all(&fs::read(&ini_path)?)?;
        included.push("settings.ini".to_owned());
    }
    let bind_path = bindings::resolve_path(&config.paths.bindings, &config.paths.game_dir, base);
    if bind_path.is_file() {
        zip.start_file("bindings.ini", opts)?;
        zip.write_all(&fs::read(&bind_path)?)?;
        included.push("bindings.ini".to_owned());
    }
    ensure!(
        !included.is_empty(),
        "No configuration files found to export."
    );
    zip.finish()?;
    Ok(included)
}

/// Imports a settings bundle ZIP (or standalone `settings.ini` / `launcher-config.json`),
/// validating every file before touching disk and preserving current user paths when needed.
pub fn import_settings_bundle(base: &Path, current: &Config, input_path: &Path) -> Result<Vec<String>> {
    ensure!(
        input_path.is_file(),
        "File not found: {}",
        input_path.display()
    );
    let ext = input_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut cfg_bytes: Option<Vec<u8>> = None;
    let mut ini_text: Option<String> = None;
    let mut bind_text: Option<String> = None;

    if ext == "zip" {
        let f = File::open(input_path)?;
        let mut archive = ZipArchive::new(f).context("File is not a valid ZIP archive")?;
        let mut total = 0u64;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let Some(rel) = safe_rel_path(entry.name()) else {
                bail!("Unsafe path in ZIP: {}", entry.name());
            };
            let fname = rel
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let mut buf = Vec::new();
            let n = entry
                .by_ref()
                .take(MAX_SETTINGS_ZIP_BYTES + 1)
                .read_to_end(&mut buf)?;
            total = total.saturating_add(n as u64);
            ensure!(
                total <= MAX_SETTINGS_ZIP_BYTES,
                "Settings bundle exceeds the 16 MB limit."
            );
            match fname.as_str() {
                "launcher-config.json" => cfg_bytes = Some(buf),
                "settings.ini" => {
                    ini_text = Some(String::from_utf8(buf).context("settings.ini is not valid UTF-8")?)
                }
                "bindings.ini" => {
                    bind_text = Some(String::from_utf8(buf).context("bindings.ini is not valid UTF-8")?)
                }
                _ => {}
            }
        }
    } else if ext == "json" {
        cfg_bytes = Some(fs::read(input_path)?);
    } else if ext == "ini" {
        let raw = fs::read_to_string(input_path)?;
        let fname = input_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if fname.contains("binding") {
            bind_text = Some(raw);
        } else {
            ini_text = Some(raw);
        }
    } else {
        bail!("Select a .zip, settings.ini, bindings.ini, or launcher-config.json file.");
    }

    let applied = apply_config_files(base, current, cfg_bytes, ini_text, bind_text)?;
    ensure!(
        !applied.is_empty(),
        "The selected file does not contain settings.ini, bindings.ini, or launcher-config.json."
    );
    Ok(applied)
}

/// Clears the active save folder so the user can start a brand-new playthrough
/// from scratch, ALWAYS creating a safety checkpoint with bundled configs first
/// if any active save files exist.
pub fn reset_active_save(base: &Path, config: &Config) -> Result<(Option<String>, SaveSlotsPayload)> {
    let active = active_saves_dir(&config.paths.data_dir);
    let (active_files, _, _) = save_dir_stats(&active);
    let mut backup_slot = None;

    if active_files > 0 {
        let root = slots_root(base);
        fs::create_dir_all(&root)?;
        let now = now_epoch();
        let name = unique_timestamp_name(&root, "before-reset", now);
        let dst = root.join(&name);
        copy_save_files_only(&active, &dst)?;
        let bundled = snapshot_config_into(base, config, &dst.join(SLOT_CONFIG_DIR))?;
        let (_, _, game_epoch) = save_dir_stats(&active);
        let meta = SlotMeta {
            created_epoch: now,
            game_save_epoch: if game_epoch > 0 { game_epoch } else { now },
            kind: "checkpoint".to_owned(),
            has_config: !bundled.is_empty(),
            pinned: false,
            content_hash: None,
        };
        write_slot_meta(&dst, &meta)?;
        backup_slot = Some(name);
    }

    if active.is_dir() {
        for entry in fs::read_dir(&active)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                fs::remove_dir_all(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
        }
    } else {
        fs::create_dir_all(&active)?;
    }

    Ok((backup_slot, list_slots(base, &config.paths.data_dir)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(base: &Path, data: &Path, game: &Path) -> Config {
        fs::create_dir_all(base).unwrap();
        fs::create_dir_all(game).unwrap();
        crate::config::write_test_game_dir(game);
        let exe = base.join("reMono.exe");
        fs::write(&exe, b"bin").unwrap();
        let mut cfg = Config::default();
        cfg.paths.game_dir = game.to_path_buf();
        cfg.paths.larp_exe = exe;
        cfg.paths.data_dir = data.to_path_buf();
        cfg.paths.cache_dir = base.join("cache");
        cfg
    }

    #[test]
    fn quick_checkpoint_rename_dual_dates_and_zip_config_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("base");
        let data = temp.path().join("data");
        let game = temp.path().join("game");
        let mut cfg = test_config(&base, &data, &game);
        cfg.launch.console = "series-s".into();
        cfg.save(&base).unwrap();
        settings::save(&data, &settings::Values::from([("frame_rate".into(), "60".into())])).unwrap();

        let active = active_saves_dir(&data);
        fs::create_dir_all(&active).unwrap();
        fs::write(active.join("SAVE0000"), b"save-v1").unwrap();

        // Quick checkpoint captures save + bundled config + dual timestamps
        let (slot_name, list) = quick_checkpoint(&base, &cfg).unwrap();
        assert!(slot_name.starts_with("checkpoint-"));
        assert_eq!(list.slots.len(), 1);
        let s = &list.slots[0];
        assert_eq!(s.kind, "checkpoint");
        assert!(s.has_config);
        assert!(s.created_epoch > 0);
        assert!(s.game_save_epoch > 0);
        assert_eq!(s.files, 1);

        // Rename checkpoint
        let renamed_list = rename_slot(&base, &data, &slot_name, "Before Heist").unwrap();
        assert_eq!(renamed_list.slots[0].name, "Before Heist");
        assert!(renamed_list.slots[0].has_config);

        // Export slot to ZIP (bundles .remono-config/)
        let zip_path = temp.path().join("heist-save.zip");
        let exp = export_save_zip(&base, &cfg, Some("Before Heist"), &zip_path).unwrap();
        assert_eq!(exp.save_files, 1);
        assert!(exp.config_files.contains(&"settings.ini".to_owned()));

        // Inspect ZIP before import
        let info = inspect_save_zip(&zip_path).unwrap();
        assert_eq!(info.save_files, 1);
        assert!(info.has_config);
        assert!(info.config_files.contains(&"settings.ini".to_owned()));

        // Mutate active save + settings, then restore WITHOUT config
        fs::write(active.join("SAVE0000"), b"save-v2").unwrap();
        settings::save(&data, &settings::Values::from([("frame_rate".into(), "30".into())])).unwrap();
        let (restored_cfgs, after_restore) = restore_slot(&base, &cfg, "Before Heist", false).unwrap();
        assert!(restored_cfgs.is_empty());
        assert_eq!(fs::read(active.join("SAVE0000")).unwrap(), b"save-v1");
        assert!(!active.join(SLOT_META_FILE).exists());
        assert!(!active.join(SLOT_CONFIG_DIR).exists());
        assert_eq!(settings::load(&data).unwrap().get("frame_rate").map(String::as_str), Some("30"));
        assert!(after_restore.slots.iter().any(|sl| sl.name == "_auto_backup_before_restore"));

        // Import from ZIP WITH config restoration
        fs::write(active.join("SAVE0000"), b"save-v3").unwrap();
        let (imported_n, imported_cfgs, _) = import_save_zip(&base, &cfg, &zip_path, true).unwrap();
        assert_eq!(imported_n, 1);
        assert!(imported_cfgs.contains(&"settings.ini".to_owned()));
        assert_eq!(fs::read(active.join("SAVE0000")).unwrap(), b"save-v1");
        assert_eq!(settings::load(&data).unwrap().get("frame_rate").map(String::as_str), Some("60"));
    }

    #[test]
    fn auto_backup_on_exit_deduplicates_prunes_and_protects_renamed_slots() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("base");
        let data = temp.path().join("data");
        let game = temp.path().join("game");
        let mut cfg = test_config(&base, &data, &game);
        cfg.launch.auto_save_backup_count = 2;

        let active = active_saves_dir(&data);
        fs::create_dir_all(&active).unwrap();
        fs::write(active.join("SAVE0000"), b"state-1").unwrap();

        // First auto-backup succeeds
        let first = auto_backup_on_exit(&base, &cfg).unwrap().expect("first auto backup");
        assert!(first.starts_with("auto-"));

        // Second call with unchanged save skips duplicate
        assert_eq!(auto_backup_on_exit(&base, &cfg).unwrap(), None);

        // Rename first auto backup -> promoted to manual, never pruned!
        rename_slot(&base, &data, &first, "My Safe Milestone").unwrap();

        // Create 3 distinct auto backups with cap = 2 -> only 2 auto-* remain, manual preserved
        for i in 2..=4 {
            fs::write(active.join("SAVE0000"), format!("state-{i}")).unwrap();
            let created = auto_backup_on_exit(&base, &cfg).unwrap();
            assert!(created.is_some());
        }
        let slots = list_slots(&base, &data).slots;
        let auto_count = slots.iter().filter(|s| s.name.starts_with("auto-")).count();
        assert_eq!(auto_count, 2);
        assert!(slots.iter().any(|s| s.name == "My Safe Milestone" && s.kind == "manual"));

        // Disabled count = 0 skips completely
        cfg.launch.auto_save_backup_count = 0;
        fs::write(active.join("SAVE0000"), b"state-99").unwrap();
        assert_eq!(auto_backup_on_exit(&base, &cfg).unwrap(), None);
    }

    #[test]
    fn import_save_zip_rejects_path_traversal_and_empty_backup_fails_cleanly() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("base");
        let data = temp.path().join("data");
        let game = temp.path().join("game");
        let cfg = test_config(&base, &data, &game);

        assert!(backup_slot(&base, &cfg, "test").is_err());

        let bad_zip = temp.path().join("evil.zip");
        {
            let f = File::create(&bad_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            zw.start_file("../escape.txt", SimpleFileOptions::default()).unwrap();
            zw.write_all(b"evil").unwrap();
            zw.finish().unwrap();
        }
        assert!(inspect_save_zip(&bad_zip).is_err());
        assert!(import_save_zip(&base, &cfg, &bad_zip, false).is_err());
    }

    #[test]
    fn settings_bundle_export_and_import_preserves_local_paths() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("base");
        let data = temp.path().join("data");
        let game = temp.path().join("game");
        let mut cfg = test_config(&base, &data, &game);
        cfg.launch.console = "series-s".into();
        cfg.save(&base).unwrap();
        settings::save(&data, &settings::Values::from([("frame_rate".into(), "60".into())])).unwrap();

        let bundle = temp.path().join("remono-settings.zip");
        let exported = export_settings_bundle(&base, &cfg, &bundle).unwrap();
        assert!(exported.contains(&"launcher-config.json".to_owned()));
        assert!(exported.contains(&"settings.ini".to_owned()));

        let mut local = cfg.clone();
        local.launch.console = "series-x".into();
        local.save(&base).unwrap();

        let applied = import_settings_bundle(&base, &local, &bundle).unwrap();
        assert!(applied.contains(&"launcher-config.json".to_owned()));
        let reloaded = Config::load(&base).unwrap();
        assert_eq!(reloaded.launch.console, "series-s");
        assert_eq!(reloaded.paths.larp_exe, cfg.paths.larp_exe);

        let bad_json = temp.path().join("broken.json");
        fs::write(&bad_json, b"{not valid json").unwrap();
        assert!(import_settings_bundle(&base, &local, &bad_json).is_err());
    }

    #[test]
    fn reset_active_save_always_creates_safety_checkpoint_before_clearing() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("base");
        let data = temp.path().join("data");
        let game = temp.path().join("game");
        let cfg = test_config(&base, &data, &game);
        cfg.save(&base).unwrap();

        let active = active_saves_dir(&data);
        fs::create_dir_all(&active).unwrap();
        fs::write(active.join("SAVE0000"), b"my-old-progress").unwrap();

        let (backup, after) = reset_active_save(&base, &cfg).unwrap();
        let backup_name = backup.expect("safety checkpoint must be created");
        assert!(backup_name.starts_with("before-reset-"));
        assert_eq!(after.active_files, 0);
        assert!(after.slots.iter().any(|s| s.name == backup_name && s.files == 1));

        // Restoring the safety checkpoint recovers the old progress cleanly.
        let (_, restored) = restore_slot(&base, &cfg, &backup_name, false).unwrap();
        assert_eq!(restored.active_files, 1);
        assert_eq!(fs::read(active.join("SAVE0000")).unwrap(), b"my-old-progress");
    }

    #[test]
    fn pin_save_slot_sorts_first_survives_rename_and_protects_auto_backup() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("base");
        let data = temp.path().join("data");
        let game = temp.path().join("game");
        let mut cfg = test_config(&base, &data, &game);
        cfg.launch.auto_save_backup_count = 1;

        let active = active_saves_dir(&data);
        fs::create_dir_all(&active).unwrap();
        fs::write(active.join("SAVE0000"), b"v1").unwrap();
        backup_slot(&base, &cfg, "older-slot").unwrap();
        // Force older timestamp so chronological sort would place it behind newer slots.
        let older_dir = slots_root(&base).join("older-slot");
        let mut older_meta = read_slot_meta(&older_dir).unwrap();
        older_meta.created_epoch = 1_000;
        write_slot_meta(&older_dir, &older_meta).unwrap();

        fs::write(active.join("SAVE0000"), b"v2").unwrap();
        backup_slot(&base, &cfg, "newer-slot").unwrap();
        assert_eq!(list_slots(&base, &data).slots[0].name, "newer-slot");

        // Pinning `older-slot` moves it to the very top above `newer-slot`.
        let (pinned, payload) = toggle_pin_slot(&base, &data, "older-slot").unwrap();
        assert!(pinned);
        assert_eq!(payload.slots[0].name, "older-slot");
        assert!(payload.slots[0].pinned);

        // Renaming preserves pinned status.
        let renamed = rename_slot(&base, &data, "older-slot", "favorite-point").unwrap();
        assert_eq!(renamed.slots[0].name, "favorite-point");
        assert!(renamed.slots[0].pinned);

        // Unpinning returns it to chronological order.
        let (pinned_after, unpinned) = toggle_pin_slot(&base, &data, "favorite-point").unwrap();
        assert!(!pinned_after);
        assert_eq!(unpinned.slots[0].name, "newer-slot");

        // Pinning an auto-exit backup protects it from retention pruning (`keep = 1`).
        fs::write(active.join("SAVE0000"), b"auto-1").unwrap();
        let auto1 = auto_backup_on_exit(&base, &cfg).unwrap().expect("auto1");
        let (auto_pinned, _) = toggle_pin_slot(&base, &data, &auto1).unwrap();
        assert!(auto_pinned);

        fs::write(active.join("SAVE0000"), b"auto-2").unwrap();
        let auto2 = auto_backup_on_exit(&base, &cfg).unwrap().expect("auto2");
        fs::write(active.join("SAVE0000"), b"auto-3").unwrap();
        let auto3 = auto_backup_on_exit(&base, &cfg).unwrap().expect("auto3");

        let final_slots = list_slots(&base, &data).slots;
        assert!(final_slots.iter().any(|s| s.name == auto1 && s.pinned), "pinned auto backup must survive pruning");
        assert!(!final_slots.iter().any(|s| s.name == auto2), "oldest unpinned auto backup should be pruned");
        assert!(final_slots.iter().any(|s| s.name == auto3), "newest auto backup should remain");
        assert_eq!(final_slots[0].name, auto1);
    }
}
