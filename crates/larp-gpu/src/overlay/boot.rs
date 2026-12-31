//! Local RGB artwork and a small animated tile, only while waiting for Start.
use super::{Band, Panel, Place, Row, Span, Tone, put};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering::*},
};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};

/// Extra hold after the player confirms Start on the `sunset.rgb` boot curtain
/// so the title's own native Play prompt finishes fading out behind the artwork.
const HOLD_AFTER_CONFIRM: Duration = Duration::from_millis(1200);

static DONE: AtomicBool = AtomicBool::new(false);
static MENU: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);
static TICK: AtomicU64 = AtomicU64::new(u64::MAX);
static PERCENT: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static DEVICE: AtomicU64 = AtomicU64::new(0);
static VISIBLE: AtomicBool = AtomicBool::new(false);
static CACHED: AtomicBool = AtomicBool::new(false);
static CONFIRMED_AT: OnceLock<Instant> = OnceLock::new();
static PRELOADED_ART: OnceLock<Option<Vec<u8>>> = OnceLock::new();

const ART_BYTES: usize = (1920 * 1080 + 256 * 256) * 4;

fn load_art_bytes() -> Option<Vec<u8>> {
    if std::env::var("LARP_LOADING_ART").as_deref() == Ok("0") {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let path = exe.with_file_name("sunset.rgb");
    if !path.metadata().is_ok_and(|m| m.len() == ART_BYTES as u64) {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    (data.len() == ART_BYTES).then_some(data)
}

/// Starts preloading `sunset.rgb` into RAM early during process boot so the splash
/// curtain appears immediately on window creation without waiting on disk I/O.
pub fn preload() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if std::env::var("LARP_LOADING_ART").as_deref() == Ok("0") {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("boot-preload".into())
            .spawn(|| {
                let _ = PRELOADED_ART.get_or_init(load_art_bytes);
            });
    });
}

pub fn input(ps: bool, pad: bool, keyboard: bool, ps_used: bool, pad_used: bool) {
    if !active() {
        return;
    }
    let old = DEVICE.load(Relaxed);
    let connected = (ps as u64) * 4 + (pad as u64) * 8;
    let choice = if keyboard {
        0
    } else if ps_used {
        2
    } else if pad_used {
        1
    } else if old & 12 == connected {
        old & 3
    } else if ps && old & 4 == 0 {
        2
    } else if pad {
        1
    } else if ps {
        2
    } else {
        0
    };
    DEVICE.store(connected | choice, Relaxed);
}

static KEY: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn keyboard(label: String) {
    *KEY.lock().unwrap_or_else(|e| e.into_inner()) = label;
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
    let phase = if cached {
        "LOADING SHADERS"
    } else {
        "COMPILING SHADERS"
    };
    if total > 0 {
        format!(
            "{phase}   {pct}%  ({} / {})",
            fmt_commas(made.min(total)),
            fmt_commas(total)
        )
    } else {
        format!("{phase}   {pct}%")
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
            _ => return (true, format!("READY TO PLAY   [{}]", KEY.lock().unwrap_or_else(|e| e.into_inner()))),
        };
        return (true, format!("READY TO PLAY   {key}"));
    }
    let text = if crate::pipeline::startup_ready() {
        if ready() {
            "RELEASE TO CONTINUE".into()
        } else {
            "LOADING".into()
        }
    } else {
        format_shader_progress(
            CACHED.load(Relaxed),
            PERCENT.load(Relaxed),
            MADE.load(Relaxed),
            TOTAL.load(Relaxed),
        )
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
    if super::SLOTS[Place::Middle as usize].shown.load(Acquire) {
        return 2;
    }
    let (play, text) = status_text();
    thread_local! {static LAST:std::cell::RefCell<String>=const {std::cell::RefCell::new(String::new())};}
    if LAST.with(|last| *last.borrow() == text) {
        return play as i32;
    }
    let spans = vec![Span {
        column: 0,
        text: if play { "READY TO PLAY".into() } else { text.clone() },
        tone: if play { Tone::Heading } else { Tone::Value },
    }];
    let panel = Panel {
        columns: 54,
        floating: true,
        rows: vec![Row {
            band: Band::Plain,
            spans,
        }],
    };
    let Some(mut pic) = super::mini_strip(&panel, 2.) else {
        return -1;
    };
    if text.ends_with(['ⓧ', 'Ⓐ']) {
        append_button(&mut pic, text.ends_with('ⓧ'));
    } else if play {
        let label = text.split_once('[').unwrap().1.trim_end_matches(']');
        append_key(&mut pic, label);
    }
    if pic.width > 1360 || pic.height != 68 {
        return -1;
    }
    // SAFETY: the sole caller provides 1360*68 RGBA texels and a writable width.
    unsafe {
        std::ptr::copy_nonoverlapping(pic.pixels.as_ptr().cast(), dst, pic.pixels.len() * 4);
        *width = pic.width;
    }
    LAST.with(|last| *last.borrow_mut() = text);
    play as i32
}

