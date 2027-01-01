//! Canonical reMono F9 Performance Overlay renderer (Neon Sunset Glass cards),
//! top-center pipeline pill (`render_toast`), and top-center notice pill
//! (`render_notice_toast`), ported directly from reMono v1.3.5.

use super::FloatingPicture;
use super::canvas::{Align, Canvas, Face};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerfTone {
    Normal,
    Accent,
    Ok,
    Warn,
    Alert,
    Muted,
    Rgb([u8; 3]),
}

impl PerfTone {
    fn rgb(self) -> [u8; 3] {
        match self {
            PerfTone::Normal => [241, 245, 249],
            PerfTone::Accent => [56, 189, 248],
            PerfTone::Ok => [52, 211, 153],
            PerfTone::Warn => [251, 191, 36],
            PerfTone::Alert => [248, 113, 113],
            PerfTone::Muted => [148, 163, 184],
            PerfTone::Rgb(c) => c,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphStyle {
    /// Option B (default): soft rounded-top vertical bars fading downward.
    #[default]
    Equalizer,
    /// Option A (opt-in): anti-aliased glowing cyan polyline with translucent gradient area fill.
    Sparkline,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PerfRow {
    pub label: String,
    pub value: String,
    pub label_tone: PerfTone,
    pub value_tone: PerfTone,
    /// Optional inline progress meter beneath this row (fraction `0..1`, fill color).
    pub bar: Option<(f32, [u8; 3])>,
    /// Optional white target tick on the progress bar (`0..1`) and Cyan->Pink gradient styling.
    pub bar_mark: Option<f32>,
    pub bar_gradient: bool,
    /// Optional colored dot indicator to the left of the row label (used for VRAM pool breakdown).
    pub dot: Option<[u8; 3]>,
    /// Optional short tip in small type beneath the row (wrapped to two lines).
    pub note: Option<String>,
}

/// Whether the top-center pipeline pill reflects fast cache blob loads or active
/// GPU shader/PSO compilation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipelineToastKind {
    Loading,
    Compiling,
}

/// Top-of-screen Neon Sunset Glass translucent toast for shader/pipeline progress.
#[derive(Clone, Debug, PartialEq)]
pub struct PipelineToast {
    pub label: String,
    pub count: String,
    pub fraction: f32,
    pub tick: u32,
    pub kind: PipelineToastKind,
}

/// Top-of-screen Neon Sunset Glass translucent toast for live hotkey & system notices.
#[derive(Clone, Debug, PartialEq)]
pub struct NoticeToast {
    pub keycap: String,
    pub label: String,
    pub status: String,
    pub active_tone: bool,
    /// `0.0..=1.0` renders the shrinking progress bar; `< 0.0` hides the bar (pinned/sticky).
    pub fraction: f32,
    /// Master opacity (`0.0..=1.0`) for smooth Toastr fade-in / fade-out transitions.
    pub opacity: f32,
    /// `true` for the wide bottom-center status/controls bar (`BottomWide` slot).
    pub wide: bool,
}

const NOTE_FONT: f32 = 11.2;
const NOTE_STEP: f32 = 12.6;
const NOTE_PULL: f32 = 4.2;
const NOTE_AFTER: f32 = 3.2;

fn note_lines(text: &str, width: f32) -> Vec<String> {
    let fits = |s: &str| Canvas::measure_ink(Face::Ui, NOTE_FONT, 600, s).0 <= width;
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let joined = if current.is_empty() { word.to_owned() } else { format!("{current} {word}") };
        if fits(&joined) || current.is_empty() {
            current = joined;
        } else if lines.is_empty() {
            lines.push(std::mem::take(&mut current));
            current = word.to_owned();
        } else {
            current = joined;
            break;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines.truncate(2);
    lines
}

fn note_height(text: &str, width: f32) -> f32 {
    note_lines(text, width).len() as f32 * NOTE_STEP - NOTE_PULL + NOTE_AFTER
}

#[derive(Clone, Debug, PartialEq)]
pub struct StackedBar {
    pub parts: Vec<(f32, [u8; 3])>,
    pub mark: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
}

impl GpuVendor {
    pub fn from_pci_id(vendor_id: u32) -> Option<Self> {
        match vendor_id {
            0x10de => Some(Self::Nvidia),
            0x1002 | 0x1022 => Some(Self::Amd),
            0x8086 => Some(Self::Intel),
            _ => None,
        }
    }

    fn style(self) -> (&'static str, [u8; 3], [u8; 3]) {
        match self {
            Self::Nvidia => ("NVIDIA", [118, 185, 0], [220, 252, 165]),
            Self::Amd => ("AMD", [237, 28, 36], [254, 202, 202]),
            Self::Intel => ("INTEL", [0, 113, 197], [186, 230, 253]),
        }
    }
}

/// Complete telemetry snapshot for a Neon Sunset Glass F9 card (Compact / Summary / Detailed / Advanced).
#[derive(Clone, Debug, PartialEq)]
pub struct PerfView {
    pub compact: bool,
    pub advanced: Vec<PerfRow>,
    pub gpu_vendor: Option<GpuVendor>,
    pub badge_text: String,
    pub fps_text: String,
    pub native_fps_text: Option<String>,
    pub frametime_text: String,
    pub fg_pill: Option<String>,
    pub render_line: Option<String>,
    pub graph_style: GraphStyle,
    pub graph_top_ms: f32,
    pub graph: Vec<(f32, bool)>,
    pub rows: Vec<PerfRow>,
    pub vram_stack: Option<StackedBar>,
    pub pool_rows: Vec<PerfRow>,
    pub footer_note: Option<String>,
}

/// Continuous resolution-aware scale for the F9 card, respecting `panel_scale` (75..200%).
pub fn perf_scale(output_w: u32, output_h: u32, panel_percent: u32, design_w: f32, design_h: f32) -> f32 {
    let base = (output_h as f32 / 1140.0) * (panel_percent as f32 / 100.0);
    let max_w = (output_w as f32 * 0.26) / design_w.max(1.0);
    let max_h = (output_h as f32 * 0.78) / design_h.max(1.0);
    base.clamp(0.62, 2.25).min(max_w).min(max_h).max(0.48)
}

pub(crate) fn render(view: &PerfView, output_w: u32, output_h: u32, panel_percent: u32) -> FloatingPicture {
    const BG_DARK: [u8; 3] = [10, 15, 27];
    const WELL_BG: [u8; 3] = [7, 11, 20];
    const ROW_TRACK: [u8; 3] = [26, 36, 58];
    const CYAN: [u8; 3] = [56, 189, 248];
    const PINK: [u8; 3] = [244, 114, 182];
    const FG: [u8; 3] = [241, 245, 249];
    const FG_MUTED: [u8; 3] = [148, 163, 184];
    const FG_SUBTLE: [u8; 3] = [100, 116, 139];
    const OK: [u8; 3] = [52, 211, 153];
    const WARN: [u8; 3] = [251, 191, 36];
    const BORDER: [u8; 3] = [148, 163, 184];

    let wide = !view.advanced.is_empty();
    let design_w: f32 = if view.compact { 278.0 } else { 318.0 };
    let total_w = if wide { design_w * 2.0 } else { design_w };
    let pad = 11.0;

    let mut y: f32 = 2.8;
    let header_y = y + 6.5;
    y = header_y + 22.0;
    let hero_y = y + 3.0;
    y = hero_y + if view.fg_pill.is_some() { 40.0 } else { 35.0 };
    let render_y = if view.render_line.is_some() {
        let at = y + 2.0;
        y = at + 18.0;
        Some(at)
    } else {
        None
    };
    let graph_y = if !view.graph.is_empty() {
        let at = y + 4.0;
        if !wide {
            y = at + 36.0;
        }
        Some(at)
    } else {
        None
    };
    let div_y = y + 4.5;
    y = div_y + 6.5;

    let row_step = if view.compact { 19.5 } else { 18.5 };
    let rows_y = y;
    let note_w = (design_w - pad * 2.0) * 0.97;
    for r in &view.rows {
        y += row_step;
        if r.bar.is_some() {
            y += 6.0;
        }
        if let Some(note) = &r.note {
            y += note_height(note, note_w);
        }
    }

    let stack_y = if view.vram_stack.is_some() {
        let at = y + 4.5;
        y = at + 10.5;
        Some(at)
    } else {
        None
    };
    let pools_y = y;
    for _ in &view.pool_rows {
        y += 22.8;
    }
    let right_h = rows_y + view.advanced.len() as f32 * row_step;
    let body_bottom = y.max(right_h);
    let footer_text = view.footer_note.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let footer_y = footer_text.map(|_| body_bottom + 5.0);
    let design_h = (body_bottom + if footer_text.is_some() { 29.0 } else { 9.0 }).max(96.0);

    let mut k = perf_scale(output_w, output_h, panel_percent, design_w, design_h);
    if wide {
        k = k.min(output_w as f32 * 0.38 / total_w);
    }
    k = k.min(output_h as f32 * 0.85 / design_h).min(output_w as f32 * 0.95 / total_w);
    let pw = (total_w * k).round().max(1.0) as u32;
    let ph = (design_h * k).round().max(1.0) as u32;

    let mut c = Canvas::new(pw, ph);
    c.k = k;

    let r_outer = 9.5 * k;
    c.fill_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r_outer, BG_DARK, 0.91);
    c.radial_glow(pw as f32 * 0.92, 0.0, 125.0 * k, PINK, 0.13, r_outer);
    c.radial_glow(pw as f32 * 0.06, ph as f32, 125.0 * k, CYAN, 0.09, r_outer);
    c.fill_gradient_h(5.0 * k, 0.5 * k, pw as f32 - 10.0 * k, 2.4 * k, CYAN, PINK, 0.98);

    // 1. Header row: reMono (left) + [GPU badge] [version badge] (right)
    let w_re = c.text_ui(Face::Ui, pad * k, (header_y + 0.5) * k, 14.5 * k, 800, FG, 1.0, Align::Left, "re");
    c.text_ui(Face::Ui, pad * k + (w_re - 4.0).max(0.0), (header_y + 0.5) * k, 14.5 * k, 800, CYAN, 1.0, Align::Left, "Mono");

    let badge_h = 18.5;
    let badge_fs = 10.2;
    let ver_ink_w = Canvas::measure_ink(Face::Ui, badge_fs * k, 700, &view.badge_text).0 / k;
    let ver_w = (ver_ink_w + 15.0).max(66.0);
    let ver_x = total_w - pad - ver_w;
    c.pill(
        ver_x * k,
        header_y * k,
        ver_w * k,
        badge_h * k,
        PINK,
        0.17,
        PINK,
        0.68,
        [251, 207, 232],
        badge_fs * k,
        700,
        &view.badge_text,
    );

    if let Some(vendor) = view.gpu_vendor {
        let (v_lbl, v_accent, v_txt) = vendor.style();
        let g_ink_w = Canvas::measure_ink(Face::Ui, badge_fs * k, 800, v_lbl).0 / k;
        let gw = (g_ink_w + 15.0).max(46.0);
        let gx = ver_x - 5.0 - gw;
        c.pill(
            gx * k,
            header_y * k,
            gw * k,
            badge_h * k,
            v_accent,
            0.22,
            v_accent,
            0.85,
            v_txt,
            badge_fs * k,
            800,
            v_lbl,
        );
    }

    if wide {
        let title = if super::limiter::portuguese() { "AVANÇADO" } else { "ADVANCED" };
        c.text_ui(Face::Ui, 80.0 * k, (header_y + 3.0) * k, 11.0 * k, 800, CYAN, 1.0, Align::Left, title);
    }

    // 2. Hero FPS + Frametime + optional FG pill
    let w_fps = c.text_ui(
        Face::Names,
        pad * k,
        (hero_y - 2.0) * k,
        33.0 * k,
        700,
        FG,
        1.0,
        Align::Left,
        &view.fps_text,
    );
    let w_unit = c.text_ui(
        Face::Ui,
        pad * k + w_fps + 3.0 * k,
        (hero_y + 14.0) * k,
        12.5 * k,
        700,
        FG_MUTED,
        1.0,
        Align::Left,
        "FPS",
    );
    if let Some(native) = &view.native_fps_text {
        c.text_ui(
            Face::Ui,
            pad * k + w_fps + 3.0 * k + w_unit + 3.5 * k,
            (hero_y + 10.0) * k,
            15.5 * k,
            700,
            CYAN,
            1.0,
            Align::Left,
            native,
        );
    }

    c.text_ui(
        Face::Ui,
        (design_w - pad) * k,
        (hero_y + 0.5) * k,
        15.8 * k,
        700,
        CYAN,
        1.0,
        Align::Right,
        &view.frametime_text,
    );

    if let Some(fg) = &view.fg_pill {
        let fg_ink_w = Canvas::measure_ink(Face::Ui, 10.5 * k, 700, fg).0 / k;
        let fg_w = (fg_ink_w + 15.0).max(52.0);
        c.pill(
            (design_w - pad - fg_w) * k,
            (hero_y + 20.5) * k,
            fg_w * k,
            18.5 * k,
            OK,
            0.16,
            OK,
            0.68,
            [167, 243, 208],
            10.5 * k,
            700,
            fg,
        );
    }

    // 3. Optional Render pipeline line
    if let (Some(ry), Some(line)) = (render_y, &view.render_line) {
        let rw = c.text_ui(Face::Ui, pad * k, ry * k, 12.2 * k, 700, FG_SUBTLE, 1.0, Align::Left, "Render");
        let fit = Canvas::fit_text(Face::Ui, 12.4 * k, 700, line, (design_w - pad * 2.0) * k - rw - 6.0 * k);
        c.text_ui(Face::Ui, (design_w - pad) * k, ry * k, 12.4 * k, 700, FG, 1.0, Align::Right, &fit);
    }

    // 4. Optional Frametime chart (Equalizer default; Sparkline opt-in)
    if let Some(gy) = graph_y {
        let gx = if wide { design_w + pad } else { pad };
        let gy = if wide { hero_y } else { gy };
        let gw = design_w - pad * 2.0;
        let gh = 34.0;
        c.fill_rounded_rect(gx * k, gy * k, gw * k, gh * k, 6.0 * k, WELL_BG, 0.56);

        let top_ms = view.graph_top_ms.max(33.3);
        let plot_l = gx + 28.0;
        let plot_r = gx + gw - 4.0;
        let plot_w = (plot_r - plot_l).max(16.0);
        let plot_t = gy + 4.0;
        let plot_b = gy + gh - 3.0;
        let plot_h = (plot_b - plot_t).max(8.0);

        for &(ref_ms, lbl) in &[(33.3f32, "33.3"), (16.6f32, "16.6")] {
            let frac = (ref_ms / top_ms).clamp(0.0, 1.0);
            if frac > 0.08 && frac < 0.98 {
                let ly = plot_b - frac * plot_h;
                c.text_ui(
                    Face::Ui,
                    (gx + 3.0) * k,
                    (ly - 5.2) * k,
                    8.6 * k,
                    600,
                    FG_SUBTLE,
                    0.82,
                    Align::Left,
                    lbl,
                );
                let mut dx = plot_l;
                while dx < plot_r - 2.0 {
                    c.fill_rect(dx * k, ly * k, 2.2 * k, (0.8 * k).max(1.0), BORDER, 0.16);
                    dx += 5.2;
                }
            }
        }

        match view.graph_style {
            GraphStyle::Equalizer => {
                let gap_px = (1.3 * k).round().max(1.0);
                let bar_px = (2.6 * k).round().max(2.0);
                let step_px = bar_px + gap_px;
                let max_bars = ((plot_w * k) / step_px).floor() as usize;
                let shown = view.graph.len().min(max_bars);
                let start = view.graph.len().saturating_sub(shown);
                let right_px = (plot_r * k).floor();
                let bottom_px = (plot_b * k).floor();
                let max_bh_px = (plot_h * k).max(4.0);
                let mut bx_px = right_px - shown as f32 * step_px;
                for &(frac, hitch) in &view.graph[start..] {
                    let bh_px = (frac.clamp(0.0, 1.0) * max_bh_px).max(if frac > 0.0 { 2.5 * k } else { 0.0 });
                    let col = if hitch { WARN } else { CYAN };
                    c.fill_vertical_fade(bx_px, bottom_px - bh_px, bottom_px, bar_px, col, 0.94, 0.16, true);
                    bx_px += step_px;
                }
            }
            GraphStyle::Sparkline => {
                let n = view.graph.len();
                if n >= 2 {
                    let step_x = plot_w / (n - 1).max(1) as f32;
                    let pt = |i: usize| -> (f32, f32, bool) {
                        let (frac, hitch) = view.graph[i];
                        let px = (plot_l + i as f32 * step_x) * k;
                        let py = (plot_b - frac.clamp(0.0, 1.0) * plot_h) * k;
                        (px, py, hitch)
                    };
                    let bottom_px = plot_b * k;
                    let x_start = (plot_l * k).floor() as i32;
                    let x_end = (plot_r * k).ceil() as i32;
                    let denom = ((plot_r - plot_l) * k).max(1.0);
                    for px_i in x_start..x_end {
                        let u = ((px_i as f32 + 0.5 - plot_l * k) / denom).clamp(0.0, 1.0) * (n - 1) as f32;
                        let i0 = (u.floor() as usize).min(n - 1);
                        let i1 = (i0 + 1).min(n - 1);
                        let f = u - i0 as f32;
                        let frac = view.graph[i0].0 * (1.0 - f) + view.graph[i1].0 * f;
                        let hitch = view.graph[i0].1 || view.graph[i1].1;
                        let top_px = (plot_b - frac.clamp(0.0, 1.0) * plot_h) * k;
                        let col = if hitch { WARN } else { CYAN };
                        c.fill_vertical_fade(px_i as f32, top_px, bottom_px, 1.0, col, 0.28, 0.02, false);
                    }
                    for i in 0..n - 1 {
                        let (x0, y0, h0) = pt(i);
                        let (x1, y1, h1) = pt(i + 1);
                        let col = if h0 || h1 { WARN } else { CYAN };
                        c.draw_line(x0, y0, x1, y1, (3.2 * k).max(2.0), col, 0.22);
                        c.draw_line(x0, y0, x1, y1, (1.5 * k).max(1.2), col, 0.96);
                    }
                    let (lx, ly, lh) = pt(n - 1);
                    let tip_col = if lh { WARN } else { CYAN };
                    c.fill_circle(lx, ly, (3.4 * k).max(2.2), tip_col, 0.30);
                    c.fill_circle(lx, ly, (1.8 * k).max(1.3), FG, 0.95);
                }
            }
        }
    }

    // Divider
    c.fill_rect(pad * k, div_y * k, (total_w - pad * 2.0) * k, 1.0 * k, BORDER, 0.18);
    if wide {
        let vdiv_bottom = footer_y.map_or(design_h - pad, |fy| fy - 4.0);
        c.fill_rect(design_w * k, rows_y * k, k, (vdiv_bottom - rows_y).max(0.0) * k, BORDER, 0.18);
        for (i, row) in view.advanced.iter().enumerate() {
            let y = (rows_y + i as f32 * row_step) * k;
            let heading = row.value.is_empty();
            let ink = if heading { CYAN } else { FG_MUTED };
            let w = c.text_ui(
                Face::Ui,
                (design_w + pad) * k,
                y,
                if heading { 11.5 } else { 13.0 } * k,
                if heading { 800 } else { 600 },
                ink,
                1.0,
                Align::Left,
                &row.label,
            );
            if !heading {
                let value = Canvas::fit_text(Face::Ui, 13.2 * k, 700, &row.value, ((design_w - pad * 2.0 - 6.0) * k - w).max(1.0));
                c.text_ui(Face::Ui, (total_w - pad) * k, y, 13.2 * k, 700, row.value_tone.rgb(), 1.0, Align::Right, &value);
            }
        }
    }

    // 5. Key/value telemetry rows
    let mut cur_y = rows_y;
    for row in &view.rows {
        let lbl_fit = Canvas::fit_text(Face::Ui, 13.0 * k, 600, &row.label, (design_w * 0.48) * k);
        let lbl_w = c.text_ui(
            Face::Ui,
            pad * k,
            cur_y * k,
            13.0 * k,
            600,
            row.label_tone.rgb(),
            1.0,
            Align::Left,
            &lbl_fit,
        );
        let val_max_w = ((design_w - pad * 2.0) * k - lbl_w - 6.0 * k).max(design_w * 0.35 * k);
        let val_fit = Canvas::fit_text(Face::Ui, 13.2 * k, 700, &row.value, val_max_w);
        c.text_ui(
            Face::Ui,
            (design_w - pad) * k,
            cur_y * k,
            13.2 * k,
            700,
            row.value_tone.rgb(),
            1.0,
            Align::Right,
            &val_fit,
        );
        cur_y += row_step;
        if let Some((frac, col)) = row.bar {
            let bw = design_w - pad * 2.0;
            let bar_h = if row.bar_gradient { 3.6 } else { 2.8 };
            let bar_y = cur_y - 1.2;
            c.fill_rounded_rect(pad * k, bar_y * k, bw * k, bar_h * k, (bar_h * 0.5) * k, ROW_TRACK, 0.90);
            let fw = bw * frac.clamp(0.0, 1.0);
            if fw > 0.5 {
                if row.bar_gradient {
                    c.fill_rounded_gradient_h(pad * k, bar_y * k, fw * k, bar_h * k, (bar_h * 0.5) * k, CYAN, PINK, 0.96);
                } else {
                    c.fill_rounded_rect(pad * k, bar_y * k, fw * k, bar_h * k, (bar_h * 0.5) * k, col, 0.95);
                }
            }
            if let Some(mark) = row.bar_mark {
                let mx = pad + bw * mark.clamp(0.0, 1.0);
                c.fill_rect(mx * k, (bar_y - 1.1) * k, (1.4 * k).max(1.0), (bar_h + 2.2) * k, FG, 0.92);
            }
            cur_y += 6.0;
        }
        if let Some(note) = &row.note {
            cur_y -= NOTE_PULL;
            for line in note_lines(note, note_w) {
                let fit = Canvas::fit_text(Face::Ui, NOTE_FONT * k, 600, &line, note_w * k);
                c.text_ui(Face::Ui, pad * k, cur_y * k, NOTE_FONT * k, 600, FG_MUTED, 1.0, Align::Left, &fit);
                cur_y += NOTE_STEP;
            }
            cur_y += NOTE_AFTER;
        }
    }

    // 6. Detailed stacked VRAM composition bar + color-coded per-pool breakdown
    if let (Some(sy), Some(stack)) = (stack_y, &view.vram_stack) {
        let bw = design_w - pad * 2.0;
        c.fill_rounded_rect(pad * k, sy * k, bw * k, 4.6 * k, 2.2 * k, ROW_TRACK, 0.92);
        let mut sx = pad;
        for &(frac, col) in &stack.parts {
            let seg = (bw * frac.clamp(0.0, 1.0)).min((pad + bw - sx).max(0.0));
            if seg > 0.5 {
                c.fill_rect(sx * k, sy * k, seg * k, 4.6 * k, col, 0.95);
                sx += seg;
            }
        }
        if let Some(mark) = stack.mark {
            let mx = pad + bw * mark.clamp(0.0, 1.0);
            c.fill_rect(mx * k, (sy - 1.3) * k, (1.5 * k).max(1.0), 7.2 * k, FG, 0.95);
        }
    }

    let mut py = pools_y;
    for row in &view.pool_rows {
        let lbl_fit = Canvas::fit_text(Face::Ui, 12.4 * k, 600, &row.label, (design_w * 0.62) * k);
        let lbl_w = c.text_ui(
            Face::Ui,
            pad * k,
            py * k,
            12.4 * k,
            600,
            row.label_tone.rgb(),
            1.0,
            Align::Left,
            &lbl_fit,
        );
        let val_max_w = ((design_w - pad * 2.0) * k - lbl_w - 6.0 * k).max(design_w * 0.25 * k);
        let val_fit = Canvas::fit_text(Face::Ui, 12.8 * k, 700, &row.value, val_max_w);
        c.text_ui(
            Face::Ui,
            (design_w - pad) * k,
            py * k,
            12.8 * k,
            700,
            row.value_tone.rgb(),
            1.0,
            Align::Right,
            &val_fit,
        );
        if let Some((frac, col)) = row.bar {
            let bw = design_w - pad * 2.0;
            c.fill_rounded_rect(pad * k, (py + 17.6) * k, bw * k, 2.4 * k, 1.2 * k, ROW_TRACK, 0.90);
            let fw = bw * frac.clamp(0.0, 1.0);
            if fw > 0.5 {
                c.fill_rounded_rect(pad * k, (py + 17.6) * k, fw * k, 2.4 * k, 1.2 * k, col, 0.92);
            }
        }
        py += 22.8;
    }

    if let (Some(fy), Some(note)) = (footer_y, footer_text) {
        let div_footer_y = fy - 2.0;
        c.fill_rect(pad * k, div_footer_y * k, (total_w - pad * 2.0) * k, 1.0 * k, BORDER, 0.22);
        // Vertically center both the accent dot and text ink halfway between the divider and card bottom.
        let band_mid_y = (div_footer_y + 1.0 + design_h) * 0.5;
        c.fill_circle((pad + 3.5) * k, band_mid_y * k, (2.6 * k).max(1.5), CYAN, 0.92);
        let note_x = (pad + 11.0) * k;
        let note_max_w = ((total_w - pad * 2.0 - 12.0) * k).max(40.0);
        let fit = Canvas::fit_text(Face::Ui, 11.2 * k, 600, note, note_max_w);
        c.text_ui_mid_y(Face::Ui, note_x, band_mid_y * k, 11.2 * k, 600, FG_MUTED, 1.0, Align::Left, &fit);
    }

    c.stroke_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r_outer, (1.1 * k).max(1.0), BORDER, BORDER, 0.25);

    c.into_floating()
}

/// Renders the canonical top-center Neon Sunset Glass pipeline progress pill toast,
/// distinguishing calm cache loading (Cyan -> Mint) from active compilation (Amber -> Pink).
pub(crate) fn render_toast(toast: &PipelineToast, output_w: u32, output_h: u32) -> FloatingPicture {
    const BG_DARK: [u8; 3] = [10, 15, 27];
    const TRACK: [u8; 3] = [26, 36, 58];
    const CYAN: [u8; 3] = [56, 189, 248];
    const MINT: [u8; 3] = [52, 211, 153];
    const AMBER: [u8; 3] = [251, 191, 36];
    const PINK: [u8; 3] = [244, 114, 182];
    const FG: [u8; 3] = [241, 245, 249];
    const BORDER: [u8; 3] = [148, 163, 184];

    let (accent_l, accent_r) = match toast.kind {
        PipelineToastKind::Loading => (CYAN, MINT),
        PipelineToastKind::Compiling => (AMBER, PINK),
    };

    let design_w: f32 = 304.0;
    let design_h: f32 = 42.0;
    let k = (output_h as f32 / 1080.0).clamp(0.72, 2.15).min((output_w as f32 * 0.45) / design_w);
    let pw = (design_w * k).round().max(1.0) as u32;
    let ph = (design_h * k).round().max(1.0) as u32;

    let mut c = Canvas::new(pw, ph);
    c.k = k;

    let r = 13.0 * k;
    c.fill_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r, BG_DARK, 0.90);
    c.radial_glow(pw as f32 * 0.12, ph as f32 * 0.5, 68.0 * k, accent_l, 0.16, r);
    c.radial_glow(pw as f32 * 0.90, ph as f32 * 0.5, 68.0 * k, accent_r, 0.12, r);
    c.stroke_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r, (1.0 * k).max(1.0), accent_l, accent_r, 0.34);

