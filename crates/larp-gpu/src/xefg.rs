//! Intel XeSS frame generation (`LARP_XESS_FG=<2..4>`, the multiplier: 2x to 4x, within what the card offers) from
//! Intel's `libxess_fg.dll` and `libxell.dll` in `LARP_XESS_PATH`. Unlike [`crate::dlssfg`], whose own pacer shows
//! the frames it generates, XeSS FG is a swap chain: Intel's proxy is made in place of ours ([`swap_chain`]) and
//! generates and paces the frames itself at each present. It needs Intel's latency library (XeLL) beside it, whose
//! markers carry each frame's present id.
//!
//! Each frame's inputs are the ones the upscaler's dispatch gives frame generation ([`crate::dlssfg::dispatched`]:
//! our copies of its depth and motion vectors, its jitter and motion-vector scale, the camera), tagged on the list
//! that copies the frame into the back buffer ([`tag`]), with the picture before the title's interface planes as the
//! HUD-less picture: the interface is kept out of the generated frames. Works with any upscaler of the layer's (FSR,
//! XeSS, DLSS), not with the title's own (no dispatch of ours gives the inputs).
//!
//! Ported from MrEikka/jaxe (GPL-3.0, as larp), `crates/jaxe-gpu/src/xefg.rs`. While its swap chain presents,
//! FSR/DLSS frame generation ([`crate::dlssfg`]) and AMD's swap chain ([`crate::fsrfg`]) stay off: one generator.

use std::any::Any;
use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_STATES, D3D12_VIEWPORT, ID3D12CommandQueue, ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::{DXGI_SWAP_CHAIN_DESC1, IDXGIFactory2, IDXGISwapChain3, IDXGISwapChain4};
use windows::core::{GUID, Interface};

type Handle = *mut c_void;
type KeptCopy = Arc<dyn Any + Send + Sync>;
type LogFn = unsafe extern "C" fn(*const c_char, u32, *mut c_void);

const SUCCESS: i32 = 0;
// xefg_swapchain.h, xefg_swapchain_d3d12.h, xell.h (XeSS SDK 3.0).
const INIT_INVERTED_DEPTH: u32 = 1 << 0;
const INIT_HIGH_RES_MV: u32 = 1 << 2;
const INIT_JITTERED_MV: u32 = 1 << 4;
const RES_HUDLESS_COLOR: u32 = 0;
const RES_DEPTH: u32 = 1;
const RES_MOTION_VECTOR: u32 = 2;
const RES_BACK_BUFFER: u32 = 4;
const RV_UNTIL_NEXT_PRESENT: u32 = 0;
const RV_ONLY_NOW: u32 = 1;
const UI_MODE_BACKBUFFER_HUDLESS: u32 = 4;
const LOG_WARNING: u32 = 2;
const XELL_SIMULATION_START: u32 = 0;
const XELL_SIMULATION_END: u32 = 1;
const XELL_RENDERSUBMIT_START: u32 = 2;
const XELL_RENDERSUBMIT_END: u32 = 3;
const XELL_PRESENT_START: u32 = 4;
const XELL_PRESENT_END: u32 = 5;

#[repr(C)]
struct InitParams {
    application_swap_chain: *mut c_void,
    init_flags: u32,
    max_interpolated_frames: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
    temp_buffer_heap: *mut c_void,
    buffer_heap_offset: u64,
    temp_texture_heap: *mut c_void,
    texture_heap_offset: u64,
    pipeline_library: *mut c_void,
    ui_mode: u32,
}

#[repr(C)]
struct ResourceData {
    kind: u32,
    validity: u32,
    base: [u32; 2],
    size: [u32; 2],
    resource: *mut c_void,
    incoming_state: i32,
}

#[repr(C)]
struct FrameConstants {
    view: [f32; 16],
    projection: [f32; 16],
    jitter: [f32; 2],
    motion_scale: [f32; 2],
    reset_history: u32,
    frame_render_time: f32,
}

#[repr(C)]
#[derive(Default)]
struct PresentStatus {
    frames_presented: u32,
    frame_gen_result: i32,
    is_frame_gen_enabled: u32,
}

