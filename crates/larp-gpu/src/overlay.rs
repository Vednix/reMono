//! Panels of text the layer draws over the frame it presents: the settings
//! menu (`larp_hle::settings`) in the middle, the performance panel
//! ([`perf`]) in the top left corner, and the pipelines' progress
//! (`crate::pipeline`) in the middle of the top, each shown and hidden on
//! its own.
//! Drawn on the host side, at the output size, after the title's frame is
//! copied into the swap chain's buffer.
//!
//! A panel is opaque. It is drawn into pixels on the processor once per
//! change of its content, into an upload buffer of its own, and each
//! present while it shows copies that buffer into the back buffer
//! (`CopyTextureRegion`), on either path a picture reaches the swap chain
//! by (`Host::present`, and frame generation's own presents). With none
//! shown, the present reads one flag and nothing else is done; nothing runs
//! on the recording threads. The performance panel is rasterized and
//! uploaded by its own worker, so a present only records the copy.

mod canvas;
pub mod boot;
mod font;
mod limiter;
pub mod menu_ui;
pub mod perf;
pub mod perf_ui;
pub(crate) mod sensors;

use std::sync::{Condvar, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The colour of a span of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Heading,
    Text,
    Dim,
    /// A value as it stands.
    Value,
    /// A value fixed elsewhere (by the environment).
    Fixed,
    /// "Takes effect at once".
    Now,
    /// "Takes effect at the next start".
    Later,
    /// A colour of its own (the performance panel's memory pools).
    Rgb([u8; 3]),
}

/// What a row is, which sets its height and its background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Band {
    Plain,
    /// The panel's title row.
    Title,
    /// The row the cursor is on.
    Selected,
    Slider { selected: bool, start: u16, end: u16, mark: u16 },
    /// A thin row with a line across.
    Rule,
    /// A bar graph across the row, oldest bar first, the newest against
    /// the right margin: each bar's height (255 the row's) and colour.
    /// Its spans are not drawn.
    Bars(Vec<(u8, Tone)>),
    /// A row of two lines' height whose first span is drawn at twice the
    /// size (each of its characters takes two columns); the other spans
    /// stand on its baseline.
    Head,
    /// A thin bar across the row, `thick` pixels high before scaling, a
    /// pixel below the row's top: a dim track, the parts laid on it from
    /// the left (each's length in 65,535ths of the track, and its colour),
    /// and a light mark across the row's height at `mark` (the same
    /// scale). The row is three pixels higher than the bar. Its spans are
    /// not drawn.
    Meter { parts: Vec<(u16, [u8; 3])>, mark: Option<u16>, thick: u8 },
}

/// Text at a column of the panel's grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub column: u16,
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub band: Band,
    pub spans: Vec<Span>,
}

/// A panel: rows of spans on a grid `columns` characters wide (what is
/// past the edge is cut). When `floating` is true, the panel renders with a
/// transparent background and crisp drop-shadowed text alpha-blended directly
/// over the game frame (used for the Mini LARP in-game HUD).
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub columns: u16,
    pub rows: Vec<Row>,
    pub floating: bool,
}

/// A place a panel is drawn at, each with a panel of its own: the middle
/// of the output (the menu's, [`show`]), its top left corner
/// ([`show_in_corner`]) and the middle of its top ([`show_at_top`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Middle = 0,
    Corner = 1,
    Top = 2,
    Start = 3,
}

const PLACES: [Place; 4] = [Place::Start, Place::Top, Place::Corner, Place::Middle];

/// Content stored in an overlay slot: classic grid `Panel`, Neon Sunset Glass
/// F10 `MenuView`, F9 `PerfView`, top-center `PipelineToast`, or hotkey `NoticeToast`.
#[derive(Clone)]
pub(crate) enum OverlayItem {
    Classic(Panel),
    Menu(menu_ui::MenuView),
    Perf(perf_ui::PerfView),
    Toast(perf_ui::PipelineToast),
    Notice(perf_ui::NoticeToast),
}

/// A place's panel: whether it shows, and the panel with its number (one
/// more at each show, over all places).
struct Slot {
    shown: AtomicBool,
    panel: Mutex<Option<(u64, OverlayItem)>>,
}

static SLOTS: [Slot; PLACES.len()] = [const { Slot { shown: AtomicBool::new(false), panel: Mutex::new(None) } }; PLACES.len()];
/// Whether any panel shows: the one thing the present reads while none does.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// Held while a place's flag and [`SHOWN`] change together, so that one
/// place hiding does not clear [`SHOWN`] while the other is being shown.
static CHANGING: Mutex<()> = Mutex::new(());
static NUMBER: AtomicU64 = AtomicU64::new(0);

fn put_item(place: Place, item: OverlayItem) {
    let slot = &SLOTS[place as usize];
    let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
    *slot.panel.lock().unwrap_or_else(|e| e.into_inner()) = Some((number, item));
    mark_shown(place);
}

fn put(place: Place, panel: Panel) {
    put_item(place, OverlayItem::Classic(panel));
}

fn mark_shown(place: Place) {
    let slot = &SLOTS[place as usize];
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    slot.shown.store(true, Ordering::Release);
    SHOWN.store(true, Ordering::Release);
}

fn take_away(place: Place) {
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    SLOTS[place as usize].shown.store(false, Ordering::Release);
    SHOWN.store(SLOTS.iter().any(|s| s.shown.load(Ordering::Acquire)), Ordering::Release);
}

/// Shows `panel` in the middle from the next present on, in place of the
/// one shown there.
pub fn show(panel: Panel) {
    put(Place::Middle, panel);
}

/// Shows the modern Neon Sunset Glass F10 settings menu in the middle of the screen.
pub fn show_menu(view: menu_ui::MenuView) {
    put_item(Place::Middle, OverlayItem::Menu(view));
}

/// Shows no panel in the middle from the next present on.
pub fn hide() {
    menu_ui::clear_hit_map();
    take_away(Place::Middle);
}

/// Shows `panel` in the top left corner from the next present on, in place
/// of the one shown there.
pub(crate) fn show_in_corner(panel: Panel) {
    put(Place::Corner, panel);
}

/// Shows a modern Neon Sunset Glass F9 card in the corner.
pub(crate) fn show_perf_in_corner(view: perf_ui::PerfView) {
    put_item(Place::Corner, OverlayItem::Perf(view));
}

/// Shows no panel in the corner from the next present on.
pub(crate) fn hide_corner() {
    take_away(Place::Corner);
}

static PANEL_PERCENT: AtomicU32 = AtomicU32::new(100);

pub fn ask_panel_scale(percent: u32) {
    PANEL_PERCENT.store(percent.clamp(75, 200), Ordering::Relaxed);
}

pub fn panel_scale() -> u32 {
    PANEL_PERCENT.load(Ordering::Relaxed)
}

pub fn menu_slider_column(output: (u32, u32), cursor: [f32; 2], dragging: bool) -> Option<f32> {
    let slot = &SLOTS[Place::Middle as usize];
    if !slot.shown.load(Ordering::Acquire) {
        return None;
    }
    let guard = slot.panel.lock().unwrap_or_else(|e| e.into_inner());
    match &guard.as_ref()?.1 {
        OverlayItem::Classic(panel) => slider_column(panel, output, cursor, dragging),
        _ => None,
    }
}

fn slider_column(panel: &Panel, (width, height): (u32, u32), [x, y]: [f32; 2], dragging: bool) -> Option<f32> {
    let s = scale(panel, width, height);
    if s == 0 { return None; }
    let look = Look::menu(s);
    let (w, h) = size(panel, &look);
    let local = |v: f32, output: u32, extent: u32| (v * output as f32 - (output.saturating_sub(extent * s) / 2) as f32) / s as f32;
    let y = local(y, height, h);
    let mut at = top(panel, &look);
    for row in &panel.rows {
        let bottom = at + row_height(&row.band, &look);
        if matches!(row.band, Band::Slider { .. }) && (dragging || (at as f32..bottom as f32).contains(&y)) {
            return Some((local(x, width, w) - look.margin as f32) / CELL_W as f32);
        }
        at = bottom;
    }
    None
}

/// Whether the `"Compiling Pipelines"` progress pill currently owns `Place::Top`.
/// Hotkey toasts never overwrite or clear `Place::Top` while this is active.
static PIPELINE_TOAST_ACTIVE: AtomicBool = AtomicBool::new(false);

const HOTKEY_TOAST_DURATION: Duration = Duration::from_millis(3500);
const HOTKEY_TOAST_TICK: Duration = Duration::from_millis(75);

