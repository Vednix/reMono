use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

static CANCEL_DOWNLOAD: AtomicBool = AtomicBool::new(false);

pub fn request_cancel() {
    CANCEL_DOWNLOAD.store(true, Ordering::SeqCst);
}

fn reset_cancel() {
    CANCEL_DOWNLOAD.store(false, Ordering::SeqCst);
}

fn is_cancelled() -> bool {
    CANCEL_DOWNLOAD.load(Ordering::SeqCst)
}

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const MAX_MEMBER: u64 = 192 * 1024 * 1024;
const NR_DLL: &str = "nvngx_dlssnr.dll";
// Only the pinned DLSS 5 NR archive and its two known DLLs need higher limits.
const NR_ARCHIVE_SIZE: u64 = 745_405_590;
const NR_MAX_MEMBER: u64 = 276_162_560;

#[cfg(windows)]
const NR_ARCHIVE: Source = Source::Archive {
    url: "https://github.com/ShyVortex/dlss-unlocked/releases/download/NR-v0.10.11/dlss-unlocked-standalone-NR-v0.10.11.zip",
    pin: Some("ccdaeed76f8a1cf4247909b11635b79aa23a727012a7baf867c8b4796f7488e4"),
};

struct Member {
    name: &'static str,
    in_archive: &'static str,
    sha256: &'static str,
    /// Legal/notice `.txt` files shipped inside official SDK archives.
    /// Still extracted and SHA-256 verified on install, but their absence alone
    /// does not mark a package with verified binary DLLs as Missing.
    optional_notice: bool,
    /// Optional legacy filename accepted on disk for backwards compatibility
    /// (e.g. `LICENSE.txt` vs `sdl3-license.txt`).
    alt_name: Option<&'static str>,
}

impl Member {
    fn size_limit(&self) -> u64 {
        if self.name == NR_DLL {
            NR_MAX_MEMBER
        } else {
            MAX_MEMBER
        }
    }

    const fn new(name: &'static str, in_archive: &'static str, sha256: &'static str) -> Self {
        Self {
            name,
            in_archive,
            sha256,
            optional_notice: false,
            alt_name: None,
        }
    }

    const fn notice(
        name: &'static str,
        in_archive: &'static str,
        sha256: &'static str,
        alt_name: Option<&'static str>,
    ) -> Self {
        Self {
            name,
            in_archive,
            sha256,
            optional_notice: true,
            alt_name,
        }
    }
}

enum Source {
    Archive {
        url: &'static str,
        pin: Option<&'static str>,
    },
    ArchiveTree {
        url: &'static str,
        pin: &'static str,
        prefix: &'static str,
    },
    Files {
        base: &'static str,
    },
}

struct Package {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    folder: &'static str,
    source: Source,
    members: &'static [Member],
}

impl Package {
    fn is_nr(&self) -> bool {
        matches!(self.id, "dlss-nr" | "dlss-nr-compat" | "anr-optiscaler")
    }

    fn download_limit(&self) -> u64 {
        if self.is_nr() {
            NR_ARCHIVE_SIZE
        } else {
            MAX_DOWNLOAD
        }
    }
}

