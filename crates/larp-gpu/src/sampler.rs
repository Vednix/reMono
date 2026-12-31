//! Samplers as the host describes them, from the console's sampler
//! description (`CreateSamplerX`), which names the hardware's sampler
//! fields. (Immediate samplers in shader code come decoded with the
//! translation.)

use windows::Win32::Graphics::Direct3D12::*;

/// The fields both forms share.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fields {
    /// Point 0, bilinear 1, anisotropic point 2, anisotropic bilinear 3.
    mag: u32,
    min: u32,
    /// None 0, point 1, linear 2.
    mip: u32,
    /// Plain 0, minimum 1, maximum 2.
    mode: u32,
    /// Host address modes.
    address: [u32; 3],
    anisotropy: u32,
    /// Host comparison function.
    compare: u32,
    min_lod: f32,
    max_lod: f32,
    bias: f32,
    border: [f32; 4],
}

impl Fields {
    fn host(&self) -> D3D12_SAMPLER_DESC {
        self.host_with_aniso(aniso_16x_enabled())
    }

    fn host_with_aniso(&self, force_aniso_16x: bool) -> D3D12_SAMPLER_DESC {
        let linear = |f: u32| u32::from(f == 1 || f == 3);
        // A 1-tap anisotropic point sampler (`mag == 2 && min == 2 && anisotropy <= 1`)
        // must stay point-sampled rather than being promoted to 16x anisotropic.
        let one_tap = self.mag == 2 && self.min == 2 && self.anisotropy <= 1;
        let orig_aniso = (self.mag >= 2 || self.min >= 2) && !one_tap;
        // The console compares when the instruction says so, with the
        // sampler's function; the host needs a comparison sampler for that.
        // A sampler given a real test (less ... greater-or-equal) is one;
        // never, always and none are plain samplers.
        const LESS: u32 = 2;
        const GREATER_EQUAL: u32 = 7;
        let compares = (LESS..=GREATER_EQUAL).contains(&self.compare);
        let reduction = match self.mode {
            1 => 2,
            2 => 3,
            _ => u32::from(compares),
        };
        let promote_aniso = force_aniso_16x
            && !one_tap
            && !compares
            && self.mode == 0
            && self.mip != 0
            && self.max_lod > self.min_lod
            && (orig_aniso || (self.mag == 1 && self.min == 1 && self.mip == 2));
        let aniso = orig_aniso || promote_aniso;
        let filter = if aniso {
            0x55
        } else {
            linear(self.min) << 4 | linear(self.mag) << 2 | u32::from(self.mip == 2)
        };
        D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER((reduction << 7 | filter) as i32),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(self.address[0] as i32),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(self.address[1] as i32),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(self.address[2] as i32),
            // community branch 94e3ef8: leave LARP_MIP_BIAS to the shared host policy.
            MipLODBias: self.bias,
            MaxAnisotropy: if promote_aniso {
                16
            } else if aniso {
                self.anisotropy.clamp(1, 16)
            } else {
                1
            },
            ComparisonFunc: D3D12_COMPARISON_FUNC(self.compare.max(1) as i32),
            BorderColor: self.border,
            MinLOD: self.min_lod,
            // Without a mip filter the console samples mip 0 only.
            MaxLOD: if self.mip == 0 {
                self.min_lod
            } else {
                self.max_lod
            },
        }
    }
}

static VRAM_KNOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static VRAM_ULTRA_TIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MESH_EMU_HOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Records the selected adapter's effective VRAM budget and mesh-emulation
/// status before static samplers are primed, avoiding any `cardmem::look()`
/// <-> `host::host()` lock cycle.
pub(crate) fn init_vram_budget(vram_bytes: u64, mesh_emulated: bool) {
    let ultra = vram_bytes > 0 && vram_bytes < (5 << 30);
    VRAM_ULTRA_TIGHT.store(ultra, std::sync::atomic::Ordering::Relaxed);
    MESH_EMU_HOST.store(mesh_emulated, std::sync::atomic::Ordering::Relaxed);
    VRAM_KNOWN.store(true, std::sync::atomic::Ordering::Release);
    let on = aniso_16x_enabled();
    tracing::info!(
        on,
        ultra_tight = ultra,
        mesh_emulated,
        "samplers: 16x anisotropic world filtering floor (LARP_REMONO_ANISO_16X / LARP_ANISO_16X)"
    );
}

