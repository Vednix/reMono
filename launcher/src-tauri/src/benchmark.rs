use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use crate::{config::Config, hardware, process, settings::Values, updater};

const FTBIN_MAGIC: &[u8; 4] = b"RMFT";
const FTBIN_HEADER_LEN: usize = 32;
const GRAPH_BUCKETS: usize = 48;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrametimeBucket {
    pub t_sec: f64,
    pub mean_ms: f64,
    pub p5_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub hitches: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTelemetry {
    pub vram_peak_mb: Option<u64>,
    pub vram_budget_mb: Option<u64>,
    pub l0_spill_active: bool,
    pub no_rt_active: bool,
    pub pipelines_loaded: Option<u64>,
    pub log_file: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdviceItem {
    pub severity: String, // "ok" | "info" | "warn" | "critical"
    pub title_pt: String,
    pub title_en: String,
    pub body_pt: String,
    pub body_en: String,
    pub action_hint: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkSummary {
    pub csv_path: PathBuf,
    pub file_name: String,
    pub source: String, // "presentmon" | "ftbin"
    pub created_at_ms: u64,
    pub frames: usize,
    pub duration_secs: f64,
    pub avg_fps: f64,
    pub low_1_fps: f64,
    pub low_01_fps: f64,
    pub min_fps: f64,
    pub max_fps: f64,
    pub p5_ms: f64,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub hitches_50ms: usize,
    pub hitches_100ms: usize,
    pub app_version: String,
    pub gpu: Option<String>,
    pub resolution: String,
    pub upscaler: String,
    pub console: String,
    pub peak_ram_gb: Option<f64>,
    pub buckets: Vec<FrametimeBucket>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkStatus {
    pub presentmon_installed: bool,
    pub presentmon_path: Option<PathBuf>,
    pub benchmarks_dir: PathBuf,
    pub latest: Option<BenchmarkSummary>,
    pub last_session: Option<BenchmarkSummary>,
    pub telemetry: Option<SessionTelemetry>,
    pub advice: Vec<AdviceItem>,
}

#[derive(Clone, Debug)]
struct ParsedMetrics {
    frames: usize,
    duration_secs: f64,
    avg_fps: f64,
    low_1_fps: f64,
    low_01_fps: f64,
    min_fps: f64,
    max_fps: f64,
    p5_ms: f64,
    median_ms: f64,
    p95_ms: f64,
    max_ms: f64,
    hitches_50ms: usize,
    hitches_100ms: usize,
    buckets: Vec<FrametimeBucket>,
}

pub fn benchmarks_dir(root: &Path) -> PathBuf {
    root.join("benchmarks")
}

fn summarize_frametimes(raw_times: &[f64]) -> Result<ParsedMetrics> {
    let valid: Vec<f64> = raw_times
        .iter()
        .copied()
        .filter(|&ms| ms.is_finite() && ms > 0.05 && ms < 60_000.0)
        .collect();
    ensure!(valid.len() >= 2, "Frametime log has fewer than 2 valid frames");

    let frames = valid.len();
    let sum_ms: f64 = valid.iter().sum();
    let duration_secs = sum_ms / 1000.0;
    ensure!(duration_secs > 0.0, "Invalid frame duration");
    let avg_fps = (frames as f64) / duration_secs;
    let hitches_50ms = valid.iter().filter(|&&t| t >= 50.0).count();
    let hitches_100ms = valid.iter().filter(|&&t| t >= 100.0).count();

    let buckets = build_buckets(&valid, GRAPH_BUCKETS);

    let mut sorted = valid;
    sorted.sort_by(|a, b| a.total_cmp(b));
    let min_ft = sorted[0];
    let max_ft = sorted[frames - 1];
    let pct = |p: f64| -> f64 {
        let idx = ((frames - 1) as f64 * p).round() as usize;
        sorted[idx.min(frames - 1)]
    };
    let p5_ms = pct(0.05);
    let median_ms = sorted[frames / 2];
    let p95_ms = pct(0.95);
    let min_fps = 1000.0 / max_ft;
    let max_fps = 1000.0 / min_ft;

    let slow_mean = |fraction_div: usize| -> f64 {
        let count = (frames / fraction_div).max(1).min(frames);
        let tail = &sorted[frames - count..];
        let avg_ms = tail.iter().sum::<f64>() / (count as f64);
        1000.0 / avg_ms
    };

    Ok(ParsedMetrics {
        frames,
        duration_secs,
        avg_fps,
        low_1_fps: slow_mean(100),
        low_01_fps: slow_mean(1000),
        min_fps,
        max_fps,
        p5_ms,
        median_ms,
        p95_ms,
        max_ms: max_ft,
        hitches_50ms,
        hitches_100ms,
        buckets,
    })
}

fn build_buckets(times: &[f64], target_buckets: usize) -> Vec<FrametimeBucket> {
    if times.is_empty() {
        return Vec::new();
    }
    let count = target_buckets.min(times.len()).max(1);
    let mut out = Vec::with_capacity(count);
    let mut elapsed_ms = 0.0;
    for b in 0..count {
        let lo = b * times.len() / count;
        let hi = ((b + 1) * times.len() / count).max(lo + 1).min(times.len());
        let slice = &times[lo..hi];
        let sum: f64 = slice.iter().sum();
        let mean_ms = sum / slice.len() as f64;
        let hitches = slice.iter().filter(|&&t| t >= 50.0).count() as u32;
        let mut s = slice.to_vec();
        s.sort_by(|a, b| a.total_cmp(b));
        let p5_ms = s[((s.len() - 1) as f64 * 0.05).round() as usize];
        let p95_ms = s[((s.len() - 1) as f64 * 0.95).round() as usize];
        let max_ms = s[s.len() - 1];
        out.push(FrametimeBucket {
            t_sec: (elapsed_ms + sum * 0.5) / 1000.0,
            mean_ms,
            p5_ms,
            p95_ms,
            max_ms,
            hitches,
        });
        elapsed_ms += sum;
    }
    out
}

/// Parses a zero-overhead binary frametime recording (`RMFT v1`, 4 bytes/frame `u32` microseconds).
fn parse_ftbin(path: &Path) -> Result<(u64, ParsedMetrics)> {
    let bytes = fs::read(path).with_context(|| format!("Reading ftbin {}", path.display()))?;
    parse_ftbin_bytes(&bytes)
}

fn parse_ftbin_bytes(bytes: &[u8]) -> Result<(u64, ParsedMetrics)> {
    ensure!(
        bytes.len() >= FTBIN_HEADER_LEN + 8,
        "Frametime .ftbin file is too small"
    );
    ensure!(&bytes[0..4] == FTBIN_MAGIC, "Invalid .ftbin magic");
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    ensure!(version == 1, "Unsupported .ftbin version {version}");
    let started_secs = u64::from_le_bytes(bytes[12..20].try_into().unwrap());
    let payload = &bytes[FTBIN_HEADER_LEN..];
    let n = payload.len() / 4;
    let mut times = Vec::with_capacity(n);
    for chunk in payload.chunks_exact(4) {
        let us = u32::from_le_bytes(chunk.try_into().unwrap());
        if us > 0 {
            times.push(f64::from(us) / 1000.0);
        }
    }
    let parsed = summarize_frametimes(&times)?;
    Ok((started_secs.saturating_mul(1000), parsed))
}

/// Parses a PresentMon v2 (`FrameTime`) or v1 (`MsBetweenPresents`) CSV file.
fn parse_presentmon_csv(path: &Path) -> Result<ParsedMetrics> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("Reading PresentMon CSV {}", path.display()))?;
    parse_presentmon_text(&text)
}

fn parse_presentmon_text(text: &str) -> Result<ParsedMetrics> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let header = lines
        .find(|l| !l.trim().is_empty())
        .context("PresentMon CSV is empty")?;
    let cols: Vec<&str> = header
        .split(',')
        .map(|c| c.trim().trim_matches('"'))
        .collect();
    let ft_col = cols
        .iter()
        .position(|c| {
            c.eq_ignore_ascii_case("FrameTime")
                || c.eq_ignore_ascii_case("MsBetweenPresents")
                || c.eq_ignore_ascii_case("FrameTimeMs")
        })
        .context("CSV header is missing FrameTime / MsBetweenPresents column")?;

    let mut times = Vec::with_capacity(4096);
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(raw) = trimmed.split(',').nth(ft_col)
            && let Ok(ms) = raw.trim().trim_matches('"').parse::<f64>()
        {
            times.push(ms);
        }
    }
    summarize_frametimes(&times)
}