#[derive(Clone)]
struct ActiveNotice {
    keycap: String,
    label: String,
    status: String,
    active_tone: bool,
    expires: Instant,
    duration: Duration,
}

impl ActiveNotice {
    fn to_toast(&self, now: Instant) -> Option<perf_ui::NoticeToast> {
        let left = self.expires.checked_duration_since(now)?;
        let total = self.duration.as_secs_f32().max(0.001);
        Some(perf_ui::NoticeToast {
            keycap: self.keycap.clone(),
            label: self.label.clone(),
            status: self.status.clone(),
            active_tone: self.active_tone,
            fraction: (left.as_secs_f32() / total).clamp(0.0, 1.0),
        })
    }
}

static HOTKEY_NOTICE: (Mutex<Option<ActiveNotice>>, Condvar) = (Mutex::new(None), Condvar::new());

fn ensure_hotkey_toast_thread() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("remono-hotkey-toast".into())
            .spawn(|| {
                let (lock, cv) = &HOTKEY_NOTICE;
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    let Some(active) = guard.clone() else {
                        guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                        continue;
                    };
                    let now = Instant::now();
                    if let Some(toast) = active.to_toast(now) {
                        drop(guard);
                        if !PIPELINE_TOAST_ACTIVE.load(Ordering::Acquire) {
                            put_item(Place::Top, OverlayItem::Notice(toast));
                        }
                        guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        let wait = active
                            .expires
                            .saturating_duration_since(Instant::now())
                            .min(HOTKEY_TOAST_TICK);
                        if !wait.is_zero() {
                            guard = cv
                                .wait_timeout(guard, wait)
                                .unwrap_or_else(|e| e.into_inner())
                                .0;
                        }
                    } else {
                        *guard = None;
                        drop(guard);
                        if !PIPELINE_TOAST_ACTIVE.load(Ordering::Acquire) {
                            take_away(Place::Top);
                        }
                        guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    }
                }
            });
    });
}

/// Shows a persistent (~3.5 s) Neon Sunset Glass hotkey notification pill at
/// top center, matching the `"Compiling Pipelines"` card style with a smooth
/// countdown bar. Coexists cleanly with pipeline compilation progress.
pub fn show_hotkey_toast(keycap: &str, label: &str, status: &str, active_tone: bool) {
    ensure_hotkey_toast_thread();
    let now = Instant::now();
    let active = ActiveNotice {
        keycap: keycap.to_owned(),
        label: label.to_owned(),
        status: status.to_owned(),
        active_tone,
        expires: now + HOTKEY_TOAST_DURATION,
        duration: HOTKEY_TOAST_DURATION,
    };
    let immediate = active.to_toast(now);
    {
        let (lock, cv) = &HOTKEY_NOTICE;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(active);
        cv.notify_one();
    }
    if !PIPELINE_TOAST_ACTIVE.load(Ordering::Acquire)
        && let Some(toast) = immediate
    {
        put_item(Place::Top, OverlayItem::Notice(toast));
    }
}

/// Localized `Alt + Enter` display-mode notification toast.
pub(crate) fn notify_display_mode(borderless: bool) {
    let pt = limiter::portuguese();
    let (label, status) = match (pt, borderless) {
        (true, true) => ("Modo de Tela · Alt+Enter alterna", "TELA CHEIA"),
        (true, false) => ("Modo de Tela · Alt+Enter alterna", "JANELA"),
        (false, true) => ("Display Mode · Alt+Enter toggles", "FULLSCREEN"),
        (false, false) => ("Display Mode · Alt+Enter toggles", "WINDOWED"),
    };
    show_hotkey_toast("ALT+ENTER", label, status, borderless);
}

/// Shows a modern Neon Sunset Glass progress pill at top center.
pub(crate) fn show_toast_at_top(toast: perf_ui::PipelineToast) {
    PIPELINE_TOAST_ACTIVE.store(true, Ordering::Release);
    put_item(Place::Top, OverlayItem::Toast(toast));
}

/// Shows no pipeline toast at the top from the next present on (restoring any
/// unexpired hotkey notification pill).
pub(crate) fn hide_top() {
    PIPELINE_TOAST_ACTIVE.store(false, Ordering::Release);
    let restored = HOTKEY_NOTICE
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|n| n.to_toast(Instant::now()));
    if let Some(toast) = restored {
        put_item(Place::Top, OverlayItem::Notice(toast));
    } else {
        take_away(Place::Top);
    }
}

fn start_panel() -> Panel {
    let spans = vec![Span { column: 0, text: "READY TO PLAY".into(), tone: Tone::Heading }];
    Panel { columns: 13, rows: vec![Row { band: Band::Plain, spans }], floating: true }
}

/// Called only on changes to the startup input gate. Independent of F9 and progress.
pub fn start_prompt(visible: bool) {
    if !boot::active() { return; }
    boot::armed(visible);
    if visible {
        put(Place::Start, start_panel());
    } else {
        take_away(Place::Start);
    }
}

#[cfg(test)]
#[test]
fn start_strip_fits_output() {
    for height in [720, 1080, 1440, 2160] {
        let strip = mini_strip(&start_panel(), height as f32 / 941.0).unwrap();
        assert!(strip.width < height && strip.height < height / 10);
        if height == 1440 && let Ok(dir) = std::env::var("REMONO_HUD_PREVIEW") {
            let mut image = format!("P6\n{} {}\n255\n", strip.width, strip.height).into_bytes();
            for p in strip.pixels {
                for (ch, bg) in p[..3].iter().zip([62u16, 92, 110]) {
                    image.push(ch.saturating_add((bg * u16::from(255 - p[3]) / 255) as u8));
                }
            }
            std::fs::write(std::path::Path::new(&dir).join("ready.ppm"), image).unwrap();
        }
    }
}

/// Whether a panel is to be drawn.
pub(crate) fn shown() -> bool {
    boot::active() || SHOWN.load(Ordering::Acquire)
}

/// A cell of the grid before scaling: the smoothed glyph (10 x 18) and a
/// pixel of space on either side and below it.
const CELL_W: u32 = 12;
const GLYPH_H: u32 = 18;
/// Rows' heights before scaling, and the panel's margin.
const ROW_H: u32 = 26;
const TITLE_H: u32 = 34;
const RULE_H: u32 = 12;
const MARGIN: u32 = 20;

/// How a panel is drawn: the scale of its pixels, and its spacing before
/// scaling.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    /// Pixels of the picture for one before scaling; need not be whole.
    scale: f32,
    /// Around the rows, and between the panel's sides and its text.
    margin: u32,
    /// A plain row's height.
    row: u32,
    /// A line around the panel.
    border: bool,
}

impl Look {
    /// The settings menu's, at a whole scale.
    fn menu(scale: u32) -> Look {
        Look { scale: scale as f32, margin: MARGIN, row: ROW_H, border: true }
    }

    /// The corner and top banner panels: closer set, with a crisp launcher card border.
    fn corner(scale: f32) -> Look {
        Look { scale, margin: 12, row: 22, border: true }
    }

    /// Floating borderless HUD look (Mini LARP): tight margin, no card frame.
    fn floating(scale: f32) -> Look {
        Look { scale, margin: 4, row: 22, border: false }
    }

    /// A length before scaling, in the picture's pixels.
    fn px(&self, v: u32) -> u32 {
        (v as f32 * self.scale).round() as u32
    }
}

/// Theme palette for all in-game overlays (F9 performance HUD, F10 settings
/// menu, and pipeline compilation banner). Defaults to **LARP** (classic dark
/// slate & sky-blue) and is overridable via `LARP_OVERLAY_THEME`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OverlayPalette {
    bg: [u8; 3],
    bg_elevated: [u8; 3],
    surface: [u8; 3],
    surface_hover: [u8; 3],
    border: [u8; 3],
    border_strong: [u8; 3],
    fg: [u8; 3],
    fg_muted: [u8; 3],
    fg_subtle: [u8; 3],
    accent: [u8; 3],
    ok: [u8; 3],
    warn: [u8; 3],
    danger: [u8; 3],
}

fn blend(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round().clamp(0.0, 255.0) as u8)
}

