use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use crate::{config::Config, hardware, process, settings::Values, updater};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkSummary {
    pub csv_path: PathBuf,
    pub file_name: String,
    pub created_at_ms: u64,
    pub frames: usize,
    pub duration_secs: f64,
    pub avg_fps: f64,
    pub low_1_fps: f64,
    pub low_01_fps: f64,
    pub min_fps: f64,
    pub max_fps: f64,
    pub median_ms: f64,
    pub hitches_50ms: usize,
    pub app_version: String,
    pub gpu: Option<String>,
    pub resolution: String,
    pub upscaler: String,
    pub console: String,
    pub peak_ram_gb: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkStatus {
    pub presentmon_installed: bool,
    pub presentmon_path: Option<PathBuf>,
    pub benchmarks_dir: PathBuf,
    pub latest: Option<BenchmarkSummary>,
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
    median_ms: f64,
    hitches_50ms: usize,
}

pub fn benchmarks_dir(root: &Path) -> PathBuf {
    root.join("benchmarks")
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
    let cols: Vec<&str> = header.split(',').map(|c| c.trim().trim_matches('"')).collect();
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
        if let Some(raw) = trimmed.split(',').nth(ft_col) {
            if let Ok(ms) = raw.trim().trim_matches('"').parse::<f64>() {
                if ms.is_finite() && ms > 0.05 && ms < 60_000.0 {
                    times.push(ms);
                }
            }
        }
    }

    ensure!(
        times.len() >= 2,
        "PresentMon CSV has fewer than 2 valid frames"
    );

    let frames = times.len();
    let sum_ms: f64 = times.iter().sum();
    let duration_secs = sum_ms / 1000.0;
    ensure!(duration_secs > 0.0, "Invalid frame duration");
    let avg_fps = (frames as f64) / duration_secs;
    let hitches_50ms = times.iter().filter(|&&t| t >= 50.0).count();

    times.sort_by(|a, b| a.total_cmp(b));
    let min_ft = times[0];
    let max_ft = times[frames - 1];
    let median_ms = times[frames / 2];
    let min_fps = 1000.0 / max_ft;
    let max_fps = 1000.0 / min_ft;

    let slow_mean = |fraction_div: usize| -> f64 {
        let count = (frames / fraction_div).max(1).min(frames);
        let tail = &times[frames - count..];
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
        median_ms,
        hitches_50ms,
    })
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
        if let Some(v) = line.split(',').nth(col).and_then(|s| s.trim().parse::<f64>().ok()) {
            if v.is_finite() && v > peak_mb {
                peak_mb = v;
            }
        }
    }
    (peak_mb > 0.0).then_some(peak_mb / 1024.0)
}

fn collect_candidate_csvs(root: &Path) -> Vec<(u64, PathBuf)> {
    let mut found = Vec::new();
    let push_if_csv = |path: PathBuf, out: &mut Vec<(u64, PathBuf)>| {
        if let Ok(meta) = fs::metadata(&path) {
            if meta.is_file() && meta.len() >= 128 {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64);
                out.push((mtime, path));
            }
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
        let parent = csv_path.parent();
        let peak_ram_gb = parent
            .map(|d| d.join("metrics.csv"))
            .and_then(|p| peak_private_ram_gb(&p));
        let mut resolution = config.launch.resolution.clone();
        let mut console = config.launch.console.clone();
        let mut upscaler = format_upscaler_label(settings);
        let mut gpu = hw.gpu.clone();
        let mut app_version = updater::CURRENT_VERSION.to_owned();

        if let Some(profile_path) = parent.map(|d| d.join("profile.json")) {
            if let Ok(raw) = fs::read_to_string(profile_path) {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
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
            }
        }

        let file_name = csv_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "frames.csv".to_owned());

        return Some(BenchmarkSummary {
            csv_path,
            file_name,
            created_at_ms: mtime,
            frames: parsed.frames,
            duration_secs: parsed.duration_secs,
            avg_fps: parsed.avg_fps,
            low_1_fps: parsed.low_1_fps,
            low_01_fps: parsed.low_01_fps,
            min_fps: parsed.min_fps,
            max_fps: parsed.max_fps,
            median_ms: parsed.median_ms,
            hitches_50ms: parsed.hitches_50ms,
            app_version,
            gpu,
            resolution,
            upscaler,
            console,
            peak_ram_gb,
        });
    }
    None
}

pub fn status(root: &Path, config: &Config, settings: &Values) -> BenchmarkStatus {
    let pm = process::find_presentmon_exe(root);
    BenchmarkStatus {
        presentmon_installed: pm.is_some(),
        presentmon_path: pm,
        benchmarks_dir: benchmarks_dir(root),
        latest: latest_summary(root, config, settings),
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
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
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
        // 99 frames at 20.0 ms (50 FPS) + 1 hitch frame at 60.0 ms (16.67 FPS)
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
        assert!((m.duration_secs - 2.04).abs() < 1e-6);
        assert!((m.avg_fps - (100.0 / 2.04)).abs() < 0.01);
        assert!((m.low_1_fps - (1000.0 / 60.0)).abs() < 0.01);
        assert!((m.min_fps - (1000.0 / 60.0)).abs() < 0.01);
        assert!((m.max_fps - 50.0).abs() < 0.01);
        assert!((m.median_ms - 20.0).abs() < 1e-6);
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
}
