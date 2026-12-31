use std::sync::OnceLock;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuAdapter {
    /// 1-based index matching `LARP_ADAPTER=#N` order (`DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE`).
    pub index: usize,
    pub token: String,
    pub name: String,
    pub vram_bytes: usize,
    pub vendor_id: u32,
    pub device_id: u32,
    pub supports_rt: bool,
    pub supports_dlss: bool,
    pub supports_mesh_shaders: bool,
    pub supports_barycentrics: Option<bool>,
    pub supports_rebar: bool,
    pub is_intel_arc: bool,
    pub rebar_bios_enabled: Option<bool>,
    pub rebar_bar_bytes: Option<u64>,
    pub is_integrated: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    pub vram_bytes: Option<usize>,
    pub gpus: Vec<GpuAdapter>,
    pub selected_gpu_token: String,
    pub active_gpu_index: Option<usize>,
    pub multi_gpu: bool,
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
    pub supports_mesh_shaders: bool,
    pub supports_barycentrics: Option<bool>,
    pub supports_rebar: bool,
    pub is_intel_arc: bool,
    pub desktop_width: Option<u32>,
    pub desktop_height: Option<u32>,
}

pub fn gpu_is_integrated(name: &str, vram_bytes: usize) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.contains("intel") && !lower.contains("arc") {
        return true;
    }
    if (lower.contains("amd") || lower.contains("radeon"))
        && (lower == "amd radeon(tm) graphics"
            || lower == "amd radeon graphics"
            || lower.contains("radeon(tm) graphics")
            || lower.contains("vega ")
            || lower.contains("610m")
            || lower.contains("660m")
            || lower.contains("680m")
            || lower.contains("740m")
            || lower.contains("760m")
            || lower.contains("780m")
            || lower.contains("880m")
            || lower.contains("890m"))
    {
        return true;
    }
    vram_bytes > 0 && vram_bytes < (2usize << 30)
}

pub fn select_adapter_from_list<'a>(
    gpus: &'a [GpuAdapter],
    selected: &str,
) -> Option<&'a GpuAdapter> {
    if gpus.is_empty() {
        return None;
    }
    let trimmed = selected.trim();
    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") {
        if let Ok(idx) = trimmed.trim_start_matches('#').parse::<usize>()
            && let Some(found) = gpus.iter().find(|g| g.index == idx)
        {
            return Some(found);
        }
        let needle = trimmed.to_ascii_lowercase();
        if let Some(found) = gpus
            .iter()
            .find(|g| g.name.to_ascii_lowercase().contains(&needle))
        {
            return Some(found);
        }
    }
    gpus.iter().find(|g| !g.is_integrated).or_else(|| gpus.first())
}

pub fn project_selected_gpu(mut hw: Hardware, selected: &str) -> Hardware {
    let trimmed = selected.trim();
    hw.selected_gpu_token = if trimmed.is_empty() {
        "auto".to_owned()
    } else {
        trimmed.to_owned()
    };
    hw.multi_gpu = hw.gpus.len() >= 2;
    if let Some(chosen) = select_adapter_from_list(&hw.gpus, &hw.selected_gpu_token).cloned() {
        hw.gpu = Some(chosen.name.clone());
        hw.vram_bytes = Some(chosen.vram_bytes);
        hw.active_gpu_index = Some(chosen.index);
        hw.supports_rt = chosen.supports_rt;
        hw.supports_dlss = chosen.supports_dlss;
        hw.supports_mesh_shaders = chosen.supports_mesh_shaders;
        hw.supports_barycentrics = chosen.supports_barycentrics;
        hw.supports_rebar = chosen.supports_rebar;
        hw.is_intel_arc = chosen.is_intel_arc;
        hw.rebar_bios_enabled = chosen.rebar_bios_enabled;
        hw.rebar_bar_bytes = chosen.rebar_bar_bytes;
        hw.recommended_preload = recommend_preload(hw.total_ram_bytes, Some(chosen.vram_bytes));
        hw.rebar_recommended = chosen.supports_rebar && recommend_rebar_direct(Some(chosen.vram_bytes));
    }
    hw
}

pub fn detect_for_adapter(selected: &str) -> Hardware {
    project_selected_gpu(detect(), selected)
}

pub fn gpu_supports_dlss(gpu: Option<&str>) -> bool {
    let Some(name) = gpu else { return false };
    let lower = name.to_ascii_lowercase();
    lower.contains("nvidia") && lower.contains("rtx")
}