const PACKAGES: &[Package] = &[
    Package {
        id: "agility",
        title: "Direct3D 12 Agility SDK 1.620.2",
        detail: "Microsoft’s Direct3D 12 runtime.",
        folder: "D3D12",
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg",
            pin: None,
        },
        members: &[
            Member::new(
                "D3D12Core.dll",
                "build/native/bin/x64/D3D12Core.dll",
                "70A6D47D335B4A15180544C01A35B84474522A369DC582D85FE057313A3AEAA0",
            ),
            Member::notice(
                "LICENSE.txt",
                "LICENSE.txt",
                "c30b054818f141f016901bbb6260069bed3bdb0ee30bbad52f389258ec1a50af",
                None,
            ),
        ],
    },
    Package {
        id: "sdl",
        title: "SDL3 3.4.20",
        detail: "Window and controller support.",
        folder: "",
        source: Source::Archive {
            url: "https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip",
            pin: None,
        },
        members: &[
            Member::new(
                "SDL3.dll",
                "SDL3.dll",
                "66844F10251CC1C10619ED5D8E4E3224F564900EE6D69BA87D63DE782ADDAE40",
            ),
            Member::notice(
                "sdl3-license.txt",
                "LICENSE.txt",
                "1c040b8271b37e5076359f8fd54240e371114112924d2df81ef87c7d6a1dfdfd",
                Some("LICENSE.txt"),
            ),
        ],
    },
    Package {
        id: "dlss",
        title: "NVIDIA DLSS 310.9.16",
        detail: "DLSS upscaling for GeForce RTX.",
        folder: "dlss",
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
        members: &[Member::new(
            "nvngx_dlss.dll",
            "",
            "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
        )],
    },
    Package {
        id: "dlss-rr",
        title: "NVIDIA DLSS Ray Reconstruction 310.9.16",
        detail: "DLSS Ray Reconstruction denoiser (nvngx_dlssd.dll) for GeForce RTX.",
        folder: "dlss",
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
        members: &[Member::new(
            "nvngx_dlssd.dll",
            "",
            "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
        )],
    },
    #[cfg(windows)]
    Package {
        id: "dlss-nr",
        title: "DLSS 5 Neural Rendering 310.9.16 (RTX 50 · NVIDIA Signed)",
        detail: "Optional/Experimental (~745 MB). DLSS 5 Neural Rendering via NVIDIA-signed NGX (GeForce RTX 50).",
        folder: "dlss",
        source: NR_ARCHIVE,
        members: &[Member::new(
            NR_DLL,
            "OptiScaler/streamline/nvngx_dlssnr.dll",
            "2bc19bc09a7b89dd44f73e2ac0108fcc586e2154bdd0830f242f4f040e28789f",
        )],
    },
    #[cfg(windows)]
    Package {
        id: "dlss-nr-compat",
        title: "DLSS 5 Neural Rendering 310.9.16 (RTX 20/30/40 · openNR)",
        detail: "Optional/Experimental (~745 MB). SHA-256-verified openNR backend outside the NGX path (GeForce RTX 20/30/40).",
        folder: "dlss-nr-compat",
        source: NR_ARCHIVE,
        members: &[Member::new(
            NR_DLL,
            NR_DLL,
            "cdfa6c1ec784867182164c7836f324f087b5c9f374d0c9fe46f54999feabf3ed",
        )],
    },
    #[cfg(windows)]
    Package {
        id: "anr-optiscaler",
        title: "ANR 0.2.1 + OptiScaler (Universal MFG 2×–6× · Exp.)",
        detail: "Optional/Experimental (~79 MB). Apex Neural Rendering + OptiScaler for universal Multi-Frame Gen (2×–6×) on AMD, Intel, GTX & RTX.",
        folder: "anr-optiscaler",
        source: Source::ArchiveTree {
            url: "https://github.com/apex-compute/ANR/releases/download/v0.2.1/anr-0.2.1-optiscaler-full.zip",
            pin: "75313f139f91cd06cdc0d9f5d7594c494977f07a8cceb76da227246c165206a5",
            prefix: "game/",
        },
        members: &[
            Member::new(
                "dxgi.dll",
                "game/dxgi.dll",
                "c9ea07c6c35bc277654094a6dddcb440026b4556e94cab3d16868d44ec9699d2",
            ),
            Member::new(
                "OptiScaler/custom/Apex Neural Rendering/dlss/nvngx.dll",
                "game/OptiScaler/custom/Apex Neural Rendering/dlss/nvngx.dll",
                "eb864f2ddb7361a9ca864d973276cb22192f51cef12645c787bc79fad41dfd89",
            ),
            Member::new(
                "OptiScaler/custom/Apex Neural Rendering/dlssg/nvngx_dlssg.dll",
                "game/OptiScaler/custom/Apex Neural Rendering/dlssg/nvngx_dlssg.dll",
                "88c0dfa217d8e036fbdbb9b00067fd507773072f9abf836af8ea949079384527",
            ),
        ],
    },
    Package {
        id: "dlss-int8",
        title: "DLSS INT8 Accelerator 0.4.3-bugfix2",
        detail: "Hardware INT8 Tensor Core acceleration for DLSS SR & Ray Reconstruction on GeForce RTX 20/30 (sdli1995/dlssg_for_sm86).",
        folder: "dlss-int8",
        source: Source::Archive {
            url: "https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip",
            pin: Some("032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860"),
        },
        members: &[
            // Use a private name so Windows only loads the DLL when reMono requests it.
            Member::new(
                "dlssg_sm86.dll",
                "version.dll",
                "898190fe1521027cd6b3a2a881a2558a993be7dbf9c94ec90c6128e36f634a56",
            ),
            Member::new(
                "dlssg_sm86/backend/sm86_backend.dll",
                "dlssg_sm86/backend/sm86_backend.dll",
                "2e73ff16db16cf75bd9aecfdbe918520c112db4595572602bab0be311e472fdb",
            ),
            Member::new(
                "dlssg_sm86/kernels/fg_kernels.dll",
                "dlssg_sm86/kernels/fg_kernels.dll",
                "1b98a185873edefbfac0fbc2874b1da85289b84c963d340f87c7cc5e7eaff7b3",
            ),
            Member::new(
                "dlssg_sm86/runtime/nvngx_dlssg.dll",
                "dlssg_sm86/runtime/nvngx_dlssg.dll",
                "cadee1aa6db3907babdc3285da2aebc4553d92b89c38ba3eae8abd8bba1bea72",
            ),
            Member::new(
                "dlssg_sm86/sr/nvngx_dlss.dll",
                "dlssg_sm86/sr/nvngx_dlss.dll",
                "858ccff96360c3098db9264cd6f13d04a027e09b6ce7ad5bbc297570e824b4f2",
            ),
            Member::new(
                "dlssg_sm86/sr/sr_kernels.dll",
                "dlssg_sm86/sr/sr_kernels.dll",
                "da77fb2ee39137145545511b68a179c85942b32615ddc615dcc4807a9c48801c",
            ),
            Member::new(
                "dlssg_sm86/rr/nvngx_dlssd.dll",
                "dlssg_sm86/rr/nvngx_dlssd.dll",
                "8be37e0da7a04852a84e45315f7d231ca59a3c3c71f6b4ea9680e883966b3cbf",
            ),
            Member::new(
                "dlssg_sm86/rr/rr_kernels.dll",
                "dlssg_sm86/rr/rr_kernels.dll",
                "66450c1e516c8341323adb95eb4b872b8165ee6bec0edc0c7919368c94d4cc7a",
            ),
            Member::notice(
                "THIRD_PARTY_NOTICES.txt",
                "THIRD_PARTY_NOTICES.txt",
                "4963071aad4988b4b2323a35eb36ae0fbb23faba3d50be03cf0d85313f5206b9",
                None,
            ),
        ],
    },
    Package {
        id: "fsr",
        title: "AMD FidelityFX 2.4.0",
        detail: "FSR upscaling and universal 2× frame generation for any Direct3D 12 GPU.",
        folder: "fsr",
        source: Source::Files {
            base: "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin",
        },
        members: &[
            Member::new(
                "amd_fidelityfx_loader_dx12.dll",
                "",
                "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb",
            ),
            Member::new(
                "amd_fidelityfx_upscaler_dx12.dll",
                "",
                "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace",
            ),
            Member::new(
                "amd_fidelityfx_framegeneration_dx12.dll",
                "",
                "e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6",
            ),
        ],
    },
    Package {
        id: "xess",
        title: "Intel XeSS 3.0.2",
        detail: "XeSS Super Resolution and Frame Generation + XeLL (2× on NVIDIA/AMD, 2×–4× on Intel Arc).",
        folder: "xess",
        source: Source::Archive {
            url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip",
            pin: Some("88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"),
        },
        members: &[
            Member::new(
                "libxess.dll",
                "bin/libxess.dll",
                "251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7",
            ),
            Member::new(
                "libxess_fg.dll",
                "bin/libxess_fg.dll",
                "ec5e0c65e075570c6ede72618bb666d0be0c2e10b2ea9762c0fe8cb8e375ab27",
            ),
            Member::new(
                "libxell.dll",
                "bin/libxell.dll",
                "d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7",
            ),
            Member::notice(
                "LICENSE.txt",
                "LICENSE.txt",
                "784be42c39a4a4d03cf85d88e15e59d75828fca773ce45b8dbfffbd7eaf208df",
                None,
            ),
        ],
    },
    Package {
        id: "streamline",
        title: "NVIDIA Streamline 2.14.16",
        detail: "Required to enable DLSS Frame Generation (2×/3×/4×) and NVIDIA Reflex/PCL (RTX 40/50 native; RTX 20/30 with MFG-Unlocker).",
        folder: "streamline",
        source: Source::Archive {
            url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
            pin: Some("32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b"),
        },
        // Member pins come from the archive verified against the release pin above.
        members: &[
            Member::new(
                "sl.interposer.dll",
                "bin/x64/sl.interposer.dll",
                "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf",
            ),
            Member::new(
                "sl.common.dll",
                "bin/x64/sl.common.dll",
                "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75",
            ),
            Member::new(
                "sl.dlss_g.dll",
                "bin/x64/sl.dlss_g.dll",
                "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f",
            ),
            Member::new(
                "sl.reflex.dll",
                "bin/x64/sl.reflex.dll",
                "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122",
            ),
            Member::new(
                "sl.pcl.dll",
                "bin/x64/sl.pcl.dll",
                "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770",
            ),
            Member::new(
                "nvngx_dlssg.dll",
                "bin/x64/nvngx_dlssg.dll",
                "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7",
            ),
        ],
    },
    Package {
        id: "mfg",
        title: "Universal MFG-Unlocker 1.7.3",
        detail: "Unlocks native Streamline DLSS Frame Generation (2×–4×) on GeForce RTX 20/30/40 series (dashdogy/MFG-Unlocker).",
        folder: "mfg",
        source: Source::Archive {
            url: "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip",
            pin: Some("004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222"),
        },
        members: &[Member::new(
            "MFGUnlocker.dll",
            "MFGUnlocker.dll",
            "ae31d1d40ad47c017e7a61c94b40ee828475ebc544bf4a84711c70b7fa46db7c",
        )],
    },
    Package {
        id: "presentmon",
        title: "Intel PresentMon 2.6.1",
        detail: "Optional (~1 MB). Official Intel ETW per-frame capture tool for Reference 4K Benchmark CSV logs and exact 1% / 0.1% Low analysis.",
        folder: "tools",
        source: Source::Files {
            base: "https://github.com/GameTechDev/PresentMon/releases/download/v2.6.1",
        },
        members: &[Member::new(
            "PresentMon-2.6.1-x64.exe",
            "",
            "809c339627136cb618b1c702a330045614d90bed42a9a4c74f0d817d8142845a",
        )],
    },
];

