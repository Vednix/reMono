//! Dual-engine inventory, GPU auto-selection, isolated caches, and `version.json` metadata
//! for `engines/legacy/` (D3D12.X compatibility layer) and `engines/modern/` (native D3D12).

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::{config::Config, hardware::Hardware};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EngineKind {
    Modern,
    Legacy,
}

impl EngineKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Modern => "modern",
            Self::Legacy => "legacy",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "modern" | "v2" | "native" => Some(Self::Modern),
            "legacy" | "legado" | "v1" => Some(Self::Legacy),
            _ => None,
        }
    }
}

/// On-disk identity recorded at `engines/{legacy,modern}/version.json`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "snake_case")]
pub struct EngineVersionFile {
    pub engine: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translator_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack_abi: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSlotInfo {
    pub kind: EngineKind,
    pub installed: bool,
    pub exe_path: Option<PathBuf>,
    pub dll_present: bool,
    pub cache_dir: PathBuf,
    pub version: Option<String>,
    pub build_id: Option<String>,
    pub translator_id: Option<String>,
    pub pack_abi: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInventory {
    pub mode: String,
    pub recommended: EngineKind,
    pub effective: EngineKind,
    pub reason_pt: String,
    pub reason_en: String,
    /// True when the user forced `Modern` on a selected GPU that lacks hardware Mesh Shaders.
    pub modern_unsupported: bool,
    pub modern_warning_pt: Option<String>,
    pub modern_warning_en: Option<String>,
    pub modern: EngineSlotInfo,
    pub legacy: EngineSlotInfo,
}

pub fn engine_dir(base: &Path, kind: EngineKind) -> PathBuf {
    base.join("engines").join(kind.as_str())
}

pub fn version_file_path(base: &Path, kind: EngineKind) -> PathBuf {
    engine_dir(base, kind).join("version.json")
}

pub fn read_version_file(base: &Path, kind: EngineKind) -> Option<EngineVersionFile> {
    let raw = fs::read_to_string(version_file_path(base, kind)).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn write_version_file(base: &Path, kind: EngineKind, info: &EngineVersionFile) -> Result<()> {
    let dir = engine_dir(base, kind);
    fs::create_dir_all(&dir)?;
    let mut bytes = serde_json::to_vec_pretty(info)?;
    bytes.push(b'\n');
    crate::settings::atomic_write(&dir.join("version.json"), &bytes)
}

/// Locates the executable for `kind`:
/// - `Modern`: prefers `engines/modern/reMono-modern.exe`, falls back to `reMono-modern.exe` at root.
/// - `Legacy`: prefers `engines/legacy/reMono.exe`, falls back to `config.paths.larp_exe` or root `reMono.exe`.
pub fn resolve_engine_exe(base: &Path, config: &Config, kind: EngineKind) -> Option<PathBuf> {
    match kind {
        EngineKind::Modern => {
            let candidates = [
                engine_dir(base, EngineKind::Modern).join("reMono-modern.exe"),
                base.join("reMono-modern.exe"),
            ];
            candidates.into_iter().find(|p| p.is_file())
        }
        EngineKind::Legacy => {
            let mut candidates = vec![
                engine_dir(base, EngineKind::Legacy).join("reMono.exe"),
                base.join("reMono.exe"),
            ];
            if !config.paths.larp_exe.as_os_str().is_empty()
                && config
                    .paths
                    .larp_exe
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| !n.eq_ignore_ascii_case("reMono-modern.exe"))
            {
                candidates.push(config.paths.larp_exe.clone());
            }
            candidates.into_iter().find(|p| p.is_file())
        }
    }
}

/// Returns the isolated cache directory for `kind`, preserving backwards compatibility with
/// existing `v1.3.x` installs (`cache/`) when no `cache-legacy/` exists yet.
pub fn effective_cache_dir(base: &Path, config: &Config, kind: EngineKind) -> PathBuf {
    let configured = &config.paths.cache_dir;
    let is_default_cache = configured.as_os_str().is_empty()
        || configured == &base.join("cache")
        || configured == &base.join("cache-legacy")
        || configured == &base.join("cache-modern");

    match kind {
        EngineKind::Modern => {
            if is_default_cache {
                base.join("cache-modern")
            } else {
                // If user pointed cache to another drive (e.g. E:\reMono-cache), isolate cleanly in a sibling/sub folder.
                if configured
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("cache-modern"))
                {
                    configured.clone()
                } else {
                    configured.join("modern")
                }
            }
        }
        EngineKind::Legacy => {
            if !is_default_cache {
                return configured.clone();
            }
            let legacy_named = base.join("cache-legacy");
            let classic_cache = base.join("cache");
            if legacy_named.is_dir() || !classic_cache.is_dir() {
                legacy_named
            } else {
                classic_cache
            }
        }
    }
}

/// Automatic GPU recommendation:
/// - Hardware Mesh Shaders (RTX 20/30/40/50, GTX 16, RX 6000/7000/9000, Intel Arc) -> `Modern`
/// - Pre-Mesh-Shader GPUs (GTX 10 series, RX 5000 RDNA 1, Polaris/Vega) -> `Legacy` (uses `mesh_emu` + Tier-1)
pub fn recommended_engine_for_hardware(hw: &Hardware) -> (EngineKind, &'static str, &'static str) {
    if hw.supports_mesh_shaders {
        (
            EngineKind::Modern,
            "GPU com Mesh Shaders em hardware detectada — Motor Modern recomendado para máximo FPS nativo.",
            "Hardware Mesh Shaders GPU detected — Modern Engine recommended for maximum native FPS.",
        )
    } else {
        (
            EngineKind::Legacy,
            "GPU sem Mesh Shaders em hardware (ex.: GTX 10 / RX 5000) — Motor Legado selecionado automaticamente com mesh_emu.",
            "GPU without hardware Mesh Shaders (e.g. GTX 10 / RX 5000) — Legacy Engine selected automatically with mesh_emu.",
        )
    }
}

/// Selects the effective engine taking into account user mode (`auto` | `modern` | `legacy`),
/// detected hardware, and which engines are actually installed on disk.
pub fn resolve_effective_engine(
    mode: &str,
    recommended: EngineKind,
    modern_installed: bool,
    legacy_installed: bool,
) -> EngineKind {
    match mode.trim().to_ascii_lowercase().as_str() {
        "modern" => {
            if modern_installed || !legacy_installed {
                EngineKind::Modern
            } else {
                EngineKind::Legacy
            }
        }
        "legacy" => {
            if legacy_installed || !modern_installed {
                EngineKind::Legacy
            } else {
                EngineKind::Modern
            }
        }
        _ => match recommended {
            EngineKind::Modern if modern_installed => EngineKind::Modern,
            EngineKind::Legacy if legacy_installed => EngineKind::Legacy,
            _ if modern_installed => EngineKind::Modern,
            _ => EngineKind::Legacy,
        },
    }
}

pub fn detect_inventory(base: &Path, config: &Config, hw: &Hardware) -> EngineInventory {
    let modern_exe = resolve_engine_exe(base, config, EngineKind::Modern);
    let modern_dll_present = modern_exe
        .as_deref()
        .and_then(Path::parent)
        .is_some_and(|dir| dir.join("remono_modern.dll").is_file());
    let modern_ver = read_version_file(base, EngineKind::Modern);
    let modern_installed = modern_exe.is_some() && modern_dll_present;

    let legacy_exe = resolve_engine_exe(base, config, EngineKind::Legacy);
    let legacy_ver = read_version_file(base, EngineKind::Legacy);
    let legacy_installed = legacy_exe.is_some();

    let (recommended, reason_pt, reason_en) = recommended_engine_for_hardware(hw);
    let effective = resolve_effective_engine(
        &config.launch.engine_mode,
        recommended,
        modern_installed,
        legacy_installed,
    );
    let modern_unsupported = effective == EngineKind::Modern && !hw.supports_mesh_shaders;
    let gpu_label = hw.gpu.as_deref().unwrap_or("GPU selecionada");
    let legacy_ver_str = legacy_ver
        .as_ref()
        .map(|v| v.version.as_str())
        .unwrap_or("1.3.9");
    let (modern_warning_pt, modern_warning_en) = if modern_unsupported {
        (
            Some(format!(
                "A GPU selecionada ({gpu_label}) não possui suporte a Mesh Shaders em hardware (DX12 Tier 1 + SM 6.6). O Motor Modern pode falhar ao iniciar, exibir tela preta ou ter desempenho severamente reduzido. Recomendamos voltar para o Motor Legado (v{legacy_ver_str}) com mesh_emu."
            )),
            Some(format!(
                "The selected GPU ({gpu_label}) does not support hardware Mesh Shaders (DX12 Tier 1 + SM 6.6). Modern Engine may fail to launch, show a black screen, or suffer severe slowdown. Switching back to Legacy Engine (v{legacy_ver_str}) with mesh_emu is strongly recommended."
            )),
        )
    } else {
        (None, None)
    };

    EngineInventory {
        mode: config.launch.engine_mode.clone(),
        recommended,
        effective,
        reason_pt: reason_pt.to_owned(),
        reason_en: reason_en.to_owned(),
        modern_unsupported,
        modern_warning_pt,
        modern_warning_en,
        modern: EngineSlotInfo {
            kind: EngineKind::Modern,
            installed: modern_installed,
            exe_path: modern_exe,
            dll_present: modern_dll_present,
            cache_dir: effective_cache_dir(base, config, EngineKind::Modern),
            version: modern_ver.as_ref().map(|v| v.version.clone()),
            build_id: modern_ver.as_ref().and_then(|v| v.build_id.clone()),
            translator_id: None,
            pack_abi: modern_ver.as_ref().and_then(|v| v.pack_abi.clone()),
        },
        legacy: EngineSlotInfo {
            kind: EngineKind::Legacy,
            installed: legacy_installed,
            exe_path: legacy_exe,
            dll_present: true,
            cache_dir: effective_cache_dir(base, config, EngineKind::Legacy),
            version: legacy_ver.as_ref().map(|v| v.version.clone()),
            build_id: legacy_ver.as_ref().and_then(|v| v.build_id.clone()),
            translator_id: legacy_ver.as_ref().and_then(|v| v.translator_id.clone()),
            pack_abi: None,
        },
    }
}

/// Ensures shared runtime binaries that Windows resolves relative to an executable's
/// own directory (most critically D3D12 Agility SDK `.\D3D12\D3D12Core.dll`, whose
/// `D3D12SDKPath` ignores `current_dir`, plus `SDL3.dll`) are available beside `target_dir`
/// when launching from `engines/{legacy,modern}/` or `cache-modern/`.
/// Uses NTFS hard links (zero extra disk space, no admin needed) and falls back to copy.
pub fn ensure_engine_runtime_links(base: &Path, exe_or_dir: &Path) {
    let target_dir = if exe_or_dir.is_dir() {
        exe_or_dir
    } else {
        match exe_or_dir.parent() {
            Some(p) => p,
            None => return,
        }
    };
    if target_dir == base || !target_dir.exists() {
        return;
    }
    fn sync_file(src: &Path, dst: &Path) {
        if !src.is_file() {
            return;
        }
        let same = match (fs::metadata(src), fs::metadata(dst)) {
            (Ok(a), Ok(b)) => a.len() == b.len() && a.modified().ok() == b.modified().ok(),
            _ => false,
        };
        if same {
            return;
        }
        if let Some(parent) = dst.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::remove_file(dst);
        if fs::hard_link(src, dst).is_err() {
            let _ = fs::copy(src, dst);
        }
    }
    let src_d3d12 = base.join("D3D12");
    if src_d3d12.is_dir() {
        let dst_d3d12 = target_dir.join("D3D12");
        let _ = fs::create_dir_all(&dst_d3d12);
        if let Ok(rd) = fs::read_dir(&src_d3d12) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_file() {
                    if let Some(name) = p.file_name() {
                        sync_file(&p, &dst_d3d12.join(name));
                    }
                }
            }
        }
    }
    sync_file(&base.join("SDL3.dll"), &target_dir.join("SDL3.dll"));
    let modern_dll = engine_dir(base, EngineKind::Modern).join("remono_modern.dll");
    if modern_dll.is_file()
        && target_dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("cache-modern"))
    {
        sync_file(&modern_dll, &target_dir.join("remono_modern.dll"));
    }
}

