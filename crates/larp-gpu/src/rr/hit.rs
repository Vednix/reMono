//! Live specular reflection hit-distance capture for DLSS Ray Reconstruction
//! (`DLSSD.SpecularHitDistance` and `rr::motion` specular motion vectors).
//!
//! The title computes reflection hit distances inside transient alias-pool
//! targets (`R16G16B16A16_FLOAT`, `R16G16_FLOAT`, `R32_FLOAT`, or `R16_FLOAT`,
//! red channel = signed distance) that are recycled before the upscaler runs.
//! We snapshot subresource 0 at the reflection temporal-resolve dispatch into
//! a bounded private pool (`Pool::RayReconstruction`) using scoped Enhanced
//! Barriers, and read the active sub-rectangle `[filled_w, filled_h]` from the
//! pass's constant buffer (CPU-direct or low-frequency async readback).
//!
//! Default ON when Ray Reconstruction is active; opt out with
//! `LARP_REMONO_RR_HIT_COPY=0`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::barriers::{self, ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, LAYOUT_COMMON, LAYOUT_UNDEFINED, Wait};
use crate::host::HostList;
use crate::hostmem::Pool;

/// Maximum copy textures kept per channel (scene vs water). Four slots cover
/// triple-buffered GPU flights with one spare while bounding VRAM overhead.
const MAX_SLOTS_PER_CHANNEL: usize = 4;
/// Maximum supported hit-distance texture dimension (guards against corrupt headers).
const MAX_DIM: u32 = 8192;
/// Constant buffer byte span holding `[filled, screen]` dimensions (24 dwords).
pub(crate) const DIMS_BYTES: u64 = 96;
/// Async readback cadence when the constant buffer is GPU-owned (frames).
const ASYNC_DIMS_INTERVAL: u64 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `71883e40620a567a` (`CS_TemporalResolve2_Opaque_FrameStatistics`, GI <= High).
    Scene,
    /// `4031c6c05fa7ec48` (`CS_TemporalResolveOpaque_FrameStatistics`, GI = Ultra).
    Ultra,
    /// `9a33a94e28209a2f` (`CS_TemporalResolve2_Water`).
    Water,
    /// `441c0b3940ddfa2d` (`CS_TemporalResolveWater`).
    WaterFallback,
}

impl Kind {
    #[inline]
    pub(crate) fn is_water(self) -> bool {
        matches!(self, Kind::Water | Kind::WaterFallback)
    }

    #[inline]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Scene => "scene",
            Kind::Ultra => "ultra",
            Kind::Water => "water",
            Kind::WaterFallback => "water-fallback",
        }
    }
}

#[derive(Clone)]
pub(crate) struct Capture {
    pub texture: ID3D12Resource,
    pub filled: [u32; 2],
    pub signed_scene: bool,
}

pub(crate) struct Captured {
    pub scene: Option<Capture>,
    pub water: Option<Capture>,
}

struct Slot {
    size: [u32; 2],
    format: DXGI_FORMAT,
    texture: ID3D12Resource,
    token: Arc<()>,
}

struct Latest {
    texture: ID3D12Resource,
    token: Arc<()>,
    filled: [u32; 2],
    frame: u64,
    signed_scene: bool,
}

/// Interior-mutable pinned buffer for async GPU->CPU readback of dimensions.
/// Access is serialized by `Arc::strong_count == 1` + Acquire fence once the
/// in-flight `HostList` retires.
struct AsyncWords(std::cell::UnsafeCell<[u32; 24]>);
// SAFETY: concurrent access is prevented by `Arc::strong_count == 1` checks
// paired with Acquire/Release synchronization on `HostList` retirement.
unsafe impl Sync for AsyncWords {}

struct AsyncDims {
    buffer: ID3D12Resource,
    /// Pinned heap buffer also held by the in-flight `HostList` via `list.hold`
    /// so `read_backs` always sees live memory even if `release()` runs mid-flight.
    words: Arc<AsyncWords>,
    last_frame: u64,
    epoch: u64,
}

#[derive(Default)]
struct Channel {
    slots: Vec<Slot>,
    next: usize,
    latest: Option<Latest>,
    last_dims: Option<[u32; 2]>,
    async_dims: Option<AsyncDims>,
    epoch: u64,
}

// SAFETY: D3D12 resources are free-threaded; guarded by `STATE` mutex.
unsafe impl Send for Channel {}

#[derive(Default)]
struct State {
    scene: Channel,
    water: Channel,
}