#[derive(Clone, Copy, PartialEq, Serialize)]
enum State {
    Verified,
    Installed,
    Missing,
}

#[derive(Serialize)]
pub struct Status {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    folder: &'static str,
    status: State,
    missing: Vec<&'static str>,
    mismatched: Vec<&'static str>,
}

#[derive(Clone, Serialize)]
struct Progress<'a> {
    id: &'static str,
    message: &'a str,
    bytes: u64,
    total: Option<u64>,
}

fn progress(app: &AppHandle, package: &Package, message: &str, bytes: u64, total: Option<u64>) {
    let _ = app.emit(
        "runtime-progress",
        Progress {
            id: package.id,
            message,
            bytes,
            total,
        },
    );
}

fn hash(source: impl Read, limit: u64) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut source.take(limit + 1), &mut hash).and_then(|bytes| {
        if bytes > limit {
            Err(std::io::Error::other("File exceeds the download limit"))
        } else {
            Ok(bytes)
        }
    })?;
    Ok(format!("{:x}", hash.finalize()))
}

fn verify(actual: &str, expected: &str, file: &str) -> Result<()> {
    ensure!(
        actual.eq_ignore_ascii_case(expected),
        "SHA-256 mismatch for {file}. Expected {expected}, received {actual}"
    );
    Ok(())
}