pub fn gpu_is_intel_arc(gpu: Option<&str>) -> bool {
    let Some(name) = gpu else { return false };
    let lower = name.to_ascii_lowercase();
    lower.contains("intel") && lower.contains("arc")
}

/// Fallback heuristic for hardware Mesh Shaders (DX12 Tier 1 + SM 6.6) when a
/// live D3D12 probe is unavailable. Pascal (GTX 1000), Maxwell (GTX 900),
/// Polaris (RX 400/500), Vega, and RDNA 1 (RX 5000) lack hardware Mesh Shaders.
pub fn gpu_supports_mesh_shaders(gpu: Option<&str>) -> bool {
    let Some(name) = gpu else { return true };
    let lower = name.to_ascii_lowercase();
    if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("quadro") {
        if lower.contains("rtx") || lower.contains("gtx 16") {
            return true;
        }
        if lower.contains("gtx 10")
            || lower.contains("gtx 9")
            || lower.contains("gtx 7")
            || lower.contains("gt 10")
            || lower.contains("titan x")
            || lower.contains("titan xp")
            || lower.contains("mx1")
            || lower.contains("mx2")
            || lower.contains("mx3")
        {
            return false;
        }
        return true;
    }
    if lower.contains("amd") || lower.contains("radeon") {
        if lower.contains("rx 5") && !lower.contains("rx 50") {
            return false; // RX 500 (Polaris) and RX 5000 (RDNA 1) lack Mesh Shaders
        }
        if lower.contains("vega") || lower.contains("rx 4") || lower.contains("r9 ") || lower.contains("r7 ") {
            return false;
        }
        return true; // RDNA 2/3/4 (RX 6000/7000/9000, 680M/780M/880M/890M)
    }
    if lower.contains("intel") {
        return lower.contains("arc");
    }
    true
}

/// Whether the GPU hardware architecture supports PCIe Resizable BAR / AMD SAM:
/// - NVIDIA: RTX 3000+ (Ampere/Ada/Blackwell). GTX 10/16 and RTX 20 lack ReBAR.
/// - AMD: RX 6000+ (RDNA 2/3/4). RX 5000 (RDNA 1) and older lack official SAM.
/// - Intel: Intel Arc A/B-Series (critical/mandatory for Arc).
pub fn gpu_supports_rebar(gpu: Option<&str>) -> bool {
    let Some(name) = gpu else { return false };
    let lower = name.to_ascii_lowercase();
    if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("quadro") {
        if !lower.contains("rtx") {
            return false; // GTX 10/16 and older have no ReBAR support
        }
        // RTX 2060/2070/2080 / Titan RTX (Turing) do not support ReBAR,
        // whereas workstation RTX 2000 Ada does.
        if (lower.contains("rtx 20") && !lower.contains("ada")) || lower.contains("titan rtx") {
            return false;
        }
        return true; // RTX 30/40/50/60, RTX A-series, RTX Ada/Blackwell
    }
    if lower.contains("amd") || lower.contains("radeon") {
        if lower.contains("rx 5") && !lower.contains("rx 50") {
            return false; // RX 500 / RX 5000 lack SAM
        }
        if lower.contains("vega") || lower.contains("rx 4") || lower.contains("r9 ") || lower.contains("r7 ") {
            return false;
        }
        return lower.contains("rx 6")
            || lower.contains("rx 7")
            || lower.contains("rx 8")
            || lower.contains("rx 9")
            || lower.contains("w6")
            || lower.contains("w7")
            || lower.contains("pro w");
    }
    if lower.contains("intel") {
        return lower.contains("arc");
    }
    false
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
    // On 4-8 GB VRAM cards (< 9.5 GiB) or <= 16 GB RAM PCs, keeping tens of thousands
    // of unseen graphics PSOs resident inflates driver unpooled VRAM and commit charge.
    // Essential ("drawn") only keeps previously drawn gameplay shaders (~150-250 MB RAM,
    // ~100-130 MB VRAM) with an automatic 2 GiB free-RAM safety floor, preventing the
    // multi-second world-entry stalls and missing geometry caused by "off".
    const UNDER_9_5_GIB: usize = (9 << 30) + (512 << 20);
    if vram_bytes.is_some_and(|b| b < UNDER_9_5_GIB) {
        return "drawn".to_owned();
    }
    match ram_bytes.map(|b| b >> 30) {
        Some(gb) if gb >= 31 => "all".to_owned(),
        Some(gb) if gb >= 17 => "auto".to_owned(),
        Some(_) => "drawn".to_owned(),
        None => "auto".to_owned(),
    }
}

