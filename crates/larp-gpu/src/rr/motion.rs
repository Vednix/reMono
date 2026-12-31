//! Virtual mirror-image specular reflection motion vectors for DLSS Ray
//! Reconstruction (`GBuffer.SpecularMvec`, `RG16F` at render size).
//!
//! Computes motion vectors aligned with the reflected scene on smooth wet
//! asphalt, puddles, calm water, and painted metal using the decoded G-buffer
//! normals/roughness, hit distance, depth, title motion vectors, and the
//! current & previous frame camera transforms. Eliminates temporal smearing
//! and salt-and-pepper specular noise during camera motion.
//!
//! Default ON when Ray Reconstruction is active; opt out with
//! `LARP_REMONO_RR_SPEC_MV=0`.

use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::View;
use crate::host::{HostList, transition};

const HLSL: &str = include_str!("motion.hlsl");
const OUT_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16_FLOAT;
const GROUP: u32 = 8;
const VIEWS_PER_FRAME: usize = 5; // 4 SRVs + 1 UAV
const RING_SLOTS: usize = 16;

#[derive(Clone)]
struct Pipeline {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

struct Target {
    size: [u32; 2],
    tex: ID3D12Resource,
}

struct Ring {
    heap: ID3D12DescriptorHeap,
    tokens: [Arc<()>; RING_SLOTS],
    next: usize,
}

#[derive(Clone, Copy)]
struct PrevCamera {
    view: View,
    lens: [f32; 2],
    frame: u64,
}

static PIPELINE: OnceLock<Result<Pipeline, String>> = OnceLock::new();
static TARGET: Mutex<Option<Target>> = Mutex::new(None);
static RING: Mutex<Option<Ring>> = Mutex::new(None);
static PREV_CAM: Mutex<Option<PrevCamera>> = Mutex::new(None);

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::remono_enabled_by_default("LARP_REMONO_RR_SPEC_MV", None))
}

pub(super) fn reset_history() {
    *PREV_CAM.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub(super) fn release() {
    reset_history();
    *TARGET.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *RING.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn pipeline(device: &ID3D12Device) -> Result<&'static Pipeline, String> {
    PIPELINE
        .get_or_init(|| {
            let blob = crate::host::compile(HLSL, windows::core::s!("main"), windows::core::s!("cs_5_1"))
                .map_err(|e| format!("RR spec-mv HLSL compile failed: {e}"))?;
            // SAFETY: valid compiled CS 5.1 bytecode containing embedded [RootSignature].
            unsafe {
                let root: ID3D12RootSignature = device
                    .CreateRootSignature(0, &blob)
                    .map_err(|e| format!("RR spec-mv root signature failed: {e}"))?;
                let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: blob.as_ptr().cast(),
                        BytecodeLength: blob.len(),
                    },
                    ..Default::default()
                };
                let pso: ID3D12PipelineState = device
                    .CreateComputePipelineState(&desc)
                    .map_err(|e| format!("RR spec-mv PSO failed: {e}"))?;
                let _ = std::mem::ManuallyDrop::into_inner(desc.pRootSignature);
                Ok(Pipeline { root, pso })
            }
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn ensure_target(device: &ID3D12Device, size: [u32; 2]) -> Result<ID3D12Resource, String> {
    let mut guard = TARGET.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = guard.as_ref()
        && t.size == size
    {
        return Ok(t.tex.clone());
    }
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: OUT_FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap_props = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut tex: Option<ID3D12Resource> = None;
    // SAFETY: plain committed default-heap texture creation, resting in NON_PIXEL_SHADER_RESOURCE.
    unsafe {
        device
            .CreateCommittedResource(
                &heap_props,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                None,
                &mut tex,
            )
            .map_err(|e| format!("RR spec-mv target failed: {e}"))?;
    }
    let tex = tex.ok_or_else(|| "RR spec-mv target returned null".to_owned())?;
    crate::hostmem::committed(crate::hostmem::Pool::RayReconstruction, &heap_props, &tex);
    crate::host::name(&tex, || format!("RR specular motion {}x{}", size[0], size[1]));
    *guard = Some(Target { size, tex: tex.clone() });
    Ok(tex)
}

fn next_heap_slot(device: &ID3D12Device) -> Result<(ID3D12DescriptorHeap, usize, Arc<()>), String> {
    let mut guard = RING.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: (RING_SLOTS * VIEWS_PER_FRAME) as u32,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            ..Default::default()
        };
        // SAFETY: plain shader-visible descriptor heap creation.
        let heap: ID3D12DescriptorHeap = unsafe { device.CreateDescriptorHeap(&desc) }
            .map_err(|e| format!("RR spec-mv heap failed: {e}"))?;
        let tokens = std::array::from_fn(|_| Arc::new(()));
        *guard = Some(Ring { heap, tokens, next: 0 });
    }
    let ring = guard.as_mut().unwrap();
    // Prefer the first ring slot whose prior GPU submission has retired (`strong_count == 1`).
    for i in 0..RING_SLOTS {
        let idx = (ring.next + i) % RING_SLOTS;
        if Arc::strong_count(&ring.tokens[idx]) == 1 {
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            ring.next = (idx + 1) % RING_SLOTS;
            return Ok((ring.heap.clone(), idx, ring.tokens[idx].clone()));
        }
    }
    Err("RR spec-mv descriptor ring saturated (all 16 slots in flight)".to_owned())
}

