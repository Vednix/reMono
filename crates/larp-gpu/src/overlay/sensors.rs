//! What the F9 "Advanced" panel and smart "Limiter" read beyond the frame's
//! own figures:
//! - GPU temperature, clocks, power, throttle bits and PCIe link (from
//!   NVIDIA's `nvml.dll`, or optional HWiNFO64 / MSI Afterburner shared memory
//!   on AMD/Intel GPUs),
//! - CPU effective boost clock and base clock (from Win32 `CallNtPowerInformation`
//!   + locale-independent PDH `% Processor Performance`, zero admin, zero driver),
//! - Optional CPU package temperature (from read-only shared memory when
//!   HWiNFO64 `Global\HWiNFO_SENS_SM2`, MSI Afterburner `MAHMSharedMemory`, or
//!   Core Temp `CoreTempMappingObject` is running — zero Ring-0 driver),
//! - System power/battery state (`GetSystemPowerStatus` + `PowerGetActiveScheme`),
//! - Processor identity and PC RAM / Commit charge.
//!
//! All live sensor queries are cached (~950 ms) and invoked exclusively off
//! the D3D12 present thread (`perf::off_present()`), adding zero frame-time cost.

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows_sys::Win32::System::Memory::{
    FILE_MAP_READ, MEMORY_BASIC_INFORMATION, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery,
};

/// The card, as the host picked it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuIdentity {
    pub name: String,
    /// The card's own memory, bytes.
    pub dedicated: u64,
    /// The driver's version, as the user-facing text.
    pub driver: Option<String>,
}

static IDENTITY: OnceLock<GpuIdentity> = OnceLock::new();

/// The driver's user-mode version (`CheckInterfaceSupport`'s four 16-bit
/// parts) as its text: NVIDIA's `576.40` from `32.0.15.7640`, else the four
/// parts.
pub(crate) fn driver_text(umd: u64, nvidia: bool) -> String {
    let part = |shift: u32| ((umd >> shift) & 0xffff) as u32;
    let (a, b, c, d) = (part(48), part(32), part(16), part(0));
    if nvidia {
        format!("{}.{:02}", (c % 10) * 100 + d / 100, d % 100)
    } else {
        format!("{a}.{b}.{c}.{d}")
    }
}

pub(crate) fn set_gpu_identity(name: &str, dedicated: u64, umd: Option<u64>, nvidia: bool) {
    let _ = IDENTITY.set(GpuIdentity {
        name: name.trim().to_owned(),
        dedicated,
        driver: umd.map(|v| driver_text(v, nvidia)),
    });
}

pub(crate) fn gpu_identity() -> Option<&'static GpuIdentity> {
    IDENTITY.get()
}

/// NVML throttle reason bit masks.
const NVML_SW_POWER: u64 = 0x4;
const NVML_HW_SLOWDOWN: u64 = 0x8;
const NVML_SW_THERMAL: u64 = 0x20;
const NVML_HW_THERMAL: u64 = 0x40;
const NVML_HW_POWER_BRAKE: u64 = 0x80;

/// One reading of the card's sensors.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct GpuSensors {
    pub temp_c: Option<u32>,
    pub core_mhz: Option<u32>,
    pub memory_mhz: Option<u32>,
    pub power_w: Option<f32>,
    pub limit_w: Option<f32>,
    /// Why the card holds its clocks back (NVML's throttle bits), 0 for none.
    pub throttle: u64,
    pub pcie_gen: Option<u32>,
    pub pcie_max_gen: Option<u32>,
    pub pcie_width: Option<u32>,
    pub pcie_max_width: Option<u32>,
}

impl GpuSensors {
    /// True when the GPU driver reports hardware or software thermal slowdown.
    pub(crate) fn is_thermal_throttling(&self) -> bool {
        self.throttle & (NVML_HW_THERMAL | NVML_SW_THERMAL) != 0
    }

    /// True when board power is genuinely near the enforced TDP limit (>= 90%),
    /// preventing transient sub-millisecond `NVML_SW_POWER` pulses from
    /// false-alarming `GPU POWER` when average draw is well below TDP
    /// (e.g. 195 / 300 W).
    pub(crate) fn power_near_limit(&self) -> bool {
        match (self.power_w, self.limit_w) {
            (Some(p), Some(lim)) if lim > 0.0 => p >= lim * 0.90,
            _ => true,
        }
    }

    /// True when the GPU driver reports a hardware power brake or a software
    /// power cap while actually drawing >= 90% of the enforced power limit.
    pub(crate) fn is_power_throttling(&self) -> bool {
        (self.throttle & NVML_HW_POWER_BRAKE != 0)
            || ((self.throttle & NVML_SW_POWER != 0) && self.power_near_limit())
    }

    /// True when hardware thermal or power-brake protection is engaged.
    pub(crate) fn is_severe_throttle(&self) -> bool {
        self.throttle & (NVML_HW_THERMAL | NVML_SW_THERMAL | NVML_HW_POWER_BRAKE) != 0
    }

