//! Decoupled online subsystem stub for reMono Modern Phase 1.
//!
//! Multiplayer in reMono is managed through external mods (e.g. FasterMP) via the Launcher.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub mod menu;

#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub id: u32,
    pub name: String,
    pub pos: [f32; 3],
    pub in_vehicle: bool,
    pub health_pct: u8,
}

static SETTINGS: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn install(settings: PathBuf) {
    let _ = SETTINGS.set(settings);
}

pub fn settings() -> Option<&'static Path> {
    SETTINGS.get().map(PathBuf::as_path)
}

pub fn active() -> bool {
    false
}

pub fn attached() -> bool {
    false
}

pub fn status() -> String {
    "Multiplayer is managed via external mods in reMono.".to_owned()
}

pub fn players() -> Vec<Player> {
    Vec::new()
}

pub fn chat() -> Vec<String> {
    Vec::new()
}

pub fn leave() {}
