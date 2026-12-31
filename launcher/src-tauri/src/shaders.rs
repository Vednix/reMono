use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{
    AppHandle, Emitter, Manager,
    window::{ProgressBarState, ProgressBarStatus},
};

use crate::{config::Config, process};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ShaderTier {
    /// Ultra-Fast (~10k): translate shaders and warm only essential compute, bake,
    /// prologue/city seed, and previously drawn pipelines; remaining pipelines compile silently in background.
    Essential,
    /// Phases 0-1: translate the game's shaders and warm the observed and quad pipelines.
    Basic,
    /// Phases 0-5: base, quads, predicted mesh/vertex + pixel pairs and SGD5 extras.
    Recommended,
    /// All 10 phases: every predicted pipeline, for the fewest in-game compiles.
    Complete,
}

impl ShaderTier {
    pub fn cli_name(self) -> &'static str {
        match self {
            Self::Essential => "essential",
            Self::Basic => "basic",
            Self::Recommended => "recommended",
            Self::Complete => "complete",
        }
    }

    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Essential => "Ultra-Rápido (~6k)",
            Self::Basic => "Rápido",
            Self::Recommended => "Recomendado",
            Self::Complete => "Completo",
        }
    }

    pub fn max_phase(self) -> usize {
        match self {
            Self::Essential => 0,
            Self::Basic => 1,
            Self::Recommended => 5,
            Self::Complete => 9,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderCacheStatus {
    pub engine: String,
    pub dxil_count: u64,
    pub dxil_bytes: u64,
    pub blob_count: u64,
    pub blob_bytes: u64,
    pub listed_pipelines: u64,
    pub drawn_pipelines: u64,
    pub has_minimum_shaders: bool,
    pub stage1_ready: bool,
    pub predictor_available: bool,
    pub cache_outdated: bool,
    pub outdated_reason: Option<String>,
    /// True when the outdated reason requires re-translating base DXIL shaders (Stage 1),
    /// false when only GPU pipeline blobs (Stage 2) need refreshing.
    pub cache_needs_retranslate: bool,
    /// True when on-disk `.blob` count exceeds 2× the catalog size (and > 120k),
    /// indicating accumulated orphan/stale blobs from earlier drivers or versions.
    pub orphan_blobs_detected: bool,
    pub checkpoint: Option<CompilerCheckpoint>,
    pub stats_exact: bool,
    pub modern_pack_ready: bool,
    pub modern_raw_pack_ready: bool,
    pub modern_pack_bytes: u64,
    pub modern_pack_abi_ok: bool,
}

fn detect_orphan_blobs(blob_count: u64, listed_pipelines: u64, checkpoint_tier: Option<ShaderTier>) -> bool {
    // Legitimate Recommended (~284k) and Complete (~350k) offline caches intentionally
    // store more GPU blobs than `created-pipelines.bin` (~109k); never flag them as orphans.
    let tier_floor = match checkpoint_tier {
        Some(ShaderTier::Complete) => 420_000,
        Some(ShaderTier::Recommended) => 340_000,
        _ => 120_000,
    };
    let expected_cap = listed_pipelines.max(15_000).saturating_mul(2).max(tier_floor);
    blob_count > expected_cap
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedStats {
    dxil_count: u64,
    dxil_bytes: u64,
    blob_count: u64,
    blob_bytes: u64,
    listed_pipelines: u64,
    drawn_pipelines: u64,
    updated_epoch: u64,
}

fn cache_stats_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("remono-cache-stats.json")
}

fn load_cached_stats(cache_dir: &Path) -> Option<CachedStats> {
    fs::read_to_string(cache_stats_path(cache_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

fn save_cached_stats(cache_dir: &Path, status: &ShaderCacheStatus) {
    let path = cache_stats_path(cache_dir);
    if !status.has_minimum_shaders {
        let _ = fs::remove_file(&path);
        return;
    }
    let stats = CachedStats {
        dxil_count: status.dxil_count,
        dxil_bytes: status.dxil_bytes,
        blob_count: status.blob_count,
        blob_bytes: status.blob_bytes,
        listed_pipelines: status.listed_pipelines,
        drawn_pipelines: status.drawn_pipelines,
        updated_epoch: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    };
    if let Ok(bytes) = serde_json::to_vec(&stats) {
        let _ = crate::settings::atomic_write(&path, &bytes);
    }
}

const CACHE_SCHEMA_VERSION: &str = "remono-shader-v1";

fn cache_version_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("remono-cache-version.txt")
}

fn current_cache_stamp() -> String {
    match crate::hardware::gpu_driver_signature() {
        Some(gpu) => format!("{CACHE_SCHEMA_VERSION}|{gpu}"),
        None => CACHE_SCHEMA_VERSION.to_owned(),
    }
}

fn write_cache_version(cache_dir: &Path) {
    let _ = fs::create_dir_all(cache_dir);
    let _ = fs::write(cache_version_path(cache_dir), format!("{}\n", current_cache_stamp()));
}

/// Locale-neutral `outdated_reason` codes emitted by the backend; the frontend localizes them.
pub const ENGINE_UPDATED: &str = "engine-updated";
pub const SCHEMA_UPDATED: &str = "schema-updated";
pub const DRIVER_UPDATED: &str = "driver-updated";
pub const SHADER_REPLACE_UPDATED: &str = "shader-replace-updated";

fn translator_stamp_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("remono-translator.txt")
}

fn shader_replace_stamp_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("remono-shader-replace.txt")
}

/// Deterministic SHA-256 fingerprint of all relevant files in `shader-replace/`.
/// Skips `no-rt/` on hardware-RT GPUs (DXR 1.1+) and `nvapi/` on non-NVIDIA / non-RT GPUs
/// so shipping unrelated sidecars never triggers a false cache-invalidation alert.
/// Returns `"empty"` when the folder is missing or contains no files so adding
/// or removing shader replacements is always detected cleanly.
pub fn shader_replace_fingerprint(dir: Option<&Path>) -> String {
    let hw = crate::hardware::detect();
    let include_no_rt = !hw.supports_rt;
    let is_nvidia = hw
        .gpu
        .as_deref()
        .is_some_and(|g| g.to_ascii_lowercase().contains("nvidia"));
    let include_nvapi = hw.supports_rt && is_nvidia;
    shader_replace_fingerprint_inner(dir, include_no_rt, include_nvapi)
}

fn shader_replace_fingerprint_inner(dir: Option<&Path>, include_no_rt: bool, include_nvapi: bool) -> String {
    let Some(root) = dir.filter(|p| p.is_dir()) else {
        return "empty".to_owned();
    };
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            let p = entry.path();
            if ft.is_dir() {
                if d == root {
                    let name = entry.file_name();
                    if !include_no_rt && name.to_str().is_some_and(|n| n.eq_ignore_ascii_case("no-rt")) {
                        continue;
                    }
                    if !include_nvapi && name.to_str().is_some_and(|n| n.eq_ignore_ascii_case("nvapi")) {
                        continue;
                    }
                    // Opt-in sidecar (LARP_REMONO_SOFT_SUN_SHADOWS=1, default OFF) must never
                    // invalidate an already-warm shader cache on update.
                    if name.to_str().is_some_and(|n| n.eq_ignore_ascii_case("soft-sun")) {
                        continue;
                    }
                }
                stack.push(p);
            } else if ft.is_file() {
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((rel, p));
            }
        }
    }
    if files.is_empty() {
        return "empty".to_owned();
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = Sha256::new();
    for (rel, path) in files {
        hasher.update(rel.as_bytes());
        hasher.update([0u8]);
        if let Ok(bytes) = fs::read(&path) {
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(&bytes);
        }
        hasher.update([0xffu8]);
    }
    format!("{:x}", hasher.finalize())
}

fn write_shader_replace_stamp(cache_dir: &Path, dir: Option<&Path>) {
    let _ = fs::create_dir_all(cache_dir);
    let fp = shader_replace_fingerprint(dir);
    let _ = fs::write(shader_replace_stamp_path(cache_dir), format!("{fp}\n"));
}

/// Whether the `shader-replace/` folder matches the fingerprint recorded when
/// the cache was last warmed. When no stamp exists yet on an already-valid
/// cache, records the current baseline once without triggering a false alarm.
fn shader_replace_matches(cache_dir: &Path, dir: Option<&Path>) -> bool {
    let cur = shader_replace_fingerprint(dir);
    let stamp = shader_replace_stamp_path(cache_dir);
    let Ok(saved) = fs::read_to_string(&stamp) else {
        let _ = fs::create_dir_all(cache_dir);
        let _ = fs::write(&stamp, format!("{cur}\n"));
        return true;
    };
    saved.trim() == cur
}

fn default_shader_replace_beside(base: &Path) -> Option<PathBuf> {
    let local = base.join("shader-replace");
    local.is_dir().then_some(local)
}

/// The engine's translator identity (`reMono.exe translator-id`), asked once
/// per executable file. `None` for an engine that does not answer it.
fn engine_translator_id(exe: &Path) -> Option<String> {
    type Seen = (PathBuf, u64, Option<std::time::SystemTime>, Option<String>);
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let meta = fs::metadata(exe).ok().filter(|m| m.is_file())?;
    let (len, modified) = (meta.len(), meta.modified().ok());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((path, l, m, id)) = seen.as_ref()
        && path == exe
        && *l == len
        && *m == modified
    {
        return id.clone();
    }
    let id = process::command(exe)
        .arg("translator-id")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            let text = String::from_utf8_lossy(&o.stdout);
            let line = text.lines().map(str::trim).rfind(|l| !l.is_empty())?.to_owned();
            (line.len() == 32 && line.bytes().all(|b| b.is_ascii_hexdigit())).then_some(line)
        });
    *seen = Some((exe.to_owned(), len, modified, id.clone()));
    id
}

fn write_translator_stamp(cache_dir: &Path, exe: &Path) {
    if let Some(id) = engine_translator_id(exe) {
        let _ = fs::write(translator_stamp_path(cache_dir), format!("{id}\n"));
    }
}

/// Whether the engine's translator is the one that last completed a compile.
/// A cache with no record predates the record and counts as outdated once.
fn translator_matches(cache_dir: &Path, exe: Option<&Path>) -> bool {
    let Some(id) = exe.and_then(engine_translator_id) else {
        return true;
    };
    fs::read_to_string(translator_stamp_path(cache_dir)).is_ok_and(|saved| saved.trim() == id)
}

/// The engine beside the launcher, whose translator the cache is checked against.
fn engine_beside(base: &Path) -> Option<PathBuf> {
    Some(base.join("reMono.exe")).filter(|p| p.is_file())
}

/// Checks whether an existing cache needs refreshing, returning
/// `(cache_outdated, outdated_reason_code, needs_retranslate)`.
/// Checks all 4 signals (schema, translator-id, GPU driver, `shader-replace/`
/// fingerprint) even when `remono-cache-version.txt` has not been created yet.
fn check_cache_outdated(
    cache_dir: &Path,
    has_minimum_shaders: bool,
    exe: Option<&Path>,
    shader_replace_dir: Option<&Path>,
) -> (bool, Option<String>, bool) {
    if !has_minimum_shaders {
        return (false, None, false);
    }
    let stamp_path = cache_version_path(cache_dir);
    let mut driver_changed = false;
    match fs::read_to_string(&stamp_path) {
        Err(_) => {
            // First time checking an existing valid cache: record schema + GPU baseline,
            // then STILL verify translator-id and shader-replace below!
            write_cache_version(cache_dir);
        }
        Ok(raw) => {
            let saved = raw.trim();
            let (saved_schema, saved_gpu) = match saved.split_once('|') {
                Some((s, g)) => (s, Some(g)),
                None => (saved, None),
            };
            if saved_schema != CACHE_SCHEMA_VERSION {
                return (true, Some(SCHEMA_UPDATED.to_owned()), true);
            }
            if let Some(cur_gpu) = crate::hardware::gpu_driver_signature() {
                match saved_gpu {
                    None => {
                        // Upgrade legacy schema-only stamp seamlessly without false alarm.
                        write_cache_version(cache_dir);
                    }
                    Some(old_gpu) if old_gpu != cur_gpu => {
                        driver_changed = true;
                    }
                    _ => {}
                }
            }
        }
    }
    if !translator_matches(cache_dir, exe) {
        return (true, Some(ENGINE_UPDATED.to_owned()), true);
    }
    if driver_changed {
        return (true, Some(DRIVER_UPDATED.to_owned()), false);
    }
    if !shader_replace_matches(cache_dir, shader_replace_dir) {
        return (true, Some(SHADER_REPLACE_UPDATED.to_owned()), false);
    }
    (false, None, false)
}