    let spin_cx = 21.0 * k;
    let spin_cy = 18.5 * k;
    let spin_r = 6.5 * k;
    c.stroke_arc(spin_cx, spin_cy, spin_r, (1.8 * k).max(1.2), 0.0, std::f32::consts::TAU, BORDER, 0.18);
    let phase = (toast.tick as f32) * 0.45;
    c.stroke_arc(spin_cx, spin_cy, spin_r, (2.2 * k).max(1.4), phase, std::f32::consts::TAU * 0.72, accent_l, 0.96);

    let lbl_x = 35.0 * k;
    let lbl_y = 10.5 * k;
    let cnt_w = c.text_ui(Face::Ui, (design_w - 14.0) * k, lbl_y, 13.0 * k, 700, accent_l, 1.0, Align::Right, &toast.count);
    let lbl_fit = Canvas::fit_text(Face::Ui, 13.0 * k, 600, &toast.label, (design_w - 56.0) * k - cnt_w);
    c.text_ui(Face::Ui, lbl_x, lbl_y, 13.0 * k, 600, FG, 1.0, Align::Left, &lbl_fit);

    let bar_x = 14.0 * k;
    let bar_y = 33.0 * k;
    let bar_w = (design_w - 28.0) * k;
    let bar_h = (3.0 * k).max(2.0);
    c.fill_rounded_rect(bar_x, bar_y, bar_w, bar_h, bar_h * 0.5, TRACK, 0.90);
    let fill_w = (bar_w * toast.fraction.clamp(0.0, 1.0)).max(if toast.fraction > 0.0 { bar_h } else { 0.0 });
    if fill_w > 0.5 {
        c.fill_rounded_gradient_h(bar_x, bar_y, fill_w, bar_h, bar_h * 0.5, accent_l, accent_r, 0.98);
    }