fn depth_srv_format(fmt: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match fmt {
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_FLOAT => Some(DXGI_FORMAT_R32_FLOAT),
        DXGI_FORMAT_D32_FLOAT_S8X24_UINT
        | DXGI_FORMAT_R32G8X24_TYPELESS
        | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS => Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS),
        DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT | DXGI_FORMAT_R24_UNORM_X8_TYPELESS => {
            Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS)
        }
        DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_UNORM => Some(DXGI_FORMAT_R16_UNORM),
        _ => None,
    }
}

fn vector_srv_format(fmt: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match fmt {
        DXGI_FORMAT_R16G16_TYPELESS | DXGI_FORMAT_R16G16_FLOAT => Some(DXGI_FORMAT_R16G16_FLOAT),
        DXGI_FORMAT_R32G32_TYPELESS | DXGI_FORMAT_R32G32_FLOAT => Some(DXGI_FORMAT_R32G32_FLOAT),
        _ => None,
    }
}

/// Computes `3x4` transform mapping points in `now`'s view space (`[vx, vy, vz, inv_z]`)
/// into `prev`'s view space using camera-relative translation (avoids float32 precision
/// loss on multi-kilometre worlds).
pub(super) fn rel_to_prev(prev: &View, now: &View) -> [[f32; 4]; 3] {
    let tw_now = now.view_to_world;
    let tw_prev = prev.view_to_world;
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let of = |k: usize| {
                if j == 3 {
                    now.position[k] - prev.position[k]
                } else {
                    tw_now[j][k]
                }
            };
            (0..3).map(|k| tw_prev[i][k] * of(k)).sum::<f32>()
        })
    })
}

fn build_constants(
    size: [u32; 2],
    to_pixels: [f32; 2],
    planes: [f32; 2],
    depth_inverted: bool,
    now: Option<(View, [f32; 2])>,
    prev: Option<PrevCamera>,
) -> [u32; 24] {
    let mut words = [0u32; 24];
    words[0] = size[0];
    words[1] = size[1];
    let mut flags = if depth_inverted { 2u32 } else { 0u32 };
    let to_px = to_pixels.map(|v| if v.is_finite() && v != 0.0 { v } else { 1.0 });
    words[4] = to_px[0].to_bits();
    words[5] = to_px[1].to_bits();
    words[6] = planes[0].to_bits();
    words[7] = planes[1].to_bits();
    if let (Some((cur, lens_cur)), Some(p)) = (now, prev) {
        flags |= 1u32;
        words[8] = lens_cur[0].to_bits();
        words[9] = lens_cur[1].to_bits();
        words[10] = p.lens[0].to_bits();
        words[11] = p.lens[1].to_bits();
        let rows = rel_to_prev(&p.view, &cur);
        let mut idx = 12;
        for row in rows {
            for v in row {
                words[idx] = v.to_bits();
                idx += 1;
            }
        }
    }
    words[2] = flags;
    words
}