static STATE: Mutex<State> = Mutex::new(State {
    scene: Channel {
        slots: Vec::new(),
        next: 0,
        latest: None,
        last_dims: None,
        async_dims: None,
        epoch: 0,
    },
    water: Channel {
        slots: Vec::new(),
        next: 0,
        latest: None,
        last_dims: None,
        async_dims: None,
        epoch: 0,
    },
});

const DEFAULT_HEAP: D3D12_HEAP_PROPERTIES = D3D12_HEAP_PROPERTIES {
    Type: D3D12_HEAP_TYPE_DEFAULT,
    CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
    MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
    CreationNodeMask: 0,
    VisibleNodeMask: 0,
};

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::remono_enabled_by_default("LARP_REMONO_RR_HIT_COPY", None))
}

/// Maps a float or same-family typeless hit-distance texture format to its
/// concrete typed float `DXGI_FORMAT` (red channel = hit distance).
pub(crate) fn typed_hit_format(fmt: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match fmt {
        DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_TYPELESS => Some(DXGI_FORMAT_R16G16B16A16_FLOAT),
        DXGI_FORMAT_R16G16_FLOAT | DXGI_FORMAT_R16G16_TYPELESS => Some(DXGI_FORMAT_R16G16_FLOAT),
        DXGI_FORMAT_R32_FLOAT | DXGI_FORMAT_R32_TYPELESS => Some(DXGI_FORMAT_R32_FLOAT),
        DXGI_FORMAT_R16_FLOAT | DXGI_FORMAT_R16_TYPELESS => Some(DXGI_FORMAT_R16_FLOAT),
        _ => None,
    }
}

/// Formats carrying floating-point hit distance in the red channel.
#[cfg(test)]
pub(crate) fn supported_format(fmt: DXGI_FORMAT) -> bool {
    typed_hit_format(fmt).is_some()
}

/// Extracts `[filled_w, filled_h]` from the 24-dword reflection resolve constant
/// block (`(0, 1032)`), validating against the physical texture dimensions.
pub(crate) fn parse_dims(words: &[u32; 24], kind: Kind, tex_size: [u32; 2]) -> Option<[u32; 2]> {
    let (filled, screen) = if kind.is_water() {
        ([words[8], words[9]], [words[20], words[21]])
    } else {
        ([words[0], words[1]], [words[12], words[13]])
    };
    if filled[0] == 0
        || filled[1] == 0
        || filled[0] > tex_size[0]
        || filled[1] > tex_size[1]
        || screen[0] == 0
        || screen[1] == 0
        || screen[0] > 16384
        || screen[1] > 16384
    {
        return None;
    }
    Some(filled)
}

fn create_copy_texture(
    device: &ID3D12Device,
    size: [u32; 2],
    format: DXGI_FORMAT,
    label: &str,
) -> windows::core::Result<ID3D12Resource> {
    let mut texture: Option<ID3D12Resource> = None;
    // Resting layout is `LAYOUT_COMMON`, valid on both Direct and Compute queues
    // for copy transitions and SRV reads without cross-queue layout mismatch.
    // SAFETY: plain committed 2D default-heap texture creation.
    unsafe {
        device.CreateCommittedResource(
            &DEFAULT_HEAP,
            D3D12_HEAP_FLAG_NONE,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(size[0]),
                Height: size[1],
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_NONE,
                ..Default::default()
            },
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut texture,
        )?;
    }
    let texture = texture.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    crate::hostmem::committed(Pool::RayReconstruction, &DEFAULT_HEAP, &texture);
    crate::host::name(&texture, || format!("RR hit-copy ({label}) {}x{} f{}", size[0], size[1], format.0));
    Ok(texture)
}

fn acquire_slot(
    ch: &mut Channel,
    device: &ID3D12Device,
    size: [u32; 2],
    format: DXGI_FORMAT,
    label: &str,
) -> Option<(ID3D12Resource, Arc<()>)> {
    // Drop mismatched size/format textures immediately so VRAM does not accumulate across resizes.
    ch.slots.retain(|s| s.size == size && s.format == format);
    let len = ch.slots.len();
    if len > 0 {
        for i in 0..len {
            let idx = (ch.next + i) % len;
            if Arc::strong_count(&ch.slots[idx].token) == 1 {
                std::sync::atomic::fence(Ordering::Acquire);
                ch.next = (idx + 1) % len;
                return Some((ch.slots[idx].texture.clone(), ch.slots[idx].token.clone()));
            }
        }
    }
    if ch.slots.len() >= MAX_SLOTS_PER_CHANNEL {
        return None;
    }
    let texture = create_copy_texture(device, size, format, label).ok()?;
    let token = Arc::new(());
    let ret = (texture.clone(), token.clone());
    ch.slots.push(Slot { size, format, texture, token });
    ch.next = 0;
    Some(ret)
}