    /// The throttle bits as the short text of the main reasons, `None` when
    /// the clocks are free.
    pub(crate) fn throttle_text(&self) -> Option<&'static str> {
        if self.is_thermal_throttling() {
            Some("Temperature")
        } else if self.throttle & NVML_HW_POWER_BRAKE != 0 {
            Some("Power brake")
        } else if (self.throttle & NVML_SW_POWER != 0) && self.power_near_limit() {
            Some("Power limit")
        } else if self.throttle & NVML_HW_SLOWDOWN != 0 {
            Some("Hardware slowdown")
        } else {
            None
        }
    }

    /// True when PCIe lane width is narrower than max (e.g., `x4`/`x1` on an
    /// `x16` card — width never drops for idle power saving), OR when under
    /// active load (`gpu_busy >= 50%`) the link is stuck at Gen1/Gen2 below max.
    pub(crate) fn pcie_degraded(&self, gpu_busy: Option<f32>) -> bool {
        let width_cut = match (self.pcie_width, self.pcie_max_width) {
            (Some(w), Some(mw)) if w > 0 && mw > 0 && w < mw => true,
            _ => false,
        };
        let gen_stuck = match (self.pcie_gen, self.pcie_max_gen) {
            (Some(g), Some(mg)) if g > 0 && mg > 0 && g < mg && g <= 2 => {
                gpu_busy.is_some_and(|b| b >= 50.0)
            }
            _ => false,
        };
        width_cut || gen_stuck
    }

    /// Concise formatted PCIe link string, e.g. `Gen4 x16` or `Gen3 x4 (max x16)`.
    pub(crate) fn pcie_text(&self, gpu_busy: Option<f32>) -> Option<String> {
        let (g, w) = (self.pcie_gen?, self.pcie_width?);
        if g == 0 || w == 0 {
            return None;
        }
        if self.pcie_degraded(gpu_busy) {
            let max_s = match (self.pcie_max_gen, self.pcie_max_width) {
                (_, Some(mw)) if mw > w => format!("max x{mw}"),
                (Some(mg), _) if mg > g => format!("max Gen{mg}"),
                _ => "degraded".to_owned(),
            };
            Some(format!("Gen{g} x{w} ({max_s})"))
        } else {
            Some(format!("Gen{g} x{w}"))
        }
    }
}

type Device = *mut c_void;
type Status = u32;
type Query = unsafe extern "C" fn(Device, u32, *mut u32) -> Status;
type Single = unsafe extern "C" fn(Device, *mut u32) -> Status;

struct Nvml {
    device: Device,
    temperature: Query,
    clock: Query,
    power: Single,
    limit: Single,
    throttle: Option<unsafe extern "C" fn(Device, *mut u64) -> Status>,
    pcie_gen: Option<Single>,
    pcie_max_gen: Option<Single>,
    pcie_width: Option<Single>,
    pcie_max_width: Option<Single>,
}

// SAFETY: the device handle is an opaque value the library owns and keeps
// valid for the process; its queries may be made from any thread.
unsafe impl Send for Nvml {}
// SAFETY: as above.
unsafe impl Sync for Nvml {}

fn load_sys_dll(name: &str) -> *mut c_void {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.push(0);
    // SAFETY: null-terminated DLL name loaded strictly from System32.
    unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) }
}

fn load_nvml() -> Option<Nvml> {
    let module = load_sys_dll("nvml.dll");
    if module.is_null() {
        return None;
    }
    macro_rules! export {
        ($name:literal) => {
            // SAFETY: a null-terminated name, a module that stays loaded.
            unsafe { GetProcAddress(module, concat!($name, "\0").as_ptr()) }
        };
    }
    macro_rules! required {
        ($name:literal) => {
            match export!($name) {
                // SAFETY: the export has the signature NVML's header gives it.
                Some(export) => unsafe { std::mem::transmute(export) },
                None => return None,
            }
        };
    }
    macro_rules! opt_single {
        ($name:literal) => {
            export!($name).map(|f| unsafe { std::mem::transmute::<_, Single>(f) })
        };
    }
    let init: unsafe extern "C" fn() -> Status = required!("nvmlInit_v2");
    let count: unsafe extern "C" fn(*mut u32) -> Status = required!("nvmlDeviceGetCount_v2");
    let by_index: unsafe extern "C" fn(u32, *mut Device) -> Status = required!("nvmlDeviceGetHandleByIndex_v2");
    // SAFETY: NVML's documented entry point.
    if unsafe { init() } != 0 {
        return None;
    }
    let mut devices = 0u32;
    // SAFETY: initialized NVML and a valid output pointer.
    if unsafe { count(&mut devices) } != 0 || devices != 1 {
        return None;
    }
    let mut device: Device = std::ptr::null_mut();
    // SAFETY: valid device pointer slot.
    if unsafe { by_index(0, &mut device) } != 0 || device.is_null() {
        return None;
    }
    let throttle_fn = export!("nvmlDeviceGetCurrentClocksEventReasons")
        .or_else(|| export!("nvmlDeviceGetCurrentClocksThrottleReasons"))
        // SAFETY: `(device, *mut unsigned long long)`, as NVML's header says.
        .map(|f| unsafe { std::mem::transmute::<_, unsafe extern "C" fn(Device, *mut u64) -> Status>(f) });
    Some(Nvml {
        device,
        temperature: required!("nvmlDeviceGetTemperature"),
        clock: required!("nvmlDeviceGetClockInfo"),
        power: required!("nvmlDeviceGetPowerUsage"),
        limit: required!("nvmlDeviceGetEnforcedPowerLimit"),
        throttle: throttle_fn,
        pcie_gen: opt_single!("nvmlDeviceGetCurrPcieLinkGeneration"),
        pcie_max_gen: opt_single!("nvmlDeviceGetMaxPcieLinkGeneration"),
        pcie_width: opt_single!("nvmlDeviceGetCurrPcieLinkWidth"),
        pcie_max_width: opt_single!("nvmlDeviceGetMaxPcieLinkWidth"),
    })
}

fn read_nvml(nvml: &Nvml) -> GpuSensors {
    const TEMPERATURE_GPU: u32 = 0;
    const CLOCK_GRAPHICS: u32 = 0;
    const CLOCK_MEMORY: u32 = 2;
    let query = |f: Query, kind: u32| {
        let mut out = 0u32;
        // SAFETY: a live device and a place for one number.
        (unsafe { f(nvml.device, kind, &mut out) } == 0).then_some(out)
    };
    let single = |f: Single| {
        let mut out = 0u32;
        // SAFETY: a live device and a place for one number.
        (unsafe { f(nvml.device, &mut out) } == 0).then_some(out)
    };
    let opt_single = |f: Option<Single>| f.and_then(single);
    let throttle = nvml
        .throttle
        .and_then(|f| {
            let mut bits = 0u64;
            // SAFETY: a live device and a place for one number.
            (unsafe { f(nvml.device, &mut bits) } == 0).then_some(bits)
        })
        .unwrap_or(0);
    GpuSensors {
        temp_c: query(nvml.temperature, TEMPERATURE_GPU),
        core_mhz: query(nvml.clock, CLOCK_GRAPHICS),
        memory_mhz: query(nvml.clock, CLOCK_MEMORY),
        power_w: single(nvml.power).map(|mw| mw as f32 / 1000.0),
        limit_w: single(nvml.limit).map(|mw| mw as f32 / 1000.0),
        throttle,
        pcie_gen: opt_single(nvml.pcie_gen),
        pcie_max_gen: opt_single(nvml.pcie_max_gen),
        pcie_width: opt_single(nvml.pcie_width),
        pcie_max_width: opt_single(nvml.pcie_max_width),
    }
}