/// Probes real DirectX 12 hardware capabilities on `adapter`:
/// returns `Some((supports_rt_dxr11, supports_mesh_shaders_sm66, barycentrics))`.
#[cfg(windows)]
fn probe_d3d12_features(
    adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter1,
) -> Option<(bool, bool, Option<bool>)> {
    use windows::{
        Win32::Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_12_0,
            Direct3D12::{
                D3D_SHADER_MODEL_6_6, D3D12_FEATURE_D3D12_OPTIONS5, D3D12_FEATURE_D3D12_OPTIONS7,
                D3D12_FEATURE_DATA_D3D12_OPTIONS5, D3D12_FEATURE_DATA_D3D12_OPTIONS7,
                D3D12_FEATURE_DATA_SHADER_MODEL, D3D12_FEATURE_SHADER_MODEL,
                D3D12_MESH_SHADER_TIER_NOT_SUPPORTED, D3D12_RAYTRACING_TIER_1_1,
                D3D12CreateDevice, ID3D12Device,
            },
        },
        core::{IUnknown, Interface},
    };
    unsafe {
        let unk: IUnknown = adapter.cast().ok()?;
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(&unk, D3D_FEATURE_LEVEL_12_0, &mut device).ok()?;
        let device = device?;

        let mut opts5 = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
        let rt_ok = device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS5,
                (&raw mut opts5).cast(),
                std::mem::size_of_val(&opts5) as u32,
            )
            .is_ok()
            && opts5.RaytracingTier.0 >= D3D12_RAYTRACING_TIER_1_1.0;

        let mut opts7 = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
        let mut sm = D3D12_FEATURE_DATA_SHADER_MODEL {
            HighestShaderModel: D3D_SHADER_MODEL_6_6,
        };
        let mesh_ok = device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS7,
                (&raw mut opts7).cast(),
                std::mem::size_of_val(&opts7) as u32,
            )
            .is_ok()
            && device
                .CheckFeatureSupport(
                    D3D12_FEATURE_SHADER_MODEL,
                    (&raw mut sm).cast(),
                    std::mem::size_of_val(&sm) as u32,
                )
                .is_ok()
            && opts7.MeshShaderTier != D3D12_MESH_SHADER_TIER_NOT_SUPPORTED
            && sm.HighestShaderModel.0 >= D3D_SHADER_MODEL_6_6.0;

        use windows::Win32::Graphics::Direct3D12::{D3D12_FEATURE_D3D12_OPTIONS3, D3D12_FEATURE_DATA_D3D12_OPTIONS3};
        let mut opts3 = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
        let barycentrics = device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS3,
            (&raw mut opts3).cast(),
            std::mem::size_of_val(&opts3) as u32,
        ).ok().map(|_| opts3.BarycentricsSupported.as_bool());
        Some((rt_ok, mesh_ok, barycentrics))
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
            let adapters: Vec<(IDXGIAdapter1, windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1, String)> = unsafe {
                CreateDXGIFactory1::<IDXGIFactory1>()
                    .ok()
                    .map(|factory| {
                        let preferred = factory.cast::<IDXGIFactory6>().ok();
                        let mut seen = Vec::<String>::new();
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
                            .filter_map(|adapter| adapter.GetDesc1().ok().map(|desc| (adapter, desc)))
                            .filter_map(|(adapter, desc)| {
                                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                                    return None;
                                }
                                let name = String::from_utf16_lossy(&desc.Description)
                                    .trim_end_matches('\0')
                                    .trim()
                                    .to_owned();
                                if name.is_empty() || is_virtual_gpu(&name) {
                                    return None;
                                }
                                if seen.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                                    return None;
                                }
                                seen.push(name.clone());
                                Some((adapter, desc, name))
                            })
                            .collect()
                    })
                    .unwrap_or_default()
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
            let gpus: Vec<GpuAdapter> = adapters
                .iter()
                .enumerate()
                .map(|(idx, (adp, desc, name))| {
                    let vram_bytes = desc.DedicatedVideoMemory;
                    let (rebar_bios_enabled, rebar_bar_bytes) =
                        detect_rebar_bios(desc.VendorId, desc.DeviceId);
                    let d3d12_caps = probe_d3d12_features(adp);
                    let supports_rt = d3d12_caps
                        .map(|(rt, _, _)| rt)
                        .unwrap_or_else(|| gpu_supports_rt(Some(name)));
                    let supports_mesh_shaders = d3d12_caps
                        .map(|(_, mesh, _)| mesh)
                        .unwrap_or_else(|| gpu_supports_mesh_shaders(Some(name)));
                    let supports_dlss = gpu_supports_dlss(Some(name));
                    let supports_rebar = gpu_supports_rebar(Some(name));
                    let is_intel_arc = gpu_is_intel_arc(Some(name));
                    let index = idx + 1;
                    GpuAdapter {
                        index,
                        token: format!("#{index}"),
                        name: name.clone(),
                        vram_bytes,
                        vendor_id: desc.VendorId,
                        device_id: desc.DeviceId,
                        supports_rt,
                        supports_dlss,
                        supports_mesh_shaders,
                        supports_barycentrics: d3d12_caps.and_then(|caps| caps.2),
                        supports_rebar,
                        is_intel_arc,
                        rebar_bios_enabled,
                        rebar_bar_bytes,
                        is_integrated: gpu_is_integrated(name, vram_bytes),
                    }
                })
                .collect();
            let base_hw = Hardware {
                gpu: None,
                vram_bytes: None,
                multi_gpu: gpus.len() >= 2,
                gpus,
                selected_gpu_token: "auto".into(),
                active_gpu_index: None,
                cpu_name: detect_cpu_name(),
                logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
                total_ram_bytes,
                avail_ram_bytes,
                os,
                os_build,
                recommended_preload: recommend_preload(total_ram_bytes, None),
                rebar_recommended: false,
                rebar_bios_enabled: None,
                rebar_bar_bytes: None,
                supports_rt: true,
                supports_dlss: false,
                supports_mesh_shaders: true,
                supports_barycentrics: None,
                supports_rebar: false,
                is_intel_arc: false,
                desktop_width: None,
                desktop_height: None,
            };
            project_selected_gpu(base_hw, "auto")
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