/// Removes obsolete translated DXIL files under `cache/shaders/` before a clean
/// Stage 1 re-translation, preserving the gameplay pipeline catalog under `cache/pipelines/`.
fn prune_stale_shaders(cache_dir: &Path) -> (u64, u64) {
    let shaders_dir = cache_dir.join("shaders");
    let (mut files, mut bytes) = (0u64, 0u64);
    if shaders_dir.is_dir() {
        let mut stack = vec![shaders_dir];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.is_file() {
                    let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    if fs::remove_file(&p).is_ok() {
                        files += 1;
                        bytes += len;
                    }
                }
            }
        }
    }
    let _ = fs::remove_file(stage1_stamp_path(cache_dir));
    let _ = fs::remove_file(cache_stats_path(cache_dir));
    (files, bytes)
}

/// Removes obsolete compiled GPU pipeline blobs under `cache/pipelines/blobs*`,
/// temporary `predicted-catalog/`, and stale `warm-manifest.bin` ONLY when the GPU driver,
/// translator, or cache schema changed (where D3D12 invalidates old blobs anyway).
/// Strictly preserves `created-pipelines.bin`, `created-shaders.bin`,
/// `drawn-pipelines.txt`, and `quad-pipelines.txt`.
fn prune_stale_blobs(cache_dir: &Path) -> (u64, u64) {
    let pipes_dir = cache_dir.join("pipelines");
    let (mut files, mut bytes) = (0u64, 0u64);
    for bd in find_blob_dirs(&pipes_dir) {
        let mut stack = vec![bd.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.is_file() {
                    let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    if fs::remove_file(&p).is_ok() {
                        files += 1;
                        bytes += len;
                    }
                }
            }
        }
        // Remove empty superseded `blobs-*` directories completely so zero legacy folders remain.
        if bd.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("blobs-")) {
            let _ = fs::remove_dir_all(&bd);
        }
    }
    let predicted_dir = pipes_dir.join("predicted-catalog");
    if predicted_dir.is_dir() {
        let (pc, pb) = count_dir_files(&predicted_dir, None);
        if fs::remove_dir_all(&predicted_dir).is_ok() {
            files += pc;
            bytes += pb;
        }
    }
    let manifest = pipes_dir.join("warm-manifest.bin");
    if manifest.is_file() {
        let len = fs::metadata(&manifest).map(|m| m.len()).unwrap_or(0);
        if fs::remove_file(&manifest).is_ok() {
            files += 1;
            bytes += len;
        }
    }
    let _ = fs::remove_file(cache_stats_path(cache_dir));
    (files, bytes)
}

fn dir_latest_mtime(dir: &Path) -> Option<std::time::SystemTime> {
    let mut newest = fs::metadata(dir).ok().and_then(|m| m.modified().ok());
    let mut stack = vec![dir.to_path_buf()];
    let mut scanned = 0usize;
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            let p = entry.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() {
                if let Ok(m) = entry.metadata().and_then(|m| m.modified()) {
                    newest = Some(newest.map_or(m, |cur| cur.max(m)));
                }
                scanned += 1;
                if scanned >= 256 {
                    return newest;
                }
            }
        }
    }
    newest
}

/// Safely removes superseded old-driver `blobs-*` directories and `.tmp`/`.part`
/// leftovers AFTER Stage 2 (`warm-pipelines`) completes with exit code 0.
/// Always preserves the active/newest `blobs*` directory and all catalog files.
fn prune_obsolete_blob_dirs(cache_dir: &Path) -> (u64, u64) {
    let pipes_dir = cache_dir.join("pipelines");
    let dirs = find_blob_dirs(&pipes_dir);
    let mut removed_dirs = 0u64;
    let mut freed_bytes = 0u64;
    if dirs.len() > 1 {
        let mut ranked: Vec<(PathBuf, Option<std::time::SystemTime>)> = dirs
            .into_iter()
            .map(|d| {
                let mt = dir_latest_mtime(&d);
                (d, mt)
            })
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1));
        // Keep the newest/active blob directory (`ranked[0]`); prune superseded older ones.
        for (old_dir, _) in ranked.into_iter().skip(1) {
            let (_, bytes) = count_dir_files(&old_dir, None);
            if fs::remove_dir_all(&old_dir).is_ok() {
                removed_dirs += 1;
                freed_bytes += bytes;
            }
        }
    }
    // Also sweep stray `.tmp` / `.part` leftovers from the remaining active blob dir.
    for active in find_blob_dirs(&pipes_dir) {
        let mut stack = vec![active];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.is_file() {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name.ends_with(".tmp") || name.ends_with(".part") {
                        let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                        if fs::remove_file(&p).is_ok() {
                            freed_bytes += len;
                        }
                    }
                }
            }
        }
    }
    (removed_dirs, freed_bytes)
}

fn stage1_stamp_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("remono-stage1-stamp.txt")
}

fn current_rpf_signature(game_dir: &Path) -> String {
    let rpf = game_dir.join("shaders.rpf");
    if let Ok(m) = fs::metadata(&rpf) {
        let mtime = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        return format!("{CACHE_SCHEMA_VERSION}:{}:{mtime}", m.len());
    }
    format!("{CACHE_SCHEMA_VERSION}:no-rpf")
}

fn write_stage1_stamp(cache_dir: &Path, game_dir: &Path) {
    let _ = fs::create_dir_all(cache_dir);
    let _ = fs::write(stage1_stamp_path(cache_dir), format!("{}\n", current_rpf_signature(game_dir)));
}

fn is_stage1_ready(cache_dir: &Path, game_dir: &Path, dxil_count: u64, cache_outdated: bool) -> bool {
    if cache_outdated || dxil_count < 25_000 {
        return false;
    }
    if let Ok(saved) = fs::read_to_string(stage1_stamp_path(cache_dir)) {
        return saved.trim() == current_rpf_signature(game_dir);
    }
    // Existing translated cache from v1.0.1-v1.0.3 (>= 25,000 base shaders) is already complete.
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompilerCheckpoint {
    pub tier: ShaderTier,
    pub stage: String,
    pub done: u64,
    pub total: u64,
    pub made: u64,
    pub cached: u64,
    pub failed: u64,
    pub completed: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderProgressEvent {
    pub active: bool,
    pub tier: ShaderTier,
    pub stage: String,
    pub phase_title: String,
    /// The catalog phase being warmed (1 to 10), while warming.
    pub phase: Option<u32>,
    pub done: u64,
    pub total: u64,
    pub made: u64,
    pub cached: u64,
    pub failed: u64,
    pub rate_per_sec: f64,
    pub eta_seconds: Option<u64>,
    pub finished: bool,
    pub error: Option<String>,
}

/// Smoothed EMA ETA estimator for shader/pipeline compilation so initial heavy PSOs
/// never spike the displayed ETA to "1h+" before settling down to seconds.
struct EtaEstimator {
    started: Instant,
    last_t: Instant,
    last_done: u64,
    ema_rate: Option<f64>,
}

impl EtaEstimator {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            last_t: now,
            last_done: 0,
            ema_rate: None,
        }
    }

    fn update(&mut self, done: u64, total: u64) -> (f64, Option<u64>) {
        let now = Instant::now();
        let total_dt = now.duration_since(self.started).as_secs_f64().max(0.05);
        let avg_rate = done as f64 / total_dt;
        let step_dt = now.duration_since(self.last_t).as_secs_f64();
        if done > self.last_done && step_dt >= 0.35 {
            let inst_rate = (done - self.last_done) as f64 / step_dt;
            let blended = match self.ema_rate {
                Some(prev) => prev * 0.72 + inst_rate * 0.28,
                None => avg_rate.max(inst_rate * 0.5),
            };
            self.ema_rate = Some(blended);
            self.last_t = now;
            self.last_done = done;
        }
        let rate = self.ema_rate.unwrap_or(avg_rate);
        // Wait until at least 3 s and 12 items (or >= 1% done) before displaying ETA
        // to avoid wildly inflated "1h+" initial estimates on the first heavy PSO batch.
        let warmed = total_dt >= 3.0 && (done >= 12 || (total > 0 && done.saturating_mul(100) >= total));
        let eta = if warmed && rate > 0.2 && total > done {
            Some(((total - done) as f64 / rate).round() as u64)
        } else {
            None
        };
        (rate, eta)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheRepairReport {
    pub scanned_dxils: u64,
    pub removed_corrupt_dxils: u64,
    pub scanned_blobs: u64,
    pub removed_corrupt_blobs: u64,
    pub freed_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheVerifyReport {
    pub total_shaders: u64,
    pub corrupt_shaders: u64,
    pub total_blobs: u64,
    pub corrupt_blobs: u64,
    pub listed_pipelines: u64,
    pub drawn_pipelines: u64,
    pub total_bytes: u64,
    pub temp_leftovers: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseInfo {
    pub phase: usize,
    pub tier: &'static str,
    pub title: &'static str,
    pub approx_count: &'static str,
    pub description: &'static str,
}

#[derive(Default)]
struct CompilerState {
    child: Option<Child>,
    running: bool,
    cancelled: bool,
}

#[derive(Clone, Default)]
pub struct ShaderCompiler {
    active: Arc<Mutex<CompilerState>>,
}

fn count_dir_files(dir: &Path, ext_filter: Option<&str>) -> (u64, u64) {
    let mut count = 0u64;
    let mut bytes = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            let p = entry.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() {
                if let Some(ext) = ext_filter {
                    let ok = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case(ext));
                    if !ok {
                        continue;
                    }
                }
                count += 1;
                bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    (count, bytes)
}

/// Early-stopping file counter for instant startup/play-gate checks (~20 ms instead of 4+ s).
fn count_files_up_to(dir: &Path, limit: u64) -> u64 {
    if limit == 0 {
        return 0;
    }
    let mut count = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                count += 1;
                if count >= limit {
                    return count;
                }
            }
        }
    }
    count
}

/// Queries `reMono-modern.exe pack-abi` once per binary mtime/size.
fn modern_pack_abi(exe: &Path) -> Option<String> {
    type Seen = (PathBuf, u64, Option<std::time::SystemTime>, Option<String>);
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let meta = fs::metadata(exe).ok().filter(|m| m.is_file())?;
    let (len, modified) = (meta.len(), meta.modified().ok());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((path, l, m, id)) = seen.as_ref()
        && path == exe
        && *l == len
        && *m == modified
    {
        return id.clone();
    }
    let abi = process::command(exe)
        .arg("pack-abi")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            let line = String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::trim)
                .rfind(|l| !l.is_empty())?
                .to_owned();
            (line.len() == 32 && line.bytes().all(|b| b.is_ascii_hexdigit())).then_some(line)
        });
    *seen = Some((exe.to_owned(), len, modified, abi.clone()));
    abi
}

/// RAM-aware thread cap for Modern `prepare-pack` and `prepare-pipelines` when the user
/// leaves thread count on Auto (`jobs = None`), preventing 16 GB PCs from hitting pagefile
/// pressure under parallel D3D12 PSO compilation.
fn modern_safe_threads(total_ram_bytes: Option<u64>, logical_cores: usize, user_jobs: Option<usize>) -> usize {
    if let Some(j) = user_jobs.filter(|&n| n >= 1) {
        return j;
    }
    let cores = logical_cores.max(2);
    let cpu_cap = cores.saturating_sub(2).max(2);
    let ram_gb = total_ram_bytes.map(|b| b as f64 / 1_073_741_824.0).unwrap_or(16.0);
    let ram_cap = if ram_gb <= 12.5 {
        2
    } else if ram_gb <= 18.5 {
        4
    } else if ram_gb <= 28.5 {
        6
    } else {
        12
    };
    cpu_cap.min(ram_cap).max(2)
}

fn modern_pack_abi_stamp_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("remono-pack-abi.txt")
}

fn modern_checkpoint_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("remono-modern-checkpoint.json")
}

