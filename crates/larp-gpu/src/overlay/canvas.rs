// Ported from the author's own panel (crates/prior fork-gpu/src/host/blend.rs, their prior fork branch).
//! Our F3 panel as the user drew it: two translucent bars over the picture, Windows'
//! own fonts (Segoe UI, and a narrow Bahnschrift where asked for, smoothed), drawn into a premultiplied RGBA picture on the processor and
//! blended over the swap chain's buffer by a small pixel program (the panel of `hud.rs` used to
//! be copied over the picture, which cannot be translucent).

use std::cell::RefCell;

/// How much larger the figures (Bahnschrift) are drawn than the size asked.
pub(crate) const FIGURES: f32 = 1.18;

/// `LARP_FAST_CANVAS` (default ON): AVX2 fixed-point span blending in overlay canvas.
#[inline(always)]
fn opt_fast_canvas() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("LARP_FAST_CANVAS") {
        Ok(v) => {
            let s = v.trim();
            !(s == "0"
                || s.eq_ignore_ascii_case("false")
                || s.eq_ignore_ascii_case("off")
                || s.eq_ignore_ascii_case("no"))
        }
        Err(_) => true,
    })
}

/// Exact AVX2 fixed-point premultiplied alpha blend over `[u8; 4]` RGBA pixels:
/// `dst[c] = (src[c] + (dst[c] * inv + 127) / 255).min(255)` (bit-exact with scalar).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend_span_avx2(span: &mut [[u8; 4]], sr: u16, sg: u16, sb: u16, sa: u16, inv: u16) {
    use std::arch::x86_64::*;
    let inv_v = _mm256_set1_epi16(inv as i16);
    let c127 = _mm256_set1_epi16(127);
    let magic = _mm256_set1_epi16(0x8081u16 as i16);
    let src_v = _mm256_setr_epi16(
        sr as i16, sg as i16, sb as i16, sa as i16,
        sr as i16, sg as i16, sb as i16, sa as i16,
        sr as i16, sg as i16, sb as i16, sa as i16,
        sr as i16, sg as i16, sb as i16, sa as i16,
    );
    let ptr = span.as_mut_ptr() as *mut u8;
    let n = span.len();
    let mut i = 0usize;
    while i + 4 <= n {
        unsafe {
            let p = ptr.add(i * 4);
            let d16 = _mm256_cvtepu8_epi16(_mm_loadu_si128(p as *const __m128i));
            let prod = _mm256_add_epi16(_mm256_mullo_epi16(d16, inv_v), c127);
            let div = _mm256_srli_epi16::<7>(_mm256_mulhi_epu16(prod, magic));
            let sum = _mm256_add_epi16(src_v, div);
            let lo = _mm256_castsi256_si128(sum);
            let hi = _mm256_extracti128_si256::<1>(sum);
            _mm_storeu_si128(p as *mut __m128i, _mm_packus_epi16(lo, hi));
        }
        i += 4;
    }
    for dst in &mut span[i..] {
        dst[0] = (sr + (u16::from(dst[0]) * inv + 127) / 255).min(255) as u8;
        dst[1] = (sg + (u16::from(dst[1]) * inv + 127) / 255).min(255) as u8;
        dst[2] = (sb + (u16::from(dst[2]) * inv + 127) / 255).min(255) as u8;
        dst[3] = (sa + (u16::from(dst[3]) * inv + 127) / 255).min(255) as u8;
    }
}

/// A premultiplied RGBA picture (bytes R, G, B, A).
pub(crate) struct Canvas {
    pub w: u32,
    pub h: u32,
    pub px: Vec<[u8; 4]>,
    /// The face of the texts from here on.
    pub face: Face,
    /// The layout's scale (pixels a reference unit): figures up to 21 units are drawn larger.
    pub k: f32,
}

/// A text's face: Verdana/Segoe UI, or Windows' own Bahnschrift, semibold and a little narrow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Face {
    #[default]
    Plain,
    Names,
    /// Clean modern UI sans-serif (Segoe UI) for glass cards and F10/F9 panels.
    Ui,
}

impl Face {
    /// The name Windows knows it by, and gives back.
    fn name(self) -> &'static str {
        match self {
            Face::Plain => "Verdana",
            Face::Names => "Bahnschrift SemiBold Condensed",
            Face::Ui => "Segoe UI",
        }
    }
}