#[repr(C)]
#[derive(Default)]
struct Properties {
    required_descriptor_count: u32,
    temp_buffer_heap_size: u64,
    temp_texture_heap_size: u64,
    constant_buffer_size: u64,
    max_supported_interpolations: u32,
}

#[repr(C)]
#[derive(Default)]
struct Version {
    major: u16,
    minor: u16,
    patch: u16,
    reserved: u16,
}

#[repr(C)]
struct SleepParams {
    minimum_interval_us: u32,
    bits: u32,
}

const _: () = {
    assert!(size_of::<InitParams>() == 72);
    assert!(size_of::<ResourceData>() == 40);
    assert!(size_of::<FrameConstants>() == 152);
    assert!(size_of::<Properties>() == 40);
};

struct Api {
    create: unsafe extern "C" fn(*mut c_void, *mut Handle) -> i32,
    set_logging: unsafe extern "C" fn(Handle, u32, LogFn, *mut c_void) -> i32,
    set_latency: unsafe extern "C" fn(Handle, Handle) -> i32,
    init_from_desc: unsafe extern "C" fn(Handle, HWND, *const DXGI_SWAP_CHAIN_DESC1, *const c_void, *mut c_void, *mut c_void, *const InitParams) -> i32,
    swap_chain_ptr: unsafe extern "C" fn(Handle, *const GUID, *mut *mut c_void) -> i32,
    properties: unsafe extern "C" fn(Handle, *mut Properties) -> i32,
    set_interpolated: unsafe extern "C" fn(Handle, u32) -> i32,
    set_enabled: unsafe extern "C" fn(Handle, u32) -> i32,
    tag_resource: unsafe extern "C" fn(Handle, *mut c_void, u32, *const ResourceData) -> i32,
    tag_constants: unsafe extern "C" fn(Handle, u32, *const FrameConstants) -> i32,
    set_present_id: unsafe extern "C" fn(Handle, u32) -> i32,
    last_status: unsafe extern "C" fn(Handle, *mut PresentStatus) -> i32,
    destroy: unsafe extern "C" fn(Handle) -> i32,
    xell_create: unsafe extern "C" fn(*mut c_void, *mut Handle) -> i32,
    xell_destroy: unsafe extern "C" fn(Handle) -> i32,
    xell_sleep_mode: unsafe extern "C" fn(Handle, *const SleepParams) -> i32,
    xell_sleep: unsafe extern "C" fn(Handle, u32) -> i32,
    xell_marker: unsafe extern "C" fn(Handle, u32, u32) -> i32,
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();
static VERSION: OnceLock<String> = OnceLock::new();

/// Environment override (`LARP_XESS_FG=2..4`), fixed for the run.
fn variable() -> u32 {
    static ASKED: OnceLock<u32> = OnceLock::new();
    *ASKED.get_or_init(|| {
        std::env::var("LARP_XESS_FG")
            .ok()
            .and_then(|v| v.trim().trim_end_matches(['x', 'X']).parse().ok())
            .filter(|n| (2..=4).contains(n))
            .unwrap_or(0)
    })
}

/// `LARP_XESS_FG` forces Intel XeSS FG for the whole run regardless of F10.
pub(crate) fn forced() -> bool {
    variable() > 0
}

/// Settings currently select Intel XeSS FG with a multiplier >= 2x.
pub(crate) fn from_settings() -> bool {
    !forced() && crate::dlssfg::xess_asked() && crate::dlssfg::asked_xess_multiplier() >= 2
}

/// The active requested multiplier (`2..=4`), or `0` when off.
fn asked() -> u32 {
    let env = variable();
    if env > 0 { env } else { crate::dlssfg::asked_xess_multiplier() }
}

/// Set if creating Intel's proxy swap chain failed; reset when the user leaves XeSS.
static REFUSED: AtomicBool = AtomicBool::new(false);

/// XeSS frame generation is asked for and not known to fail on this GPU.
pub(crate) fn on() -> bool {
    (forced() || from_settings()) && !REFUSED.load(Relaxed)
}

/// Asked for via settings, but swap chain creation failed.
pub(crate) fn refused() -> bool {
    from_settings() && REFUSED.load(Relaxed)
}

/// Whether the active swap chain differs from the current XeSS FG selection
/// (so `Host::present` recreates the swap chain live without restarting).
pub(crate) fn changed() -> bool {
    let want = forced() || from_settings();
    if !want {
        REFUSED.store(false, Relaxed);
    }
    let want = want && !REFUSED.load(Relaxed);
    if want != presents() {
        return true;
    }
    if want && let Some(r) = held().as_ref() {
        let want_interp = asked().saturating_sub(1).min(r.max_interpolated);
        if want_interp != r.interpolated {
            return true;
        }
    }
    false
}

/// Current shown frames per title frame while XeSS FG is generating (0 = not generating).
pub(crate) fn shown_each() -> u32 {
    SHOWN_EACH.load(Relaxed)
}

/// Intel's swap chain presents in this run (made at the swap chain's creation). Read without [`RUNNING`]'s lock: the
/// presenting thread holds it through XeLL's wait ([`sleep`]), and other threads ask this each frame.
pub(crate) fn presents() -> bool {
    PRESENTS.load(Acquire)
}

static PRESENTS: AtomicBool = AtomicBool::new(false);

/// The frames shown to each of the title's while XeSS FG generates now (0: not generating).
static SHOWN_EACH: AtomicU32 = AtomicU32::new(0);
/// If the user asked for a higher multiplier than Intel's SDK allows on this GPU
/// (e.g. 3x/4x on NVIDIA/AMD, where Intel caps `libxess_fg` to 2x), stores the
/// capped multiplier (`> 0`) so the overlay and logs can explain why.
static CAPPED_TO: AtomicU32 = AtomicU32::new(0);
static GENERATED: AtomicU64 = AtomicU64::new(0);

/// For the overlay: XeSS FG's version and the multiplier while it generates.
pub(crate) fn status() -> Option<(String, u32)> {
    let each = SHOWN_EACH.load(Relaxed);
    (each > 1).then(|| (VERSION.get().cloned().unwrap_or_default(), each))
}

/// If XeSS FG was clamped below the requested multiplier (Intel caps non-Intel
/// GPUs at 2x), returns `(requested, active)`.
pub(crate) fn capped() -> Option<(u32, u32)> {
    let cap = CAPPED_TO.load(Relaxed);
    (cap > 0 && asked() > cap).then(|| (asked(), cap))
}

fn resolve_xess_dir() -> Result<std::path::PathBuf, String> {
    if let Ok(p) = std::env::var("LARP_XESS_PATH") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return Ok(std::path::PathBuf::from(trimmed));
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        for candidate in [parent.join("xess"), parent.to_path_buf()] {
            if candidate.join("libxess_fg.dll").is_file() && candidate.join("libxell.dll").is_file() {
                return Ok(candidate);
            }
        }
    }
    Err("LARP_XESS_PATH unset (and libxess_fg.dll/libxell.dll not found beside exe or in xess\\)".to_owned())
}