fn load_modern_checkpoint(cache_dir: &Path) -> Option<CompilerCheckpoint> {
    fs::read_to_string(modern_checkpoint_path(cache_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

fn save_modern_checkpoint(cache_dir: &Path, cp: &CompilerCheckpoint) {
    if let Ok(bytes) = serde_json::to_vec(cp) {
        let _ = crate::settings::atomic_write(&modern_checkpoint_path(cache_dir), &bytes);
    }
}

fn modern_pack_stamp_value(abi: &str, card_spec: &str, game_dir: &Path) -> String {
    format!("{abi}|{card_spec}|{}", current_rpf_signature(game_dir))
}

fn is_valid_modern_pack_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    if !meta.is_file() || meta.len() < 1024 * 1024 {
        return false;
    }
    // Verify file is readable and non-zeroed header (catches manually truncated/corrupted packs).
    let Ok(mut f) = fs::File::open(path) else { return false };
    let mut head = [0u8; 16];
    use std::io::Read as _;
    f.read_exact(&mut head).is_ok() && head.iter().any(|&b| b != 0)
}

pub fn has_modern_pack_ready(cache_dir: &Path) -> bool {
    is_valid_modern_pack_file(&cache_dir.join("render.pack"))
}

pub fn modern_cache_status(base: &Path, config: &Config) -> ShaderCacheStatus {
    let hw = crate::hardware::detect_for_adapter(&config.launch.gpu_adapter);
    let cache_dir = crate::engines::effective_cache_dir(base, config, crate::engines::EngineKind::Modern);
    let main_pack = cache_dir.join("render.pack");
    let raw_pack = cache_dir.join("render.raw.pack");
    let main_bytes = fs::metadata(&main_pack).map(|m| if m.is_file() { m.len() } else { 0 }).unwrap_or(0);
    let raw_bytes = fs::metadata(&raw_pack).map(|m| if m.is_file() { m.len() } else { 0 }).unwrap_or(0);
    let modern_pack_ready = is_valid_modern_pack_file(&main_pack);
    let modern_raw_pack_ready = raw_bytes >= 16 * 1024;

    let modern_exe = crate::engines::resolve_engine_exe(base, config, crate::engines::EngineKind::Modern);
    let expected_abi = modern_exe.as_deref().and_then(modern_pack_abi);
    let card_spec = crate::engines::modern_card_spec(&hw);
    let expected_stamp = expected_abi
        .as_deref()
        .map(|abi| modern_pack_stamp_value(abi, &card_spec, &config.paths.game_dir));
    let saved_stamp = fs::read_to_string(modern_pack_abi_stamp_path(&cache_dir))
        .ok()
        .map(|s| s.trim().to_owned());
    let abi_ok = match (&expected_stamp, &expected_abi, &saved_stamp) {
        (Some(exp_full), Some(exp_abi), Some(got)) => {
            // Accept exact full stamp (`abi|card_spec|rpf`) or upgrade legacy bare-ABI stamp seamlessly.
            got == exp_full || got == exp_abi
        }
        (Some(_), _, None) => !modern_pack_ready,
        _ => true,
    };

    let driver_changed = fs::read_to_string(cache_version_path(&cache_dir))
        .ok()
        .and_then(|raw| raw.trim().split_once('|').map(|(_, g)| g.to_owned()))
        .zip(crate::hardware::gpu_driver_signature())
        .is_some_and(|(old_gpu, cur_gpu)| old_gpu != cur_gpu);

    let pc_pipes_dir = cache_dir.join("pipelines").join("pc");
    let (blob_count, blob_bytes) = if pc_pipes_dir.is_dir() {
        count_dir_files(&pc_pipes_dir, None)
    } else {
        (0, 0)
    };
    let checkpoint = load_modern_checkpoint(&cache_dir);
    let pipelines_bootstrapped = blob_count > 0 || cache_version_path(&cache_dir).is_file();
    let has_minimum_shaders = modern_pack_ready && pipelines_bootstrapped;

    let (cache_outdated, outdated_reason, cache_needs_retranslate) = if modern_pack_ready && !abi_ok {
        (true, Some(ENGINE_UPDATED.to_owned()), true)
    } else if has_minimum_shaders && driver_changed {
        (true, Some(DRIVER_UPDATED.to_owned()), false)
    } else {
        (false, None, false)
    };

    ShaderCacheStatus {
        engine: "modern".into(),
        dxil_count: u64::from(modern_pack_ready) + u64::from(modern_raw_pack_ready),
        dxil_bytes: main_bytes + raw_bytes,
        blob_count,
        blob_bytes,
        listed_pipelines: checkpoint.as_ref().map_or(blob_count, |c| c.total.max(blob_count)),
        drawn_pipelines: blob_count,
        has_minimum_shaders,
        stage1_ready: modern_pack_ready && abi_ok,
        predictor_available: false,
        cache_outdated,
        outdated_reason,
        cache_needs_retranslate,
        orphan_blobs_detected: false,
        checkpoint,
        stats_exact: true,
        modern_pack_ready,
        modern_raw_pack_ready,
        modern_pack_bytes: main_bytes + raw_bytes,
        modern_pack_abi_ok: abi_ok,
    }
}

pub fn quick_cache_status_for_config(base: &Path, config: &Config) -> ShaderCacheStatus {
    let hw = crate::hardware::detect_for_adapter(&config.launch.gpu_adapter);
    let inv = crate::engines::detect_inventory(base, config, &hw);
    if inv.effective == crate::engines::EngineKind::Modern {
        modern_cache_status(base, config)
    } else {
        quick_cache_status(base, &inv.legacy.cache_dir)
    }
}

pub fn cache_status_for_config(base: &Path, config: &Config) -> ShaderCacheStatus {
    let hw = crate::hardware::detect_for_adapter(&config.launch.gpu_adapter);
    let inv = crate::engines::detect_inventory(base, config, &hw);
    if inv.effective == crate::engines::EngineKind::Modern {
        modern_cache_status(base, config)
    } else {
        cache_status(base, &inv.legacy.cache_dir)
    }
}

/// Fast play-gate check: returns `true` as soon as >= 500 translated shaders or >= 1000 blobs exist.
/// Always reflects live disk state (detects deleted cache immediately in < 1 ms).
pub fn has_minimum_shaders_fast(cache_dir: &Path) -> bool {
    if count_files_up_to(&cache_dir.join("shaders"), 500) >= 500 {
        return true;
    }
    let pipes_dir = cache_dir.join("pipelines");
    let mut remaining = 1000u64;
    for bd in find_blob_dirs(&pipes_dir) {
        let found = count_files_up_to(&bd, remaining);
        if found >= remaining {
            return true;
        }
        remaining -= found;
    }
    false
}

fn find_blob_dirs(pipes_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(pipes_dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n == "blobs" || n.starts_with("blobs-"))
            {
                out.push(p);
            }
        }
    }
    out
}

fn count_framed_bin(path: &Path, tag: &[u8; 8]) -> u64 {
    let Ok(bytes) = fs::read(path) else { return 0 };
    if bytes.len() < 8 || &bytes[..8] != tag {
        return 0;
    }
    let mut i = 8usize;
    let mut count = 0u64;
    while i + 4 <= bytes.len() {
        let len = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as usize;
        i += 4;
        if len == 0 || i + len > bytes.len() {
            break;
        }
        i += len;
        count += 1;
    }
    count
}

fn checkpoint_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("pipelines").join("remono-compiler-state.json")
}

/// Instant (~20 ms) cache status for launcher startup and tab switches.
/// Verifies `has_minimum_shaders` live on disk via early-stopping walk, and reuses the last
/// saved exact file/size counts from `remono-cache-stats.json` while a silent background scan refreshes.
pub fn quick_cache_status(base: &Path, cache_dir: &Path) -> ShaderCacheStatus {
    let has_minimum_shaders = has_minimum_shaders_fast(cache_dir);
    if !has_minimum_shaders {
        return cache_status(base, cache_dir);
    }
    let pipes_dir = cache_dir.join("pipelines");
    let checkpoint: Option<CompilerCheckpoint> = fs::read_to_string(checkpoint_path(cache_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let (cache_outdated, outdated_reason, cache_needs_retranslate) = check_cache_outdated(
        cache_dir,
        true,
        engine_beside(base).as_deref(),
        default_shader_replace_beside(base).as_deref(),
    );
    let predictor_available = true;

    if let Some(saved) = load_cached_stats(cache_dir)
        && (saved.dxil_count >= 500 || saved.blob_count >= 1000)
    {
        return ShaderCacheStatus {
            engine: "legacy".into(),
            dxil_count: saved.dxil_count,
            dxil_bytes: saved.dxil_bytes,
            blob_count: saved.blob_count,
            blob_bytes: saved.blob_bytes,
            listed_pipelines: saved.listed_pipelines,
            drawn_pipelines: saved.drawn_pipelines,
            has_minimum_shaders: true,
            stage1_ready: !cache_needs_retranslate && saved.dxil_count >= 25_000,
            predictor_available,
            cache_outdated,
            outdated_reason,
            cache_needs_retranslate,
            orphan_blobs_detected: detect_orphan_blobs(
                saved.blob_count,
                saved.listed_pipelines,
                checkpoint.as_ref().map(|c| c.tier),
            ),
            checkpoint,
            stats_exact: true,
            modern_pack_ready: false,
            modern_raw_pack_ready: false,
            modern_pack_bytes: 0,
            modern_pack_abi_ok: true,
        };
    }

    let listed_pipelines = count_framed_bin(&pipes_dir.join("created-pipelines.bin"), b"VICPSOS1");
    let drawn_pipelines = fs::read_to_string(pipes_dir.join("drawn-pipelines.txt"))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count() as u64)
        .unwrap_or(0);
    let stage1_ready = !cache_needs_retranslate && stage1_stamp_path(cache_dir).is_file();
    ShaderCacheStatus {
        engine: "legacy".into(),
        dxil_count: 0,
        dxil_bytes: 0,
        blob_count: 0,
        blob_bytes: 0,
        listed_pipelines,
        drawn_pipelines,
        has_minimum_shaders: true,
        stage1_ready,
        predictor_available,
        cache_outdated,
        outdated_reason,
        cache_needs_retranslate,
        orphan_blobs_detected: false,
        checkpoint,
        stats_exact: false,
        modern_pack_ready: false,
        modern_raw_pack_ready: false,
        modern_pack_bytes: 0,
        modern_pack_abi_ok: true,
    }
}

pub fn cache_status(base: &Path, cache_dir: &Path) -> ShaderCacheStatus {
    let shaders_dir = cache_dir.join("shaders");
    let pipes_dir = cache_dir.join("pipelines");
    // Translated shader cache files in `cache/shaders/` are content-addressed hashes (no .dxil extension).
    let (dxil_count, dxil_bytes) = count_dir_files(&shaders_dir, None);
    let mut blob_count = 0u64;
    let mut blob_bytes = 0u64;
    for bd in find_blob_dirs(&pipes_dir) {
        let (c, b) = count_dir_files(&bd, None);
        blob_count += c;
        blob_bytes += b;
    }
    let listed_pipelines = count_framed_bin(&pipes_dir.join("created-pipelines.bin"), b"VICPSOS1");
    let drawn_pipelines = fs::read_to_string(pipes_dir.join("drawn-pipelines.txt"))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count() as u64)
        .unwrap_or(0);
    let checkpoint: Option<CompilerCheckpoint> = fs::read_to_string(checkpoint_path(cache_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    // Mandatory first-launch gate: require at least translated shaders (~500+) or existing blobs (~1000+)
    let has_minimum_shaders = dxil_count >= 500 || blob_count >= 1000;
    // Detect outdated cache when translator, schema, GPU driver, or shader-replace changed.
    let (cache_outdated, outdated_reason, cache_needs_retranslate) = check_cache_outdated(
        cache_dir,
        has_minimum_shaders,
        engine_beside(base).as_deref(),
        default_shader_replace_beside(base).as_deref(),
    );
    let stage1_ready = !cache_needs_retranslate && dxil_count >= 25_000;
    let status = ShaderCacheStatus {
        engine: "legacy".into(),
        dxil_count,
        dxil_bytes,
        blob_count,
        blob_bytes,
        listed_pipelines,
        drawn_pipelines,
        has_minimum_shaders,
        stage1_ready,
        predictor_available: true,
        cache_outdated,
        outdated_reason,
        cache_needs_retranslate,
        orphan_blobs_detected: detect_orphan_blobs(
            blob_count,
            listed_pipelines,
            checkpoint.as_ref().map(|c| c.tier),
        ),
        checkpoint,
        stats_exact: true,
        modern_pack_ready: false,
        modern_raw_pack_ready: false,
        modern_pack_bytes: 0,
        modern_pack_abi_ok: true,
    };
    save_cached_stats(cache_dir, &status);
    status
}

pub fn verify_cache(cache_dir: &Path) -> Result<CacheVerifyReport> {
    let mut rep = CacheVerifyReport {
        total_shaders: 0,
        corrupt_shaders: 0,
        total_blobs: 0,
        corrupt_blobs: 0,
        listed_pipelines: count_framed_bin(&cache_dir.join("pipelines").join("created-pipelines.bin"), b"VICPSOS1"),
        drawn_pipelines: fs::read_to_string(cache_dir.join("pipelines").join("drawn-pipelines.txt"))
            .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count() as u64)
            .unwrap_or(0),
        total_bytes: 0,
        temp_leftovers: 0,
    };
    let mut stack = vec![cache_dir.join("shaders")];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                rep.total_bytes += len;
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name.ends_with(".tmp") || name.ends_with(".part") {
                    rep.temp_leftovers += 1;
                } else {
                    rep.total_shaders += 1;
                    if len < 32 {
                        rep.corrupt_shaders += 1;
                    }
                }
            }
        }
    }
    // Modern engine cache artifacts (`render.pack`, `render.raw.pack`, `pipelines/pc/`).
    let main_pack = cache_dir.join("render.pack");
    if main_pack.is_file() {
        let len = fs::metadata(&main_pack).map(|m| m.len()).unwrap_or(0);
        rep.total_bytes += len;
        rep.total_shaders += 1;
        if !is_valid_modern_pack_file(&main_pack) {
            rep.corrupt_shaders += 1;
        }
    }
    let raw_pack = cache_dir.join("render.raw.pack");
    if raw_pack.is_file() {
        let len = fs::metadata(&raw_pack).map(|m| m.len()).unwrap_or(0);
        rep.total_bytes += len;
        rep.total_shaders += 1;
        if len < 16 * 1024 {
            rep.corrupt_shaders += 1;
        }
    }
    if let Ok(rd) = fs::read_dir(cache_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name.ends_with(".tmp") || name.ends_with(".part") || name.ends_with(".new") {
                    rep.temp_leftovers += 1;
                    rep.total_bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
                }
            }
        }
    }
    let mut blob_dirs = find_blob_dirs(&cache_dir.join("pipelines"));
    let modern_pc_dir = cache_dir.join("pipelines").join("pc");
    if modern_pc_dir.is_dir() {
        blob_dirs.push(modern_pc_dir);
    }
    for bd in blob_dirs {
        let mut bstack = vec![bd];
        while let Some(d) = bstack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    bstack.push(p);
                } else if p.is_file() {
                    let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                    rep.total_bytes += len;
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name.ends_with(".tmp") || name.ends_with(".part") {
                        rep.temp_leftovers += 1;
                    } else {
                        rep.total_blobs += 1;
                        if len < 48 {
                            rep.corrupt_blobs += 1;
                        }
                    }
                }
            }
        }
    }
    Ok(rep)
}

