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
    pub rebar_bios_enabled: Option<bool>,
    pub rebar_bar_bytes: Option<u64>,
    pub supports_rt: bool,
    pub supports_dlss: bool,
    pub desktop_width: Option<u32>,
    pub desktop_height: Option<u32>,
}

pub fn gpu_supports_dlss(gpu: Option<&str>) -> bool {
    let Some(name) = gpu else { return false };
    let lower = name.to_ascii_lowercase();
    lower.contains("nvidia") && lower.contains("rtx")
}

pub fn gpu_supports_rt(gpu: Option<&str>) -> bool {
    let Some(name) = gpu else { return true };
    let lower = name.to_ascii_lowercase();
    if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("quadro") {
        return lower.contains("rtx");
    }
    if lower.contains("amd") || lower.contains("radeon") {
        if lower.contains("rx 5") && !lower.contains("rx 50") {
            return false; // RX 500 / RX 5000 series (Polaris / RDNA 1) lack DXR 1.1
        }
        if lower.contains("vega") || lower.contains("rx 4") {
            return false;
        }
        return true; // RDNA 2/3/4 (RX 6000/7000/9000, 680M/780M/880M/890M)
    }
    if lower.contains("intel") {
        return lower.contains("arc");
    }
    true
}

pub fn recommend_rebar_direct(vram_bytes: Option<usize>) -> bool {
    const MIN_VRAM_BYTES: usize = 11 * (1 << 30) + (512 << 20); // 11.5 GiB (12 GB+ GPUs)
    vram_bytes.is_some_and(|b| b >= MIN_VRAM_BYTES)
}

/// Detects whether BIOS Resizable BAR (Large PCIe BAR >= 512 MiB) is active
/// for the PCI display adapter matching `(vendor_id, device_id)` via CfgMgr32.
#[cfg(windows)]
pub fn detect_rebar_bios(vendor_id: u32, device_id: u32) -> (Option<bool>, Option<u64>) {
    const CR_SUCCESS: u32 = 0;
    const CM_GETIDLIST_FILTER_CLASS: u32 = 0x0000_0200;
    const CM_GETIDLIST_FILTER_PRESENT: u32 = 0x0000_0100;
    const ALLOC_LOG_CONF: u32 = 0x0000_0002;
    const RES_TYPE_MEM: u32 = 0x0000_0001;
    const RES_TYPE_MEM_LARGE: u32 = 0x0000_0007;
    const REBAR_MIN_BAR_BYTES: u64 = 512 * 1024 * 1024; // Non-ReBAR BAR1 is <= 256 MiB

    #[link(name = "cfgmgr32")]
    unsafe extern "system" {
        fn CM_Get_Device_ID_List_SizeW(pul_len: *mut u32, psz_filter: *const u16, ul_flags: u32) -> u32;
        fn CM_Get_Device_ID_ListW(psz_filter: *const u16, buffer: *mut u16, buffer_len: u32, ul_flags: u32) -> u32;
        fn CM_Locate_DevNodeW(pdn_dev_inst: *mut u32, p_device_id: *const u16, ul_flags: u32) -> u32;
        fn CM_Get_First_Log_Conf(plc_log_conf: *mut usize, dn_dev_inst: u32, ul_flags: u32) -> u32;
        fn CM_Get_Next_Res_Des(
            prd_res_des: *mut usize,
            rd_res_des: usize,
            for_resource: u32,
            p_resource_id: *mut u32,
            ul_flags: u32,
        ) -> u32;
        fn CM_Get_Res_Des_Data_Size(pul_size: *mut u32, rd_res_des: usize, ul_flags: u32) -> u32;
        fn CM_Get_Res_Des_Data(rd_res_des: usize, buffer: *mut u8, buffer_len: u32, ul_flags: u32) -> u32;
        fn CM_Free_Res_Des_Handle(rd_res_des: usize) -> u32;
        fn CM_Free_Log_Conf_Handle(lc_log_conf: usize) -> u32;
    }

    if vendor_id == 0 || device_id == 0 {
        return (None, None);
    }

    let class_guid: Vec<u16> = "{4d36e968-e325-11ce-bfc1-08002be10318}\0"
        .encode_utf16()
        .collect();
    let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    let mut len: u32 = 0;
    if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, class_guid.as_ptr(), flags) } != CR_SUCCESS
        || len == 0
    {
        return (None, None);
    }

    let mut list_buf = vec![0u16; len as usize];
    if unsafe { CM_Get_Device_ID_ListW(class_guid.as_ptr(), list_buf.as_mut_ptr(), len, flags) }
        != CR_SUCCESS
    {
        return (None, None);
    }

    let wanted_prefix = format!("PCI\\VEN_{vendor_id:04X}&DEV_{device_id:04X}");
    let mut max_bar_bytes: u64 = 0;
    let mut found_device = false;

    for slice in list_buf.split(|&c| c == 0) {
        if slice.is_empty() {
            break;
        }
        let dev_id = String::from_utf16_lossy(slice);
        if !dev_id.to_ascii_uppercase().starts_with(&wanted_prefix) {
            continue;
        }
        let mut dev_id_w: Vec<u16> = slice.to_vec();
        dev_id_w.push(0);
        let mut dev_inst: u32 = 0;
        if unsafe { CM_Locate_DevNodeW(&mut dev_inst, dev_id_w.as_ptr(), 0) } != CR_SUCCESS {
            continue;
        }
        let mut lc: usize = 0;
        if unsafe { CM_Get_First_Log_Conf(&mut lc, dev_inst, ALLOC_LOG_CONF) } != CR_SUCCESS {
            continue;
        }
        for res_type in [RES_TYPE_MEM_LARGE, RES_TYPE_MEM] {
            let mut cur = lc;
            let mut next: usize = 0;
            let mut rid: u32 = 0;
            while unsafe { CM_Get_Next_Res_Des(&mut next, cur, res_type, &mut rid, 0) } == CR_SUCCESS {
                if cur != lc {
                    unsafe { CM_Free_Res_Des_Handle(cur) };
                }
                cur = next;
                let mut sz: u32 = 0;
                if unsafe { CM_Get_Res_Des_Data_Size(&mut sz, cur, 0) } == CR_SUCCESS && sz >= 24 {
                    let mut buf = vec![0u8; sz as usize];
                    if unsafe { CM_Get_Res_Des_Data(cur, buf.as_mut_ptr(), sz, 0) } == CR_SUCCESS {
                        let base = u64::from_le_bytes(buf[8..16].try_into().unwrap_or([0; 8]));
                        let end = u64::from_le_bytes(buf[16..24].try_into().unwrap_or([0; 8]));
                        if end > base {
                            let range_len = end.saturating_sub(base).saturating_add(1);
                            found_device = true;
                            if range_len > max_bar_bytes {
                                max_bar_bytes = range_len;
                            }
                        }
                    }
                }
            }
            if cur != lc {
                unsafe { CM_Free_Res_Des_Handle(cur) };
            }
        }
        unsafe { CM_Free_Log_Conf_Handle(lc) };
    }

    if !found_device {
        return (None, None);
    }
    (Some(max_bar_bytes >= REBAR_MIN_BAR_BYTES), Some(max_bar_bytes))
}

