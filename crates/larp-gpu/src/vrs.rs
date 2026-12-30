//! Host-side D3D12 Variable Rate Shading (VRS Tier 1 & Tier 2 Foveated).
//!
//! Attaches a tiny static `R8_UINT` radial foveated shading-rate image to
//! eligible 3D color+depth scene render passes (`1×1` sharp center, `1×2`
//! mid-ring, `2×2` outer periphery, zero `4×4`), while keeping 2D UI, HUD,
//! text, menus, post-processing, shadow/depth-only passes, cubemaps, and MSAA
//! passes at `1×1`.
//!
//! Controlled via:
//! - `LARP_VRS=auto|foveated|tier1|off` (default `auto`: enables `foveated`
//!   automatically on 4 GB-class GPUs `< 5 GiB` with hardware VRS Tier 2, and
//!   stays `off` on `>= 6 GB` GPUs unless explicitly enabled).
//! - `LARP_VRS_VERTEX=1|0` (default `1`: also applies VRS to 3D vertex+pixel
//!   passes with a bound depth buffer; `0` restricts VRS to mesh+pixel passes).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8_UINT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

/// Active runtime VRS mode stored in [`ACTIVE_MODE`].
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off = 0,
    Tier1 = 1,
    Tier2Foveated = 2,
}

/// User-requested VRS mode parsed from `LARP_VRS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Requested {
    Auto,
    Off,
    Foveated,
    Tier1,
}

/// `D3D12_SHADING_RATE_COMBINER` pair for Tier 2 screen-space image override:
/// stage 0 keeps per-draw `1×1` (`PASSTHROUGH`), stage 1 overrides with the
/// foveated `R8_UINT` shading-rate image (`OVERRIDE`).
const FOVEATED_COMBINERS: [D3D12_SHADING_RATE_COMBINER; 2] = [
    D3D12_SHADING_RATE_COMBINER_PASSTHROUGH,
    D3D12_SHADING_RATE_COMBINER_OVERRIDE,
];

/// Inner `1×1` foveated ellipse radius (normalized `0..sqrt(2)`).
const FOVEATED_INNER_R: f32 = 0.48;
/// Middle `1×2` foveated ellipse outer radius (`> FOVEATED_MID_R` uses `2×2`; never `4×4`).
const FOVEATED_MID_R: f32 = 0.80;

/// Minimum render-target size eligible for screen-space VRS (excludes tiny
/// reflection/shadow/probe/minimap render targets).
const MIN_TARGET_W: u32 = 480;
const MIN_TARGET_H: u32 = 270;

static ACTIVE_MODE: AtomicU8 = AtomicU8::new(Mode::Off as u8);
static TILE_SIZE: AtomicU32 = AtomicU32::new(16);
static VERTEX_ON: AtomicBool = AtomicBool::new(true);
static DISTANT_WINDOWS_ON: AtomicBool = AtomicBool::new(true);
static DRAWS_APPLIED: AtomicU64 = AtomicU64::new(0);

/// Private upload infrastructure used only if a brand-new `(tw, th)` tile size
/// appears after device startup (completely isolated from `Host::queues` and
/// `Host::submitted` so translation workers can never deadlock).
struct UploadState {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    fence_value: u64,
    event: HANDLE,
}

// SAFETY: guarded exclusively by `UPLOAD` Mutex; D3D12 COM objects and Win32
// event handle are safe to send across threads under mutual exclusion.
unsafe impl Send for UploadState {}

impl Drop for UploadState {
    fn drop(&mut self) {
        if !self.event.is_invalid() {
            // SAFETY: owned Win32 event handle.
            unsafe { let _ = CloseHandle(self.event); }
        }
    }
}

static UPLOAD: OnceLock<Mutex<UploadState>> = OnceLock::new();
static IMAGES: OnceLock<Mutex<HashMap<(u32, u32), ID3D12Resource>>> = OnceLock::new();

fn images_map() -> &'static Mutex<HashMap<(u32, u32), ID3D12Resource>> {
    IMAGES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn parse_requested(raw: Option<&str>) -> Requested {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        None | Some("") | Some("auto") => Requested::Auto,
        Some("0" | "off" | "false" | "no" | "none") => Requested::Off,
        Some("1" | "on" | "true" | "yes" | "foveated" | "tier2") => Requested::Foveated,
        Some("tier1" | "1x2" | "coarse") => Requested::Tier1,
        Some(_) => Requested::Auto,
    }
}