/// Optional read-only external sensor readings from HWiNFO64, MSI Afterburner,
/// or Core Temp shared memory. Zero Ring-0 driver required; returns empty when
/// none of those monitoring tools is running.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ExtSensorSample {
    cpu_temp_c: Option<u32>,
    gpu_temp_c: Option<u32>,
    gpu_clock_mhz: Option<u32>,
    gpu_mem_mhz: Option<u32>,
    gpu_power_w: Option<f32>,
}

impl ExtSensorSample {
    fn merge_missing(&mut self, other: Self) {
        if self.cpu_temp_c.is_none() {
            self.cpu_temp_c = other.cpu_temp_c;
        }
        if self.gpu_temp_c.is_none() {
            self.gpu_temp_c = other.gpu_temp_c;
        }
        if self.gpu_clock_mhz.is_none() {
            self.gpu_clock_mhz = other.gpu_clock_mhz;
        }
        if self.gpu_mem_mhz.is_none() {
            self.gpu_mem_mhz = other.gpu_mem_mhz;
        }
        if self.gpu_power_w.is_none() {
            self.gpu_power_w = other.gpu_power_w;
        }
    }

    fn has_all(&self) -> bool {
        self.cpu_temp_c.is_some()
            && self.gpu_temp_c.is_some()
            && self.gpu_clock_mhz.is_some()
            && self.gpu_power_w.is_some()
    }
}

fn read_shared_mem_with<F>(mapping_name: &str, parse: F) -> ExtSensorSample
where
    F: FnOnce(&[u8]) -> ExtSensorSample,
{
    let mut name: Vec<u16> = mapping_name.encode_utf16().collect();
    name.push(0);
    // SAFETY: read-only lookup of optional shared memory mapping.
    let handle = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
    if handle.is_null() {
        return ExtSensorSample::default();
    }
    // SAFETY: valid read-only mapping handle.
    let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 0) };
    if view.Value.is_null() {
        unsafe { CloseHandle(handle) };
        return ExtSensorSample::default();
    }

    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let region_size = unsafe {
        if VirtualQuery(view.Value, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) != 0 {
            mbi.RegionSize
        } else {
            0
        }
    };

    let out = if region_size > 0 {
        // SAFETY: `region_size` bytes are mapped readable starting at `view.Value`.
        let buf = unsafe { std::slice::from_raw_parts(view.Value.cast::<u8>(), region_size) };
        parse(buf)
    } else {
        ExtSensorSample::default()
    };

    unsafe {
        UnmapViewOfFile(view);
        CloseHandle(handle);
    }
    out
}