fn status(root: &Path, package: &Package) -> Status {
    let dir = root.join(package.folder);
    let mut missing = Vec::new();
    let mut mismatched = Vec::new();
    for member in package.members {
        let primary = dir.join(member.name);
        let alt = member.alt_name.map(|n| dir.join(n));
        let found = if primary.is_file() {
            Some(primary)
        } else {
            alt.filter(|p| p.is_file())
        };
        match found {
            None => {
                if !member.optional_notice {
                    missing.push(member.name);
                }
            }
            Some(file) => {
                let matches = File::open(&file)
                    .ok()
                    .and_then(|f| hash(f, member.size_limit()).ok())
                    .is_some_and(|actual| actual.eq_ignore_ascii_case(member.sha256));
                if !matches && !member.optional_notice {
                    mismatched.push(member.name);
                }
            }
        }
    }
    let status = if !missing.is_empty() {
        State::Missing
    } else if !mismatched.is_empty() {
        State::Installed
    } else {
        State::Verified
    };
    Status {
        id: package.id,
        title: package.title,
        detail: package.detail,
        folder: package.folder,
        status,
        missing,
        mismatched,
    }
}

pub fn list(root: Option<&Path>) -> Vec<Status> {
    PACKAGES
        .iter()
        .map(|package| {
            if let Some(root) = root {
                status(root, package)
            } else {
                Status {
                    id: package.id,
                    title: package.title,
                    detail: package.detail,
                    folder: package.folder,
                    status: State::Missing,
                    missing: package
                        .members
                        .iter()
                        .filter(|file| !file.optional_notice)
                        .map(|file| file.name)
                        .collect(),
                    mismatched: Vec::new(),
                }
            }
        })
        .collect()
}