fn load() -> Result<Api, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
    let dir = resolve_xess_dir()?;
    let dir = dir.to_string_lossy();
    let open = |name: &str| -> Result<_, String> {
        let path = format!(r"{}\{name}", dir.trim_end_matches(['\\', '/']));
        let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
        // SAFETY: a terminated path.
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if module.is_null() { Err(format!("no {path}")) } else { Ok(module) }
    };
    let xell = open("libxell.dll")?;
    let fg = open("libxess_fg.dll")?;
    let find = |m, name: &CStr| -> Result<usize, String> {
        // SAFETY: a loaded module and a terminated name.
        unsafe { GetProcAddress(m, name.as_ptr().cast()) }.map(|f| f as usize).ok_or_else(|| format!("no {}", name.to_string_lossy()))
    };
    macro_rules! f {
        ($m:expr, $n:literal) => {
            // SAFETY: the SDK's export of the field's signature.
            unsafe { std::mem::transmute::<usize, _>(find($m, $n)?) }
        };
    }
    let mut v = Version::default();
    let get_version: unsafe extern "C" fn(*mut Version) -> i32 = f!(fg, c"xefgSwapChainGetVersion");
    // SAFETY: room for the answer.
    if unsafe { get_version(&mut v) } == SUCCESS {
        let _ = VERSION.set(format!("{}.{}.{}", v.major, v.minor, v.patch));
    }
    Ok(Api {
        create: f!(fg, c"xefgSwapChainD3D12CreateContext"),
        set_logging: f!(fg, c"xefgSwapChainSetLoggingCallback"),
        set_latency: f!(fg, c"xefgSwapChainSetLatencyReduction"),
        init_from_desc: f!(fg, c"xefgSwapChainD3D12InitFromSwapChainDesc"),
        swap_chain_ptr: f!(fg, c"xefgSwapChainD3D12GetSwapChainPtr"),
        properties: f!(fg, c"xefgSwapChainGetProperties"),
        set_interpolated: f!(fg, c"xefgSwapChainSetNumInterpolatedFrames"),
        set_enabled: f!(fg, c"xefgSwapChainSetEnabled"),
        tag_resource: f!(fg, c"xefgSwapChainD3D12TagFrameResource"),
        tag_constants: f!(fg, c"xefgSwapChainTagFrameConstants"),
        set_present_id: f!(fg, c"xefgSwapChainSetPresentId"),
        last_status: f!(fg, c"xefgSwapChainGetLastPresentStatus"),
        destroy: f!(fg, c"xefgSwapChainDestroy"),
        xell_create: f!(xell, c"xellD3D12CreateContext"),
        xell_destroy: f!(xell, c"xellDestroyContext"),
        xell_sleep_mode: f!(xell, c"xellSetSleepMode"),
        xell_sleep: f!(xell, c"xellSleep"),
        xell_marker: f!(xell, c"xellAddMarkerData"),
    })
}