fn append_key(pic: &mut super::FloatingPicture, label: &str) {
    let mut panel = super::start_panel();
    let span = &mut panel.rows[0].spans[0];
    span.text = label.to_owned();
    span.tone = Tone::Value;
    let Some(cap) = super::mini_strip(&panel, 2.) else { return; };
    let mut pixels = Vec::with_capacity(((pic.width + cap.width) * pic.height) as usize);
    for (y, row) in pic.pixels.chunks_exact(pic.width as usize).enumerate() {
        pixels.extend_from_slice(row);
        for x in 0..cap.width as usize {
            let dx = (14. - x.min(cap.width as usize - 1 - x) as f32).max(0.);
            let dy = (14. - y.min(67 - y) as f32).max(0.);
            let coverage = (9. - dx.hypot(dy)).clamp(0., 1.);
            let ink = cap.pixels[y * cap.width as usize + x][0];
            let color = ((250. - 0.91 * f32::from(ink)) * coverage) as u8;
            pixels.push([color,color,color,(255. * coverage) as u8]);
        }
    }
    pic.width += cap.width;
    pic.pixels = pixels;
}

// Rasterize at label resolution only when the device changes. No dependency
// on the installed font's circled letters or on the game's UI textures.
fn append_button(pic: &mut super::FloatingPicture, cross: bool) {
    let mut pixels = Vec::with_capacity(((pic.width + 68) * pic.height) as usize);
    for (y, row) in pic.pixels.chunks_exact(pic.width as usize).enumerate() {
        pixels.extend_from_slice(row);
        for x in 0..68 {
            let u = (x as f32 - 29.5).abs();
            let v = y as f32 - 33.5;
            let coverage = (28.5 - u.hypot(v)).clamp(0., 1.);
            let distance = if cross {
                let a = ((u - v.abs()).abs() * 0.70710677) - 3.;
                a.max((u + v.abs() - 26.) * 0.70710677)
            } else {
                let leg = ((u - (v + 16.) * 0.4).abs() - 3.).max(v.abs() - 16.);
                leg.min((v - 5.).abs().max(u - 6.) - 2.5)
            };
            let ink = (0.5 - distance).clamp(0., 1.);
            let base = if cross { [250., 250., 250.] } else { [123., 224., 90.] };
            let [r,g,b] = base.map(|c| ((c + (18. - c) * ink) * coverage) as u8);
            pixels.push([r,g,b,(255. * coverage) as u8]);
        }
    }
    pic.width += 68;
    pic.pixels = pixels;
}

#[test]
fn boot_button_preview() {
    let Some(dir) = std::env::var_os("REMONO_HUD_PREVIEW") else { return; };
    for (name, cross) in [("ps", true), ("xbox", false), ("keyboard",false)] {
        let mut pic = super::mini_strip(&super::start_panel(), 2.).unwrap();
        if name == "keyboard" { append_key(&mut pic,"SHIFT"); } else { append_button(&mut pic, cross); }
        let mut image = format!("P6\n{} {}\n255\n", pic.width, pic.height).into_bytes();
        for pixel in pic.pixels { image.extend_from_slice(&pixel[..3]); }
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), image).unwrap();
    }
}

pub(crate) fn launch(hwnd: usize) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if hwnd == 0 || !active() {
        return;
    }
    ONCE.call_once(|| {
        if std::env::var("LARP_LOADING_ART").as_deref() == Ok("0") {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("boot-display".into())
            .spawn(move || {
                let Some(data) = PRELOADED_ART.get_or_init(load_art_bytes).as_ref() else {
                    return;
                };
                if data.len() != ART_BYTES || !active() {
                    return;
                }
                VISIBLE.store(true, Release);
                let start = Instant::now();
                // SAFETY: data contains both tightly packed RGBA images until return.
                let frames = unsafe { remono_splash(hwnd, data.as_ptr(), status) };
                VISIBLE.store(false, Release);
                crate::host::splash_finished();
                tracing::info!(
                    frames,
                    seconds = start.elapsed().as_secs_f32(),
                    "boot: display finished"
                );
            });
    });
}

fn hold_elapsed(confirmed_at: Option<Instant>, now: Instant, hold: Duration) -> bool {
    confirmed_at.is_some_and(|at| now.saturating_duration_since(at) >= hold)
}

