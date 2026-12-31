//! Pre-upscaler isolated firefly / dark-speck clamp (`shaders/lone.hlsl`) when hardware ray tracing is off.
//!
//! Without hardware ray tracing, single-pixel bright/dark shading outliers can be treated as fine detail
//! by FSR/XeSS/DLSS and shimmer across frames. This pass filters into an auxiliary copy without mutating
//! the title's own color buffer. Opt out via `LARP_REMONO_NON_RT_DESPIKE=0`.
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use super::clock;
use super::passes::{Is, Pass, Seen, plain, texture, turn};
use super::textures::Tex;

const PROGRAM: &[u8] = include_bytes!("../../shaders/lone.dxil");
/// Maximum luminance ratio allowed relative to the brightest of the eight neighbours.
const MOST: f32 = 2.0;

struct Copy {
    texture: ID3D12Resource,
    of: ([u32; 2], DXGI_FORMAT),
}

#[derive(Default)]
struct Kept {
    pass: Option<Pass>,
    copy: Option<Copy>,
    /// Recently retired copies kept alive while prior command lists may still reference them.
    left: Vec<(Instant, Copy)>,
    broken: bool,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Kept {}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

fn parse_enabled(raw: Option<&str>) -> bool {
    !raw.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !super::rays() && parse_enabled(std::env::var("LARP_REMONO_NON_RT_DESPIKE").ok().as_deref());
        if on {
            tracing::info!("reMono (LARP_REMONO_NON_RT_DESPIKE): Non-RT pre-upscaler firefly clamp enabled ok=true");
        }
        on
    })
}

/// Returns a filtered copy of `color` (in `Is::Home` state before and after) when Non-RT despike is active.
pub(super) fn without(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, color: &Tex, render: [u32; 2]) -> Option<ID3D12Resource> {
    if !wanted() {
        return None;
    }
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let kept = kept.get_or_insert_default();
    if kept.broken {
        return None;
    }
    let format = plain(DXGI_FORMAT(color.view_format(0, false, 0).unwrap_or(color.format) as i32));
    match record(kept, device, list, (&color.resource, format), [color.title.width as u32, color.title.height], render) {
        Ok(copy) => Some(copy),
        Err(why) => {
            kept.broken = true;
            tracing::warn!("reMono (LARP_REMONO_NON_RT_DESPIKE): disabled after error: {why}");
            None
        }
    }
}

fn record(kept: &mut Kept, device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, color: Seen, size: [u32; 2], render: [u32; 2]) -> Result<ID3D12Resource, String> {
    clock::part("non-rt despike");
    let of = (size, color.1);
    kept.left.retain(|(since, _)| since.elapsed() < Duration::from_secs(5));
    if kept.copy.as_ref().is_some_and(|c| c.of != of) {
        kept.left.extend(kept.copy.take().map(|c| (Instant::now(), c)));
    }
    if kept.pass.is_none() {
        kept.pass = Some(Pass::new(device, PROGRAM, 3, 1, 1)?);
    }
    if kept.copy.is_none() {
        kept.copy = Some(Copy { texture: texture(device, size, color.1)?, of });
    }
    let (Some(pass), Some(Copy { texture: into, .. })) = (&mut kept.pass, &kept.copy) else {
        return Err("despike shader not initialized".into());
    };
    turn(list, color.0, Is::Home, Is::Read);
    turn(list, into, Is::Home, Is::Written);
    pass.run(device, list, &[render[0], render[1], MOST.to_bits()], &[Some(color)], &[(into, color.1)], render.map(|s| s.div_ceil(8)));
    turn(list, into, Is::Written, Is::Home);
    turn(list, color.0, Is::Read, Is::Home);
    Ok(into.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_rt_despike_defaults_on_and_honors_opt_out() {
        assert!(parse_enabled(None));
        assert!(parse_enabled(Some("1")));
        assert!(!parse_enabled(Some("0")));
        assert!(!parse_enabled(Some("off")));
        assert!(!parse_enabled(Some("false")));
        assert!(PROGRAM.starts_with(b"DXBC"));
    }
}