pub fn repair_cache(cache_dir: &Path) -> Result<CacheRepairReport> {
    let mut report = CacheRepairReport {
        scanned_dxils: 0,
        removed_corrupt_dxils: 0,
        scanned_blobs: 0,
        removed_corrupt_blobs: 0,
        freed_bytes: 0,
    };
    let mut stack = vec![cache_dir.join("shaders")];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                report.scanned_dxils += 1;
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if len < 32 || name.ends_with(".tmp") || name.ends_with(".part") {
                    if fs::remove_file(&p).is_ok() {
                        report.removed_corrupt_dxils += 1;
                        report.freed_bytes += len;
                    }
                }
            }
        }
    }
    // Modern engine packs & leftover temp files in cache root.
    let main_pack = cache_dir.join("render.pack");
    if main_pack.is_file() {
        report.scanned_dxils += 1;
        if !is_valid_modern_pack_file(&main_pack) {
            let len = fs::metadata(&main_pack).map(|m| m.len()).unwrap_or(0);
            if fs::remove_file(&main_pack).is_ok() {
                report.removed_corrupt_dxils += 1;
                report.freed_bytes += len;
                let _ = fs::remove_file(modern_pack_abi_stamp_path(cache_dir));
            }
        }
    }
    let raw_pack = cache_dir.join("render.raw.pack");
    if raw_pack.is_file() {
        report.scanned_dxils += 1;
        let len = fs::metadata(&raw_pack).map(|m| m.len()).unwrap_or(0);
        if len < 16 * 1024 && fs::remove_file(&raw_pack).is_ok() {
            report.removed_corrupt_dxils += 1;
            report.freed_bytes += len;
        }
    }
    if let Ok(rd) = fs::read_dir(cache_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name.ends_with(".tmp") || name.ends_with(".part") || name.ends_with(".new") {
                    let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                    if fs::remove_file(&p).is_ok() {
                        report.removed_corrupt_dxils += 1;
                        report.freed_bytes += len;
                    }
                }
            }
        }
    }
    let mut repair_blob_dirs = find_blob_dirs(&cache_dir.join("pipelines"));
    let modern_pc_dir = cache_dir.join("pipelines").join("pc");
    if modern_pc_dir.is_dir() {
        repair_blob_dirs.push(modern_pc_dir);
    }
    for bd in repair_blob_dirs {
        let mut bstack = vec![bd];
        while let Some(d) = bstack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    bstack.push(p);
                } else if p.is_file() {
                    report.scanned_blobs += 1;
                    let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if len < 48 || name.ends_with(".tmp") || name.ends_with(".part") {
                        if fs::remove_file(&p).is_ok() {
                            report.removed_corrupt_blobs += 1;
                            report.freed_bytes += len;
                        }
                    }
                }
            }
        }
    }
    Ok(report)
}

pub fn reset_progress(cache_dir: &Path) -> Result<()> {
    let cp = checkpoint_path(cache_dir);
    if cp.is_file() {
        fs::remove_file(&cp)?;
    }
    let mcp = modern_checkpoint_path(cache_dir);
    if mcp.is_file() {
        fs::remove_file(&mcp)?;
    }
    Ok(())
}

pub fn phases_summary() -> Vec<PhaseInfo> {
    vec![
        PhaseInfo { phase: 0, tier: "Básico", title: "Base Observada (Gameplay)", approx_count: "~83k–97k", description: "Pipelines reais capturados em gameplay (cidade, sombras, reflexos, clima e HUD)." },
        PhaseInfo { phase: 1, tier: "Básico", title: "Quad-Mask Variants", approx_count: "~14k–19k", description: "Variantes de quad_mask nos 25 render-passes observados (elimina 99% dos stutters de quad)." },
        PhaseInfo { phase: 2, tier: "Recomendado", title: "Mesh-Only (Geometria / Sombras)", approx_count: "~32k", description: "Todos os pares Mesh-only previstos a partir de shaders.rpf + SGD5." },
        PhaseInfo { phase: 3, tier: "Recomendado", title: "Mesh + Pixel (Principais)", approx_count: "~65k", description: "Combinações principais de Mesh + Pixel canonicalizadas para objetos e cenários." },
        PhaseInfo { phase: 4, tier: "Recomendado", title: "Vertex + Pixel (Principais)", approx_count: "~48k", description: "Passes clássicos Vertex + Pixel para UI, vegetação, partículas e efeitos." },
        PhaseInfo { phase: 5, tier: "Recomendado", title: "SGD5 Extras & Materiais", approx_count: "~30k", description: "Shaders adicionais descobertos nos containers SGD5 de shaders.rpf." },
        PhaseInfo { phase: 6, tier: "Completo", title: "Mesh + Pixel Expandido", approx_count: "~24k", description: "Variações secundárias de blend/depth para áreas novas do mapa." },
        PhaseInfo { phase: 7, tier: "Completo", title: "Vertex + Pixel Expandido", approx_count: "~18k", description: "Variantes raras de efeitos climáticos, água e pós-processamento." },
        PhaseInfo { phase: 8, tier: "Completo", title: "Compute & Ray Tracing Extras", approx_count: "~12k", description: "Dispatches de iluminação global, sombras RT e denoising." },
        PhaseInfo { phase: 9, tier: "Completo", title: "Cobertura Total ", approx_count: "~20k", description: "Padrões residuais para cobertura máxima de mapa sem compilação em jogo." },
    ]
}

/// The catalog phase (1-based) that `done` of `total` falls in, by the phases'
/// record counts: the compiler takes the catalog in phase order.
fn phase_at(weights: &[u64], done: u64, total: u64) -> Option<u32> {
    let sum: u64 = weights.iter().sum();
    if sum == 0 || total == 0 {
        return None;
    }
    let reached = (done.min(total) as f64 / total as f64) * sum as f64;
    let mut acc = 0u64;
    for (i, w) in weights.iter().enumerate() {
        acc += w;
        if reached < acc as f64 {
            return Some(i as u32 + 1);
        }
    }
    Some(weights.len() as u32)
}

fn set_taskbar_progress(app: &AppHandle, status: ProgressBarStatus, progress: Option<u64>) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_progress_bar(ProgressBarState {
            status: Some(status),
            progress,
        });
    }
}

fn emit_console(app: &AppHandle, text: impl Into<String>) {
    let line = process::Line {
        source: "shaders",
        text: text.into(),
    };
    let _ = app.emit("process-log", &[line]);
}

fn resolve_shader_replace(config: &Config, root: &Path) -> Option<PathBuf> {
    if !config.paths.shader_replace.as_os_str().is_empty() && config.paths.shader_replace.is_dir() {
        return Some(config.paths.shader_replace.clone());
    }
    let local = root.join("shader-replace");
    local.is_dir().then_some(local)
}

fn save_checkpoint(cache_dir: &Path, cp: &CompilerCheckpoint) {
    if let Ok(bytes) = serde_json::to_vec_pretty(cp) {
        let _ = crate::settings::atomic_write(&checkpoint_path(cache_dir), &bytes);
    }
}

fn seed_catalog_for_tier(
    app: &AppHandle,
    base: &Path,
    config: &Config,
    tier: ShaderTier,
) -> Result<(Option<PathBuf>, Vec<u64>)> {
    let pipes_dir = config.paths.cache_dir.join("pipelines");
    fs::create_dir_all(&pipes_dir)?;

    // Ultra-Fast (~10k) reuses the existing observed catalog directly when present,
    // avoiding re-generating large predicted catalogs.
    if tier == ShaderTier::Essential && pipes_dir.join("created-pipelines.bin").is_file() {
        emit_console(
            app,
            "[reMono Shaders] Modo Ultra-Rápido (~10k): reutilizando catálogo local para compilar apenas compute + prólogo + pipelines essenciais.",
        );
        return Ok((None, vec![1]));
    }

    // For Recommended / Complete tiers, write the large predicted catalog (~284k / ~349k)
    // into a separate `predicted-catalog/` directory and pass `--catalog` to `warm-pipelines`.
    // That fills the shared `blobs-*/` cache for zero in-game misses WITHOUT bloating
    // `created-pipelines.bin` (keeping game startup fast!).
    let use_separate_catalog =
        !matches!(tier, ShaderTier::Essential | ShaderTier::Basic) && pipes_dir.join("created-pipelines.bin").is_file();
    let target_dir = if use_separate_catalog {
        pipes_dir.join("predicted-catalog")
    } else {
        pipes_dir.clone()
    };
    fs::create_dir_all(&target_dir)?;

    let max_phase = tier.max_phase();
    emit_console(
        app,
        format!(
            "[reMono Shaders] Gerando catálogo expandido em Rust nativo (Fases 0..={max_phase} para {})...",
            tier.label_pt()
        ),
    );

    let report = crate::catalog_predictor::generate_expanded_catalog(
        base,
        &config.paths.cache_dir,
        &config.paths.game_dir,
        &target_dir,
        max_phase,
        |line| emit_console(app, line),
    )
    .map_err(|err| {
        emit_console(app, format!("[Catalog] ERRO ao gerar catálogo expandido: {err:#}"));
        anyhow::anyhow!("Falha ao gerar catálogo expandido ({}): {err}", tier.label_pt())
    })?;

    let weights: Vec<u64> = report.phase_counts.iter().take(max_phase + 1).map(|&(_, n)| n as u64).collect();
    if report.pipelines_written > 0 && target_dir.join("created-pipelines.bin").is_file() {
        return Ok((if use_separate_catalog { Some(target_dir) } else { None }, weights));
    }

    // Fallback: if no catalog was generated and `created-pipelines.bin` is missing, try sibling cache copy.
    let target_bin = pipes_dir.join("created-pipelines.bin");
    if !target_bin.is_file() {
        if let Some(parent) = base.parent() {
            if let Ok(entries) = fs::read_dir(parent) {
                for entry in entries.flatten() {
                    let cand = entry.path().join("cache").join("pipelines");
                    if cand.join("created-pipelines.bin").is_file() {
                        let _ = fs::copy(cand.join("created-pipelines.bin"), &target_bin);
                        let _ = fs::copy(cand.join("created-shaders.bin"), pipes_dir.join("created-shaders.bin"));
                        let _ = fs::copy(cand.join("quad-pipelines.txt"), pipes_dir.join("quad-pipelines.txt"));
                        emit_console(
                            app,
                            format!("[Catalog] Catálogo base importado de {}.", entry.file_name().to_string_lossy()),
                        );
                        break;
                    }
                }
            }
        }
    }
    Ok((None, Vec::new()))
}

impl ShaderCompiler {
    pub fn busy(&self) -> bool {
        let st = self.active.lock().unwrap();
        st.running || st.child.is_some()
    }

    pub fn stop(&self) -> Result<()> {
        let mut st = self.active.lock().unwrap();
        st.cancelled = true;
        if let Some(child) = st.child.as_mut() {
            let _ = child.kill();
        }
        Ok(())
    }

