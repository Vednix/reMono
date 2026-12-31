//! Official reMono boot splash curtain (`sunset.rgb` + smoked obsidian glass
//! `rM` emblem + animated progress ring + dynamic `READY TO PLAY` prompt),
//! ported directly from reMono v1.3.5 (`crates/larp-gpu/src/overlay/boot.rs`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::remono_ui::{self, FloatingPicture};

/// Extra hold after the player confirms Start on the `sunset.rgb` boot curtain
/// so the title's own native Play prompt finishes fading out behind the artwork.
const HOLD_AFTER_CONFIRM: Duration = Duration::from_millis(1200);
/// Exact size of `sunset.rgb`: 1920x1080 RGBA background + 256x256 RGBA `rM` mark.
const ART_BYTES: usize = (1920 * 1080 + 256 * 256) * 4;

static DONE: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);
static PERCENT: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static DEVICE: AtomicU64 = AtomicU64::new(0);
static VISIBLE: AtomicBool = AtomicBool::new(false);
static CACHED: AtomicBool = AtomicBool::new(true);
static CONFIRMED_AT: OnceLock<Instant> = OnceLock::new();
static PRELOADED_ART: OnceLock<Option<Vec<u8>>> = OnceLock::new();
static KEY: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Candidate locations for `sunset.rgb` in Dual-Engine layouts:
/// 1. Beside the executable (`exe_dir\sunset.rgb`)
/// 2. Two levels up (`exe_dir\..\..\sunset.rgb` -> shared `reMono\sunset.rgb` root)
/// 3. One level up (`exe_dir\..\sunset.rgb`)
/// 4. `LARP_REMONO_HOME\sunset.rgb`
fn candidate_art_paths() -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(4);
    if let Ok(exe) = std::env::current_exe() {
        out.push(exe.with_file_name("sunset.rgb"));
        if let Some(dir) = exe.parent() {
            if let Some(root) = dir.parent().and_then(|p| p.parent()) {
                out.push(root.join("sunset.rgb"));
            }
            if let Some(parent) = dir.parent() {
                out.push(parent.join("sunset.rgb"));
            }
        }
    }
    if let Ok(home) = std::env::var("LARP_REMONO_HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            out.push(PathBuf::from(trimmed).join("sunset.rgb"));
        }
    }
    out
}

fn load_art_bytes() -> Option<Vec<u8>> {
    if std::env::var("LARP_LOADING_ART").as_deref() == Ok("0") {
        return None;
    }
    for path in candidate_art_paths() {
        if !path.metadata().is_ok_and(|m| m.len() == ART_BYTES as u64) {
            continue;
        }
        if let Ok(data) = std::fs::read(&path)
            && data.len() == ART_BYTES
        {
            tracing::info!("boot: loaded sunset.rgb from {}", path.display());
            return Some(data);
        }
    }
    None
}

/// Starts preloading `sunset.rgb` into RAM early during process boot so the splash
/// curtain appears immediately on window creation without waiting on disk I/O.
pub(crate) fn preload() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if std::env::var("LARP_LOADING_ART").as_deref() == Ok("0") {
            return;
        }
        let _ = std::thread::Builder::new().name("boot-preload".into()).spawn(|| {
            let _ = PRELOADED_ART.get_or_init(load_art_bytes);
        });
    });
}

/// Updates the active device glyph shown beside `READY TO PLAY` (`0` = keyboard, `1` = Xbox, `2` = PlayStation).
#[allow(dead_code)]
pub(crate) fn set_input_device(kind: u64, key_label: Option<&str>) {
    DEVICE.store(kind & 3, Relaxed);
    if let Some(label) = key_label {
        *KEY.lock().unwrap_or_else(|e| e.into_inner()) = label.to_owned();
    }
}

