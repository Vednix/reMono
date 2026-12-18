//! Compact reMono F10 Settings Overlay renderer (Neon Sunset Glass aesthetic),
//! with continuous resolution-independent scaling (720p through 4K & ultrawide),
//! top horizontal category navigation bar, bilingual EN/PT-BR labels, UNTESTED
//! badges, click-to-open dropdown option picker, and exact normalized hit-test
//! geometry for snappy mouse hover/click/scroll/slider control.

use std::sync::Mutex;

use super::FloatingPicture;
use super::canvas::{Align, Canvas, Face};

/// Compact virtual design dimensions of the Advanced F10 settings overlay.
pub const DESIGN_W: f32 = 920.0;
pub const DESIGN_H: f32 = 532.0;
/// Sleek right-docked virtual design dimensions of the Simple F10 graphics drawer.
pub const SIMPLE_W: f32 = 446.0;
pub const SIMPLE_H: f32 = 668.0;
/// Maximum number of option rows shown simultaneously inside the Advanced list viewport.
pub const VISIBLE_ROWS: usize = 8;
/// Maximum number of option rows shown simultaneously inside the Simple drawer viewport.
pub const SIMPLE_VISIBLE_ROWS: usize = 9;
/// Maximum items visible simultaneously inside an open mouse dropdown selector.
pub const DROPDOWN_MAX_VISIBLE: usize = 7;

/// Semantic status pill shown on the right side of every F10 option row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowBadge {
    Instant,
    Reloads,
    Restart,
    Env,
    Info,
    Listening,
}

impl RowBadge {
    fn label<'a>(self, strings: &'a UiStrings) -> &'a str {
        match self {
            RowBadge::Instant => &strings.badge_instant,
            RowBadge::Reloads => &strings.badge_reloads,
            RowBadge::Restart => &strings.badge_restart,
            RowBadge::Env => &strings.badge_env,
            RowBadge::Info => &strings.badge_info,
            RowBadge::Listening => &strings.badge_listening,
        }
    }

    fn dot_label<'a>(self, strings: &'a UiStrings) -> &'a str {
        match self {
            RowBadge::Instant => &strings.dot_live,
            RowBadge::Reloads => &strings.dot_reloads,
            RowBadge::Restart => &strings.dot_restart,
            RowBadge::Env => &strings.dot_env,
            RowBadge::Info => &strings.dot_info,
            RowBadge::Listening => &strings.badge_listening,
        }
    }

    fn colors(self) -> ([u8; 3], [u8; 3], [u8; 3]) {
        // (fill, border, text)
        match self {
            RowBadge::Instant => ([16, 185, 129], [52, 211, 153], [110, 231, 183]),
            RowBadge::Reloads => ([14, 165, 233], [56, 189, 248], [125, 211, 252]),
            RowBadge::Restart => ([245, 158, 11], [251, 191, 36], [253, 230, 138]),
            RowBadge::Listening => ([236, 72, 153], [244, 114, 182], [251, 207, 232]),
            RowBadge::Env | RowBadge::Info => ([100, 116, 139], [148, 163, 184], [203, 213, 225]),
        }
    }
}

/// Interactive widget rendered in the value column of an F10 row.
#[derive(Clone, Debug, PartialEq)]
pub enum RowControl {
    /// Step-able setting with clickable `<` / `>` arrows and click-to-open dropdown value pill.
    Choice { value: String, editable: bool },
    /// Interactive horizontal slider (e.g. First-Person FOV) with optional Reset pill.
    Slider {
        value: String,
        /// Normalized thumb position in `[0.0, 1.0]`.
        fraction: f32,
        can_reset: bool,
    },
    /// Key/mouse binding or one-click action button (Controls tab).
    Action { value: String, listening: bool },
}

/// One visible option row inside the F10 settings overlay.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuRow {
    pub label: String,
    pub control: RowControl,
    pub badge: RowBadge,
    pub untested: bool,
    pub selected: bool,
    pub editing: bool,
    pub modified_restart: bool,
}

/// Open dropdown popover allowing 1-click selection of any choice via mouse or keyboard.
#[derive(Clone, Debug, PartialEq)]
pub struct DropdownView {
    pub anchor_slot: usize,
    pub items: Vec<String>,
    pub selected_idx: usize,
    pub hovered_idx: Option<usize>,
    pub scroll_top: usize,
}

/// Language-agnostic localized chrome labels for `menu_ui` so adding future
/// languages never requires modifying the renderer.
#[derive(Clone, Debug, PartialEq)]
pub struct UiStrings {
    pub badge_instant: String,
    pub badge_reloads: String,
    pub badge_restart: String,
    pub badge_env: String,
    pub badge_info: String,
    pub badge_listening: String,
    pub badge_untested: String,
    pub badge_saved: String,
    pub desc_untested_pill: String,
    pub reset_btn: String,
    pub restart_pending_prefix: String,
    pub mode_simple: String,
    pub mode_advanced: String,
    pub header_graphics: String,
    pub dot_live: String,
    pub dot_reloads: String,
    pub dot_restart: String,
    pub dot_env: String,
    pub dot_info: String,
}

impl Default for UiStrings {
    fn default() -> Self {
        Self {
            badge_instant: "INSTANT".into(),
            badge_reloads: "RELOADS".into(),
            badge_restart: "RESTART".into(),
            badge_env: "ENV".into(),
            badge_info: "INFO".into(),
            badge_listening: "LISTEN".into(),
            badge_untested: "UNTESTED".into(),
            badge_saved: "SAVED".into(),
            desc_untested_pill: "UNTESTED · VERIFY IN GAME".into(),
            reset_btn: "Reset".into(),
            restart_pending_prefix: "Restart to Apply:".into(),
            mode_simple: "Simple".into(),
            mode_advanced: "Advanced".into(),
            header_graphics: "Graphics".into(),
            dot_live: "Live".into(),
            dot_reloads: "Resets frame".into(),
            dot_restart: "Restart".into(),
            dot_env: "Env".into(),
            dot_info: "Status".into(),
        }
    }
}

/// Complete semantic snapshot rendered by `menu_ui` into a premultiplied RGBA8 panel.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuView {
    /// True = sleek right-docked Simple drawer (default); False = full centered Advanced panel.
    pub simple_mode: bool,
    /// Optional single-line live telemetry strip for Simple drawer header (`3840x2160 · 60 Hz · 52 FPS · 19.2 ms`).
    pub live_telemetry: Option<String>,
    /// Hover feedback on the header `[Simple | Advanced]` pill toggle (`Some(true)` = Simple, `Some(false)` = Advanced).
    pub hovered_mode_toggle: Option<bool>,
    pub strings: UiStrings,
    pub profile_label: String,
    pub pipeline_render: Option<String>,
    pub pipeline_upscaler: Option<String>,
    pub pipeline_output: Option<String>,
    pub restart_pending: usize,
    pub tabs: Vec<String>,
    pub active_tab: usize,
    pub hovered_tab: Option<usize>,
    pub category_title: String,
    pub category_subtitle: String,
    pub rows: Vec<MenuRow>,
    pub hovered_row: Option<usize>,
    pub hovered_close: bool,
    pub scroll_top: usize,
    pub cursor_index: usize,
    pub total_rows: usize,
    pub desc_title: String,
    pub desc_untested: bool,
    pub desc_body: String,
    pub effect_text: String,
    pub effect_is_now: bool,
    pub effect_is_fixed: bool,
    pub status_line: String,
    pub hints: Vec<(String, String)>,
    pub dropdown: Option<DropdownView>,
}

/// Normalized `[0..1]` rectangle in swapchain/client coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NormRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl NormRect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }

    pub fn fraction_x(self, x: f32) -> f32 {
        let w = (self.x1 - self.x0).max(1e-6);
        ((x - self.x0) / w).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RowHit {
    pub slot: usize,
    pub full: NormRect,
    pub prev: Option<NormRect>,
    pub next: Option<NormRect>,
    pub value_box: Option<NormRect>,
    pub slider: Option<NormRect>,
    pub reset: Option<NormRect>,
}

#[derive(Clone, Debug)]
pub struct MenuHitMap {
    pub panel: NormRect,
    pub close_btn: NormRect,
    pub mode_simple_btn: NormRect,
    pub mode_advanced_btn: NormRect,
    pub tabs: Vec<NormRect>,
    pub list_area: NormRect,
    pub rows: Vec<RowHit>,
    pub dropdown_box: Option<NormRect>,
    pub dropdown_items: Vec<(usize, NormRect)>,
}

/// Result of hit-testing a normalized cursor position `(nx, ny)` against the active F10 layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuHit {
    Outside,
    Panel,
    Close,
    ModeSimple,
    ModeAdvanced,
    Tab(usize),
    RowPrev(usize),
    RowNext(usize),
    RowValue(usize),
    RowSlider(usize, f32),
    RowReset(usize),
    RowBody(usize),
    DropdownItem(usize),
    DropdownBox,
}

static HIT_MAP: Mutex<Option<MenuHitMap>> = Mutex::new(None);