/// Maps the detected GPU to `reMono-modern.exe prepare-pack` / `run --card` specification.
pub fn modern_card_spec(hw: &Hardware) -> String {
    let gpu = hw.gpu.as_deref().unwrap_or("").to_ascii_lowercase();
    let base = if gpu.contains("nvidia") || gpu.contains("geforce") || gpu.contains("rtx") || gpu.contains("gtx") {
        "nvidia-32"
    } else if gpu.contains("radeon") || gpu.contains("amd") {
        // RX 6000 (RDNA 2) vs RX 7000/9000 (RDNA 3/4)
        if gpu.contains("rx 6") || gpu.contains("6600") || gpu.contains("6700") || gpu.contains("6800") || gpu.contains("6900") || gpu.contains("6950") {
            "amd-64-rdna2"
        } else {
            "amd-64-later"
        }
    } else {
        "other-32"
    };
    if hw.supports_rt {
        base.to_owned()
    } else {
        format!("{base}-no-rays")
    }
}

/// Returns the CLI flags for `reMono-modern.exe prepare-pack` matching the detected GPU.
pub fn modern_pack_card_args(hw: &Hardware) -> Vec<&'static str> {
    let gpu = hw.gpu.as_deref().unwrap_or("").to_ascii_lowercase();
    let mut args = Vec::new();
    if gpu.contains("nvidia") || gpu.contains("geforce") || gpu.contains("rtx") || gpu.contains("gtx") {
        args.push("--nvidia");
    } else if gpu.contains("radeon") || gpu.contains("amd") {
        if gpu.contains("rx 6") || gpu.contains("6600") || gpu.contains("6700") || gpu.contains("6800") || gpu.contains("6900") || gpu.contains("6950") {
            args.push("--rdna2");
        } else {
            args.push("--amd");
        }
    } else {
        args.push("--other");
    }
    if !hw.supports_rt {
        args.push("--no-rays");
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_hw(gpu: &str, mesh: bool, rt: bool) -> Hardware {
        Hardware {
            gpu: Some(gpu.into()),
            vram_bytes: Some(16 << 30),
            gpus: Vec::new(),
            selected_gpu_token: "auto".into(),
            active_gpu_index: Some(1),
            multi_gpu: false,
            cpu_name: None,
            logical_cores: 16,
            total_ram_bytes: Some(32 << 30),
            avail_ram_bytes: None,
            os: "windows".into(),
            os_build: 26100,
            recommended_preload: "auto".into(),
            rebar_recommended: true,
            rebar_bios_enabled: Some(true),
            rebar_bar_bytes: Some(16 << 30),
            desktop_width: Some(2560),
            desktop_height: Some(1440),
            supports_rt: rt,
            supports_dlss: gpu.contains("RTX"),
            supports_mesh_shaders: mesh,
            supports_barycentrics: Some(true),
            supports_rebar: true,
            is_intel_arc: gpu.contains("Arc"),
        }
    }

    #[test]
    fn auto_engine_selects_modern_on_mesh_shader_gpus_and_legacy_on_rdna1_or_pascal() {
        let rtx = fake_hw("NVIDIA GeForce RTX 5070 Ti", true, true);
        let rx5700 = fake_hw("AMD Radeon RX 5700", false, false);
        assert_eq!(recommended_engine_for_hardware(&rtx).0, EngineKind::Modern);
        assert_eq!(recommended_engine_for_hardware(&rx5700).0, EngineKind::Legacy);
        assert_eq!(resolve_effective_engine("auto", EngineKind::Modern, true, true), EngineKind::Modern);
        assert_eq!(resolve_effective_engine("auto", EngineKind::Legacy, true, true), EngineKind::Legacy);
        assert_eq!(resolve_effective_engine("auto", EngineKind::Modern, false, true), EngineKind::Legacy);
        assert_eq!(resolve_effective_engine("legacy", EngineKind::Modern, true, true), EngineKind::Legacy);
    }

    #[test]
    fn isolated_caches_preserve_v135_cache_for_legacy_and_isolate_modern() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        fs::create_dir_all(base.join("cache")).unwrap();
        let mut cfg = Config::default();
        cfg.paths.cache_dir = base.join("cache");

        assert_eq!(effective_cache_dir(base, &cfg, EngineKind::Modern), base.join("cache-modern"));
        assert_eq!(effective_cache_dir(base, &cfg, EngineKind::Legacy), base.join("cache"));

        fs::create_dir_all(base.join("cache-legacy")).unwrap();
        assert_eq!(effective_cache_dir(base, &cfg, EngineKind::Legacy), base.join("cache-legacy"));
    }

    #[test]
    fn version_file_round_trips_and_inventory_detects_both_engines() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let mod_dir = engine_dir(base, EngineKind::Modern);
        let leg_dir = engine_dir(base, EngineKind::Legacy);
        fs::create_dir_all(&mod_dir).unwrap();
        fs::create_dir_all(&leg_dir).unwrap();
        fs::write(mod_dir.join("reMono-modern.exe"), b"MZ").unwrap();
        fs::write(mod_dir.join("remono_modern.dll"), b"MZ").unwrap();
        fs::write(leg_dir.join("reMono.exe"), b"MZ").unwrap();

        write_version_file(
            base,
            EngineKind::Modern,
            &EngineVersionFile {
                engine: "modern".into(),
                version: "2.0.0".into(),
                build_id: Some("reMono-2.0.0".into()),
                translator_id: None,
                pack_abi: Some("0123456789abcdef0123456789abcdef".into()),
            },
        )
        .unwrap();
        write_version_file(
            base,
            EngineKind::Legacy,
            &EngineVersionFile {
                engine: "legacy".into(),
                version: "1.3.6".into(),
                build_id: None,
                translator_id: Some("cf1b712316762b685aebef821902d9f7".into()),
                pack_abi: None,
            },
        )
        .unwrap();

        let cfg = Config::default();
        let inv = detect_inventory(base, &cfg, &fake_hw("NVIDIA GeForce RTX 5070 Ti", true, true));
        assert!(inv.modern.installed);
        assert!(inv.legacy.installed);
        assert_eq!(inv.effective, EngineKind::Modern);
        assert_eq!(inv.modern.version.as_deref(), Some("2.0.0"));
        assert_eq!(inv.legacy.translator_id.as_deref(), Some("cf1b712316762b685aebef821902d9f7"));
    }

    #[test]
    fn modern_on_unsupported_gpu_sets_warning_flag() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let mod_dir = engine_dir(base, EngineKind::Modern);
        let leg_dir = engine_dir(base, EngineKind::Legacy);
        fs::create_dir_all(&mod_dir).unwrap();
        fs::create_dir_all(&leg_dir).unwrap();
        fs::write(mod_dir.join("reMono-modern.exe"), b"MZ").unwrap();
        fs::write(mod_dir.join("remono_modern.dll"), b"MZ").unwrap();
        fs::write(leg_dir.join("reMono.exe"), b"MZ").unwrap();

        let mut cfg = Config::default();
        cfg.launch.engine_mode = "modern".into();
        let rx5700 = fake_hw("AMD Radeon RX 5700", false, false);
        let inv = detect_inventory(base, &cfg, &rx5700);
        assert_eq!(inv.effective, EngineKind::Modern);
        assert!(inv.modern_unsupported);
        assert!(inv.modern_warning_pt.is_some());
        assert!(inv.modern_warning_en.is_some());

        cfg.launch.engine_mode = "auto".into();
        let inv_auto = detect_inventory(base, &cfg, &rx5700);
        assert_eq!(inv_auto.effective, EngineKind::Legacy);
        assert!(!inv_auto.modern_unsupported);
    }

    #[test]
    fn card_spec_maps_vendors_accurately() {
        assert_eq!(modern_card_spec(&fake_hw("NVIDIA GeForce RTX 5070 Ti", true, true)), "nvidia-32");
        assert_eq!(modern_card_spec(&fake_hw("NVIDIA GeForce GTX 1660", true, false)), "nvidia-32-no-rays");
        assert_eq!(modern_card_spec(&fake_hw("AMD Radeon RX 6800 XT", true, true)), "amd-64-rdna2");
        assert_eq!(modern_card_spec(&fake_hw("AMD Radeon RX 9070 XT", true, true)), "amd-64-later");
        assert_eq!(modern_card_spec(&fake_hw("Intel Arc B580", true, true)), "other-32");
    }
}