fn peak_private_ram_gb(metrics_csv: &Path) -> Option<f64> {
    let text = fs::read_to_string(metrics_csv).ok()?;
    let mut lines = text.lines();
    let header = lines.next()?;
    let col = header
        .split(',')
        .position(|c| c.trim().eq_ignore_ascii_case("private_mb"))?;
    let mut peak_mb: f64 = 0.0;
    for line in lines {
        if let Some(v) = line.split(',').nth(col).and_then(|s| s.trim().parse::<f64>().ok())
            && v.is_finite()
            && v > peak_mb
        {
            peak_mb = v;
        }
    }
    (peak_mb > 0.0).then_some(peak_mb / 1024.0)
}

fn file_mtime_ms(path: &Path) -> u64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn collect_candidate_csvs(root: &Path) -> Vec<(u64, PathBuf)> {
    let mut found = Vec::new();
    let push_if_csv = |path: PathBuf, out: &mut Vec<(u64, PathBuf)>| {
        if let Ok(meta) = fs::metadata(&path)
            && meta.is_file()
            && meta.len() >= 128
        {
            out.push((file_mtime_ms(&path), path));
        }
    };

    if let Ok(entries) = fs::read_dir(benchmarks_dir(root)) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
            {
                push_if_csv(p, &mut found);
            }
        }
    }

    let sessions_dir = root.join("logs").join("sessions");
    if let Ok(entries) = fs::read_dir(sessions_dir) {
        for entry in entries.flatten() {
            let frames_csv = entry.path().join("frames.csv");
            if frames_csv.is_file() {
                push_if_csv(frames_csv, &mut found);
            }
        }
    }

    found.sort_by(|a, b| b.0.cmp(&a.0));
    found
}

fn collect_candidate_ftbins(root: &Path) -> Vec<(u64, PathBuf)> {
    let mut found = Vec::new();
    let sessions_dir = root.join("logs").join("sessions");
    let Ok(entries) = fs::read_dir(&sessions_dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ftbin"))
            && fs::metadata(&p).is_ok_and(|m| m.len() >= (FTBIN_HEADER_LEN + 40) as u64)
        {
            found.push((file_mtime_ms(&p), p));
        } else if p.is_dir() {
            let nested = p.join("frametimes.ftbin");
            if nested.is_file()
                && fs::metadata(&nested).is_ok_and(|m| m.len() >= (FTBIN_HEADER_LEN + 40) as u64)
            {
                found.push((file_mtime_ms(&nested), nested));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found
}

fn format_upscaler_label(settings: &Values) -> String {
    let up = settings
        .get("upscaler")
        .map(String::as_str)
        .unwrap_or("default");
    let mode = settings
        .get("upscaler_mode")
        .map(String::as_str)
        .unwrap_or("quality");
    let up_disp = match up {
        "dlss" => "DLSS",
        "fsr" => "FSR",
        "xess" => "XeSS",
        "off" => "Off (TAAU)",
        _ => "Auto",
    };
    let mode_disp = match mode {
        "native" => "Native",
        "ultra quality" => "Ultra Quality",
        "quality" => "Quality",
        "balanced" => "Balanced",
        "performance" => "Performance",
        "ultra performance" => "Ultra Performance",
        _ => mode,
    };
    if up == "off" {
        up_disp.to_owned()
    } else {
        format!("{up_disp} {mode_disp}")
    }
}

fn build_summary(
    path: PathBuf,
    source: &str,
    created_at_ms: u64,
    parsed: ParsedMetrics,
    config: &Config,
    settings: &Values,
    hw: &hardware::Hardware,
) -> BenchmarkSummary {
    let parent = path.parent();
    let peak_ram_gb = parent
        .map(|d| d.join("metrics.csv"))
        .and_then(|p| peak_private_ram_gb(&p));
    let mut resolution = config.launch.resolution.clone();
    let mut console = config.launch.console.clone();
    let mut upscaler = format_upscaler_label(settings);
    let mut gpu = hw.gpu.clone();
    let mut app_version = updater::CURRENT_VERSION.to_owned();

    if let Some(profile_path) = parent.map(|d| d.join("profile.json"))
        && let Ok(raw) = fs::read_to_string(profile_path)
        && let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw)
    {
        if let Some(v) = json.get("app_version").and_then(|x| x.as_str()) {
            app_version = v.to_owned();
        }
        if let Some(g) = json
            .get("hardware")
            .and_then(|h| h.get("gpu"))
            .and_then(|x| x.as_str())
        {
            gpu = Some(g.to_owned());
        }
        if let Some(launch) = json.get("launch") {
            if let Some(r) = launch.get("resolution").and_then(|x| x.as_str()) {
                resolution = r.to_owned();
            }
            if let Some(c) = launch.get("console").and_then(|x| x.as_str()) {
                console = c.to_owned();
            }
        }
        if let Some(st) = json.get("settings").and_then(|s| s.as_object()) {
            let mut vals = Values::new();
            for (k, v) in st {
                if let Some(s) = v.as_str() {
                    vals.insert(k.clone(), s.to_owned());
                }
            }
            if !vals.is_empty() {
                upscaler = format_upscaler_label(&vals);
            }
        }
    }

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "session".to_owned());

    BenchmarkSummary {
        csv_path: path,
        file_name,
        source: source.to_owned(),
        created_at_ms,
        frames: parsed.frames,
        duration_secs: parsed.duration_secs,
        avg_fps: parsed.avg_fps,
        low_1_fps: parsed.low_1_fps,
        low_01_fps: parsed.low_01_fps,
        min_fps: parsed.min_fps,
        max_fps: parsed.max_fps,
        p5_ms: parsed.p5_ms,
        median_ms: parsed.median_ms,
        p95_ms: parsed.p95_ms,
        max_ms: parsed.max_ms,
        hitches_50ms: parsed.hitches_50ms,
        hitches_100ms: parsed.hitches_100ms,
        app_version,
        gpu,
        resolution,
        upscaler,
        console,
        peak_ram_gb,
        buckets: parsed.buckets,
    }
}

pub fn latest_summary(
    root: &Path,
    config: &Config,
    settings: &Values,
) -> Option<BenchmarkSummary> {
    let hw = hardware::detect();
    for (mtime, csv_path) in collect_candidate_csvs(root) {
        let Ok(parsed) = parse_presentmon_csv(&csv_path) else {
            continue;
        };
        if parsed.frames < 10 {
            continue;
        }
        return Some(build_summary(
            csv_path,
            "presentmon",
            mtime,
            parsed,
            config,
            settings,
            &hw,
        ));
    }
    None
}

pub fn latest_ftbin_summary(
    root: &Path,
    config: &Config,
    settings: &Values,
) -> Option<BenchmarkSummary> {
    let hw = hardware::detect();
    for (mtime, ft_path) in collect_candidate_ftbins(root) {
        let Ok((started_ms, parsed)) = parse_ftbin(&ft_path) else {
            continue;
        };
        if parsed.frames < 10 {
            continue;
        }
        let ts = if started_ms > 0 { started_ms } else { mtime };
        return Some(build_summary(
            ft_path,
            "ftbin",
            ts,
            parsed,
            config,
            settings,
            &hw,
        ));
    }
    None
}

fn extract_u64_kv(line: &str, key: &str) -> Option<u64> {
    let pos = line.find(key)?;
    let rest = &line[pos + key.len()..];
    let digits: String = rest
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

pub fn parse_latest_log_telemetry(root: &Path) -> Option<SessionTelemetry> {
    let sessions_dir = root.join("logs").join("sessions");
    let mut logs = Vec::new();
    if let Ok(entries) = fs::read_dir(&sessions_dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file()
                && p.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| x.eq_ignore_ascii_case("log"))
            {
                logs.push((file_mtime_ms(&p), p));
            } else if p.is_dir() {
                let gl = p.join("game.log");
                if gl.is_file() {
                    logs.push((file_mtime_ms(&gl), gl));
                }
            }
        }
    }
    logs.sort_by(|a, b| b.0.cmp(&a.0));
    let (_, newest) = logs.into_iter().next()?;
    let bytes = fs::read(&newest).ok()?;
    // Only scan up to the last 2 MiB so huge multi-hour logs parse instantaneously.
    let tail = if bytes.len() > 2 * 1024 * 1024 {
        &bytes[bytes.len() - 2 * 1024 * 1024..]
    } else {
        &bytes[..]
    };
    let text = String::from_utf8_lossy(tail);
    let mut vram_peak_mb: Option<u64> = None;
    let mut vram_budget_mb: Option<u64> = None;
    let mut pipelines_loaded: Option<u64> = None;
    let mut l0_spill_active = false;
    let mut no_rt_active = false;

    for line in text.lines() {
        if line.contains("card memory summary") {
            if let Some(c) = extract_u64_kv(line, "card_mb=") {
                vram_peak_mb = Some(vram_peak_mb.map_or(c, |p| p.max(c)));
            }
            if let Some(b) = extract_u64_kv(line, "budget_mb=") {
                vram_budget_mb = Some(b);
            }
            if let Some(p) = extract_u64_kv(line, "pipelines=") {
                pipelines_loaded = Some(p);
            }
        }
        if line.contains("spilling overflow streamed textures to PC RAM (L0)") {
            l0_spill_active = true;
        }
        if line.contains("using non-RT SM 6.6 miss-stub replacements") {
            no_rt_active = true;
        }
    }

    Some(SessionTelemetry {
        vram_peak_mb,
        vram_budget_mb,
        l0_spill_active,
        no_rt_active,
        pipelines_loaded,
        log_file: newest.file_name().map(|n| n.to_string_lossy().into_owned()),
    })
}