/// Horizontal placement of a text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Canvas {
        Canvas {
            w,
            h,
            px: vec![[0; 4]; (w * h) as usize],
            face: Face::Plain,
            k: 1.0,
        }
    }

    /// `color` at `alpha` over what is there, at one pixel.
    fn put(&mut self, x: i32, y: i32, [r, g, b]: [u8; 3], alpha: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || alpha <= 0.0 {
            return;
        }
        let a = alpha.min(1.0);
        let i = (y as u32 * self.w + x as u32) as usize;
        let keep = 1.0 - a;
        let p = &mut self.px[i];
        p[0] = (f32::from(r) * a + f32::from(p[0]) * keep).round() as u8;
        p[1] = (f32::from(g) * a + f32::from(p[1]) * keep).round() as u8;
        p[2] = (f32::from(b) * a + f32::from(p[2]) * keep).round() as u8;
        p[3] = (255.0 * a + f32::from(p[3]) * keep).round() as u8;
    }

    /// `text` in Segoe UI of `size` pixels and `weight` (400 normal, 600 semibold, 700 bold),
    /// its cell's top at `y`; returns its width.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        x: f32,
        y: f32,
        size: f32,
        weight: i32,
        color: [u8; 3],
        alpha: f32,
        align: Align,
        text: &str,
    ) -> f32 {
        // (Bahnschrift's condensed figures look smaller than Verdana's labels at one size.)
        let size = if weight >= 600 && size <= 18.0 * self.k {
            size * FIGURES
        } else {
            size
        };
        let Some(found) = GDI.with(|g| {
            let mut g = g.borrow_mut();
            let g = g.get_or_insert_with(Gdi::new);
            // (As the settings menu: figures and headings in Bahnschrift, the rest in Verdana.)
            g.choose(if weight >= 600 {
                Face::Names
            } else {
                self.face
            });
            g.cached(size, weight, text)
        }) else {
            return 0.0;
        };
        let (w, h, mask) = (found.0, found.1, &found.2);
        let x0 = match align {
            Align::Left => x,
            Align::Center => x - w as f32 * 0.5,
            Align::Right => x - w as f32,
        }
        .round() as i32;
        // (Bahnschrift's letters sit higher in their cell: the same middle as Segoe UI's.)
        let lower = if narrow_here(if weight >= 600 {
            Face::Names
        } else {
            self.face
        }) {
            size * 0.08
        } else {
            0.0
        };
        let y0 = (y + lower).round() as i32;
        // A dark halo first (below and to the right, and a lighter one on the other sides), so that
        // small text reads over a bright picture and over a grey one (no backdrop).
        let off = (size / 14.0).round().max(1.0) as i32;
        for (dx, dy, c, a) in [
            (off, off, [0u8, 0, 0], 0.80 * alpha),
            (off, 0, [0u8, 0, 0], 0.55 * alpha),
            (0, off, [0u8, 0, 0], 0.55 * alpha),
            (-off, 0, [0u8, 0, 0], 0.30 * alpha),
            (0, -off, [0u8, 0, 0], 0.30 * alpha),
            (0, 0, color, alpha),
        ] {
            for yy in 0..h {
                for xx in 0..w {
                    let m = mask[(yy * w + xx) as usize];
                    if m > 0 {
                        self.put(
                            x0 + xx as i32 + dx,
                            y0 + yy as i32 + dy,
                            c,
                            a * f32::from(m) / 255.0,
                        );
                    }
                }
            }
        }
        w as f32
    }

    /// Converts this premultiplied RGBA canvas directly into a `FloatingPicture` (zero-copy).
    pub fn into_floating(self) -> super::FloatingPicture {
        super::FloatingPicture {
            width: self.w,
            height: self.h,
            pixels: self.px,
        }
    }

    /// Measures tight non-transparent ink width and height in pixels for crisp badge sizing.
    pub fn measure_ink(face: Face, size: f32, weight: i32, text: &str) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, size);
        }
        GDI.with(|g| {
            let mut g = g.borrow_mut();
            let g = g.get_or_insert_with(Gdi::new);
            g.choose(face);
            let Some(found) = g.cached(size, weight, text) else {
                return (0.0, size);
            };
            let (w, h, mask) = (found.0, found.1, &found.2);
            let Some((x0, y0, x1, y1)) = ink_bounds(w, h, mask) else {
                return (w as f32, h as f32);
            };
            ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32)
        })
    }

    /// Measures `text` width and height in pixels for the given `face`, `size`, and `weight`.
    pub fn measure(face: Face, size: f32, weight: i32, text: &str) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, size);
        }
        GDI.with(|g| {
            let mut g = g.borrow_mut();
            let g = g.get_or_insert_with(Gdi::new);
            g.choose(face);
            g.cached(size, weight, text)
                .map_or((0.0, size), |f| (f.0 as f32, f.1 as f32))
        })
    }

    /// Draws clean anti-aliased text (no heavy black halo) for high-contrast dark glass UI cards.
    /// Returns the drawn width in pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn text_ui(
        &mut self,
        face: Face,
        x: f32,
        y: f32,
        size: f32,
        weight: i32,
        color: [u8; 3],
        alpha: f32,
        align: Align,
        text: &str,
    ) -> f32 {
        if text.is_empty() || alpha <= 0.0 {
            return 0.0;
        }
        let Some(found) = GDI.with(|g| {
            let mut g = g.borrow_mut();
            let g = g.get_or_insert_with(Gdi::new);
            g.choose(face);
            g.cached(size, weight, text)
        }) else {
            return 0.0;
        };
        let (w, h, mask) = (found.0, found.1, &found.2);
        let x0 = match align {
            Align::Left => x,
            Align::Center => x - w as f32 * 0.5,
            Align::Right => x - w as f32,
        }
        .round() as i32;
        let y0 = y.round() as i32;
        for yy in 0..h {
            let py = y0 + yy as i32;
            if py < 0 || py >= self.h as i32 {
                continue;
            }
            let row_off = (yy * w) as usize;
            for xx in 0..w {
                let m = mask[row_off + xx as usize];
                if m > 0 {
                    self.put(x0 + xx as i32, py, color, alpha * f32::from(m) / 255.0);
                }
            }
        }
        w as f32
    }

    /// Draws clean anti-aliased UI text optically centered vertically around `mid_y`
    /// using tight `ink_bounds` (eliminating GDI internal-leading vertical drift).
    #[allow(clippy::too_many_arguments)]
    pub fn text_ui_mid_y(
        &mut self,
        face: Face,
        x: f32,
        mid_y: f32,
        size: f32,
        weight: i32,
        color: [u8; 3],
        alpha: f32,
        align: Align,
        text: &str,
    ) -> f32 {
        if text.is_empty() || alpha <= 0.0 {
            return 0.0;
        }
        let Some(found) = GDI.with(|g| {
            let mut g = g.borrow_mut();
            let g = g.get_or_insert_with(Gdi::new);
            g.choose(face);
            g.cached(size, weight, text)
        }) else {
            return 0.0;
        };
        let (w, h, mask) = (found.0, found.1, &found.2);
        let x0 = match align {
            Align::Left => x,
            Align::Center => x - w as f32 * 0.5,
            Align::Right => x - w as f32,
        }
        .round() as i32;
        let ink_cy = match ink_bounds(w, h, mask) {
            Some((_, iy0, _, iy1)) => (iy0 + iy1 + 1) as f32 * 0.5,
            None => h as f32 * 0.5,
        };
        let y0 = (mid_y - ink_cy).round() as i32;
        for yy in 0..h {
            let py = y0 + yy as i32;
            if py < 0 || py >= self.h as i32 {
                continue;
            }
            let row_off = (yy * w) as usize;
            for xx in 0..w {
                let m = mask[row_off + xx as usize];
                if m > 0 {
                    self.put(x0 + xx as i32, py, color, alpha * f32::from(m) / 255.0);
                }
            }
        }
        w as f32
    }

    /// Clips `text` with `"..."` so its rendered width fits inside `max_w`.
    pub fn fit_text(face: Face, size: f32, weight: i32, text: &str, max_w: f32) -> String {
        if max_w <= 4.0 || text.is_empty() {
            return String::new();
        }
        if Self::measure(face, size, weight, text).0 <= max_w {
            return text.to_owned();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut lo = 0usize;
        let mut hi = chars.len();
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            let mut cand: String = chars[..mid].iter().collect();
            cand.push_str("...");
            if Self::measure(face, size, weight, &cand).0 <= max_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let mut out: String = chars[..lo].iter().collect();
        out.push_str("...");
        out
    }

    /// Word-wraps `text` into at most `max_lines` lines fitting within `max_w`.
    pub fn wrap_text(face: Face, size: f32, weight: i32, text: &str, max_w: f32, max_lines: usize) -> Vec<String> {
        if max_lines == 0 || text.is_empty() || max_w <= 8.0 {
            return Vec::new();
        }
        let mut lines = Vec::new();
        let mut cur = String::new();
        for word in text.split_whitespace() {
            let cand = if cur.is_empty() {
                word.to_owned()
            } else {
                format!("{cur} {word}")
            };
            if Self::measure(face, size, weight, &cand).0 <= max_w {
                cur = cand;
            } else {
                if !cur.is_empty() {
                    lines.push(cur);
                    if lines.len() == max_lines {
                        if let Some(last) = lines.last_mut() {
                            *last = Self::fit_text(face, size, weight, last, max_w);
                        }
                        return lines;
                    }
                }
                cur = word.to_owned();
            }
        }
        if !cur.is_empty() {
            if lines.len() + 1 == max_lines {
                lines.push(Self::fit_text(face, size, weight, &cur, max_w));
            } else {
                lines.push(cur);
            }
        }
        lines
    }

    /// Fast fixed-point premultiplied alpha span fill over `[x0, x1)` on row `py`.
    #[inline]
    fn blend_span(&mut self, py: i32, x0: i32, x1: i32, color: [u8; 3], alpha: f32) {
        if py < 0 || py >= self.h as i32 || x1 <= x0 {
            return;
        }
        let x0 = x0.max(0) as usize;
        let x1 = x1.min(self.w as i32).max(0) as usize;
        if x1 <= x0 {
            return;
        }
        let sa = (alpha.clamp(0.0, 1.0) * 255.0 + 0.5) as u16;
        if sa == 0 {
            return;
        }
        let sr = (u16::from(color[0]) * sa + 127) / 255;
        let sg = (u16::from(color[1]) * sa + 127) / 255;
        let sb = (u16::from(color[2]) * sa + 127) / 255;
        let inv = 255 - sa;
        let row_start = py as usize * self.w as usize + x0;
        let row_end = py as usize * self.w as usize + x1;
        let span = &mut self.px[row_start..row_end];
        if inv == 0 {
            span.fill([sr as u8, sg as u8, sb as u8, 255u8]);
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if span.len() >= 4 && opt_fast_canvas() && std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 checked above.
            unsafe { blend_span_avx2(span, sr, sg, sb, sa, inv) };
            return;
        }
        for dst in span {
            dst[0] = (sr + (u16::from(dst[0]) * inv + 127) / 255).min(255) as u8;
            dst[1] = (sg + (u16::from(dst[1]) * inv + 127) / 255).min(255) as u8;
            dst[2] = (sb + (u16::from(dst[2]) * inv + 127) / 255).min(255) as u8;
            dst[3] = (sa + (u16::from(dst[3]) * inv + 127) / 255).min(255) as u8;
        }
    }

    /// Fast axis-aligned rectangle fill (alpha-blended over canvas).
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [u8; 3], alpha: f32) {
        if w <= 0.0 || h <= 0.0 || alpha <= 0.0 {
            return;
        }
        let x0 = (x.floor() as i32).max(0);
        let y0 = (y.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.w as i32);
        let y1 = ((y + h).ceil() as i32).min(self.h as i32);
        for py in y0..y1 {
            self.blend_span(py, x0, x1, color, alpha);
        }
    }

    /// Horizontal linear gradient rectangle (used for Neon Sunset top accent bar & slider fill).
    #[allow(clippy::too_many_arguments)]
    pub fn fill_gradient_h(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        left: [u8; 3],
        right: [u8; 3],
        alpha: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || alpha <= 0.0 {
            return;
        }
        let x0 = (x.floor() as i32).max(0);
        let y0 = (y.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.w as i32);
        let y1 = ((y + h).ceil() as i32).min(self.h as i32);
        let denom = w.max(1.0);
        for px in x0..x1 {
            let t = ((px as f32 + 0.5 - x) / denom).clamp(0.0, 1.0);
            let col = [
                (f32::from(left[0]) + (f32::from(right[0]) - f32::from(left[0])) * t).round() as u8,
                (f32::from(left[1]) + (f32::from(right[1]) - f32::from(left[1])) * t).round() as u8,
                (f32::from(left[2]) + (f32::from(right[2]) - f32::from(left[2])) * t).round() as u8,
            ];
            for py in y0..y1 {
                self.put(px, py, col, alpha);
            }
        }
    }

    /// Anti-aliased horizontal linear gradient clipped to a rounded rectangle.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_rounded_gradient_h(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        left: [u8; 3],
        right: [u8; 3],
        alpha: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || alpha <= 0.0 {
            return;
        }
        let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let hx = w * 0.5 - r;
        let hy = h * 0.5 - r;
        let x0 = ((x - 1.0).floor() as i32).max(0);
        let y0 = ((y - 1.0).floor() as i32).max(0);
        let x1 = ((x + w + 1.0).ceil() as i32).min(self.w as i32);
        let y1 = ((y + h + 1.0).ceil() as i32).min(self.h as i32);
        let denom = w.max(1.0);
        for px in x0..x1 {
            let t = ((px as f32 + 0.5 - x) / denom).clamp(0.0, 1.0);
            let col = [
                (f32::from(left[0]) + (f32::from(right[0]) - f32::from(left[0])) * t).round() as u8,
                (f32::from(left[1]) + (f32::from(right[1]) - f32::from(left[1])) * t).round() as u8,
                (f32::from(left[2]) + (f32::from(right[2]) - f32::from(left[2])) * t).round() as u8,
            ];
            let dx = (px as f32 + 0.5 - cx).abs() - hx;
            for py in y0..y1 {
                let dy = (py as f32 + 0.5 - cy).abs() - hy;
                let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.put(px, py, col, alpha * cov);
                }
            }
        }
    }

    /// Anti-aliased circular arc stroke with smooth fade along the tail (progress spinner).
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        thickness: f32,
        start_rad: f32,
        sweep_rad: f32,
        color: [u8; 3],
        alpha: f32,
    ) {
        if radius <= 0.0 || thickness <= 0.0 || sweep_rad <= 0.0 || alpha <= 0.0 {
            return;
        }
        let half = thickness * 0.5;
        let reach = radius + half + 1.5;
        let x0 = ((cx - reach).floor() as i32).max(0);
        let y0 = ((cy - reach).floor() as i32).max(0);
        let x1 = ((cx + reach).ceil() as i32).min(self.w as i32);
        let y1 = ((cy + reach).ceil() as i32).min(self.h as i32);
        let tau = std::f32::consts::TAU;
        for py in y0..y1 {
            let dy = py as f32 + 0.5 - cy;
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - cx;
                let r = dx.hypot(dy);
                let ring_cov = (0.5 - ((r - radius).abs() - half)).clamp(0.0, 1.0);
                if ring_cov <= 0.0 {
                    continue;
                }
                let ang = (dy.atan2(dx) - start_rad).rem_euclid(tau);
                if ang <= sweep_rad {
                    let frac = (ang / sweep_rad).clamp(0.0, 1.0);
                    let tail = 0.20 + 0.80 * frac;
                    self.put(px, py, color, alpha * ring_cov * tail);
                }
            }
        }
    }

    /// Anti-aliased line segment with rounded caps (Neon Glass Sparkline curve).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        color: [u8; 3],
        alpha: f32,
    ) {
        if thickness <= 0.0 || alpha <= 0.0 {
            return;
        }
        let half = thickness * 0.5;
        let pad = half + 1.5;
        let bx0 = (x0.min(x1) - pad).floor().max(0.0) as i32;
        let by0 = (y0.min(y1) - pad).floor().max(0.0) as i32;
        let bx1 = ((x0.max(x1) + pad).ceil() as i32).min(self.w as i32);
        let by1 = ((y0.max(y1) + pad).ceil() as i32).min(self.h as i32);
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = vx * vx + vy * vy;
        for py in by0..by1 {
            let fy = py as f32 + 0.5;
            for px in bx0..bx1 {
                let fx = px as f32 + 0.5;
                let t = if len2 > 1e-6 {
                    (((fx - x0) * vx + (fy - y0) * vy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let cx = x0 + vx * t;
                let cy = y0 + vy * t;
                let dist = (fx - cx).hypot(fy - cy) - half;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.put(px, py, color, alpha * cov);
                }
            }
        }
    }

    /// Vertical alpha-fading column fill with optional soft rounded top (Equalizer bars & Sparkline area).
    #[allow(clippy::too_many_arguments)]
    pub fn fill_vertical_fade(
        &mut self,
        x: f32,
        top_y: f32,
        bottom_y: f32,
        w: f32,
        color: [u8; 3],
        top_alpha: f32,
        bottom_alpha: f32,
        round_top: bool,
    ) {
        let h = bottom_y - top_y;
        if w <= 0.0 || h <= 0.0 || (top_alpha <= 0.0 && bottom_alpha <= 0.0) {
            return;
        }
        let x0 = (x.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.w as i32);
        let y0 = (top_y.floor() as i32).max(0);
        let y1 = (bottom_y.ceil() as i32).min(self.h as i32);
        let rad = if round_top { (w * 0.5).min(h * 0.5) } else { 0.0 };
        let cx = x + w * 0.5;
        let inv_h = 1.0 / h.max(1.0);
        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            let t = ((fy - top_y) * inv_h).clamp(0.0, 1.0);
            let a = top_alpha + (bottom_alpha - top_alpha) * t;
            if a <= 0.004 {
                continue;
            }
            if round_top && fy < top_y + rad {
                let dy = (top_y + rad) - fy;
                for px in x0..x1 {
                    let dx = (px as f32 + 0.5 - cx).abs();
                    let dist = dx.hypot(dy) - rad;
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.put(px, py, color, a * cov);
                    }
                }
            } else {
                self.blend_span(py, x0, x1, color, a);
            }
        }
    }

    /// Anti-aliased SDF rounded rectangle fill (interior uses fast integer spans; SDF only on corners/edges).
    #[allow(clippy::too_many_arguments)]
    pub fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: [u8; 3],
        alpha: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || alpha <= 0.0 {
            return;
        }
        let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let hx = w * 0.5 - r;
        let hy = h * 0.5 - r;
        let x0 = ((x - 1.0).floor() as i32).max(0);
        let y0 = ((y - 1.0).floor() as i32).max(0);
        let x1 = ((x + w + 1.0).ceil() as i32).min(self.w as i32);
        let y1 = ((y + h + 1.0).ceil() as i32).min(self.h as i32);
        let inner_x0 = ((x + r + 1.0).ceil() as i32).clamp(x0, x1);
        let inner_x1 = ((x + w - r - 1.0).floor() as i32).clamp(inner_x0, x1);
        let edge_x0 = ((x + 1.5).ceil() as i32).clamp(x0, x1);
        let edge_x1 = ((x + w - 1.5).floor() as i32).clamp(edge_x0, x1);
        let inner_y0 = ((y + r + 1.0).ceil() as i32).clamp(y0, y1);
        let inner_y1 = ((y + h - r - 1.0).floor() as i32).clamp(inner_y0, y1);

        for py in y0..y1 {
            if py >= inner_y0 && py < inner_y1 {
                let dy = (py as f32 + 0.5 - cy).abs() - hy;
                for px in x0..edge_x0 {
                    let dx = (px as f32 + 0.5 - cx).abs() - hx;
                    let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.put(px, py, color, alpha * cov);
                    }
                }
                self.blend_span(py, edge_x0, edge_x1, color, alpha);
                for px in edge_x1..x1 {
                    let dx = (px as f32 + 0.5 - cx).abs() - hx;
                    let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.put(px, py, color, alpha * cov);
                    }
                }
            } else {
                let dy = (py as f32 + 0.5 - cy).abs() - hy;
                let flat_cov = (0.5 - (dy - r)).clamp(0.0, 1.0);
                for px in x0..inner_x0 {
                    let dx = (px as f32 + 0.5 - cx).abs() - hx;
                    let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.put(px, py, color, alpha * cov);
                    }
                }
                if flat_cov > 0.0 {
                    self.blend_span(py, inner_x0, inner_x1, color, alpha * flat_cov);
                }
                for px in inner_x1..x1 {
                    let dx = (px as f32 + 0.5 - cx).abs() - hx;
                    let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.put(px, py, color, alpha * cov);
                    }
                }
            }
        }
    }

    /// Anti-aliased SDF rounded rectangle border stroke (jumps directly over empty interior).
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        thickness: f32,
        left: [u8; 3],
        right: [u8; 3],
        alpha: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || thickness <= 0.0 || alpha <= 0.0 {
            return;
        }
        let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let hx = w * 0.5 - r;
        let hy = h * 0.5 - r;
        let x0 = ((x - 1.0).floor() as i32).max(0);
        let y0 = ((y - 1.0).floor() as i32).max(0);
        let x1 = ((x + w + 1.0).ceil() as i32).min(self.w as i32);
        let y1 = ((y + h + 1.0).ceil() as i32).min(self.h as i32);
        let same = left == right;
        let denom = w.max(1.0);
        let pad_band = r + thickness + 2.0;
        let inner_y0 = ((y + pad_band).ceil() as i32).clamp(y0, y1);
        let inner_y1 = ((y + h - pad_band).floor() as i32).clamp(inner_y0, y1);
        let side_band = thickness + 2.0;
        let side_x0 = ((x + side_band).ceil() as i32).clamp(x0, x1);
        let side_x1 = ((x + w - side_band).floor() as i32).clamp(side_x0, x1);

        let mut stroke_px = |px: i32, py: i32, dy: f32| {
            let dx = (px as f32 + 0.5 - cx).abs() - hx;
            let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
            let outer = (0.5 - dist).clamp(0.0, 1.0);
            let inner = (0.5 - (dist + thickness)).clamp(0.0, 1.0);
            let cov = (outer - inner).clamp(0.0, 1.0);
            if cov > 0.0 {
                let col = if same {
                    left
                } else {
                    let t = ((px as f32 + 0.5 - x) / denom).clamp(0.0, 1.0);
                    [
                        (f32::from(left[0]) + (f32::from(right[0]) - f32::from(left[0])) * t).round() as u8,
                        (f32::from(left[1]) + (f32::from(right[1]) - f32::from(left[1])) * t).round() as u8,
                        (f32::from(left[2]) + (f32::from(right[2]) - f32::from(left[2])) * t).round() as u8,
                    ]
                };
                self.put(px, py, col, alpha * cov);
            }
        };

        for py in y0..y1 {
            let dy = (py as f32 + 0.5 - cy).abs() - hy;
            if py >= inner_y0 && py < inner_y1 {
                for px in x0..side_x0 {
                    stroke_px(px, py, dy);
                }
                for px in side_x1..x1 {
                    stroke_px(px, py, dy);
                }
            } else {
                for px in x0..x1 {
                    stroke_px(px, py, dy);
                }
            }
        }
    }

    /// Subtle ambient corner glow inside a glass card (sqrt-free squared falloff for fast hover redraws).
    #[allow(clippy::too_many_arguments)]
    pub fn radial_glow(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        color: [u8; 3],
        peak_alpha: f32,
        clip_r: f32,
    ) {
        if radius <= 1.0 || peak_alpha <= 0.0 {
            return;
        }
        let x0 = ((cx - radius).floor() as i32).max(0);
        let y0 = ((cy - radius).floor() as i32).max(0);
        let x1 = ((cx + radius).ceil() as i32).min(self.w as i32);
        let y1 = ((cy + radius).ceil() as i32).min(self.h as i32);
        let r2 = radius * radius;
        let inv_r2 = 1.0 / r2;
        let w = self.w as f32;
        let h = self.h as f32;
        let hx = w * 0.5 - clip_r;
        let hy = h * 0.5 - clip_r;
        let mcx = w * 0.5;
        let mcy = h * 0.5;
        let cr = f32::from(color[0]);
        let cg = f32::from(color[1]);
        let cb = f32::from(color[2]);
        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            let dy_g = fy - cy;
            let dy2 = dy_g * dy_g;
            if dy2 >= r2 {
                continue;
            }
            let dy_c = (fy - mcy).abs() - hy;
            let in_y_clip = dy_c <= -1.0;
            let row_base = py as usize * self.w as usize;
            for px in x0..x1 {
                let fx = px as f32 + 0.5;
                let dx_g = fx - cx;
                let d2 = dx_g * dx_g + dy2;
                if d2 >= r2 {
                    continue;
                }
                let clip_cov = if in_y_clip && (fx - mcx).abs() - hx <= -1.0 {
                    1.0
                } else {
                    let dx_c = (fx - mcx).abs() - hx;
                    let dist_c = dx_c.max(0.0).hypot(dy_c.max(0.0)) + dx_c.max(dy_c).min(0.0) - clip_r;
                    (0.5 - dist_c).clamp(0.0, 1.0)
                };
                if clip_cov <= 0.0 {
                    continue;
                }
                let fall = 1.0 - d2 * inv_r2;
                let a = peak_alpha * fall * fall * clip_cov;
                if a > 0.004 {
                    let p = &mut self.px[row_base + px as usize];
                    let inv = 1.0 - a;
                    p[0] = (cr * a + f32::from(p[0]) * inv).min(255.0) as u8;
                    p[1] = (cg * a + f32::from(p[1]) * inv).min(255.0) as u8;
                    p[2] = (cb * a + f32::from(p[2]) * inv).min(255.0) as u8;
                    p[3] = (255.0 * a + f32::from(p[3]) * inv).min(255.0) as u8;
                }
            }
        }
    }

    /// Pill badge with rounded fill, crisp 1px border, and optically ink-centered text.
    #[allow(clippy::too_many_arguments)]
    pub fn pill(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fill: [u8; 3],
        fill_a: f32,
        border: [u8; 3],
        border_a: f32,
        text_col: [u8; 3],
        font_size: f32,
        weight: i32,
        label: &str,
    ) {
        let r = h * 0.5;
        self.fill_rounded_rect(x, y, w, h, r, fill, fill_a);
        self.stroke_rounded_rect(x, y, w, h, r, (h / 20.0).max(1.0), border, border, border_a);
        if label.is_empty() {
            return;
        }
        let Some(found) = GDI.with(|g| {
            let mut g = g.borrow_mut();
            let g = g.get_or_insert_with(Gdi::new);
            g.choose(Face::Ui);
            g.cached(font_size, weight, label)
        }) else {
            return;
        };
        let (tw, th, mask) = (found.0, found.1, &found.2);
        let (ink_cx, ink_cy) = match ink_bounds(tw, th, mask) {
            Some((ix0, iy0, ix1, iy1)) => (
                (ix0 + ix1 + 1) as f32 * 0.5,
                (iy0 + iy1 + 1) as f32 * 0.5,
            ),
            None => (tw as f32 * 0.5, th as f32 * 0.5),
        };
        let x0 = (x + w * 0.5 - ink_cx).round() as i32;
        let y0 = (y + h * 0.5 - ink_cy).round() as i32;
        for yy in 0..th {
            let py = y0 + yy as i32;
            if py < 0 || py >= self.h as i32 {
                continue;
            }
            let row_off = (yy * tw) as usize;
            for xx in 0..tw {
                let m = mask[row_off + xx as usize];
                if m > 0 {
                    self.put(x0 + xx as i32, py, text_col, f32::from(m) / 255.0);
                }
            }
        }
    }

    /// Anti-aliased filled circle (for slider thumb).
    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: [u8; 3], alpha: f32) {
        let x0 = ((cx - radius - 1.0).floor() as i32).max(0);
        let y0 = ((cy - radius - 1.0).floor() as i32).max(0);
        let x1 = ((cx + radius + 1.0).ceil() as i32).min(self.w as i32);
        let y1 = ((cy + radius + 1.0).ceil() as i32).min(self.h as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let d = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy) - radius;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.put(px, py, color, alpha * cov);
                }
            }
        }
    }
}