#[cfg(not(windows))]
pub fn detect_rebar_bios(_vendor_id: u32, _device_id: u32) -> (Option<bool>, Option<u64>) {
    (None, None)
}

fn recommend_preload(ram_bytes: Option<u64>, vram_bytes: Option<usize>) -> String {
    // On 4-6 GB VRAM cards, keeping tens of thousands of unseen graphics PSOs resident
    // inflates driver unpooled VRAM (~200-400 MB) and commit charge. Prefer Drawn-only.
    if vram_bytes.is_some_and(|b| b < (7 << 30)) {
        return "drawn".to_owned();
    }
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
            let (rebar_bios_enabled, rebar_bar_bytes) = adapter
                .as_ref()
                .map(|desc| detect_rebar_bios(desc.VendorId, desc.DeviceId))
                .unwrap_or((None, None));
            let gpu_name = adapter.as_ref().map(|desc| {
                String::from_utf16_lossy(&desc.Description)
                    .trim_end_matches('\0')
                    .to_owned()
            });
            let supports_rt = gpu_supports_rt(gpu_name.as_deref());
            let supports_dlss = gpu_supports_dlss(gpu_name.as_deref());
            Hardware {
                gpu: gpu_name,
                vram_bytes,
                cpu_name: detect_cpu_name(),
                logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
                total_ram_bytes,
                avail_ram_bytes,
                os,
                os_build,
                recommended_preload: recommend_preload(total_ram_bytes, vram_bytes),
                rebar_recommended: recommend_rebar_direct(vram_bytes),
                rebar_bios_enabled,
                rebar_bar_bytes,
                supports_rt,
                supports_dlss,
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
        rebar_bios_enabled: None,
        rebar_bar_bytes: None,
        supports_rt: true,
        supports_dlss: false,
        desktop_width: None,
        desktop_height: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_capabilities_distinguish_gtx_rtx_and_low_vram_preload() {
        assert!(!gpu_supports_dlss(Some("NVIDIA GeForce GTX 1650")));
        assert!(!gpu_supports_rt(Some("NVIDIA GeForce GTX 1650")));
        assert!(gpu_supports_dlss(Some("NVIDIA GeForce RTX 5060")));
        assert!(gpu_supports_rt(Some("NVIDIA GeForce RTX 5060")));
        assert!(!gpu_supports_dlss(Some("AMD Radeon RX 7800 XT")));
        assert!(gpu_supports_rt(Some("AMD Radeon RX 7800 XT")));
        assert!(!gpu_supports_rt(Some("AMD Radeon RX 5700 XT")));
        assert!(gpu_supports_rt(Some("Intel(R) Arc(TM) B580 Graphics")));
        assert_eq!(
            recommend_preload(Some(32u64 << 30), Some(4usize << 30)),
            "drawn"
        );
        assert_eq!(
            recommend_preload(Some(64u64 << 30), Some(16usize << 30)),
            "all"
        );
    }

    #[test]
    fn detect_hardware_populates_rebar_without_panic() {
        let hw = detect();
        if let Some(enabled) = hw.rebar_bios_enabled {
            let bytes = hw.rebar_bar_bytes.unwrap_or(0);
            if enabled {
                assert!(bytes >= 512 * 1024 * 1024, "expected >= 512 MiB BAR when ReBAR is enabled, got {bytes}");
            }
        }
    }
}