fn parse_hwinfo_shared_mem(buf: &[u8]) -> ExtSensorSample {
    const HWINFO_SIG: u32 = 0x5369_5748; // 'HWiS'
    const HEADER_SIZE: usize = 44;
    const MIN_ELEM_SIZE: usize = 292;
    const TYPE_TEMP: u32 = 1;
    const TYPE_POWER: u32 = 5;
    const TYPE_CLOCK: u32 = 6;

    let mut out = ExtSensorSample::default();
    if buf.len() < HEADER_SIZE {
        return out;
    }
    let u32_at = |off: usize| -> u32 {
        u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    let sig = u32_at(0);
    let read_off = u32_at(32) as usize;
    let read_sz = u32_at(36) as usize;
    let read_cnt = (u32_at(40) as usize).min(4096);
    let end = read_off.saturating_add(read_sz.saturating_mul(read_cnt));
    if sig != HWINFO_SIG || read_sz < MIN_ELEM_SIZE || end > buf.len() {
        return out;
    }
    let mut cpu_prio = 0u8;
    let mut gpu_t_prio = 0u8;
    let mut gpu_c_prio = 0u8;
    let mut gpu_p_prio = 0u8;
    for i in 0..read_cnt {
        let base = read_off + i * read_sz;
        let rtype = u32_at(base);
        if !matches!(rtype, TYPE_TEMP | TYPE_POWER | TYPE_CLOCK) {
            continue;
        }
        let val = f64::from_le_bytes([
            buf[base + 284], buf[base + 285], buf[base + 286], buf[base + 287],
            buf[base + 288], buf[base + 289], buf[base + 290], buf[base + 291],
        ]);
        if !val.is_finite() {
            continue;
        }
        let raw_lbl = &buf[base + 12..base + 140];
        let nul = raw_lbl.iter().position(|&b| b == 0).unwrap_or(raw_lbl.len());
        let lbl = String::from_utf8_lossy(&raw_lbl[..nul]).to_ascii_lowercase();
        match rtype {
            TYPE_TEMP if (15.0..=125.0).contains(&val) => {
                let cp = if lbl.contains("tctl/tdie") || lbl == "cpu package" {
                    4
                } else if lbl.contains("cpu package") || lbl.contains("cpu die (average)") {
                    3
                } else if lbl.contains("core max") || lbl.contains("ccd1 (tdie)") {
                    2
                } else if lbl == "cpu" {
                    1
                } else {
                    0
                };
                if cp > cpu_prio {
                    cpu_prio = cp;
                    out.cpu_temp_c = Some(val.round() as u32);
                }
                let gp = if lbl == "gpu temperature" {
                    3
                } else if lbl.contains("gpu temperature") && !lbl.contains("hot spot") && !lbl.contains("memory") {
                    2
                } else if lbl.contains("gpu edge") {
                    1
                } else {
                    0
                };
                if gp > gpu_t_prio {
                    gpu_t_prio = gp;
                    out.gpu_temp_c = Some(val.round() as u32);
                }
            }
            TYPE_CLOCK if (100.0..=5000.0).contains(&val) => {
                let gc = if lbl == "gpu clock" {
                    2
                } else if lbl.contains("gpu core clock") || lbl.contains("gpu clock") && !lbl.contains("mem") && !lbl.contains("effective") {
                    1
                } else {
                    0
                };
                if gc > gpu_c_prio {
                    gpu_c_prio = gc;
                    out.gpu_clock_mhz = Some(val.round() as u32);
                }
            }
            TYPE_POWER if (1.0..=1000.0).contains(&val) => {
                let gp = if lbl == "gpu power" || lbl == "gpu total board power" || lbl == "gpu ppt" {
                    2
                } else if lbl.contains("gpu core power") || lbl.contains("gpu chip power") {
                    1
                } else {
                    0
                };
                if gp > gpu_p_prio {
                    gpu_p_prio = gp;
                    out.gpu_power_w = Some(val as f32);
                }
            }
            _ => {}
        }
    }
    out
}

/// Parses MSI Afterburner `MAHMSharedMemory` (`MAHM_SHARED_MEMORY_HEADER` v2+).
/// Zero driver / zero admin; ignores dead (`0xDEAD`) or stale (>30 s) mappings.
fn parse_afterburner_shared_mem(buf: &[u8], now_secs: Option<u64>) -> ExtSensorSample {
    const MAHM_SIG: u32 = 0x4D41_484D; // 'MAHM'
    const MIN_HEADER: usize = 32;
    const MIN_ENTRY: usize = 1324; // 5 * 260 char arrays + 3*f32 + 3*u32
    const SRC_GPU_TEMP: u32 = 0x0000_0000;
    const SRC_GPU_CORE_CLK: u32 = 0x0000_0020;
    const SRC_GPU_MEM_CLK: u32 = 0x0000_0022;
    const SRC_GPU_POWER_W: u32 = 0x0000_0061;
    const SRC_CPU_TEMP: u32 = 0x0000_0080;

    let mut out = ExtSensorSample::default();
    if buf.len() < MIN_HEADER {
        return out;
    }
    let u32_at = |off: usize| -> u32 {
        u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    let f32_at = |off: usize| -> f32 {
        f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    let sig = u32_at(0);
    let ver = u32_at(4);
    let hdr_sz = u32_at(8) as usize;
    let num_entries = (u32_at(12) as usize).min(1024);
    let entry_sz = u32_at(16) as usize;
    let ts = u32_at(20) as u64;
    if sig != MAHM_SIG || ver < 0x0002_0000 || hdr_sz < MIN_HEADER || entry_sz < MIN_ENTRY {
        return out;
    }
    if let Some(now) = now_secs
        && ts > 0
        && now.abs_diff(ts) > 30
    {
        return out;
    }
    let end = hdr_sz.saturating_add(entry_sz.saturating_mul(num_entries));
    if end > buf.len() {
        return out;
    }

    let cstr = |slice: &[u8]| -> String {
        let nul = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        String::from_utf8_lossy(&slice[..nul]).trim().to_ascii_lowercase()
    };

    let mut cpu_agg: Option<u32> = None;
    let mut cpu_core_max: Option<u32> = None;
    for i in 0..num_entries {
        let base = hdr_sz + i * entry_sz;
        let val = f32_at(base + 1300);
        if !val.is_finite() || val == f32::MAX {
            continue;
        }
        let gpu_idx = u32_at(base + 1316);
        let src_id = u32_at(base + 1320);
        let name = cstr(&buf[base..base + 260]);
        let units = cstr(&buf[base + 260..base + 520]);

        match src_id {
            SRC_CPU_TEMP if (15.0..=125.0).contains(&val) => {
                let c = val.round() as u32;
                if gpu_idx == u32::MAX || name == "cpu temperature" {
                    cpu_agg = Some(c);
                } else {
                    cpu_core_max = Some(cpu_core_max.map_or(c, |m| m.max(c)));
                }
            }
            SRC_GPU_TEMP if gpu_idx == 0 && (15.0..=125.0).contains(&val) && out.gpu_temp_c.is_none() => {
                out.gpu_temp_c = Some(val.round() as u32);
            }
            SRC_GPU_CORE_CLK if gpu_idx == 0 && (100.0..=5000.0).contains(&val) && out.gpu_clock_mhz.is_none() => {
                out.gpu_clock_mhz = Some(val.round() as u32);
            }
            SRC_GPU_MEM_CLK if gpu_idx == 0 && (100.0..=30000.0).contains(&val) && out.gpu_mem_mhz.is_none() => {
                out.gpu_mem_mhz = Some(val.round() as u32);
            }
            SRC_GPU_POWER_W if gpu_idx == 0 && units == "w" && (1.0..=1000.0).contains(&val) && out.gpu_power_w.is_none() => {
                out.gpu_power_w = Some(val);
            }
            _ => {}
        }
    }
    out.cpu_temp_c = cpu_agg.or(cpu_core_max);
    out
}

/// Parses Core Temp `CoreTempMappingObject` (`CORE_TEMP_SHARED_DATA`).
/// Handles Celsius, Fahrenheit (`ucFahrenheit`), and Delta-to-TjMax (`ucDeltaToTjMax`).
fn parse_coretemp_shared_mem(buf: &[u8]) -> ExtSensorSample {
    const MIN_SIZE: usize = 2686;
    const OFF_TJMAX: usize = 1024;
    const OFF_CORE_CNT: usize = 1536;
    const OFF_CPU_CNT: usize = 1540;
    const OFF_FTEMP: usize = 1544;
    const OFF_FAHRENHEIT: usize = 2684;
    const OFF_DELTA: usize = 2685;

    let mut out = ExtSensorSample::default();
    if buf.len() < MIN_SIZE {
        return out;
    }
    let u32_at = |off: usize| -> u32 {
        u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    let f32_at = |off: usize| -> f32 {
        f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    let core_cnt = u32_at(OFF_CORE_CNT) as usize;
    let cpu_cnt = (u32_at(OFF_CPU_CNT) as usize).max(1);
    let total = core_cnt.saturating_mul(cpu_cnt).min(256);
    if total == 0 {
        return out;
    }
    let is_f = buf[OFF_FAHRENHEIT] != 0;
    let is_delta = buf[OFF_DELTA] != 0;
    let mut hottest: Option<f32> = None;
    for i in 0..total {
        let raw = f32_at(OFF_FTEMP + i * 4);
        if !raw.is_finite() || raw == 0.0 {
            continue;
        }
        let mut temp = if is_delta {
            let cpu_idx = (i / core_cnt.max(1)).min(127);
            let tj = u32_at(OFF_TJMAX + cpu_idx * 4) as f32;
            if !(50.0..=130.0).contains(&tj) {
                continue;
            }
            tj - raw
        } else {
            raw
        };
        if is_f {
            temp = (temp - 32.0) * (5.0 / 9.0);
        }
        if (15.0..=125.0).contains(&temp) {
            hottest = Some(hottest.map_or(temp, |m| m.max(temp)));
        }
    }
    out.cpu_temp_c = hottest.map(|t| t.round() as u32);
    out
}

fn read_external_sensors() -> ExtSensorSample {
    let mut out = read_shared_mem_with("Global\\HWiNFO_SENS_SM2", parse_hwinfo_shared_mem);
    if !out.has_all() {
        let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
        let ab = read_shared_mem_with("MAHMSharedMemory", |b| parse_afterburner_shared_mem(b, now_secs));
        out.merge_missing(ab);
    }
    if out.cpu_temp_c.is_none() {
        let ct = read_shared_mem_with("CoreTempMappingObject", parse_coretemp_shared_mem);
        out.merge_missing(ct);
    }
    if out.cpu_temp_c.is_none() {
        let ct = read_shared_mem_with("Global\\CoreTempMappingObject", parse_coretemp_shared_mem);
        out.merge_missing(ct);
    }
    out
}

static NVML: OnceLock<Option<Nvml>> = OnceLock::new();
static LAST_GPU: Mutex<Option<(Instant, Option<GpuSensors>)>> = Mutex::new(None);
static LAST_EXT: Mutex<Option<(Instant, ExtSensorSample)>> = Mutex::new(None);

fn ext_sensors_cached() -> ExtSensorSample {
    let mut last = LAST_EXT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, sample)) = *last
        && at.elapsed() < Duration::from_millis(950)
    {
        return sample;
    }
    let sample = read_external_sensors();
    *last = Some((Instant::now(), sample));
    sample
}

/// The card's sensors, read at most about once a second. Uses NVML on NVIDIA
/// GPUs, falling back to optional HWiNFO64 / MSI Afterburner shared memory on
/// AMD/Intel GPUs.
pub(crate) fn gpu() -> Option<GpuSensors> {
    let mut last = LAST_GPU.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, sensors)) = *last
        && at.elapsed() < Duration::from_millis(950)
    {
        return sensors;
    }
    let sensors = match NVML.get_or_init(load_nvml).as_ref() {
        Some(nvml) => Some(read_nvml(nvml)),
        None => {
            let ext = ext_sensors_cached();
            if ext.gpu_temp_c.is_some()
                || ext.gpu_clock_mhz.is_some()
                || ext.gpu_mem_mhz.is_some()
                || ext.gpu_power_w.is_some()
            {
                Some(GpuSensors {
                    temp_c: ext.gpu_temp_c,
                    core_mhz: ext.gpu_clock_mhz,
                    memory_mhz: ext.gpu_mem_mhz,
                    power_w: ext.gpu_power_w,
                    ..GpuSensors::default()
                })
            } else {
                None
            }
        }
    };
    *last = Some((Instant::now(), sensors));
    sensors
}

/// Live CPU clock, optional HWiNFO64 temperature, and Windows power state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CpuLiveSensors {
    /// Nominal base frequency from `CallNtPowerInformation` (`MaxMhz`).
    pub base_mhz: Option<u32>,
    /// Live effective / boost frequency (`MaxMhz * % Processor Performance`, or `CurrentMhz`).
    pub effective_mhz: Option<u32>,
    /// Optional CPU package temperature from HWiNFO64 shared memory (no Ring-0 driver).
    pub temp_c: Option<u32>,
    /// True when running on battery power (`ACLineStatus == 0`).
    pub on_battery: bool,
    /// True when Windows Energy Saver or Power Saver scheme is active.
    pub power_saver: bool,
}

