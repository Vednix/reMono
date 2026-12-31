//! reMono Modern pure-CPU optimization suite ported from reMono Legado.
//!
//! Installed right after `render::install()` so every byte-verified patch
//! automatically skips any function already replaced by the native D3D12
//! renderer. Every optimization can be disabled individually via
//! `LARP_REMONO_*=0` (or all at once via `LARP_REMONO_CPU_OPTS=0`).

mod cas_opt;
mod native_jobs;
mod occlusion_recomp;
mod quick_wins;
mod re_patches;

fn master_enabled() -> bool {
    !std::env::var("LARP_REMONO_CPU_OPTS")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
}

/// Installs all verified pure-CPU micro-optimizations on retail build `1.0.2.1`.
///
/// # Safety
/// Must be called on the startup thread before title threads begin executing.
pub(crate) unsafe fn install(base: usize, info: &remono_pe::ImageInfo) {
    if !master_enabled() {
        tracing::info!("reMono CPU optimizations disabled by LARP_REMONO_CPU_OPTS=0");
        return;
    }
    let build = crate::title::BUILD;
    re_patches::remono_re_patches(build, base);
    occlusion_recomp::install(build, base);
    cas_opt::install(build, base, info);
    // SAFETY: startup thread before title threads run (see `install` contract).
    unsafe { quick_wins::install(build, base) };
    tracing::info!("reMono CPU optimization suite ready (LARP_REMONO_CPU_OPTS=1)");
}