fn fmt_commas(n: u64) -> String {
    let digits = n.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn format_shader_progress(cached: bool, pct: u64, made: u64, total: u64) -> String {
    let phase = if cached { "LOADING SHADERS" } else { "COMPILING SHADERS" };
    if total > 0 {
        format!("{phase}   {pct}%  ({} / {})", fmt_commas(made.min(total)), fmt_commas(total))
    } else {
        format!("{phase}   {pct}%")
    }
}

fn boot_key_label() -> String {
    let label = KEY.lock().unwrap_or_else(|e| e.into_inner());
    if !label.is_empty() {
        return label.clone();
    }
    let (vk, _) = remono_input::mnk::start_key();
    match vk {
        0x10 | 0xA0 | 0xA1 => "SHIFT".to_owned(),
        other => remono_input::mnk::vk_name(other).to_ascii_uppercase(),
    }
}

fn status_text() -> (bool, String) {
    if CONFIRMED_AT.get().is_some() {
        return (false, "LOADING".into());
    }
    if ARMED.load(Acquire) {
        let key = match DEVICE.load(Relaxed) & 3 {
            2 => "ⓧ",
            1 => "Ⓐ",
            _ => {
                let cap = boot_key_label();
                return (true, format!("READY TO PLAY   [{cap}]"));
            }
        };
        return (true, format!("READY TO PLAY   {key}"));
    }
    let total = TOTAL.load(Relaxed);
    let text = if total > 0 {
        format_shader_progress(
            CACHED.load(Relaxed),
            PERCENT.load(Relaxed),
            MADE.load(Relaxed),
            total,
        )
    } else {
        "LOADING".into()
    };
    (false, text)
}

unsafe extern "C" {
    fn remono_splash(
        hwnd: usize,
        pixels: *const u8,
        status: extern "C" fn(*mut u8, *mut u32) -> i32,
    ) -> i32;
}

extern "C" fn status(dst: *mut u8, width: *mut u32) -> i32 {
    if !active() {
        return -1;
    }
    if crate::panels::open() {
        return 2;
    }
    let (play, text) = status_text();
    thread_local! {
        static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    }
    if LAST.with(|last| *last.borrow() == text) {
        return i32::from(play);
    }
    let base_text = if play { "READY TO PLAY" } else { text.as_str() };
    let Some(mut pic) = remono_ui::render_boot_strip(base_text, play, 2.0) else {
        return -1;
    };
    if text.ends_with(['ⓧ', 'Ⓐ']) {
        append_button(&mut pic, text.ends_with('ⓧ'));
    } else if play && let Some((_, rest)) = text.split_once('[') {
        append_key(&mut pic, rest.trim_end_matches(']'));
    }
    if pic.width > 1360 || pic.height != 68 {
        return -1;
    }
    // SAFETY: `remono_splash` allocates a 1360*68*4 byte RGBA buffer and writable width pointer.
    unsafe {
        std::ptr::copy_nonoverlapping(pic.pixels.as_ptr().cast(), dst, pic.pixels.len() * 4);
        *width = pic.width;
    }
    LAST.with(|last| *last.borrow_mut() = text);
    i32::from(play)
}

fn append_key(pic: &mut FloatingPicture, label: &str) {
    let Some(cap) = remono_ui::render_boot_strip(label, false, 2.0) else {
        return;
    };
    let mut pixels = Vec::with_capacity(((pic.width + cap.width) * pic.height) as usize);
    for (y, row) in pic.pixels.chunks_exact(pic.width as usize).enumerate() {
        pixels.extend_from_slice(row);
        for x in 0..cap.width as usize {
            let dx = (14.0 - x.min(cap.width as usize - 1 - x) as f32).max(0.0);
            let dy = (14.0 - y.min(67 - y) as f32).max(0.0);
            let coverage = (9.0 - dx.hypot(dy)).clamp(0.0, 1.0);
            let ink = cap.pixels[y * cap.width as usize + x][0];
            let color = ((250.0 - 0.91 * f32::from(ink)) * coverage) as u8;
            pixels.push([color, color, color, (255.0 * coverage) as u8]);
        }
    }
    pic.width += cap.width;
    pic.pixels = pixels;
}

fn append_button(pic: &mut FloatingPicture, cross: bool) {
    let mut pixels = Vec::with_capacity(((pic.width + 68) * pic.height) as usize);
    for (y, row) in pic.pixels.chunks_exact(pic.width as usize).enumerate() {
        pixels.extend_from_slice(row);
        for x in 0..68 {
            let u = (x as f32 - 29.5).abs();
            let v = y as f32 - 33.5;
            let coverage = (28.5 - u.hypot(v)).clamp(0.0, 1.0);
            let distance = if cross {
                let a = ((u - v.abs()).abs() * 0.70710677) - 3.0;
                a.max((u + v.abs() - 26.0) * 0.70710677)
            } else {
                let leg = ((u - (v + 16.0) * 0.4).abs() - 3.0).max(v.abs() - 16.0);
                leg.min((v - 5.0).abs().max(u - 6.0) - 2.5)
            };
            let ink = (0.5 - distance).clamp(0.0, 1.0);
            let base = if cross { [250.0, 250.0, 250.0] } else { [123.0, 224.0, 90.0] };
            let [r, g, b] = base.map(|c| ((c + (18.0 - c) * ink) * coverage) as u8);
            pixels.push([r, g, b, (255.0 * coverage) as u8]);
        }
    }
    pic.width += 68;
    pic.pixels = pixels;
}

/// Launches the non-activating D3D11 `sunset.rgb` boot splash thread attached to `hwnd`.
pub(crate) fn launch(hwnd: usize) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if hwnd == 0 || !active() {
        return;
    }
    ONCE.call_once(|| {
        if std::env::var("LARP_LOADING_ART").as_deref() == Ok("0") {
            return;
        }
        let _ = std::thread::Builder::new().name("boot-display".into()).spawn(move || {
            let Some(data) = PRELOADED_ART.get_or_init(load_art_bytes).as_ref() else {
                return;
            };
            if data.len() != ART_BYTES || !active() {
                return;
            }
            VISIBLE.store(true, Release);
            let start = Instant::now();
            // SAFETY: `data` holds the full 1920x1080 + 256x256 RGBA buffer for the entire call.
            let frames = unsafe { remono_splash(hwnd, data.as_ptr(), status) };
            VISIBLE.store(false, Release);
            tracing::info!(frames, seconds = start.elapsed().as_secs_f32(), "boot: display finished");
        });
    });
}