pub fn clear_hit_map() {
    *HIT_MAP.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn hit_test(nx: f32, ny: f32) -> MenuHit {
    let guard = HIT_MAP.lock().unwrap_or_else(|e| e.into_inner());
    let Some(map) = guard.as_ref() else {
        return MenuHit::Outside;
    };
    // Open dropdown popover takes priority over underlying rows.
    if let Some(dbox) = map.dropdown_box
        && dbox.contains(nx, ny)
    {
        for &(idx, rect) in &map.dropdown_items {
            if rect.contains(nx, ny) {
                return MenuHit::DropdownItem(idx);
            }
        }
        return MenuHit::DropdownBox;
    }
    if !map.panel.contains(nx, ny) {
        return MenuHit::Outside;
    }
    if map.close_btn.contains(nx, ny) {
        return MenuHit::Close;
    }
    if map.mode_simple_btn.contains(nx, ny) {
        return MenuHit::ModeSimple;
    }
    if map.mode_advanced_btn.contains(nx, ny) {
        return MenuHit::ModeAdvanced;
    }
    for (i, r) in map.tabs.iter().enumerate() {
        if r.contains(nx, ny) {
            return MenuHit::Tab(i);
        }
    }
    for r in &map.rows {
        if !r.full.contains(nx, ny) {
            continue;
        }
        if let Some(prev) = r.prev
            && prev.contains(nx, ny)
        {
            return MenuHit::RowPrev(r.slot);
        }
        if let Some(next) = r.next
            && next.contains(nx, ny)
        {
            return MenuHit::RowNext(r.slot);
        }
        if let Some(reset) = r.reset
            && reset.contains(nx, ny)
        {
            return MenuHit::RowReset(r.slot);
        }
        if let Some(slider) = r.slider
            && slider.contains(nx, ny)
        {
            return MenuHit::RowSlider(r.slot, slider.fraction_x(nx));
        }
        if let Some(vbox) = r.value_box
            && vbox.contains(nx, ny)
        {
            return MenuHit::RowValue(r.slot);
        }
        return MenuHit::RowBody(r.slot);
    }
    MenuHit::Panel
}

/// Maps a normalized cursor X onto a slider row's `[0..1]` fraction during drag,
/// even if the cursor drifts vertically outside the row while the button stays held.
pub fn slider_drag_fraction(slot: usize, nx: f32) -> Option<f32> {
    let guard = HIT_MAP.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.as_ref()?;
    let row = map.rows.iter().find(|r| r.slot == slot)?;
    Some(row.slider?.fraction_x(nx))
}

/// Continuous responsive scale keeping F10 sleek and unobtrusive (~60-64% height)
/// across 720p, 1080p, 1440p, ultrawide, and 4K displays.
pub fn responsive_scale(output_w: u32, output_h: u32) -> f32 {
    if output_w == 0 || output_h == 0 {
        return 1.0;
    }
    let target_h = output_h as f32 * 0.62;
    let target_w = output_w as f32 * 0.68;
    (target_h / DESIGN_H)
        .min(target_w / DESIGN_W)
        .clamp(0.55, 2.20)
}

/// Continuous responsive scale for the right-docked Simple F10 drawer across 720p–4K.
pub fn simple_scale(output_w: u32, output_h: u32) -> f32 {
    if output_w == 0 || output_h == 0 {
        return 1.0;
    }
    let target_h = output_h as f32 * 0.84;
    let target_w = output_w as f32 * 0.34;
    (target_h / SIMPLE_H)
        .min(target_w / SIMPLE_W)
        .clamp(0.55, 2.25)
}

/// Draws the single header `[Simple | Advanced]` segmented pill toggle and returns
/// `(simple_rect, advanced_rect)` in normalized coordinates.
#[allow(clippy::too_many_arguments)]
fn draw_mode_toggle(
    c: &mut Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    k: f32,
    simple_active: bool,
    hovered: Option<bool>,
    strings: &UiStrings,
    to_norm: &impl Fn(f32, f32, f32, f32) -> NormRect,
) -> (NormRect, NormRect) {
    const WELL: [u8; 3] = [8, 12, 23];
    const HOV: [u8; 3] = [27, 38, 64];
    const CYAN: [u8; 3] = [56, 189, 248];
    const PINK: [u8; 3] = [244, 114, 182];
    const FG: [u8; 3] = [241, 245, 249];
    const FG_MUTED: [u8; 3] = [148, 163, 184];
    const BORDER: [u8; 3] = [148, 163, 184];

    c.fill_rounded_rect(x * k, y * k, w * k, h * k, (h * 0.5) * k, WELL, 0.92);
    c.stroke_rounded_rect(x * k, y * k, w * k, h * k, (h * 0.5) * k, 1.0 * k, BORDER, BORDER, 0.28);

    let pad = 2.2;
    let half_w = (w - pad * 2.0) * 0.5;
    let inner_h = h - pad * 2.0;
    let sx = x + pad;
    let ax = sx + half_w;
    let iy = y + pad;
    let r = (inner_h * 0.5) * k;

    for (is_simple, bx, label) in [
        (true, sx, strings.mode_simple.as_str()),
        (false, ax, strings.mode_advanced.as_str()),
    ] {
        let active = simple_active == is_simple;
        let is_hov = hovered == Some(is_simple);
        if active {
            c.fill_rounded_rect(bx * k, iy * k, half_w * k, inner_h * k, r, CYAN, 0.22);
            c.stroke_rounded_rect(bx * k, iy * k, half_w * k, inner_h * k, r, 1.0 * k, CYAN, PINK, 0.85);
        } else if is_hov {
            c.fill_rounded_rect(bx * k, iy * k, half_w * k, inner_h * k, r, HOV, 0.78);
        }
        let fs = 9.8 * k;
        let weight = if active { 700 } else { 600 };
        let fit = Canvas::fit_text(Face::Ui, fs, weight, label, (half_w - 6.0) * k);
        let (_, th) = Canvas::measure(Face::Ui, fs, weight, &fit);
        c.text_ui(
            Face::Ui,
            (bx + half_w * 0.5) * k,
            iy * k + (inner_h * k - th) * 0.5 - 0.3 * k,
            fs,
            weight,
            if active || is_hov { FG } else { FG_MUTED },
            1.0,
            Align::Center,
            &fit,
        );
    }

    (to_norm(sx, y, half_w, h), to_norm(ax, y, half_w, h))
}

/// Renders `view` for swapchain resolution `(output_w, output_h)` and updates the
/// global normalized `MenuHitMap` when `publish_hits` is true.
pub(crate) fn render(view: &MenuView, output_w: u32, output_h: u32, publish_hits: bool) -> FloatingPicture {
    if view.simple_mode {
        return render_simple(view, output_w, output_h, publish_hits);
    }
    render_advanced(view, output_w, output_h, publish_hits)
}

/// Renders the sleek right-docked Neon Sunset Glass Simple F10 drawer (default mode).
fn render_simple(view: &MenuView, output_w: u32, output_h: u32, publish_hits: bool) -> FloatingPicture {
    let k = simple_scale(output_w, output_h);
    let pw = (SIMPLE_W * k).round().max(1.0) as u32;
    let ph = (SIMPLE_H * k).round().max(1.0) as u32;
    let pw = pw.min(output_w.max(1));
    let ph = ph.min(output_h.max(1));

    let inset = ((20.0 * output_h as f32 / 1080.0).round() as u32).clamp(10, 44);
    let ox = if super::simple_menu_dock_left() {
        inset as f32
    } else {
        output_w.saturating_sub(pw + inset) as f32
    };
    let oy = (output_h.saturating_sub(ph) / 2) as f32;
    let inv_w = 1.0 / (output_w.max(1) as f32);
    let inv_h = 1.0 / (output_h.max(1) as f32);

    let to_norm = |x: f32, y: f32, w: f32, h: f32| NormRect {
        x0: (ox + x * k) * inv_w,
        y0: (oy + y * k) * inv_h,
        x1: (ox + (x + w) * k) * inv_w,
        y1: (oy + (y + h) * k) * inv_h,
    };

    let strings = &view.strings;
    const BG_DARK: [u8; 3] = [10, 15, 27];
    const HEADER_BG: [u8; 3] = [13, 19, 34];
    const ROW_BG: [u8; 3] = [17, 25, 43];
    const ROW_HOVER: [u8; 3] = [25, 36, 61];
    const ROW_SEL: [u8; 3] = [22, 34, 60];
    const DESC_BG: [u8; 3] = [7, 11, 20];
    const POP_BG: [u8; 3] = [11, 17, 31];
    const CYAN: [u8; 3] = [56, 189, 248];
    const PINK: [u8; 3] = [244, 114, 182];
    const FG: [u8; 3] = [241, 245, 249];
    const FG_MUTED: [u8; 3] = [148, 163, 184];
    const FG_SUBTLE: [u8; 3] = [100, 116, 139];
    const OK: [u8; 3] = [52, 211, 153];
    const WARN: [u8; 3] = [251, 191, 36];
    const BORDER: [u8; 3] = [148, 163, 184];

    let mut c = Canvas::new(pw, ph);
    c.k = k;

    let r_outer = 12.0 * k;
    c.fill_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r_outer, BG_DARK, 0.93);
    c.radial_glow(pw as f32 * 0.90, ph as f32 * 0.05, 170.0 * k, PINK, 0.13, r_outer);
    c.radial_glow(pw as f32 * 0.10, ph as f32 * 0.95, 170.0 * k, CYAN, 0.09, r_outer);

    // Header band + top Neon Sunset accent bar
    c.fill_rounded_rect(1.0 * k, 1.0 * k, pw as f32 - 2.0 * k, 70.0 * k, 11.0 * k, HEADER_BG, 0.88);
    c.fill_rect(1.0 * k, 46.0 * k, pw as f32 - 2.0 * k, 25.0 * k, HEADER_BG, 0.88);
    c.fill_gradient_h(10.0 * k, 1.0 * k, pw as f32 - 20.0 * k, 2.6 * k, CYAN, PINK, 0.98);

    // Left: reMono micro-brand + bold "Graphics" title
    let pad = 16.0;
    let w_re = c.text_ui(Face::Ui, pad * k, 8.5 * k, 9.6 * k, 800, FG_MUTED, 1.0, Align::Left, "re");
    c.text_ui(Face::Ui, pad * k + (w_re - 3.0).max(0.0), 8.5 * k, 9.6 * k, 800, CYAN, 1.0, Align::Left, "Mono");
    c.text_ui(Face::Ui, pad * k, 20.5 * k, 20.5 * k, 800, FG, 1.0, Align::Left, &strings.header_graphics);

    // Right: Close X button + SINGLE [Simple | Advanced] pill toggle
    let close_sz = 23.0;
    let close_x = SIMPLE_W - pad - close_sz;
    let close_y = 18.0;
    let close_rect = to_norm(close_x, close_y, close_sz, close_sz);
    c.fill_rounded_rect(
        close_x * k,
        close_y * k,
        close_sz * k,
        close_sz * k,
        6.0 * k,
        if view.hovered_close { [225, 29, 72] } else { ROW_BG },
        if view.hovered_close { 0.92 } else { 0.85 },
    );
    c.stroke_rounded_rect(
        close_x * k,
        close_y * k,
        close_sz * k,
        close_sz * k,
        6.0 * k,
        1.0 * k,
        if view.hovered_close { [251, 113, 133] } else { BORDER },
        if view.hovered_close { [251, 113, 133] } else { BORDER },
        if view.hovered_close { 0.85 } else { 0.25 },
    );
    c.text_ui(Face::Ui, (close_x + close_sz * 0.5) * k, (close_y + 3.8) * k, 11.2 * k, 700, FG, 1.0, Align::Center, "X");

    let toggle_w = 148.0;
    let toggle_h = 24.0;
    let toggle_x = close_x - 8.0 - toggle_w;
    let toggle_y = 17.5;
    let (mode_simple_btn, mode_advanced_btn) = draw_mode_toggle(
        &mut c,
        toggle_x,
        toggle_y,
        toggle_w,
        toggle_h,
        k,
        true,
        view.hovered_mode_toggle,
        strings,
        &to_norm,
    );

    // Live telemetry strip (`3840x2160 · 60 Hz · 52 FPS · 19.2 ms`)
    let tele = view
        .live_telemetry
        .as_deref()
        .unwrap_or(view.profile_label.as_str());
    let tele_max = if view.restart_pending > 0 { SIMPLE_W - pad * 2.0 - 94.0 } else { SIMPLE_W - pad * 2.0 };
    let tele_fit = Canvas::fit_text(Face::Ui, 10.6 * k, 600, tele, tele_max * k);
    c.text_ui(Face::Ui, pad * k, 50.5 * k, 10.6 * k, 600, FG_MUTED, 1.0, Align::Left, &tele_fit);

    if view.restart_pending > 0 {
        let txt = format!("{} {}", strings.dot_restart, view.restart_pending);
        let rw = (Canvas::measure(Face::Ui, 9.0 * k, 700, &txt).0 / k + 14.0).max(74.0);
        c.pill(
            (SIMPLE_W - pad - rw) * k,
            49.0 * k,
            rw * k,
            16.5 * k,
            WARN,
            0.16,
            WARN,
            0.65,
            [253, 230, 138],
            9.0 * k,
            700,
            &txt,
        );
    }

    c.fill_rect(1.0 * k, 71.0 * k, pw as f32 - 2.0 * k, 1.0 * k, BORDER, 0.16);

    // 4-tab sleek navigation bar
    let tab_count = view.tabs.len().max(1);
    let tab_y = 78.0;
    let tab_h = 26.0;
    let nav_gap = 4.0;
    let avail_w = SIMPLE_W - pad * 2.0 - nav_gap * (tab_count.saturating_sub(1) as f32);
    let tab_w = avail_w / (tab_count as f32);
    let mut tab_hits = Vec::with_capacity(view.tabs.len());

    for (i, label) in view.tabs.iter().enumerate() {
        let tx = pad + i as f32 * (tab_w + nav_gap);
        tab_hits.push(to_norm(tx, tab_y, tab_w, tab_h));
        let is_active = i == view.active_tab;
        let is_hover = view.hovered_tab == Some(i);
        if is_active {
            c.fill_rounded_rect(tx * k, tab_y * k, tab_w * k, tab_h * k, 7.0 * k, CYAN, 0.16);
            c.stroke_rounded_rect(tx * k, tab_y * k, tab_w * k, tab_h * k, 7.0 * k, 1.0 * k, CYAN, PINK, 0.72);
            c.fill_gradient_h((tx + 8.0) * k, (tab_y + tab_h - 2.2) * k, (tab_w - 16.0) * k, 2.2 * k, CYAN, PINK, 0.96);
        } else if is_hover {
            c.fill_rounded_rect(tx * k, tab_y * k, tab_w * k, tab_h * k, 7.0 * k, ROW_HOVER, 0.78);
        } else {
            c.fill_rounded_rect(tx * k, tab_y * k, tab_w * k, tab_h * k, 7.0 * k, ROW_BG, 0.42);
        }
        let col = if is_active || is_hover { FG } else { FG_MUTED };
        let fs = 10.2 * k;
        let wt = if is_active { 700 } else { 600 };
        let fitted = Canvas::fit_text(Face::Ui, fs, wt, label, (tab_w - 6.0) * k);
        let (_, th) = Canvas::measure(Face::Ui, fs, wt, &fitted);
        c.text_ui(
            Face::Ui,
            (tx + tab_w * 0.5) * k,
            tab_y * k + (tab_h * k - th) * 0.5 - 0.3 * k,
            fs,
            wt,
            col,
            1.0,
            Align::Center,
            &fitted,
        );
    }

    // Option Rows Viewport (9 sleek rows)
    let list_x = pad;
    let list_y = 112.0;
    let has_scroll = view.total_rows > SIMPLE_VISIBLE_ROWS;
    let row_w = SIMPLE_W - pad * 2.0 - if has_scroll { 8.0 } else { 0.0 };
    let row_h = 40.0;
    let row_gap = 4.0;
    let list_h = SIMPLE_VISIBLE_ROWS as f32 * (row_h + row_gap) - row_gap;
    let list_area = to_norm(list_x, list_y, row_w + 8.0, list_h);

    let val_arrow_w = 22.0;
    let val_box_w = 132.0;
    let val_next_x = list_x + row_w - 8.0 - val_arrow_w;
    let val_box_x = val_next_x - 3.0 - val_box_w;
    let val_prev_x = val_box_x - 3.0 - val_arrow_w;
    let val_center_x = val_box_x + val_box_w * 0.5;

    let mut row_hits = Vec::with_capacity(view.rows.len());

    for (slot, row) in view.rows.iter().enumerate().take(SIMPLE_VISIBLE_ROWS) {
        let ry = list_y + slot as f32 * (row_h + row_gap);
        let is_sel = row.selected;
        let is_hov = view.dropdown.is_none() && view.hovered_row == Some(slot);
        let is_dd_anchor = view.dropdown.as_ref().is_some_and(|d| d.anchor_slot == slot);

        let bg_col = if is_sel || is_dd_anchor { ROW_SEL } else if is_hov { ROW_HOVER } else { ROW_BG };
        let bg_a = if is_sel || is_dd_anchor { 0.96 } else if is_hov { 0.88 } else { 0.64 };
        c.fill_rounded_rect(list_x * k, ry * k, row_w * k, row_h * k, 8.0 * k, bg_col, bg_a);
        if is_sel || is_dd_anchor {
            let (b_left, b_right) = if row.editing || is_dd_anchor { (WARN, PINK) } else { (CYAN, PINK) };
            c.stroke_rounded_rect(list_x * k, ry * k, row_w * k, row_h * k, 8.0 * k, 1.3 * k, b_left, b_right, 0.92);
            c.fill_rounded_rect((list_x + 2.0) * k, (ry + 7.0) * k, 2.6 * k, (row_h - 14.0) * k, 1.3 * k, b_left, 0.98);
        } else if is_hov {
            c.stroke_rounded_rect(list_x * k, ry * k, row_w * k, row_h * k, 8.0 * k, 1.0 * k, CYAN, CYAN, 0.34);
        } else {
            c.stroke_rounded_rect(list_x * k, ry * k, row_w * k, row_h * k, 8.0 * k, 0.9 * k, BORDER, BORDER, 0.10);
        }

        // Left: Setting Label + subtle apply-mode dot (`● Live` / `● Resets frame` / `● Restart`)
        let label_max_w = (val_prev_x - (list_x + 18.0)).max(110.0);
        let label_fit = Canvas::fit_text(Face::Ui, 12.0 * k, if is_sel { 700 } else { 600 }, &row.label, label_max_w * k);
        c.text_ui(
            Face::Ui,
            (list_x + 12.0) * k,
            (ry + 5.5) * k,
            12.0 * k,
            if is_sel { 700 } else { 600 },
            if is_sel { FG } else { [224, 232, 242] },
            1.0,
            Align::Left,
            &label_fit,
        );

        let (_, dot_col, dot_txt) = row.badge.colors();
        let dot_y = ry + 27.5;
        c.fill_circle((list_x + 15.0) * k, dot_y * k, (2.6 * k).max(1.8), dot_col, 0.95);
        let status_lbl = if row.modified_restart {
            format!("{} · {}", row.badge.dot_label(strings), strings.badge_saved)
        } else {
            row.badge.dot_label(strings).to_owned()
        };
        c.text_ui(
            Face::Ui,
            (list_x + 21.5) * k,
            (ry + 21.5) * k,
            9.2 * k,
            600,
            dot_txt,
            0.88,
            Align::Left,
            &status_lbl,
        );

        // Right: Interactive control (`< Value v >` / Slider / Action)
        let mut prev_rect = None;
        let mut next_rect = None;
        let mut value_box_rect = None;
        let mut slider_rect = None;
        let mut reset_rect = None;

        match &row.control {
            RowControl::Choice { value, editable } => {
                if *editable {
                    let arrow_col = if is_sel { PINK } else if is_hov { CYAN } else { FG_MUTED };
                    c.fill_rounded_rect(val_box_x * k, (ry + 7.0) * k, val_box_w * k, (row_h - 14.0) * k, 6.0 * k, BG_DARK, 0.62);
                    c.stroke_rounded_rect(
                        val_box_x * k,
                        (ry + 7.0) * k,
                        val_box_w * k,
                        (row_h - 14.0) * k,
                        6.0 * k,
                        0.9 * k,
                        if is_dd_anchor { CYAN } else { BORDER },
                        if is_dd_anchor { PINK } else { BORDER },
                        if is_dd_anchor { 0.88 } else { 0.22 },
                    );
                    if is_sel || is_hov || is_dd_anchor {
                        c.fill_rounded_rect(val_prev_x * k, (ry + 7.0) * k, val_arrow_w * k, (row_h - 14.0) * k, 5.0 * k, BG_DARK, 0.58);
                        c.fill_rounded_rect(val_next_x * k, (ry + 7.0) * k, val_arrow_w * k, (row_h - 14.0) * k, 5.0 * k, BG_DARK, 0.58);
                    }
                    let (_, ah) = Canvas::measure(Face::Ui, 11.5 * k, 700, "<");
                    let ay = ry * k + (row_h * k - ah) * 0.5 - 0.3 * k;
                    c.text_ui(Face::Ui, (val_prev_x + val_arrow_w * 0.5) * k, ay, 11.5 * k, 700, arrow_col, 1.0, Align::Center, "<");
                    c.text_ui(Face::Ui, (val_next_x + val_arrow_w * 0.5) * k, ay, 11.5 * k, 700, arrow_col, 1.0, Align::Center, ">");
                    let chev = if is_dd_anchor { "^" } else { "v" };
                    c.text_ui(
                        Face::Ui,
                        (val_box_x + val_box_w - 9.0) * k,
                        ry * k + (row_h * k - ah) * 0.5 - 0.3 * k,
                        8.8 * k,
                        700,
                        if is_dd_anchor { CYAN } else { FG_SUBTLE },
                        1.0,
                        Align::Center,
                        chev,
                    );
                    prev_rect = Some(to_norm(val_prev_x, ry + 4.0, val_arrow_w + 2.0, row_h - 8.0));
                    next_rect = Some(to_norm(val_next_x - 2.0, ry + 4.0, val_arrow_w + 2.0, row_h - 8.0));
                    value_box_rect = Some(to_norm(val_box_x, ry + 4.0, val_box_w, row_h - 8.0));
                }
                let val_col = if row.editing || !*editable {
                    WARN
                } else if is_sel || is_dd_anchor {
                    FG
                } else {
                    [203, 213, 225]
                };
                let max_val_w = if *editable { val_box_w - 20.0 } else { 170.0 };
                let val_fit = Canvas::fit_text(Face::Ui, 10.8 * k, 700, value, max_val_w * k);
                let (_, vh) = Canvas::measure(Face::Ui, 10.8 * k, 700, &val_fit);
                c.text_ui(
                    Face::Ui,
                    (val_center_x - if *editable { 4.5 } else { 0.0 }) * k,
                    ry * k + (row_h * k - vh) * 0.5 - 0.3 * k,
                    10.8 * k,
                    700,
                    val_col,
                    1.0,
                    Align::Center,
                    &val_fit,
                );
            }
            RowControl::Slider { value, fraction, can_reset } => {
                let sx = val_prev_x;
                let sw = 104.0;
                let sy = ry + row_h * 0.5;
                c.fill_rounded_rect(sx * k, (sy - 2.6) * k, sw * k, 5.2 * k, 2.6 * k, BG_DARK, 0.90);
                let frac = fraction.clamp(0.0, 1.0);
                if frac > 0.01 {
                    c.fill_rounded_gradient_h(sx * k, (sy - 2.6) * k, (sw * frac) * k, 5.2 * k, 2.6 * k, CYAN, PINK, 0.96);
                }
                c.fill_circle((sx + sw * frac) * k, sy * k, 5.6 * k, if is_sel { FG } else { CYAN }, 1.0);
                slider_rect = Some(to_norm(sx - 4.0, ry + 4.0, sw + 8.0, row_h - 8.0));

                let (_, vh) = Canvas::measure(Face::Ui, 10.6 * k, 700, value);
                c.text_ui(
                    Face::Ui,
                    (list_x + row_w - 10.0) * k,
                    ry * k + (row_h * k - vh) * 0.5 - 0.3 * k,
                    10.6 * k,
                    700,
                    if is_sel { CYAN } else { FG },
                    1.0,
                    Align::Right,
                    value,
                );
                if *can_reset {
                    reset_rect = Some(to_norm(list_x + row_w - 64.0, ry + 6.0, 56.0, row_h - 12.0));
                }
            }
            RowControl::Action { value, listening } => {
                let val_fit = Canvas::fit_text(Face::Ui, 10.8 * k, 700, value, 168.0 * k);
                let (_, vh) = Canvas::measure(Face::Ui, 10.8 * k, 700, &val_fit);
                let col = if *listening { PINK } else if is_sel { CYAN } else { [203, 213, 225] };
                c.text_ui(
                    Face::Ui,
                    (list_x + row_w - 12.0) * k,
                    ry * k + (row_h * k - vh) * 0.5 - 0.3 * k,
                    10.8 * k,
                    700,
                    col,
                    1.0,
                    Align::Right,
                    &val_fit,
                );
            }
        }

        row_hits.push(RowHit {
            slot,
            full: to_norm(list_x, ry, row_w, row_h),
            prev: prev_rect,
            next: next_rect,
            value_box: value_box_rect,
            slider: slider_rect,
            reset: reset_rect,
        });
    }

    if has_scroll {
        let sb_x = list_x + row_w + 4.0;
        let sb_w = 3.8;
        c.fill_rounded_rect(sb_x * k, list_y * k, sb_w * k, list_h * k, 1.9 * k, ROW_BG, 0.80);
        let frac_h = (SIMPLE_VISIBLE_ROWS as f32 / view.total_rows as f32).clamp(0.14, 1.0);
        let thumb_h = list_h * frac_h;
        let max_scroll = (view.total_rows - SIMPLE_VISIBLE_ROWS).max(1) as f32;
        let scroll_t = (view.scroll_top as f32 / max_scroll).clamp(0.0, 1.0);
        c.fill_rounded_rect(sb_x * k, (list_y + (list_h - thumb_h) * scroll_t) * k, sb_w * k, thumb_h * k, 1.9 * k, CYAN, 0.80);
    }

    // Bottom Description Glass Card (NO duplicate Advanced button!)
    let desc_x = pad;
    let desc_y = 514.0;
    let desc_w = SIMPLE_W - pad * 2.0;
    let desc_h = 108.0;
    c.fill_rounded_rect(desc_x * k, desc_y * k, desc_w * k, desc_h * k, 9.0 * k, DESC_BG, 0.90);
    c.stroke_rounded_rect(desc_x * k, desc_y * k, desc_w * k, desc_h * k, 9.0 * k, 1.0 * k, BORDER, BORDER, 0.18);
    c.fill_gradient_h((desc_x + 12.0) * k, desc_y * k, 76.0 * k, 2.0 * k, CYAN, PINK, 0.88);

    c.text_ui(Face::Ui, (desc_x + 12.0) * k, (desc_y + 9.0) * k, 11.8 * k, 700, CYAN, 1.0, Align::Left, &view.desc_title);
    let body_lines = Canvas::wrap_text(Face::Ui, 10.2 * k, 400, &view.desc_body, (desc_w - 24.0) * k, 3);
    for (idx, line) in body_lines.iter().enumerate() {
        c.text_ui(
            Face::Ui,
            (desc_x + 12.0) * k,
            (desc_y + 27.5 + idx as f32 * 14.0) * k,
            10.2 * k,
            400,
            [203, 213, 225],
            1.0,
            Align::Left,
            line,
        );
    }
    let eff_col = if view.effect_is_fixed { WARN } else if view.effect_is_now { OK } else { WARN };
    let eff_fit = Canvas::fit_text(Face::Ui, 9.8 * k, 600, &view.effect_text, (desc_w - 24.0) * k);
    c.text_ui(Face::Ui, (desc_x + 12.0) * k, (desc_y + 72.5) * k, 9.8 * k, 600, eff_col, 1.0, Align::Left, &eff_fit);
    if !view.status_line.is_empty() {
        let st_fit = Canvas::fit_text(Face::Ui, 9.4 * k, 400, &view.status_line, (desc_w - 24.0) * k);
        c.text_ui(Face::Ui, (desc_x + 12.0) * k, (desc_y + 88.0) * k, 9.4 * k, 400, FG_MUTED, 1.0, Align::Left, &st_fit);
    }

    // Minimal Footer Hotkey Bar
    let mut hx = pad;
    let hy = 634.0;
    for (cap, desc) in &view.hints {
        let cw = (Canvas::measure(Face::Ui, 9.2 * k, 700, cap).0 / k + 10.0).max(22.0);
        if hx + cw + 34.0 > SIMPLE_W - pad {
            break;
        }
        c.pill(hx * k, hy * k, cw * k, 18.0 * k, ROW_BG, 0.90, CYAN, 0.40, [186, 230, 253], 9.2 * k, 700, cap);
        hx += cw + 4.0;
        let dw = c.text_ui(Face::Ui, hx * k, (hy + 2.4) * k, 9.5 * k, 400, FG_MUTED, 1.0, Align::Left, desc) / k;
        hx += dw + 10.0;
    }

    // Optional Click-to-Open Dropdown Selector Popover
    let mut dropdown_box = None;
    let mut dropdown_items = Vec::new();
    if let Some(dd) = &view.dropdown
        && !dd.items.is_empty()
    {
        let visible_n = dd.items.len().min(DROPDOWN_MAX_VISIBLE);
        let item_h = 26.0;
        let item_gap = 2.0;
        let pad_dd = 6.0;
        let dd_w = 220.0f32.min(SIMPLE_W - 28.0);
        let dd_h = pad_dd * 2.0 + visible_n as f32 * item_h + (visible_n.saturating_sub(1) as f32) * item_gap;
        let dd_x = (SIMPLE_W - pad - dd_w).clamp(pad, SIMPLE_W - dd_w - pad);
        let anchor_ry = list_y + dd.anchor_slot.min(SIMPLE_VISIBLE_ROWS.saturating_sub(1)) as f32 * (row_h + row_gap);
        let dd_y = if anchor_ry + row_h + 4.0 + dd_h <= SIMPLE_H - 14.0 {
            anchor_ry + row_h + 4.0
        } else {
            (anchor_ry - dd_h - 4.0).max(list_y)
        };
        c.fill_rounded_rect((dd_x - 3.0) * k, (dd_y + 3.0) * k, (dd_w + 6.0) * k, (dd_h + 4.0) * k, 10.0 * k, [2, 5, 12], 0.76);
        c.fill_rounded_rect(dd_x * k, dd_y * k, dd_w * k, dd_h * k, 8.5 * k, POP_BG, 0.98);
        c.stroke_rounded_rect(dd_x * k, dd_y * k, dd_w * k, dd_h * k, 8.5 * k, 1.2 * k, CYAN, PINK, 0.88);
        c.fill_gradient_h((dd_x + 8.0) * k, (dd_y + 0.5) * k, (dd_w - 16.0) * k, 2.0 * k, CYAN, PINK, 0.95);

        let dd_scroll = dd.items.len() > DROPDOWN_MAX_VISIBLE;
        let item_w = dd_w - pad_dd * 2.0 - if dd_scroll { 8.0 } else { 0.0 };
        let start = dd.scroll_top.min(dd.items.len().saturating_sub(visible_n));
        for pos in 0..visible_n {
            let idx = start + pos;
            let iy = dd_y + pad_dd + pos as f32 * (item_h + item_gap);
            let ix = dd_x + pad_dd;
            let is_cur = idx == dd.selected_idx;
            let is_hov = dd.hovered_idx == Some(idx);
            if is_hov {
                c.fill_rounded_rect(ix * k, iy * k, item_w * k, item_h * k, 5.5 * k, ROW_HOVER, 0.95);
                c.stroke_rounded_rect(ix * k, iy * k, item_w * k, item_h * k, 5.5 * k, 0.9 * k, CYAN, CYAN, 0.55);
            } else if is_cur {
                c.fill_rounded_rect(ix * k, iy * k, item_w * k, item_h * k, 5.5 * k, CYAN, 0.16);
                c.stroke_rounded_rect(ix * k, iy * k, item_w * k, item_h * k, 5.5 * k, 0.9 * k, CYAN, PINK, 0.65);
            }
            if is_cur {
                c.fill_circle((ix + 10.0) * k, (iy + item_h * 0.5) * k, 3.0 * k, CYAN, 1.0);
            }
            let fit = Canvas::fit_text(Face::Ui, 10.6 * k, if is_cur || is_hov { 700 } else { 600 }, &dd.items[idx], (item_w - 26.0) * k);
            let (_, th) = Canvas::measure(Face::Ui, 10.6 * k, if is_cur || is_hov { 700 } else { 600 }, &fit);
            c.text_ui(
                Face::Ui,
                (ix + 18.0) * k,
                iy * k + (item_h * k - th) * 0.5 - 0.3 * k,
                10.6 * k,
                if is_cur || is_hov { 700 } else { 600 },
                if is_cur { CYAN } else if is_hov { FG } else { [218, 226, 238] },
                1.0,
                Align::Left,
                &fit,
            );
            dropdown_items.push((idx, to_norm(ix, iy, item_w, item_h)));
        }
        dropdown_box = Some(to_norm(dd_x, dd_y, dd_w, dd_h));
    }

    c.stroke_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r_outer, (1.1 * k).max(1.0), BORDER, BORDER, 0.28);

    if publish_hits {
        *HIT_MAP.lock().unwrap_or_else(|e| e.into_inner()) = Some(MenuHitMap {
            panel: to_norm(0.0, 0.0, SIMPLE_W, SIMPLE_H),
            close_btn: close_rect,
            mode_simple_btn,
            mode_advanced_btn,
            tabs: tab_hits,
            list_area,
            rows: row_hits,
            dropdown_box,
            dropdown_items,
        });
    }

    c.into_floating()
}