fn monotonic_percent(prev: u64, made: u64, total: u64, drained: bool) -> u64 {
    if total == 0 {
        return prev;
    }
    let raw = (100 * made / total).min(100);
    if drained && made >= total {
        100
    } else if prev >= 100 {
        // A new compilation batch arrived after an earlier batch drained:
        // show the real progress of the expanded queue instead of sticking at 100%.
        raw.min(99)
    } else {
        prev.max(raw).min(99)
    }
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
pub fn ready() -> bool {
    MENU.load(Acquire)
}
pub(super) fn armed(on: bool) {
    ARMED.store(on, Release);
}
pub fn finish() {
    ARMED.store(false, Release);
    super::take_away(Place::Start);
    if VISIBLE.load(Acquire) {
        let _ = CONFIRMED_AT.set(Instant::now());
        return;
    }
    finish_now();
}
fn finish_now() {
    DONE.store(true, Release);
    ARMED.store(false, Release);
    super::take_away(Place::Start);
    super::copy::release_boot();
}

/// Auto-dismisses the `sunset.rgb` boot curtain once the 3D world is actively
/// rendering (`> 500` draws/frame for 3 consecutive frames), preventing the
/// splash from ever staying stuck on top of VIrage or skip-intro launches.
pub(crate) fn note_world_draws(draws: u64) {
    if DONE.load(Acquire) {
        return;
    }
    static STREAK: AtomicU64 = AtomicU64::new(0);
    if draws > 500 {
        if STREAK.fetch_add(1, Relaxed) + 1 >= 3 {
            tracing::info!(draws, "boot: 3D world active; auto-dismissing boot curtain");
            MENU.store(true, Release);
            finish_now();
        }
    } else {
        STREAK.store(0, Relaxed);
    }
}
pub(crate) fn progress(made: u64, total: u64, drained: bool) {
    let [fresh, loaded, _, _] = crate::pipeline::host_counts();
    CACHED.store(loaded > fresh, Relaxed);
    if total == 0 {
        return;
    }
    MADE.store(made.min(total), Relaxed);
    TOTAL.store(total, Relaxed);
    let next = monotonic_percent(PERCENT.load(Relaxed), made, total, drained);
    PERCENT.store(next, Relaxed);
}
pub(super) fn tick() {
    if VISIBLE.load(Acquire) {
        return;
    }
    static START: OnceLock<Instant> = OnceLock::new();
    let step = START.get_or_init(Instant::now).elapsed().as_millis() as u64 / 90;
    if TICK.swap(step, Relaxed) == step || ARMED.load(Acquire) || !active() {
        return;
    }
    let (_, text) = status_text();
    let spans = vec![Span {
        column: (step % 16) as u16,
        text,
        tone: Tone::Value,
    }];
    put(
        Place::Start,
        Panel {
            floating: true,
            columns: 54,
            rows: vec![Row {
                band: Band::Title,
                spans,
            }],
        },
    );
}

// Sample a patch under the native prompt, before any layer panels are drawn.
// A missing/unsupported probe must never lock the player out of the game.
pub(crate) fn probe_due() -> bool {
    if !active() || ready() || !crate::pipeline::startup_ready() {
        return false;
    }
    static START: OnceLock<Instant> = OnceLock::new();
    static STEP: AtomicU64 = AtomicU64::new(u64::MAX);
    let ms = START.get_or_init(Instant::now).elapsed().as_millis() as u64;
    if ms > 15000 {
        tracing::warn!("boot: no prompt match, returning to native menu");
        finish_now();
        MENU.store(true, Release);
        return false;
    }
    STEP.swap(ms / 200, Relaxed) != ms / 200
}

pub(crate) fn observed(found: bool) {
    static PREVIOUS: AtomicBool = AtomicBool::new(false);
    if PREVIOUS.swap(found, Relaxed) && found {
        MENU.store(true, Release);
        tracing::info!("boot: native prompt detected");
    }
}

pub(crate) struct Patch(ID3D12Resource, super::Texel, usize, usize, usize);

pub(crate) fn sample(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
) -> Option<Patch> {
    let texel = super::copy::texel(format)?;
    let w = width / 3;
    let h = height / 12;
    if w == 0 || h == 0 {
        return None;
    }
    let pitch = (w * texel.bytes() as u32).next_multiple_of(256);
    let buffer = host.read_back_buffer(
        crate::hostmem::Pool::ReadBack,
        u64::from(pitch) * u64::from(h),
    )?;
    let region = D3D12_BOX {
        left: width - w,
        top: height - h,
        front: 0,
        right: width,
        bottom: height,
        back: 1,
    };
    // SAFETY: borrowed COM pointers, source in COPY_SOURCE and destination
    // alive until the synchronous present copy has finished.
    unsafe {
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(back),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&buffer),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: format,
                        Width: w,
                        Height: h,
                        Depth: 1,
                        RowPitch: pitch,
                    },
                },
            },
        };
        list.CopyTextureRegion(&to, 0, 0, 0, &from, Some(&region));
    }
    Some(Patch(buffer, texel, pitch as usize, w as usize, h as usize))
}