pub fn build_advice(
    hw: &hardware::Hardware,
    config: &Config,
    settings: &Values,
    session: Option<&BenchmarkSummary>,
    telemetry: Option<&SessionTelemetry>,
) -> Vec<AdviceItem> {
    let mut items = Vec::new();
    let vram_gb = hw.vram_bytes.map(|b| b as f64 / 1073741824.0);
    let ram_gb = hw.total_ram_bytes.map(|b| b as f64 / 1073741824.0);
    let up = settings
        .get("upscaler")
        .map(String::as_str)
        .unwrap_or("default")
        .to_ascii_lowercase();

    // 0. Hardware Mesh Shaders check (Pascal GTX 1000 / RDNA 1 RX 5000)
    if !hw.supports_mesh_shaders {
        items.push(AdviceItem {
            severity: "info".into(),
            title_pt: "Emulação de Mesh Shaders ativa".into(),
            title_en: "Mesh Shader emulation active".into(),
            body_pt: "A GPU usa shaders de computação para renderizar a geometria. Isso pode aumentar o tempo por quadro e o uso de memória de vídeo.".into(),
            body_en: "The GPU uses compute shaders to render mesh geometry. This can increase frame time and video memory use.".into(),
            action_hint: None,
        });
    }

    // 1. Non-RTX NVIDIA / GTX / non-RT GPU checks
    if !hw.supports_rt {
        if up == "dlss" || up == "default" {
            items.push(AdviceItem {
                severity: "warn".into(),
                title_pt: "GPU sem DLSS/RT: ative FSR no Upscaling".into(),
                title_en: "Non-RT GPU detected: switch Upscaling to FSR".into(),
                body_pt: "Sua placa não possui Ray Tracing por hardware nem DLSS. Use FSR (Performance ou Balanced) e mantenha Ray Tracing em Off — o reMono ativa automaticamente os shaders miss-stub SM 6.6 para iluminação limpa.".into(),
                body_en: "This GPU lacks hardware Ray Tracing and DLSS. Select FSR (Performance or Balanced) and keep Ray Tracing Off — reMono automatically uses SM 6.6 miss-stub shaders for clean lighting.".into(),
                action_hint: Some("apply-preset:recommended".into()),
            });
        }
    }

    // 2. 4 GB VRAM low-spec card advice
    if let Some(vg) = vram_gb {
        if vg < 5.5 {
            items.push(AdviceItem {
                severity: "warn".into(),
                title_pt: format!("VRAM limitada ({vg:.1} GB): modo Ultra-Compacto (< 3 GB) recomendado"),
                title_en: format!("Tight VRAM ({vg:.1} GB): Ultra-Compact (< 3 GB) mode recommended"),
                body_pt: "Para manter a VRAM abaixo do teto de ~3,0 GB sem travamentos de paginação do Windows, use Series S, 1080p com FSR Performance, Detalhe de Textura = 2 níveis abaixo, Pré-carga de Shaders = Drawn e limite de 30 FPS.".into(),
                body_en: "To stay under the ~3.0 GB usable VRAM ceiling without Windows paging stalls, use Series S, 1080p FSR Performance, Texture Detail = 2 levels down, Preload = Drawn, and 30 FPS cap.".into(),
                action_hint: Some("apply-preset:recommended".into()),
            });
        } else if vg < 11.5 && config.launch.rebar_direct_mode == "on" {
            items.push(AdviceItem {
                severity: "critical".into(),
                title_pt: format!("Desative ReBAR Direct Slab na sua GPU de {vg:.0} GB"),
                title_en: format!("Disable ReBAR Direct Slab on your {vg:.0} GB GPU"),
                body_pt: "Em GPUs abaixo de 12 GB de VRAM, o ReBAR Direct Slab consome VRAM local que empurra texturas e render targets para a memória compartilhada PCIe, derrubando FPS e 1% Low. Mude para Auto ou Off.".into(),
                body_en: "On GPUs under 12 GB VRAM, ReBAR Direct Slab consumes local VRAM and pushes active targets into PCIe shared memory, hurting FPS and 1% Low. Set it to Auto or Off.".into(),
                action_hint: None,
            });
        } else if hw.is_intel_arc && hw.rebar_bios_enabled == Some(false) {
            items.push(AdviceItem {
                severity: "critical".into(),
                title_pt: "Intel Arc exige Resizable BAR ativo na BIOS".into(),
                title_en: "Intel Arc requires Resizable BAR enabled in BIOS".into(),
                body_pt: "Placas Intel Arc dependem diretamente de Above 4G Decoding + Resizable BAR na BIOS. Sem isso há perda severa de FPS e travamentos constantes.".into(),
                body_en: "Intel Arc GPUs critically require Above 4G Decoding + Resizable BAR in BIOS. Without it, expect severe FPS loss and heavy stuttering.".into(),
                action_hint: None,
            });
        } else if hw.supports_rebar && vg >= 11.5 && hw.rebar_bios_enabled == Some(false) {
            items.push(AdviceItem {
                severity: "info".into(),
                title_pt: "Resizable BAR desativado na BIOS".into(),
                title_en: "Resizable BAR is disabled in BIOS".into(),
                body_pt: "Sua GPU tem 12+ GB de VRAM mas o Resizable BAR (Above 4G Decoding) está desligado na BIOS. Ativá-lo melhora a estabilidade do 1% Low durante streaming rápido.".into(),
                body_en: "Your 12+ GB GPU has Resizable BAR disabled in BIOS. Enabling Above 4G Decoding + ReBAR improves 1% Low stability during fast streaming.".into(),
                action_hint: None,
            });
        }
    }

    // 3. RAM & PSO preload check
    if let Some(rg) = ram_gb {
        if rg <= 10.5 {
            items.push(AdviceItem {
                severity: "critical".into(),
                title_pt: format!("RAM insuficiente ({rg:.0} GB) — desempenho não jogável"),
                title_en: format!("Insufficient RAM ({rg:.0} GB) — unplayable performance"),
                body_pt: "O jogo requer no mínimo 16 GB de RAM no Windows (motor + Windows 11 precisam de ~11–12 GB). Com 8 GB ocorrerá paginação pesada no disco, travamentos severos e fechamento inesperado.".into(),
                body_en: "The game requires at least 16 GB RAM on Windows (engine + Windows 11 need ~11–12 GB). With 8 GB RAM, heavy disk paging will cause severe stutters and crashes.".into(),
                action_hint: None,
            });
        } else if rg < 20.0
            && matches!(config.launch.preload_no_depth.as_str(), "all" | "force")
        {
            items.push(AdviceItem {
                severity: "warn".into(),
                title_pt: format!("Pré-carga de pipelines em 'All' com {rg:.0} GB de RAM"),
                title_en: format!("Pipeline preload set to 'All' with {rg:.0} GB RAM"),
                body_pt: "Com menos de 24 GB de RAM, manter todos os pipelines em memória pressiona o pagefile. Use 'Drawn' ou 'Auto' para economizar ~3–4 GB de RAM e reduzir travamentos.".into(),
                body_en: "With under 24 GB RAM, keeping all pipelines resident pressures system commit. Switch to 'Drawn' or 'Auto' to save ~3–4 GB RAM and reduce hitches.".into(),
                action_hint: None,
            });
        }
    }

    // 4. Last session telemetry analysis
    if let Some(tel) = telemetry
        && let (Some(peak), Some(budget)) = (tel.vram_peak_mb, tel.vram_budget_mb)
        && budget > 0
        && peak * 100 / budget >= 95
    {
        items.push(AdviceItem {
            severity: "warn".into(),
            title_pt: format!("VRAM perto/acima do orçamento na última sessão ({peak} / {budget} MB)"),
            title_en: format!("VRAM hit budget ceiling in last session ({peak} / {budget} MB)"),
            body_pt: if tel.l0_spill_active {
                "O transbordamento automático para RAM (L0) foi acionado para evitar crash. Reduza 1 nível de Detalhe de Textura ou a resolução de entrada do upscaler para ganhar mais FPS.".into()
            } else {
                "O uso de VRAM encostou no limite DXGI da placa. Reduza a resolução, use modo Series S ou diminua 1 nível o Detalhe de Textura.".into()
            },
            body_en: if tel.l0_spill_active {
                "Automatic PC RAM (L0) texture spillover engaged to prevent WDDM crashes. Lower Texture Detail by 1 step or use a faster upscaler mode for higher FPS.".into()
            } else {
                "VRAM usage approached your DXGI budget limit. Lower resolution, switch to Series S, or reduce Texture Detail by 1 step.".into()
            },
            action_hint: None,
        });
    }

    if let Some(s) = session {
        let ratio = if s.avg_fps > 0.1 { s.low_1_fps / s.avg_fps } else { 1.0 };
        if s.hitches_50ms > 15 || ratio < 0.55 {
            items.push(AdviceItem {
                severity: "warn".into(),
                title_pt: format!(
                    "Oscilação de frametime detectada (1% Low {:.1} vs Média {:.1} FPS · {} travadas >50 ms)",
                    s.low_1_fps, s.avg_fps, s.hitches_50ms
                ),
                title_en: format!(
                    "Frametime variance detected (1% Low {:.1} vs AVG {:.1} FPS · {} hitches >50 ms)",
                    s.low_1_fps, s.avg_fps, s.hitches_50ms
                ),
                body_pt: "Verifique se os shaders essenciais estão compilados, feche apps com aceleração de GPU em segundo plano e confira se a VRAM ou CPU (trava em 30/45 FPS ajuda muito o pacing) está saturando.".into(),
                body_en: "Ensure shaders are precompiled, close GPU-accelerated background apps, and check whether VRAM or CPU saturation is causing spikes (capping FPS slightly below peak stabilizes pacing).".into(),
                action_hint: None,
            });
        } else if s.avg_fps >= 28.0 && ratio >= 0.65 {
            items.push(AdviceItem {
                severity: "ok".into(),
                title_pt: format!(
                    "Última sessão estável: {:.1} FPS de média · 1% Low {:.1} FPS (P95 {:.1} ms)",
                    s.avg_fps, s.low_1_fps, s.p95_ms
                ),
                title_en: format!(
                    "Last session looked stable: {:.1} AVG FPS · {:.1} 1% Low (P95 {:.1} ms)",
                    s.avg_fps, s.low_1_fps, s.p95_ms
                ),
                body_pt: "O frame pacing está consistente com baixa taxa de travamentos. Você pode usar o botão abaixo para copiar um prompt técnico completo caso queira ajuste fino com IA.".into(),
                body_en: "Frame pacing is consistent with low hitch rate. Use the button below if you want to copy a complete technical prompt for AI-assisted tuning.".into(),
                action_hint: None,
            });
        }
    }

    if items.is_empty() {
        items.push(AdviceItem {
            severity: "ok".into(),
            title_pt: "Configuração coerente com seu hardware".into(),
            title_en: "Configuration looks well-matched to your hardware".into(),
            body_pt: "Jogue uma sessão normal (mesmo sem PresentMon) para preencher automaticamente o gráfico de frametime zero-overhead (.ftbin) aqui.".into(),
            body_en: "Play a normal session (no PresentMon needed) to populate the automatic zero-overhead (.ftbin) frametime dashboard here.".into(),
            action_hint: None,
        });
    }

    items
}

