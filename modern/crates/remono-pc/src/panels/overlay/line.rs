//! The frame rate in a compact Neon Sunset Glass capsule at the top (F4, "FPS at the top")
//! while the F9 panel is off. Uses the canonical `remono_ui::render_mini_larp` renderer.
use std::sync::Arc;

use super::super::Pane;
use super::super::remono_ui;
use crate::settings;

#[derive(Default)]
pub(in super::super) struct Line;

impl Line {
    /// Renders the compact F4 Neon Sunset FPS capsule at the top corner.
    pub(in super::super) fn pane(&mut self, frame: Option<f32>, shown: Option<u32>, picture: [u32; 2]) -> Option<Arc<Pane>> {
        let ms = frame.filter(|&v| v > 0.001)?;
        let native_fps = 1000.0 / ms;
        let k = ((picture[1] as f32 / 1080.0).clamp(0.72, 2.2) * settings::panel_scale().clamp(0.75, 2.0)).clamp(0.65, 3.0);
        let pic = remono_ui::render_mini_larp(
            Some(native_fps),
            shown.map(f64::from),
            Some(ms),
            None,
            k,
        )?;
        let inset = ((16.0 * (picture[1] as f32 / 1080.0)).round() as u32).clamp(8, 32);
        let at_x = if settings::panel_left() {
            inset.min(picture[0].saturating_sub(pic.width))
        } else {
            picture[0].saturating_sub(pic.width + inset)
        };
        Some(Arc::new(remono_ui::to_pane([at_x, inset], pic)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_renders_neon_sunset_fps_capsule() {
        assert!(Line::default().pane(None, None, [2560, 1440]).is_none());
        let pane = Line::default().pane(Some(16.9), Some(118), [2560, 1440]).unwrap();
        assert!(pane.size[0] >= 160 && pane.size[1] >= 32);
        assert!(pane.at[0] + pane.size[0] <= 2560);
    }
}