/// Resolves the active VRS mode from user preference, hardware capabilities,
/// and effective VRAM size (auto-enables Foveated Tier 2 on 4 GB-class GPUs
/// `< 5 GiB`, stays Off on `>= 6 GB` GPUs unless explicitly requested).
pub(crate) fn resolve_mode(req: Requested, tier: i32, tile_size: u32, vram_bytes: u64) -> Mode {
    let has_t2 = tier >= D3D12_VARIABLE_SHADING_RATE_TIER_2.0 && tile_size >= 4 && tile_size.is_power_of_two();
    let has_t1 = tier >= D3D12_VARIABLE_SHADING_RATE_TIER_1.0;
    let is_4gb = vram_bytes > 0 && vram_bytes < (5 << 30);
    match req {
        Requested::Off => Mode::Off,
        Requested::Auto => {
            if is_4gb && has_t2 {
                Mode::Tier2Foveated
            } else {
                Mode::Off
            }
        }
        Requested::Foveated => {
            if has_t2 {
                Mode::Tier2Foveated
            } else if has_t1 {
                Mode::Tier1
            } else {
                Mode::Off
            }
        }
        Requested::Tier1 => {
            if has_t1 {
                Mode::Tier1
            } else {
                Mode::Off
            }
        }
    }
}

/// Queries D3D12 `OPTIONS6` VRS capabilities at device creation, configures
/// the active mode, and pre-warms common foveated tile images while the device
/// is still idle.
pub(crate) fn init(device: &ID3D12Device, vram_bytes: u64) {
    let mut o6 = D3D12_FEATURE_DATA_D3D12_OPTIONS6::default();
    // SAFETY: valid device and OPTIONS6 feature query struct.
    let ok = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS6,
            (&raw mut o6).cast(),
            size_of_val(&o6) as u32,
        )
    }
    .is_ok();
    let tier = if ok { o6.VariableShadingRateTier.0 } else { 0 };
    let tile_size = if ok && o6.ShadingRateImageTileSize > 0 { o6.ShadingRateImageTileSize } else { 16 };
    let req = parse_requested(std::env::var("LARP_VRS").ok().as_deref());
    let mode = resolve_mode(req, tier, tile_size, vram_bytes);
    let vertex = crate::enabled_by_default("LARP_VRS_VERTEX");
    let distant_windows = crate::remono_enabled_by_default(
        "LARP_REMONO_VRS_DISTANT_WINDOWS",
        Some("LARP_VRS_DISTANT_WINDOWS"),
    );

    TILE_SIZE.store(tile_size, Relaxed);
    VERTEX_ON.store(vertex, Relaxed);
    DISTANT_WINDOWS_ON.store(distant_windows, Relaxed);
    ACTIVE_MODE.store(mode as u8, Relaxed);

    tracing::info!(
        mode = ?mode,
        requested = ?req,
        tier,
        tile_size,
        additional_rates = ok && o6.AdditionalShadingRatesSupported.as_bool(),
        vertex,
        distant_windows,
        vram_mib = vram_bytes >> 20,
        "VRS: variable rate shading (LARP_VRS)"
    );

    if mode != Mode::Tier2Foveated {
        return;
    }

    // Set up isolated upload queue and pre-create common foveated tile sizes
    // (< 64 KiB total VRAM, < 0.5 ms once at startup).
    if init_uploader(device).is_ok() {
        const COMMON: &[(u32, u32)] = &[
            (640, 368),
            (848, 480),
            (1280, 720),
            (1280, 800),
            (1920, 1080),
            (2560, 1440),
            (3840, 2160),
        ];
        for &(w, h) in COMMON {
            let _ = get_or_create_image(w, h);
        }
    } else {
        tracing::warn!("VRS: failed to initialize upload queue for shading-rate images; disabling VRS");
        ACTIVE_MODE.store(Mode::Off as u8, Relaxed);
    }
}

fn init_uploader(device: &ID3D12Device) -> windows::core::Result<()> {
    // SAFETY: live device; creates a dedicated private DIRECT queue & allocator
    // used strictly for one-time static VRS tile uploads.
    unsafe {
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            Priority: D3D12_COMMAND_QUEUE_PRIORITY_NORMAL.0,
            ..Default::default()
        })?;
        let allocator: ID3D12CommandAllocator =
            device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
        let list: ID3D12GraphicsCommandList =
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
        list.Close()?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        let event = CreateEventW(None, false, false, None)?;
        let _ = UPLOAD.set(Mutex::new(UploadState {
            device: device.clone(),
            queue,
            allocator,
            list,
            fence,
            fence_value: 0,
            event,
        }));
    }
    Ok(())
}