    c.into_floating()
}

/// Renders a top-center Neon Sunset Glass hotkey / informational notification pill
/// matching `render_toast`. Single-line hotkey notices (`status` non-empty) stay
/// 44 design units tall; longer informational notices without a status badge
/// expand up to 620 design units and wrap cleanly to 2 lines without mid-sentence
/// truncation.
pub(crate) fn render_notice_toast(toast: &NoticeToast, output_w: u32, output_h: u32) -> FloatingPicture {
    const BG_DARK: [u8; 3] = [10, 15, 27];
    const TRACK: [u8; 3] = [26, 36, 58];
    const CYAN: [u8; 3] = [56, 189, 248];
    const PINK: [u8; 3] = [244, 114, 182];
    const OK: [u8; 3] = [52, 211, 153];
    const OK_TXT: [u8; 3] = [209, 250, 229];
    const OFF_TXT: [u8; 3] = [251, 207, 232];
    const KEY_TXT: [u8; 3] = [224, 242, 254];
    const FG: [u8; 3] = [241, 245, 249];

    let key_fs = 10.6;
    let lbl_fs = 12.8;
    let st_fs = 10.6;
    let pad = 13.0;
    let has_key = !toast.keycap.trim().is_empty();
    let has_status = !toast.status.trim().is_empty();
    let key_w = if has_key {
        (Canvas::measure_ink(Face::Ui, key_fs, 800, &toast.keycap).0 + 14.0).max(32.0)
    } else {
        0.0
    };
    let st_w = if has_status {
        (Canvas::measure_ink(Face::Ui, st_fs, 800, &toast.status).0 + 16.0).max(52.0)
    } else {
        0.0
    };
    let lbl_w = Canvas::measure_ink(Face::Ui, lbl_fs, 600, &toast.label).0;

    let max_design_w: f32 = if toast.wide {
        1040.0
    } else if has_status {
        540.0
    } else {
        620.0
    };
    let chrome_w = pad * 2.0
        + if has_key { key_w + 10.0 } else { 0.0 }
        + if has_status { st_w + 12.0 } else { 0.0 };
    let min_design_w: f32 = if toast.wide { 420.0 } else { 312.0 };
    let design_w: f32 = (chrome_w + lbl_w).clamp(min_design_w, max_design_w);
    let lbl_room = (design_w - chrome_w).max(120.0);

    let wrapped_lines = if !toast.wide && !has_status && lbl_w > lbl_room {
        Canvas::wrap_text(Face::Ui, lbl_fs, 600, &toast.label, lbl_room, 2)
    } else {
        vec![toast.label.clone()]
    };
    let two_lines = wrapped_lines.len() >= 2;
    let show_bar = toast.fraction >= 0.0;
    let design_h: f32 = if two_lines {
        58.0
    } else if toast.wide && !show_bar {
        38.0
    } else {
        44.0
    };

    let max_w_frac = if toast.wide { 0.90 } else { 0.64 };
    let k = (output_h as f32 / 1080.0)
        .clamp(0.72, 2.15)
        .min((output_w as f32 * max_w_frac) / design_w);
    let pw = (design_w * k).round().max(1.0) as u32;
    let ph = (design_h * k).round().max(1.0) as u32;

    let mut c = Canvas::new(pw, ph);
    c.k = k;

    let r = 13.0 * k;
    let right_accent = if toast.active_tone { OK } else { PINK };
    c.fill_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r, BG_DARK, 0.90);
    c.radial_glow(pw as f32 * 0.12, ph as f32 * 0.5, 74.0 * k, CYAN, 0.16, r);
    c.radial_glow(pw as f32 * 0.90, ph as f32 * 0.5, 74.0 * k, right_accent, 0.14, r);
    c.stroke_rounded_rect(0.0, 0.0, pw as f32, ph as f32, r, (1.0 * k).max(1.0), CYAN, PINK, 0.36);

    let pill_h = 19.5;
    let pill_y = if two_lines { 14.5 } else { 8.5 };
    if has_key {
        c.pill(
            pad * k,
            pill_y * k,
            key_w * k,
            pill_h * k,
            CYAN,
            0.20,
            CYAN,
            0.78,
            KEY_TXT,
            key_fs * k,
            800,
            &toast.keycap,
        );
    }

    let st_x = design_w - pad - st_w;
    if has_status {
        let (st_accent, st_txt) = if toast.active_tone { (OK, OK_TXT) } else { (PINK, OFF_TXT) };
        c.pill(
            st_x * k,
            pill_y * k,
            st_w * k,
            pill_h * k,
            st_accent,
            0.20,
            st_accent,
            0.78,
            st_txt,
            st_fs * k,
            800,
            &toast.status,
        );
    }

    let lbl_x = pad + if has_key { key_w + 10.0 } else { 0.0 };
    let lbl_max_w = ((if has_status { st_x - 10.0 } else { design_w - pad }) - lbl_x).max(60.0);
    if two_lines {
        for (idx, line) in wrapped_lines.iter().take(2).enumerate() {
            let ly = 8.5 + idx as f32 * 16.5;
            let fit = Canvas::fit_text(Face::Ui, lbl_fs * k, 600, line, lbl_max_w * k);
            c.text_ui(Face::Ui, lbl_x * k, ly * k, lbl_fs * k, 600, FG, 1.0, Align::Left, &fit);
        }
    } else {
        let lbl_fit = Canvas::fit_text(Face::Ui, lbl_fs * k, 600, &toast.label, lbl_max_w * k);
        c.text_ui(Face::Ui, lbl_x * k, 10.5 * k, lbl_fs * k, 600, FG, 1.0, Align::Left, &lbl_fit);
    }

    if show_bar {
        let bar_x = 14.0 * k;
        let bar_y = (design_h - 9.5) * k;
        let bar_w = (design_w - 28.0) * k;
        let bar_h = (3.0 * k).max(2.0);
        c.fill_rounded_rect(bar_x, bar_y, bar_w, bar_h, bar_h * 0.5, TRACK, 0.90);
        let fill_w = (bar_w * toast.fraction.clamp(0.0, 1.0)).max(if toast.fraction > 0.0 { bar_h } else { 0.0 });
        if fill_w > 0.5 {
            c.fill_rounded_gradient_h(bar_x, bar_y, fill_w, bar_h, bar_h * 0.5, CYAN, PINK, 0.98);
        }
    }

    let op = toast.opacity.clamp(0.0, 1.0);
    if op < 0.996 {
        let a_u32 = (op * 255.0).round() as u32;
        for px in &mut c.px {
            px[0] = ((u32::from(px[0]) * a_u32 + 127) / 255) as u8;
            px[1] = ((u32::from(px[1]) * a_u32 + 127) / 255) as u8;
            px[2] = ((u32::from(px[2]) * a_u32 + 127) / 255) as u8;
            px[3] = ((u32::from(px[3]) * a_u32 + 127) / 255) as u8;
        }
    }

    c.into_floating()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perf_cards_and_toasts_render_cleanly_and_export_previews() {
        let mk = |label: &str, value: &str, value_tone: PerfTone| PerfRow {
            label: label.into(),
            value: value.into(),
            label_tone: PerfTone::Muted,
            value_tone,
            bar: None,
            bar_mark: None,
            bar_gradient: false,
            dot: None,
            note: None,
        };
        let compact = PerfView {
            compact: true,
            advanced: Vec::new(),
            gpu_vendor: Some(GpuVendor::Nvidia),
            badge_text: "REMONO-M 2.0.0".into(),
            fps_text: "108".into(),
            native_fps_text: Some("(54)".into()),
            frametime_text: "18.5 ms".into(),
            fg_pill: Some("FG 2x".into()),
            render_line: Some("2560x1440 > 3840x2160".into()),
            graph_style: GraphStyle::Equalizer,
            graph_top_ms: 40.0,
            graph: Vec::new(),
            rows: vec![
                mk("FPS Native AVG 60s", "52.4 FPS", PerfTone::Normal),
                mk("1% Low", "34 FPS  29.4 ms", PerfTone::Accent),
                PerfRow {
                    note: Some("Feche apps que usam muita CPU.".into()),
                    ..mk("Limiter", "CPU (GPU 70%)", PerfTone::Warn)
                },
                mk("GPU", "70%", PerfTone::Accent),
                mk("CPU", "66% | Thr 89%", PerfTone::Warn),
            ],
            vram_stack: None,
            pool_rows: Vec::new(),
            footer_note: None,
        };
        let summary = PerfView {
            compact: false,
            advanced: Vec::new(),
            gpu_vendor: Some(GpuVendor::Nvidia),
            badge_text: "REMONO-X 2.0.0".into(),
            fps_text: "54".into(),
            native_fps_text: None,
            frametime_text: "18.5 ms".into(),
            fg_pill: None,
            render_line: Some("2560x1440 > 3840x2160".into()),
            graph_style: GraphStyle::Equalizer,
            graph_top_ms: 48.0,
            graph: (0..90).map(|i| (0.36 + ((i * 19) % 28) as f32 / 100.0, i == 31 || i == 67)).collect(),
            rows: vec![
                mk("Gameplay", "00:05:01", PerfTone::Accent),
                mk("FPS Native AVG 60s", "52.4 FPS", PerfTone::Normal),
                mk("FPS Native AVG Total", "51.8 FPS", PerfTone::Normal),
                mk("Min / Max (60s)", "38 / 60 FPS (26.3 / 16.6 ms)", PerfTone::Normal),
                mk("1% Low", "34 FPS  29.4 ms", PerfTone::Accent),
                mk("0.1% Low", "27 FPS  37.0 ms", PerfTone::Accent),
                mk("Longest Frame", "18 FPS  54.1 ms", PerfTone::Muted),
                PerfRow {
                    note: Some("Compare a GPU e a thread mais ativa.".into()),
                    ..mk("Limiter", "Misto", PerfTone::Warn)
                },
                mk("GPU", "96%", PerfTone::Accent),
                mk("CPU", "66% Game | 71% PC", PerfTone::Accent),
                mk("Busiest Thread", "84%", PerfTone::Accent),
                mk("RAM Private", "8.9 GB", PerfTone::Accent),
                PerfRow {
                    bar: Some((0.69, [244, 114, 182])),
                    ..mk("VRAM Used", "10.0 / 14.9 GB", PerfTone::Accent)
                },
                mk("Pipelines", "91607", PerfTone::Accent),
            ],
            vram_stack: Some(StackedBar {
                parts: vec![
                    (0.28, [245, 158, 11]),
                    (0.20, [96, 165, 250]),
                    (0.14, [74, 222, 128]),
                    (0.09, [192, 132, 252]),
                ],
                mark: Some(0.92),
            }),
            pool_rows: vec![
                PerfRow { label_tone: PerfTone::Rgb([245, 158, 11]), bar: Some((0.28, [245, 158, 11])), ..mk("Texture Objects", "2.4 GB", PerfTone::Normal) },
                PerfRow { label_tone: PerfTone::Rgb([96, 165, 250]), bar: Some((0.20, [96, 165, 250])), ..mk("Streamed Textures", "1.8 GB", PerfTone::Normal) },
                PerfRow { label_tone: PerfTone::Rgb([192, 132, 252]), bar: Some((0.09, [192, 132, 252])), ..mk("Geometry Buffers", "1.1 GB", PerfTone::Normal) },
            ],
            footer_note: Some("Teste: VIrage Downtown 60s · Modern v2.0 PGO · Series X 1440p RT".into()),
        };
        let mut sparkline = summary.clone();
        sparkline.graph_style = GraphStyle::Sparkline;

        let mut advanced = summary.clone();
        for (label, value) in [
            ("HARDWARE", ""), ("CPU", "Ryzen 7 5700X  8C/16T"), ("GPU", "RTX 5070 Ti  576.40"),
            ("GPU Temp", "64 °C"), ("GPU Clock", "2715 MHz  mem 14001"), ("Potência GPU", "208 / 300 W"),
            ("PCIe Link", "Gen4 x16"), ("DXGI / física", "14.9 / 16.0 GB"), ("RAM do PC", "24.0 / 64.0 GB"),
            ("CONFIGURAÇÃO", ""), ("Perfil / limite", "Series X  ·  120 FPS"), ("Upscaling", "DLSS Quality (67%)"),
            ("Ray Tracing", "RT + RR Ultra"), ("Geração quadros", "Desligado"), ("Reflex", "Desligado"),
            ("FLUIDEZ", ""), ("Janela", "60.0 s  ·  3144 fr"), ("Mediana", "18.9 ms"),
            ("Quadros > 50 ms", "0"), ("Meta 30 / 60 FPS", "100% / 58%"),
        ] {
            advanced.advanced.push(mk(label, value, PerfTone::Normal));
        }

        let compiling = PipelineToast {
            label: "Compilando Pipelines".into(),
            count: "142 / 260".into(),
            fraction: 142.0 / 260.0,
            tick: 7,
            kind: PipelineToastKind::Compiling,
        };
        let loading = PipelineToast {
            label: "Carregando Pipelines".into(),
            count: "640 / 780".into(),
            fraction: 640.0 / 780.0,
            tick: 3,
            kind: PipelineToastKind::Loading,
        };
        let notice = NoticeToast {
            keycap: "SHIFT+F9".into(),
            label: "FasterMP ativo · Use Shift+F9 para o HUD".into(),
            status: "ATIVO".into(),
            active_tone: true,
            fraction: 0.78,
            opacity: 1.0,
            wide: false,
        };
        let info_notice = NoticeToast {
            keycap: "MEMÓRIA".into(),
            label: "RAM operando abaixo da velocidade nominal (XMP/EXPO desativado na BIOS).".into(),
            status: String::new(),
            active_tone: false,
            fraction: 0.65,
            opacity: 1.0,
            wide: false,
        };

        let pc = render(&compact, 2560, 1440, 100);
        let ps = render(&summary, 2560, 1440, 100);
        let psp = render(&sparkline, 2560, 1440, 100);
        let pa = render(&advanced, 2560, 1440, 100);
        let pt_c = render_toast(&compiling, 2560, 1440);
        let pt_l = render_toast(&loading, 2560, 1440);
        let pn = render_notice_toast(&notice, 2560, 1440);
        let pni = render_notice_toast(&info_notice, 2560, 1440);
        let mini = super::super::render_mini_larp(Some(54.0), Some(108.0), Some(18.5), Some(29.4), 1440.0 / 941.0).unwrap();

        assert!(pa.width > ps.width);
        assert_eq!(pt_c.width, pt_l.width);
        assert!(pn.width > 0 && pni.height >= pn.height);

        if let Ok(dir) = std::env::var("REMONO_MODERN_PREVIEW") {
            let _ = std::fs::create_dir_all(&dir);
            for (name, pic) in [
                ("f9-mini-larp-1440p.ppm", &mini),
                ("f9-compact-1440p.ppm", &pc),
                ("f9-equalizer-1440p.ppm", &ps),
                ("f9-sparkline-1440p.ppm", &psp),
                ("f9-advanced-1440p.ppm", &pa),
                ("toast-compiling-1440p.ppm", &pt_c),
                ("toast-loading-1440p.ppm", &pt_l),
                ("toast-notice-hotkey-1440p.ppm", &pn),
                ("toast-notice-info-1440p.ppm", &pni),
            ] {
                let mut ppm = format!("P6\n{} {}\n255\n", pic.width, pic.height).into_bytes();
                for p in &pic.pixels {
                    let bg = [44u16, 78, 108];
                    for (ch, b) in p[..3].iter().zip(bg) {
                        ppm.push(ch.saturating_add((b * u16::from(255 - p[3]) / 255) as u8));
                    }
                }
                std::fs::write(std::path::Path::new(&dir).join(name), ppm).unwrap();
            }
        }
    }
}
