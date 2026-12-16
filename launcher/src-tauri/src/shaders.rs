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
use tauri::{AppHandle, Emitter};

use crate::{config::Config, process};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ShaderTier {
    /// Phase 0-1: Translate all game shaders + warm observed base & quad pipelines (~102k-112k).
    Basic,
    /// Phases 0-5: Base + quads + predicted Mesh/Vertex+Pixel + SGD5 extras (~284k).
    Recommended,
    /// All 10 phases: Maximum ~349,598 predicted pipelines for zero in-game stuttering.
    Complete,
}

impl ShaderTier {
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::Basic => "Básico (Rápido · ~102k–112k)",
            Self::Recommended => "Recomendado (Equilibrado · ~284k)",
            Self::Complete => "Completo / Extremo (~349.598 · 10 Fases)",
        }
    }

    pub fn max_phase(self) -> usize {
        match self {
            Self::Basic => 1,
            Self::Recommended => 5,
            Self::Complete => 9,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderCacheStatus {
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
    pub checkpoint: Option<CompilerCheckpoint>,
    pub stats_exact: bool,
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

fn check_cache_outdated(cache_dir: &Path, has_minimum_shaders: bool) -> (bool, Option<String>) {
    if !has_minimum_shaders {
        return (false, None);
    }
    let stamp_path = cache_version_path(cache_dir);
    let Ok(raw) = fs::read_to_string(&stamp_path) else {
        // First time checking an existing valid cache: record current schema + GPU driver baseline.
        write_cache_version(cache_dir);
        return (false, None);
    };
    let saved = raw.trim();
    let (saved_schema, saved_gpu) = match saved.split_once('|') {
        Some((s, g)) => (s, Some(g)),
        None => (saved, None),
    };
    if saved_schema != CACHE_SCHEMA_VERSION {
        return (
            true,
            Some("Uma atualização do reMono trouxe melhorias nos gráficos e exige atualizar o cache de shaders.".to_owned()),
        );
    }
    if let Some(cur_gpu) = crate::hardware::gpu_driver_signature() {
        match saved_gpu {
            None => {
                // Upgrade legacy schema-only stamp seamlessly without false alarm.
                write_cache_version(cache_dir);
            }
            Some(old_gpu) if old_gpu != cur_gpu => {
                return (
                    true,
                    Some("Atualização do driver da placa de vídeo (ou troca de GPU) detectada — é recomendável atualizar o cache de shaders.".to_owned()),
                );
            }
            _ => {}
        }
    }
    (false, None)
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

fn find_predictor_script(base: &Path) -> Option<PathBuf> {
    let candidates = [
        base.join("tools").join("predict_pipelines_v123.py"),
        base.join("predict_pipelines_v123.py"),
        base.parent()
            .map(|p| p.join("1.3.1.0").join("predict_pipelines_v123.py"))
            .unwrap_or_default(),
        base.parent()
            .map(|p| p.join("1.3.0.2").join("predict_pipelines_v123.py"))
            .unwrap_or_default(),
    ];
    candidates.into_iter().find(|p| p.is_file())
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
    let checkpoint = fs::read_to_string(checkpoint_path(cache_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let (cache_outdated, outdated_reason) = check_cache_outdated(cache_dir, true);
    let predictor_available = find_predictor_script(base).is_some();

    if let Some(saved) = load_cached_stats(cache_dir)
        && (saved.dxil_count >= 500 || saved.blob_count >= 1000)
    {
        return ShaderCacheStatus {
            dxil_count: saved.dxil_count,
            dxil_bytes: saved.dxil_bytes,
            blob_count: saved.blob_count,
            blob_bytes: saved.blob_bytes,
            listed_pipelines: saved.listed_pipelines,
            drawn_pipelines: saved.drawn_pipelines,
            has_minimum_shaders: true,
            stage1_ready: !cache_outdated && saved.dxil_count >= 25_000,
            predictor_available,
            cache_outdated,
            outdated_reason,
            checkpoint,
            stats_exact: true,
        };
    }

    let listed_pipelines = count_framed_bin(&pipes_dir.join("created-pipelines.bin"), b"VICPSOS1");
    let drawn_pipelines = fs::read_to_string(pipes_dir.join("drawn-pipelines.txt"))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count() as u64)
        .unwrap_or(0);
    let stage1_ready = !cache_outdated && stage1_stamp_path(cache_dir).is_file();
    ShaderCacheStatus {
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
        checkpoint,
        stats_exact: false,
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
    let checkpoint = fs::read_to_string(checkpoint_path(cache_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    // Mandatory first-launch gate: require at least translated shaders (~500+) or existing blobs (~1000+)
    let has_minimum_shaders = dxil_count >= 500 || blob_count >= 1000;
    // Detect outdated cache when translator schema or GPU driver version changed.
    let (cache_outdated, outdated_reason) = check_cache_outdated(cache_dir, has_minimum_shaders);
    let stage1_ready = !cache_outdated && dxil_count >= 25_000;
    let status = ShaderCacheStatus {
        dxil_count,
        dxil_bytes,
        blob_count,
        blob_bytes,
        listed_pipelines,
        drawn_pipelines,
        has_minimum_shaders,
        stage1_ready,
        predictor_available: find_predictor_script(base).is_some(),
        cache_outdated,
        outdated_reason,
        checkpoint,
        stats_exact: true,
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
    for bd in find_blob_dirs(&cache_dir.join("pipelines")) {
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
    for bd in find_blob_dirs(&cache_dir.join("pipelines")) {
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
        PhaseInfo { phase: 9, tier: "Completo", title: "Cobertura Total (~349.598)", approx_count: "~20k", description: "Padrões residuais para cobertura máxima de mapa sem compilação em jogo." },
    ]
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
) -> Result<Option<PathBuf>> {
    let pipes_dir = config.paths.cache_dir.join("pipelines");
    fs::create_dir_all(&pipes_dir)?;

    // For Recommended / Complete tiers, write the large predicted catalog (~284k / ~349k)
    // into a separate `predicted-catalog/` directory and pass `--catalog` to `warm-pipelines`.
    // That fills the shared `blobs-*/` cache for zero in-game misses WITHOUT bloating
    // `created-pipelines.bin` (keeping game startup fast!).
    let use_separate_catalog = tier != ShaderTier::Basic && pipes_dir.join("created-pipelines.bin").is_file();
    let target_dir = if use_separate_catalog {
        pipes_dir.join("predicted-catalog")
    } else {
        pipes_dir.clone()
    };
    fs::create_dir_all(&target_dir)?;

    if let Some(pred_script) = find_predictor_script(base) {
        if let Some(pred_dir) = pred_script.parent() {
            let max_phase = tier.max_phase();
            emit_console(
                app,
                format!(
                    "[reMono Shaders] Gerando catálogo expandido (Fases 0..={max_phase} para {})...",
                    tier.label_pt()
                ),
            );
            let py_code = format!(
                r#"
import sys, struct, pathlib
sys.path.insert(0, r"{pred_dir}")
import predict_pipelines_v123 as pred

base_root = pathlib.Path(r"{base_root}")
game = pathlib.Path(r"{game_dir}")
out_pipes = pathlib.Path(r"{out_pipes}")
out_pipes.mkdir(parents=True, exist_ok=True)

plan = pred.build_all_phases(base_root, game)
max_phase = {max_phase}
records = list(plan.get("seed_bodies", []))
quads = set(plan.get("observed_quads", []))
for idx, ph in enumerate(plan.get("phases", [])):
    if idx <= max_phase:
        records.extend(ph.get("records", []))
        quads.update(ph.get("quad_keys", []))

seen = set()
dedup = []
for r in records:
    if r not in seen:
        seen.add(r)
        dedup.append(r)

shaders_map = plan.get("shaders_map", {{}})
if dedup:
    (out_pipes / "created-pipelines.bin").write_bytes(pred.frame_records(dedup))
if shaders_map:
    buf = bytearray(b"VICPSHD1")
    for container in shaders_map.values():
        buf += struct.pack("<I", len(container))
        buf += container
    (out_pipes / "created-shaders.bin").write_bytes(bytes(buf))
if quads:
    (out_pipes / "quad-pipelines.txt").write_text("\n".join(sorted(quads)) + "\n", encoding="utf-8")
print(f"CATALOG_READY pipelines={{len(dedup)}} shaders={{len(shaders_map)}} quads={{len(quads)}}")
"#,
                pred_dir = pred_dir.display(),
                base_root = base.display(),
                game_dir = config.paths.game_dir.display(),
                out_pipes = target_dir.display(),
                max_phase = max_phase,
            );
            let out = process::command("python")
                .args(["-c", &py_code])
                .output();
            match out {
                Ok(o) => {
                    let s = String::from_utf8_lossy(&o.stdout);
                    for line in s.lines() {
                        emit_console(app, format!("[Catalog] {line}"));
                    }
                    if o.status.success() && target_dir.join("created-pipelines.bin").is_file() {
                        return Ok(if use_separate_catalog { Some(target_dir) } else { None });
                    }
                    let e = String::from_utf8_lossy(&o.stderr);
                    let tail = e.lines().last().unwrap_or("erro desconhecido no preditor");
                    emit_console(app, format!("[Catalog] ERRO ao gerar catálogo expandido: {tail}"));
                    if tier != ShaderTier::Basic {
                        anyhow::bail!("Falha ao gerar catálogo expandido ({}): {tail}", tier.label_pt());
                    }
                }
                Err(err) => {
                    emit_console(app, format!("[Catalog] Python não encontrado ({err}); usando catálogo base."));
                    if tier != ShaderTier::Basic {
                        anyhow::bail!("Python é necessário para gerar o catálogo {} ({err}).", tier.label_pt());
                    }
                }
            }
        }
    } else {
        // Portable fallback with zero Python: copy existing created-pipelines.bin from sibling install if missing
        let target_bin = pipes_dir.join("created-pipelines.bin");
        if !target_bin.is_file() {
            if let Some(parent) = base.parent() {
                for sib in ["1.3.1.0", "1.3.0.2", "1.3.0.1", "reMono-0.5.3"] {
                    let cand = parent.join(sib).join("cache").join("pipelines");
                    if cand.join("created-pipelines.bin").is_file() {
                        let _ = fs::copy(cand.join("created-pipelines.bin"), &target_bin);
                        let _ = fs::copy(cand.join("created-shaders.bin"), pipes_dir.join("created-shaders.bin"));
                        let _ = fs::copy(cand.join("quad-pipelines.txt"), pipes_dir.join("quad-pipelines.txt"));
                        emit_console(app, format!("[Catalog] Catálogo base importado de {sib}."));
                        break;
                    }
                }
            }
        }
    }
    Ok(None)
}

impl ShaderCompiler {
    pub fn busy(&self) -> bool {
        self.active.lock().unwrap().child.is_some()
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
        ensure!(config.paths.larp_exe.is_file(), "reMono.exe não encontrado.");
        ensure!(
            crate::config::resolve_game_exe(&config.paths.game_dir).is_some(),
            "Pasta do jogo inválida (MicrosoftGame.config ou executável do título não encontrado)."
        );

        let active = self.active.clone();
        {
            let mut st = active.lock().unwrap();
            st.cancelled = false;
        }

        thread::spawn(move || {
            let run_result: Result<()> = (|| {
                let exe = &config.paths.larp_exe;
                let root = exe.parent().unwrap_or(&base);
                let cache_dir = &config.paths.cache_dir;
                fs::create_dir_all(cache_dir)?;

                // STAGE 1: Automatically skip if base shaders from shaders.rpf are already translated and up-to-date
                // (unless the user explicitly enabled `force_retranslate` in Advanced Mode).
                let (existing_dxil, _) = count_dir_files(&cache_dir.join("shaders"), None);
                let outdated_schema = fs::read_to_string(cache_version_path(cache_dir))
                    .ok()
                    .is_some_and(|v| v.trim().split('|').next().unwrap_or("") != CACHE_SCHEMA_VERSION);
                let auto_skip_stage1 =
                    !force_retranslate && is_stage1_ready(cache_dir, &config.paths.game_dir, existing_dxil, outdated_schema);

                if !auto_skip_stage1 {
                    let shaders_rpf = config.paths.game_dir.join("shaders.rpf");
                    let input_target = if shaders_rpf.is_file() {
                        shaders_rpf
                    } else {
                        config.paths.game_dir.clone()
                    };
                    let _ = app.emit(
                        "shader-progress",
                        ShaderProgressEvent {
                            active: true,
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
                                    let _ = app.emit(
                                        "shader-progress",
                                        ShaderProgressEvent {
                                            active: true,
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
                } else {
                    emit_console(&app, "[reMono Shaders] Gráficos base já estão prontos — avançando direto para a otimização da GPU!");
                }

                // STAGE 2: Build tier catalog & warm D3D12 PSO blobs offline via warm-pipelines
                let _ = app.emit(
                    "shader-progress",
                    ShaderProgressEvent {
                        active: true,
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
                let catalog_dir = seed_catalog_for_tier(&app, &base, &config, tier)?;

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
                    .arg("warm-pipelines");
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

                if let Some(out) = wout {
                    let reader = BufReader::new(out);
                    for line in reader.lines().map_while(Result::ok) {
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
                    write_cache_version(cache_dir);
                    emit_console(
                        &app,
                        format!(
                            "[reMono Shaders] Concluído! total={last_total} novos={last_made} cache={last_cached} falhas={last_failed}"
                        ),
                    );
                }
                Ok(())
            })();

            let err = run_result.err().map(|e| format!("{e:#}"));
            let _ = app.emit(
                "shader-progress",
                ShaderProgressEvent {
                    active: false,
                    tier,
                    stage: if err.is_some() { "error" } else { "done" }.into(),
                    phase_title: if err.is_some() {
                        "Erro na compilação de shaders".into()
                    } else {
                        "Shaders compilados e prontos para jogar!".into()
                    },
                    done: 1,
                    total: 1,
                    made: 0,
                    cached: 0,
                    failed: 0,
                    rate_per_sec: 0.0,
                    eta_seconds: Some(0),
                    finished: err.is_none(),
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
}