/// Fast-path check (single relaxed atomic byte load).
#[inline(always)]
pub(crate) fn is_enabled() -> bool {
    ACTIVE_MODE.load(Relaxed) != Mode::Off as u8
}

#[inline(always)]
pub(crate) fn mode() -> Mode {
    match ACTIVE_MODE.load(Relaxed) {
        1 => Mode::Tier1,
        2 => Mode::Tier2Foveated,
        _ => Mode::Off,
    }
}

#[inline(always)]
pub(crate) fn vertex_enabled() -> bool {
    VERTEX_ON.load(Relaxed)
}

#[inline(always)]
pub(crate) fn distant_windows_enabled() -> bool {
    DISTANT_WINDOWS_ON.load(Relaxed)
}

/// Whether a color render target's dimensions are eligible for foveated VRS.
/// Excludes tiny probe/minimap/shadow buffers and square cubemap/shadow faces.
#[inline]
pub(crate) fn eligible_target(width: u32, height: u32, samples: u32) -> bool {
    samples == 1 && width >= MIN_TARGET_W && height >= MIN_TARGET_H && width != height
}

/// Packs `(width, height)` into a non-zero `u64` key (`0` = ineligible).
#[inline]
pub(crate) fn pack_target(width: u32, height: u32, samples: u32) -> u64 {
    if eligible_target(width, height, samples) {
        (u64::from(width) << 32) | u64::from(height)
    } else {
        0
    }
}

/// Generates the radial foveated `R8_UINT` shading-rate tile grid (`tw × th`):
/// - Inner ellipse (`r <= 0.48`): `1×1` (`0x00`, full native sharpness)
/// - Mid ring (`0.48 < r <= 0.80`): `1×2` (`0x01`, smooth transition)
/// - Outer periphery (`r > 0.80`): `2×2` (`0x05`, zero `4×4`)
pub(crate) fn build_foveated_tiles(tw: u32, th: u32) -> Vec<u8> {
    let mut out = vec![0u8; (tw as usize) * (th as usize)];
    let inv_w = 1.0f32 / (tw.max(1) as f32);
    let inv_h = 1.0f32 / (th.max(1) as f32);
    let r1x1 = D3D12_SHADING_RATE_1X1.0 as u8;
    let r1x2 = D3D12_SHADING_RATE_1X2.0 as u8;
    let r2x2 = D3D12_SHADING_RATE_2X2.0 as u8;
    for y in 0..th {
        let dy = ((y as f32 + 0.5) * inv_h - 0.5) * 2.0;
        let dy2 = dy * dy;
        let row = (y as usize) * (tw as usize);
        for x in 0..tw {
            let dx = ((x as f32 + 0.5) * inv_w - 0.5) * 2.0;
            let r = (dx * dx + dy2).sqrt();
            out[row + x as usize] = if r <= FOVEATED_INNER_R {
                r1x1
            } else if r <= FOVEATED_MID_R {
                r1x2
            } else {
                r2x2
            };
        }
    }
    out
}

fn get_or_create_image(width: u32, height: u32) -> Option<ID3D12Resource> {
    let ts = TILE_SIZE.load(Relaxed).max(4);
    let tw = width.div_ceil(ts).max(1);
    let th = height.div_ceil(ts).max(1);
    {
        let map = images_map().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(res) = map.get(&(tw, th)) {
            return Some(res.clone());
        }
    }
    let built = upload_foveated_image(tw, th)?;
    let mut map = images_map().lock().unwrap_or_else(|e| e.into_inner());
    let entry = map.entry((tw, th)).or_insert(built);
    Some(entry.clone())
}