fn download(
    app: &AppHandle,
    client: &Client,
    package: &Package,
    dir: &Path,
    url: &str,
    name: &str,
) -> Result<NamedTempFile> {
    if is_cancelled() {
        bail!("Download cancelled.");
    }
    progress(app, package, &format!("Connecting: {name}"), 0, None);
    let mut response = client
        .get(url)
        .send()
        .with_context(|| format!("Downloading {name}"))?
        .error_for_status()
        .with_context(|| format!("Downloading {name}"))?;
    if is_cancelled() {
        bail!("Download cancelled.");
    }
    let total = response.content_length();
    let limit = package.download_limit();
    ensure!(
        total.is_none_or(|bytes| bytes <= limit),
        "{name} exceeds the download size limit"
    );
    let mut file = NamedTempFile::new_in(dir)?;
    let mut buffer = vec![0u8; 64 * 1024];
    let mut bytes = 0;
    let mut last = Instant::now();
    progress(app, package, &format!("Downloading {name}"), 0, total);
    loop {
        if is_cancelled() {
            bail!("Download cancelled.");
        }
        let read = response.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        ensure!(
            bytes <= limit,
            "{name} exceeds the download size limit"
        );
        file.write_all(&buffer[..read])?;
        if last.elapsed() >= Duration::from_millis(120) {
            progress(app, package, &format!("Downloading {name}"), bytes, total);
            last = Instant::now();
        }
    }
    progress(app, package, &format!("Downloading {name}"), bytes, total);
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

fn stage(mut source: impl Read, parent: &Path, member: &Member) -> Result<NamedTempFile> {
    // Stage on the runtime filesystem so persisting into a subdirectory is atomic.
    let mut output = NamedTempFile::new_in(parent)?;
    let limit = member.size_limit();
    let mut buf = vec![0u8; 128 * 1024];
    let mut bytes = 0u64;
    loop {
        if is_cancelled() {
            bail!("Download cancelled.");
        }
        let read = source.read(&mut buf)?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        ensure!(
            bytes <= limit,
            "{} exceeds the file size limit",
            member.name
        );
        output.write_all(&buf[..read])?;
    }
    if is_cancelled() {
        bail!("Download cancelled.");
    }
    output.seek(SeekFrom::Start(0))?;
    verify(&hash(&mut output, limit)?, member.sha256, member.name)?;
    if is_cancelled() {
        bail!("Download cancelled.");
    }
    output.as_file().sync_all()?;
    Ok(output)
}

type Staged<'a> = Vec<(&'a Member, NamedTempFile)>;

