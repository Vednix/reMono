//! Canonical reMono Neon Sunset Glass overlay renderer (ported directly from
//! reMono v1.3.5 `crates/larp-gpu/src/overlay/{canvas,perf_ui,limiter,sensors}.rs`).
//!
//! Zero D3D12.X dependency: rasterizes premultiplied RGBA8 into [`FloatingPicture`]
//! using GDI32 + AVX2, then converts directly to [`crate::panels::Pane`] (BGRA `u32`
//! premultiplied) for swapchain compositing or `UpdateLayeredWindow` layered pills.

pub(crate) mod canvas;
pub(crate) mod limiter;
pub(crate) mod perf_ui;
pub(crate) mod sensors;

use crate::panels::Pane;

/// A transparent floating HUD panel drawn as premultiplied RGBA8 pixels.
pub(crate) struct FloatingPicture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<[u8; 4]>,
}

/// Converts a premultiplied RGBA8 [`FloatingPicture`] into a swapchain [`Pane`]
/// (premultiplied BGRA `u32`: `a << 24 | r << 16 | g << 8 | b`).
pub(crate) fn to_pane(at: [u32; 2], pic: FloatingPicture) -> Pane {
    let texels = bgra_u32(&pic);
    Pane { at, size: [pic.width, pic.height], texels }
}

/// Converts a premultiplied RGBA8 [`FloatingPicture`] into premultiplied BGRA `u32`
/// texels for both swapchain [`Pane`] and Win32 `UpdateLayeredWindow`.
pub(crate) fn bgra_u32(pic: &FloatingPicture) -> Vec<u32> {
    let n = pic.pixels.len();
    let mut out = Vec::with_capacity(n);
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 verified; `out` has capacity `n` and `pixels` has `n` valid `[u8; 4]` elements.
            unsafe {
                bgra_u32_avx2(pic.pixels.as_ptr().cast::<u8>(), out.as_mut_ptr(), n);
                out.set_len(n);
            }
            return out;
        }
    }
    out.extend(
        pic.pixels
            .iter()
            .map(|&[r, g, b, a]| u32::from_le_bytes([b, g, r, a])),
    );
    out
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn bgra_u32_avx2(src: *const u8, dst: *mut u32, n: usize) {
    use std::arch::x86_64::*;
    // Swizzle [R, G, B, A] -> [B, G, R, A] (little-endian u32 = a<<24 | r<<16 | g<<8 | b) for 8 pixels at once.
    let shuf = _mm256_setr_epi8(
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15,
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15,
    );
    let mut i = 0usize;
    let chunks = n & !7;
    while i < chunks {
        // SAFETY: `i + 8 <= n`, unaligned loads/stores on valid buffers.
        let v = unsafe { _mm256_loadu_si256(src.add(i * 4).cast::<__m256i>()) };
        let b = _mm256_shuffle_epi8(v, shuf);
        unsafe { _mm256_storeu_si256(dst.add(i).cast::<__m256i>(), b) };
        i += 8;
    }
    while i < n {
        // SAFETY: `i < n`.
        let p = unsafe { src.add(i * 4).cast::<[u8; 4]>().read() };
        unsafe { dst.add(i).write(u32::from_le_bytes([p[2], p[1], p[0], p[3]])) };
        i += 1;
    }
}

/// Canonical VRAM pool utility colors (matching reMono v1.3.5 `overlay.rs`).
pub(crate) const fn free_rgb() -> [u8; 3] {
    [60, 74, 96]
}

pub(crate) const fn other_rgb() -> [u8; 3] {
    [96, 108, 125]
}

pub(crate) const fn unnamed_rgb() -> [u8; 3] {
    [34, 41, 54]
}

/// Span tone used by [`render_mini_larp`] and [`render_boot_strip`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripTone {
    Value,
    Dim,
    Heading,
    Rgb([u8; 3]),
}