/// Finds the tight bounding box `(min_x, min_y, max_x, max_y)` of visible ink pixels (`> 16`)
/// so pill badges center uppercase labels optically without GDI's trailing/descender padding bias.
fn ink_bounds(w: u32, h: u32, mask: &[u8]) -> Option<(u32, u32, u32, u32)> {
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    for y in 0..h {
        let row = (y * w) as usize;
        for x in 0..w {
            if mask[row + x as usize] > 16 {
                if x < min_x { min_x = x; }
                if x > max_x { max_x = x; }
                if y < min_y { min_y = y; }
                if y > max_y { max_y = y; }
            }
        }
    }
    (min_x <= max_x && min_y <= max_y).then_some((min_x, min_y, max_x, max_y))
}

/// Whether this thread's GDI draws `face` in one of Bahnschrift's.
fn narrow_here(face: Face) -> bool {
    face != Face::Plain
        && GDI.with(|g| {
            g.borrow()
                .as_ref()
                .is_some_and(|g| g.found.get(&face) == Some(&true))
        })
}

fn is_digit(unit: u16) -> bool {
    (u16::from(b'0')..=u16::from(b'9')).contains(&unit)
}

/// Whether a text is laid out digit by digit: Segoe UI's semibold digits differ in width (its
/// regular and bold ones do not). (Not with a surrogate pair, which must not be split.)
fn tabular(weight: i32, wide: &[u16]) -> bool {
    weight == 600
        && wide.iter().any(|&u| is_digit(u))
        && !wide.iter().any(|u| (0xD800..0xE000).contains(u))
}