    pub fn start(
        &self,
        app: AppHandle,
        base: PathBuf,
        config: Config,
        tier: ShaderTier,
        jobs: Option<usize>,
        force_retranslate: bool,
    ) -> Result<()> {
        ensure!(!self.busy(), "Compilação de shaders já está em andamento.");
        let hw = crate::hardware::detect_for_adapter(&config.launch.gpu_adapter);
        let inv = crate::engines::detect_inventory(&base, &config, &hw);
        let is_modern = inv.effective == crate::engines::EngineKind::Modern;
        ensure!(
            crate::config::resolve_game_exe(&config.paths.game_dir).is_some(),
            "Pasta do jogo inválida (MicrosoftGame.config ou executável do título não encontrado)."
        );
        if is_modern {
            let modern_exe = inv
                .modern
                .exe_path
                .clone()
                .context("reMono-modern.exe não encontrado em engines\\modern\\.")?;
            let cache_dir = inv.modern.cache_dir.clone();
            let active = self.active.clone();
            {
                let mut st = active.lock().unwrap();
                st.running = true;
                st.cancelled = false;
            }
            thread::spawn(move || {
                let _ = app.emit(
                    "shader-progress",
                    ShaderProgressEvent {
                        active: true,
                        phase: None,
                        tier,
                        stage: "pack".into(),
                        phase_title: "Motor Modern — Preparando render.pack + render.raw.pack...".into(),
                        done: 0,
                        total: 100,
                        made: 0,
                        cached: 0,
                        failed: 0,
                        rate_per_sec: 0.0,
                        eta_seconds: None,
                        finished: false,
                        error: None,
                    },
                );
                let run_result: Result<()> = (|| {
                    fs::create_dir_all(&cache_dir)?;
                    let current_abi = modern_pack_abi(&modern_exe);
                    let card_spec = crate::engines::modern_card_spec(&hw);
                    let expected_stamp = current_abi
                        .as_deref()
                        .map(|abi| modern_pack_stamp_value(abi, &card_spec, &config.paths.game_dir));
                    let saved_stamp = fs::read_to_string(modern_pack_abi_stamp_path(&cache_dir))
                        .ok()
                        .map(|s| s.trim().to_owned());
                    let driver_changed = fs::read_to_string(cache_version_path(&cache_dir))
                        .ok()
                        .and_then(|raw| raw.trim().split_once('|').map(|(_, g)| g.to_owned()))
                        .zip(crate::hardware::gpu_driver_signature())
                        .is_some_and(|(old_gpu, cur_gpu)| old_gpu != cur_gpu);
                    let pack_ready = !force_retranslate
                        && is_valid_modern_pack_file(&cache_dir.join("render.pack"))
                        && cache_dir.join("render.raw.pack").is_file()
                        && expected_stamp.as_deref().is_some_and(|s| saved_stamp.as_deref() == Some(s));

                    if !pack_ready {
                        crate::engines::ensure_engine_runtime_links(&base, &modern_exe);
                        let mut cmd = process::command(&modern_exe);
                        cmd.current_dir(&base)
                            .arg("prepare-pack")
                            .arg(&config.paths.game_dir)
                            .arg(&cache_dir)
                            .arg("--both");
                        for flag in crate::engines::modern_pack_card_args(&hw) {
                            cmd.arg(flag);
                        }
                        let safe_threads = modern_safe_threads(hw.total_ram_bytes, hw.logical_cores, jobs);
                        cmd.args(["--threads", &safe_threads.to_string()]);
                        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
                        emit_console(
                            &app,
                            format!(
                                "[reMono Modern] Passo 1/2 — Gerando render.pack + render.raw.pack em {} ({safe_threads} threads · RAM segura)...",
                                cache_dir.display()
                            ),
                        );
                        let mut child = cmd.spawn().context("Falha ao iniciar reMono-modern.exe prepare-pack")?;
                        let stdout = child.stdout.take();
                        let stderr = child.stderr.take();
                        if let Some(err_stream) = stderr {
                            let app_err = app.clone();
                            thread::spawn(move || {
                                for line in BufReader::new(err_stream).lines().map_while(Result::ok) {
                                    emit_console(&app_err, line);
                                }
                            });
                        }
                        {
                            active.lock().unwrap().child = Some(child);
                        }
                        let mut eta_est = EtaEstimator::new();
                        if let Some(out) = stdout {
                            for line in BufReader::new(out).lines().map_while(Result::ok) {
                                if let Some(rest) = line.strip_prefix("PACK_PROGRESS ") {
                                    let mut kind = "main";
                                    let mut done = 0u64;
                                    let mut total = 0u64;
                                    let mut pct = 0u64;
                                    for kv in rest.split_whitespace() {
                                        if let Some((k, v)) = kv.split_once('=') {
                                            match k {
                                                "kind" => kind = v,
                                                "done" => done = v.parse().unwrap_or(0),
                                                "total" => total = v.parse().unwrap_or(0),
                                                "pct" => pct = v.parse().unwrap_or(0),
                                                _ => {}
                                            }
                                        }
                                    }
                                    let (rate, eta) = eta_est.update(done, total);
                                    set_taskbar_progress(&app, ProgressBarStatus::Normal, Some(pct.min(100)));
                                    let _ = app.emit(
                                        "shader-progress",
                                        ShaderProgressEvent {
                                            active: true,
                                            phase: None,
                                            tier,
                                            stage: "pack".into(),
                                            phase_title: if kind == "raw" {
                                                "Passo 1/2 — Gerando render.raw.pack (Ray Reconstruction)...".into()
                                            } else {
                                                "Passo 1/2 — Gerando render.pack nativo...".into()
                                            },
                                            done,
                                            total,
                                            made: done,
                                            cached: 0,
                                            failed: 0,
                                            rate_per_sec: rate,
                                            eta_seconds: eta,
                                            finished: false,
                                            error: None,
                                        },
                                    );
                                } else {
                                    emit_console(&app, line);
                                }
                            }
                        }
                        let status = {
                            let mut st = active.lock().unwrap();
                            let s = st.child.as_mut().and_then(|c| c.wait().ok());
                            st.child = None;
                            s
                        };
                        if active.lock().unwrap().cancelled {
                            emit_console(&app, "[reMono Modern] Preparo do render.pack pausado pelo usuário.");
                            return Ok(());
                        }
                        ensure!(
                            status.is_some_and(|s| s.success()),
                            "reMono-modern prepare-pack encerrou com erro"
                        );
                        if let Some(ref stamp) = expected_stamp {
                            let _ = fs::write(modern_pack_abi_stamp_path(&cache_dir), format!("{stamp}\n"));
                        }
                        emit_console(&app, "[reMono Modern] render.pack + render.raw.pack prontos!");
                    } else {
                        emit_console(&app, "[reMono Modern] render.pack já está atualizado — avançando direto para pipelines da GPU!");
                    }

                    // If pack changed or driver changed (or forced clean), prune stale GPU pipeline blobs while
                    // keeping `drawn` history intact so Step 2 rebuilds cleanly for the active driver/GPU.
                    if force_retranslate || !pack_ready || driver_changed {
                        let pc_dir = cache_dir.join("pipelines").join("pc");
                        if pc_dir.is_dir() {
                            if let Ok(rd) = fs::read_dir(&pc_dir) {
                                for entry in rd.flatten() {
                                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                                    if name.contains("drawn") || name.contains("pipelines") && name.ends_with(".bin") {
                                        continue;
                                    }
                                    let p = entry.path();
                                    if p.is_dir() {
                                        let _ = fs::remove_dir_all(&p);
                                    } else {
                                        let _ = fs::remove_file(&p);
                                    }
                                }
                            }
                        }
                    }

                    // Ensure Modern has a real `VICPSOS1` graphics+compute pipeline catalog BEFORE
                    // Passo 2/2 (`prepare-pipelines`) runs so Ultra-Fast/Recommended/Complete never
                    // fall back to compute-only (~2.6k) and leave world graphics PSOs cold on first boot.
                    {
                        let modern_pipes_dir = cache_dir.join("pipelines");
                        let has_catalog = [
                            cache_dir.join("render.pipelines"),
                            modern_pipes_dir.join("pc").join("created.bin"),
                            modern_pipes_dir.join("created-pipelines.bin"),
                        ]
                        .iter()
                        .any(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() >= 100 * 1024));
                        if !has_catalog {
                            let _ = fs::create_dir_all(&modern_pipes_dir);
                            let dst = modern_pipes_dir.join("created-pipelines.bin");
                            let legacy_seed = [
                                base.join("cache").join("pipelines").join("created-pipelines.bin"),
                                base.join("cache-legacy").join("pipelines").join("created-pipelines.bin"),
                            ]
                            .into_iter()
                            .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() >= 100 * 1024));
                            if let Some(src) = legacy_seed {
                                if fs::hard_link(&src, &dst).is_ok() || fs::copy(&src, &dst).is_ok() {
                                    emit_console(
                                        &app,
                                        "[reMono Modern] Catálogo gráfico de pipelines sincronizado a partir do cache local (zero compilação fria no boot).",
                                    );
                                }
                            } else {
                                emit_console(
                                    &app,
                                    format!(
                                        "[reMono Modern] Gerando catálogo gráfico de pipelines a partir de shaders.rpf ({})...",
                                        tier.label_pt()
                                    ),
                                );
                                if let Err(err) = crate::catalog_predictor::generate_expanded_catalog(
                                    &base,
                                    &cache_dir,
                                    &config.paths.game_dir,
                                    &modern_pipes_dir,
                                    tier.max_phase(),
                                    |line| emit_console(&app, line),
                                ) {
                                    emit_console(
                                        &app,
                                        format!("[reMono Modern] Aviso: catálogo preditivo indisponível ({err}); usando fallback de compute."),
                                    );
                                }
                            }
                        }
                    }

                    // Fail fast with an actionable message if the user manually forced Modern Engine
                    // on a GPU without hardware Mesh Shaders (e.g. GTX 1060 / RX 5000).
                    ensure!(
                        hw.supports_mesh_shaders,
                        "Modern Engine requires hardware Mesh Shaders (DX12 Tier 1 + SM 6.6), which this GPU does not support. Switch to Legacy Engine or Auto (GPU) in Shaders & Updates."
                    );

                    // Seed `cache-modern/pipelines/pc/drawn.bin` with real observed gameplay descriptors
                    // (Prologue, Credits, Jason's House, Leonida Keys, Vice City, RT/RR) on fresh installs
                    // so `prepare-pipelines` pre-compiles real graphics pipelines instead of only Compute.
                    let modern_pc_dir = cache_dir.join("pipelines").join("pc");
                    let modern_drawn = modern_pc_dir.join("drawn.bin");
                    let drawn_seed = base
                        .join("engines")
                        .join("modern")
                        .join("modern-drawn-seed.bin");
                    if drawn_seed.is_file()
                        && fs::metadata(&modern_drawn).map_or(true, |m| m.len() < 4096)
                    {
                        let _ = fs::create_dir_all(&modern_pc_dir);
                        if fs::copy(&drawn_seed, &modern_drawn).is_ok() {
                            emit_console(
                                &app,
                                "[reMono Modern] Seeded real gameplay pipeline descriptors (Prologue + Jason's House + Keys + Vice City) for zero-stutter pre-compilation.",
                            );
                        }
                    }

                    // Passo 2/2: Headless D3D12 pipeline pre-compilation INSIDE the reMono Launcher UI
                    // respecting the selected tier (Ultra-Rápido ~10k / Recomendado / Completo) with zero popup window.
                    set_taskbar_progress(&app, ProgressBarStatus::Indeterminate, None);
                    let _ = app.emit(
                        "shader-progress",
                        ShaderProgressEvent {
                            active: true,
                            phase: None,
                            tier,
                            stage: "warm".into(),
                            phase_title: format!(
                                "Passo 2/2 — Compilando pipelines D3D12 ({})...",
                                tier.label_pt()
                            ),
                            done: 0,
                            total: 0,
                            made: 0,
                            cached: 0,
                            failed: 0,
                            rate_per_sec: 0.0,
                            eta_seconds: None,
                            finished: false,
                            error: None,
                        },
                    );
                    let data_dir = crate::config::data_dir(&config.paths.data_dir)?;
                    let mut pcmd = process::command(&modern_exe);
                    pcmd.current_dir(&base)
                        .arg("prepare-pipelines")
                        .args(["--game-dir", &config.paths.game_dir.to_string_lossy()])
                        .args(["--cache-dir", &cache_dir.to_string_lossy()])
                        .args(["--data-dir", &data_dir.to_string_lossy()])
                        .args(["--runtime-dir", &base.to_string_lossy()])
                        .args(["--tier", tier.cli_name()]);
                    if !config.launch.gpu_adapter.trim().is_empty()
                        && !config.launch.gpu_adapter.trim().eq_ignore_ascii_case("auto")
                    {
                        let token = hw
                            .active_gpu_index
                            .map(|i| format!("#{i}"))
                            .unwrap_or_else(|| config.launch.gpu_adapter.trim().to_owned());
                        pcmd.env("LARP_ADAPTER", token);
                    }
                    let safe_pipe_threads = modern_safe_threads(hw.total_ram_bytes, hw.logical_cores, jobs);
                    pcmd.args(["--threads", &safe_pipe_threads.to_string()]);
                    pcmd.stdout(Stdio::piped()).stderr(Stdio::piped());
                    emit_console(
                        &app,
                        format!(
                            "[reMono Modern] Passo 2/2 — Aquecendo pipelines D3D12 ({}, {safe_pipe_threads} threads · RAM segura) dentro do Launcher...",
                            tier.label_pt()
                        ),
                    );
                    let mut pchild = pcmd.spawn().context("Failed to start reMono-modern.exe prepare-pipelines")?;
                    let pout = pchild.stdout.take();
                    let perr = pchild.stderr.take();
                    let last_err_line = Arc::new(Mutex::new(String::new()));
                    if let Some(err_stream) = perr {
                        let app_err = app.clone();
                        let last_err_ref = last_err_line.clone();
                        thread::spawn(move || {
                            for line in BufReader::new(err_stream).lines().map_while(Result::ok) {
                                let trimmed = line.trim();
                                if !trimmed.is_empty() {
                                    *last_err_ref.lock().unwrap() = trimmed.to_owned();
                                }
                                emit_console(&app_err, line);
                            }
                        });
                    }
                    {
                        active.lock().unwrap().child = Some(pchild);
                    }
                    let mut eta_est = EtaEstimator::new();
                    let mut last_done = 0u64;
                    let mut last_total = 0u64;
                    if let Some(out) = pout {
                        for line in BufReader::new(out).lines().map_while(Result::ok) {
                            if let Some(rest) = line.strip_prefix("PIPE_PROGRESS ") {
                                let mut done = 0u64;
                                let mut total = 0u64;
                                let mut pct = 0u64;
                                for kv in rest.split_whitespace() {
                                    if let Some((k, v)) = kv.split_once('=') {
                                        match k {
                                            "done" => done = v.parse().unwrap_or(0),
                                            "total" => total = v.parse().unwrap_or(0),
                                            "pct" => pct = v.parse().unwrap_or(0),
                                            _ => {}
                                        }
                                    }
                                }
                                last_done = done;
                                last_total = total;
                                let (rate, eta) = eta_est.update(done, total);
                                set_taskbar_progress(&app, ProgressBarStatus::Normal, Some(pct.min(100)));
                                let _ = app.emit(
                                    "shader-progress",
                                    ShaderProgressEvent {
                                        active: true,
                                        phase: None,
                                        tier,
                                        stage: "warm".into(),
                                        phase_title: format!(
                                            "Passo 2/2 — Compilando pipelines D3D12 ({})...",
                                            tier.label_pt()
                                        ),
                                        done,
                                        total,
                                        made: done,
                                        cached: 0,
                                        failed: 0,
                                        rate_per_sec: rate,
                                        eta_seconds: eta,
                                        finished: false,
                                        error: None,
                                    },
                                );
                            } else {
                                emit_console(&app, line);
                            }
                        }
                    }
                    let pstatus = {
                        let mut st = active.lock().unwrap();
                        let s = st.child.as_mut().and_then(|c| c.wait().ok());
                        st.child = None;
                        s
                    };
                    if active.lock().unwrap().cancelled {
                        save_modern_checkpoint(
                            &cache_dir,
                            &CompilerCheckpoint {
                                tier,
                                stage: "warm".into(),
                                done: last_done,
                                total: last_total,
                                made: last_done,
                                cached: 0,
                                failed: 0,
                                completed: false,
                            },
                        );
                        emit_console(&app, "[reMono Modern] Compilação de pipelines pausada pelo usuário (progresso salvo).");
                        return Ok(());
                    }
                    if !pstatus.is_some_and(|s| s.success()) {
                        let code_str = pstatus
                            .and_then(|s| s.code())
                            .map(|c| format!("exit code {c}"))
                            .unwrap_or_else(|| "terminated".into());
                        let detail = last_err_line.lock().unwrap().clone();
                        if detail.is_empty() {
                            anyhow::bail!("reMono-modern prepare-pipelines failed ({code_str}). Check Live Console for details.");
                        } else {
                            anyhow::bail!("reMono-modern prepare-pipelines failed ({code_str}): {detail}");
                        }
                    }
                    write_cache_version(&cache_dir);
                    save_modern_checkpoint(
                        &cache_dir,
                        &CompilerCheckpoint {
                            tier,
                            stage: "done".into(),
                            done: last_done.max(last_total),
                            total: last_total.max(last_done),
                            made: last_done,
                            cached: 0,
                            failed: 0,
                            completed: true,
                        },
                    );
                    emit_console(&app, "[reMono Modern] Shaders e pipelines D3D12 prontos para jogar!");
                    Ok(())
                })();
                let cancelled = {
                    let mut st = active.lock().unwrap();
                    st.running = false;
                    st.child = None;
                    st.cancelled
                };
                let err = run_result.err().map(|e| format!("{e:#}"));
                set_taskbar_progress(
                    &app,
                    if err.is_some() { ProgressBarStatus::Error } else { ProgressBarStatus::None },
                    err.is_some().then_some(100),
                );
                let _ = app.emit(
                    "shader-progress",
                    ShaderProgressEvent {
                        active: false,
                        phase: None,
                        tier,
                        stage: if err.is_some() { "error" } else if cancelled { "paused" } else { "done" }.into(),
                        phase_title: if err.is_some() {
                            "Erro ao preparar render.pack do Motor Modern".into()
                        } else if cancelled {
                            "Preparo cancelado pelo usuário".into()
                        } else {
                            "render.pack do Motor Modern pronto para jogar!".into()
                        },
                        done: u64::from(!cancelled),
                        total: u64::from(!cancelled),
                        made: 0,
                        cached: 0,
                        failed: 0,
                        rate_per_sec: 0.0,
                        eta_seconds: Some(0),
                        finished: err.is_none() && !cancelled,
                        error: err,
                    },
                );
            });
            return Ok(());
        }
        let legacy_exe = inv
            .legacy
            .exe_path
            .clone()
            .unwrap_or_else(|| config.paths.larp_exe.clone());
        ensure!(legacy_exe.is_file(), "reMono.exe não encontrado.");
        let mut config = config;
        config.paths.larp_exe = legacy_exe;
        config.paths.cache_dir = inv.legacy.cache_dir;

        let active = self.active.clone();
        {
            let mut st = active.lock().unwrap();
            st.running = true;
            st.cancelled = false;
        }

        thread::spawn(move || {
            let _ = app.emit(
                "shader-progress",
                ShaderProgressEvent {
                    active: true,
                    phase: None,
                    tier,
                    stage: "preparing".into(),
                    phase_title: "Verificando cache local e preparando compilação...".into(),
                    done: 0,
                    total: 0,
                    made: 0,
                    cached: 0,
                    failed: 0,
                    rate_per_sec: 0.0,
                    eta_seconds: None,
                    finished: false,
                    error: None,
                },
            );
            let run_result: Result<()> = (|| {
                let exe = &config.paths.larp_exe;
                let root = exe.parent().unwrap_or(&base);
                process::ensure_legacy_runtime_links(&base, root);
                let cache_dir = &config.paths.cache_dir;
                fs::create_dir_all(cache_dir)?;

                if active.lock().unwrap().cancelled {
                    return Ok(());
                }

                // STAGE 1: Detect whether base DXIL shaders need clean re-translation (schema/translator changed)
                // vs fast Stage 2-only pipeline refresh (GPU driver or shader-replace updated only).
                let sr_dir = resolve_shader_replace(&config, root);
                let saved_version_raw = fs::read_to_string(cache_version_path(cache_dir)).ok();
                let outdated_schema = saved_version_raw
                    .as_deref()
                    .is_some_and(|v| v.trim().split('|').next().unwrap_or("") != CACHE_SCHEMA_VERSION);
                let driver_changed = saved_version_raw
                    .as_deref()
                    .and_then(|v| v.trim().split_once('|').map(|(_, g)| g))
                    .zip(crate::hardware::gpu_driver_signature())
                    .is_some_and(|(old_gpu, cur_gpu)| old_gpu != cur_gpu);
                let translator_changed = !translator_matches(cache_dir, Some(exe));
                let needs_retranslate = outdated_schema || translator_changed;
                let stamp_valid = !needs_retranslate
                    && !force_retranslate
                    && is_stage1_ready(cache_dir, &config.paths.game_dir, 0, false);
                let auto_skip_stage1 = if force_retranslate || needs_retranslate {
                    false
                } else if stamp_valid {
                    true
                } else {
                    let existing_dxil = count_files_up_to(&cache_dir.join("shaders"), 25_000);
                    is_stage1_ready(cache_dir, &config.paths.game_dir, existing_dxil, needs_retranslate)
                };

                if !auto_skip_stage1 {
                    // Safely prune obsolete translated DXIL files before Stage 1 when the translator/schema changed.
                    if needs_retranslate || force_retranslate {
                        let _ = app.emit(
                            "shader-progress",
                            ShaderProgressEvent {
                                active: true,
                                phase: None,
                                tier,
                                stage: "preparing".into(),
                                phase_title: "Limpando shaders antigos antes de retraduzir...".into(),
                                done: 0,
                                total: 0,
                                made: 0,
                                cached: 0,
                                failed: 0,
                                rate_per_sec: 0.0,
                                eta_seconds: None,
                                finished: false,
                                error: None,
                            },
                        );
                        let (removed, freed) = prune_stale_shaders(cache_dir);
                        if removed > 0 {
                            emit_console(
                                &app,
                                format!(
                                    "[reMono Shaders] Limpeza automática: {removed} shaders obsoletos removidos ({:.2} MB liberados).",
                                    freed as f64 / (1024.0 * 1024.0)
                                ),
                            );
                        }
                    }
                    let shaders_rpf = config.paths.game_dir.join("shaders.rpf");
                    let input_target = if shaders_rpf.is_file() {
                        shaders_rpf
                    } else {
                        config.paths.game_dir.clone()
                    };
                    set_taskbar_progress(&app, ProgressBarStatus::Indeterminate, None);
                    let _ = app.emit(
                        "shader-progress",
                        ShaderProgressEvent {
                            active: true,
                            phase: None,
                            tier,
                            stage: "translate".into(),
                            phase_title: "Passo 1/2 — Traduzindo gráficos base do jogo...".into(),
                            done: 0,
                            total: 0,
                            made: 0,
                            cached: 0,
                            failed: 0,
                            rate_per_sec: 0.0,
                            eta_seconds: None,
                            finished: false,
                            error: None,
                        },
                    );
                    emit_console(
                        &app,
                        format!(
                            "[reMono Shaders] Iniciando nível: {} (alvo: {})",
                            tier.label_pt(),
                            input_target.display()
                        ),
                    );

                    let mut cmd = process::command(exe);
                    cmd.current_dir(root)
                        .env("LARP_GAME_DIR", &config.paths.game_dir)
                        .env("LARP_CACHE_DIR", cache_dir)
                        .env("LARP_DATA_DIR", &config.paths.data_dir)
                        .env("LARP_PIPELINE_BLOBS", "1")
                        .env("LARP_RT", &config.launch.rt)
                        .env("NO_COLOR", "1")
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .arg("prepare-shaders")
                        .arg(&input_target);
                    if let Some(sr) = resolve_shader_replace(&config, root) {
                        cmd.env("LARP_SHADER_REPLACE", sr);
                    }
                    if let Some(j) = jobs {
                        cmd.arg("--jobs").arg(j.to_string());
                    }

                    let mut child = cmd.spawn().context("Falha ao iniciar reMono.exe prepare-shaders")?;
                    let stdout = child.stdout.take();
                    let stderr = child.stderr.take();
                    if let Some(err_stream) = stderr {
                        let app_err = app.clone();
                        thread::spawn(move || {
                            let reader = BufReader::new(err_stream);
                            for line in reader.lines().map_while(Result::ok) {
                                emit_console(&app_err, line);
                            }
                        });
                    }
                    {
                        active.lock().unwrap().child = Some(child);
                    }

                    let t0 = Instant::now();
                    let mut last_tb_pct: Option<u64> = None;
                    if let Some(out) = stdout {
                        let reader = BufReader::new(out);
                        for line in reader.lines().map_while(Result::ok) {
                            if let Some(rest) = line.strip_prefix("PROGRESS ") {
                                if let Some((d_s, t_s)) = rest.split_once('/') {
                                    let d = d_s.trim().parse::<u64>().unwrap_or(0);
                                    let t = t_s.trim().parse::<u64>().unwrap_or(0);
                                    let dt = t0.elapsed().as_secs_f64().max(0.05);
                                    let rate = d as f64 / dt;
                                    let eta = if rate > 0.1 && t > d {
                                        Some(((t - d) as f64 / rate) as u64)
                                    } else {
                                        None
                                    };
                                    if t > 0 {
                                        let pct = ((d.saturating_mul(100)) / t).min(100);
                                        if last_tb_pct != Some(pct) {
                                            last_tb_pct = Some(pct);
                                            set_taskbar_progress(&app, ProgressBarStatus::Normal, Some(pct));
                                        }
                                    }
                                    let _ = app.emit(
                                        "shader-progress",
                                        ShaderProgressEvent {
                                            active: true,
                                            phase: None,
                                            tier,
                                            stage: "translate".into(),
                                            phase_title: "Passo 1/2 — Traduzindo gráficos base do jogo...".into(),
                                            done: d,
                                            total: t,
                                            made: d,
                                            cached: 0,
                                            failed: 0,
                                            rate_per_sec: rate,
                                            eta_seconds: eta,
                                            finished: false,
                                            error: None,
                                        },
                                    );
                                }
                            } else {
                                emit_console(&app, line);
                            }
                        }
                    }
                    let status = {
                        let mut st = active.lock().unwrap();
                        let s = st.child.as_mut().and_then(|c| c.wait().ok());
                        st.child = None;
                        s
                    };
                    if active.lock().unwrap().cancelled {
                        emit_console(&app, "[reMono Shaders] Pausado pelo usuário (progresso salvo em disco).");
                        return Ok(());
                    }
                    ensure!(
                        status.is_some_and(|s| s.success()),
                        "prepare-shaders encerrou com erro"
                    );
                    write_stage1_stamp(cache_dir, &config.paths.game_dir);
                    write_translator_stamp(cache_dir, exe);
                } else {
                    emit_console(&app, "[reMono Shaders] Gráficos base já estão prontos — avançando direto para a otimização da GPU!");
                }

                // STAGE 2: Build tier catalog & warm D3D12 PSO blobs offline via warm-pipelines
                // When the GPU driver, translator, or schema changed, prune dead blobs first so
                // Windows' shared `cache/pipelines/blobs/` folder never accumulates gigabytes of
                // D3D12_ERROR_DRIVER_VERSION_MISMATCH leftovers. Preserve blobs on shader-replace
                // updates so unchanged pipelines hit disk cache immediately.
                if needs_retranslate || force_retranslate || driver_changed {
                    let (removed_blobs, freed_blobs) = prune_stale_blobs(cache_dir);
                    if removed_blobs > 0 {
                        emit_console(
                            &app,
                            format!(
                                "[reMono Shaders] Limpeza automática de blobs antigos: {removed_blobs} arquivo(s) obsoleto(s) removido(s) ({:.2} MB liberados).",
                                freed_blobs as f64 / (1024.0 * 1024.0)
                            ),
                        );
                    }
                }
                set_taskbar_progress(&app, ProgressBarStatus::Indeterminate, None);
                let _ = app.emit(
                    "shader-progress",
                    ShaderProgressEvent {
                        active: true,
                        phase: None,
                        tier,
                        stage: "catalog".into(),
                        phase_title: format!("Preparando lista de efeitos para sua placa de vídeo ({})...", tier.label_pt()),
                        done: 0,
                        total: 0,
                        made: 0,
                        cached: 0,
                        failed: 0,
                        rate_per_sec: 0.0,
                        eta_seconds: None,
                        finished: false,
                        error: None,
                    },
                );
                let (catalog_dir, phase_weights) = seed_catalog_for_tier(&app, &base, &config, tier)?;
                if active.lock().unwrap().cancelled {
                    emit_console(&app, "[reMono Shaders] Pausado pelo usuário antes do aquecimento da GPU.");
                    return Ok(());
                }

                let (warm_batch, warm_floor_gb, warm_label) = match config.launch.shader_warm_profile.as_str() {
                    "conservative" => ("512", "4", "Conservador (Lotes 512 · 4 GB livre)"),
                    "balanced" => ("2048", "3", "Equilibrado (Lotes 2.048 · 3 GB livre)"),
                    "aggressive" => ("8192", "2", "Agressivo (Lotes 8.192 · 2 GB livre)"),
                    "max" => ("0", "2", "Máximo (Sem fatiamento · 2 GB livre)"),
                    _ => {
                        let ram_gb = crate::hardware::detect()
                            .total_ram_bytes
                            .map_or(16, |b| b / (1024 * 1024 * 1024));
                        if ram_gb <= 16 {
                            ("512", "4", "Auto (<=16 GB RAM · Lotes 512)")
                        } else if ram_gb <= 32 {
                            ("2048", "3", "Auto (<=32 GB RAM · Lotes 2.048)")
                        } else if ram_gb <= 48 {
                            ("8192", "2", "Auto (<=48 GB RAM · Lotes 8.192)")
                        } else {
                            ("0", "2", "Auto (64 GB+ RAM · Lote completo)")
                        }
                    }
                };
                emit_console(
                    &app,
                    format!("[reMono Shaders] Perfil de RAM/Lotes: {warm_label} (BATCH={warm_batch}, FLOOR={warm_floor_gb} GB)"),
                );

                crate::engines::ensure_engine_runtime_links(root, exe);
                let mut wcmd = process::command(exe);
                wcmd.current_dir(root)
                    .env("LARP_GAME_DIR", &config.paths.game_dir)
                    .env("LARP_CACHE_DIR", cache_dir)
                    .env("LARP_DATA_DIR", &config.paths.data_dir)
                    .env("LARP_PIPELINE_BLOBS", "1")
                    .env("LARP_RT", &config.launch.rt)
                    .env("LARP_REMONO_WARM_BATCH", warm_batch)
                    .env("LARP_REMONO_WARM_RAM_FLOOR_GB", warm_floor_gb)
                    .env("NO_COLOR", "1")
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .arg("warm-pipelines")
                    .arg("--no-quad-masks");
                if tier == ShaderTier::Essential {
                    wcmd.env("LARP_PREWARM_TIER", "essential").arg("--essential");
                }
                crate::process::apply_mesh_options(&mut wcmd, &config.launch);
                if let Some(cat) = catalog_dir {
                    wcmd.arg("--catalog").arg(cat);
                }
                if let Some(sr) = resolve_shader_replace(&config, root) {
                    wcmd.env("LARP_SHADER_REPLACE", sr);
                }
                if let Some(j) = jobs {
                    wcmd.arg("--jobs").arg(j.to_string());
                }

                let mut wchild = wcmd.spawn().context("Falha ao iniciar reMono.exe warm-pipelines")?;
                let wout = wchild.stdout.take();
                let werr = wchild.stderr.take();
                if let Some(err_stream) = werr {
                    let app_err = app.clone();
                    thread::spawn(move || {
                        let reader = BufReader::new(err_stream);
                        for line in reader.lines().map_while(Result::ok) {
                            emit_console(&app_err, line);
                        }
                    });
                }
                {
                    active.lock().unwrap().child = Some(wchild);
                }

                let t1 = Instant::now();
                let mut last_done = 0u64;
                let mut last_total = 0u64;
                let mut last_made = 0u64;
                let mut last_cached = 0u64;
                let mut last_failed = 0u64;
                let mut last_warm_tb_pct: Option<u64> = None;

                if let Some(out) = wout {
                    let reader = BufReader::new(out);
                    for line in reader.lines().map_while(Result::ok) {
                        if line.trim() == "WARM_FINALIZING" {
                            set_taskbar_progress(&app, ProgressBarStatus::Indeterminate, None);
                            let _ = app.emit(
                                "shader-progress",
                                ShaderProgressEvent {
                                    active: true,
                                    phase: None,
                                    tier,
                                    stage: "finalizing".into(),
                                    phase_title: "Passo 3 de 3 · Salvando cache no disco e finalizando manifesto...".into(),
                                    done: last_done,
                                    total: last_total,
                                    made: last_made,
                                    cached: last_cached,
                                    failed: last_failed,
                                    rate_per_sec: 0.0,
                                    eta_seconds: None,
                                    finished: false,
                                    error: None,
                                },
                            );
                            continue;
                        }
                        if let Some(rest) = line.strip_prefix("WARM_PROGRESS ") {
                            let mut parts = rest.split_whitespace();
                            if let Some(frac) = parts.next()
                                && let Some((d_s, t_s)) = frac.split_once('/')
                            {
                                last_done = d_s.parse().unwrap_or(last_done);
                                last_total = t_s.parse().unwrap_or(last_total);
                            }
                            for kv in parts {
                                if let Some((k, v)) = kv.split_once('=') {
                                    match k {
                                        "made" => last_made = v.parse().unwrap_or(last_made),
                                        "cached" => last_cached = v.parse().unwrap_or(last_cached),
                                        "failed" => last_failed = v.parse().unwrap_or(last_failed),
                                        _ => {}
                                    }
                                }
                            }
                            if last_total > 0 {
                                let pct = ((last_done.saturating_mul(100)) / last_total).min(100);
                                if last_warm_tb_pct != Some(pct) {
                                    last_warm_tb_pct = Some(pct);
                                    set_taskbar_progress(&app, ProgressBarStatus::Normal, Some(pct));
                                }
                            }
                            let dt = t1.elapsed().as_secs_f64().max(0.05);
                            let rate = last_done as f64 / dt;
                            let eta = if rate > 0.1 && last_total > last_done {
                                Some(((last_total - last_done) as f64 / rate) as u64)
                            } else {
                                None
                            };
                            let cp = CompilerCheckpoint {
                                tier,
                                stage: "warm".into(),
                                done: last_done,
                                total: last_total,
                                made: last_made,
                                cached: last_cached,
                                failed: last_failed,
                                completed: false,
                            };
                            if last_done.is_multiple_of(512) {
                                save_checkpoint(cache_dir, &cp);
                            }
                            let _ = app.emit(
                                "shader-progress",
                                ShaderProgressEvent {
                                    active: true,
                                    phase: phase_at(&phase_weights, last_done, last_total),
                                    tier,
                                    stage: "warm".into(),
                                    phase_title: format!("Otimizando gráficos para sua GPU ({})", tier.label_pt()),
                                    done: last_done,
                                    total: last_total,
                                    made: last_made,
                                    cached: last_cached,
                                    failed: last_failed,
                                    rate_per_sec: rate,
                                    eta_seconds: eta,
                                    finished: false,
                                    error: None,
                                },
                            );
                        } else {
                            emit_console(&app, line);
                        }
                    }
                }
                let wstatus = {
                    let mut st = active.lock().unwrap();
                    let s = st.child.as_mut().and_then(|c| c.wait().ok());
                    st.child = None;
                    s
                };
                let cancelled = active.lock().unwrap().cancelled;
                save_checkpoint(
                    cache_dir,
                    &CompilerCheckpoint {
                        tier,
                        stage: if cancelled { "paused" } else { "done" }.into(),
                        done: last_done,
                        total: last_total,
                        made: last_made,
                        cached: last_cached,
                        failed: last_failed,
                        completed: !cancelled && wstatus.is_some_and(|s| s.success()),
                    },
                );
                if cancelled {
                    emit_console(&app, "[reMono Shaders] Compilação pausada — você pode retomar de onde parou.");
                } else {
                    ensure!(
                        wstatus.is_some_and(|s| s.success()),
                        "warm-pipelines encerrou com erro"
                    );
                    set_taskbar_progress(&app, ProgressBarStatus::Indeterminate, None);
                    let _ = app.emit(
                        "shader-progress",
                        ShaderProgressEvent {
                            active: true,
                            phase: None,
                            tier,
                            stage: "finalizing".into(),
                            phase_title: "Passo 3 de 3 · Limpando arquivos obsoletos e finalizando cache...".into(),
                            done: last_done,
                            total: last_total,
                            made: last_made,
                            cached: last_cached,
                            failed: last_failed,
                            rate_per_sec: 0.0,
                            eta_seconds: None,
                            finished: false,
                            error: None,
                        },
                    );
                    let (pruned_dirs, pruned_bytes) = prune_obsolete_blob_dirs(cache_dir);
                    if pruned_dirs > 0 || pruned_bytes > 0 {
                        emit_console(
                            &app,
                            format!(
                                "[reMono Shaders] Limpeza pós-compilação: {pruned_dirs} pasta(s) antiga(s) de driver removida(s) ({:.2} MB liberados).",
                                pruned_bytes as f64 / (1024.0 * 1024.0)
                            ),
                        );
                    }
                    write_cache_version(cache_dir);
                    write_translator_stamp(cache_dir, exe);
                    write_shader_replace_stamp(cache_dir, sr_dir.as_deref());
                    let _ = fs::remove_file(cache_stats_path(cache_dir));
                    emit_console(
                        &app,
                        format!(
                            "[reMono Shaders] Concluído! total={last_total} novos={last_made} cache={last_cached} falhas={last_failed}"
                        ),
                    );
                }
                Ok(())
            })();

            let cancelled = {
                let mut st = active.lock().unwrap();
                st.running = false;
                st.child = None;
                st.cancelled
            };
            let err = run_result.err().map(|e| format!("{e:#}"));
            if err.is_some() {
                set_taskbar_progress(&app, ProgressBarStatus::Error, Some(100));
            } else if cancelled {
                set_taskbar_progress(&app, ProgressBarStatus::None, None);
            } else {
                set_taskbar_progress(&app, ProgressBarStatus::None, None);
            }
            let _ = app.emit(
                "shader-progress",
                ShaderProgressEvent {
                    active: false,
                    phase: None,
                    tier,
                    stage: if err.is_some() {
                        "error"
                    } else if cancelled {
                        "paused"
                    } else {
                        "done"
                    }
                    .into(),
                    phase_title: if err.is_some() {
                        "Erro na compilação de shaders".into()
                    } else if cancelled {
                        "Compilação pausada — progresso salvo (você pode retomar quando quiser).".into()
                    } else {
                        "Shaders compilados e prontos para jogar!".into()
                    },
                    done: if cancelled { 0 } else { 1 },
                    total: if cancelled { 0 } else { 1 },
                    made: 0,
                    cached: 0,
                    failed: 0,
                    rate_per_sec: 0.0,
                    eta_seconds: Some(0),
                    finished: err.is_none() && !cancelled,
                    error: err,
                },
            );
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phase_follows_the_catalog_order() {
        let w = [100, 50, 0, 50];
        assert_eq!(phase_at(&w, 0, 200), Some(1));
        assert_eq!(phase_at(&w, 99, 200), Some(1));
        assert_eq!(phase_at(&w, 100, 200), Some(2));
        assert_eq!(phase_at(&w, 160, 200), Some(4));
        assert_eq!(phase_at(&w, 200, 200), Some(4));
        assert_eq!(phase_at(&[], 1, 2), None);
        assert_eq!(phase_at(&w, 1, 0), None);
    }

    #[test]
    fn quick_cache_status_persists_stats_and_detects_deletion_live() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let sh = cache.join("shaders");
        fs::create_dir_all(&sh).unwrap();
        assert!(!has_minimum_shaders_fast(&cache));

        for i in 0..505 {
            fs::write(sh.join(format!("sh{i:04}")), b"dxil-bytes").unwrap();
        }
        assert!(has_minimum_shaders_fast(&cache));

        // First quick call before any full scan still opens the play gate immediately.
        let q1 = quick_cache_status(tmp.path(), &cache);
        assert!(q1.has_minimum_shaders);
        assert!(!q1.stats_exact);

        // Full scan persists remono-cache-stats.json.
        let full = cache_status(tmp.path(), &cache);
        assert!(full.has_minimum_shaders);
        assert!(full.stats_exact);
        assert_eq!(full.dxil_count, 505);

        // Subsequent quick call returns exact persisted counts instantly.
        let q2 = quick_cache_status(tmp.path(), &cache);
        assert!(q2.has_minimum_shaders);
        assert!(q2.stats_exact);
        assert_eq!(q2.dxil_count, 505);

        // Deleting shaders invalidates the play gate immediately even with stale stats json.
        fs::remove_dir_all(&sh).unwrap();
        let q3 = quick_cache_status(tmp.path(), &cache);
        assert!(!q3.has_minimum_shaders);
    }

    #[test]
    fn shader_replace_fingerprint_detects_add_modify_and_remove() {
        let tmp = tempfile::tempdir().unwrap();
        let sr = tmp.path().join("shader-replace");
        let cache = tmp.path().join("cache");
        fs::create_dir_all(&cache).unwrap();

        assert_eq!(shader_replace_fingerprint(None), "empty");
        assert_eq!(shader_replace_fingerprint(Some(&sr)), "empty");

        // Baseline recorded when cache has no stamp yet -> no false alarm.
        assert!(shader_replace_matches(&cache, Some(&sr)));

        // Adding a replacement shader immediately marks the cache outdated (Stage 2 only).
        fs::create_dir_all(&sr).unwrap();
        fs::write(sr.join("a.compute.dxil"), b"dxil-v1").unwrap();
        let fp1 = shader_replace_fingerprint(Some(&sr));
        assert_ne!(fp1, "empty");
        assert!(!shader_replace_matches(&cache, Some(&sr)));
        let (outdated, reason, retranslate) = check_cache_outdated(&cache, true, None, Some(&sr));
        assert!(outdated);
        assert_eq!(reason.as_deref(), Some(SHADER_REPLACE_UPDATED));
        assert!(!retranslate);

        // Recording the new stamp clears the outdated state.
        write_shader_replace_stamp(&cache, Some(&sr));
        assert!(shader_replace_matches(&cache, Some(&sr)));

        // Modifying a replacement file invalidates again.
        fs::write(sr.join("a.compute.dxil"), b"dxil-v2-fix").unwrap();
        assert_ne!(shader_replace_fingerprint(Some(&sr)), fp1);
        assert!(!shader_replace_matches(&cache, Some(&sr)));
    }

    #[test]
    fn check_cache_outdated_checks_shader_replace_even_without_version_stamp() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let sr = tmp.path().join("shader-replace");
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir_all(&sr).unwrap();
        fs::write(sr.join("fix.dxil"), b"v1").unwrap();
        write_shader_replace_stamp(&cache, Some(&sr));

        // Update shader-replace while remono-cache-version.txt is absent.
        fs::write(sr.join("fix.dxil"), b"v2").unwrap();
        let (outdated, reason, retranslate) = check_cache_outdated(&cache, true, None, Some(&sr));
        assert!(outdated);
        assert_eq!(reason.as_deref(), Some(SHADER_REPLACE_UPDATED));
        assert!(!retranslate);
    }

    #[test]
    fn prune_stale_shaders_and_old_driver_blobs_preserves_catalog_and_active_blobs() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let sh = cache.join("shaders");
        let pipes = cache.join("pipelines");
        let old_blobs = pipes.join("blobs-old-driver");
        let new_blobs = pipes.join("blobs-new-driver");
        fs::create_dir_all(&sh).unwrap();
        fs::create_dir_all(&old_blobs).unwrap();
        fs::create_dir_all(&new_blobs).unwrap();

        fs::write(sh.join("old1"), b"1234567890").unwrap();
        fs::write(pipes.join("created-pipelines.bin"), b"VICPSOS1").unwrap();
        fs::write(old_blobs.join("stale.blob"), b"old-blob-bytes").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        fs::write(new_blobs.join("fresh.blob"), b"new-blob-bytes").unwrap();
        fs::write(new_blobs.join("partial.tmp"), b"tmp").unwrap();

        let (removed_sh, freed_sh) = prune_stale_shaders(&cache);
        assert_eq!(removed_sh, 1);
        assert_eq!(freed_sh, 10);
        // Gameplay catalog is strictly preserved!
        assert!(pipes.join("created-pipelines.bin").is_file());

        let (pruned_dirs, freed_blobs) = prune_obsolete_blob_dirs(&cache);
        assert_eq!(pruned_dirs, 1);
        assert!(freed_blobs >= 17);
        assert!(!old_blobs.exists());
        assert!(new_blobs.join("fresh.blob").is_file());
        assert!(!new_blobs.join("partial.tmp").exists());
    }

    #[test]
    fn prune_stale_blobs_frees_windows_dead_blobs_while_keeping_catalog() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let pipes = cache.join("pipelines");
        let win_blobs = pipes.join("blobs").join("ab");
        let legacy_blobs = pipes.join("blobs-old-driver");
        let predicted = pipes.join("predicted-catalog");
        fs::create_dir_all(&win_blobs).unwrap();
        fs::create_dir_all(&legacy_blobs).unwrap();
        fs::create_dir_all(&predicted).unwrap();
        fs::write(pipes.join("created-pipelines.bin"), b"VICPSOS1").unwrap();
        fs::write(pipes.join("drawn-pipelines.txt"), b"0001\n").unwrap();
        fs::write(pipes.join("quad-pipelines.txt"), b"0002\n").unwrap();
        fs::write(pipes.join("warm-manifest.bin"), b"manifest-bytes").unwrap();
        fs::write(win_blobs.join("deadblob1"), b"1234567890abcdef").unwrap();
        fs::write(legacy_blobs.join("old1"), b"legacy-blob").unwrap();
        fs::write(predicted.join("created-pipelines.bin"), b"pred").unwrap();

        let (removed, freed) = prune_stale_blobs(&cache);
        assert_eq!(removed, 4);
        assert_eq!(freed, 45);
        assert!(!win_blobs.join("deadblob1").exists());
        assert!(!legacy_blobs.exists());
        assert!(!predicted.exists());
        assert!(!pipes.join("warm-manifest.bin").exists());
        assert!(pipes.join("created-pipelines.bin").is_file());
        assert!(pipes.join("drawn-pipelines.txt").is_file());
        assert!(pipes.join("quad-pipelines.txt").is_file());
    }

    #[test]
    fn orphan_blob_detector_flags_bloated_cache_only() {
        assert!(!detect_orphan_blobs(90_000, 85_000, None));
        assert!(!detect_orphan_blobs(100_000, 10_000, Some(ShaderTier::Essential)));
        assert!(!detect_orphan_blobs(344_663, 108_934, Some(ShaderTier::Complete)));
        assert!(!detect_orphan_blobs(285_000, 108_934, Some(ShaderTier::Recommended)));
        assert!(detect_orphan_blobs(900_000, 300_000, Some(ShaderTier::Complete)));
        assert!(detect_orphan_blobs(250_000, 85_000, Some(ShaderTier::Essential)));
    }

    #[test]
    fn shader_replace_fingerprint_gates_no_rt_and_nvapi_sidecars_by_gpu() {
        let tmp = tempfile::tempdir().unwrap();
        let sr = tmp.path().join("shader-replace");
        fs::create_dir_all(sr.join("no-rt")).unwrap();
        fs::create_dir_all(sr.join("nvapi")).unwrap();
        fs::write(sr.join("base.compute.dxil"), b"base").unwrap();
        fs::write(sr.join("no-rt").join("a.compute.dxil"), b"nort-v1").unwrap();
        fs::write(sr.join("nvapi").join("a.compute.dxil"), b"nvapi-v1").unwrap();

        let amd_rt_before = shader_replace_fingerprint_inner(Some(&sr), false, false);
        let nv_rt_before = shader_replace_fingerprint_inner(Some(&sr), false, true);
        let non_rt_before = shader_replace_fingerprint_inner(Some(&sr), true, false);
        assert_ne!(amd_rt_before, nv_rt_before);
        assert_ne!(amd_rt_before, non_rt_before);

        // Changing `nvapi/` only affects NVIDIA+RT fingerprints.
        fs::write(sr.join("nvapi").join("a.compute.dxil"), b"nvapi-v2").unwrap();
        assert_eq!(amd_rt_before, shader_replace_fingerprint_inner(Some(&sr), false, false));
        assert_eq!(non_rt_before, shader_replace_fingerprint_inner(Some(&sr), true, false));
        assert_ne!(nv_rt_before, shader_replace_fingerprint_inner(Some(&sr), false, true));
    }

    #[test]
    fn modern_verify_repair_and_reset_handle_packs_and_pc_blobs() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache-modern");
        let pc_dir = cache.join("pipelines").join("pc");
        fs::create_dir_all(&pc_dir).unwrap();
        // Truncated render.pack (< 1 MiB) + corrupt tiny blob + valid blob + temp leftover + checkpoint.
        fs::write(cache.join("render.pack"), b"tiny-bad-pack").unwrap();
        fs::write(cache.join("render.pack.tmp"), b"leftover").unwrap();
        fs::write(pc_dir.join("bad.pso"), b"short").unwrap();
        fs::write(pc_dir.join("good.pso"), vec![0xABu8; 128]).unwrap();
        fs::write(modern_checkpoint_path(&cache), b"{}").unwrap();

        let rep = verify_cache(&cache).unwrap();
        assert_eq!(rep.total_shaders, 1);
        assert_eq!(rep.corrupt_shaders, 1);
        assert_eq!(rep.total_blobs, 2);
        assert_eq!(rep.corrupt_blobs, 1);
        assert_eq!(rep.temp_leftovers, 1);

        let fixed = repair_cache(&cache).unwrap();
        assert_eq!(fixed.removed_corrupt_dxils, 2); // bad render.pack + render.pack.tmp
        assert_eq!(fixed.removed_corrupt_blobs, 1);
        assert!(!cache.join("render.pack").exists());
        assert!(!cache.join("render.pack.tmp").exists());
        assert!(!pc_dir.join("bad.pso").exists());
        assert!(pc_dir.join("good.pso").is_file());

        reset_progress(&cache).unwrap();
        assert!(!modern_checkpoint_path(&cache).exists());
    }

    #[test]
    fn modern_safe_threads_caps_parallelism_by_system_ram() {
        let gb = |n: u64| Some(n * 1_073_741_824);
        assert_eq!(modern_safe_threads(gb(8), 16, None), 2);
        assert_eq!(modern_safe_threads(gb(16), 16, None), 4);
        assert_eq!(modern_safe_threads(gb(24), 16, None), 6);
        assert_eq!(modern_safe_threads(gb(64), 16, None), 12);
        assert_eq!(modern_safe_threads(gb(16), 16, Some(10)), 10);
    }
}