fn api() -> Option<&'static Api> {
    match API.get_or_init(load) {
        Ok(api) => Some(api),
        Err(why) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(why, "XeSS frame generation: not loaded; frames are presented as they are");
            }
            None
        }
    }
}

unsafe extern "C" fn log(message: *const c_char, level: u32, _: *mut c_void) {
    if message.is_null() {
        return;
    }
    // SAFETY: the SDK passes a terminated message for the call.
    let text = unsafe { CStr::from_ptr(message) }.to_string_lossy();
    if level >= 3 {
        tracing::warn!(%text, "XeSS frame generation");
    } else {
        tracing::info!(%text, "XeSS frame generation");
    }
}

/// The running context: XeSS FG's and XeLL's, the present id both carry, the flags it was made with.
struct Running {
    fg: Handle,
    xell: Handle,
    id: u32,
    flags: u32,
    interpolated: u32,
    max_interpolated: u32,
    enabled: bool,
    tagged: bool,
    /// The frame id last given to `xellSleep`.
    slept: Option<u32>,
    /// Keeps the last 2 tagged `InputCopies` alive across `Present` so
    /// `RV_UNTIL_NEXT_PRESENT` depth/MV inputs are never reused before Intel
    /// finishes reading them (zero per-frame copy overhead).
    kept_inputs: VecDeque<KeptCopy>,
    /// Timestamp of the previous tagged frame to feed `frame_render_time` and
    /// trigger history reset after hitches (`> 150 ms`).
    last_tag_at: Option<std::time::Instant>,
    meter: Meter,
}

/// What a log line every 5 s says of the presents through Intel's swap chain: the times between them, the pictures
/// shown, XeLL's waits, and the frames generation paused for (no inputs, or switched off and on again).
struct Meter {
    start: std::time::Instant,
    last: Option<std::time::Instant>,
    presents: u32,
    shown: u64,
    longest_ms: f32,
    over_50: u32,
    over_100: u32,
    untagged: u32,
    pauses: u32,
    sleep_ms: f64,
    sleep_longest_ms: f32,
}

impl Meter {
    fn new() -> Meter {
        Meter {
            start: std::time::Instant::now(),
            last: None,
            presents: 0,
            shown: 0,
            longest_ms: 0.0,
            over_50: 0,
            over_100: 0,
            untagged: 0,
            pauses: 0,
            sleep_ms: 0.0,
            sleep_longest_ms: 0.0,
        }
    }