/// Resolves active sub-rectangle `[filled_w, filled_h]` from `(addr, size)`
/// via direct CPU read when readable, or low-frequency async readback when
/// the title's constant buffer lives in GPU-owned memory.
fn resolve_filled(
    ch: &mut Channel,
    list: &HostList,
    host: &crate::host::Host,
    kind: Kind,
    tex_size: [u32; 2],
    dims_buffer: Option<(u64, u64)>,
    frame: u64,
) -> [u32; 2] {
    if let Some((addr, size)) = dims_buffer
        && size >= DIMS_BYTES
    {
        if !crate::regions::touches_taken(addr as usize, DIMS_BYTES as usize) {
            let mut bytes = [0u8; DIMS_BYTES as usize];
            if crate::host::read_into(addr as *const u8, &mut bytes) {
                let mut words = [0u32; 24];
                for (dst, chunk) in words.iter_mut().zip(bytes.chunks_exact(4)) {
                    *dst = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                }
                if let Some(d) = parse_dims(&words, kind, tex_size) {
                    ch.last_dims = Some(d);
                    return d;
                }
            }
        } else {
            // Harvest any completed async readback first.
            let mut can_schedule = false;
            if let Some(a) = ch.async_dims.as_mut() {
                if Arc::strong_count(&a.words) == 1 {
                    std::sync::atomic::fence(Ordering::Acquire);
                    if a.epoch == ch.epoch {
                        // SAFETY: `strong_count == 1` + Acquire fence guarantees the
                        // in-flight readback has retired and no other alias exists.
                        let words = unsafe { &*a.words.0.get() };
                        if let Some(d) = parse_dims(words, kind, tex_size) {
                            ch.last_dims = Some(d);
                        }
                    }
                    can_schedule = ch.last_dims.is_none() || frame.saturating_sub(a.last_frame) >= ASYNC_DIMS_INTERVAL;
                }
            } else {
                can_schedule = true;
            }
            if can_schedule
                && let Some(shadow) = crate::shadow::find(addr, DIMS_BYTES)
                && let Some(off) = shadow.offset_in(addr)
            {
                // SAFETY: live D3D12 buffer resource.
                let shadow_width = unsafe { shadow.buffer.GetDesc() }.Width;
                if off.saturating_add(DIMS_BYTES) <= shadow_width {
                    let cur_epoch = ch.epoch;
                    let async_entry = match ch.async_dims.as_mut() {
                        Some(a) => Some(a),
                        None => host.read_back_buffer(Pool::RayReconstruction, 256).map(|buffer| {
                            ch.async_dims.insert(AsyncDims {
                                buffer,
                                words: Arc::new(AsyncWords(std::cell::UnsafeCell::new([0u32; 24]))),
                                last_frame: 0,
                                epoch: cur_epoch,
                            })
                        }),
                    };
                    if let Some(a) = async_entry
                        && Arc::strong_count(&a.words) == 1
                    {
                        a.last_frame = frame;
                        a.epoch = cur_epoch;
                        let dst_ptr = a.words.0.get().cast::<u8>();
                        barriers::wait(list, Wait::CopyBefore);
                        // SAFETY: open command list, live buffers, verified offset/length,
                        // `a.words` held alive by `list.hold` until after `read_backs`.
                        unsafe {
                            list.list().CopyBufferRegion(&a.buffer, 0, &shadow.buffer, off, DIMS_BYTES);
                        }
                        barriers::wait(list, Wait::CopyAfter);
                        list.keep(&shadow.buffer);
                        list.keep(&a.buffer);
                        list.defer_read_back(a.buffer.clone(), dst_ptr, [DIMS_BYTES as usize, 1, DIMS_BYTES as usize]);
                        list.hold(Box::new(a.words.clone()));
                        list.note_gpu_work();
                    }
                }
            }
        }
    }
    ch.last_dims
        .filter(|d| d[0] > 0 && d[1] > 0 && d[0] <= tex_size[0] && d[1] <= tex_size[1])
        .unwrap_or(tex_size)
}

