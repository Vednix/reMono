//! Filters of our own behind steps of the engine's, for pictures it makes of a few rays a frame: its fog and smoke ([`fog`]), and what water
//! mirrors ([`water`]). After reference `external/{fog,water}` (GPL-3.0-or-later).
//!
//! The engine's own step runs as ever and ours goes over what it wrote. Where something is not as it has to be, its picture stays, and the log
//! says once why. Fog and smoke is on by default (`LARP_FOG_FILTER=0`, or F1, turns it off); what water mirrors is off until the player asks
//! (F1, `crate::rows`). Both count from the next frame on.
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

use super::engine::Pipe;
use super::recorder::Recorder;
use super::rr;
use super::textures::Tex;

mod fog;
mod water;

static FOG: AtomicBool = AtomicBool::new(true);
static WATER: AtomicBool = AtomicBool::new(false);

/// The player wants the pattern in fog and smoke evened out, or not.
pub(crate) fn ask_fog(on: bool) {
    FOG.store(on, Relaxed);
}

/// The player wants what water mirrors gathered by us, or not.
pub(crate) fn ask_water(on: bool) {
    WATER.store(on, Relaxed);
}

fn held<T>(lock: &'static Mutex<T>) -> MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

fn size(tex: &Tex) -> [u32; 2] {
    [tex.title.width as u32, tex.title.height]
}

/// Says once that it went well, and once why it did not.
fn said(once: &AtomicU8, what: &str, done: Result<(), String>) {
    match done {
        Ok(()) if once.fetch_or(1, Relaxed) & 1 == 0 => tracing::info!("{what}: filtered"),
        Err(why) if once.fetch_or(2, Relaxed) & 2 == 0 => tracing::warn!("{what}: left as the game made it: {why}"),
        _ => {}
    }
}

impl Recorder {
    /// Behind a dispatch: was it one of those steps, ours follows it.
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], right behind it, with nothing more to come into its list: that ends here.
    pub(super) unsafe fn smooth(&mut self, pipe: Pipe) {
        static SAID: [AtomicU8; 2] = [AtomicU8::new(0), AtomicU8::new(0)];
        let [fog, water] = [&FOG, &WATER].map(|on| on.load(Relaxed));
        if !(fog || water) {
            return;
        }
        let Some(hash) = self.hashes()[0] else { return };
        // SAFETY: the caller's.
        unsafe {
            if fog && let Some(moved) = fog::after(hash) {
                said(&SAID[0], "fog and smoke", self.even_fog(pipe, moved));
            } else if water && water::after(hash) && !rr::makes() {
                // (Ray Reconstruction wants the rays as they are, and does this itself.)
                said(&SAID[1], "what water mirrors", self.gather_water(pipe));
            }
        }
    }
}

#[cfg(test)]
#[path = "smooth_tests.rs"]
pub(super) mod tests;