/// Embedded 32×32 RGBA official reMono icon for the Mini F9 capsule (`remono-icon.png`).
const MINI_ICON_RGBA: &[u8] = include_bytes!("remono_mini_icon.rgba");
const MINI_ICON_DIM: usize = 32;

fn blit_mini_icon(canvas: &mut canvas::Canvas, dst_x: f32, dst_y: f32, size_px: f32) {
    if MINI_ICON_RGBA.len() != MINI_ICON_DIM * MINI_ICON_DIM * 4 || size_px < 2.0 {
        return;
    }
    let x0 = dst_x.floor().max(0.0) as u32;
    let y0 = dst_y.floor().max(0.0) as u32;
    let x1 = (dst_x + size_px).ceil().min(canvas.w as f32) as u32;
    let y1 = (dst_y + size_px).ceil().min(canvas.h as f32) as u32;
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
            canvas.fill_rect(px as f32, py as f32, 1.0, 1.0, [r, g, b], a);
        }
    }
}

/// Renders the canonical reMono Mini top capsule (`[logo] 108 FPS (54 Native) | 18.5 ms | 1% 34`),
/// pixel-identical to `v1.3.5` `overlay.rs::mini_strip` with the embedded reMono brand icon.
pub(crate) fn render_mini_larp(
    native_fps: Option<f32>,
    fg_fps: Option<f64>,
    avg_ms: Option<f32>,
    one_pct_ms: Option<f32>,
    k: f32,
) -> Option<FloatingPicture> {
    use canvas::{Align, Canvas, Face};

    let mut spans: Vec<(String, StripTone)> = Vec::new();
    if let Some(fg_rate) = fg_fps {
        spans.push((format!("{fg_rate:.0}"), StripTone::Value));
        spans.push(("FPS".into(), StripTone::Dim));
        if let Some(nf) = native_fps {
            spans.push((format!("({nf:.0} Native)"), StripTone::Rgb([56, 189, 248])));
        }
    } else {
        spans.push((native_fps.map_or_else(|| "--".into(), |f| format!("{f:.0}")), StripTone::Value));
        spans.push(("FPS".into(), StripTone::Dim));
    }
    if let Some(ms) = avg_ms {
        spans.push(("|".into(), StripTone::Dim));
        spans.push((format!("{ms:.1}"), StripTone::Value));
        spans.push(("ms".into(), StripTone::Dim));
        if let Some(one) = one_pct_ms {
            spans.push(("|".into(), StripTone::Dim));
            spans.push(("1%".into(), StripTone::Dim));
            spans.push((format!("{:.0}", 1000.0 / one.max(0.001)), StripTone::Rgb([56, 189, 248])));
        }
    }

    let height_v: f32 = 34.0;
    let height = (height_v * k).ceil() as u32;
    let max_w: f32 = 720.0;
    let max_w_px = (max_w * k).ceil() as u32;

    let pad_x: f32 = 10.0;
    // Official reMono logo icon (20x20 logical) on the left of the Mini capsule.
    let icon_v: f32 = 20.0;
    let icon_gap: f32 = 8.0;
    let mut measure_x = pad_x + icon_v + icon_gap;
    for (idx, (text, tone)) in spans.iter().enumerate() {
        if idx > 0 {
            measure_x += if text == "|" || spans[idx - 1].0 == "|" { 7.5 } else { 4.5 };
        }
        if text == "|" {
            measure_x += 1.5;
            continue;
        }
        let is_native = text.starts_with('(');
        let (face, sz, wt) = if is_native {
            (Face::Ui, 11.5 * k, 700)
        } else if *tone == StripTone::Dim {
            (Face::Ui, 11.2 * k, 600)
        } else {
            (Face::Names, 16.0 * k, 700)
        };
        let (tw, _) = Canvas::measure(face, sz, wt, text);
        measure_x += tw / k;
    }
    let width_v = (measure_x + pad_x).ceil();
    let width = (width_v * k).ceil() as u32;
    if width == 0 || width > max_w_px {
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

    // Blit the official reMono icon cleanly on the left of the Mini capsule.
    let icon_px = icon_v * k;
    let icon_y = ((height as f32 - icon_px) * 0.5).max(1.0);
    blit_mini_icon(&mut pill, pad_x * k, icon_y, icon_px);

    let mut x = pad_x + icon_v + icon_gap;
    for (idx, (text, tone)) in spans.iter().enumerate() {
        if idx > 0 {
            x += if text == "|" || spans[idx - 1].0 == "|" { 7.5 } else { 4.5 };
        }
        if text == "|" {
            pill.fill_rect(x * k, 7.5 * k, 1.2 * k, (height_v - 15.0) * k, BORDER, 0.26);
            x += 1.5;
            continue;
        }
        let is_native = text.starts_with('(');
        let (face, sz, wt, color, y_off) = if is_native {
            let col = match *tone {
                StripTone::Rgb(rgb) => rgb,
                _ => CYAN,
            };
            (Face::Ui, 11.5 * k, 700, col, 1.2)
        } else if *tone == StripTone::Dim {
            (Face::Ui, 11.2 * k, 600, [156, 174, 200], 1.4)
        } else {
            let col = match *tone {
                StripTone::Rgb(rgb) => rgb,
                StripTone::Heading => PINK,
                _ => [246, 250, 255],
            };
            (Face::Names, 16.0 * k, 700, col, 0.0)
        };
        let (tw, th) = Canvas::measure(face, sz, wt, text);
        let ty = ((height as f32 - th) * 0.5 + y_off * k).max(1.0);
        pill.text_ui(face, x * k, ty, sz, wt, color, 1.0, Align::Left, text);
        x += tw / k;
    }

    Some(pill.into_floating())
}

/// Renders the exact 68 px tall boot-curtain label strip consumed by `boot.cpp`
/// (`remono_splash`), matching `v1.3.5` `overlay.rs::mini_strip` at `k = 2.0`.
pub(crate) fn render_boot_strip(text: &str, heading: bool, k: f32) -> Option<FloatingPicture> {
    use canvas::{Align, Canvas, Face};

    let height_v: f32 = 34.0;
    let height = (height_v * k).ceil() as u32;
    let max_w: f32 = 680.0;
    let max_w_px = (max_w * k).ceil() as u32;

    let pad_x: f32 = 12.0;
    let (tw, th) = Canvas::measure(Face::Names, 16.0 * k, 700, text);
    let width_v = (pad_x + tw / k + pad_x).ceil();
    let width = (width_v * k).ceil() as u32;
    if width == 0 || width > max_w_px {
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

    let color = if heading { PINK } else { [246, 250, 255] };
    let ty = ((height as f32 - th) * 0.5).max(1.0);
    pill.text_ui(Face::Names, pad_x * k, ty, 16.0 * k, 700, color, 1.0, Align::Left, text);
    Some(pill.into_floating())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_pane_converts_premultiplied_rgba_to_bgra_u32() {
        let pic = FloatingPicture {
            width: 2,
            height: 1,
            pixels: vec![[0x12, 0x34, 0x56, 0xAB], [0xFF, 0x00, 0x80, 0xFF]],
        };
        let pane = to_pane([10, 20], pic);
        assert_eq!(pane.at, [10, 20]);
        assert_eq!(pane.size, [2, 1]);
        assert_eq!(pane.texels, vec![0xAB12_3456, 0xFFFF_0080]);
    }

    #[test]
    fn mini_larp_renders_at_all_standard_resolutions() {
        for height in [720u32, 1080, 1440, 2160] {
            let k = height as f32 / 941.0;
            let pic = render_mini_larp(Some(54.0), Some(108.0), Some(18.5), Some(29.4), k).unwrap();
            assert!(pic.width > 0 && pic.width < height);
            assert!(pic.height > 0 && pic.height < height / 16);
        }
    }
}