    fn presented(&mut self, shown: u32) {
        let now = std::time::Instant::now();
        if let Some(last) = self.last {
            let ms = now.duration_since(last).as_secs_f32() * 1000.0;
            self.longest_ms = self.longest_ms.max(ms);
            self.over_50 += u32::from(ms > 50.0);
            self.over_100 += u32::from(ms > 100.0);
        }
        self.last = Some(now);
        self.presents += 1;
        self.shown += u64::from(shown.max(1));
        let secs = now.duration_since(self.start).as_secs_f64();
        if secs >= 5.0 {
            tracing::info!(
                "XeSS frame generation: {:.1} presents a second, {:.1} pictures shown; between presents longest {:.1} ms, {} over 50 ms, {} over 100 ms; {} without inputs, {} paused; XeLL waited {:.1} ms a present, longest {:.1}",
                f64::from(self.presents) / secs,
                self.shown as f64 / secs,
                self.longest_ms,
                self.over_50,
                self.over_100,
                self.untagged,
                self.pauses,
                self.sleep_ms / f64::from(self.presents.max(1)),
                self.sleep_longest_ms,
            );
            let last = self.last;
            *self = Meter::new();
            self.last = last;
        }
    }
}

// SAFETY: used under the presenter's lock, one thread at a time.
unsafe impl Send for Running {}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

fn held() -> std::sync::MutexGuard<'static, Option<Running>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

fn destroy_handles(api: &Api, fg: Handle, xell: Handle) {
    // SAFETY: live contexts, no swap chain or GPU work still referencing them.
    unsafe {
        if !fg.is_null() {
            (api.destroy)(fg);
        }
        if !xell.is_null() {
            (api.xell_destroy)(xell);
        }
    }
}

/// The presenter dropped its swap chain: destroy Intel's XeSS FG and XeLL
/// contexts and retire any held depth/MV input copies.
pub(crate) fn gone() {
    let Some(mut r) = held().take() else { return };
    PRESENTS.store(false, Release);
    SHOWN_EACH.store(0, Relaxed);
    CAPPED_TO.store(0, Relaxed);
    for kept in r.kept_inputs.drain(..) {
        crate::host::retire(kept);
    }
    if let Some(api) = api() {
        destroy_handles(api, r.fg, r.xell);
        tracing::info!("XeSS frame generation: its swap chain is gone");
    }
}