fn hold_elapsed(confirmed_at: Option<Instant>, now: Instant, hold: Duration) -> bool {
    confirmed_at.is_some_and(|at| now.saturating_duration_since(at) >= hold)
}

pub(crate) fn visible() -> bool {
    VISIBLE.load(Acquire)
}

pub(crate) fn active() -> bool {
    if DONE.load(Acquire) {
        return false;
    }
    if hold_elapsed(CONFIRMED_AT.get().copied(), Instant::now(), HOLD_AFTER_CONFIRM) {
        finish_now();
        return false;
    }
    true
}

/// Updates boot curtain shader progress while initial pipelines are being warmed.
pub(crate) fn progress(made: u64, total: u64, cached: bool) {
    if DONE.load(Acquire) {
        return;
    }
    CACHED.store(cached, Relaxed);
    if total == 0 {
        return;
    }
    MADE.store(made.min(total), Relaxed);
    TOTAL.store(total, Relaxed);
    let pct = (100 * made / total).min(99);
    PERCENT.fetch_max(pct, Relaxed);
}

/// Called from `render/screen.rs` on presented frames to transition cleanly from
/// the `sunset.rgb` boot curtain into the title menu or live gameplay.
pub(crate) fn note_present(frame: u64, world_drawn: bool) {
    if DONE.load(Acquire) {
        return;
    }
    if world_drawn {
        finish_now();
        return;
    }
    // Once the title has rendered its native start menu frames and startup shaders
    // have settled, arm `READY TO PLAY` so the player can confirm cleanly (or
    // auto-finish if skip_start / scene takes us straight into gameplay).
    if frame >= 30 && crate::render::pipelines_waiting() == 0 {
        let pads = remono_input::pads_now();
        if pads.buttons != 0 {
            DEVICE.store(1, Relaxed);
            if pads.buttons & remono_input::pad::A != 0 {
                finish();
                return;
            }
        }
        ARMED.store(true, Release);
    }
}

/// Returns true when `vk` is a valid keyboard confirm key for the `sunset.rgb` boot curtain
/// (the bound Xbox `A` key — `SHIFT` by default — plus `Enter`, `Space`, or `Esc`).
pub(crate) fn is_confirm_vk(vk: usize) -> bool {
    let (bound, _) = remono_input::mnk::start_key();
    if matches!(vk, 0x0D | 0x20 | 0x1B) {
        return true;
    }
    if matches!(bound, 0x10 | 0xA0 | 0xA1) && matches!(vk, 0x10 | 0xA0 | 0xA1) {
        return true;
    }
    vk == usize::from(bound)
}

/// Player confirmed Start via keyboard while the boot curtain is armed.
pub(crate) fn confirm_key() {
    if ARMED.load(Acquire) && active() {
        DEVICE.store(0, Relaxed);
        finish();
    }
}

pub(crate) fn finish() {
    ARMED.store(false, Release);
    if VISIBLE.load(Acquire) {
        let _ = CONFIRMED_AT.set(Instant::now());
        return;
    }
    finish_now();
}

pub(crate) fn finish_now() {
    DONE.store(true, Release);
    ARMED.store(false, Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_confirm_hold_keeps_curtain_for_1200ms() {
        let t0 = Instant::now();
        assert!(!hold_elapsed(None, t0, HOLD_AFTER_CONFIRM));
        assert!(!hold_elapsed(Some(t0), t0 + Duration::from_millis(1199), HOLD_AFTER_CONFIRM));
        assert!(hold_elapsed(Some(t0), t0 + Duration::from_millis(1200), HOLD_AFTER_CONFIRM));
    }

    #[test]
    fn boot_shader_progress_fits_in_1360x68_strip() {
        let longest = format_shader_progress(false, 100, 91_607, 91_607);
        assert_eq!(longest, "COMPILING SHADERS   100%  (91,607 / 91,607)");
        let pic = remono_ui::render_boot_strip(&longest, false, 2.0).unwrap();
        assert!(pic.width <= 1360, "strip width {} > 1360", pic.width);
        assert_eq!(pic.height, 68);
    }
}
