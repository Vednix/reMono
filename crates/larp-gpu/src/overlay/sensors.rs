//! What the F9 "Advanced" panel shows beyond the frame's own figures: the
//! card's temperature, clocks and power (from NVIDIA's management library
//! `nvml.dll`, which the driver installs; NVIDIA cards only, no driver of
//! ours, no administrator), the processor's name and the PC's memory.

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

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
}

impl GpuSensors {
    /// The throttle bits as the short text of the main reasons, `None` when
    /// the clocks are free.
    pub(crate) fn throttle_text(&self) -> Option<&'static str> {
        const SW_POWER: u64 = 0x4;
        const HW_SLOWDOWN: u64 = 0x8;
        const SW_THERMAL: u64 = 0x20;
        const HW_THERMAL: u64 = 0x40;
        const HW_POWER_BRAKE: u64 = 0x80;
        if self.throttle & (HW_THERMAL | SW_THERMAL) != 0 {
            Some("Temperature")
        } else if self.throttle & (SW_POWER | HW_POWER_BRAKE) != 0 {
            Some("Power limit")
        } else if self.throttle & HW_SLOWDOWN != 0 {
            Some("Hardware slowdown")
        } else {
            None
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
}

// SAFETY: the device handle is an opaque value the library owns and keeps
// valid for the process; its queries may be made from any thread.
unsafe impl Send for Nvml {}
// SAFETY: as above.
unsafe impl Sync for Nvml {}

fn load() -> Option<Nvml> {
    let wide: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
    // SAFETY: a null-terminated path; the system's own folder, not the title's.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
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
                // SAFETY: the export has the signature NVML's header gives it,
                // which the place this goes to declares.
                Some(export) => unsafe { std::mem::transmute(export) },
                None => return None,
            }
        };
    }
    let init: unsafe extern "C" fn() -> Status = required!("nvmlInit_v2");
    let count: unsafe extern "C" fn(*mut u32) -> Status = required!("nvmlDeviceGetCount_v2");
    let by_index: unsafe extern "C" fn(u32, *mut Device) -> Status = required!("nvmlDeviceGetHandleByIndex_v2");
    // SAFETY: NVML's documented entry point, called as its header says.
    if unsafe { init() } != 0 {
        return None;
    }
    // An index alone cannot identify the adapter on multi-card systems.
    let mut devices = 0;
    // SAFETY: initialized NVML and a valid output pointer.
    if unsafe { count(&mut devices) } != 0 || devices != 1 { return None; }
    let mut device: Device = std::ptr::null_mut();
    // SAFETY: a place for one handle, as the header says.
    if unsafe { by_index(0, &mut device) } != 0 || device.is_null() {
        return None;
    }
    Some(Nvml {
        device,
        temperature: required!("nvmlDeviceGetTemperature"),
        clock: required!("nvmlDeviceGetClockInfo"),
        power: required!("nvmlDeviceGetPowerUsage"),
        limit: required!("nvmlDeviceGetEnforcedPowerLimit"),
        throttle: export!("nvmlDeviceGetCurrentClocksThrottleReasons")
            // SAFETY: `(device, *mut unsigned long long)`, as the header says.
            .map(|f| unsafe { std::mem::transmute::<_, unsafe extern "C" fn(Device, *mut u64) -> Status>(f) }),
    })
}

fn read(nvml: &Nvml) -> GpuSensors {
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
    }
}

static NVML: OnceLock<Option<Nvml>> = OnceLock::new();
static LAST: Mutex<Option<(Instant, Option<GpuSensors>)>> = Mutex::new(None);

/// The card's sensors, read at most about once a second. `None` when the
/// library or a card it knows is missing.
pub(crate) fn gpu() -> Option<GpuSensors> {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, sensors)) = *last
        && at.elapsed() < Duration::from_millis(950)
    {
        return sensors;
    }
    let sensors = NVML.get_or_init(load).as_ref().map(read);
    *last = Some((Instant::now(), sensors));
    sensors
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
        assert_eq!(with(0x4 | 0x40).throttle_text(), Some("Temperature"));
        assert_eq!(with(0x1).throttle_text(), None);
    }

    #[test]
    fn this_pc_reports_memory_and_a_processor() {
        let m = system_memory().expect("memory status");
        assert!(m.total > 0 && m.available <= m.total);
        if cfg!(target_arch = "x86_64") {
            let cpu = cpu().expect("brand string");
            assert!(!cpu.name.is_empty() && cpu.threads >= cpu.cores && cpu.cores > 0);
        }
    }
}