/// Intel's proxy swap chain for `hwnd` in place of a plain one, when XeSS FG is asked for; `None` (asked for or
/// not) leaves the plain one to the caller.
pub(crate) fn swap_chain(
    factory: &IDXGIFactory2,
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    hwnd: HWND,
    desc: &DXGI_SWAP_CHAIN_DESC1,
) -> Option<IDXGISwapChain3> {
    if !on() {
        return None;
    }
    let Some(api) = api() else {
        REFUSED.store(true, Relaxed);
        return None;
    };
    let mut xell = null_mut();
    // SAFETY: the host device and room for the handle.
    if unsafe { (api.xell_create)(device.as_raw(), &mut xell) } != SUCCESS || xell.is_null() {
        REFUSED.store(true, Relaxed);
        tracing::warn!("XeSS frame generation: XeLL could not be made; presenting without it");
        return None;
    }
    // SAFETY: a made XeLL context. Latency reduction on (`bLowLatencyMode`, bit 0).
    unsafe { (api.xell_sleep_mode)(xell, &SleepParams { minimum_interval_us: 0, bits: 1 }) };
    let mut fg = null_mut();
    // SAFETY: as above.
    if unsafe { (api.create)(device.as_raw(), &mut fg) } != SUCCESS || fg.is_null() {
        destroy_handles(api, null_mut(), xell);
        REFUSED.store(true, Relaxed);
        tracing::warn!("XeSS frame generation: not supported on this device; presenting without it");
        return None;
    }
    let flags = INIT_INVERTED_DEPTH;
    let params = InitParams {
        application_swap_chain: null_mut(),
        init_flags: flags,
        max_interpolated_frames: u32::MAX,
        creation_node_mask: 0,
        visible_node_mask: 0,
        temp_buffer_heap: null_mut(),
        buffer_heap_offset: 0,
        temp_texture_heap: null_mut(),
        texture_heap_offset: 0,
        pipeline_library: null_mut(),
        ui_mode: UI_MODE_BACKBUFFER_HUDLESS,
    };
    let mut chain = null_mut();
    // SAFETY: live handles; the description, factory and queue outlive the call.
    let code = unsafe {
        (api.set_logging)(fg, LOG_WARNING, log, null_mut());
        (api.set_latency)(fg, xell);
        let code = (api.init_from_desc)(fg, hwnd, desc, null(), queue.as_raw(), factory.as_raw(), &params);
        if code == SUCCESS { (api.swap_chain_ptr)(fg, &IDXGISwapChain4::IID, &mut chain) } else { code }
    };
    if code != SUCCESS || chain.is_null() {
        destroy_handles(api, fg, xell);
        REFUSED.store(true, Relaxed);
        tracing::warn!(code, "XeSS frame generation: its swap chain could not be made; presenting without it");
        return None;
    }
    let mut props = Properties::default();
    // SAFETY: a made context and room for the answer.
    unsafe { (api.properties)(fg, &mut props) };
    let max_interpolated = props.max_supported_interpolations.max(1);
    let interpolated = asked().saturating_sub(1).max(1).min(max_interpolated);
    let most = max_interpolated.saturating_add(1);
    let actual = interpolated.saturating_add(1);
    if asked() > most {
        CAPPED_TO.store(actual, Relaxed);
        tracing::warn!(
            asked = asked(),
            most,
            "XeSS frame generation: requested {}x, but Intel libxess_fg caps non-Intel GPUs at {}x (3x/4x require Intel Arc); running at {}x",
            asked(),
            most,
            actual,
        );
    } else {
        CAPPED_TO.store(0, Relaxed);
    }
    // SAFETY: as above.
    unsafe { (api.set_interpolated)(fg, interpolated) };
    // SAFETY: the SDK hands out an IDXGISwapChain4 with a reference for us.
    let swap_chain: IDXGISwapChain3 = match unsafe { IDXGISwapChain4::from_raw(chain) }.cast() {
        Ok(sc) => sc,
        Err(e) => {
            destroy_handles(api, fg, xell);
            REFUSED.store(true, Relaxed);
            tracing::warn!(error = %e, "XeSS frame generation: swap chain did not cast to IDXGISwapChain3; presenting without it");
            return None;
        }
    };
    REFUSED.store(false, Relaxed);
    tracing::info!(
        version = VERSION.get().map_or("?", String::as_str),
        asked = asked(),
        most,
        multiplier = actual,
        "XeSS frame generation: its swap chain presents"
    );
    *held() = Some(Running {
        fg,
        xell,
        id: 0,
        flags,
        interpolated,
        max_interpolated,
        enabled: false,
        tagged: false,
        slept: None,
        kept_inputs: VecDeque::with_capacity(3),
        last_tag_at: None,
        meter: Meter::new(),
    });
    SHOWN_EACH.store(0, Relaxed);
    PRESENTS.store(true, Release);
    Some(swap_chain)
}

fn flat(m: [[f32; 4]; 4]) -> [f32; 16] {
    let mut out = [0.0; 16];
    for (i, row) in m.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(row);
    }
    out
}

const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn picture_area(bars: Option<D3D12_VIEWPORT>, size: [u32; 2]) -> ([u32; 2], [u32; 2]) {
    match bars {
        Some(v) => (
            [v.TopLeftX.max(0.0).round() as u32, v.TopLeftY.max(0.0).round() as u32],
            [v.Width.max(1.0).round() as u32, v.Height.max(1.0).round() as u32],
        ),
        None => ([0, 0], size),
    }
}