pub fn build_ai_diagnostic_prompt(
    root: &Path,
    config: &Config,
    settings: &Values,
    lang: &str,
) -> String {
    let hw = hardware::detect_for_adapter(&config.launch.gpu_adapter);
    let inv = crate::engines::detect_inventory(root, config, &hw);
    let st = status(root, config, settings);
    let session = st.last_session.as_ref().or(st.latest.as_ref());
    let gpu = hw.gpu.as_deref().unwrap_or("Unknown GPU");
    let vram_gb = hw
        .vram_bytes
        .map_or("?".into(), |b| format!("{:.1} GB", b as f64 / 1073741824.0));
    let cpu = hw.cpu_name.as_deref().unwrap_or("Unknown CPU");
    let ram_gb = hw
        .total_ram_bytes
        .map_or("?".into(), |b| format!("{:.1} GB", b as f64 / 1073741824.0));
    let rebar = if !hw.supports_rebar {
        "Not supported by GPU hardware"
    } else {
        match hw.rebar_bios_enabled {
            Some(true) => "BIOS Enabled",
            Some(false) => "BIOS Disabled",
            None => "Unknown",
        }
    };
    let engine_name = match inv.effective {
        crate::engines::EngineKind::Modern => "Modern (Native D3D12)",
        crate::engines::EngineKind::Legacy => "Legacy (D3D12.X)",
    };
    let engine_mode = if config.launch.engine_mode.trim().is_empty() {
        "auto"
    } else {
        config.launch.engine_mode.as_str()
    };
    let engine_ver = match inv.effective {
        crate::engines::EngineKind::Modern => inv
            .modern
            .version
            .as_deref()
            .unwrap_or(updater::CURRENT_VERSION),
        crate::engines::EngineKind::Legacy => inv
            .legacy
            .version
            .as_deref()
            .unwrap_or(updater::CURRENT_VERSION),
    };
    let engine_abi = match inv.effective {
        crate::engines::EngineKind::Modern => inv
            .modern
            .pack_abi
            .as_deref()
            .map(|a| format!("pack_abi={a}"))
            .unwrap_or_else(|| "pack_abi=?".into()),
        crate::engines::EngineKind::Legacy => inv
            .legacy
            .translator_id
            .as_deref()
            .map(|t| format!("translator-id={t}"))
            .unwrap_or_else(|| "translator-id=default".into()),
    };
    let adapter_str = if config.launch.gpu_adapter.trim().is_empty()
        || config.launch.gpu_adapter.eq_ignore_ascii_case("auto")
    {
        if hw.multi_gpu {
            format!("Auto (#{} of {} GPUs)", hw.active_gpu_index.unwrap_or(1), hw.gpus.len())
        } else {
            "Auto (single GPU)".into()
        }
    } else {
        format!("LARP_ADAPTER={}", config.launch.gpu_adapter)
    };
    let is_ps5_pro = config.launch.console == "series-x"
        && settings
            .get("bvh_quality")
            .is_some_and(|v| v.eq_ignore_ascii_case("ultra"))
        && settings
            .get("global_illumination_quality")
            .is_some_and(|v| v.eq_ignore_ascii_case("high") || v.eq_ignore_ascii_case("ultra"));
    let profile_label = if is_ps5_pro {
        "PS5 Pro (Series X+)"
    } else if config.launch.console == "series-s" {
        "Xbox Series S"
    } else {
        "Xbox Series X"
    };
    let rr_label = {
        let rr_on = settings
            .get("ray_reconstruction")
            .is_some_and(|v| v.eq_ignore_ascii_case("on"));
        let rr_raw = settings
            .get("rr_raw")
            .is_some_and(|v| v.eq_ignore_ascii_case("on"));
        if rr_on && rr_raw {
            "Ultra (rr_raw=on)"
        } else if rr_on {
            "On"
        } else {
            "Off"
        }
    };
    let toksvig = if config.launch.rr_toksvig.trim().is_empty() {
        "1.0"
    } else {
        config.launch.rr_toksvig.as_str()
    };
    let vrs = if config.launch.vrs_mode.trim().is_empty() {
        "auto"
    } else {
        config.launch.vrs_mode.as_str()
    };
    let nr_label = {
        let nr = settings
            .get("neural_rendering")
            .map(String::as_str)
            .unwrap_or("off");
        if nr.eq_ignore_ascii_case("on") {
            let sc = settings
                .get("neural_rendering_scale")
                .map(String::as_str)
                .unwrap_or("100%");
            let ct = settings
                .get("neural_color_tone")
                .map(String::as_str)
                .unwrap_or("100%");
            format!("On ({sc}, ColorTone={ct})")
        } else {
            "Off".into()
        }
    };
    let fg_label = {
        let fg = settings
            .get("frame_generation")
            .map(String::as_str)
            .unwrap_or("off");
        let fg_gen = settings
            .get("frame_generator")
            .map(String::as_str)
            .unwrap_or("auto");
        if fg.eq_ignore_ascii_case("off") || fg.eq_ignore_ascii_case("default") {
            "Off".into()
        } else {
            format!("{fg} ({fg_gen})")
        }
    };
    let fps_cap = settings
        .get("frame_rate")
        .map(String::as_str)
        .unwrap_or("default");
    let perf_block = match session {
        Some(s) => format!(
            "- Source: {} ({})\n- Frames: {} ({:.1}s)\n- AVG FPS: {:.1} | 1% Low: {:.1} | 0.1% Low: {:.1}\n- Frametime: P5 {:.1} ms | Median {:.1} ms | P95 {:.1} ms | Max {:.1} ms\n- Hitches >=50ms: {} | >=100ms: {}",
            s.source,
            s.file_name,
            s.frames,
            s.duration_secs,
            s.avg_fps,
            s.low_1_fps,
            s.low_01_fps,
            s.p5_ms,
            s.median_ms,
            s.p95_ms,
            s.max_ms,
            s.hitches_50ms,
            s.hitches_100ms,
        ),
        None => "- No recorded session yet".into(),
    };
    let tel_block = match st.telemetry.as_ref() {
        Some(t) => format!(
            "- Peak VRAM: {} MB / Budget {} MB | L0 RAM Spill: {} | Non-RT Stubs: {} | Pipelines: {}",
            t.vram_peak_mb.map_or("?".into(), |v| v.to_string()),
            t.vram_budget_mb.map_or("?".into(), |v| v.to_string()),
            t.l0_spill_active,
            t.no_rt_active,
            t.pipelines_loaded.map_or("?".into(), |v| v.to_string()),
        ),
        None => "- No session log telemetry found".into(),
    };

    let guide_url = format!(
        "{}/blob/v{}/docs/LAUNCHER-GUIDE.md",
        config.community.git_url.trim_end_matches('/'),
        updater::CURRENT_VERSION,
    );
    let profile_label = if config.launch.console.eq_ignore_ascii_case("series-x")
        && settings
            .get("bvh_quality")
            .is_some_and(|v| v.eq_ignore_ascii_case("ultra"))
    {
        "PS5 Pro (series-x + ultra)"
    } else {
        config.launch.console.as_str()
    };
    let rr_val = settings
        .get("ray_reconstruction")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or("off");
    let fg_val = settings
        .get("frame_generation")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or("off");
    let fg_gen = settings
        .get("frame_generator")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or("auto");
    let fps_cap = settings
        .get("frame_rate")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or("60");
    let tex_detail = settings
        .get("texture_detail")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or("full");
    let nr_val = settings
        .get("neural_rendering")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or("off");
    let nr_tone = settings
        .get("neural_rendering_color_tone")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or("100%");
    let adapter_val = std::env::var("LARP_ADAPTER")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "Auto".to_owned());

    if lang == "en" {
        format!(
            "Analyze my reMono v{} session (attached diagnostic .zip — includes embedded LAUNCHER-GUIDE.md) and recommend exact step-by-step settings for smooth FPS and 1% Low stability on my hardware.\n\
             Official reMono Launcher Manual & AI Tuning Guide (also bundled inside the .zip as LAUNCHER-GUIDE.md): {guide_url}\n\n\
             ## Hardware\n\
             - CPU: {cpu} ({} threads)\n\
             - GPU: {gpu} ({vram_gb} VRAM · Adapter={adapter_str} · RT={} · DLSS={} · MeshShaders={} · ReBAR={rebar})\n\
             - RAM: {ram_gb} | OS: {}\n\n\
             ## Active Configuration\n\
             - Engine: {engine_name} v{engine_ver} (mode={engine_mode}, {engine_abi}) | GPU Adapter (LARP_ADAPTER): {adapter_val}\n\
             - Profile: {profile_label} | Resolution: {} | FPS Cap: {fps_cap} | Textures: {tex_detail}\n\
             - Upscaler: {} | RT: {} | Ray Recon: {rr_val} (Toksvig: {}) | VRS Foveated: {}\n\
             - DLSS 5 Neural: {nr_val} (Color Tone: {nr_tone}) | Frame Gen: {fg_val} ({fg_gen})\n\
             - Preload: {} | Shader Tier: {} | ReBAR Direct: {} | Workers: {} | Stream Budget: {:?}\n\n\
             ## Last Session Frametimes\n\
             {perf_block}\n\n\
             ## VRAM / Engine Telemetry\n\
             {tel_block}\n\n\
             ## reMono Launcher Map (give me exact menu paths!)\n\
             - Home: 1-Click Presets (Recommended for Your PC / Auto Hardware, Series X, PS5 Pro, Series S), Custom Quick-Save Slots 1-5 (profiles/slot-1..5.json, REMONO1: Share Codes & Import Preview Modal), Multi-GPU selector banner (LARP_ADAPTER), HDD/USB storage banner, and Modern unsupported GPU alert\n\
             - Settings -> Main: Console Profile (Series X / PS5 Pro / Series S), Output Resolution (960x540 to 5120x2880 5K), FPS Cap (20/30/40/60/90/120), Ray Tracing, Draw Distance (20-125%), Traffic/Crowd Density (0-125%, mission-safe), Texture Detail (Full / -1 / -2 levels), Full 3D Trees (Modern), Discord Rich Presence\n\
             - Settings -> Upscaling, DLSS 5 & FG: Upscaler (DLSS=RTX only, FSR=any GPU, XeSS=Intel/any), Mode (Native/Ultra Quality/Quality/Balanced/Performance/Ultra Performance), live DLSS Preset (K/M), Ray Reconstruction (Off/On/Ultra Raw + Toksvig Anti-Shimmer), VRS Foveated (DX12 Tier 2), Reflex (Off when FG Off; On with FG), DLSS 5 Neural + Color Tone (0-100%), Frame Gen (Off/2x/3x/4x/5x/6x · DLSS 4.5 up to 6x on RTX 50; FSR 2x; XeSS 2x/4x Arc) & Generator (DLSS/FSR/XeSS), Low-VRAM FG Mode (4 GB)\n\
             - Settings -> reMono Optimizations: Engine Selector (Auto / Modern Native D3D12 / Legacy D3D12.X), Multi-GPU Adapter (LARP_ADAPTER), ReBAR Direct Slab (Auto/Off on <12 GB; Auto/On on >=12 GB), per-flag LARP_REMONO_* toggles\n\
             - Settings -> Performance, HUD & Logs: Shader Preload (Essential/drawn for <=8 GB VRAM or <=16 GB RAM; Auto for 24-32 GB), Lazy Pipelines (keep Off), Process Priority (Normal when FG active)\n\
             - Shaders & Updates: Unified Legacy/Modern prep — Legacy uses Ultra-Fast (~10k) / Recommended / Complete tiers; Modern builds local cache-modern/render.pack + render.pipelines inside the Launcher; modular manifest.json updates\n\
             - In-Game: F9 cycles Neon Sunset HUD (Shift+F9 automatically if FasterMP is detected); F10 (or Pause -> reMono Menu) opens the unified menu with 1-click presets and batched 'Apply changes (N)'\n\
             - Engine notes: Modern requires hardware DX12 Mesh Shaders (GTX 16 / RTX 20-50 / RX 6000+ / Arc); GTX 10 / RX 5000 must use Legacy (compute mesh_emu). On 4 GB GPUs, ~1.5-2 GB Shared VRAM is normal when Local VRAM <=3.0 GB; 16 GB RAM is minimum.\n\n\
             Please read LAUNCHER-GUIDE.md inside the attached .zip, identify the primary bottleneck (CPU, GPU, VRAM paging, RAM, engine choice, or shaders), and give me a beginner-friendly, click-by-click list of what to change in reMono Launcher.",
            updater::CURRENT_VERSION,
            hw.logical_cores,
            hw.supports_rt,
            hw.supports_dlss,
            hw.supports_mesh_shaders,
            hw.os,
            config.launch.resolution,
            format_upscaler_label(settings),
            config.launch.rt,
            config.launch.rr_toksvig,
            config.launch.vrs_mode,
            config.launch.preload_no_depth,
            config.launch.shader_tier,
            config.launch.rebar_direct_mode,
            if config.launch.subrender_workers == 0 { "Auto".to_owned() } else { config.launch.subrender_workers.to_string() },
            config.launch.stream_budget,
        )
    } else {
        format!(
            "Analise minha sessão do reMono v{} (estou anexando o arquivo .zip de diagnóstico — o manual LAUNCHER-GUIDE.md já está embutido dentro do .zip) e me dê um passo-a-passo simples e direto de quais opções mudar no reMono Launcher para ter mais FPS estável e 1% Low no meu PC.\n\
             Manual Oficial do reMono Launcher & Guia para IA (também incluído offline dentro do .zip como LAUNCHER-GUIDE.md): {guide_url}\n\n\
             ## Hardware\n\
             - CPU: {cpu} ({} threads)\n\
             - GPU: {gpu} ({vram_gb} VRAM · Adaptador={adapter_str} · RT={} · DLSS={} · MeshShaders={} · ReBAR={rebar})\n\
             - RAM: {ram_gb} | SO: {}\n\n\
             ## Configuração Ativa\n\
             - Motor: {engine_name} v{engine_ver} (modo={engine_mode}, {engine_abi}) | Adaptador GPU (LARP_ADAPTER): {adapter_val}\n\
             - Perfil: {profile_label} | Resolução: {} | Limite FPS: {fps_cap} | Texturas: {tex_detail}\n\
             - Upscaler: {} | RT: {} | Ray Recon: {rr_val} (Toksvig: {}) | VRS Foveado: {}\n\
             - DLSS 5 Neural: {nr_val} (Tom de Cor: {nr_tone}) | Frame Gen: {fg_val} ({fg_gen})\n\
             - Pré-carga Shaders: {} | Nível Shaders: {} | ReBAR Direct: {} | Workers: {} | Stream Budget: {:?}\n\n\
             ## Frametimes da Última Sessão\n\
             {perf_block}\n\n\
             ## Telemetria de VRAM / Motor\n\
             {tel_block}\n\n\
             ## Mapa do reMono Launcher (me diga exatamente onde clicar!)\n\
             - Início: Presets 1-Clique (Recomendado p/ seu PC / Auto Hardware, Series X, PS5 Pro, Series S), Slots 1–5 (profiles/slot-1..5.json, códigos REMONO1: e Modal de Prévia/Compatibilidade), seletor Multi-GPU (LARP_ADAPTER), aviso de disco HD/USB e alerta de GPU não suportada no Modern\n\
             - Configurações -> Principais: Perfil de Console (Series X / PS5 Pro / Series S), Resolução de Saída (960x540 até 5120x2880 5K), Limite de FPS (20/30/40/60/90/120), Ray Tracing, Distância (20-125%), Trânsito/Multidão (0-125%, seguro p/ missões), Detalhe das Texturas (Full / -1 / -2 níveis), Árvores 3D Completas (Modern), Discord Rich Presence\n\
             - Configurações -> Upscaling, DLSS 5 & FG: Upscaler (DLSS=só RTX, FSR=qualquer GPU, XeSS=Intel/qualquer), Modo (Native/Ultra Quality/Quality/Balanced/Performance/Ultra Performance), Preset DLSS ao vivo (K/M), Ray Reconstruction (Off/On/Ultra Raw + Toksvig Anti-Shimmer), VRS Foveado (DX12 Tier 2), Reflex (Off sem FG; On com FG), DLSS 5 + Tom de Cor (0-100%), Frame Gen (Off/2x/3x/4x/5x/6x · DLSS 4.5 até 6x em RTX 50; FSR 2x; XeSS 2x/4x Arc) e Gerador (DLSS/FSR/XeSS), Modo Low-VRAM FG (4 GB)\n\
             - Configurações -> reMono Otimizações: Seletor de Motor (Automático / Modern D3D12 Nativo / Legado D3D12.X), Seletor Multi-GPU (LARP_ADAPTER), ReBAR Direct Slab (Auto/Off em <12 GB; Auto/On em >=12 GB), flags LARP_REMONO_*\n\
             - Configurações -> Desempenho, HUD & Logs: Pré-carga de Shaders (Essencial/drawn p/ <=8 GB VRAM ou <=16 GB RAM; Auto p/ 24-32 GB), Lazy Pipelines (deixar Off), Prioridade do Processo (Normal com FG ativo)\n\
             - Shaders & Updates: Preparo unificado Legado/Modern — Legado usa Ultra-Rápido (~10k) / Recomendado / Completo; Modern gera cache-modern/render.pack + render.pipelines dentro do Launcher; updates modulares via manifest.json\n\
             - In-Game: F9 alterna HUD Neon Sunset (Shift+F9 automaticamente com FasterMP); F10 (ou Menu reMono no Pause) abre o menu unificado com predefinições 1-clique e edição em lote 'Aplicar alterações (N)'\n\
             - Notas técnicas: o Motor Modern exige Mesh Shaders DX12 em hardware (GTX 16 / RTX 20-50 / RX 6000+ / Arc); GTX 10 / RX 5000 devem usar o Motor Legado (mesh_emu). Em GPUs de 4 GB, ~1,5-2 GB de Shared VRAM é normal com VRAM local <=3,0 GB; mínimo de 16 GB RAM.\n\n\
             Por favor leia o LAUNCHER-GUIDE.md dentro do .zip anexado, explique em linguagem simples para usuário leigo qual é o gargalo principal (CPU, GPU, VRAM, RAM, escolha de motor ou shaders) e liste exatamente onde clicar no reMono Launcher para melhorar o desempenho.",
            updater::CURRENT_VERSION,
            hw.logical_cores,
            hw.supports_rt,
            hw.supports_dlss,
            hw.supports_mesh_shaders,
            hw.os,
            config.launch.resolution,
            format_upscaler_label(settings),
            config.launch.rt,
            config.launch.rr_toksvig,
            config.launch.vrs_mode,
            config.launch.preload_no_depth,
            config.launch.shader_tier,
            config.launch.rebar_direct_mode,
            if config.launch.subrender_workers == 0 { "Auto".to_owned() } else { config.launch.subrender_workers.to_string() },
            config.launch.stream_budget,
        )
    }
}

