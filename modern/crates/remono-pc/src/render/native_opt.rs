//! Runtime DXIL shader overrides double-verified by serialized BLAKE3 binding digest and `PSV0`/`SFI0`.
//!
//! Runs directly over existing `render.pack` entries with zero pack rebuild.
//! Opt out via `LARP_REMONO_NATIVE_SHADERS=0`.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::desc::Stage;

struct OptShader {
    hash: u64,
    stage: Stage,
    expected_binds: &'static str,
    nvidia_only: bool,
    dxil: &'static [u8],
}

static SHADERS: &[OptShader] = &[
    OptShader { hash: 0x3711_fdad_4565_38a1, stage: Stage::Pixel, expected_binds: "29de5d2dc6a5a9cc", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/3711fdad456538a1.pixel.dxil") },
    OptShader { hash: 0x3711_fdad_4565_38a1, stage: Stage::Quad, expected_binds: "2b5a498b7e774c44", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/3711fdad456538a1.quad-mask-pixel.dxil") },
    OptShader { hash: 0x422b_8982_321f_5205, stage: Stage::Compute, expected_binds: "1de968086fdc61b2", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/422b8982321f5205.compute.dxil") },
    OptShader { hash: 0x488b_335d_556e_f168, stage: Stage::Pixel, expected_binds: "da0336e6bc753d99", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/488b335d556ef168.pixel.dxil") },
    OptShader { hash: 0x488b_335d_556e_f168, stage: Stage::Quad, expected_binds: "8b0a24977a5f5db1", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/488b335d556ef168.quad-mask-pixel.dxil") },
    OptShader { hash: 0x64ea_0f34_28db_6a24, stage: Stage::Pixel, expected_binds: "2c31cb2df531d714", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/64ea0f3428db6a24.pixel.dxil") },
    OptShader { hash: 0x64ea_0f34_28db_6a24, stage: Stage::Quad, expected_binds: "420737f8a32d2ece", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/64ea0f3428db6a24.quad-mask-pixel.dxil") },
    OptShader { hash: 0x6539_386a_badf_88c7, stage: Stage::Pixel, expected_binds: "fe1dde6629a58531", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/6539386abadf88c7.pixel.dxil") },
    OptShader { hash: 0x6539_386a_badf_88c7, stage: Stage::Quad, expected_binds: "d7b4eda29c838200", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/6539386abadf88c7.quad-mask-pixel.dxil") },
    OptShader { hash: 0x84ca_b312_955c_0693, stage: Stage::Compute, expected_binds: "abc0ab29a968e087", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/84cab312955c0693.compute.dxil") },
    OptShader { hash: 0x93cb_d0fb_e56c_13e3, stage: Stage::Compute, expected_binds: "9abbfed6490d9af0", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/93cbd0fbe56c13e3.compute.dxil") },
    OptShader { hash: 0xe5e9_af2b_bd2c_006a, stage: Stage::Pixel, expected_binds: "98e705dc77e77434", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/e5e9af2bbd2c006a.pixel.dxil") },
    OptShader { hash: 0xe5e9_af2b_bd2c_006a, stage: Stage::Quad, expected_binds: "9b1b8957a1868ca4", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/e5e9af2bbd2c006a.quad-mask-pixel.dxil") },
    OptShader { hash: 0xe6d8_226a_6870_f577, stage: Stage::Compute, expected_binds: "7a24bd7ee69b7b4a", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/e6d8226a6870f577.compute.dxil") },
    OptShader { hash: 0x18bb_b989_c875_c8fb, stage: Stage::Mesh, expected_binds: "1ba8627acbc9b0ea", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/18bbb989c875c8fb.mesh.dxil") },
    OptShader { hash: 0x6800_ca45_31a4_15e8, stage: Stage::Quad, expected_binds: "a00ff4bc84da1c5b", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/6800ca4531a415e8.quad-mask-pixel.dxil") },
    OptShader { hash: 0x7bde_fdfd_e461_f6e3, stage: Stage::Pixel, expected_binds: "424d2e3960730684", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/7bdefdfde461f6e3.pixel.dxil") },
    OptShader { hash: 0x7bde_fdfd_e461_f6e3, stage: Stage::Quad, expected_binds: "06273df02bf5ba90", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/7bdefdfde461f6e3.quad-mask-pixel.dxil") },
    OptShader { hash: 0x3b47_1c12_2be7_9b3e, stage: Stage::Compute, expected_binds: "2b5799969c905409", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/3b471c122be79b3e.compute.dxil") },
    OptShader { hash: 0x2f03_a2df_1050_3cef, stage: Stage::Compute, expected_binds: "262d988e35347c52", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/2f03a2df10503cef.compute.dxil") },
    OptShader { hash: 0xd9fc_b8a4_425f_c59b, stage: Stage::Quad, expected_binds: "18a7f39701bc0114", nvidia_only: true, dxil: include_bytes!("../../shaders/native_opt/d9fcb8a4425fc59b.quad-mask-pixel.dxil") },
    OptShader { hash: 0x9146_291b_38ea_9ce1, stage: Stage::Compute, expected_binds: "0e5f8ae5df1a1bca", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/9146291b38ea9ce1.compute.dxil") },
    OptShader { hash: 0x41b1_fbed_3ee9_b8ff, stage: Stage::Mesh, expected_binds: "6ff622d7dfe76b91", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/41b1fbed3ee9b8ff.mesh.dxil") },
    OptShader { hash: 0xb36c_288f_ccc7_67b0, stage: Stage::Pixel, expected_binds: "e8a59a624a5e5615", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/b36c288fccc767b0.pixel.dxil") },
    OptShader { hash: 0xb36c_288f_ccc7_67b0, stage: Stage::Quad, expected_binds: "d689bb90d49978ec", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/b36c288fccc767b0.quad-mask-pixel.dxil") },
    OptShader { hash: 0x4ee6_e34d_8e00_8c63, stage: Stage::Mesh, expected_binds: "6ff622d7dfe76b91", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/4ee6e34d8e008c63.mesh.dxil") },
    OptShader { hash: 0x9037_76ba_469c_8bac, stage: Stage::Mesh, expected_binds: "6dcbfb955968451d", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/903776ba469c8bac.mesh.dxil") },
    OptShader { hash: 0x3e69_92c0_64c7_2c10, stage: Stage::Mesh, expected_binds: "57c21e5923ad785c", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/3e6992c064c72c10.mesh.dxil") },
    OptShader { hash: 0x0d9d_1c59_733d_6340, stage: Stage::Mesh, expected_binds: "70d04ed6ba0cf474", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/0d9d1c59733d6340.mesh.dxil") },
    OptShader { hash: 0x321d_411b_20a3_5ef9, stage: Stage::Mesh, expected_binds: "6243898db34608ec", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/321d411b20a35ef9.mesh.dxil") },
    OptShader { hash: 0x573d_1857_e903_fab5, stage: Stage::Pixel, expected_binds: "bc2092d74ff1fcac", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/573d1857e903fab5.pixel.dxil") },
    OptShader { hash: 0x573d_1857_e903_fab5, stage: Stage::Quad, expected_binds: "f42cabc3002da2bd", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/573d1857e903fab5.quad-mask-pixel.dxil") },
    OptShader { hash: 0x5c62_24a6_bc3a_4066, stage: Stage::Compute, expected_binds: "26d9d6d93414a1d9", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/5c6224a6bc3a4066.compute.dxil") },
    OptShader { hash: 0x5cde_73a5_84c9_955a, stage: Stage::Mesh, expected_binds: "796bde05973fe1f7", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/5cde73a584c9955a.mesh.dxil") },
    OptShader { hash: 0xc944_3dc5_23f5_1e29, stage: Stage::Pixel, expected_binds: "0dab370b0cb23469", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/c9443dc523f51e29.pixel.dxil") },
    OptShader { hash: 0xc944_3dc5_23f5_1e29, stage: Stage::Quad, expected_binds: "308f379835fde5ee", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/c9443dc523f51e29.quad-mask-pixel.dxil") },
    OptShader { hash: 0xca2e_b17e_bc82_d5bf, stage: Stage::Mesh, expected_binds: "1f074af35dc199ca", nvidia_only: false, dxil: include_bytes!("../../shaders/native_opt/ca2eb17ebc82d5bf.mesh.dxil") },
];

static APPLIED: AtomicU64 = AtomicU64::new(0);

fn parse_enabled(raw: Option<&str>) -> bool {
    !raw.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_enabled(std::env::var("LARP_REMONO_NATIVE_SHADERS").ok().as_deref());
        tracing::info!(
            ok = true,
            on,
            count = SHADERS.len(),
            "reMono (LARP_REMONO_NATIVE_SHADERS): verified runtime shader optimization table"
        );
        on
    })
}

/// Returns a verified optimized DXIL container matching `(hash, stage)` when both its serialized
/// binding digest and `PSV0`/`SFI0` signature match the pack entry.
pub(super) fn of(hash: u64, stage: Stage, bindings_raw: &[u8], pack_code: &[u8]) -> Option<&'static [u8]> {
    if !enabled() {
        return None;
    }
    let nvidia = super::renewed::is_nvidia_windows();
    let entry = SHADERS.iter().find(|s| s.hash == hash && s.stage == stage && (!s.nvidia_only || nvidia))?;
    let digest = blake3::hash(bindings_raw).to_hex();
    if &digest[..16] != entry.expected_binds {
        return None;
    }
    if !super::renewed::compatible(pack_code, entry.dxil) {
        return None;
    }
    let n = APPLIED.fetch_add(1, Relaxed) + 1;
    if n == 1 || n == 16 || n == 32 {
        tracing::info!(applied = n, total = SHADERS.len(), "reMono (LARP_REMONO_NATIVE_SHADERS): active optimized shaders");
    }
    Some(entry.dxil)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_embedded_optimized_shaders_are_valid_dxil_containers() {
        assert!(!SHADERS.is_empty());
        for s in SHADERS {
            assert!(s.dxil.starts_with(b"DXBC"), "{:016x}", s.hash);
            assert!(super::super::renewed::compatible(s.dxil, s.dxil));
        }
        assert!(parse_enabled(None));
        assert!(!parse_enabled(Some("0")));
        assert!(!parse_enabled(Some("off")));
    }
}