/// Tags the frame about to be presented, on `list`: depth (at `input.render`
/// resolution!), motion vectors (at `input.vectors_size`), `hudless` (and
/// optional letterbox `bars` rect), and frame constants.
///
/// Uses `RV_UNTIL_NEXT_PRESENT` for depth and motion vectors (zero per-frame
/// internal copy in XeSS FG) while retaining `input.keep` in `r.kept_inputs`
/// across Present and returning a clone to hold on `list`.
#[must_use]
pub(crate) fn tag(
    list: &ID3D12GraphicsCommandList,
    hudless: &ID3D12Resource,
    hudless_state: D3D12_RESOURCE_STATES,
    size: [u32; 2],
    bars: Option<D3D12_VIEWPORT>,
) -> Option<KeptCopy> {
    let mut running = held();
    let r = running.as_mut()?;
    let api = api()?;
    let id = r.id;
    sleep(api, r);
    // SAFETY: a live XeLL context; markers of the frame's id.
    unsafe {
        for marker in [XELL_SIMULATION_START, XELL_SIMULATION_END, XELL_RENDERSUBMIT_START] {
            (api.xell_marker)(r.xell, id, marker);
        }
    }
    r.tagged = false;
    let Some(input) = crate::dlssfg::take_for_xefg() else {
        r.meter.untagged += 1;
        set_enabled(api, r, false);
        return None;
    };
    let want = (if input.depth_inverted { INIT_INVERTED_DEPTH } else { 0 })
        | (if input.vectors_jittered { INIT_JITTERED_MV } else { 0 })
        | (if input.vectors_at_output { INIT_HIGH_RES_MV } else { 0 });
    if want != r.flags {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(made = r.flags, frame = want, "XeSS frame generation: the frame's motion vectors or depth are of another kind; presented as they are (said once)");
        }
        set_enabled(api, r, false);
        crate::host::retire(input.keep);
        return None;
    }
    let tag = |kind: u32, validity: u32, res: &ID3D12Resource, (base, area): ([u32; 2], [u32; 2]), state: D3D12_RESOURCE_STATES| ResourceData {
        kind,
        validity,
        base,
        size: area,
        resource: res.as_raw(),
        incoming_state: state.0,
    };
    let rest = crate::dlssfg::XEFG_INPUT_STATE;
    let (view, projection) = input.camera.map_or((IDENTITY, IDENTITY), |(v, p)| (flat(v), flat(p)));
    let now = std::time::Instant::now();
    let last_frame_ms = r.last_tag_at.map(|t| now.duration_since(t).as_secs_f32() * 1000.0);
    r.last_tag_at = Some(now);
    let hitch_reset = last_frame_ms.is_some_and(|ms| ms > 150.0);
    let frame_render_time = last_frame_ms.filter(|ms| ms.is_finite() && *ms > 0.0).map_or(0.0, |ms| ms.clamp(1.0, 250.0));
    if input.render[0] == 0 || input.render[1] == 0 || input.vectors_size[0] == 0 || input.vectors_size[1] == 0 {
        set_enabled(api, r, false);
        crate::host::retire(input.keep);
        return None;
    }
    let constants = FrameConstants {
        view,
        projection,
        jitter: input.jitter,
        motion_scale: input.vectors_scale,
        reset_history: u32::from(input.reset || !r.enabled || hitch_reset),
        frame_render_time,
    };
    let raw = list.as_raw();
    let depth_area = ([0, 0], input.render);
    let mv_area = ([0, 0], input.vectors_size);
    let picture = picture_area(bars, size);
    // SAFETY: live context and open list; `input.keep` is retained in `r.kept_inputs`
    // across Present (and retired behind GPU completion) so `RV_UNTIL_NEXT_PRESENT`
    // avoids XeSS copying depth and motion vectors every frame.
    let code = unsafe {
        let mut code = (api.tag_resource)(r.fg, raw, id, &tag(RES_DEPTH, RV_UNTIL_NEXT_PRESENT, &input.depth, depth_area, rest));
        if code == SUCCESS {
            code = (api.tag_resource)(r.fg, raw, id, &tag(RES_MOTION_VECTOR, RV_UNTIL_NEXT_PRESENT, &input.vectors, mv_area, rest));
        }
        if code == SUCCESS {
            code = (api.tag_resource)(r.fg, raw, id, &tag(RES_HUDLESS_COLOR, RV_ONLY_NOW, hudless, picture, hudless_state));
        }
        if code == SUCCESS && bars.is_some() {
            let bb = ResourceData {
                kind: RES_BACK_BUFFER,
                validity: RV_ONLY_NOW,
                base: picture.0,
                size: picture.1,
                resource: null_mut(),
                incoming_state: 0,
            };
            code = (api.tag_resource)(r.fg, raw, id, &bb);
        }
        if code == SUCCESS {
            code = (api.tag_constants)(r.fg, id, &constants);
        }
        code
    };
    let keep = input.keep;
    r.kept_inputs.push_back(keep.clone());
    while r.kept_inputs.len() > 2 {
        if let Some(old) = r.kept_inputs.pop_front() {
            crate::host::retire(old);
        }
    }
    if code != SUCCESS {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(code, "XeSS frame generation: a frame could not be tagged; presented as it is (said once)");
        }
        set_enabled(api, r, false);
        return Some(keep);
    }
    r.tagged = true;
    set_enabled(api, r, true);
    Some(keep)
}