/// Resolves `LARP_ANISO_16X` policy (`auto`: enabled on `>= 5 GiB` hardware-mesh
/// GPUs, off on 4 GB-class or mesh-emulated GPUs to preserve sampling/bandwidth
/// headroom unless explicitly enabled).
#[cfg(test)]
fn parse_aniso_16x_policy(raw: Option<&str>, ultra_tight: bool) -> bool {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => !ultra_tight,
    }
}

fn aniso_16x_env_override() -> Option<bool> {
    static ENV_OVERRIDE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *ENV_OVERRIDE.get_or_init(|| {
        match crate::remono_env("LARP_REMONO_ANISO_16X", Some("LARP_ANISO_16X"))
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("0" | "off" | "false" | "no") => Some(false),
            Some("1" | "on" | "true" | "yes") => Some(true),
            _ => None,
        }
    })
}

pub(crate) fn aniso_16x_enabled() -> bool {
    if let Some(v) = aniso_16x_env_override() {
        return v;
    }
    if VRAM_KNOWN.load(std::sync::atomic::Ordering::Acquire) {
        return !VRAM_ULTRA_TIGHT.load(std::sync::atomic::Ordering::Relaxed)
            && !MESH_EMU_HOST.load(std::sync::atomic::Ordering::Relaxed);
    }
    let asked = crate::cardmem::asked_budget();
    !(asked > 0 && asked < (5 << 30))
}

/// `LARP_SECONDARY_MIP_BIAS`: include the console's secondary sampler LOD bias
/// (word 12) when building host samplers. Defaults on; `0` / `off` disables it
/// for matched visual comparisons.
fn secondary_bias_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::perf_flags::env_bool(&ON, "LARP_SECONDARY_MIP_BIAS", "secondary sampler mip bias")
}

/// Secondary bias is signed 1.4. Combine the title fields before the
/// shared host policy runs, preserving a lone primary (including -0).
fn level_bias(primary: f32, secondary: f32, use_secondary: bool) -> f32 {
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let primary = finite(primary);
    let secondary = if use_secondary {
        finite(secondary).clamp(-2.0, 31.0 / 16.0)
    } else {
        0.0
    };
    let sum = if secondary == 0.0 { primary } else { primary + secondary };
    sum.clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX)
}