/// Renders the full centered 9-tab Advanced F10 panel with the same single header `[Simple | Advanced]` pill.
fn render_advanced(view: &MenuView, output_w: u32, output_h: u32, publish_hits: bool) -> FloatingPicture {
    let k = responsive_scale(output_w, output_h);
    let pw = (DESIGN_W * k).round().max(1.0) as u32;
    let ph = (DESIGN_H * k).round().max(1.0) as u32;
    let pw = pw.min(output_w.max(1));
    let ph = ph.min(output_h.max(1));

    let ox = ((output_w.saturating_sub(pw)) / 2) as f32;
    let oy = ((output_h.saturating_sub(ph)) / 2) as f32;
    let inv_w = 1.0 / (output_w.max(1) as f32);
    let inv_h = 1.0 / (output_h.max(1) as f32);

    let to_norm = |x: f32, y: f32, w: f32, h: f32| NormRect {
        x0: (ox + x * k) * inv_w,
        y0: (oy + y * k) * inv_h,
        x1: (ox + (x + w) * k) * inv_w,
        y1: (oy + (y + h) * k) * inv_h,
    };

    let strings = &view.strings;

    // Palette — matching reMono Launcher Neon Sunset Glass
    const BG_DARK: [u8; 3] = [10, 15, 27];
    const HEADER_BG: [u8; 3] = [13, 19, 34];
    const NAV_BG: [u8; 3] = [8, 12, 22];
    const ROW_BG: [u8; 3] = [19, 27, 46];
    const ROW_HOVER: [u8; 3] = [27, 38, 64];
    const ROW_SEL: [u8; 3] = [24, 36, 62];
    const DESC_BG: [u8; 3] = [7, 11, 20];
    const POP_BG: [u8; 3] = [11, 17, 31];
    const CYAN: [u8; 3] = [56, 189, 248];
    const PINK: [u8; 3] = [244, 114, 182];
    const FG: [u8; 3] = [241, 245, 249];
    const FG_MUTED: [u8; 3] = [148, 163, 184];
    const FG_SUBTLE: [u8; 3] = [100, 116, 139];
    const OK: [u8; 3] = [52, 211, 153];
    const WARN: [u8; 3] = [251, 191, 36];
    const BORDER: [u8; 3] = [148, 163, 184];

    let mut c = Canvas::new(pw, ph);
    c.k = k;

    let r_outer = 11.0 * k;
    // 1. Main glass window body + subtle ambient Neon Sunset corner accents
    c.fill_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r_outer, BG_DARK, 0.94);
    c.radial_glow(pw as f32 * 0.93, ph as f32 * 0.06, 220.0 * k, CYAN, 0.10, r_outer);
    c.radial_glow(pw as f32 * 0.07, ph as f32 * 0.94, 210.0 * k, PINK, 0.08, r_outer);

    // Header band background
    c.fill_rounded_rect(1.0 * k, 1.0 * k, pw as f32 - 2.0 * k, 50.0 * k, 10.0 * k, HEADER_BG, 0.90);
    c.fill_rect(1.0 * k, 32.0 * k, pw as f32 - 2.0 * k, 19.0 * k, HEADER_BG, 0.90);
    // Top Neon Sunset accent gradient bar
    c.fill_gradient_h(8.0 * k, 1.0 * k, pw as f32 - 16.0 * k, 2.5 * k, CYAN, PINK, 0.98);

    // 2. Header branding (left)
    let w_re = c.text_ui(Face::Ui, 18.0 * k, 8.0 * k, 19.0 * k, 800, FG, 1.0, Align::Left, "re");
    let mono_x = 18.0 * k + (w_re - 4.0).max(0.0);
    let w_mono = c.text_ui(Face::Ui, mono_x, 8.0 * k, 19.0 * k, 800, CYAN, 1.0, Align::Left, "Mono");
    let badge_x = mono_x + (w_mono - 4.0).max(0.0) + 9.0 * k;
    c.pill(badge_x, 12.0 * k, 56.0 * k, 16.0 * k, PINK, 0.16, PINK, 0.65, [251, 207, 232], 8.8 * k, 700, "F10 MENU");
    c.text_ui(
        Face::Ui,
        18.0 * k,
        31.5 * k,
        10.5 * k,
        400,
        FG_MUTED,
        1.0,
        Align::Left,
        &view.profile_label,
    );

    // Header right: close button + render pipeline pills + pending restart count
    let close_x = DESIGN_W - 38.0;
    let close_y = 13.0;
    let close_sz = 24.0;
    let close_rect = to_norm(close_x, close_y, close_sz, close_sz);
    c.fill_rounded_rect(
        close_x * k,
        close_y * k,
        close_sz * k,
        close_sz * k,
        6.0 * k,
        if view.hovered_close { [225, 29, 72] } else { ROW_BG },
        if view.hovered_close { 0.92 } else { 0.85 },
    );
    c.stroke_rounded_rect(
        close_x * k,
        close_y * k,
        close_sz * k,
        close_sz * k,
        6.0 * k,
        1.0 * k,
        if view.hovered_close { [251, 113, 133] } else { BORDER },
        if view.hovered_close { [251, 113, 133] } else { BORDER },
        if view.hovered_close { 0.85 } else { 0.28 },
    );
    c.text_ui(
        Face::Ui,
        (close_x + close_sz * 0.5) * k,
        (close_y + 4.0) * k,
        11.5 * k,
        700,
        FG,
        1.0,
        Align::Center,
        "X",
    );

    // Single [Simple | Advanced] pill toggle in Advanced header (right beside Close X)
    let mode_w = 148.0;
    let mode_h = 24.0;
    let mode_x = close_x - 10.0 - mode_w;
    let mode_y = 13.0;
    let (mode_simple_btn, mode_advanced_btn) = draw_mode_toggle(
        &mut c,
        mode_x,
        mode_y,
        mode_w,
        mode_h,
        k,
        false,
        view.hovered_mode_toggle,
        strings,
        &to_norm,
    );

    // Pipeline pills (right-aligned before Mode toggle)
    let mut rx = mode_x - 12.0;
    if let Some(out_s) = &view.pipeline_output {
        let w = (Canvas::measure(Face::Ui, 9.8 * k, 700, out_s).0 / k + 14.0).max(60.0);
        rx -= w;
        c.pill(rx * k, 10.0 * k, w * k, 18.0 * k, WARN, 0.14, WARN, 0.55, [253, 230, 138], 9.8 * k, 700, out_s);
        if let Some(up_s) = &view.pipeline_upscaler {
            rx -= 12.0;
            c.text_ui(Face::Ui, (rx + 6.0) * k, 12.0 * k, 9.8 * k, 600, FG_SUBTLE, 1.0, Align::Center, ">");
            let uw = (Canvas::measure(Face::Ui, 9.8 * k, 700, up_s).0 / k + 14.0).max(54.0);
            rx -= uw;
            c.pill(rx * k, 10.0 * k, uw * k, 18.0 * k, CYAN, 0.16, CYAN, 0.65, [186, 230, 253], 9.8 * k, 700, up_s);
        }
        if let Some(ren_s) = &view.pipeline_render {
            rx -= 12.0;
            c.text_ui(Face::Ui, (rx + 6.0) * k, 12.0 * k, 9.8 * k, 600, FG_SUBTLE, 1.0, Align::Center, ">");
            let rw = (Canvas::measure(Face::Ui, 9.8 * k, 700, ren_s).0 / k + 14.0).max(60.0);
            rx -= rw;
            c.pill(rx * k, 10.0 * k, rw * k, 18.0 * k, ROW_BG, 0.90, BORDER, 0.35, FG, 9.8 * k, 700, ren_s);
        }
    }
    if view.restart_pending > 0 {
        let txt = format!("{} {}", strings.restart_pending_prefix, view.restart_pending);
        let rw = (Canvas::measure(Face::Ui, 9.2 * k, 700, &txt).0 / k + 16.0).max(106.0);
        let px = mode_x - 12.0 - rw;
        c.pill(px * k, 31.0 * k, rw * k, 16.0 * k, WARN, 0.16, WARN, 0.65, [253, 230, 138], 9.2 * k, 700, &txt);
    }

    // Divider below header
    c.fill_rect(1.0 * k, 51.0 * k, pw as f32 - 2.0 * k, 1.0 * k, BORDER, 0.18);

    // 3. Top Horizontal Category Navigation Bar
    c.fill_rect(1.0 * k, 52.0 * k, pw as f32 - 2.0 * k, 38.0 * k, NAV_BG, 0.95);
    c.fill_rect(1.0 * k, 90.0 * k, pw as f32 - 2.0 * k, 1.0 * k, BORDER, 0.18);

    let tab_count = view.tabs.len().max(1);
    let nav_pad_x = 16.0;
    let nav_gap = 4.5;
    let avail_w = DESIGN_W - 2.0 * nav_pad_x - nav_gap * (tab_count.saturating_sub(1) as f32);
    let tab_w = avail_w / (tab_count as f32);
    let tab_y = 58.0;
    let tab_h = 26.0;
    let mut tab_hits = Vec::with_capacity(view.tabs.len());

    for (i, label) in view.tabs.iter().enumerate() {
        let tx = nav_pad_x + i as f32 * (tab_w + nav_gap);
        tab_hits.push(to_norm(tx, tab_y, tab_w, tab_h));
        let is_active = i == view.active_tab;
        let is_hover = view.hovered_tab == Some(i);
        if is_active {
            c.fill_rounded_rect(tx * k, tab_y * k, tab_w * k, tab_h * k, 7.0 * k, CYAN, 0.15);
            c.stroke_rounded_rect(tx * k, tab_y * k, tab_w * k, tab_h * k, 7.0 * k, 1.1 * k, CYAN, PINK, 0.72);
            c.fill_gradient_h((tx + 9.0) * k, (tab_y + tab_h - 2.2) * k, (tab_w - 18.0) * k, 2.2 * k, CYAN, PINK, 0.95);
        } else if is_hover {
            c.fill_rounded_rect(tx * k, tab_y * k, tab_w * k, tab_h * k, 7.0 * k, ROW_HOVER, 0.78);
            c.stroke_rounded_rect(tx * k, tab_y * k, tab_w * k, tab_h * k, 7.0 * k, 1.0 * k, BORDER, BORDER, 0.30);
        } else {
            c.fill_rounded_rect(tx * k, tab_y * k, tab_w * k, tab_h * k, 7.0 * k, ROW_BG, 0.45);
        }
        let col = if is_active || is_hover { FG } else { FG_MUTED };
        let fitted = Canvas::fit_text(Face::Ui, 10.5 * k, if is_active { 700 } else { 600 }, label, (tab_w - 8.0) * k);
        let (_, th) = Canvas::measure(Face::Ui, 10.5 * k, if is_active { 700 } else { 600 }, &fitted);
        c.text_ui(
            Face::Ui,
            (tx + tab_w * 0.5) * k,
            tab_y * k + (tab_h * k - th) * 0.5 - 0.5 * k,
            10.5 * k,
            if is_active { 700 } else { 600 },
            col,
            1.0,
            Align::Center,
            &fitted,
        );
    }

    // 4. Category Subheader
    let cat_w = c.text_ui(
        Face::Ui,
        18.0 * k,
        98.0 * k,
        12.5 * k,
        800,
        FG,
        1.0,
        Align::Left,
        &view.category_title,
    );
    let sub_x = 18.0 * k + (cat_w - 4.0).max(0.0) + 10.0 * k;
    let sub_fit = Canvas::fit_text(Face::Ui, 10.5 * k, 400, &view.category_subtitle, (DESIGN_W - 76.0) * k - sub_x);
    c.text_ui(
        Face::Ui,
        sub_x,
        99.5 * k,
        10.5 * k,
        400,
        FG_MUTED,
        1.0,
        Align::Left,
        &sub_fit,
    );
    let counter = if view.total_rows > 0 {
        format!("{} / {}", view.cursor_index + 1, view.total_rows)
    } else {
        "0 / 0".to_owned()
    };
    c.text_ui(
        Face::Names,
        (DESIGN_W - 20.0) * k,
        98.5 * k,
        11.2 * k,
        600,
        FG_MUTED,
        1.0,
        Align::Right,
        &counter,
    );

    // 5. Scrollable Option Rows Viewport
    let list_x = 16.0;
    let list_y = 120.0;
    let row_w = 876.0;
    let row_h = 32.0;
    let row_gap = 3.5;
    let list_h = VISIBLE_ROWS as f32 * (row_h + row_gap) - row_gap;
    let list_area = to_norm(list_x, list_y, row_w + 12.0, list_h);

    // Value column coordinates (shared with dropdown anchor)
    let val_prev_x = 344.0;
    let val_next_x = 646.0;
    let val_arrow_w = 28.0;
    let val_box_x = val_prev_x + val_arrow_w + 4.0;
    let val_box_w = val_next_x - val_box_x - 4.0;
    let val_center_x = val_box_x + val_box_w * 0.5;

    let mut row_hits = Vec::with_capacity(view.rows.len());

    for (slot, row) in view.rows.iter().enumerate().take(VISIBLE_ROWS) {
        let ry = list_y + slot as f32 * (row_h + row_gap);
        let is_sel = row.selected;
        let is_hov = view.dropdown.is_none() && view.hovered_row == Some(slot);
        let is_dd_anchor = view.dropdown.as_ref().is_some_and(|d| d.anchor_slot == slot);

        // Row rounded glass card
        let bg_col = if is_sel || is_dd_anchor { ROW_SEL } else if is_hov { ROW_HOVER } else { ROW_BG };
        let bg_a = if is_sel || is_dd_anchor { 0.96 } else if is_hov { 0.90 } else { 0.72 };
        c.fill_rounded_rect(list_x * k, ry * k, row_w * k, row_h * k, 7.5 * k, bg_col, bg_a);
        if is_sel || is_dd_anchor {
            let (b_left, b_right) = if row.editing || is_dd_anchor { (WARN, PINK) } else { (PINK, CYAN) };
            c.stroke_rounded_rect(list_x * k, ry * k, row_w * k, row_h * k, 7.5 * k, 1.3 * k, b_left, b_right, 0.92);
            c.fill_rounded_rect((list_x + 2.0) * k, (ry + 5.5) * k, 2.5 * k, (row_h - 11.0) * k, 1.2 * k, b_left, 0.98);
        } else if is_hov {
            c.stroke_rounded_rect(list_x * k, ry * k, row_w * k, row_h * k, 7.5 * k, 1.0 * k, CYAN, CYAN, 0.36);
        } else {
            c.stroke_rounded_rect(list_x * k, ry * k, row_w * k, row_h * k, 7.5 * k, 1.0 * k, BORDER, BORDER, 0.12);
        }

        // Option Label (left)
        let label_fit = Canvas::fit_text(Face::Ui, 11.5 * k, if is_sel { 700 } else { 600 }, &row.label, 308.0 * k);
        let (_, lh) = Canvas::measure(Face::Ui, 11.5 * k, if is_sel { 700 } else { 600 }, &label_fit);
        c.text_ui(
            Face::Ui,
            (list_x + 12.0) * k,
            ry * k + (row_h * k - lh) * 0.5 - 0.3 * k,
            11.5 * k,
            if is_sel { 700 } else { 600 },
            if is_sel { FG } else { [218, 226, 238] },
            1.0,
            Align::Left,
            &label_fit,
        );

        // Value / Interactive Widget (center)
        let mut prev_rect = None;
        let mut next_rect = None;
        let mut value_box_rect = None;
        let mut slider_rect = None;
        let mut reset_rect = None;

        match &row.control {
            RowControl::Choice { value, editable } => {
                if *editable {
                    let arrow_col = if is_sel { PINK } else if is_hov { CYAN } else { FG_MUTED };
                    if is_sel || is_hov || is_dd_anchor {
                        c.fill_rounded_rect(val_prev_x * k, (ry + 4.0) * k, val_arrow_w * k, (row_h - 8.0) * k, 5.0 * k, BG_DARK, 0.62);
                        c.fill_rounded_rect(val_next_x * k, (ry + 4.0) * k, val_arrow_w * k, (row_h - 8.0) * k, 5.0 * k, BG_DARK, 0.62);
                        c.fill_rounded_rect(val_box_x * k, (ry + 4.0) * k, val_box_w * k, (row_h - 8.0) * k, 5.0 * k, BG_DARK, 0.50);
                        c.stroke_rounded_rect(
                            val_box_x * k,
                            (ry + 4.0) * k,
                            val_box_w * k,
                            (row_h - 8.0) * k,
                            5.0 * k,
                            0.9 * k,
                            if is_dd_anchor { CYAN } else { BORDER },
                            if is_dd_anchor { PINK } else { BORDER },
                            if is_dd_anchor { 0.85 } else { 0.22 },
                        );
                    }
                    let (_, ah) = Canvas::measure(Face::Ui, 11.8 * k, 700, "<");
                    let ay = ry * k + (row_h * k - ah) * 0.5 - 0.3 * k;
                    c.text_ui(Face::Ui, (val_prev_x + val_arrow_w * 0.5) * k, ay, 11.8 * k, 700, arrow_col, 1.0, Align::Center, "<");
                    c.text_ui(Face::Ui, (val_next_x + val_arrow_w * 0.5) * k, ay, 11.8 * k, 700, arrow_col, 1.0, Align::Center, ">");
                    // Subtle dropdown chevron inside value pill
                    let chev = if is_dd_anchor { "^" } else { "v" };
                    c.text_ui(
                        Face::Ui,
                        (val_box_x + val_box_w - 11.0) * k,
                        ry * k + (row_h * k - ah) * 0.5 - 0.3 * k,
                        9.5 * k,
                        700,
                        if is_dd_anchor { CYAN } else { FG_SUBTLE },
                        1.0,
                        Align::Center,
                        chev,
                    );
                    prev_rect = Some(to_norm(val_prev_x, ry + 2.0, val_arrow_w + 3.0, row_h - 4.0));
                    next_rect = Some(to_norm(val_next_x - 3.0, ry + 2.0, val_arrow_w + 3.0, row_h - 4.0));
                    value_box_rect = Some(to_norm(val_box_x, ry + 2.0, val_box_w, row_h - 4.0));
                }
                let val_col = if row.editing || !*editable {
                    WARN
                } else if is_sel || is_dd_anchor {
                    FG
                } else {
                    [203, 213, 225]
                };
                let max_val_w = if *editable { val_box_w - 24.0 } else { 290.0 };
                let val_fit = Canvas::fit_text(Face::Ui, 11.2 * k, 700, value, max_val_w * k);
                let (_, vh) = Canvas::measure(Face::Ui, 11.2 * k, 700, &val_fit);
                c.text_ui(
                    Face::Ui,
                    (val_center_x - if *editable { 5.0 } else { 0.0 }) * k,
                    ry * k + (row_h * k - vh) * 0.5 - 0.3 * k,
                    11.2 * k,
                    700,
                    val_col,
                    1.0,
                    Align::Center,
                    &val_fit,
                );
            }
            RowControl::Slider { value, fraction, can_reset } => {
                let (_, vh) = Canvas::measure(Face::Ui, 11.0 * k, 700, value);
                c.text_ui(
                    Face::Ui,
                    val_prev_x * k,
                    ry * k + (row_h * k - vh) * 0.5 - 0.3 * k,
                    11.0 * k,
                    700,
                    if is_sel { CYAN } else { FG },
                    1.0,
                    Align::Left,
                    value,
                );
                let sx = 416.0;
                let sw = 194.0;
                let sy = ry + row_h * 0.5;
                c.fill_rounded_rect(sx * k, (sy - 2.6) * k, sw * k, 5.2 * k, 2.6 * k, BG_DARK, 0.90);
                let frac = fraction.clamp(0.0, 1.0);
                if frac > 0.01 {
                    c.fill_gradient_h(sx * k, (sy - 2.6) * k, (sw * frac) * k, 5.2 * k, CYAN, PINK, 0.95);
                }
                let thumb_x = (sx + sw * frac) * k;
                c.fill_circle(thumb_x, sy * k, 6.2 * k, if is_sel { FG } else { CYAN }, 1.0);
                slider_rect = Some(to_norm(sx - 5.0, ry + 2.0, sw + 10.0, row_h - 4.0));

                let rx_btn = 622.0;
                let rw_btn = 52.0;
                c.pill(
                    rx_btn * k,
                    (ry + 6.5) * k,
                    rw_btn * k,
                    19.0 * k,
                    ROW_BG,
                    0.85,
                    if *can_reset { BORDER } else { FG_SUBTLE },
                    if *can_reset { 0.45 } else { 0.20 },
                    if *can_reset { FG } else { FG_SUBTLE },
                    9.5 * k,
                    600,
                    &strings.reset_btn,
                );
                reset_rect = Some(to_norm(rx_btn, ry + 4.0, rw_btn, row_h - 8.0));
            }
            RowControl::Action { value, listening } => {
                let val_fit = Canvas::fit_text(Face::Ui, 11.2 * k, 700, value, 300.0 * k);
                let (_, vh) = Canvas::measure(Face::Ui, 11.2 * k, 700, &val_fit);
                let col = if *listening { PINK } else if is_sel { CYAN } else { [203, 213, 225] };
                c.text_ui(
                    Face::Ui,
                    val_center_x * k,
                    ry * k + (row_h * k - vh) * 0.5 - 0.3 * k,
                    11.2 * k,
                    700,
                    col,
                    1.0,
                    Align::Center,
                    &val_fit,
                );
            }
        }

        // Right-side badges: optional UNTESTED pill + Status pill
        let badge_w = 72.0;
        let badge_h = 18.5;
        let badge_y = ry + (row_h - badge_h) * 0.5;
        let badge_x = list_x + row_w - badge_w - 10.0;
        let (bfill, bborder, btext) = row.badge.colors();
        c.pill(
            badge_x * k,
            badge_y * k,
            badge_w * k,
            badge_h * k,
            bfill,
            0.16,
            bborder,
            0.68,
            btext,
            8.8 * k,
            700,
            row.badge.label(strings),
        );

        if row.untested {
            let ulbl = &strings.badge_untested;
            let uw = (Canvas::measure(Face::Ui, 8.4 * k, 700, ulbl).0 / k + 14.0).max(66.0);
            let ux = badge_x - uw - 6.0;
            c.pill(
                ux * k,
                badge_y * k,
                uw * k,
                badge_h * k,
                [168, 85, 247],
                0.20,
                [216, 180, 254],
                0.72,
                [243, 232, 255],
                8.4 * k,
                700,
                ulbl,
            );
        } else if row.modified_restart {
            let mlbl = &strings.badge_saved;
            let mw = (Canvas::measure(Face::Ui, 8.4 * k, 700, mlbl).0 / k + 14.0).max(52.0);
            let mx = badge_x - mw - 6.0;
            c.pill(
                mx * k,
                badge_y * k,
                mw * k,
                badge_h * k,
                WARN,
                0.14,
                WARN,
                0.55,
                [253, 230, 138],
                8.4 * k,
                700,
                mlbl,
            );
        }

        row_hits.push(RowHit {
            slot,
            full: to_norm(list_x, ry, row_w, row_h),
            prev: prev_rect,
            next: next_rect,
            value_box: value_box_rect,
            slider: slider_rect,
            reset: reset_rect,
        });
    }

    // Sleek vertical scrollbar indicator when category has more rows than VISIBLE_ROWS
    if view.total_rows > VISIBLE_ROWS {
        let sb_x = list_x + row_w + 6.0;
        let sb_w = 4.2;
        c.fill_rounded_rect(sb_x * k, list_y * k, sb_w * k, list_h * k, 2.1 * k, ROW_BG, 0.85);
        let frac_h = (VISIBLE_ROWS as f32 / view.total_rows as f32).clamp(0.12, 1.0);
        let thumb_h = list_h * frac_h;
        let max_scroll = (view.total_rows - VISIBLE_ROWS).max(1) as f32;
        let scroll_t = (view.scroll_top as f32 / max_scroll).clamp(0.0, 1.0);
        let thumb_y = list_y + (list_h - thumb_h) * scroll_t;
        c.fill_rounded_rect(sb_x * k, thumb_y * k, sb_w * k, thumb_h * k, 2.1 * k, CYAN, 0.78);
    }

    // 6. Bottom Description Glass Card
    let desc_x = 16.0;
    let desc_y = 409.0;
    let desc_w = DESIGN_W - 32.0;
    let desc_h = 86.0;
    c.fill_rounded_rect(desc_x * k, desc_y * k, desc_w * k, desc_h * k, 8.5 * k, DESC_BG, 0.88);
    c.stroke_rounded_rect(desc_x * k, desc_y * k, desc_w * k, desc_h * k, 8.5 * k, 1.0 * k, BORDER, BORDER, 0.18);
    c.fill_gradient_h((desc_x + 12.0) * k, desc_y * k, 90.0 * k, 1.8 * k, CYAN, PINK, 0.85);

    let title_w = c.text_ui(
        Face::Ui,
        (desc_x + 13.0) * k,
        (desc_y + 8.0) * k,
        11.8 * k,
        700,
        CYAN,
        1.0,
        Align::Left,
        &view.desc_title,
    );
    if view.desc_untested {
        let dlbl = &strings.desc_untested_pill;
        let dw = (Canvas::measure(Face::Ui, 8.5 * k, 700, dlbl).0 / k + 16.0).max(146.0);
        c.pill(
            (desc_x + 13.0) * k + title_w + 8.0 * k,
            (desc_y + 8.0) * k,
            dw * k,
            15.5 * k,
            [168, 85, 247],
            0.20,
            [216, 180, 254],
            0.65,
            [243, 232, 255],
            8.5 * k,
            700,
            dlbl,
        );
    }

    let body_lines = Canvas::wrap_text(Face::Ui, 10.5 * k, 400, &view.desc_body, (desc_w - 26.0) * k, 2);
    for (idx, line) in body_lines.iter().enumerate() {
        c.text_ui(
            Face::Ui,
            (desc_x + 13.0) * k,
            (desc_y + 26.5 + idx as f32 * 14.5) * k,
            10.5 * k,
            400,
            [203, 213, 225],
            1.0,
            Align::Left,
            line,
        );
    }

    let eff_col = if view.effect_is_fixed {
        WARN
    } else if view.effect_is_now {
        OK
    } else {
        WARN
    };
    let eff_fit = Canvas::fit_text(Face::Ui, 10.2 * k, 600, &view.effect_text, (desc_w - 26.0) * k);
    c.text_ui(
        Face::Ui,
        (desc_x + 13.0) * k,
        (desc_y + 56.5) * k,
        10.2 * k,
        600,
        eff_col,
        1.0,
        Align::Left,
        &eff_fit,
    );

    if !view.status_line.is_empty() {
        let st_fit = Canvas::fit_text(Face::Ui, 9.8 * k, 400, &view.status_line, (desc_w - 26.0) * k);
        c.text_ui(
            Face::Ui,
            (desc_x + 13.0) * k,
            (desc_y + 70.5) * k,
            9.8 * k,
            400,
            FG_MUTED,
            1.0,
            Align::Left,
            &st_fit,
        );
    }

    // 7. Footer Control Bar (compact keycap pills + mouse guide)
    let mut hx = 18.0;
    let hy = 502.5;
    for (cap, desc) in &view.hints {
        let cw = (Canvas::measure(Face::Ui, 9.5 * k, 700, cap).0 / k + 12.0).max(28.0);
        c.pill(hx * k, hy * k, cw * k, 18.5 * k, ROW_BG, 0.90, CYAN, 0.42, [186, 230, 253], 9.5 * k, 700, cap);
        hx += cw + 5.0;
        let dw = c.text_ui(
            Face::Ui,
            hx * k,
            (hy + 2.5) * k,
            10.0 * k,
            400,
            FG_MUTED,
            1.0,
            Align::Left,
            desc,
        ) / k;
        hx += dw + 12.0;
        if hx > DESIGN_W - 44.0 {
            break;
        }
    }

    // 8. Optional Click-to-Open Dropdown Selector Popover (rendered on top of rows/description)
    let mut dropdown_box = None;
    let mut dropdown_items = Vec::new();
    if let Some(dd) = &view.dropdown
        && !dd.items.is_empty()
    {
        let visible_n = dd.items.len().min(DROPDOWN_MAX_VISIBLE);
        let item_h = 25.0;
        let item_gap = 2.0;
        let pad_dd = 6.0;
        let dd_w = (val_box_w + 26.0).max(240.0);
        let dd_h = pad_dd * 2.0 + visible_n as f32 * item_h + (visible_n.saturating_sub(1) as f32) * item_gap;
        let dd_x = (val_box_x - 13.0).clamp(16.0, DESIGN_W - dd_w - 16.0);
        let anchor_ry = list_y + dd.anchor_slot.min(VISIBLE_ROWS.saturating_sub(1)) as f32 * (row_h + row_gap);
        // Open downward by default; flip upward if it would clip near the footer
        let dd_y = if anchor_ry + row_h + 4.0 + dd_h <= DESIGN_H - 12.0 {
            anchor_ry + row_h + 4.0
        } else {
            (anchor_ry - dd_h - 4.0).max(list_y)
        };

        // Soft drop shadow backdrop
        c.fill_rounded_rect((dd_x - 3.0) * k, (dd_y + 3.0) * k, (dd_w + 6.0) * k, (dd_h + 4.0) * k, 10.0 * k, [2, 5, 12], 0.72);
        // Frosted popover card
        c.fill_rounded_rect(dd_x * k, dd_y * k, dd_w * k, dd_h * k, 8.5 * k, POP_BG, 0.98);
        c.stroke_rounded_rect(dd_x * k, dd_y * k, dd_w * k, dd_h * k, 8.5 * k, 1.2 * k, CYAN, PINK, 0.85);
        c.fill_gradient_h((dd_x + 8.0) * k, (dd_y + 0.5) * k, (dd_w - 16.0) * k, 2.0 * k, CYAN, PINK, 0.95);

        let has_scroll = dd.items.len() > DROPDOWN_MAX_VISIBLE;
        let item_w = dd_w - pad_dd * 2.0 - if has_scroll { 8.0 } else { 0.0 };
        let start = dd.scroll_top.min(dd.items.len().saturating_sub(visible_n));

        for pos in 0..visible_n {
            let idx = start + pos;
            let iy = dd_y + pad_dd + pos as f32 * (item_h + item_gap);
            let ix = dd_x + pad_dd;
            let is_cur = idx == dd.selected_idx;
            let is_hov = dd.hovered_idx == Some(idx);
            if is_hov {
                c.fill_rounded_rect(ix * k, iy * k, item_w * k, item_h * k, 5.5 * k, ROW_HOVER, 0.95);
                c.stroke_rounded_rect(ix * k, iy * k, item_w * k, item_h * k, 5.5 * k, 0.9 * k, CYAN, CYAN, 0.55);
            } else if is_cur {
                c.fill_rounded_rect(ix * k, iy * k, item_w * k, item_h * k, 5.5 * k, CYAN, 0.16);
                c.stroke_rounded_rect(ix * k, iy * k, item_w * k, item_h * k, 5.5 * k, 0.9 * k, CYAN, PINK, 0.65);
            }
            if is_cur {
                c.fill_circle((ix + 10.0) * k, (iy + item_h * 0.5) * k, 3.0 * k, CYAN, 1.0);
            }
            let fit = Canvas::fit_text(Face::Ui, 10.8 * k, if is_cur || is_hov { 700 } else { 600 }, &dd.items[idx], (item_w - 28.0) * k);
            let (_, th) = Canvas::measure(Face::Ui, 10.8 * k, if is_cur || is_hov { 700 } else { 600 }, &fit);
            c.text_ui(
                Face::Ui,
                (ix + 19.0) * k,
                iy * k + (item_h * k - th) * 0.5 - 0.3 * k,
                10.8 * k,
                if is_cur || is_hov { 700 } else { 600 },
                if is_cur { CYAN } else if is_hov { FG } else { [218, 226, 238] },
                1.0,
                Align::Left,
                &fit,
            );
            dropdown_items.push((idx, to_norm(ix, iy, item_w, item_h)));
        }

        if has_scroll {
            let sb_x = dd_x + dd_w - pad_dd - 4.0;
            let sb_y = dd_y + pad_dd;
            let sb_h = dd_h - pad_dd * 2.0;
            c.fill_rounded_rect(sb_x * k, sb_y * k, 3.5 * k, sb_h * k, 1.8 * k, ROW_BG, 0.85);
            let frac_h = (visible_n as f32 / dd.items.len() as f32).clamp(0.15, 1.0);
            let thumb_h = sb_h * frac_h;
            let max_s = (dd.items.len() - visible_n).max(1) as f32;
            let t = (start as f32 / max_s).clamp(0.0, 1.0);
            c.fill_rounded_rect(sb_x * k, (sb_y + (sb_h - thumb_h) * t) * k, 3.5 * k, thumb_h * k, 1.8 * k, CYAN, 0.82);
        }
        dropdown_box = Some(to_norm(dd_x, dd_y, dd_w, dd_h));
    }

    // Outer subtle border frame
    c.stroke_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r_outer, (1.1 * k).max(1.0), BORDER, BORDER, 0.28);

    if publish_hits {
        *HIT_MAP.lock().unwrap_or_else(|e| e.into_inner()) = Some(MenuHitMap {
            panel: to_norm(0.0, 0.0, DESIGN_W, DESIGN_H),
            close_btn: close_rect,
            mode_simple_btn,
            mode_advanced_btn,
            tabs: tab_hits,
            list_area,
            rows: row_hits,
            dropdown_box,
            dropdown_items,
        });
    }

    c.into_floating()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_view() -> MenuView {
        MenuView {
            simple_mode: false,
            live_telemetry: Some("3840x2160 · 60 Hz · 52 FPS · 19.2 ms".into()),
            hovered_mode_toggle: None,
            strings: UiStrings::default(),
            profile_label: "Engine Settings · Xbox Series X".into(),
            pipeline_render: Some("2560x1440".into()),
            pipeline_upscaler: Some("NVIDIA DLSS".into()),
            pipeline_output: Some("3840x2160".into()),
            restart_pending: 2,
            tabs: vec![
                "Display".into(),
                "Upscaling".into(),
                "Performance".into(),
                "Image".into(),
                "Ray Tracing".into(),
                "Textures".into(),
                "Game".into(),
                "DualSense".into(),
                "Controls".into(),
            ],
            active_tab: 1,
            hovered_tab: Some(7),
            category_title: "UPSCALING & FG".into(),
            category_subtitle: "Upscaler, quality preset, DLSS 5, and frame generation.".into(),
            rows: vec![
                MenuRow {
                    label: "Upscaler".into(),
                    control: RowControl::Choice { value: "NVIDIA DLSS".into(), editable: true },
                    badge: RowBadge::Reloads,
                    untested: false,
                    selected: true,
                    editing: false,
                    modified_restart: false,
                },
                MenuRow {
                    label: "Upscaler Quality".into(),
                    control: RowControl::Choice { value: "Quality (67%)".into(), editable: true },
                    badge: RowBadge::Reloads,
                    untested: false,
                    selected: false,
                    editing: false,
                    modified_restart: false,
                },
                MenuRow {
                    label: "First-Person FOV".into(),
                    control: RowControl::Slider { value: "90 deg".into(), fraction: 0.45, can_reset: true },
                    badge: RowBadge::Instant,
                    untested: false,
                    selected: false,
                    editing: false,
                    modified_restart: false,
                },
                MenuRow {
                    label: "Object Detail Distance".into(),
                    control: RowControl::Choice { value: "Title (1)".into(), editable: true },
                    badge: RowBadge::Instant,
                    untested: true,
                    selected: false,
                    editing: false,
                    modified_restart: false,
                },
                MenuRow {
                    label: "Reflection Quality".into(),
                    control: RowControl::Choice { value: "Ultra".into(), editable: true },
                    badge: RowBadge::Restart,
                    untested: true,
                    selected: false,
                    editing: false,
                    modified_restart: true,
                },
            ],
            hovered_row: Some(3),
            hovered_close: false,
            scroll_top: 0,
            cursor_index: 0,
            total_rows: 12,
            desc_title: "Upscaler".into(),
            desc_untested: false,
            desc_body: "Choose the active upscaler backend. Click the value pill to pick from all options or use < > / Left-Right.".into(),
            effect_text: "Reloads at the next frame reset.".into(),
            effect_is_now: true,
            effect_is_fixed: false,
            status_line: "This Run: NVIDIA DLSS · Quality (67%).".into(),
            hints: vec![
                ("Up/Down".into(), "Move".into()),
                ("Left/Right".into(), "Step".into()),
                ("Click Value".into(), "List".into()),
                ("Esc / F10".into(), "Close".into()),
            ],
            dropdown: Some(DropdownView {
                anchor_slot: 0,
                items: vec![
                    "Auto (Default)".into(),
                    "Off (Native)".into(),
                    "NVIDIA DLSS".into(),
                    "AMD FSR".into(),
                    "Intel XeSS".into(),
                ],
                selected_idx: 2,
                hovered_idx: Some(3),
                scroll_top: 0,
            }),
        }
    }

    #[test]
    fn menu_scales_proportionally_from_720p_to_4k_and_hit_tests_accurately() {
        let view = sample_view();
        for (w, h) in [(1280u32, 720u32), (1920, 1080), (2560, 1440), (3440, 1440), (3840, 2160)] {
            let pic = render(&view, w, h, true);
            assert!(pic.width <= w && pic.height <= h, "{w}x{h}: {}x{}", pic.width, pic.height);
            let h_ratio = pic.height as f32 / h as f32;
            assert!(
                (0.54..=0.66).contains(&h_ratio),
                "{w}x{h}: height ratio {h_ratio:.3} out of compact band"
            );
            let map = HIT_MAP.lock().unwrap().clone().unwrap();
            let mid = |r: NormRect| ((r.x0 + r.x1) * 0.5, (r.y0 + r.y1) * 0.5);
            let (cx, cy) = mid(map.close_btn);
            assert_eq!(hit_test(cx, cy), MenuHit::Close);
            let (sx, sy) = mid(map.mode_simple_btn);
            assert_eq!(hit_test(sx, sy), MenuHit::ModeSimple);
            let (ax, ay) = mid(map.mode_advanced_btn);
            assert_eq!(hit_test(ax, ay), MenuHit::ModeAdvanced);
            for (i, tr) in map.tabs.iter().enumerate() {
                let (tx, ty) = mid(*tr);
                assert_eq!(hit_test(tx, ty), MenuHit::Tab(i));
            }
            // Dropdown items take priority over rows underneath
            let (di, dr) = map.dropdown_items[2];
            let (dx, dy) = mid(dr);
            assert_eq!(hit_test(dx, dy), MenuHit::DropdownItem(di));

            // Also verify Simple right-docked drawer scales & hit-tests cleanly
            let mut simple = view.clone();
            simple.simple_mode = true;
            simple.dropdown = None;
            simple.tabs = vec!["Quick".into(), "Upscaling".into(), "Display".into(), "Controls & HUD".into()];
            simple.active_tab = 0;
            simple.hovered_tab = None;
            simple.total_rows = 11;
            let spic = render(&simple, w, h, true);
            assert!(spic.width <= w / 2 && spic.height < h, "{w}x{h}: {}x{}", spic.width, spic.height);
            let smap = HIT_MAP.lock().unwrap().clone().unwrap();
            let (smx, smy) = mid(smap.mode_advanced_btn);
            assert_eq!(hit_test(smx, smy), MenuHit::ModeAdvanced);

            if let Ok(dir) = std::env::var("REMONO_OVERLAY_PREVIEW")
                && matches!((w, h), (1280, 720) | (2560, 1440))
            {
                for (fname, img) in [(format!("f10-adv-{w}x{h}.ppm"), &pic), (format!("f10-simple-{w}x{h}.ppm"), &spic)] {
                    let mut ppm = format!("P6\n{} {}\n255\n", img.width, img.height).into_bytes();
                    for p in &img.pixels {
                        let bg = [44u16, 78, 108];
                        for (ch, b) in p[..3].iter().zip(bg) {
                            ppm.push(ch.saturating_add((b * u16::from(255 - p[3]) / 255) as u8));
                        }
                    }
                    std::fs::write(std::path::Path::new(&dir).join(fname), ppm).unwrap();
                }
            }
        }
        clear_hit_map();
    }
}