/// XeLL's wait before the frame of `r.id`, once per id: the first XeLL call with a new id while latency reduction is on.
fn sleep(api: &Api, r: &mut Running) {
    if r.slept != Some(r.id) {
        let started = std::time::Instant::now();
        // SAFETY: a live XeLL context.
        unsafe { (api.xell_sleep)(r.xell, r.id) };
        let ms = started.elapsed().as_secs_f32() * 1000.0;
        r.meter.sleep_ms += f64::from(ms);
        r.meter.sleep_longest_ms = r.meter.sleep_longest_ms.max(ms);
        r.slept = Some(r.id);
    }
}

fn set_enabled(api: &Api, r: &mut Running, on: bool) {
    if r.enabled != on {
        // SAFETY: a live context.
        unsafe { (api.set_enabled)(r.fg, u32::from(on)) };
        r.enabled = on;
        if !on {
            r.meter.pauses += 1;
            SHOWN_EACH.store(0, Relaxed);
        }
    }
}

/// Right before the present call: the frame's id handed to the swap chain.
pub(crate) fn before_present() {
    let running = held();
    // Not running: nothing to load (the loader's "not loaded" line is for a run that asked).
    let Some(r) = running.as_ref() else { return };
    let Some(api) = api() else { return };
    // SAFETY: live contexts.
    unsafe {
        (api.xell_marker)(r.xell, r.id, XELL_RENDERSUBMIT_END);
        (api.set_present_id)(r.fg, r.id);
        (api.xell_marker)(r.xell, r.id, XELL_PRESENT_START);
    }
}

/// Right after the present call: what the present showed.
pub(crate) fn after_present() {
    let mut running = held();
    let Some(r) = running.as_mut() else { return };
    let Some(api) = api() else { return };
    let mut status = PresentStatus::default();
    // SAFETY: live contexts and room for the answer.
    let status_rc = unsafe {
        (api.xell_marker)(r.xell, r.id, XELL_PRESENT_END);
        (api.last_status)(r.fg, &mut status)
    };
    r.id = r.id.wrapping_add(1);
    r.meter.presented(status.frames_presented);
    // The next frame starts here on the presenting thread: XeLL's wait for it.
    sleep(api, r);
    if r.enabled && (status_rc != SUCCESS || status.frame_gen_result < 0) {
        // Said for the first few: generation is enabled again at the next tagged frame, so a lasting failure would
        // otherwise say it every other frame.
        static SAID: AtomicU32 = AtomicU32::new(0);
        if SAID.fetch_add(1, Relaxed) < 20 {
            tracing::warn!(status_rc, result = status.frame_gen_result, "XeSS frame generation: generating failed; paused for this frame");
        }
        set_enabled(api, r, false);
        return;
    }
    if status.frames_presented > 1 {
        if GENERATED.fetch_add(u64::from(status.frames_presented - 1), Relaxed) == 0 {
            tracing::info!(shown = status.frames_presented, "XeSS frame generation: generating");
        }
        SHOWN_EACH.store(status.frames_presented, Relaxed);
    }
}