fn extract<'a>(
    mut archive: impl Read + Seek,
    parent: &Path,
    members: &'a [Member],
    pin: Option<&str>,
    archive_limit: u64,
) -> Result<Staged<'a>> {
    if is_cancelled() {
        bail!("Download cancelled.");
    }
    if let Some(pin) = pin {
        verify(&hash(&mut archive, archive_limit)?, pin, "the runtime archive")?;
        archive.seek(SeekFrom::Start(0))?;
    }
    let mut archive = ZipArchive::new(archive).context("Opening the runtime archive")?;
    members
        .iter()
        .map(|member| {
            if is_cancelled() {
                bail!("Download cancelled.");
            }
            let entry = archive
                .by_name(member.in_archive)
                .with_context(|| format!("Finding {} in the runtime archive", member.in_archive))?;
            Ok((member, stage(entry, parent, member)?))
        })
        .collect()
}

fn commit(dir: &Path, staged: Staged<'_>) -> Result<()> {
    for (member, file) in staged {
        let destination = dir.join(member.name);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        file.persist(&destination)
            .with_context(|| format!("Installing {}", destination.display()))?;
    }
    Ok(())
}

fn lookup(id: &str) -> Result<&'static Package> {
    PACKAGES
        .iter()
        .find(|package| package.id == id)
        .context("Unknown runtime package")
}

fn install_one(
    app: &AppHandle,
    client: &Client,
    root: &Path,
    package: &Package,
    current: &Status,
) -> Result<()> {
    let dir = root.join(package.folder);
    fs::create_dir_all(&dir)?;
    let staged = match package.source {
        Source::Archive { url, pin } => {
            let file = download(
                app,
                client,
                package,
                &dir,
                url,
                &format!("{} (official archive)", package.title),
            )?;
            progress(app, package, &format!("Verifying {}", package.title), 0, None);
            extract(file, &dir, package.members, pin, package.download_limit())?
        }
        Source::ArchiveTree { url, pin, prefix } => {
            let mut file = download(
                app,
                client,
                package,
                &dir,
                url,
                &format!("{} (official archive)", package.title),
            )?;
            progress(app, package, &format!("Verifying {}", package.title), 0, None);
            verify(&hash(&mut file, package.download_limit())?, pin, "the runtime archive")?;
            file.seek(SeekFrom::Start(0))?;
            progress(app, package, &format!("Installing {}", package.title), 0, None);
            let mut archive = ZipArchive::new(file).context("Opening the runtime archive")?;
            for i in 0..archive.len() {
                if is_cancelled() {
                    bail!("Download cancelled.");
                }
                let mut entry = archive.by_index(i)?;
                if entry.is_dir() {
                    continue;
                }
                let raw_name = entry.name().replace('\\', "/");
                let Some(rel_str) = raw_name.strip_prefix(prefix) else {
                    continue;
                };
                if rel_str.is_empty() || rel_str.contains("..") || rel_str.starts_with('/') {
                    continue;
                }
                let dest = dir.join(rel_str);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out = File::create(&dest)?;
                std::io::copy(&mut entry, &mut out)?;
                out.sync_all()?;
            }
            for member in package.members {
                let path = dir.join(member.name);
                ensure!(path.is_file(), "Expected {} after extracting {}", member.name, package.title);
                let mut f = File::open(&path)?;
                verify(&hash(&mut f, member.size_limit())?, member.sha256, member.name)?;
            }
            return Ok(());
        }
        Source::Files { base } => {
            let mut staged = Vec::new();
            for member in package.members.iter().filter(|member| {
                current.missing.contains(&member.name) || current.mismatched.contains(&member.name)
            }) {
                let file = download(
                    app,
                    client,
                    package,
                    &dir,
                    &format!("{base}/{}", member.name),
                    &format!("{} · {}", package.title, member.name),
                )?;
                progress(app, package, &format!("Verifying {} · {}", package.title, member.name), 0, None);
                staged.push((member, stage(file, &dir, member)?));
            }
            staged
        }
    };
    progress(app, package, &format!("Installing {}", package.title), 0, None);
    commit(&dir, staged)
}