impl CpuLiveSensors {
    /// True when the CPU is under real load and its effective clock dropped
    /// below 88% of base frequency (classic thermal or power throttling signature
    /// — detects e.g. a 100 C Ryzen dropping from 3.7 GHz base to 2.1 GHz even
    /// without a Ring-0 temperature driver!).
    pub(crate) fn is_clock_throttling(&self, own_cpu_pct: Option<f32>, pc_cpu_pct: Option<f32>) -> bool {
        let under_load = own_cpu_pct.is_some_and(|v| v >= 45.0) || pc_cpu_pct.is_some_and(|v| v >= 50.0);
        if !under_load {
            return false;
        }
        match (self.effective_mhz, self.base_mhz) {
            (Some(eff), Some(base)) if base >= 1200 && eff > 0 => (eff as u64) * 100 < (base as u64) * 88,
            _ => false,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorPowerInfo {
    number: u32,
    max_mhz: u32,
    current_mhz: u32,
    mhz_limit: u32,
    max_idle_state: u32,
    current_idle_state: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// Windows built-in Power Saver scheme GUID: `a1841308-3541-4fab-bc81-f71556f20b4a`.
const GUID_POWER_SAVER: Guid = Guid {
    data1: 0xa184_1308,
    data2: 0x3541,
    data3: 0x4fab,
    data4: [0xbc, 0x81, 0xf7, 0x15, 0x56, 0xf2, 0x0b, 0x4a],
};

struct PowrProf {
    call_nt: unsafe extern "system" fn(u32, *const c_void, u32, *mut c_void, u32) -> i32,
    get_active_scheme: Option<unsafe extern "system" fn(*const c_void, *mut *mut Guid) -> u32>,
}

unsafe impl Send for PowrProf {}
unsafe impl Sync for PowrProf {}

fn load_powrprof() -> Option<PowrProf> {
    let m = load_sys_dll("powrprof.dll");
    if m.is_null() {
        return None;
    }
    let call_nt = unsafe { GetProcAddress(m, b"CallNtPowerInformation\0".as_ptr()) }?;
    let get_active_scheme = unsafe { GetProcAddress(m, b"PowerGetActiveScheme\0".as_ptr()) }
        .map(|f| unsafe { std::mem::transmute::<_, unsafe extern "system" fn(*const c_void, *mut *mut Guid) -> u32>(f) });
    Some(PowrProf {
        call_nt: unsafe { std::mem::transmute(call_nt) },
        get_active_scheme,
    })
}

fn read_cpu_power_info() -> (Option<u32>, Option<u32>, bool) {
    static POWR: OnceLock<Option<PowrProf>> = OnceLock::new();
    let Some(p) = POWR.get_or_init(load_powrprof).as_ref() else {
        return (None, None, false);
    };
    let n = std::thread::available_parallelism().map_or(1, |v| v.get()).min(256);
    let mut rows = vec![ProcessorPowerInfo::default(); n];
    let bytes = (rows.len() * std::mem::size_of::<ProcessorPowerInfo>()) as u32;
    // InformationLevel 11 = ProcessorInformation.
    let ok = unsafe { (p.call_nt)(11, std::ptr::null(), 0, rows.as_mut_ptr().cast(), bytes) } == 0;
    let (base_mhz, cur_mhz) = if ok {
        let base = rows.iter().map(|r| r.max_mhz).max().filter(|&v| v > 0);
        let cur = rows.iter().map(|r| r.current_mhz).max().filter(|&v| v > 0);
        (base, cur)
    } else {
        (None, None)
    };
    let mut power_saver = false;
    if let Some(get_scheme) = p.get_active_scheme {
        let mut ptr: *mut Guid = std::ptr::null_mut();
        if unsafe { get_scheme(std::ptr::null(), &mut ptr) } == 0 && !ptr.is_null() {
            power_saver = unsafe { *ptr == GUID_POWER_SAVER };
            unsafe { LocalFree(ptr.cast()) };
        }
    }
    (base_mhz, cur_mhz, power_saver)
}

fn read_battery_flags() -> (bool, bool) {
    type GetPowerFn = unsafe extern "system" fn(*mut SystemPowerStatus) -> i32;
    static FN: OnceLock<Option<GetPowerFn>> = OnceLock::new();
    let Some(&f) = FN
        .get_or_init(|| {
            let m = load_sys_dll("kernel32.dll");
            if m.is_null() {
                return None;
            }
            unsafe { GetProcAddress(m, b"GetSystemPowerStatus\0".as_ptr()) }
                .map(|p| unsafe { std::mem::transmute::<_, GetPowerFn>(p) })
        })
        .as_ref()
    else {
        return (false, false);
    };
    let mut st = SystemPowerStatus::default();
    if unsafe { f(&mut st) } == 0 {
        return (false, false);
    }
    let on_battery = st.ac_line_status == 0;
    let energy_saver = (st.system_status_flag & 1) != 0;
    (on_battery, energy_saver)
}

#[repr(C)]
struct PdhFmtCounterValue {
    c_status: u32,
    _pad: u32,
    double_value: f64,
}

struct PdhCpuPerf {
    query: *mut c_void,
    counter: *mut c_void,
    collect: unsafe extern "system" fn(*mut c_void) -> u32,
    get_fmt: unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut PdhFmtCounterValue) -> u32,
}

unsafe impl Send for PdhCpuPerf {}

fn init_pdh_cpu_perf() -> Option<PdhCpuPerf> {
    let m = load_sys_dll("pdh.dll");
    if m.is_null() {
        return None;
    }
    macro_rules! sym {
        ($name:literal, $ty:ty) => {
            unsafe { GetProcAddress(m, concat!($name, "\0").as_ptr()) }.map(|p| unsafe { std::mem::transmute::<_, $ty>(p) })?
        };
    }
    let open = sym!("PdhOpenQueryW", unsafe extern "system" fn(*const u16, usize, *mut *mut c_void) -> u32);
    let add_en = sym!(
        "PdhAddEnglishCounterW",
        unsafe extern "system" fn(*mut c_void, *const u16, usize, *mut *mut c_void) -> u32
    );
    let collect = sym!("PdhCollectQueryData", unsafe extern "system" fn(*mut c_void) -> u32);
    let get_fmt = sym!(
        "PdhGetFormattedCounterValue",
        unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut PdhFmtCounterValue) -> u32
    );
    let close = sym!("PdhCloseQuery", unsafe extern "system" fn(*mut c_void) -> u32);

    let mut query: *mut c_void = std::ptr::null_mut();
    if unsafe { open(std::ptr::null(), 0, &mut query) } != 0 || query.is_null() {
        return None;
    }
    let mut path: Vec<u16> = "\\Processor Information(_Total)\\% Processor Performance".encode_utf16().collect();
    path.push(0);
    let mut counter: *mut c_void = std::ptr::null_mut();
    if unsafe { add_en(query, path.as_ptr(), 0, &mut counter) } != 0 || counter.is_null() {
        unsafe { close(query) };
        return None;
    }
    // Prime the counter with its first sample so the next poll yields a valid delta.
    let _ = unsafe { collect(query) };
    Some(PdhCpuPerf { query, counter, collect, get_fmt })
}

fn sample_pdh_cpu_perf_pct() -> Option<f64> {
    const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
    static PDH: OnceLock<Mutex<Option<PdhCpuPerf>>> = OnceLock::new();
    let mut guard = PDH.get_or_init(|| Mutex::new(init_pdh_cpu_perf())).lock().unwrap_or_else(|e| e.into_inner());
    let pdh = guard.as_mut()?;
    if unsafe { (pdh.collect)(pdh.query) } != 0 {
        return None;
    }
    let mut val = PdhFmtCounterValue { c_status: 0, _pad: 0, double_value: 0.0 };
    if unsafe { (pdh.get_fmt)(pdh.counter, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut val) } != 0 {
        return None;
    }
    if val.c_status == 0 && val.double_value.is_finite() && (5.0..=300.0).contains(&val.double_value) {
        Some(val.double_value)
    } else {
        None
    }
}

static LAST_CPU: Mutex<Option<(Instant, CpuLiveSensors)>> = Mutex::new(None);

/// Live CPU effective clock, base clock, optional HWiNFO64 temperature, and
/// battery/power-saver state, cached for ~950 ms.
pub(crate) fn cpu_live() -> CpuLiveSensors {
    let mut last = LAST_CPU.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, s)) = *last
        && at.elapsed() < Duration::from_millis(950)
    {
        return s;
    }
    let (base_mhz, cur_mhz, scheme_saver) = read_cpu_power_info();
    let (on_battery, energy_saver) = read_battery_flags();
    let eff_mhz = match (base_mhz, sample_pdh_cpu_perf_pct()) {
        (Some(base), Some(pct)) => Some(((base as f64) * (pct / 100.0)).round() as u32),
        _ => cur_mhz,
    };
    let ext = ext_sensors_cached();
    let s = CpuLiveSensors {
        base_mhz,
        effective_mhz: eff_mhz,
        temp_c: ext.cpu_temp_c,
        on_battery,
        power_saver: scheme_saver || energy_saver,
    };
    *last = Some((Instant::now(), s));
    s
}