fn upload_foveated_image(tw: u32, th: u32) -> Option<ID3D12Resource> {
    let mut up = UPLOAD.get()?.lock().unwrap_or_else(|e| e.into_inner());
    let tex_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: u64::from(tw),
        Height: th,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8_UINT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut num_rows = 0u32;
    let mut row_size = 0u64;
    let mut total_bytes = 0u64;
    // SAFETY: live device and valid texture description.
    unsafe {
        up.device.GetCopyableFootprints(
            &tex_desc,
            0,
            1,
            0,
            Some(&mut footprint),
            Some(&mut num_rows),
            Some(&mut row_size),
            Some(&mut total_bytes),
        );
    }
    let default_heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let upload_heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };
    let buf_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: total_bytes.max(256),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let mut texture: Option<ID3D12Resource> = None;
    let mut staging: Option<ID3D12Resource> = None;
    // SAFETY: valid heap properties & descriptors on live device.
    unsafe {
        up.device
            .CreateCommittedResource(
                &default_heap,
                D3D12_HEAP_FLAG_NONE,
                &tex_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut texture,
            )
            .ok()?;
        up.device
            .CreateCommittedResource(
                &upload_heap,
                D3D12_HEAP_FLAG_NONE,
                &buf_desc,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut staging,
            )
            .ok()?;
    }
    let texture = texture?;
    let staging = staging?;
    let tiles = build_foveated_tiles(tw, th);
    let pitch = footprint.Footprint.RowPitch as usize;
    let mut mapped: *mut std::ffi::c_void = std::ptr::null_mut();
    let empty_read = D3D12_RANGE::default();
    // SAFETY: staging is an UPLOAD buffer of `total_bytes >= th * pitch`.
    unsafe {
        staging.Map(0, Some(&empty_read), Some(&mut mapped)).ok()?;
        let dst = mapped.cast::<u8>();
        for y in 0..th as usize {
            std::ptr::copy_nonoverlapping(
                tiles.as_ptr().add(y * tw as usize),
                dst.add(footprint.Offset as usize + y * pitch),
                tw as usize,
            );
        }
        staging.Unmap(0, None);
    }

    // Record copy + COPY_DEST -> SHADING_RATE_SOURCE barrier on private uploader.
    // SAFETY: protected by UPLOAD mutex; previous fence value has completed.
    unsafe {
        up.allocator.Reset().ok()?;
        up.list.Reset(&up.allocator, None).ok()?;
        let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(texture.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let src_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(staging.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
        };
        up.list.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
        // Drop the ManuallyDrop clones cleanly after CopyTextureRegion.
        let _ = std::mem::ManuallyDrop::into_inner(dst_loc.pResource);
        let _ = std::mem::ManuallyDrop::into_inner(src_loc.pResource);
        let barriers = [D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: std::mem::ManuallyDrop::new(Some(texture.clone())),
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: D3D12_RESOURCE_STATE_COPY_DEST,
                    StateAfter: D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE,
                }),
            },
        }];
        up.list.ResourceBarrier(&barriers);
        // Release the resource reference held inside the barrier transition.
        let [barrier] = barriers;
        let _ = std::mem::ManuallyDrop::into_inner(
            std::mem::ManuallyDrop::into_inner(barrier.Anonymous.Transition).pResource,
        );
        up.list.Close().ok()?;
        let cmd: ID3D12CommandList = up.list.cast().ok()?;
        up.queue.ExecuteCommandLists(&[Some(cmd)]);
        up.fence_value += 1;
        let target = up.fence_value;
        up.queue.Signal(&up.fence, target).ok()?;
        if up.fence.GetCompletedValue() < target {
            up.fence.SetEventOnCompletion(target, up.event).ok()?;
            WaitForSingleObject(up.event, INFINITE);
        }
    }
    tracing::debug!(tw, th, bytes = total_bytes, "VRS: created foveated shading-rate image");
    Some(texture)
}

/// Applies VRS state on `list` when `target_key != 0`, or resets back to `1×1`
/// when `target_key == 0`. Returns the newly active key (`0` if cleared or
/// unavailable).
pub(crate) fn apply(list: &crate::host::HostList, target_key: u64) -> u64 {
    let m = mode();
    if m == Mode::Off {
        return 0;
    }
    let l = list.list7();
    if target_key == 0 {
        clear_with_mode(l, m);
        return 0;
    }
    match m {
        Mode::Off => 0,
        Mode::Tier1 => {
            // SAFETY: open graphics command list on a Tier 1+ VRS device.
            unsafe {
                l.RSSetShadingRate(D3D12_SHADING_RATE_1X2, None);
            }
            DRAWS_APPLIED.fetch_add(1, Relaxed);
            target_key
        }
        Mode::Tier2Foveated => {
            let w = (target_key >> 32) as u32;
            let h = (target_key & 0xFFFF_FFFF) as u32;
            let Some(img) = get_or_create_image(w, h) else {
                clear_with_mode(l, m);
                return 0;
            };
            // SAFETY: `img` is kept permanently alive in `IMAGES` in
            // `D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE` and matches `(w, h)`.
            unsafe {
                l.RSSetShadingRateImage(&img);
                l.RSSetShadingRate(D3D12_SHADING_RATE_1X1, Some(FOVEATED_COMBINERS.as_ptr()));
            }
            DRAWS_APPLIED.fetch_add(1, Relaxed);
            target_key
        }
    }
}