fn parse_hex_rgb(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().strip_prefix('#').unwrap_or(value.trim());
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

impl OverlayPalette {
    /// Classic LARP dark-slate & sky-blue palette (default for reMono F9/F10).
    const LARP: Self = Self {
        bg: [0x0c, 0x0e, 0x13],
        bg_elevated: [0x12, 0x16, 0x1e],
        surface: [0x17, 0x1c, 0x26],
        surface_hover: [0x22, 0x29, 0x36],
        border: [0x28, 0x32, 0x42],
        border_strong: [0x3c, 0x4a, 0x60],
        fg: [0xf2, 0xf5, 0xf8],
        fg_muted: [0x8d, 0x99, 0xaa],
        fg_subtle: [0x60, 0x6c, 0x7d],
        accent: [0x6a, 0xb0, 0xf8],
        ok: [0x4a, 0xde, 0x80],
        warn: [0xf5, 0xb0, 0x41],
        danger: [0xf8, 0x71, 0x71],
    };

    const EMBER: Self = Self {
        bg: [0x0c, 0x0b, 0x0a],
        bg_elevated: [0x14, 0x12, 0x10],
        surface: [0x1c, 0x19, 0x17],
        surface_hover: [0x26, 0x22, 0x1f],
        border: [0x2a, 0x25, 0x22],
        border_strong: [0x43, 0x3b, 0x35],
        fg: [0xf5, 0xf2, 0xee],
        fg_muted: [0xa8, 0x9f, 0x96],
        fg_subtle: [0x73, 0x6a, 0x62],
        accent: [0xf9, 0x73, 0x16],
        ok: [0x4a, 0xde, 0x80],
        warn: [0xfb, 0xbf, 0x24],
        danger: [0xf8, 0x71, 0x71],
    };

    const OBSIDIAN: Self = Self {
        bg: [0x0c, 0x0c, 0x0c],
        bg_elevated: [0x12, 0x12, 0x12],
        surface: [0x18, 0x18, 0x18],
        surface_hover: [0x22, 0x22, 0x22],
        border: [0x26, 0x26, 0x26],
        border_strong: [0x3e, 0x3e, 0x3e],
        fg: [0xf2, 0xf2, 0xf2],
        fg_muted: [0xa3, 0xa3, 0xa3],
        fg_subtle: [0x6e, 0x6e, 0x6e],
        accent: [0xf5, 0xf5, 0xf5],
        ok: [0x7f, 0xa6, 0x8a],
        warn: [0xbf, 0xa0, 0x6c],
        danger: [0xbf, 0x75, 0x75],
    };

    const PAPER: Self = Self {
        bg: [0xf7, 0xf6, 0xf3],
        bg_elevated: [0xfd, 0xfd, 0xfc],
        surface: [0xef, 0xed, 0xe8],
        surface_hover: [0xe5, 0xe2, 0xdb],
        border: [0xde, 0xdb, 0xd4],
        border_strong: [0xb5, 0xb0, 0xa6],
        fg: [0x14, 0x14, 0x13],
        fg_muted: [0x52, 0x50, 0x4c],
        fg_subtle: [0x82, 0x7f, 0x78],
        accent: [0x14, 0x14, 0x13],
        ok: [0x3f, 0x6b, 0x4b],
        warn: [0x8f, 0x6c, 0x2e],
        danger: [0x94, 0x3d, 0x3d],
    };

    const ZINC: Self = Self {
        bg: [0x18, 0x18, 0x1b],
        bg_elevated: [0x1f, 0x1f, 0x23],
        surface: [0x27, 0x27, 0x2c],
        surface_hover: [0x31, 0x31, 0x38],
        border: [0x32, 0x32, 0x3a],
        border_strong: [0x4d, 0x4d, 0x59],
        fg: [0xf4, 0xf4, 0xf6],
        fg_muted: [0xa1, 0xa1, 0xaa],
        fg_subtle: [0x71, 0x71, 0x7a],
        accent: [0xf4, 0xf4, 0xf6],
        ok: [0x7e, 0xa6, 0x8d],
        warn: [0xc2, 0xa4, 0x6e],
        danger: [0xc2, 0x78, 0x7c],
    };

    const CHALK: Self = Self {
        bg: [0xe6, 0xe6, 0xe4],
        bg_elevated: [0xf0, 0xf0, 0xee],
        surface: [0xdc, 0xdc, 0xd9],
        surface_hover: [0xd0, 0xd0, 0xcc],
        border: [0xc4, 0xc4, 0xc0],
        border_strong: [0x92, 0x92, 0x8d],
        fg: [0x17, 0x17, 0x17],
        fg_muted: [0x4a, 0x4a, 0x48],
        fg_subtle: [0x72, 0x72, 0x6f],
        accent: [0x1a, 0x1a, 0x1a],
        ok: [0x38, 0x61, 0x44],
        warn: [0x87, 0x64, 0x28],
        danger: [0x8c, 0x38, 0x38],
    };

    const INK: Self = Self {
        bg: [0x00, 0x00, 0x00],
        bg_elevated: [0x08, 0x08, 0x08],
        surface: [0x11, 0x11, 0x11],
        surface_hover: [0x1d, 0x1d, 0x1d],
        border: [0x2c, 0x2c, 0x2c],
        border_strong: [0x68, 0x68, 0x68],
        fg: [0xff, 0xff, 0xff],
        fg_muted: [0xc2, 0xc2, 0xc2],
        fg_subtle: [0x80, 0x80, 0x80],
        accent: [0xff, 0xff, 0xff],
        ok: [0xff, 0xff, 0xff],
        warn: [0xb8, 0xb8, 0xb8],
        danger: [0xff, 0xff, 0xff],
    };

    fn from_preset(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "larp" | "remono" | "default" => Some(Self::LARP),
            "ember" => Some(Self::EMBER),
            "obsidian" => Some(Self::OBSIDIAN),
            "paper" => Some(Self::PAPER),
            "zinc" => Some(Self::ZINC),
            "chalk" => Some(Self::CHALK),
            "ink" => Some(Self::INK),
            _ => None,
        }
    }

    fn parse(spec: &str) -> Self {
        let mut p = Self::LARP;
        for part in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some((key, val)) = part.split_once('=') {
                if key.eq_ignore_ascii_case("preset") {
                    if let Some(preset) = Self::from_preset(val) {
                        p = preset;
                    }
                    continue;
                }
                let Some(rgb) = parse_hex_rgb(val) else { continue };
                match key.trim().to_ascii_lowercase().as_str() {
                    "bg" => p.bg = rgb,
                    "bg-elevated" => p.bg_elevated = rgb,
                    "surface" => p.surface = rgb,
                    "surface-hover" => p.surface_hover = rgb,
                    "border" => p.border = rgb,
                    "border-strong" => p.border_strong = rgb,
                    "fg" => p.fg = rgb,
                    "fg-muted" => p.fg_muted = rgb,
                    "fg-subtle" => p.fg_subtle = rgb,
                    "accent" => p.accent = rgb,
                    "ok" => p.ok = rgb,
                    "warn" => p.warn = rgb,
                    "danger" => p.danger = rgb,
                    _ => {}
                }
            } else if let Some(preset) = Self::from_preset(part) {
                p = preset;
            }
        }
        p
    }

    fn selected_band(&self) -> [u8; 3] {
        blend(self.surface, self.accent, 0.20)
    }

    fn text(&self) -> [u8; 3] {
        blend(self.fg, self.fg_muted, 0.12)
    }
}

fn palette() -> &'static OverlayPalette {
    static PALETTE: OnceLock<OverlayPalette> = OnceLock::new();
    PALETTE.get_or_init(|| {
        std::env::var("LARP_OVERLAY_THEME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(|s| OverlayPalette::parse(&s))
            .unwrap_or(OverlayPalette::LARP)
    })
}

#[allow(dead_code)]
pub(crate) fn accent_rgb() -> [u8; 3] {
    palette().accent
}

pub(crate) fn ok_rgb() -> [u8; 3] {
    palette().ok
}

pub(crate) fn free_rgb() -> [u8; 3] {
    palette().border_strong
}

pub(crate) fn other_rgb() -> [u8; 3] {
    palette().fg_subtle
}

pub(crate) fn unnamed_rgb() -> [u8; 3] {
    palette().surface_hover
}

fn tone(t: Tone) -> [u8; 3] {
    let p = palette();
    match t {
        Tone::Heading => p.fg,
        Tone::Text => p.text(),
        Tone::Dim => p.fg_muted,
        Tone::Value => p.accent,
        Tone::Fixed => p.warn,
        Tone::Now => p.ok,
        Tone::Later => p.warn,
        Tone::Rgb(colour) => colour,
    }
}