/// The processor's name (its brand string) and its cores and threads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CpuIdentity {
    pub name: String,
    pub cores: u32,
    pub threads: u32,
}

fn brand() -> Option<String> {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        // SAFETY: CPUID is always there on x86-64; leaf 0x80000000 says how
        // far the extended leaves go.
        #[allow(unused_unsafe)]
        let top = unsafe { __cpuid(0x8000_0000) }.eax;
        if top < 0x8000_0004 {
            return None;
        }
        let mut bytes = Vec::with_capacity(48);
        for leaf in 0x8000_0002u32..=0x8000_0004 {
            // SAFETY: as above, a leaf the check proved there.
            #[allow(unused_unsafe)]
            let r = unsafe { __cpuid(leaf) };
            for word in [r.eax, r.ebx, r.ecx, r.edx] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        return (!text.is_empty()).then(|| text.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    #[allow(unreachable_code)]
    None
}

fn physical_cores() -> Option<u32> {
    use windows_sys::Win32::System::SystemInformation::{GetLogicalProcessorInformation, SYSTEM_LOGICAL_PROCESSOR_INFORMATION};
    const RELATION_PROCESSOR_CORE: i32 = 0;
    let mut bytes = 0u32;
    // SAFETY: a size query with no buffer.
    unsafe { GetLogicalProcessorInformation(std::ptr::null_mut(), &mut bytes) };
    let count = bytes as usize / std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
    if count == 0 {
        return None;
    }
    // SAFETY: plain data the call fills in.
    let mut rows: Vec<SYSTEM_LOGICAL_PROCESSOR_INFORMATION> = (0..count).map(|_| unsafe { std::mem::zeroed() }).collect();
    // SAFETY: a buffer of the size the first call asked for.
    let ok = unsafe { GetLogicalProcessorInformation(rows.as_mut_ptr(), &mut bytes) } != 0;
    ok.then(|| rows.iter().filter(|r| r.Relationship == RELATION_PROCESSOR_CORE).count() as u32)
        .filter(|n| *n > 0)
}

pub(crate) fn cpu() -> Option<&'static CpuIdentity> {
    static CPU: OnceLock<Option<CpuIdentity>> = OnceLock::new();
    CPU.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(0, |n| n.get() as u32);
        Some(CpuIdentity {
            name: brand()?,
            cores: physical_cores().unwrap_or(threads),
            threads,
        })
    })
    .as_ref()
}