/// Resets `list` to `1×1` shading rate with no shading-rate image bound.
#[inline]
pub(crate) fn clear(list: &crate::host::HostList) {
    let m = mode();
    if m != Mode::Off {
        clear_with_mode(list.list7(), m);
    }
}

#[inline]
fn clear_with_mode(l: &ID3D12GraphicsCommandList7, m: Mode) {
    // SAFETY: open graphics command list on a VRS-capable device.
    unsafe {
        l.RSSetShadingRate(D3D12_SHADING_RATE_1X1, None);
        if m == Mode::Tier2Foveated {
            l.RSSetShadingRateImage(None);
        }
    }
}

/// Total number of VRS state activations recorded (diagnostics).
#[allow(dead_code)]
pub(crate) fn applied_count() -> u64 {
    DRAWS_APPLIED.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_requested_handles_all_variants() {
        assert_eq!(parse_requested(None), Requested::Auto);
        assert_eq!(parse_requested(Some("auto")), Requested::Auto);
        assert_eq!(parse_requested(Some("0")), Requested::Off);
        assert_eq!(parse_requested(Some("off")), Requested::Off);
        assert_eq!(parse_requested(Some("foveated")), Requested::Foveated);
        assert_eq!(parse_requested(Some("1")), Requested::Foveated);
        assert_eq!(parse_requested(Some("tier1")), Requested::Tier1);
    }

    #[test]
    fn auto_enables_foveated_only_on_4gb_tier2_cards() {
        let t2 = D3D12_VARIABLE_SHADING_RATE_TIER_2.0;
        let t1 = D3D12_VARIABLE_SHADING_RATE_TIER_1.0;
        // GTX 1650 (4 GB, Tier 2, 16x16 tiles): Auto -> Tier2Foveated
        assert_eq!(resolve_mode(Requested::Auto, t2, 16, 3935 << 20), Mode::Tier2Foveated);
        // RTX 5070 Ti (16 GB, Tier 2): Auto -> Off; explicit Foveated -> Tier2Foveated
        assert_eq!(resolve_mode(Requested::Auto, t2, 16, 15900 << 20), Mode::Off);
        assert_eq!(resolve_mode(Requested::Foveated, t2, 16, 15900 << 20), Mode::Tier2Foveated);
        // Explicit Off overrides Auto even on 4 GB
        assert_eq!(resolve_mode(Requested::Off, t2, 16, 3935 << 20), Mode::Off);
        // GTX 1060 / RX 5700 (no VRS): always Off
        assert_eq!(resolve_mode(Requested::Foveated, 0, 0, 3935 << 20), Mode::Off);
        // Tier-1-only GPU falls back gracefully from Foveated -> Tier1
        assert_eq!(resolve_mode(Requested::Foveated, t1, 0, 3935 << 20), Mode::Tier1);
    }

    #[test]
    fn foveated_tiles_keep_center_1x1_mid_1x2_outer_2x2_and_zero_4x4() {
        let tiles = build_foveated_tiles(80, 45);
        assert_eq!(tiles.len(), 80 * 45);
        let r1x1 = D3D12_SHADING_RATE_1X1.0 as u8;
        let r1x2 = D3D12_SHADING_RATE_1X2.0 as u8;
        let r2x2 = D3D12_SHADING_RATE_2X2.0 as u8;
        // Exact center tile must be 1x1
        assert_eq!(tiles[22 * 80 + 40], r1x1);
        // Corners must be 2x2
        assert_eq!(tiles[0], r2x2);
        assert_eq!(tiles[44 * 80 + 79], r2x2);
        // Mid ring must contain 1x2 tiles
        assert!(tiles.iter().any(|&v| v == r1x2));
        // Never emits 4x4 (0xA) or any rate other than 1x1 / 1x2 / 2x2
        assert!(tiles.iter().all(|&v| v == r1x1 || v == r1x2 || v == r2x2));
    }

    #[test]
    fn target_eligibility_excludes_cubemaps_small_targets_and_msaa() {
        assert!(eligible_target(1280, 720, 1));
        assert!(eligible_target(848, 480, 1));
        assert!(eligible_target(3840, 2160, 1));
        assert!(!eligible_target(1024, 1024, 1)); // square cubemap/shadow
        assert!(!eligible_target(256, 128, 1)); // tiny water reflection
        assert!(!eligible_target(1280, 720, 4)); // MSAA
    }
}