/// Fast live query of the primary monitor's current desktop pixel dimensions.
pub fn desktop_resolution() -> Option<(u32, u32)> {
    #[cfg(windows)]
    {
        let (w, h) = detect_desktop_resolution();
        w.zip(h)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    Hardware {
        gpu: None,
        vram_bytes: None,
        gpus: Vec::new(),
        selected_gpu_token: "auto".into(),
        active_gpu_index: None,
        multi_gpu: false,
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
        supports_mesh_shaders: true,
        supports_barycentrics: None,
        supports_rebar: false,
        is_intel_arc: false,
        desktop_width: None,
        desktop_height: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_capabilities_distinguish_gtx_rtx_and_low_vram_preload() {
        // Pascal GTX 1060: no DLSS, no RT, no Mesh Shaders, no ReBAR
        assert!(!gpu_supports_dlss(Some("NVIDIA GeForce GTX 1060 6GB")));
        assert!(!gpu_supports_rt(Some("NVIDIA GeForce GTX 1060 6GB")));
        assert!(!gpu_supports_mesh_shaders(Some("NVIDIA GeForce GTX 1060 6GB")));
        assert!(!gpu_supports_rebar(Some("NVIDIA GeForce GTX 1060 6GB")));
        // Turing GTX 1650/1660: Mesh Shaders yes, no RT/DLSS/ReBAR
        assert!(!gpu_supports_dlss(Some("NVIDIA GeForce GTX 1650")));
        assert!(!gpu_supports_rt(Some("NVIDIA GeForce GTX 1650")));
        assert!(gpu_supports_mesh_shaders(Some("NVIDIA GeForce GTX 1650")));
        assert!(gpu_supports_mesh_shaders(Some("NVIDIA GeForce GTX 1660 SUPER")));
        assert!(!gpu_supports_rebar(Some("NVIDIA GeForce GTX 1650")));
        // Turing RTX 2060: DLSS + RT + Mesh Shaders, no ReBAR
        assert!(gpu_supports_dlss(Some("NVIDIA GeForce RTX 2060")));
        assert!(gpu_supports_rt(Some("NVIDIA GeForce RTX 2060")));
        assert!(gpu_supports_mesh_shaders(Some("NVIDIA GeForce RTX 2060")));
        assert!(!gpu_supports_rebar(Some("NVIDIA GeForce RTX 2060")));
        // Ampere/Blackwell RTX 30/50: full feature set including ReBAR
        assert!(gpu_supports_dlss(Some("NVIDIA GeForce RTX 5060")));
        assert!(gpu_supports_rt(Some("NVIDIA GeForce RTX 5060")));
        assert!(gpu_supports_mesh_shaders(Some("NVIDIA GeForce RTX 5060")));
        assert!(gpu_supports_rebar(Some("NVIDIA GeForce RTX 5060")));
        // AMD RDNA 1 (RX 5700 XT) vs RDNA 3 (RX 7800 XT)
        assert!(!gpu_supports_rt(Some("AMD Radeon RX 5700 XT")));
        assert!(!gpu_supports_mesh_shaders(Some("AMD Radeon RX 5700 XT")));
        assert!(!gpu_supports_rebar(Some("AMD Radeon RX 5700 XT")));
        assert!(!gpu_supports_dlss(Some("AMD Radeon RX 7800 XT")));
        assert!(gpu_supports_rt(Some("AMD Radeon RX 7800 XT")));
        assert!(gpu_supports_mesh_shaders(Some("AMD Radeon RX 7800 XT")));
        assert!(gpu_supports_rebar(Some("AMD Radeon RX 7800 XT")));
        // Intel Arc
        assert!(gpu_supports_rt(Some("Intel(R) Arc(TM) B580 Graphics")));
        assert!(gpu_supports_mesh_shaders(Some("Intel(R) Arc(TM) B580 Graphics")));
        assert!(gpu_supports_rebar(Some("Intel(R) Arc(TM) B580 Graphics")));
        assert!(gpu_is_intel_arc(Some("Intel(R) Arc(TM) B580 Graphics")));
        // Preload recommendations:
        // - <= 16 GB RAM or <= 8 GB VRAM -> "drawn" (Essential: ~190 MB RAM, zero world-entry stalls)
        // - 32 GB+ RAM + 16 GB VRAM -> "all"
        assert_eq!(
            recommend_preload(Some(16u64 << 30), Some(6usize << 30)),
            "drawn"
        );
        assert_eq!(
            recommend_preload(Some(16u64 << 30), Some(4usize << 30)),
            "drawn"
        );
        assert_eq!(
            recommend_preload(Some(32u64 << 30), Some(4usize << 30)),
            "drawn"
        );
        assert_eq!(
            recommend_preload(Some(24u64 << 30), Some(8usize << 30)),
            "drawn"
        );
        assert_eq!(
            recommend_preload(Some(64u64 << 30), Some(16usize << 30)),
            "all"
        );
    }

    #[test]
    fn detect_for_adapter_projects_selected_gpu_capabilities_in_multi_gpu_setup() {
        let igpu = GpuAdapter {
            index: 1,
            token: "#1".into(),
            name: "Intel(R) UHD Graphics".into(),
            vram_bytes: 512 << 20,
            vendor_id: 0x8086,
            device_id: 0x9a49,
            supports_rt: false,
            supports_dlss: false,
            supports_mesh_shaders: false,
            supports_barycentrics: Some(false),
            supports_rebar: false,
            is_intel_arc: false,
            rebar_bios_enabled: None,
            rebar_bar_bytes: None,
            is_integrated: true,
        };
        let dgpu = GpuAdapter {
            index: 2,
            token: "#2".into(),
            name: "NVIDIA GeForce RTX 4060 Laptop GPU".into(),
            vram_bytes: 8usize << 30,
            vendor_id: 0x10de,
            device_id: 0x28a0,
            supports_rt: true,
            supports_dlss: true,
            supports_mesh_shaders: true,
            supports_barycentrics: Some(true),
            supports_rebar: true,
            is_intel_arc: false,
            rebar_bios_enabled: Some(true),
            rebar_bar_bytes: Some(8u64 << 30),
            is_integrated: false,
        };
        let base = Hardware {
            gpu: None,
            vram_bytes: None,
            gpus: vec![igpu, dgpu],
            selected_gpu_token: "auto".into(),
            active_gpu_index: None,
            multi_gpu: true,
            cpu_name: None,
            logical_cores: 16,
            total_ram_bytes: Some(32u64 << 30),
            avail_ram_bytes: None,
            os: "Windows 11".into(),
            os_build: 26100,
            recommended_preload: "auto".into(),
            rebar_recommended: false,
            rebar_bios_enabled: None,
            rebar_bar_bytes: None,
            supports_rt: false,
            supports_dlss: false,
            supports_mesh_shaders: false,
            supports_barycentrics: None,
            supports_rebar: false,
            is_intel_arc: false,
            desktop_width: None,
            desktop_height: None,
        };
        let auto_hw = project_selected_gpu(base.clone(), "auto");
        assert!(auto_hw.multi_gpu);
        assert_eq!(auto_hw.active_gpu_index, Some(2));
        assert!(auto_hw.supports_mesh_shaders && auto_hw.supports_dlss);

        let igpu_hw = project_selected_gpu(base, "#1");
        assert_eq!(igpu_hw.active_gpu_index, Some(1));
        assert!(!igpu_hw.supports_mesh_shaders && !igpu_hw.supports_dlss);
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