pub fn status(root: &Path, config: &Config, settings: &Values) -> BenchmarkStatus {
    let pm = process::find_presentmon_exe(root);
    let hw = hardware::detect();
    let latest = latest_summary(root, config, settings);
    let last_session = latest_ftbin_summary(root, config, settings);
    let telemetry = parse_latest_log_telemetry(root);
    let active_for_advice = last_session.as_ref().or(latest.as_ref());
    let advice = build_advice(&hw, config, settings, active_for_advice, telemetry.as_ref());
    BenchmarkStatus {
        presentmon_installed: pm.is_some(),
        presentmon_path: pm,
        benchmarks_dir: benchmarks_dir(root),
        latest,
        last_session,
        telemetry,
        advice,
    }
}

fn utc_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}{m:02}{d:02}-{hour:02}{min:02}{sec:02}")
}

/// Starts a standalone timed Intel PresentMon ETW capture targeting `reMono.exe`
/// and saving the CSV inside `<root>/benchmarks/`.
pub fn start_timed_capture(root: &Path, duration_secs: u32) -> Result<PathBuf> {
    let pm_exe = process::find_presentmon_exe(root).context(
        "Intel PresentMon is not installed yet. Install it in PC Setup -> Runtimes or click Record Reference Test to download it automatically.",
    )?;
    let dir = benchmarks_dir(root);
    fs::create_dir_all(&dir)
        .with_context(|| format!("Creating benchmarks folder {}", dir.display()))?;
    let duration = duration_secs.clamp(15, 600);
    let out_csv = dir.join(format!("remono-ref4k-{}.csv", utc_stamp()));

    #[cfg(windows)]
    {
        let args = format!(
            "--process_name reMono.exe --output_file \"{}\" --timed {duration} --stop_existing_session --terminate_after_timed --terminate_on_proc_exit --no_console_stats",
            out_csv.display()
        );
        let script = format!(
            "Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -WindowStyle Hidden",
            process::ps_single_quote(&pm_exe.to_string_lossy()),
            process::ps_single_quote(&args),
        );
        process::command("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &script,
            ])
            .spawn()
            .context("Launching Intel PresentMon (requires Administrator/UAC)")?;
    }
    #[cfg(not(windows))]
    {
        let _ = (pm_exe, duration);
        anyhow::bail!("PresentMon ETW capture is only supported on Windows");
    }

    Ok(out_csv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_presentmon_v2_frametime_csv() {
        let mut csv = String::from("Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,PresentMode,CPUStartTime,FrameTime,CPUBusy\n");
        for i in 0..99 {
            csv.push_str(&format!(
                "reMono.exe,1234,0x1,DXGI,0,0,1,Hardware: Independent Flip,{:.3},20.000,10.0\n",
                i as f64 * 0.020
            ));
        }
        csv.push_str("reMono.exe,1234,0x1,DXGI,0,0,1,Hardware: Independent Flip,1.980,60.000,12.0\n");

        let m = parse_presentmon_text(&csv).unwrap();
        assert_eq!(m.frames, 100);
        assert_eq!(m.hitches_50ms, 1);
        assert_eq!(m.hitches_100ms, 0);
        assert!((m.duration_secs - 2.04).abs() < 1e-6);
        assert!((m.avg_fps - (100.0 / 2.04)).abs() < 0.01);
        assert!((m.low_1_fps - (1000.0 / 60.0)).abs() < 0.01);
        assert!((m.min_fps - (1000.0 / 60.0)).abs() < 0.01);
        assert!((m.max_fps - 50.0).abs() < 0.01);
        assert!((m.median_ms - 20.0).abs() < 1e-6);
        assert_eq!(m.buckets.len(), 48);
    }

    #[test]
    fn parses_rmft_v1_binary_ftbin_and_buckets() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"RMFT");
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&1_797_640_000u64.to_le_bytes());
        buf.extend_from_slice(&[0u8; 12]);
        for i in 0..200 {
            let us: u32 = if i == 100 { 120_000 } else { 25_000 };
            buf.extend_from_slice(&us.to_le_bytes());
        }
        let (ts_ms, m) = parse_ftbin_bytes(&buf).unwrap();
        assert_eq!(ts_ms, 1_797_640_000_000);
        assert_eq!(m.frames, 200);
        assert_eq!(m.hitches_50ms, 1);
        assert_eq!(m.hitches_100ms, 1);
        assert!((m.median_ms - 25.0).abs() < 1e-6);
        assert_eq!(m.buckets.len(), 48);
    }

    #[test]
    fn advice_detects_gtx_4gb_and_rebar_under_12gb() {
        let gtx = hardware::Hardware {
            gpu: Some("NVIDIA GeForce GTX 1650".into()),
            vram_bytes: Some(4usize << 30),
            gpus: Vec::new(),
            selected_gpu_token: "auto".into(),
            active_gpu_index: Some(1),
            multi_gpu: false,
            cpu_name: Some("AMD Ryzen 5 5600GT".into()),
            logical_cores: 12,
            total_ram_bytes: Some(32u64 << 30),
            avail_ram_bytes: Some(20u64 << 30),
            os: "Windows 11".into(),
            os_build: 26300,
            recommended_preload: "drawn".into(),
            rebar_recommended: false,
            rebar_bios_enabled: Some(false),
            rebar_bar_bytes: Some(256 << 20),
            supports_rt: false,
            supports_dlss: false,
            supports_mesh_shaders: true,
            supports_barycentrics: None,
            supports_rebar: false,
            is_intel_arc: false,
            desktop_width: Some(1920),
            desktop_height: Some(1080),
        };
        let cfg = Config::default();
        let mut vals = Values::new();
        vals.insert("upscaler".into(), "dlss".into());
        let advice = build_advice(&gtx, &cfg, &vals, None, None);
        assert!(advice.iter().any(|a| a.title_en.contains("Non-RT GPU")));
        assert!(advice.iter().any(|a| a.title_en.contains("Tight VRAM")));
    }

    #[test]
    fn parses_presentmon_v1_ms_between_presents_csv() {
        let csv = "\u{feff}Application,ProcessID,TimeInSeconds,MsBetweenPresents\n\
            reMono.exe,42,0.016,16.667\n\
            reMono.exe,42,0.033,16.667\n\
            reMono.exe,42,0.050,25.000\n\
            reMono.exe,42,0.075,bad_row\n";
        let m = parse_presentmon_text(csv).unwrap();
        assert_eq!(m.frames, 3);
        assert_eq!(m.hitches_50ms, 0);
        assert!((m.max_fps - 60.0).abs() < 0.05);
        assert!((m.min_fps - 40.0).abs() < 0.05);
    }

    #[test]
    fn rejects_empty_or_missing_column_csv() {
        assert!(parse_presentmon_text("").is_err());
        assert!(parse_presentmon_text("Foo,Bar\n1,2\n3,4\n").is_err());
        assert!(parse_presentmon_text("FrameTime\n16.6\n").is_err());
    }

    #[test]
    fn discovers_latest_summary_and_ram_metrics() {
        let tmp = tempfile::tempdir().unwrap();
        let sess = tmp.path().join("logs").join("sessions").join("session-001");
        fs::create_dir_all(&sess).unwrap();
        let mut csv = String::from("Application,FrameTime\n");
        for _ in 0..20 {
            csv.push_str("reMono.exe,25.0\n");
        }
        fs::write(sess.join("frames.csv"), csv).unwrap();
        fs::write(
            sess.join("metrics.csv"),
            "t_s,working_set_mb,private_mb,cpu_pct\n1.0,8192,10240,55.0\n2.0,9000,12288,60.0\n",
        )
        .unwrap();

        let cfg = Config::default();
        let mut vals = Values::new();
        vals.insert("upscaler".into(), "dlss".into());
        vals.insert("upscaler_mode".into(), "quality".into());

        let summary = latest_summary(tmp.path(), &cfg, &vals).unwrap();
        assert_eq!(summary.frames, 20);
        assert!((summary.avg_fps - 40.0).abs() < 0.05);
        assert!((summary.peak_ram_gb.unwrap() - 12.0).abs() < 1e-6);
        assert_eq!(summary.upscaler, "DLSS Quality");
    }

    #[test]
    fn ai_prompt_and_zip_logs_include_v136_features_and_embedded_guide() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        cfg.launch.console = "series-x".into();
        let mut vals = Values::new();
        vals.insert("bvh_quality".into(), "ultra".into());
        vals.insert("ray_reconstruction".into(), "ultra".into());
        vals.insert("frame_rate".into(), "120".into());
        vals.insert("neural_rendering_color_tone".into(), "50%".into());

        let pt = build_ai_diagnostic_prompt(tmp.path(), &cfg, &vals, "pt-BR");
        for needle in [
            "PS5 Pro",
            "90/120",
            "Ultra Raw",
            "Toksvig",
            "VRS Foveado",
            "Tom de Cor",
            "Slots",
            "Shift+F9",
            "Menu reMono",
            "Ultra-Rápido",
            "LARP_ADAPTER",
            "LAUNCHER-GUIDE.md",
        ] {
            assert!(pt.contains(needle), "PT-BR prompt missing {needle}");
        }

        let en = build_ai_diagnostic_prompt(tmp.path(), &cfg, &vals, "en");
        for needle in [
            "PS5 Pro",
            "90/120",
            "Ultra Raw",
            "Toksvig",
            "VRS Foveated",
            "Color Tone",
            "Slots",
            "Shift+F9",
            "reMono Menu",
            "Ultra-Fast",
            "LARP_ADAPTER",
            "LAUNCHER-GUIDE.md",
        ] {
            assert!(en.contains(needle), "EN prompt missing {needle}");
        }

        let zip_path = crate::process::zip_logs(tmp.path(), &cfg).unwrap();
        let file = fs::File::open(&zip_path).unwrap();
        let mut arch = zip::ZipArchive::new(file).unwrap();
        let mut guide = arch
            .by_name("LAUNCHER-GUIDE.md")
            .expect("LAUNCHER-GUIDE.md must be embedded inside diagnostic zip");
        let mut content = String::new();
        std::io::Read::read_to_string(&mut guide, &mut content).unwrap();
        assert!(content.contains("v1.3.9+"));
    }
}
