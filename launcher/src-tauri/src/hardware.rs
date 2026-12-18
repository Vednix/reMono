use std::sync::OnceLock;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    pub vram_bytes: Option<usize>,
    pub cpu_name: Option<String>,
    pub logical_cores: usize,
    pub total_ram_bytes: Option<u64>,
    pub avail_ram_bytes: Option<u64>,
    pub os: String,
    pub os_build: u32,
    pub recommended_preload: String,
    pub rebar_recommended: bool,
    pub desktop_width: Option<u32>,
    pub desktop_height: Option<u32>,
}

pub fn recommend_rebar_direct(vram_bytes: Option<usize>) -> bool {
    const MIN_VRAM_BYTES: usize = 11 * (1 << 30) + (512 << 20); // 11.5 GiB (12 GB+ GPUs)
    vram_bytes.is_some_and(|b| b >= MIN_VRAM_BYTES)
}

fn recommend_preload(ram_bytes: Option<u64>) -> String {
    match ram_bytes.map(|b| b >> 30) {
        Some(gb) if gb >= 31 => "all".to_owned(),
        Some(gb) if gb >= 17 => "auto".to_owned(),
        Some(_) => "drawn".to_owned(),
        None => "auto".to_owned(),
    }
}

#[cfg(windows)]
fn detect_cpu_name() -> Option<String> {
    use windows::{
        Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        core::w,
    };
    let mut buf = [0u16; 256];
    let mut bytes = (buf.len() * std::mem::size_of::<u16>()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_err() {
        return None;
    }
    let len = (bytes as usize / 2).min(buf.len());
    let name = String::from_utf16_lossy(&buf[..len])
        .trim_end_matches('\0')
        .trim()
        .to_owned();
    (!name.is_empty()).then_some(name)
}

pub fn is_virtual_gpu(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "parsec",
        "virtual",
        "microsoft basic",
        "idd",
        "indirect display",
        "sunshine",
        "citrix",
        "spacedesk",
        "rustdesk",
        "remote display",
        "mirror driver",
        "dummy",
        "meta virtual",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

#[cfg(windows)]
pub fn gpu_driver_signature() -> Option<String> {
    static SIG: OnceLock<Option<String>> = OnceLock::new();
    SIG.get_or_init(|| {
        use windows::{
            Win32::Graphics::Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
                IDXGIFactory6,
            },
            core::Interface,
        };
        unsafe {
            let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
            let preferred = factory.cast::<IDXGIFactory6>().ok();
            let (adapter, desc) = (0..)
                .map_while(|index| {
                    preferred
                        .as_ref()
                        .map_or_else(
                            || factory.EnumAdapters1(index),
                            |f| {
                                f.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                                    index,
                                    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                                )
                            },
                        )
                        .ok()
                })
                .filter_map(|a| a.GetDesc1().ok().map(|d| (a, d)))
                .find(|(_, d)| {
                    let name = String::from_utf16_lossy(&d.Description);
                    d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
                        && !is_virtual_gpu(name.trim_end_matches('\0'))
                })?;
            let umd = adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok()? as u64;
            let a = (umd >> 48) & 0xffff;
            let b = (umd >> 32) & 0xffff;
            let c = (umd >> 16) & 0xffff;
            let d = umd & 0xffff;
            Some(format!("{:04x}:{:04x}:{a}.{b}.{c}.{d}", desc.VendorId, desc.DeviceId))
        }
    })
    .clone()
}

#[cfg(not(windows))]
pub fn gpu_driver_signature() -> Option<String> {
    None
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    static STATIC_HW: OnceLock<Hardware> = OnceLock::new();
    let mut hw = STATIC_HW
        .get_or_init(|| {
            use windows::{
                Wdk::System::SystemServices::RtlGetVersion,
                Win32::{
                    Graphics::Dxgi::{
                        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
                        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory1,
                        IDXGIFactory6,
                    },
                    System::SystemInformation::OSVERSIONINFOW,
                },
                core::Interface,
            };

            let mut version = OSVERSIONINFOW {
                dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
                ..Default::default()
            };
            let adapter = unsafe {
                CreateDXGIFactory1::<IDXGIFactory1>()
                    .ok()
                    .and_then(|factory| {
                        let preferred = factory.cast::<IDXGIFactory6>().ok();
                        (0..)
                            .map_while(|index| {
                                preferred
                                    .as_ref()
                                    .map_or_else(
                                        || factory.EnumAdapters1(index),
                                        |factory| {
                                            factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                                                index,
                                                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                                            )
                                        },
                                    )
                                    .ok()
                            })
                            .filter_map(|adapter| adapter.GetDesc1().ok())
                            .find(|desc| {
                                let name = String::from_utf16_lossy(&desc.Description);
                                desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
                                    && !is_virtual_gpu(name.trim_end_matches('\0'))
                            })
                    })
            };
            let mut mem = MEMORYSTATUSEX {
                dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            let (total_ram_bytes, avail_ram_bytes) =
                if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
                    (Some(mem.ullTotalPhys), Some(mem.ullAvailPhys))
                } else {
                    (None, None)
                };
            let (os, os_build) = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
                let name = if version.dwBuildNumber >= 22000 {
                    "Windows 11"
                } else {
                    "Windows 10"
                };
                (
                    format!(
                        "{name} · {}.{}.{}",
                        version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
                    ),
                    version.dwBuildNumber,
                )
            } else {
                ("Windows".into(), 0)
            };
            let vram_bytes = adapter.as_ref().map(|desc| desc.DedicatedVideoMemory);
            Hardware {
                gpu: adapter.as_ref().map(|desc| {
                    String::from_utf16_lossy(&desc.Description)
                        .trim_end_matches('\0')
                        .to_owned()
                }),
                vram_bytes,
                cpu_name: detect_cpu_name(),
                logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
                total_ram_bytes,
                avail_ram_bytes,
                os,
                os_build,
                recommended_preload: recommend_preload(total_ram_bytes),
                rebar_recommended: recommend_rebar_direct(vram_bytes),
                desktop_width: None,
                desktop_height: None,
            }
        })
        .clone();

    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
        hw.avail_ram_bytes = Some(mem.ullAvailPhys);
    }
    let (dw, dh) = detect_desktop_resolution();
    hw.desktop_width = dw;
    hw.desktop_height = dh;
    hw
}

#[cfg(windows)]
fn detect_desktop_resolution() -> (Option<u32>, Option<u32>) {
    use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    let mut dm = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let ok = unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut dm) }.as_bool();
    if ok && dm.dmPelsWidth > 0 && dm.dmPelsHeight > 0 {
        (Some(dm.dmPelsWidth), Some(dm.dmPelsHeight))
    } else {
        (None, None)
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    Hardware {
        gpu: None,
        vram_bytes: None,
        cpu_name: None,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        total_ram_bytes: None,
        avail_ram_bytes: None,
        os: std::env::consts::OS.to_owned(),
        os_build: 0,
        recommended_preload: "auto".to_owned(),
        rebar_recommended: false,
        desktop_width: None,
        desktop_height: None,
    }
}
