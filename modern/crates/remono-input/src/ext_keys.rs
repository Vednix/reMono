//! Clean-room input extension stub (`GPL-3.0-or-later`).
//!
//! Keyboard and mouse input is handled natively by [`crate::mnk`] (with
//! `vehicle_auto_center = auto` by default), alongside XInput, DualSense,
//! DualShock 4, and SDL3 controllers.

use std::path::{Path, PathBuf};
use crate::keys::Keys;

/// Radians per mouse count reference constant.
pub const RADIANS: f32 = 0.0007;

/// Always `false`: native `mnk` handles keyboard and mouse directly.
pub fn on() -> bool {
    false
}

pub fn file() -> Option<PathBuf> {
    None
}

pub(crate) fn install(_base: usize, _game: &Path) {}

pub(crate) fn confirms(_held: Keys) -> bool {
    false
}

pub(crate) fn takes_pads() -> bool {
    false
}

pub(crate) fn map_open() -> bool {
    false
}

pub fn mouse(_name: &str) -> Option<String> {
    None
}

pub fn set_mouse(_name: &str, _value: &str) -> Result<PathBuf, String> {
    Err("external key extension is disabled in reMono Modern".to_owned())
}

pub fn reset() -> Result<PathBuf, String> {
    Err("external key extension is disabled in reMono Modern".to_owned())
}

pub(crate) mod pad {
    use std::ffi::c_void;

    pub(crate) fn set_forced_prompts(_style: u8) {}
    pub(crate) fn set_nintendo_pad(_on: bool) {}
    pub(crate) fn panel_changed(_window: *mut c_void) {}
    pub(crate) fn pressed_for_the_player() {}
    pub(crate) fn button(_pad: *mut c_void, _number: u32, _held: u32) {}
    pub(crate) fn trigger(_pad: *mut c_void, _number: u32, _pull: f32, _rest: f32, _end: f32) {}
    pub(crate) fn sticks(_pad: *mut c_void, _left: [f32; 2], _right: [f32; 2]) {}
    pub(crate) fn map_drag(_x: f32, _y: f32) {}
    pub(crate) fn map_zoom(_delta: f32) {}
    pub(crate) fn interface_at(_place: [f32; 4]) {}
}

/// Clean-room linear throttle ramp (`GasRiseMs` in `bindings.ini`).
#[derive(Default)]
pub(crate) struct GasRamp {
    started_ms: Option<u64>,
}

impl GasRamp {
    pub(crate) fn step(&mut self, now_ms: u64, active: bool, rise_ms: u16) -> f32 {
        if !active {
            self.started_ms = None;
            return 0.0;
        }
        if rise_ms == 0 {
            self.started_ms = Some(now_ms);
            return 1.0;
        }
        let start = *self.started_ms.get_or_insert(now_ms);
        let elapsed = now_ms.saturating_sub(start) as f32;
        (elapsed / f32::from(rise_ms)).clamp(0.0, 1.0)
    }
}