/// Snapshots subresource 0 of the title's reflection hit-distance texture at
/// temporal-resolve dispatch time before the alias pool recycles its memory.
pub(crate) fn keep(list: &HostList, kind: Kind, resource: usize, dims_buffer: Option<(u64, u64)>) {
    if !enabled() || !super::ready() {
        return;
    }
    let skip_log = |why: &str, fmt: i32| {
        if !kind.is_water() {
            static SKIPPED_SCENE: AtomicBool = AtomicBool::new(false);
            if !SKIPPED_SCENE.swap(true, Ordering::Relaxed) {
                tracing::info!(pass = kind.name(), why, format = fmt, "Ray Reconstruction: scene hit-copy skipped once");
            }
        }
    };
    let Some(pinned) = crate::resource::held_texture(resource) else {
        skip_log("not_held", -1);
        return;
    };
    let Some(src_copy) = crate::resource::host_copy_made(pinned.get()) else {
        skip_log("no_host_copy", -1);
        return;
    };
    // Only snapshot title-managed textures (Enhanced Barriers); skip layer-owned legacy textures.
    if src_copy.rest().is_some() {
        skip_log("layer_owned_rest", -1);
        return;
    }
    // SAFETY: live D3D12 texture held by `pinned`.
    let desc = unsafe { src_copy.texture.GetDesc() };
    let w = u32::try_from(desc.Width).unwrap_or(0);
    let h = desc.Height;
    let Some(dst_format) = typed_hit_format(desc.Format) else {
        skip_log("unsupported_format", desc.Format.0);
        return;
    };
    if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM {
        skip_log("bad_dims", desc.Format.0);
        return;
    }
    let Some(layout) = list.layout_of_now(&src_copy, 0) else {
        skip_log("no_layout", desc.Format.0);
        return;
    };
    if layout == LAYOUT_UNDEFINED {
        skip_log("layout_undefined", desc.Format.0);
        return;
    }
    let Some(host) = crate::host::host() else {
        return;
    };
    let tex_size = [w, h];
    let frame = crate::queue::presented() + 1;

    let (dst, token, filled) = {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let ch = if kind.is_water() { &mut state.water } else { &mut state.scene };
        let filled = resolve_filled(ch, list, host, kind, tex_size, dims_buffer, frame);
        let Some((dst, token)) = acquire_slot(ch, &host.device, tex_size, dst_format, kind.name()) else {
            return;
        };
        (dst, token, filled)
    };

    let dst_b = barriers::around(&dst, [0, 0, 0, 0, 0, 0], LAYOUT_COMMON, ACCESS_COPY_DEST);
    let src_b = (!barriers::holds(layout, ACCESS_COPY_SOURCE) || layout == LAYOUT_COMMON)
        .then(|| barriers::around(&src_copy.texture, [0, 0, 0, 0, 0, 0], layout, ACCESS_COPY_SOURCE));

    let mut before = [dst_b[0]; 2];
    let mut after = [dst_b[1]; 2];
    let b_count = if let Some([to, back]) = src_b {
        before[1] = to;
        after[1] = back;
        2
    } else {
        1
    };

    barriers::record_textures(&list.list(), &before[..b_count]);
    // SAFETY: open command list, live compatible 2D textures, subresource 0 in bounds.
    unsafe {
        let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&dst),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let src_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&src_copy.texture),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        list.list().CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
    }
    barriers::record_textures(&list.list(), &after[..b_count]);

    list.keep(&src_copy.texture);
    list.keep(&dst);
    list.hold(Box::new(token.clone()));
    list.note_gpu_work();

    {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let ch = if kind.is_water() { &mut state.water } else { &mut state.scene };
        ch.latest = Some(Latest {
            texture: dst,
            token,
            filled,
            frame,
            signed_scene: !kind.is_water(),
        });
    }

    if kind.is_water() {
        static SAID_WATER: AtomicBool = AtomicBool::new(false);
        if !SAID_WATER.swap(true, Ordering::Relaxed) {
            tracing::info!(
                pass = kind.name(),
                tex = format_args!("{w}x{h}"),
                filled = format_args!("{}x{}", filled[0], filled[1]),
                format = desc.Format.0,
                "Ray Reconstruction: captured water reflection hit distance (LARP_REMONO_RR_HIT_COPY)"
            );
        }
    } else {
        static SAID_SCENE: AtomicBool = AtomicBool::new(false);
        if !SAID_SCENE.swap(true, Ordering::Relaxed) {
            tracing::info!(
                pass = kind.name(),
                tex = format_args!("{w}x{h}"),
                filled = format_args!("{}x{}", filled[0], filled[1]),
                format = desc.Format.0,
                "Ray Reconstruction: captured scene reflection hit distance (LARP_REMONO_RR_HIT_COPY)"
            );
        }
    }
}