thread_local! {
    static GDI: RefCell<Option<Gdi>> = const { RefCell::new(None) };
}

/// A memory device context with a 32-bit picture to draw text into, and the fonts made so far.
struct Gdi {
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    bits: *mut u8,
    bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    bw: u32,
    bh: u32,
    fonts: Vec<((Face, u32, i32), windows_sys::Win32::Graphics::Gdi::HFONT)>,
    /// The face of the texts now, and which of the narrow ones Windows has (each asked once).
    face: Face,
    found: std::collections::HashMap<Face, bool>,
    /// Texts drawn before (labels repeat every picture; numbers often do).
    cache: std::collections::HashMap<(Face, u32, i32, String), std::rc::Rc<(u32, u32, Vec<u8>)>>,
}

impl Drop for Gdi {
    /// The painting thread ends with its panel: what it made is given back.
    fn drop(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::{DeleteDC, DeleteObject};
        // SAFETY: our DC, deleted first so that nothing of ours is selected into a live one,
        // then the bitmap and the fonts we made; none is used after.
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
            for &(_, font) in &self.fonts {
                DeleteObject(font);
            }
        }
    }
}

impl Gdi {
    fn new() -> Gdi {
        use windows_sys::Win32::Graphics::Gdi::*;
        let (bw, bh) = (6144u32, 512u32);
        // SAFETY: a memory DC and a DIB section of our own, selected into it for the run.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = bw as i32;
            bi.bmiHeader.biHeight = -(bh as i32);
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            SelectObject(dc, bmp);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0x00FF_FFFF);
            Gdi {
                dc,
                bits: bits.cast(),
                bitmap: bmp,
                bw,
                bh,
                fonts: Vec::new(),
                face: Face::Plain,
                found: std::collections::HashMap::new(),
                cache: std::collections::HashMap::new(),
            }
        }
    }

    /// The face for the texts from here on: `face` if Windows gives it (it gives another for a
    /// name it has not got, which is asked back), else Segoe UI.
    fn choose(&mut self, face: Face) {
        use windows_sys::Win32::Graphics::Gdi::GetTextFaceW;
        if face != Face::Plain && !self.found.contains_key(&face) {
            self.face = face;
            self.font(20.0, 400);
            let mut name = [0u16; 64];
            // SAFETY: our DC, with the font just selected; the buffer and its length.
            let n = unsafe { GetTextFaceW(self.dc, name.len() as i32, name.as_mut_ptr()) };
            let got = String::from_utf16_lossy(&name[..(n.max(0) as usize).min(name.len())]);
            self.found
                .insert(face, got.trim_end_matches('\0') == face.name());
        }
        let here = self.found.get(&face) == Some(&true);
        self.face = if here { face } else { Face::Plain };
    }

    fn font(&mut self, size: f32, weight: i32) {
        use windows_sys::Win32::Graphics::Gdi::*;
        let key = (self.face, size.round() as u32, weight);
        let font = match self.fonts.iter().find(|f| f.0 == key) {
            Some(f) => f.1,
            None => {
                let face: Vec<u16> = self.face.name().encode_utf16().chain([0]).collect();
                // SAFETY: a plain font creation; kept for the run.
                let f = unsafe {
                    CreateFontW(
                        -(key.1 as i32),
                        0,
                        0,
                        0,
                        weight,
                        0,
                        0,
                        0,
                        u32::from(DEFAULT_CHARSET),
                        u32::from(OUT_TT_PRECIS),
                        u32::from(CLIP_DEFAULT_PRECIS),
                        u32::from(ANTIALIASED_QUALITY),
                        u32::from(VARIABLE_PITCH | FF_SWISS),
                        face.as_ptr(),
                    )
                };
                self.fonts.push((key, f));
                f
            }
        };
        // SAFETY: our DC and a font of ours.
        unsafe { SelectObject(self.dc, font) };
    }

    /// How many times as large a text of `size` is drawn before it is brought down: GDI fits
    /// small letters to the pixels, which opened holes in words ("Tem p"); drawn large and
    /// averaged down they keep their shapes. Less for a text too tall for the picture.
    fn times(&self, size: f32) -> u32 {
        let cap = if size >= 20.0 { 2 } else { 4 };
        (self.bh / (size.round().max(1.0) as u32 * 2)).clamp(1, cap)
    }

    /// Where each character of `wide` goes in the font selected when every digit takes the same
    /// room (a narrower one in its middle), and the whole width: a live figure
    /// keeps its size and place as it changes.
    fn places(&self, wide: &[u16]) -> (Vec<i32>, u32) {
        use windows_sys::Win32::Graphics::Gdi::GetTextExtentPoint32W;
        let width = |unit: u16| {
            let mut sz = windows_sys::Win32::Foundation::SIZE::default();
            // SAFETY: our DC; one character.
            unsafe { GetTextExtentPoint32W(self.dc, &unit, 1, &mut sz) };
            sz.cx.max(0)
        };
        let cell = (u16::from(b'0')..=u16::from(b'9'))
            .map(width)
            .max()
            .unwrap_or(0);
        let mut x = 0;
        let places = wide
            .iter()
            .map(|&unit| {
                let own = width(unit);
                let room = if is_digit(unit) { cell } else { own };
                let at = x + (room - own) / 2;
                x += room;
                at
            })
            .collect();
        (places, x.max(0) as u32)
    }

    /// [`Gdi::draw`], kept: a text drawn before is not drawn again.
    fn cached(
        &mut self,
        size: f32,
        weight: i32,
        text: &str,
    ) -> Option<std::rc::Rc<(u32, u32, Vec<u8>)>> {
        let key = (
            self.face,
            (size * 4.0).round() as u32,
            weight,
            text.to_owned(),
        );
        if let Some(found) = self.cache.get(&key) {
            return Some(found.clone());
        }
        if self.cache.len() > 2000 {
            self.cache.clear();
        }
        let made = std::rc::Rc::new(self.draw(size, weight, text)?);
        self.cache.insert(key, made.clone());
        Some(made)
    }

    /// The text's coverage, one byte a pixel: (width, height, mask).
    fn draw(&mut self, size: f32, weight: i32, text: &str) -> Option<(u32, u32, Vec<u8>)> {
        use windows_sys::Win32::Graphics::Gdi::*;
        if self.dc.is_null() || self.bits.is_null() || text.is_empty() {
            return None;
        }
        let times = self.times(size);
        self.font(size.round() * times as f32, weight);
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut sz = windows_sys::Win32::Foundation::SIZE::default();
        // SAFETY: our DC, its DIB's memory (bw x bh x 4 bytes), the string and its length.
        unsafe {
            GetTextExtentPoint32W(self.dc, wide.as_ptr(), wide.len() as i32, &mut sz);
            let places =
                (self.face == Face::Plain && tabular(weight, &wide)).then(|| self.places(&wide));
            if let Some((_, total)) = &places {
                sz.cx = *total as i32;
            }
            // The picture's size once brought down (a little room right and under for what
            // reaches past the text's own), and the large one that gives it.
            let (w, h) = (
                ((sz.cx.max(1) as u32).div_ceil(times) + 4).min(self.bw / times),
                ((sz.cy.max(1) as u32).div_ceil(times) + 2).min(self.bh / times),
            );
            let (lw, lh) = (w * times, h * times);
            for row in 0..lh {
                std::ptr::write_bytes(
                    self.bits.add((row * self.bw * 4) as usize),
                    0,
                    (lw * 4) as usize,
                );
            }
            if let Some((places, _)) = &places {
                for (unit, &at) in wide.iter().zip(places) {
                    TextOutW(self.dc, at, 0, unit, 1);
                }
            } else {
                TextOutW(self.dc, 0, 0, wide.as_ptr(), wide.len() as i32);
            }
            GdiFlush();
            let mut sum = vec![0u32; (w * h) as usize];
            for row in 0..lh {
                for col in 0..lw {
                    let p = self.bits.add(((row * self.bw + col) * 4) as usize);
                    let cover = (*p).max(*p.add(1)).max(*p.add(2));
                    sum[((row / times) * w + col / times) as usize] += u32::from(cover);
                }
            }
            // (Thin strokes averaged down look faint: lifted a little.)
            let whole = (times * times * 255) as f32;
            let mask = sum
                .iter()
                .map(|&v| ((v as f32 / whole).powf(0.8) * 255.0).round() as u8)
                .collect();
            Some((w, h, mask))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn blend_span_avx2_matches_scalar_bit_exact() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        for len in [0usize, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 64] {
            let mut seed = 0x1234_5678u32 ^ (len as u32);
            let mut next = || {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            };
            let base: Vec<[u8; 4]> = (0..len).map(|_| [next(), next(), next(), next()]).collect();
            for sa in [1u16, 2, 63, 127, 128, 191, 254] {
                let inv = 255 - sa;
                for color in [[0u8, 0, 0], [255, 255, 255], [70, 204, 255], [253, 116, 175]] {
                    let sr = (u16::from(color[0]) * sa + 127) / 255;
                    let sg = (u16::from(color[1]) * sa + 127) / 255;
                    let sb = (u16::from(color[2]) * sa + 127) / 255;
                    let mut scalar = base.clone();
                    for dst in &mut scalar {
                        dst[0] = (sr + (u16::from(dst[0]) * inv + 127) / 255).min(255) as u8;
                        dst[1] = (sg + (u16::from(dst[1]) * inv + 127) / 255).min(255) as u8;
                        dst[2] = (sb + (u16::from(dst[2]) * inv + 127) / 255).min(255) as u8;
                        dst[3] = (sa + (u16::from(dst[3]) * inv + 127) / 255).min(255) as u8;
                    }
                    let mut avx = base.clone();
                    unsafe { blend_span_avx2(&mut avx, sr, sg, sb, sa, inv) };
                    assert_eq!(avx, scalar, "mismatch len={len} sa={sa} color={color:?}");
                }
            }
        }
    }

    #[test]
    fn into_floating_preserves_dimensions_and_pixels_zero_copy() {
        let mut c = Canvas::new(16, 4);
        c.fill_rect(2.0, 1.0, 10.0, 2.0, [70, 204, 255], 0.5);
        let expected = c.px.clone();
        let fp = c.into_floating();
        assert_eq!(fp.width, 16);
        assert_eq!(fp.height, 4);
        assert_eq!(fp.pixels, expected);
    }
}