fn row_height(band: &Band, look: &Look) -> u32 {
    match band {
        Band::Title => TITLE_H,
        Band::Rule => RULE_H,
        Band::Bars(_) | Band::Head => 2 * look.row,
        Band::Meter { thick, .. } => u32::from(*thick) + 3,
        Band::Plain | Band::Selected | Band::Slider { .. } => look.row,
    }
}

/// Where the first row starts before scaling: a title row against the
/// border, any other a margin below it.
fn top(panel: &Panel, look: &Look) -> u32 {
    if panel.rows.first().is_some_and(|r| r.band == Band::Title) { 1 } else { look.margin }
}

/// The panel's size in pixels before scaling.
fn size(panel: &Panel, look: &Look) -> (u32, u32) {
    let width = 2 * look.margin + u32::from(panel.columns) * CELL_W;
    let height = top(panel, look) + look.margin + panel.rows.iter().map(|r| row_height(&r.band, look)).sum::<u32>();
    (width, height)
}

/// The largest whole scale at which the menu's panel fits the output, from
/// one for each 1080 rows of it; 0 if it does not fit at 1.
fn scale(panel: &Panel, width: u32, height: u32) -> u32 {
    let (w, h) = size(panel, &Look::menu(1));
    let mut s = (height / 1080).max(1);
    while s > 0 && (w * s > width || h * s > height) {
        s -= 1;
    }
    s
}

/// A panel drawn: `width` x `height` pixels, RGB, rows top to bottom.
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<[u8; 3]>,
}

/// A transparent floating HUD panel drawn as premultiplied RGBA8 pixels.
pub(crate) struct FloatingPicture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<[u8; 4]>,
}