/// Returns the freshest captured scene and water hit-distance textures within `fresh`.
pub(crate) fn latest(list: &HostList, fresh: &std::ops::RangeInclusive<u64>) -> Captured {
    if !enabled() {
        return Captured { scene: None, water: None };
    }
    let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let pick = |ch: &Channel| -> Option<Capture> {
        let l = ch.latest.as_ref()?;
        if !fresh.contains(&l.frame) {
            return None;
        }
        list.keep(&l.texture);
        list.hold(Box::new(l.token.clone()));
        Some(Capture {
            texture: l.texture.clone(),
            filled: l.filled,
            signed_scene: l.signed_scene,
        })
    };
    Captured {
        scene: pick(&state.scene),
        water: pick(&state.water),
    }
}

pub(crate) fn reset(keep_frame: Option<u64>) {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = &mut *guard;
    for ch in [&mut state.scene, &mut state.water] {
        let _ = ch.latest.take_if(|l| Some(l.frame) != keep_frame);
        if keep_frame.is_none() {
            ch.last_dims = None;
            ch.epoch = ch.epoch.wrapping_add(1);
        }
    }
}

pub(crate) fn release() {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = &mut *guard;
    for ch in [&mut state.scene, &mut state.water] {
        ch.latest = None;
        ch.last_dims = None;
        ch.slots.clear();
        ch.next = 0;
        ch.async_dims = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_formats_cover_float_and_typeless_hit_distance_targets() {
        assert_eq!(typed_hit_format(DXGI_FORMAT_R16G16B16A16_FLOAT), Some(DXGI_FORMAT_R16G16B16A16_FLOAT));
        assert_eq!(typed_hit_format(DXGI_FORMAT_R16G16B16A16_TYPELESS), Some(DXGI_FORMAT_R16G16B16A16_FLOAT));
        assert_eq!(typed_hit_format(DXGI_FORMAT_R16G16_FLOAT), Some(DXGI_FORMAT_R16G16_FLOAT));
        assert_eq!(typed_hit_format(DXGI_FORMAT_R16G16_TYPELESS), Some(DXGI_FORMAT_R16G16_FLOAT));
        assert_eq!(typed_hit_format(DXGI_FORMAT_R32_FLOAT), Some(DXGI_FORMAT_R32_FLOAT));
        assert_eq!(typed_hit_format(DXGI_FORMAT_R32_TYPELESS), Some(DXGI_FORMAT_R32_FLOAT));
        assert_eq!(typed_hit_format(DXGI_FORMAT_R16_FLOAT), Some(DXGI_FORMAT_R16_FLOAT));
        assert_eq!(typed_hit_format(DXGI_FORMAT_R16_TYPELESS), Some(DXGI_FORMAT_R16_FLOAT));
        assert!(!supported_format(DXGI_FORMAT_R8G8B8A8_UNORM));
        assert!(!supported_format(DXGI_FORMAT_D32_FLOAT));
    }

    #[test]
    fn parse_dims_extracts_scene_and_water_rectangles_with_bounds_validation() {
        let mut words = [0u32; 24];
        words[0] = 640;
        words[1] = 360;
        words[12] = 1280;
        words[13] = 720;
        words[8] = 480;
        words[9] = 270;
        words[20] = 1280;
        words[21] = 720;

        assert_eq!(parse_dims(&words, Kind::Scene, [1280, 720]), Some([640, 360]));
        assert_eq!(parse_dims(&words, Kind::Ultra, [1280, 720]), Some([640, 360]));
        assert_eq!(parse_dims(&words, Kind::Water, [1280, 720]), Some([480, 270]));
        assert_eq!(parse_dims(&words, Kind::WaterFallback, [1280, 720]), Some([480, 270]));

        // Reject filled larger than physical texture or zero dimensions.
        assert_eq!(parse_dims(&words, Kind::Scene, [320, 180]), None);
        words[0] = 0;
        assert_eq!(parse_dims(&words, Kind::Scene, [1280, 720]), None);
    }
}