fn prompt_pixels(data: &[u8], texel: super::Texel, pitch: usize, w: usize, h: usize) -> bool {
    use super::Texel::*;
    let mut bright = 0;
    let mut dark = 0;
    for row in data.chunks_exact(pitch).take(h) {
        for p in row.chunks_exact(texel.bytes()).take(w) {
            let green = match texel {
                Rgba8 | Bgra8 => p[1] as u16,
                Rgb10a2 => ((u32::from_le_bytes(p.try_into().unwrap()) >> 12) & 255) as u16,
                Rgba16f => u16::from_le_bytes([p[2], p[3]]) >> 7,
            };
            let (lo, hi) = match texel {
                Rgba16f => (100, 114),
                Rgb10a2 => (80, 115),
                _ => (65, 185),
            };
            bright += usize::from(green >= hi);
            dark += usize::from(green < lo);
        }
    }
    bright > w * h / 300 && dark > w * h * 3 / 4
}

pub(crate) fn inspect(Patch(buffer, texel, pitch, w, h): Patch) {
    let mut ptr = std::ptr::null_mut();
    // SAFETY: copy has completed and the mapped allocation is pitch*h bytes.
    unsafe {
        if buffer.Map(0, None, Some(&mut ptr)).is_ok() && !ptr.is_null() {
            let found = prompt_pixels(
                std::slice::from_raw_parts(ptr.cast::<u8>(), pitch * h),
                texel,
                pitch,
                w,
                h,
            );
            buffer.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            observed(found);
        }
    }
}

#[test]
fn black_and_blank_gray_are_not_prompts() {
    let mut data = vec![0; 256 * 16];
    let test = |pixels: &[u8]| prompt_pixels(pixels, super::Texel::Rgba8, 256, 60, 16);
    assert!(!test(&data));
    data.fill(32);
    assert!(!test(&data));
    data[512..592].fill(255);
    assert!(test(&data));
}

#[test]
fn boot_progress_stays_monotonic_and_caps_until_drained() {
    let mut p = 0;
    p = monotonic_percent(p, 0, 0, false);
    assert_eq!(p, 0);
    p = monotonic_percent(p, 50_000, 100_000, false);
    assert_eq!(p, 50);
    // Late batch arrival must never drop the displayed percentage backwards.
    p = monotonic_percent(p, 50_000, 140_000, false);
    assert_eq!(p, 50);
    // Never falsely report 100% while the startup queue is still active.
    p = monotonic_percent(p, 100_000, 100_000, false);
    assert_eq!(p, 99);
    // Only once drained does it reach 100%.
    p = monotonic_percent(p, 100_000, 100_000, true);
    assert_eq!(p, 100);
    // If a new shader batch arrives after an earlier batch drained, drop back from 100% to actual progress.
    p = monotonic_percent(p, 1_809, 2_696, false);
    assert_eq!(p, 67);
}

#[test]
fn boot_confirm_hold_keeps_curtain_for_1200ms() {
    let t0 = Instant::now();
    assert!(!hold_elapsed(None, t0, HOLD_AFTER_CONFIRM));
    assert!(!hold_elapsed(Some(t0), t0 + Duration::from_millis(900), HOLD_AFTER_CONFIRM));
    assert!(!hold_elapsed(Some(t0), t0 + Duration::from_millis(1199), HOLD_AFTER_CONFIRM));
    assert!(hold_elapsed(Some(t0), t0 + Duration::from_millis(1200), HOLD_AFTER_CONFIRM));
}

#[test]
fn boot_shader_progress_uses_uppercase_and_full_counts() {
    assert_eq!(fmt_commas(0), "0");
    assert_eq!(fmt_commas(999), "999");
    assert_eq!(fmt_commas(41_200), "41,200");
    assert_eq!(fmt_commas(349_598), "349,598");
    assert_eq!(
        format_shader_progress(true, 42, 41_200, 97_364),
        "LOADING SHADERS   42%  (41,200 / 97,364)"
    );
    assert_eq!(
        format_shader_progress(false, 100, 349_598, 349_598),
        "COMPILING SHADERS   100%  (349,598 / 349,598)"
    );
    assert_eq!(format_shader_progress(true, 0, 0, 0), "LOADING SHADERS   0%");
    // Ensure worst-case longest label fits inside the 1360x68 D3D11 boot splash strip.
    let longest = format_shader_progress(false, 100, 349_598, 349_598);
    let panel = Panel {
        columns: 54,
        floating: true,
        rows: vec![Row {
            band: Band::Plain,
            spans: vec![Span {
                column: 0,
                text: longest,
                tone: Tone::Value,
            }],
        }],
    };
    let pic = super::mini_strip(&panel, 2.).expect("worst-case shader progress must fit in boot strip");
    assert!(pic.width <= 1360, "boot strip width {} exceeded 1360", pic.width);
    assert_eq!(pic.height, 68);
}