pub fn install(app: &AppHandle, root: &Path, id: Option<&str>) -> Result<()> {
    reset_cancel();
    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(900))
        .user_agent(format!("reMono-Launcher/{}", crate::updater::CURRENT_VERSION))
        .build()?;
    if let Some(id) = id {
        let package = lookup(id)?;
        let current = status(root, package);
        if current.status != State::Verified {
            install_one(app, &client, root, package, &current)?;
        }
        return Ok(());
    }
    let mut errors = Vec::new();
    for package in PACKAGES {
        if is_cancelled() {
            bail!("Download cancelled.");
        }
        if package.is_nr() {
            continue;
        }
        let current = status(root, package);
        if current.status == State::Missing
            && let Err(error) = install_one(app, &client, root, package, &current)
        {
            if is_cancelled() {
                bail!("Download cancelled.");
            }
            errors.push(format!("{}: {error:#}", package.title));
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

/// Installs an explicit ordered list of runtime package IDs (used by First-Boot Wizard
/// to install only the essential dependencies needed for the detected GPU).
pub fn install_selected(app: &AppHandle, root: &Path, ids: &[String]) -> Result<()> {
    reset_cancel();
    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(900))
        .user_agent(format!("reMono-Launcher/{}", crate::updater::CURRENT_VERSION))
        .build()?;
    let mut errors = Vec::new();
    for id in ids {
        if is_cancelled() {
            bail!("Download cancelled.");
        }
        let package = lookup(id)?;
        let current = status(root, package);
        if current.status != State::Verified
            && let Err(error) = install_one(app, &client, root, package, &current)
        {
            if is_cancelled() {
                bail!("Download cancelled.");
            }
            errors.push(format!("{}: {error:#}", package.title));
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

pub fn import(app: &AppHandle, root: &Path, id: &str, files: &[PathBuf]) -> Result<()> {
    let package = lookup(id)?;
    let dir = root.join(package.folder);
    ensure!(!files.is_empty(), "Choose at least one runtime file");
    fs::create_dir_all(&dir)?;
    let mut staged = Vec::new();
    for file in files {
        let display = file
            .file_name()
            .context("Missing file name")?
            .to_string_lossy();
        progress(app, package, &format!("Verifying {display}"), 0, None);
        let mut source = File::open(file).with_context(|| format!("Opening {}", file.display()))?;
        let actual = hash(&mut source, package.download_limit())?;
        source.seek(SeekFrom::Start(0))?;
        if let Some(member) = package
            .members
            .iter()
            .find(|member| actual.eq_ignore_ascii_case(member.sha256))
        {
            staged.push((member, stage(source, &dir, member)?));
        } else if let Source::Archive { pin, .. } = package.source {
            staged.extend(
                extract(
                    source,
                    &dir,
                    package.members,
                    pin,
                    package.download_limit(),
                )
                .with_context(|| {
                    format!(
                        "{} is not a verified file or archive for {}",
                        display, package.title
                    )
                })?,
            );
        } else {
            bail!(
                "SHA-256 mismatch: {display} does not match a file for {}",
                package.title
            );
        }
    }
    commit(&dir, staged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_creates_nested_runtime_directories() {
        let temp = tempfile::tempdir().unwrap();
        let member = Member::new(
            "dlssg_sm86/backend/sample.dll",
            "",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        let staged = stage(&b"abc"[..], temp.path(), &member).unwrap();
        commit(temp.path(), vec![(&member, staged)]).unwrap();
        assert_eq!(
            fs::read(temp.path().join(member.name)).unwrap().as_slice(),
            b"abc"
        );
    }

    #[test]
    fn invalid_runtime_file_never_replaces_an_installed_file() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("sample.dll");
        fs::write(&old, "original").unwrap();
        let member = Member::new(
            "sample.dll",
            "",
            "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
        );
        assert!(stage("modified".as_bytes(), temp.path(), &member).is_err());
        assert_eq!(fs::read_to_string(old).unwrap(), "original");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_license_txt_does_not_fail_verified_binary_runtime() {
        const MEMBERS: &[Member] = &[
            Member::new(
                "D3D12Core.dll",
                "",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            Member::notice("LICENSE.txt", "LICENSE.txt", "deadbeef", None),
        ];
        let temp = tempfile::tempdir().unwrap();
        let pkg = Package {
            id: "test-agility",
            title: "Test Agility",
            detail: "test",
            folder: "D3D12",
            source: Source::Files { base: "" },
            members: MEMBERS,
        };
        let d3d = temp.path().join("D3D12");
        fs::create_dir_all(&d3d).unwrap();
        fs::write(d3d.join("D3D12Core.dll"), b"abc").unwrap();

        let st = status(temp.path(), &pkg);
        assert!(st.status == State::Verified);
        assert!(st.missing.is_empty());
        assert!(st.mismatched.is_empty());

        // Tampering with the actual binary DLL must still be caught immediately.
        fs::write(d3d.join("D3D12Core.dll"), b"tampered").unwrap();
        let tampered = status(temp.path(), &pkg);
        assert!(tampered.status == State::Installed);
        assert_eq!(tampered.mismatched, vec!["D3D12Core.dll"]);
    }

    #[test]
    fn dlss5_packages_use_isolated_folders_so_installing_both_never_overwrites() {
        let signed = lookup("dlss-nr").unwrap();
        let compat = lookup("dlss-nr-compat").unwrap();
        assert_ne!(signed.folder, compat.folder);
        assert_eq!(signed.folder, "dlss");
        assert_eq!(compat.folder, "dlss-nr-compat");
        assert_ne!(signed.members[0].sha256, compat.members[0].sha256);
        assert!(signed.download_limit() >= NR_ARCHIVE_SIZE);
        assert!(compat.download_limit() >= NR_ARCHIVE_SIZE);
        assert!(signed.members[0].size_limit() >= NR_MAX_MEMBER);
        // Verify hash() honors the caller-provided limit rather than truncating at MAX_DOWNLOAD.
        assert!(hash(&b"hello"[..], 4).is_err());
        assert!(hash(&b"hello"[..], 5).is_ok());
    }

    #[test]
    fn sdl_accepts_sdl3_license_txt_without_root_collision() {
        let sdl = lookup("sdl").unwrap();
        assert_eq!(sdl.members[1].name, "sdl3-license.txt");
        assert_eq!(sdl.members[1].in_archive, "LICENSE.txt");
        assert!(sdl.members[1].optional_notice);
    }

    #[test]
    fn presentmon_package_is_pinned_to_official_intel_release() {
        let pm = lookup("presentmon").unwrap();
        assert_eq!(pm.folder, "tools");
        assert_eq!(pm.members.len(), 1);
        assert_eq!(pm.members[0].name, "PresentMon-2.6.1-x64.exe");
        assert_eq!(
            pm.members[0].sha256,
            "809c339627136cb618b1c702a330045614d90bed42a9a4c74f0d817d8142845a"
        );
    }
}