/// Rasterizes a floating borderless HUD panel onto a transparent canvas with a
/// subtle dark drop shadow behind each glyph for readability over bright scenes.
fn raster_floating(panel: &Panel, look: Look) -> FloatingPicture {
    if let Some(strip) = mini_strip(panel, look.scale) {
        return strip;
    }
    let (w, h) = size(panel, &look);
    let px = |v: u32| look.px(v);
    let (width, height) = (px(w).max(1), px(h).max(1));
    let mut pixels = vec![[0u8; 4]; (width * height) as usize];

    let mut y = top(panel, &look);
    let mut texts: Vec<(u32, u32, u32, &str, [u8; 3])> = Vec::new();
    for row in &panel.rows {
        let rh = row_height(&row.band, &look);
        let head = row.band == Band::Head;
        let first = y + rh.saturating_sub(GLYPH_H * if head { 2 } else { 1 }) / 2;
        for (n, span) in row.spans.iter().enumerate() {
            let (big, at) = match (head, n) {
                (true, 0) => (2, first),
                (true, _) => (1, first + 14),
                (false, _) => (1, first),
            };
            texts.push((u32::from(span.column), at, big, span.text.as_str(), tone(span.tone)));
        }
        y += rh;
    }

    // Premultiplied Porter-Duff src-over into RGBA8.
    let blend_over = |dst: [u8; 4], src_rgb: [u8; 3], src_a: f32| -> [u8; 4] {
        let sa = src_a.clamp(0.0, 1.0);
        if sa <= 0.0 {
            return dst;
        }
        let inv = 1.0 - sa;
        let out_a = (sa + (f32::from(dst[3]) / 255.0) * inv).clamp(0.0, 1.0);
        let mut out = [0u8; 4];
        for c in 0..3 {
            let sr = (f32::from(src_rgb[c]) / 255.0) * sa;
            let dr = f32::from(dst[c]) / 255.0;
            out[c] = ((sr + dr * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        out[3] = (out_a * 255.0).round() as u8;
        out
    };

    let shadow_dx = px(2).max(1);
    let shadow_dy = px(2).max(1);
    let mut draw_pass = |dx: u32, dy: u32, override_col: Option<([u8; 3], f32)>| {
        for &(column, top, big, text, colour) in &texts {
            for (i, c) in text.chars().enumerate() {
                let column = column + i as u32 * big;
                if column + big > u32::from(panel.columns) || c == ' ' {
                    continue;
                }
                let glyph = font::glyph(c);
                let left = look.margin + column * CELL_W + big;
                let k = look.scale * big as f32;
                let (x0, y0) = (px(left), px(top));
                let x1 = px(left + glyph[0].len() as u32 * big).min(width);
                let y1 = px(top + GLYPH_H * big).min(height);
                for py in y0..y1 {
                    let ty = py + dy;
                    if ty >= height {
                        continue;
                    }
                    let (v0, v1) = ((py - y0) as f32 / k, (py + 1 - y0) as f32 / k);
                    for px_i in x0..x1 {
                        let tx = px_i + dx;
                        if tx >= width {
                            continue;
                        }
                        let (u0, u1) = ((px_i - x0) as f32 / k, (px_i + 1 - x0) as f32 / k);
                        let mut cover = 0.0f32;
                        for gy in (v0 as usize)..glyph.len().min(v1.ceil() as usize) {
                            let tall = v1.min(gy as f32 + 1.0) - v0.max(gy as f32);
                            for gx in (u0 as usize)..glyph[gy].len().min(u1.ceil() as usize) {
                                if glyph[gy][gx] {
                                    cover += tall * (u1.min(gx as f32 + 1.0) - u0.max(gx as f32));
                                }
                            }
                        }
                        let cover = (cover / ((u1 - u0) * (v1 - v0))).clamp(0.0, 1.0);
                        if cover > 0.0 {
                            let at = (ty * width + tx) as usize;
                            let (rgb, alpha_mul) = override_col.unwrap_or((colour, 1.0));
                            pixels[at] = blend_over(pixels[at], rgb, cover * alpha_mul);
                        }
                    }
                }
            }
        }
    };

    // Soft dark drop shadow + subtle 1px outline bottom-right for legibility over sky/sun.
    draw_pass(shadow_dx, shadow_dy, Some(([0x00, 0x00, 0x00], 0.78)));
    draw_pass(1, 1, Some(([0x00, 0x00, 0x00], 0.55)));
    draw_pass(0, 0, None);

    FloatingPicture { width, height, pixels }
}

/// LARP Enhanced's painted small HUD, using its original type, padding and
/// default translucent shade. Our swap-chain blend consumes premultiplied RGBA.
fn mini_strip(panel: &Panel, k: f32) -> Option<FloatingPicture> {
    use canvas::{Align, Canvas, FIGURES, Face};
    let spinner = panel.rows.first()?.band == Band::Title;
    let height_v: f32 = 34.0;
    let height = (height_v * k).ceil() as u32;
    let max_w: f32 = 680.0;
    let mut c = Canvas::new((max_w * k).ceil() as u32, height);
    c.k = k;

    if spinner {
        let mut x = 40.0;
        let phase = f32::from(panel.rows[0].spans[0].column) * std::f32::consts::TAU / 16.0;
        for (i, pixel) in c.px.iter_mut().enumerate() {
            let dx = (i % c.w as usize) as f32 / k - 21.0;
            let dy = (i / c.w as usize) as f32 / k - 17.0;
            let angle = (dy.atan2(dx) - phase).rem_euclid(std::f32::consts::TAU);
            if (dx.hypot(dy) - 9.0).abs() < 1.6 && angle > 1.2 {
                *pixel = [70, 204, 255, 255];
            }
        }
        let mut previous = "";
        for span in &panel.rows.first()?.spans {
            let (weight, color) = match span.tone {
                Tone::Dim => (400, [213, 162, 212]),
                Tone::Heading => (600, [253, 116, 175]),
                Tone::Rgb(rgb) => (600, rgb),
                _ => (600, [255, 255, 255]),
            };
            if !previous.is_empty() {
                x += 6.0;
            }
            let (mid, drawn) = if weight == 600 { (15.5, 18.0 * FIGURES) } else { (17.0, 18.0) };
            let advance = c.text(x * k, (mid - drawn * 0.62) * k, 18.0 * k, weight, color, 1.0, Align::Left, &span.text);
            if advance <= 0.0 {
                return None;
            }
            x += advance / k;
            previous = &span.text;
        }
        let width = ((x + 14.0) * k).ceil() as u32;
        if width > c.w {
            return None;
        }
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for (y, row) in c.px.chunks_exact(c.w as usize).enumerate() {
            let fy = y as f32 / (height - 1) as f32;
            for (x, p) in row.iter().take(width as usize).enumerate() {
                let under = 0.45 * (1.0 - f32::from(p[3]) / 255.0);
                let tint = under * x as f32 / (width - 1) as f32;
                let add = |i: usize, value: f32| (f32::from(p[i]) + value).round() as u8;
                let gray = tint * (22.0 - 14.0 * fy);
                pixels.push([add(0, gray), add(1, gray), add(2, tint * (26.0 - 16.0 * fy)), add(3, under * 255.0)]);
            }
        }
        return Some(FloatingPicture { width, height, pixels });
    }

    // Modern reMono Mini LARP top bar pill: sleek translucent neon-glass capsule
    // (`[logo] 108 FPS (54 Native) | 18.5 ms | 1% 34`), anchored cleanly at top-right/top-left.
    const MINI_ICON_RGBA: &[u8] = include_bytes!("overlay/remono_mini_icon.rgba");
    const MINI_ICON_DIM: usize = 32;
    let spans = &panel.rows.first()?.spans;
    let show_logo = spans.iter().any(|s| s.text == "FPS");
    let pad_x: f32 = if show_logo { 10.0 } else { 12.0 };
    let icon_v: f32 = 20.0;
    let icon_gap: f32 = 8.0;
    let mut measure_x = pad_x + if show_logo { icon_v + icon_gap } else { 0.0 };
    for (idx, span) in spans.iter().enumerate() {
        if idx > 0 {
            measure_x += if span.text == "|" || spans[idx - 1].text == "|" { 7.5 } else { 4.5 };
        }
        if span.text == "|" {
            measure_x += 1.5;
            continue;
        }
        let is_native = span.text.starts_with('(');
        let (face, sz, wt) = if is_native {
            (Face::Ui, 11.5 * k, 700)
        } else if span.tone == Tone::Dim {
            (Face::Ui, 11.2 * k, 600)
        } else {
            (Face::Names, 16.0 * k, 700)
        };
        let (tw, _) = Canvas::measure(face, sz, wt, &span.text);
        measure_x += tw / k;
    }
    let width_v = (measure_x + pad_x).ceil();
    let width = (width_v * k).ceil() as u32;
    if width == 0 || width > c.w {
        return None;
    }

    const BG_DARK: [u8; 3] = [10, 15, 27];
    const CYAN: [u8; 3] = [56, 189, 248];
    const PINK: [u8; 3] = [244, 114, 182];
    const BORDER: [u8; 3] = [148, 163, 184];

    let mut pill = Canvas::new(width, height);
    pill.k = k;
    let r = 7.5 * k;
    pill.fill_rounded_rect(0.0, 0.0, width as f32, height as f32, r, BG_DARK, 0.78);
    pill.fill_gradient_h(6.0 * k, 0.5 * k, (width as f32 - 12.0 * k).max(1.0), 1.8 * k, CYAN, PINK, 0.92);
    pill.stroke_rounded_rect(0.0, 0.0, width as f32, height as f32, r, 1.0 * k, BORDER, BORDER, 0.22);

    if show_logo && MINI_ICON_RGBA.len() == MINI_ICON_DIM * MINI_ICON_DIM * 4 {
        let size_px = icon_v * k;
        let dst_x = pad_x * k;
        let dst_y = ((height as f32 - size_px) * 0.5).max(1.0);
        let x0 = dst_x.floor().max(0.0) as u32;
        let y0 = dst_y.floor().max(0.0) as u32;
        let x1 = (dst_x + size_px).ceil().min(pill.w as f32) as u32;
        let y1 = (dst_y + size_px).ceil().min(pill.h as f32) as u32;
        let inv = (MINI_ICON_DIM as f32 - 1.0) / (size_px - 1.0).max(1.0);
        let sample = |sx: usize, sy: usize, ch: usize| -> f32 {
            MINI_ICON_RGBA[(sy * MINI_ICON_DIM + sx) * 4 + ch] as f32
        };
        for py in y0..y1 {
            let fy = ((py as f32 - dst_y) * inv).clamp(0.0, (MINI_ICON_DIM - 1) as f32);
            let sy0 = fy.floor() as usize;
            let sy1 = (sy0 + 1).min(MINI_ICON_DIM - 1);
            let ty = fy - sy0 as f32;
            for px in x0..x1 {
                let fx = ((px as f32 - dst_x) * inv).clamp(0.0, (MINI_ICON_DIM - 1) as f32);
                let sx0 = fx.floor() as usize;
                let sx1 = (sx0 + 1).min(MINI_ICON_DIM - 1);
                let tx = fx - sx0 as f32;
                let w00 = (1.0 - tx) * (1.0 - ty);
                let w10 = tx * (1.0 - ty);
                let w01 = (1.0 - tx) * ty;
                let w11 = tx * ty;
                let a = (sample(sx0, sy0, 3) * w00
                    + sample(sx1, sy0, 3) * w10
                    + sample(sx0, sy1, 3) * w01
                    + sample(sx1, sy1, 3) * w11)
                    / 255.0;
                if a <= 0.01 {
                    continue;
                }
                let r = (sample(sx0, sy0, 0) * w00
                    + sample(sx1, sy0, 0) * w10
                    + sample(sx0, sy1, 0) * w01
                    + sample(sx1, sy1, 0) * w11)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let g = (sample(sx0, sy0, 1) * w00
                    + sample(sx1, sy0, 1) * w10
                    + sample(sx0, sy1, 1) * w01
                    + sample(sx1, sy1, 1) * w11)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let b = (sample(sx0, sy0, 2) * w00
                    + sample(sx1, sy0, 2) * w10
                    + sample(sx0, sy1, 2) * w01
                    + sample(sx1, sy1, 2) * w11)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                pill.fill_rect(px as f32, py as f32, 1.0, 1.0, [r, g, b], a);
            }
        }
    }

    let mut x = pad_x + if show_logo { icon_v + icon_gap } else { 0.0 };
    for (idx, span) in spans.iter().enumerate() {
        if idx > 0 {
            x += if span.text == "|" || spans[idx - 1].text == "|" { 7.5 } else { 4.5 };
        }
        if span.text == "|" {
            pill.fill_rect(x * k, 7.5 * k, 1.2 * k, (height_v - 15.0) * k, BORDER, 0.26);
            x += 1.5;
            continue;
        }
        let is_native = span.text.starts_with('(');
        let (face, sz, wt, color, y_off) = if is_native {
            let col = match span.tone {
                Tone::Rgb(rgb) => rgb,
                _ => CYAN,
            };
            (Face::Ui, 11.5 * k, 700, col, 1.2)
        } else if span.tone == Tone::Dim {
            (Face::Ui, 11.2 * k, 600, [156, 174, 200], 1.4)
        } else {
            let col = match span.tone {
                Tone::Rgb(rgb) => rgb,
                Tone::Heading => PINK,
                _ => [246, 250, 255],
            };
            (Face::Names, 16.0 * k, 700, col, 0.0)
        };
        let (tw, th) = Canvas::measure(face, sz, wt, &span.text);
        let ty = ((height as f32 - th) * 0.5 + y_off * k).max(1.0);
        pill.text_ui(face, x * k, ty, sz, wt, color, 1.0, Align::Left, &span.text);
        x += tw / k;
    }

    Some(pill.into_floating())
}

/// Draws `panel` as `look` has it. An edge is its place before scaling
/// times the look's scale, rounded to a pixel. A glyph's pixels are laid
/// over the picture by how much of each of the picture's they cover, so
/// text keeps its shape at a scale that is not whole; at a whole scale
/// every pixel is covered wholly or not at all.
fn raster(panel: &Panel, look: Look) -> Picture {
    let p = palette();
    let (w, h) = size(panel, &look);
    let px = |v: u32| look.px(v);
    let (width, height) = (px(w).max(1), px(h).max(1));
    let one = px(1).max(1);
    let mut pixels = vec![p.bg; (width * height) as usize];
    let mut fill = |x0: u32, y0: u32, x1: u32, y1: u32, colour: [u8; 3]| {
        let (x0, x1) = (x0.min(width), x1.min(width));
        for y in y0..y1.min(height) {
            let row = (y * width) as usize;
            if x0 < x1 {
                pixels[row + x0 as usize..row + x1 as usize].fill(colour);
            }
        }
    };
    if look.border {
        fill(0, 0, width, one, p.border_strong);
        fill(0, height - one, width, height, p.border_strong);
        fill(0, 0, one, height, p.border_strong);
        fill(width - one, 0, width, height, p.border_strong);
    }
    let mut y = top(panel, &look);
    // Text, drawn once the bands are down: column, top before scaling, the
    // glyphs' size (1, or 2 for a head row's first span), text, colour.
    let mut texts: Vec<(u32, u32, u32, &str, [u8; 3])> = Vec::new();
    for row in &panel.rows {
        let rh = row_height(&row.band, &look);
        let (y0, y1) = (px(y), px(y + rh));
        match &row.band {
            Band::Title => {
                fill(one, y0, width - one, y1, p.bg_elevated);
                fill(one, y1.saturating_sub(one), width - one, y1, p.border);
            }
            Band::Selected | Band::Slider { selected: true, .. } => {
                let left = px(look.margin / 2);
                let right = width.saturating_sub(left);
                fill(left, y0, right, y1, p.selected_band());
                fill(left, y0, left + px(3).max(1), y1, p.accent);
            }
            Band::Rule => {
                let line = px(y + rh / 2);
                fill(px(look.margin), line, width - px(look.margin), line + one, p.border);
            }
            Band::Bars(bars) => {
                // A baseline, and the bars standing on it in slots of three
                // (two of bar, one of gap) before scaling.
                let (left, right) = (look.margin, w - look.margin);
                let base = y + rh - 1;
                fill(px(left), px(base), px(right), y1, p.border);
                let shown = bars.len().min(((right - left) / 3) as usize);
                let mut x = right - shown as u32 * 3;
                for &(tall, tone_of) in &bars[bars.len() - shown..] {
                    let bar = (u32::from(tall) * (rh - 2) / 255).max(u32::from(tall > 0));
                    fill(px(x), px(base - bar), px(x + 2), px(base), tone(tone_of));
                    x += 3;
                }
                y += rh;
                continue;
            }
            Band::Meter { parts, mark, thick } => {
                let (left, right) = (px(look.margin), px(w - look.margin));
                let (top, bottom) = (px(y + 1), px(y + 1 + u32::from(*thick)));
                let bottom = bottom.max(top + 1);
                fill(left, top, right, bottom, p.surface);
                let along = |at: u64| left + (at * u64::from(right - left) / u64::from(u16::MAX)) as u32;
                let mut at = 0u64;
                for &(len, colour) in parts {
                    let next = (at + u64::from(len)).min(u64::from(u16::MAX));
                    fill(along(at), top, along(next), bottom, colour);
                    at = next;
                }
                if let Some(mark) = mark {
                    let x = along(u64::from(*mark)).min(right - one);
                    fill(x, y0, x + one, y1, p.fg);
                }
                y += rh;
                continue;
            }
            Band::Plain | Band::Head | Band::Slider { selected: false, .. } => {}
        }
        if let Band::Slider { start, end, mark, .. } = row.band {
            let edge = |col| px(look.margin + u32::from(col) * CELL_W);
            let (left, right) = (edge(start), edge(end));
            let mid = y + rh / 2;
            fill(left, px(mid - 2), right, px(mid + 2), p.border);
            let x = left + (u64::from(right.saturating_sub(left)) * u64::from(mark) / u64::from(u16::MAX)) as u32;
            fill(left, px(mid - 2), x, px(mid + 2), p.accent);
            fill(x.saturating_sub(px(3)), px(mid - 8), x + px(3), px(mid + 8), p.fg);
        }
        // Glyphs sit in the middle of their row. In a head row the first
        // span's are twice the size and the others stand on its baseline (a
        // glyph's is 14 of its 18 rows down).
        let head = row.band == Band::Head;
        let first = y + rh.saturating_sub(GLYPH_H * if head { 2 } else { 1 }) / 2;
        for (n, span) in row.spans.iter().enumerate() {
            let (big, at) = match (head, n) {
                (true, 0) => (2, first),
                (true, _) => (1, first + 14),
                (false, _) => (1, first),
            };
            texts.push((u32::from(span.column), at, big, span.text.as_str(), tone(span.tone)));
        }
        y += rh;
    }
    if look.border && panel.rows.first().is_some_and(|r| r.band == Band::Title) {
        let stripe = px(2).max(1);
        fill(one, one, width.saturating_sub(one), (one + stripe).min(height), p.accent);
    }
    for (column, top, big, text, colour) in texts {
        for (i, c) in text.chars().enumerate() {
            let column = column + i as u32 * big;
            if column + big > u32::from(panel.columns) {
                break;
            }
            if c == ' ' {
                continue;
            }
            let glyph = font::glyph(c);
            let left = look.margin + column * CELL_W + big;
            // The picture's pixels for one of the glyph's.
            let k = look.scale * big as f32;
            let (x0, y0) = (px(left), px(top));
            let x1 = px(left + glyph[0].len() as u32 * big).min(width);
            let y1 = px(top + GLYPH_H * big).min(height);
            for y in y0..y1 {
                let (v0, v1) = ((y - y0) as f32 / k, (y + 1 - y0) as f32 / k);
                for x in x0..x1 {
                    let (u0, u1) = ((x - x0) as f32 / k, (x + 1 - x0) as f32 / k);
                    let mut cover = 0.0f32;
                    for gy in (v0 as usize)..glyph.len().min(v1.ceil() as usize) {
                        let tall = v1.min(gy as f32 + 1.0) - v0.max(gy as f32);
                        for gx in (u0 as usize)..glyph[gy].len().min(u1.ceil() as usize) {
                            if glyph[gy][gx] {
                                cover += tall * (u1.min(gx as f32 + 1.0) - u0.max(gx as f32));
                            }
                        }
                    }
                    let cover = (cover / ((u1 - u0) * (v1 - v0))).clamp(0.0, 1.0);
                    if cover > 0.0 {
                        let at = (y * width + x) as usize;
                        let under = pixels[at];
                        pixels[at] = std::array::from_fn(|n| {
                            (f32::from(under[n]) + (f32::from(colour[n]) - f32::from(under[n])) * cover).round() as u8
                        });
                    }
                }
            }
        }
    }
    Picture {
        width,
        height,
        pixels,
    }
}

/// How a back buffer's texel is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Texel {
    Rgba8,
    Bgra8,
    Rgb10a2,
    /// Four half floats; the colours are made linear.
    Rgba16f,
}

impl Texel {
    pub(crate) fn bytes(self) -> usize {
        if self == Texel::Rgba16f { 8 } else { 4 }
    }
}

/// An f32 in [0, 1] as an IEEE half (normal values and zero only).
fn half(v: f32) -> u16 {
    if v <= 0.0 {
        return 0;
    }
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return 0;
    }
    ((exp as u16) << 10) | ((bits >> 13) & 0x3FF) as u16
}

/// Writes `picture` into `to`, rows `pitch` bytes apart, as `texel`s.
/// The colours are display values: stored as they are in the eight- and
/// ten-bit formats (which the title's frame fills with display values),
/// made linear for the float one.
///
/// # Safety
/// `to` must be writable for `pitch * picture.height` bytes, and `pitch`
/// at least `picture.width * texel.bytes()`.
pub(crate) unsafe fn encode(picture: &Picture, texel: Texel, to: *mut u8, pitch: usize) {
    let pq = (texel == Texel::Rgb10a2 && crate::hdr::hdr_active()).then(crate::hdr::paper_white);
    let mut pq_cache: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
    let linear = |v: u8| {
        let c = f32::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    for y in 0..picture.height as usize {
        let row = &picture.pixels[y * picture.width as usize..(y + 1) * picture.width as usize];
        // SAFETY: inside the caller's rows.
        let out = unsafe { to.add(y * pitch) };
        for (x, &[r, g, b]) in row.iter().enumerate() {
            // SAFETY: as above; `x` is below the width.
            unsafe {
                match texel {
                    Texel::Rgba8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([r, g, b, 255]),
                    Texel::Bgra8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([b, g, r, 255]),
                    Texel::Rgb10a2 => {
                        let ten = |v: u8| u32::from(v) * 1023 / 255;
                        let v = match pq {
                            Some(white) => *pq_cache
                                .entry([r, g, b])
                                .or_insert_with(|| crate::hdr::pq_word([r, g, b], white)),
                            None => ten(r) | ten(g) << 10 | ten(b) << 20 | 3 << 30,
                        };
                        out.add(4 * x).cast::<u32>().write_unaligned(v);
                    }
                    Texel::Rgba16f => {
                        let v = [half(linear(r)), half(linear(g)), half(linear(b)), half(1.0)];
                        out.add(8 * x).cast::<[u16; 4]>().write_unaligned(v);
                    }
                }
            }
        }
    }
}

pub(crate) fn perf_corner_is_left() -> bool {
    static LEFT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEFT.get_or_init(|| {
        std::env::var("LARP_PERF_CORNER")
            .is_ok_and(|v| v.trim().eq_ignore_ascii_case("left"))
    })
}

/// Docks the Simple F10 drawer on the left when the F9 HUD is actively visible
/// on the right edge so the two panels never overlap.
pub(crate) fn simple_menu_dock_left() -> bool {
    SLOTS[Place::Corner as usize].shown.load(Ordering::Acquire) && !perf_corner_is_left()
}

/// The panel to draw at `place`: its number, its picture (opaque or floating)
/// and the look it was drawn with, unless it is already `drawn`.
enum DrawnContent {
    Opaque(Picture),
    /// `(picture, dock_right)` — `dock_right` anchors the F10 Simple drawer on the right edge.
    Floating(FloatingPicture, bool),
}

fn picture(
    place: Place,
    drawn: u64,
    width: u32,
    height: u32,
    look_of: impl FnOnce(&Panel) -> Option<Look>,
) -> Option<(u64, DrawnContent, u32)> {
    let (number, item) = {
        let panel = SLOTS[place as usize].panel.lock().unwrap_or_else(|e| e.into_inner());
        let (number, item) = panel.as_ref()?;
        if *number == drawn {
            return None;
        }
        (*number, item.clone())
    };
    match item {
        OverlayItem::Menu(view) => {
            let pic = menu_ui::render(&view, width, height, true);
            let inset = if view.simple_mode {
                ((20.0 * height as f32 / 1080.0).round() as u32).clamp(10, 44)
            } else {
                0
            };
            Some((number, DrawnContent::Floating(pic, view.simple_mode), inset))
        }
        OverlayItem::Perf(view) => {
            let scale_pct = panel_scale();
            let pic = perf_ui::render(&view, width, height, scale_pct);
            let inset = ((16.0 * height as f32 / 1080.0).round() as u32).clamp(8, 32);
            Some((number, DrawnContent::Floating(pic, false), inset))
        }
        OverlayItem::Toast(toast) => {
            let pic = perf_ui::render_toast(&toast, width, height);
            let inset = ((18.0 * height as f32 / 1080.0).round() as u32).clamp(10, 36);
            Some((number, DrawnContent::Floating(pic, false), inset))
        }
        OverlayItem::Notice(toast) => {
            let pic = perf_ui::render_notice_toast(&toast, width, height);
            let inset = ((18.0 * height as f32 / 1080.0).round() as u32).clamp(10, 36);
            Some((number, DrawnContent::Floating(pic, false), inset))
        }
        OverlayItem::Classic(panel) => {
            let look = look_of(&panel)?;
            let inset = if place == Place::Middle { 0 } else { look.px(16) };
            let content = if panel.floating {
                DrawnContent::Floating(raster_floating(&panel, look), false)
            } else {
                DrawnContent::Opaque(raster(&panel, look))
            };
            Some((number, content, inset))
        }
    }
}

pub(crate) use copy::record;
use copy::{CornerOutput, Prepared, prepare_corner_item};

/// The copy of the drawn panel into the back buffer (D3D12).
mod copy {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    use super::{
        DrawnContent, FloatingPicture, Look, OverlayItem, PLACES, Panel, Picture, Place, SLOTS, Texel, encode, perf,
        perf_ui, picture, raster, raster_floating, scale, size,
    };

    /// A place's drawn panel: an upload buffer laid out as a texture of the
    /// back buffer's format, for one output, and the number of the panel in
    /// it. A changed panel is drawn into a new buffer; the one before lives
    /// on with the lists that copy from it.
    struct Drawn {
        output: (u32, u32, i32),
        panel: Option<Prepared>,
        number: u64,
    }

    pub(super) type CornerOutput = (u32, u32, DXGI_FORMAT, u32);

    #[derive(Clone)]
    struct FloatingTarget {
        texture: ID3D12Resource,
        uploaded: Arc<AtomicBool>,
    }

    #[derive(Clone)]
    pub(super) struct Prepared {
        buffer: ID3D12Resource,
        footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
        inset: u32,
        floating: Option<FloatingTarget>,
        /// True ONLY for the Mini LARP compact top strip so it anchors cleanly at the top edge.
        top_strip: bool,
        /// True for the F10 Simple right-docked drawer so it anchors cleanly on the right edge.
        dock_right: bool,
    }

    /// Between the corner's panel and the output's edges, before scaling.
    const CORNER_INSET: u32 = 16;

    /// The scale the corner's panel is drawn at: the monitor's scale for
    /// text (its DPI over 96) times how much the picture is stretched into
    /// the window, so that the panel is as large on the screen as the
    /// system's setting asks of text. At 96 DPI it is 3/4: the font's lines
    /// are 18 pixels, a little above the system's own text. In eighths, so
    /// that the panel's edges fall the same from one drawing to the next.
    fn corner_scale(back_height: u32) -> f32 {
        const AT_96_DPI: f32 = 0.75;
        let (dpi, client_height) = crate::host::shown_dpi().unwrap_or((96, back_height));
        let stretch = if client_height > 0 { back_height as f32 / client_height as f32 } else { 1.0 };
        ((dpi as f32 / 96.0 * AT_96_DPI * stretch * 8.0).round() / 8.0).clamp(0.5, 4.0)
    }

    static DRAWN: [Mutex<Option<Drawn>>; PLACES.len()] = [const { Mutex::new(None) }; PLACES.len()];

    pub(crate) fn release_boot() {
        for place in [Place::Start] {
            *DRAWN[place as usize].lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    pub(super) fn texel(format: DXGI_FORMAT) -> Option<Texel> {
        Some(match format {
            DXGI_FORMAT_R8G8B8A8_UNORM => Texel::Rgba8,
            DXGI_FORMAT_B8G8R8A8_UNORM => Texel::Bgra8,
            DXGI_FORMAT_R10G10B10A2_UNORM => Texel::Rgb10a2,
            DXGI_FORMAT_R16G16B16A16_FLOAT => Texel::Rgba16f,
            _ => return None,
        })
    }

    fn corner_look(panel: &Panel, width: u32, height: u32, factor: f32) -> Option<Look> {
        if panel.floating {
            return Some(Look::floating((height as f32 / 941.0 * factor).clamp(0.5, 4.0).min(width as f32 / 680.0).max(0.1)));
        }
        let mut look = Look::corner((corner_scale(height) * factor).clamp(0.5, 4.0));
        let (w, h) = size(panel, &look);
        // Leave the balance area clear, even with a long list of pools on 720p.
        look.scale = look.scale.min((height - height / 8) as f32 / (h + 2 * CORNER_INSET) as f32)
            .min(width as f32 / (w + 2 * CORNER_INSET) as f32);
        (look.px(w + 2 * CORNER_INSET) <= width && look.px(h + 2 * CORNER_INSET) <= height).then_some(look)
    }

    fn prepare(
        host: &crate::host::Host,
        picture: &Picture,
        format: DXGI_FORMAT,
        texel: Texel,
        inset: u32,
    ) -> Option<Prepared> {
        let pitch = (u64::from(picture.width) * texel.bytes() as u64)
            .next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT));
        let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pitch * u64::from(picture.height))?;
        let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: format,
                Width: picture.width,
                Height: picture.height,
                Depth: 1,
                RowPitch: pitch as u32,
            },
        };
        // SAFETY: the new mapped buffer holds pitch bytes for each row.
        unsafe { encode(picture, texel, data, pitch as usize) };
        Some(Prepared { buffer, footprint, inset, floating: None, top_strip: false, dock_right: false })
    }

    fn prepare_floating(
        host: &crate::host::Host,
        picture: &FloatingPicture,
        inset: u32,
        top_strip: bool,
        dock_right: bool,
    ) -> Option<Prepared> {
        let pitch = (u64::from(picture.width) * 4)
            .next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT));
        let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pitch * u64::from(picture.height))?;
        for y in 0..picture.height as usize {
            let row = &picture.pixels[y * picture.width as usize..(y + 1) * picture.width as usize];
            // SAFETY: mapped upload buffer holds pitch bytes per row.
            unsafe {
                let dst = data.add(y * pitch as usize);
                std::ptr::copy_nonoverlapping(row.as_ptr().cast::<u8>(), dst, row.len() * 4);
            }
        }
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(picture.width),
            Height: picture.height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_NONE,
            ..Default::default()
        };
        let mut texture: Option<ID3D12Resource> = None;
        // SAFETY: plain default-heap RGBA8 texture creation.
        let ok = unsafe {
            host.device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut texture,
            )
        };
        let texture = ok.ok().and(texture)?;
        let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                Width: picture.width,
                Height: picture.height,
                Depth: 1,
                RowPitch: pitch as u32,
            },
        };
        Some(Prepared {
            buffer,
            footprint,
            inset,
            floating: Some(FloatingTarget {
                texture,
                uploaded: Arc::new(AtomicBool::new(false)),
            }),
            top_strip,
            dock_right,
        })
    }

    pub(super) fn prepare_corner_item(item: &OverlayItem, (width, height, format, scale_pct): CornerOutput) -> Option<Prepared> {
        let host = crate::host::host()?;
        match item {
            OverlayItem::Perf(view) => {
                let pic = perf_ui::render(view, width, height, scale_pct);
                let inset = ((16.0 * height as f32 / 1080.0).round() as u32).clamp(8, 32);
                prepare_floating(host, &pic, inset, false, false)
            }
            OverlayItem::Classic(panel) => {
                let look = corner_look(panel, width, height, scale_pct as f32 / 100.0)?;
                let inset = look.px(CORNER_INSET);
                if panel.floating {
                    let picture = raster_floating(panel, look);
                    prepare_floating(host, &picture, inset, true, false)
                } else {
                    let picture = raster(panel, look);
                    prepare(host, &picture, format, texel(format)?, inset)
                }
            }
            OverlayItem::Menu(_) | OverlayItem::Toast(_) | OverlayItem::Notice(_) => None,
        }
    }

    fn transition_res(
        list: &ID3D12GraphicsCommandList,
        res: &ID3D12Resource,
        before: D3D12_RESOURCE_STATES,
        after: D3D12_RESOURCE_STATES,
    ) {
        if before == after {
            return;
        }
        let barrier = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // SAFETY: borrowed COM pointer live for this ResourceBarrier call.
                    pResource: unsafe { std::mem::transmute_copy(res) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        };
        // SAFETY: open command list, valid resource transition.
        unsafe { list.ResourceBarrier(&[barrier]) };
    }

    /// Records into `list` the panels shown into `back` (`width` x `height` of
    /// `format`), automatically transitioning `back` via `back_state` to
    /// `COPY_DEST` (opaque panels) or `RENDER_TARGET` (floating alpha HUD).
    /// Returns the resources to keep alive until `list` finishes.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        back_state: &mut D3D12_RESOURCE_STATES,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
    ) -> Option<Vec<ID3D12Resource>> {
        let texel = texel(format)?;
        let mut buffers = Vec::new();
        if super::boot::active() {
            super::boot::tick();
        }
        for &place in &PLACES {
            if !SLOTS[place as usize].shown.load(Ordering::Acquire) {
                continue;
            }
            record_one(host, list, back, back_state, format, texel, width, height, place, &mut buffers);
        }
        (!buffers.is_empty()).then_some(buffers)
    }

    /// [`record`] for the panel at `place`.
    #[allow(clippy::too_many_arguments)]
    fn record_one(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        back_state: &mut D3D12_RESOURCE_STATES,
        format: DXGI_FORMAT,
        texel: Texel,
        width: u32,
        height: u32,
        place: Place,
        out_buffers: &mut Vec<ID3D12Resource>,
    ) {
        if place == Place::Corner && perf::off_present() {
            if let Some(ready) = perf::drawn((width, height, format, super::panel_scale())) {
                record_prepared(host, list, back, back_state, format, width, height, place, &ready, out_buffers);
            }
            return;
        }
        let mut drawn = DRAWN[place as usize].lock().unwrap_or_else(|e| e.into_inner());
        let output = (width, height, format.0);
        if drawn.as_ref().is_some_and(|d| d.output != output) {
            *drawn = None;
        }
        let d = drawn.get_or_insert_with(|| Drawn { output, panel: None, number: 0 });
        let look_of = |panel: &Panel| match place {
            Place::Middle => {
                let s = scale(panel, width, height);
                (s > 0).then(|| Look::menu(s))
            }
            Place::Corner => corner_look(panel, width, height, super::panel_scale() as f32 / 100.0),
            Place::Top | Place::Start => corner_look(panel, width, height, 1.0),
        };
        if let Some((number, content, inset)) = picture(place, d.number, width, height, look_of) {
            let prepared = match content {
                DrawnContent::Opaque(pic) => prepare(host, &pic, format, texel, inset),
                DrawnContent::Floating(pic, dock_right) => prepare_floating(host, &pic, inset, false, dock_right),
            };
            if let Some(p) = prepared {
                d.panel = Some(p);
                d.number = number;
            }
        }
        if let Some(panel) = d.panel.as_ref() {
            record_prepared(host, list, back, back_state, format, width, height, place, panel, out_buffers);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_prepared(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        back_state: &mut D3D12_RESOURCE_STATES,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
        place: Place,
        panel: &Prepared,
        out_buffers: &mut Vec<ID3D12Resource>,
    ) {
        let Prepared { buffer, footprint, inset, floating, top_strip, dock_right } = panel;
        let inset = *inset;
        let f = footprint.Footprint;
        if f.Width + inset > width || f.Height + inset > height {
            return;
        }
        let corner_left = super::perf_corner_is_left;
        let (x, y) = match place {
            Place::Middle if *dock_right => (
                if super::simple_menu_dock_left() {
                    inset
                } else {
                    width.saturating_sub(f.Width + inset)
                },
                (height.saturating_sub(f.Height)) / 2,
            ),
            Place::Middle => ((width - f.Width) / 2, (height - f.Height) / 2),
            Place::Corner if *top_strip => {
                let tx = if corner_left() { inset } else { width.saturating_sub(f.Width + inset) };
                (tx, inset)
            }
            Place::Corner if corner_left() => (inset, inset),
            Place::Corner => (width.saturating_sub(f.Width + inset), (height / 8).max(inset).min(height - f.Height)),
            Place::Top => ((width - f.Width) / 2, inset),
            Place::Start => ((width - f.Width).saturating_sub(width / 24), (height - f.Height).saturating_sub(height / 10)),
        };

        if let Some(ft) = floating {
            if !ft.uploaded.swap(true, Ordering::AcqRel) {
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: unsafe { std::mem::transmute_copy(buffer) },
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *footprint },
                };
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: unsafe { std::mem::transmute_copy(&ft.texture) },
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                unsafe { list.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
                transition_res(
                    list,
                    &ft.texture,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                );
                out_buffers.push(buffer.clone());
            }
            if *back_state != D3D12_RESOURCE_STATE_RENDER_TARGET {
                transition_res(list, back, *back_state, D3D12_RESOURCE_STATE_RENDER_TARGET);
                *back_state = D3D12_RESOURCE_STATE_RENDER_TARGET;
            }
            if crate::planes::record_rect(
                host,
                list,
                back,
                [x, y, f.Width, f.Height],
                format,
                &ft.texture,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                true,
            ) {
                out_buffers.push(ft.texture.clone());
            }
            return;
        }

        if *back_state != D3D12_RESOURCE_STATE_COPY_DEST {
            transition_res(list, back, *back_state, D3D12_RESOURCE_STATE_COPY_DEST);
            *back_state = D3D12_RESOURCE_STATE_COPY_DEST;
        }
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *footprint },
        };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(back) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        // SAFETY: an open list; the back buffer is a copy destination and
        // holds the footprint at (x, y); the caller keeps the buffer until
        // the list has run.
        unsafe { list.CopyTextureRegion(&to, x, y, 0, &from, None) };
        out_buffers.push(buffer.clone());
    }
}

#[cfg(test)]
mod theme_tests {
    use super::OverlayPalette;

    #[test]
    fn overlay_palette_parses_presets_and_token_overrides() {
        assert_eq!(OverlayPalette::parse("larp"), OverlayPalette::LARP);
        assert_eq!(OverlayPalette::parse("ember"), OverlayPalette::EMBER);
        assert_eq!(OverlayPalette::parse("paper"), OverlayPalette::PAPER);
        assert_eq!(OverlayPalette::parse("ink"), OverlayPalette::INK);
        assert_eq!(OverlayPalette::parse("unknown"), OverlayPalette::LARP);

        let custom = OverlayPalette::parse("obsidian;accent=#ff5500;bg=#101010;ok=#00ff88");
        assert_eq!(custom.bg, [0x10, 0x10, 0x10]);
        assert_eq!(custom.accent, [0xff, 0x55, 0x00]);
        assert_eq!(custom.ok, [0x00, 0xff, 0x88]);
        assert_eq!(custom.fg, OverlayPalette::OBSIDIAN.fg);
    }
}
