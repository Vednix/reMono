//! Recording-time capture for per-frame character hair color lookup textures.
//!
//! Each frame the title updates two small hair-palette textures from a reused
//! CPU staging buffer. When frame pacing runs near 30 FPS, deferring the CPU
//! read until command-list submission allows the next frame's rows to overwrite
//! the source buffer in place, causing grey or mismatched hair flashes.
//!
//! Detecting the two texture resource pointers from the hair-resolve compute
//! shader's descriptor table (`VIEWS_AT`) lets `CopyTextureRegion` capture
//! those two uploads immediately while recording (`LARP_HAIR_AT_RECORD=0` opts out).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use crate::descriptor::View;

/// Byte offsets of the two hair-palette SRVs inside root descriptor table 0.
pub(crate) const VIEWS_AT: [u64; 2] = [31 * 32, 32 * 32];

struct Tables([AtomicUsize; 2]);

static TABLES: Tables = Tables::new();

#[inline]
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !matches!(
            std::env::var("LARP_HAIR_AT_RECORD").ok().as_deref().map(str::trim),
            Some("0" | "false" | "off" | "no" | "FALSE" | "OFF" | "NO")
        )
    })
}

impl Tables {
    const fn new() -> Self {
        Self([const { AtomicUsize::new(0) }; 2])
    }

    fn note(&self, views: [Option<View>; 2]) {
        for (slot, view) in self.0.iter().zip(views) {
            if let Some(View::Shader(resource, _)) = view
                && slot.load(Relaxed) != resource
            {
                slot.store(resource, Relaxed);
            }
        }
    }

    #[inline]
    fn holds(&self, resource: usize) -> bool {
        resource != 0 && self.0.iter().any(|t| t.load(Relaxed) == resource)
    }

    fn forget(&self, resource: usize) {
        for slot in &self.0 {
            if slot.load(Relaxed) == resource {
                let _ = slot.compare_exchange(resource, 0, Relaxed, Relaxed);
            }
        }
    }
}

/// Returns true if `hash` is one of the 8 hair-resolve compute shaders.
pub(crate) fn resolves(hash: &str) -> bool {
    matches!(
        hash,
        "1c8165626a581de4"
            | "0ccc14877cbec21e"
            | "a83a0864ccef9b67"
            | "738350c1a01b713a"
            | "d240837d597ce9d1"
            | "f7fecc64e2b98ed5"
            | "0c0380d9ec648626"
            | "54bcc8478432ba15"
    )
}

/// Records the hair-palette texture pointers bound to a hair-resolve dispatch.
pub(crate) fn note(views: [Option<View>; 2]) {
    if enabled() {
        TABLES.note(views);
    }
}

/// Clears a released title `Resource` address so a recycled allocation is not misidentified.
pub(crate) fn forget(resource: usize) {
    if resource != 0 {
        TABLES.forget(resource);
    }
}

/// Returns true when a `CopyTextureRegion` upload targets one of the tracked
/// hair-palette textures (never a placed-footprint buffer) and should be copied
/// at recording time rather than deferred until submission.
#[inline]
pub(crate) fn read_at_recording(dst_is_footprint: bool, resource: usize) -> bool {
    if dst_is_footprint || resource == 0 || !enabled() {
        return false;
    }
    let hit = TABLES.holds(resource);
    if hit {
        static LOGGED: std::sync::Once = std::sync::Once::new();
        LOGGED.call_once(|| {
            tracing::info!("hair palettes: capturing uploads at recording time (LARP_HAIR_AT_RECORD)");
        });
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_only_shader_views_from_latest_resolve() {
        let tables = Tables::new();
        assert!(!tables.holds(0) && !tables.holds(0x10));
        tables.note([Some(View::Shader(0x10, None)), Some(View::Shader(0x20, None))]);
        assert!(tables.holds(0x10) && tables.holds(0x20) && !tables.holds(0x30));
        tables.note([None, Some(View::Constant(0x30, 256))]);
        assert!(tables.holds(0x10) && tables.holds(0x20) && !tables.holds(0x30));
        tables.note([Some(View::Shader(0x40, None)), None]);
        assert!(tables.holds(0x40) && !tables.holds(0x10));
    }

    #[test]
    fn forgets_only_released_resource() {
        let tables = Tables::new();
        tables.note([Some(View::Shader(0x10, None)), Some(View::Shader(0x20, None))]);
        tables.forget(0x10);
        tables.forget(0x30);
        assert!(!tables.holds(0x10) && tables.holds(0x20));
    }

    #[test]
    fn footprint_destinations_stay_deferred() {
        TABLES.note([Some(View::Shader(0x7a10, None)), Some(View::Shader(0x7a20, None))]);
        assert!(read_at_recording(false, 0x7a10) && read_at_recording(false, 0x7a20));
        assert!(!read_at_recording(true, 0x7a10));
        assert!(!read_at_recording(false, 0x7a30) && !read_at_recording(false, 0));
        forget(0x7a10);
        forget(0x7a20);
    }

    #[test]
    fn matches_exact_hair_resolve_hashes() {
        assert!(resolves("1c8165626a581de4") && resolves("54bcc8478432ba15"));
        assert!(!resolves("9a33a94e28209a2f") && !resolves("1c81") && !resolves(""));
    }
}