/// The console's sampler description (27 words): flags, magnification,
/// minification, mip and depth filters, filter mode, three address modes,
/// minimum and maximum LOD, LOD bias, secondary bias, anisotropy, its bias
/// and threshold, comparison, border color, then tuning words.
pub(crate) fn console(words: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    let f = |i: usize| f32::from_bits(words[i]);
    Fields {
        mag: words[1],
        min: words[2],
        mip: words[3],
        mode: words[5],
        address: [words[6], words[7], words[8]],
        min_lod: f(9),
        max_lod: f(10),
        bias: level_bias(f(11), f(12), secondary_bias_enabled()),
        anisotropy: words[13],
        compare: words[16],
        border: [f(17), f(18), f(19), f(20)],
    }
    .host()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combine_bias_words_before_host_policy() {
        let mut words = [0; 27];
        for (primary, secondary, expected) in [
            (0.0f32, -1.5f32, -1.5f32),
            (-0.25, -2.0, -2.25),
            (-0.0, -0.0, -0.0),
            (1.0, 31.0 / 16.0, 2.9375),
            (1.0, 3.0, 2.9375),
            (f32::NAN, -4.0, -2.0),
            (0.5, f32::INFINITY, 0.5),
            (f32::NEG_INFINITY, f32::NAN, 0.0),
            (15.0, 1.0, D3D12_MIP_LOD_BIAS_MAX),
            (-15.0, -2.0, D3D12_MIP_LOD_BIAS_MIN),
            (f32::MAX, 0.0, D3D12_MIP_LOD_BIAS_MAX),
        ] {
            words[11] = primary.to_bits();
            words[12] = secondary.to_bits();
            assert_eq!(console(&words).MipLODBias.to_bits(), expected.to_bits());
        }
    }

    #[test]
    fn disabled_secondary_bias_ignores_word_12_and_preserves_primary() {
        assert_eq!(level_bias(0.0, -1.5, false).to_bits(), 0.0f32.to_bits());
        assert_eq!(level_bias(-0.0, -1.5, false).to_bits(), (-0.0f32).to_bits());
        assert_eq!(level_bias(-0.25, -2.0, false).to_bits(), (-0.25f32).to_bits());
        assert_eq!(level_bias(f32::NAN, -2.0, false).to_bits(), 0.0f32.to_bits());
    }

    #[test]
    fn console_passes_title_bias_to_the_shared_policy_unchanged() {
        let mut words = [0; 27];
        words[10] = 8.0f32.to_bits();
        for filters in [[1, 1, 2], [3, 3, 2], [0, 0, 1], [1, 1, 0]] {
            words[1..=3].copy_from_slice(&filters);
            for bias in [-1.5f32, -0.0, 0.5] {
                words[11] = bias.to_bits();
                assert_eq!(console(&words).MipLODBias.to_bits(), words[11]);
            }
        }
    }

    #[test]
    fn aniso_16x_promotes_trilinear_world_samplers_and_skips_point_compare_and_single_mip() {
        let base = Fields {
            mag: 1,
            min: 1,
            mip: 2,
            mode: 0,
            address: [1, 1, 1],
            anisotropy: 1,
            compare: 1,
            min_lod: 0.0,
            max_lod: 16.0,
            bias: 0.0,
            border: [0.0; 4],
        };
        let promoted = base.host_with_aniso(true);
        assert_eq!(promoted.Filter.0, 0x55);
        assert_eq!(promoted.MaxAnisotropy, 16);
        assert_eq!(base.host_with_aniso(false).MaxAnisotropy, 1);

        // Comparison sampler must never be promoted.
        let cmp = Fields { compare: 4, ..base }.host_with_aniso(true);
        assert_eq!(cmp.MaxAnisotropy, 1);
        // Min/Max reduction sampler must never be promoted.
        let red = Fields { mode: 1, ..base }.host_with_aniso(true);
        assert_eq!(red.MaxAnisotropy, 1);
        // Point sampler and single-mip sampler must stay untouched.
        let pt = Fields { mag: 0, min: 0, ..base }.host_with_aniso(true);
        assert_eq!(pt.MaxAnisotropy, 1);
        let single_mip = Fields { mip: 0, ..base }.host_with_aniso(true);
        assert_eq!(single_mip.MaxAnisotropy, 1);
        let flat_lod = Fields { min_lod: 3.0, max_lod: 3.0, ..base }.host_with_aniso(true);
        assert_eq!(flat_lod.MaxAnisotropy, 1);
        // 1-tap anisotropic point sampler must remain point-sampled, not 16x.
        let one_tap = Fields { mag: 2, min: 2, anisotropy: 1, ..base }.host_with_aniso(true);
        assert_eq!(one_tap.MaxAnisotropy, 1);
        assert_ne!(one_tap.Filter.0, 0x55);

        // Auto policy: off on 4 GB-class GPUs, on for >= 5 GiB, explicit overrides win.
        assert!(!parse_aniso_16x_policy(None, true));
        assert!(parse_aniso_16x_policy(None, false));
        assert!(parse_aniso_16x_policy(Some("1"), true));
        assert!(!parse_aniso_16x_policy(Some("0"), false));
    }
}