/// The PC's memory, bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SystemMemory {
    pub total: u64,
    pub available: u64,
    /// The commit charge and its limit (RAM plus the pagefile).
    pub commit_used: u64,
    pub commit_limit: u64,
}

pub(crate) fn system_memory() -> Option<SystemMemory> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain data the call fills in.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: a sized structure.
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) } != 0;
    ok.then(|| SystemMemory {
        total: m.ullTotalPhys,
        available: m.ullAvailPhys,
        commit_used: m.ullTotalPageFile.saturating_sub(m.ullAvailPageFile),
        commit_limit: m.ullTotalPageFile,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_text_reads_the_way_the_vendor_prints_it() {
        let umd = (32u64 << 48) | (15 << 16) | 7640;
        assert_eq!(driver_text(umd, true), "576.40");
        assert_eq!(driver_text(umd, false), "32.0.15.7640");
    }

    #[test]
    fn throttle_text_names_the_main_reason() {
        let with = |throttle| GpuSensors { throttle, ..GpuSensors::default() };
        assert_eq!(with(0).throttle_text(), None);
        assert_eq!(with(0x4).throttle_text(), Some("Power limit"));
        assert_eq!(with(0x80).throttle_text(), Some("Power brake"));
        assert_eq!(with(0x4 | 0x40).throttle_text(), Some("Temperature"));
        assert_eq!(with(0x1).throttle_text(), None);
        assert!(with(0x40).is_thermal_throttling());
        assert!(with(0x4).is_power_throttling());

        // Transient NVML_SW_POWER bit well below TDP (e.g. 195 / 300 W) must NOT false-alarm.
        let low_draw = GpuSensors {
            throttle: NVML_SW_POWER,
            power_w: Some(195.0),
            limit_w: Some(300.0),
            ..GpuSensors::default()
        };
        assert!(!low_draw.is_power_throttling());
        assert_eq!(low_draw.throttle_text(), None);

        // Real power cap at >= 90% TDP or hardware power brake MUST still report.
        let real_cap = GpuSensors { power_w: Some(285.0), ..low_draw };
        assert!(real_cap.is_power_throttling());
        assert_eq!(real_cap.throttle_text(), Some("Power limit"));

        let hw_brake = GpuSensors { throttle: NVML_HW_POWER_BRAKE, ..low_draw };
        assert!(hw_brake.is_power_throttling());
        assert_eq!(hw_brake.throttle_text(), Some("Power brake"));
    }

    #[test]
    fn pcie_degradation_ignores_idle_gen_downclock_but_catches_narrow_lanes() {
        let idle_gen2 = GpuSensors {
            pcie_gen: Some(2),
            pcie_max_gen: Some(4),
            pcie_width: Some(16),
            pcie_max_width: Some(16),
            ..Default::default()
        };
        assert!(!idle_gen2.pcie_degraded(Some(10.0)));
        assert!(idle_gen2.pcie_degraded(Some(80.0)));

        let x4_slot = GpuSensors {
            pcie_gen: Some(4),
            pcie_max_gen: Some(4),
            pcie_width: Some(4),
            pcie_max_width: Some(16),
            ..Default::default()
        };
        assert!(x4_slot.pcie_degraded(Some(5.0)));
        assert_eq!(x4_slot.pcie_text(Some(5.0)).as_deref(), Some("Gen4 x4 (max x16)"));
    }

    #[test]
    fn cpu_clock_throttling_catches_sustained_drop_under_load() {
        let ok = CpuLiveSensors { base_mhz: Some(3700), effective_mhz: Some(4400), ..Default::default() };
        assert!(!ok.is_clock_throttling(Some(70.0), Some(80.0)));

        let throttled = CpuLiveSensors { base_mhz: Some(3700), effective_mhz: Some(2100), ..Default::default() };
        assert!(!throttled.is_clock_throttling(Some(10.0), Some(15.0)));
        assert!(throttled.is_clock_throttling(Some(55.0), Some(65.0)));
    }

    #[test]
    fn this_pc_reports_memory_processor_and_live_clock() {
        let m = system_memory().expect("memory status");
        assert!(m.total > 0 && m.available <= m.total);
        if cfg!(target_arch = "x86_64") {
            let cpu = cpu().expect("brand string");
            assert!(!cpu.name.is_empty() && cpu.threads >= cpu.cores && cpu.cores > 0);
            let live = cpu_live();
            assert!(live.base_mhz.is_some_and(|f| f >= 1000));
            assert!(live.effective_mhz.is_some_and(|f| f >= 500));
        }
    }

    #[test]
    fn afterburner_parser_reads_cpu_and_gpu_sensors_and_rejects_stale_or_dead() {
        let mut buf = vec![0u8; 32 + 5 * 1324];
        let write_u32 = |b: &mut [u8], off: usize, v: u32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        let write_f32 = |b: &mut [u8], off: usize, v: f32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        let write_entry = |b: &mut [u8], idx: usize, name: &str, units: &str, val: f32, gpu: u32, src_id: u32| {
            let base = 32 + idx * 1324;
            b[base..base + name.len()].copy_from_slice(name.as_bytes());
            b[base + 260..base + 260 + units.len()].copy_from_slice(units.as_bytes());
            write_f32(b, base + 1300, val);
            write_u32(b, base + 1316, gpu);
            write_u32(b, base + 1320, src_id);
        };
        write_u32(&mut buf, 0, 0x4D41_484D); // 'MAHM'
        write_u32(&mut buf, 4, 0x0002_0000);
        write_u32(&mut buf, 8, 32);
        write_u32(&mut buf, 12, 5);
        write_u32(&mut buf, 16, 1324);
        write_u32(&mut buf, 20, 1_700_000_000);
        write_entry(&mut buf, 0, "GPU temperature", "C", 64.6, 0, 0x0000_0000);
        write_entry(&mut buf, 1, "Core clock", "MHz", 2685.0, 0, 0x0000_0020);
        write_entry(&mut buf, 2, "Memory clock", "MHz", 14001.0, 0, 0x0000_0022);
        write_entry(&mut buf, 3, "Power", "W", 198.5, 0, 0x0000_0061);
        write_entry(&mut buf, 4, "CPU temperature", "C", 68.4, u32::MAX, 0x0000_0080);

        let ok = parse_afterburner_shared_mem(&buf, Some(1_700_000_005));
        assert_eq!(ok.cpu_temp_c, Some(68));
        assert_eq!(ok.gpu_temp_c, Some(65));
        assert_eq!(ok.gpu_clock_mhz, Some(2685));
        assert_eq!(ok.gpu_mem_mhz, Some(14001));
        assert_eq!(ok.gpu_power_w, Some(198.5));

        // Stale (>30 s old) mapping is ignored cleanly.
        assert_eq!(parse_afterburner_shared_mem(&buf, Some(1_700_000_090)), ExtSensorSample::default());

        // Dead signature (0xDEAD) written by Afterburner on shutdown is ignored.
        write_u32(&mut buf, 0, 0x0000_DEAD);
        assert_eq!(parse_afterburner_shared_mem(&buf, Some(1_700_000_005)), ExtSensorSample::default());
    }

    #[test]
    fn coretemp_parser_handles_celsius_fahrenheit_and_delta_tjmax() {
        let make = |temps: &[f32], tjmax: u32, fahrenheit: u8, delta: u8| {
            let mut buf = vec![0u8; 2688];
            buf[1024..1028].copy_from_slice(&tjmax.to_le_bytes());
            buf[1536..1540].copy_from_slice(&(temps.len() as u32).to_le_bytes());
            buf[1540..1544].copy_from_slice(&1u32.to_le_bytes());
            for (i, &t) in temps.iter().enumerate() {
                buf[1544 + i * 4..1548 + i * 4].copy_from_slice(&t.to_le_bytes());
            }
            buf[2684] = fahrenheit;
            buf[2685] = delta;
            buf
        };
        assert_eq!(parse_coretemp_shared_mem(&make(&[58.0, 64.7, 61.2], 95, 0, 0)).cpu_temp_c, Some(65));
        // 158 F == 70 C
        assert_eq!(parse_coretemp_shared_mem(&make(&[140.0, 158.0], 95, 1, 0)).cpu_temp_c, Some(70));
        // Delta 28 below TjMax 95 == 67 C
        assert_eq!(parse_coretemp_shared_mem(&make(&[35.0, 28.0], 95, 0, 1)).cpu_temp_c, Some(67));
    }
}