/// Computes virtual mirror-image specular motion vectors when `normals`, `hit`,
/// `depth`, and title `vectors` are available. Returns `None` cleanly on any
/// missing input or unsupported format (letting RR fall back to default behavior).
#[allow(clippy::too_many_arguments)]
pub(super) fn record(
    list: &HostList,
    size: [u32; 2],
    normals: &ID3D12Resource,
    hit: &ID3D12Resource,
    depth: Option<&ID3D12Resource>,
    vectors: Option<&ID3D12Resource>,
    to_pixels: [f32; 2],
    planes: [f32; 2],
    fov_y: f32,
    depth_inverted: bool,
    view: Option<View>,
    frame: u64,
) -> Option<ID3D12Resource> {
    if !enabled() {
        return None;
    }
    let (Some(depth), Some(vectors)) = (depth, vectors) else {
        return None;
    };
    let (depth_fmt, mv_fmt, hit_fmt) = unsafe {
        let dd = depth.GetDesc();
        let vd = vectors.GetDesc();
        let hd = hit.GetDesc();
        if dd.Width < u64::from(size[0])
            || dd.Height < size[1]
            || vd.Width < u64::from(size[0])
            || vd.Height < size[1]
            || hd.Width < u64::from(size[0])
            || hd.Height < size[1]
        {
            return None;
        }
        let Some(df) = depth_srv_format(dd.Format) else {
            static SKIP_D: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SKIP_D.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::info!(format = dd.Format.0, "RR spec-mv skipped: unsupported depth format");
            }
            return None;
        };
        let Some(mf) = vector_srv_format(vd.Format) else {
            static SKIP_M: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SKIP_M.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::info!(format = vd.Format.0, "RR spec-mv skipped: unsupported motion-vector format");
            }
            return None;
        };
        (df, mf, hd.Format)
    };
    let host = crate::host::host()?;
    let pipe = pipeline(&host.device).ok()?;
    let out = ensure_target(&host.device, size).ok()?;
    let (heap, slot, slot_token) = next_heap_slot(&host.device).ok()?;

    let aspect = (size[0] as f32 / size[1].max(1) as f32).max(0.1);
    let cur_lens = view.and_then(|v| {
        if v.scale[0] > 0.0 && v.scale[1] > 0.0 {
            Some(v.scale)
        } else if fov_y.is_finite() && fov_y > 0.01 && fov_y < std::f32::consts::PI {
            let sy = 1.0 / (fov_y * 0.5).tan();
            Some([sy / aspect, sy])
        } else {
            None
        }
    });
    let now_cam = view.zip(cur_lens);
    let prev_cam = {
        let mut guard = PREV_CAM.lock().unwrap_or_else(|e| e.into_inner());
        let valid_prev = guard.filter(|p| frame > p.frame && frame - p.frame <= 4);
        if let Some((v, lens)) = now_cam {
            *guard = Some(PrevCamera { view: v, lens, frame });
        } else {
            *guard = None;
        }
        valid_prev
    };

    let words = build_constants(size, to_pixels, planes, depth_inverted, now_cam, prev_cam);
    let srv = |format: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV {
                MipLevels: 1,
                ..Default::default()
            },
        },
    };
    let table = unsafe {
        let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let offset = slot * VIEWS_PER_FRAME * step;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart().ptr + offset;
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + i * step };
        host.device.CreateShaderResourceView(normals, Some(&srv(DXGI_FORMAT_R16G16B16A16_FLOAT)), at(0));
        host.device.CreateShaderResourceView(depth, Some(&srv(depth_fmt)), at(1));
        host.device.CreateShaderResourceView(vectors, Some(&srv(mv_fmt)), at(2));
        host.device.CreateShaderResourceView(hit, Some(&srv(hit_fmt)), at(3));
        let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: OUT_FORMAT,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV::default(),
            },
        };
        host.device.CreateUnorderedAccessView(&out, None, Some(&uav), at(4));
        D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: heap.GetGPUDescriptorHandleForHeapStart().ptr + offset as u64,
        }
    };

    list.keep(normals);
    list.keep(depth);
    list.keep(vectors);
    list.keep(hit);
    list.keep(&out);
    list.keep(&heap);
    list.hold(Box::new(slot_token));
    list.note_gpu_work();

    // `out` rests in NON_PIXEL_SHADER_RESOURCE; transition to UAV -> dispatch -> NON_PIXEL_SHADER_RESOURCE.
    unsafe {
        list.list().ResourceBarrier(&[transition(
            &out,
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        )]);
        list.list().SetDescriptorHeaps(&[Some(heap)]);
        list.list().SetComputeRootSignature(&pipe.root);
        list.list().SetPipelineState(&pipe.pso);
        list.list().SetComputeRoot32BitConstants(0, 24, words.as_ptr().cast(), 0);
        list.list().SetComputeRootDescriptorTable(1, table);
        list.list().Dispatch(size[0].div_ceil(GROUP), size[1].div_ceil(GROUP), 1);
        list.list().ResourceBarrier(&[transition(
            &out,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
        )]);
    }
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::info!(
            size = format_args!("{}x{}", size[0], size[1]),
            "Ray Reconstruction: specular reflection motion vectors active (LARP_REMONO_RR_SPEC_MV)"
        );
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_hlsl_compiles_under_fxc_cs51() {
        let code = crate::host::compile(HLSL, windows::core::s!("main"), windows::core::s!("cs_5_1"))
            .expect("rr/motion.hlsl must compile cleanly under FXC cs_5_1");
        assert!(!code.is_empty());
    }

    #[test]
    fn relative_camera_transform_identity_matches_zero_translation() {
        let id = View {
            world_to_view: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            view_to_world: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            position: [120.0, 45.0, 3.0],
            scale: [1.2, 2.1],
        };
        let rows = rel_to_prev(&id, &id);
        assert_eq!(rows[0], [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(rows[1], [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(rows[2], [0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn depth_srv_format_supports_depth32_stencil_and_typeless_variants() {
        assert_eq!(depth_srv_format(DXGI_FORMAT_D32_FLOAT), Some(DXGI_FORMAT_R32_FLOAT));
        assert_eq!(depth_srv_format(DXGI_FORMAT_R32_TYPELESS), Some(DXGI_FORMAT_R32_FLOAT));
        assert_eq!(
            depth_srv_format(DXGI_FORMAT_D32_FLOAT_S8X24_UINT),
            Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS)
        );
        assert_eq!(
            depth_srv_format(DXGI_FORMAT_R32G8X24_TYPELESS),
            Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS)
        );
        assert_eq!(
            depth_srv_format(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS),
            Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS)
        );
        assert_eq!(
            depth_srv_format(DXGI_FORMAT_D24_UNORM_S8_UINT),
            Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS)
        );
        assert_eq!(depth_srv_format(DXGI_FORMAT_R8G8B8A8_UNORM), None);
    }
}
