//! Compute pass that converts the title's G-buffer targets into the linear guides
//! expected by DLSS Ray Reconstruction (`NVSDK_NGX_Feature_SuperSamplingDenoising`):
//! - Diffuse albedo (`RGBA16F`, linearized via sRGB SRV when the backing is typeless)
//! - Specular albedo (`RGBA16F`, integrated with `EnvBRDFApprox2` from F0 and N·V)
//! - Normals + packed roughness (`RGBA16F`, `oct24` decoded + normalized, `1 - gloss`)
//! - Optional hit distance (`R16F`, resampled from half-res reflection hit distance)

use std::sync::{Arc, Mutex, OnceLock};

use smallvec::SmallVec;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{Map, Normals, Roughness, Specular};
use crate::barriers::{Texture, record_textures, srv_to_uav_around};
use crate::host::HostList;

pub(super) const NOV: f32 = 0.5;
pub(super) const UNWRITTEN: f32 = 0.5;
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
const HIT_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16_FLOAT;
const REACTIVE_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8_UNORM;
const GROUP: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Kinds {
    pub oct24: bool,
    pub rough_channel: u32,
    pub gloss: bool,
    pub specular: u32,
}

impl Kinds {
    pub(super) fn of(map: &Map) -> Kinds {
        Kinds {
            oct24: map.normals_kind == Normals::Oct24,
            rough_channel: if map.roughness == Roughness::Packed { 3 } else { 0 },
            gloss: matches!(map.roughness, Roughness::Gloss(_)),
            specular: match map.specular_kind {
                Specular::Albedo => 0,
                Specular::F0 => 1,
                Specular::F0Squared => 2,
            },
        }
    }

    fn defines(&self) -> String {
        format!(
            "#define OCT24 {}\n#define ROUGH_CHANNEL {}\n#define GLOSS {}\n#define SPECULAR {}\n#define UNWRITTEN {:?}\n",
            u32::from(self.oct24),
            self.rough_channel,
            u32::from(self.gloss),
            self.specular,
            UNWRITTEN
        )
    }
}

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=24, b0), DescriptorTable(SRV(t0, numDescriptors=8), UAV(u0, numDescriptors=5))"
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    float nov;
    uint camera;
    float3 right;
    float scale_x;
    float3 up;
    float scale_y;
    float3 back;
    uint flags;
    float near_plane;
    float far_plane;
    float toksvig_strength;
    uint hit_filled_w;
    uint hit_filled_h;
    uint water_filled_w;
    uint water_filled_h;
    uint _pad0;
};
Texture2D<float4> albedo_in : register(t0);
Texture2D<float4> normals_in : register(t1);
Texture2D<float4> rough_in : register(t2);
Texture2D<float4> specular_in : register(t3);
Texture2D<float4> hit_in : register(t4);
Texture2D<float4> color_in : register(t5);
Texture2D<float> depth_in : register(t6);
Texture2D<float4> water_hit_in : register(t7);
RWTexture2D<float4> albedo_out : register(u0);
RWTexture2D<float4> specular_out : register(u1);
RWTexture2D<float4> normals_out : register(u2);
RWTexture2D<float> hit_out : register(u3);
RWTexture2D<unorm float> reactive_out : register(u4);

float3 oct24(float3 gba) {
    uint3 b = (uint3)round(saturate(gba) * 255.0);
    uint p = b.x | (b.y << 8) | (b.z << 16);
    float2 e = float2((float)(p & 0xfff), (float)((p >> 12) & 0xfff)) / 2047.5 - 1.0;
    float3 n = float3(e, 1.0 - abs(e.x) - abs(e.y));
    float t = saturate(-n.z);
    n.x -= n.x >= 0.0 ? t : -t;
    n.y -= n.y >= 0.0 ? t : -t;
    return n;
}

float3 decode_normal(float4 normal_texel) {
#if OCT24
    float3 n = oct24(normal_texel.gba);
#else
    float3 n = normal_texel.rgb;
#endif
    float length_squared = dot(n, n);
    return length_squared > 1e-12 ? n * rsqrt(length_squared) : float3(0.0, 0.0, 1.0);
}

float decode_roughness(int2 p) {
    float r = saturate(rough_in.Load(int3(p, 0))[ROUGH_CHANNEL]);
#if GLOSS
    r = 1.0 - r;
#endif
    return r;
}

float linear_depth(float d) {
    float rz = (flags & 8u) != 0u ? d : 1.0 - d;
    if (!(rz > 1e-6) || !isfinite(rz)) {
        return 0.0;
    }
    return (near_plane * far_plane) / (near_plane + rz * (far_plane - near_plane));
}

float3 eye_ray(int2 p) {
    float2 ndc = float2(((float)p.x + 0.5) / width * 2.0 - 1.0, 1.0 - ((float)p.y + 0.5) / height * 2.0);
    return ndc.x / scale_x * right + ndc.y / scale_y * up - back;
}

// Plane-aware Toksvig normal-variance roughness broadening: suppresses
// sub-pixel micro-normal specular shimmer on glossy floors, roads, and paint
// under Ray Reconstruction while fading out above roughness 0.45..0.65.
void toksvig(int2 p, float z, inout float3 n, inout float roughness) {
    static const int2 around[8] = {
        int2(-1, 0), int2(1, 0), int2(0, -1), int2(0, 1),
        int2(-1, -1), int2(1, -1), int2(-1, 1), int2(1, 1)
    };
    float3 ray = eye_ray(p);
    float3 centre = z * ray;
    float tolerance = max(0.025, 0.015 * z);
    float3 delta_n = 0.0;
    float total = 2.0;
    [unroll] for (uint i = 0u; i < 8u; ++i) {
        int2 q = p + around[i];
        if (q.x < 0 || q.y < 0 || q.x >= (int)width || q.y >= (int)height) {
            continue;
        }
        float other_z = linear_depth(depth_in.Load(int3(q, 0)));
        float4 other_t = normals_in.Load(int3(q, 0));
        if (!(other_z > 0.0) || !all(isfinite(other_t)) || !any(other_t)) {
            continue;
        }
        float3 other = other_z * eye_ray(q);
        float on_plane = saturate(1.0 - abs(dot(n, other - centre)) / tolerance);
        float3 other_n = decode_normal(other_t);
        float other_r = decode_roughness(q);
        float facing = saturate((dot(n, other_n) - 0.72) / 0.28);
        float material = saturate((0.25 - abs(other_r - roughness)) / 0.18);
        float weight = on_plane * facing * material * (i < 4u ? 1.0 : 0.70710678);
        delta_n += weight * (other_n - n);
        total += weight;
    }
    if (!any(delta_n != 0.0)) {
        return;
    }
    float3 mean = n + delta_n / total;
    float len = length(mean);
    float3 axis = mean / max(len, 1e-4);
    float variance = saturate((1.0 - len) / max(len, 0.25));
    float broadened = sqrt(saturate(roughness * roughness + 0.15 * max(variance - 0.01, 0.0)));
    float grazing = saturate((0.85 - abs(dot(axis, normalize(ray)))) / 0.55);
    float amount = toksvig_strength * saturate((0.65 - roughness) / 0.20)
        * max(0.96 * grazing, 0.85 * saturate(14.0 * variance));
    if ((flags & 128u) != 0u) {
        // Real reflection hit distance + specular MVs are active: keep gentle
        // normal AA on mirror-smooth wet surfaces (<0.18 roughness) without
        // frosting crisp puddle/asphalt reflections, while keeping full
        // protection on glossy wood/satin floors (>=0.22).
        amount *= lerp(0.22, 1.0, saturate((roughness - 0.06) / 0.16));
    }
    n = normalize(lerp(n, axis, amount));
    roughness = lerp(roughness, max(roughness, broadened), amount);
}

static const float FAR_HIT = 65504.0;

float decode_scene_hit(float raw) {
    if (!isfinite(raw)) {
        return 0.0;
    }
    float d = (flags & 16u) != 0u ? abs(raw) : max(raw, 0.0);
    if (d >= 9999.0) {
        return FAR_HIT;
    }
    return min(d, FAR_HIT);
}

float decode_water_hit(float raw) {
    if (!isfinite(raw)) {
        return 0.0;
    }
    if (raw < 0.0) {
        return FAR_HIT;
    }
    return min(raw, FAR_HIT);
}

float sample_scene_hit(uint2 pixel) {
    uint2 hit_size;
    hit_in.GetDimensions(hit_size.x, hit_size.y);
    uint2 active_size = (hit_filled_w > 0u && hit_filled_h > 0u)
        ? min(uint2(hit_filled_w, hit_filled_h), hit_size)
        : hit_size;
    uint2 base = min(pixel * active_size / uint2(width, height), active_size - 1u);
    float d = decode_scene_hit(hit_in[base].r);
    if (d > 0.0 || (flags & 16u) == 0u) {
        return d;
    }
    // Sparse half-res / checkerboard hole repair: prefer nearest finite hit over sky miss.
    float best = 0.0;
    [unroll] for (int dy = -1; dy <= 1; ++dy) {
        [unroll] for (int dx = -1; dx <= 1; ++dx) {
            if (dx == 0 && dy == 0) {
                continue;
            }
            int2 q = int2(base) + int2(dx, dy);
            if (q.x < 0 || q.y < 0 || q.x >= (int)active_size.x || q.y >= (int)active_size.y) {
                continue;
            }
            float qd = decode_scene_hit(hit_in[uint2(q)].r);
            if (qd > 0.0) {
                if (best == 0.0 || (qd < FAR_HIT && (best >= FAR_HIT || qd < best))) {
                    best = qd;
                }
            }
        }
    }
    return best;
}

float sample_water_hit(uint2 pixel) {
    uint2 w_size;
    water_hit_in.GetDimensions(w_size.x, w_size.y);
    uint2 active_size = (water_filled_w > 0u && water_filled_h > 0u)
        ? min(uint2(water_filled_w, water_filled_h), w_size)
        : w_size;
    uint2 base = min(pixel * active_size / uint2(width, height), active_size - 1u);
    float d = decode_water_hit(water_hit_in[base].r);
    if (d > 0.0) {
        return d;
    }
    float best = 0.0;
    [unroll] for (int dy = -1; dy <= 1; ++dy) {
        [unroll] for (int dx = -1; dx <= 1; ++dx) {
            if (dx == 0 && dy == 0) {
                continue;
            }
            int2 q = int2(base) + int2(dx, dy);
            if (q.x < 0 || q.y < 0 || q.x >= (int)active_size.x || q.y >= (int)active_size.y) {
                continue;
            }
            float qd = decode_water_hit(water_hit_in[uint2(q)].r);
            if (qd > 0.0) {
                if (best == 0.0 || (qd < FAR_HIT && (best >= FAR_HIT || qd < best))) {
                    best = qd;
                }
            }
        }
    }
    return best;
}

float safe_luma(int2 q) {
    q = clamp(q, int2(0, 0), int2((int)width - 1, (int)height - 1));
    float3 c = color_in[uint2(q)].rgb;
    float3 safe = all(isfinite(c)) ? max(c, 0.0) : float3(0.0, 0.0, 0.0);
    return dot(safe, float3(0.2126, 0.7152, 0.0722));
}

float3 EnvBRDFApprox2(float3 SpecularColor, float alpha, float NoV) {
    NoV = saturate(abs(NoV));
    float4 X;
    X.x = 1.f;
    X.y = NoV;
    X.z = NoV * NoV;
    X.w = NoV * X.z;
    float4 Y;
    Y.x = 1.f;
    Y.y = alpha;
    Y.z = alpha * alpha;
    Y.w = alpha * Y.z;
    float2x2 M1 = float2x2(0.99044f, -1.28514f, 1.29678f, -0.755907f);
    float3x3 M2 = float3x3(1.f, 2.92338f, 59.4188f, 20.3225f, -27.0302f, 222.592f, 121.563f, 626.13f, 316.627f);
    float2x2 M3 = float2x2(0.0365463f, 3.32707f, 9.0632f, -9.04756f);
    float3x3 M4 = float3x3(1.f, 3.59685f, -1.36772f, 9.04401f, -16.3174f, 9.22949f, 5.56589f, 19.7886f, -20.2123f);
    float bias = dot(mul(M1, X.xy), Y.xy) * rcp(dot(mul(M2, X.xyw), Y.xyw));
    float scale = dot(mul(M3, X.xy), Y.xy) * rcp(dot(mul(M4, X.xzw), Y.xyw));
    bias *= saturate(SpecularColor.g * 50);
    return mad(SpecularColor, max(0, scale), max(0, bias));
}

[RootSignature(RS)]
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= width || id.y >= height) {
        return;
    }
    if ((flags & 1u) != 0u) {
        float d = (flags & 256u) != 0u ? sample_scene_hit(id.xy) : 0.0;
        if ((flags & 32u) != 0u) {
            float wd = sample_water_hit(id.xy);
            if (wd > 0.0 && (d <= 0.0 || (wd < FAR_HIT && d >= FAR_HIT))) {
                d = wd;
            }
        }
        hit_out[id.xy] = d;
    }
    if ((flags & 2u) != 0u) {
        float luma = safe_luma(int2(id.xy));
        float react = 0.0;
        if (luma > 4.0) {
            if ((flags & 64u) != 0u) {
                // Spatial contrast guard: flag isolated firefly sparks while keeping
                // temporal history intact across broad sunlit roads & bright puddles.
                int2 p = int2(id.xy);
                float n_mean = 0.25 * (
                    safe_luma(p + int2(-1, 0)) + safe_luma(p + int2(1, 0))
                    + safe_luma(p + int2(0, -1)) + safe_luma(p + int2(0, 1))
                );
                if (luma > max(n_mean * 2.5, 2.0)) {
                    react = saturate((luma - 4.0) / 12.0) * 0.85;
                }
            } else {
                react = saturate((luma - 4.0) / 12.0) * 0.85;
            }
        }
        reactive_out[id.xy] = react;
    }
    float4 normal_texel = normals_in[id.xy];
    float3 albedo_raw = albedo_in[id.xy].rgb;
    float3 specular_raw = specular_in[id.xy].rgb;
    float3 albedo = all(isfinite(albedo_raw)) ? max(albedo_raw, 0.0) : float3(0.0, 0.0, 0.0);
    float3 specular = all(isfinite(specular_raw)) ? max(specular_raw, 0.0) : float3(0.0, 0.0, 0.0);
    if (!any(normal_texel.rgb) && !any(albedo) && !any(specular)) {
        albedo_out[id.xy] = float4(UNWRITTEN, UNWRITTEN, UNWRITTEN, 1.0);
        specular_out[id.xy] = float4(0.0, 0.0, 0.0, 1.0);
        normals_out[id.xy] = float4(0.0, 0.0, 0.0, 0.0);
        return;
    }
    float3 n = decode_normal(normal_texel);
    float roughness = decode_roughness(int2(id.xy));
    if ((flags & 4u) != 0u && roughness < 0.65) {
        float z = linear_depth(depth_in.Load(int3(id.xy, 0)));
        if (z > 0.0) {
            toksvig(int2(id.xy), z, n, roughness);
        }
    }
#if SPECULAR == 2
    float3 x2 = specular * specular;
    specular = x2 * (2.0 - x2);
#endif
    float n_dot_v = nov;
    if (camera != 0) {
        float3 ray = normalize(eye_ray(int2(id.xy)));
        n_dot_v = dot(n, -ray);
    }
#if SPECULAR != 0
    specular = EnvBRDFApprox2(specular, roughness * roughness, n_dot_v);
    specular = all(isfinite(specular)) ? max(specular, 0.0) : float3(0.0, 0.0, 0.0);
#endif
    albedo_out[id.xy] = float4(albedo, 1.0);
    specular_out[id.xy] = float4(specular, 1.0);
    normals_out[id.xy] = float4(n, roughness);
}
"#;

struct Made {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

unsafe impl Send for Made {}
unsafe impl Sync for Made {}

impl Made {
    fn new(device: &ID3D12Device, kinds: Kinds) -> Result<Made, String> {
        let source = format!("{}{SOURCE}", kinds.defines());
        let code = crate::host::compile(&source, windows::core::s!("main"), windows::core::s!("cs_5_1"))
            .map_err(|e| format!("HLSL compile: {e}"))?;
        // SAFETY: valid compiled DXBC blob containing `[RootSignature(RS)]`.
        unsafe {
            let root: ID3D12RootSignature = device
                .CreateRootSignature(0, &code)
                .map_err(|e| format!("CreateRootSignature: {e}"))?;
            let pso: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                })
                .map_err(|e| format!("CreateComputePipelineState: {e}"))?;
            Ok(Made { root, pso })
        }
    }
}

fn made(device: &ID3D12Device, kinds: Kinds) -> Result<&'static Made, String> {
    static MADE: OnceLock<Result<(Kinds, Made), String>> = OnceLock::new();
    let entry = MADE.get_or_init(|| {
        let res = Made::new(device, kinds).map(|m| (kinds, m));
        match &res {
            Ok(_) => tracing::info!(?kinds, "Ray Reconstruction: G-buffer conversion pass ready"),
            Err(why) => tracing::warn!("Ray Reconstruction: conversion pass failed: {why}"),
        }
        res
    });
    match entry {
        Ok((k, m)) if *k == kinds => Ok(m),
        Ok((k, _)) => Err(format!("compiled for {k:?}, asked for {kinds:?}")),
        Err(why) => Err(why.clone()),
    }
}

pub(super) struct Input<'a> {
    pub texture: &'a ID3D12Resource,
    pub view_format: u32,
}

pub(super) fn view_format(input: &Input<'_>) -> DXGI_FORMAT {
    // SAFETY: live D3D12 resource.
    let own = unsafe { input.texture.GetDesc() }.Format;
    if super::typeless(own.0 as u32) { DXGI_FORMAT(input.view_format as i32) } else { own }
}

/// The views of one conversion: the eight inputs' (`t0..t7`) and the five outputs' (`u0..u4`).
const VIEWS: u32 = 13;
/// The slots of views the ring starts with: a slot is taken each
/// conversion and free again once the list that named it has run, so a
/// slot per frame the card may still be on, with room to spare.
const RING_SLOTS: usize = 6;
/// The most slots a ring grows to; past it a conversion's views take a
/// heap of their own, as each frame's did before the ring.
const RING_MOST: usize = 48;

/// A shader-visible heap of views kept for the run, in slots of [`VIEWS`]:
/// a slot's token is held by the list that names its views
/// ([`HostList::hold`]) until the list has run and is reset, so a slot whose
/// token the ring alone holds is read by nothing on the card and may be
/// written again.
struct Ring<H> {
    heap: H,
    tokens: Vec<Arc<()>>,
    next: usize,
}

impl<H> Ring<H> {
    fn new(heap: H, slots: usize) -> Ring<H> {
        Ring { heap, tokens: (0..slots).map(|_| Arc::new(())).collect(), next: 0 }
    }

    /// The next slot no list holds, in turn from the one after the last
    /// taken, with its token.
    fn take(&mut self) -> Option<(usize, Arc<()>)> {
        let len = self.tokens.len();
        let slot = (0..len).map(|i| (self.next + i) % len).find(|&s| Arc::strong_count(&self.tokens[s]) == 1)?;
        // The list's release of the token (after its run) before our
        // writes to the slot's views.
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
        self.next = (slot + 1) % len;
        Some((slot, self.tokens[slot].clone()))
    }
}

/// The descriptors of a ring of `slots` slots.
fn ring_descriptors(slots: usize) -> u32 {
    VIEWS * slots as u32
}

/// Where slot `slot`'s views start in the heap, for descriptors `step`
/// bytes apart.
fn slot_offset(slot: usize, step: usize) -> usize {
    slot * VIEWS as usize * step
}

/// A slot of `ring`: its heap, its index and its token. With every slot
/// held the ring grows to twice its slots in a new heap made by `make`
/// (the lists holding the old heap's slots keep that heap alive); `None`
/// past [`RING_MOST`].
fn ring_slot<H: Clone, E>(
    ring: &mut Option<Ring<H>>,
    make: impl FnOnce(usize) -> Result<H, E>,
) -> Result<Option<(H, usize, Arc<()>)>, E> {
    if let Some(r) = ring.as_mut()
        && let Some((slot, token)) = r.take()
    {
        return Ok(Some((r.heap.clone(), slot, token)));
    }
    let slots = ring.as_ref().map_or(RING_SLOTS, |r| r.tokens.len() * 2);
    if slots > RING_MOST {
        return Ok(None);
    }
    let r = ring.insert(Ring::new(make(slots)?, slots));
    Ok(r.take().map(|(slot, token)| (r.heap.clone(), slot, token)))
}

struct HeldRing(Option<Ring<ID3D12DescriptorHeap>>);
// SAFETY: a D3D12 descriptor heap is free-threaded; reached under `RING`'s lock.
unsafe impl Send for HeldRing {}
static RING: Mutex<HeldRing> = Mutex::new(HeldRing(None));

fn view_heap(device: &ID3D12Device, descriptors: u32) -> windows::core::Result<ID3D12DescriptorHeap> {
    // SAFETY: plain creation of a shader-visible heap.
    unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: descriptors,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            ..Default::default()
        })
    }
}

/// The heap and slot this conversion writes its views to: a slot of the
/// ring, held by `list` until it has run.
fn views_slot(list: &HostList, device: &ID3D12Device) -> windows::core::Result<(ID3D12DescriptorHeap, usize)> {
    let mut ring = RING.lock().unwrap_or_else(|e| e.into_inner());
    let mut grown = None;
    let taken = ring_slot(&mut ring.0, |slots| {
        grown = Some(slots);
        view_heap(device, ring_descriptors(slots))
    })?;
    if let Some(slots) = grown {
        tracing::info!(slots, "Ray Reconstruction: a ring of {} guide views made", ring_descriptors(slots));
    }
    if let Some((heap, slot, token)) = taken {
        list.hold(Box::new(token));
        return Ok((heap, slot));
    }
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::warn!("Ray Reconstruction: all {RING_MOST} guide view slots are held by lists; a heap of their own (said once)");
    }
    Ok((view_heap(device, VIEWS)?, 0))
}

/// The conversion's outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Guide {
    Albedo,
    Specular,
    Normals,
    Hit,
    Reactive,
}

impl Guide {
    fn format(self) -> DXGI_FORMAT {
        match self {
            Guide::Albedo | Guide::Specular | Guide::Normals => FORMAT,
            Guide::Hit => HIT_FORMAT,
            Guide::Reactive => REACTIVE_FORMAT,
        }
    }
}

/// The targets made for one render size: the three guides always, the hit
/// distance and the reactive mask from the first frame that has their
/// input, then kept while the size holds (an input that comes and goes
/// makes nothing again).
struct Targets<T> {
    size: [u32; 2],
    guides: [T; 3],
    hit: Option<T>,
    reactive: Option<T>,
}

/// A conversion's outputs: the hit distance and the reactive mask only
/// where their input is.
pub(super) struct Outputs<T = ID3D12Resource> {
    pub albedo: T,
    pub specular: T,
    pub normals: T,
    pub hit: Option<T>,
    pub reactive: Option<T>,
}

/// This frame's targets from `held`, made with `make` where the size
/// changed or an output `want`ed (hit distance, reactive mask) has none.
fn fill<T: Clone, E>(
    held: &mut Option<Targets<T>>,
    size: [u32; 2],
    want: [bool; 2],
    mut make: impl FnMut(Guide) -> Result<T, E>,
) -> Result<Outputs<T>, E> {
    // The old size's go first: the card need not hold both sizes at once.
    let t = match held.take().filter(|t| t.size == size) {
        Some(t) => held.insert(t),
        None => {
            let guides = [make(Guide::Albedo)?, make(Guide::Specular)?, make(Guide::Normals)?];
            held.insert(Targets { size, guides, hit: None, reactive: None })
        }
    };
    if want[0] && t.hit.is_none() {
        t.hit = Some(make(Guide::Hit)?);
    }
    if want[1] && t.reactive.is_none() {
        t.reactive = Some(make(Guide::Reactive)?);
    }
    let [albedo, specular, normals] = t.guides.clone();
    Ok(Outputs {
        albedo,
        specular,
        normals,
        hit: t.hit.clone().filter(|_| want[0]),
        reactive: t.reactive.clone().filter(|_| want[1]),
    })
}

struct HeldTargets(Option<Targets<ID3D12Resource>>);
// SAFETY: D3D12 resources are free-threaded; reached under `TARGETS`' lock.
unsafe impl Send for HeldTargets {}
static TARGETS: Mutex<HeldTargets> = Mutex::new(HeldTargets(None));

pub(super) fn release_targets() {
    let targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner()).0.take();
    drop(targets);
    // Lists that still name the ring's heap keep it.
    let ring = RING.lock().unwrap_or_else(|e| e.into_inner()).0.take();
    drop(ring);
}

const DEFAULT_HEAP: D3D12_HEAP_PROPERTIES = D3D12_HEAP_PROPERTIES {
    Type: D3D12_HEAP_TYPE_DEFAULT,
    CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
    MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
    CreationNodeMask: 0,
    VisibleNodeMask: 0,
};

/// A guide texture, counted in the memory account until it is destroyed.
fn create_texture(device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT) -> windows::core::Result<ID3D12Resource> {
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: committed texture created in `D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE` (`LAYOUT_SHADER_RESOURCE`).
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
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            },
            D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE,
            None,
            &mut texture,
        )?;
    }
    let texture = texture.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    crate::hostmem::committed(crate::hostmem::Pool::RayReconstruction, &DEFAULT_HEAP, &texture);
    Ok(texture)
}

fn targets(device: &ID3D12Device, size: [u32; 2], want: [bool; 2]) -> Result<Outputs, String> {
    let mut held = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    fill(&mut held.0, size, want, |guide| {
        let made = create_texture(device, size, guide.format());
        if made.is_ok() {
            tracing::info!(?size, ?guide, "Ray Reconstruction: guide texture made");
        }
        made
    })
    .map_err(|e| format!("failed creating {}x{} RR guide textures: {e}", size[0], size[1]))
}

fn depth_srv_format(fmt: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match fmt {
        DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R32_FLOAT => Some(DXGI_FORMAT_R32_FLOAT),
        DXGI_FORMAT_D32_FLOAT_S8X24_UINT | DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS => {
            Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS)
        }
        DXGI_FORMAT_D24_UNORM_S8_UINT | DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_R24_UNORM_X8_TYPELESS => {
            Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS)
        }
        DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_R16_UNORM => Some(DXGI_FORMAT_R16_UNORM),
        _ => None,
    }
}

fn parse_toksvig_strength(raw: Option<&str>) -> f32 {
    let Some(s) = raw.map(str::trim) else { return 1.0 };
    if s.is_empty() || s.eq_ignore_ascii_case("1") || s.eq_ignore_ascii_case("on") || s.eq_ignore_ascii_case("true") {
        return 1.0;
    }
    if s.eq_ignore_ascii_case("0") || s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("false") || s.eq_ignore_ascii_case("no") {
        return 0.0;
    }
    match s.parse::<f32>() {
        Ok(v) if v.is_finite() => v.clamp(0.0, 1.0),
        _ => 1.0,
    }
}

fn toksvig_strength() -> f32 {
    static STRENGTH: OnceLock<f32> = OnceLock::new();
    *STRENGTH.get_or_init(|| {
        let strength = parse_toksvig_strength(std::env::var("LARP_RR_TOKSVIG").ok().as_deref());
        tracing::info!(
            strength,
            "Ray Reconstruction: plane-aware Toksvig normal-variance roughness filter (LARP_RR_TOKSVIG)"
        );
        strength
    })
}

fn spark_reactive_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::remono_enabled_by_default("LARP_REMONO_RR_SPARK_REACTIVE", None))
}

fn toksvig_wet_attenuate_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::remono_enabled_by_default("LARP_REMONO_RR_TOKSVIG_WET", None))
}

pub(super) struct HitInput<'a> {
    pub texture: &'a ID3D12Resource,
    pub filled: [u32; 2],
    pub signed_scene: bool,
}

/// Writes the conversion's views into slot `slot` of `heap`, a null view
/// for an output not made this frame (the shader's writes to it go
/// nowhere); the slot's start for the root table.
#[allow(clippy::too_many_arguments)]
fn make_views(
    device: &ID3D12Device,
    heap: &ID3D12DescriptorHeap,
    slot: usize,
    inputs: &[Input<'_>; 4],
    hit: Option<&ID3D12Resource>,
    color: Option<&ID3D12Resource>,
    depth: Option<(&ID3D12Resource, DXGI_FORMAT)>,
    water_hit: Option<&ID3D12Resource>,
    outputs: &[Option<&ID3D12Resource>; 5],
) -> D3D12_GPU_DESCRIPTOR_HANDLE {
    let srv = |format: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
    };
    // SAFETY: views of live resources into a slot no list on the card names ([`Ring`]).
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let offset = slot_offset(slot, step);
        let start = heap.GetCPUDescriptorHandleForHeapStart().ptr + offset;
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + i * step };
        for (i, input) in inputs.iter().enumerate() {
            device.CreateShaderResourceView(input.texture, Some(&srv(view_format(input))), at(i));
        }
        let hit_format = hit.map_or(DXGI_FORMAT_R32_FLOAT, |h| h.GetDesc().Format);
        device.CreateShaderResourceView(hit, Some(&srv(hit_format)), at(4));
        let color_format = color.map_or(FORMAT, |c| c.GetDesc().Format);
        device.CreateShaderResourceView(color, Some(&srv(color_format)), at(5));
        let (depth_res, depth_fmt) = match depth {
            Some((res, fmt)) => (Some(res), fmt),
            None => (None, DXGI_FORMAT_R32_FLOAT),
        };
        device.CreateShaderResourceView(depth_res, Some(&srv(depth_fmt)), at(6));
        let water_format = water_hit.map_or(DXGI_FORMAT_R32_FLOAT, |h| h.GetDesc().Format);
        device.CreateShaderResourceView(water_hit, Some(&srv(water_format)), at(7));
        for (i, (output, guide)) in outputs.iter().zip(GUIDES).enumerate() {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: guide.format(),
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV::default() },
            };
            device.CreateUnorderedAccessView(*output, None, Some(&desc), at(8 + i));
        }
        D3D12_GPU_DESCRIPTOR_HANDLE { ptr: heap.GetGPUDescriptorHandleForHeapStart().ptr + offset as u64 }
    }
}

/// The outputs in the order of the shader's `u0..u4`.
const GUIDES: [Guide; 5] = [Guide::Albedo, Guide::Specular, Guide::Normals, Guide::Hit, Guide::Reactive];

#[allow(clippy::too_many_arguments)]
fn constants(
    render: [u32; 2],
    view: Option<super::View>,
    hit: Option<&HitInput<'_>>,
    water_hit: Option<&HitInput<'_>>,
    reactive: bool,
    depth_bound: bool,
    planes: [f32; 2],
    depth_inverted: bool,
    toksvig: f32,
) -> [u32; 24] {
    let camera = view.filter(|v| v.scale[0] > 0.0 && v.scale[1] > 0.0);
    let near = planes[0].min(planes[1]);
    let far = planes[0].max(planes[1]);
    let toksvig_on = depth_bound && camera.is_some() && near > 0.0 && far > near && far.is_finite() && toksvig > 0.0;
    let has_any_hit = hit.is_some() || water_hit.is_some();
    let signed_scene = hit.is_some_and(|h| h.signed_scene);
    let wet_attenuate = has_any_hit && toksvig_wet_attenuate_enabled();
    let flags = u32::from(has_any_hit)
        | (u32::from(reactive) << 1)
        | (u32::from(toksvig_on) << 2)
        | (u32::from(depth_inverted) << 3)
        | (u32::from(signed_scene) << 4)
        | (u32::from(water_hit.is_some()) << 5)
        | (u32::from(spark_reactive_enabled()) << 6)
        | (u32::from(wet_attenuate) << 7)
        | (u32::from(hit.is_some()) << 8);
    let hit_filled = hit.map_or([0, 0], |h| h.filled);
    let water_filled = water_hit.map_or([0, 0], |h| h.filled);
    let mut words = [
        render[0],
        render[1],
        NOV.to_bits(),
        u32::from(camera.is_some()),
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        flags,
        near.to_bits(),
        far.to_bits(),
        toksvig.to_bits(),
        hit_filled[0],
        hit_filled[1],
        water_filled[0],
        water_filled[1],
        0,
    ];
    if let Some(v) = camera {
        for (row, axis) in v.view_to_world.iter().take(3).enumerate() {
            words[4 + row * 4..7 + row * 4].copy_from_slice(&[axis[0], axis[1], axis[2]].map(f32::to_bits));
        }
        (words[7], words[11]) = (v.scale[0].to_bits(), v.scale[1].to_bits());
    }
    words
}

/// The barriers around the dispatch, for the outputs made this frame only.
fn barriers_for(outputs: &[Option<&ID3D12Resource>; 5]) -> (SmallVec<[Texture; 5]>, SmallVec<[Texture; 5]>) {
    outputs.iter().flatten().map(|t| srv_to_uav_around(t)).map(|[to_uav, to_srv]| (to_uav, to_srv)).unzip()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn record(
    list: &HostList,
    render: [u32; 2],
    kinds: Kinds,
    inputs: &[Input<'_>; 4],
    hit: Option<HitInput<'_>>,
    water_hit: Option<HitInput<'_>>,
    color: Option<&ID3D12Resource>,
    depth: Option<&ID3D12Resource>,
    planes: [f32; 2],
    depth_inverted: bool,
    view: Option<super::View>,
) -> Result<Outputs, String> {
    let Some(host) = crate::host::host() else {
        return Err("host device unavailable".to_owned());
    };
    let made = made(&host.device, kinds)?;
    let want_hit = hit.is_some() || water_hit.is_some();
    let outputs = targets(&host.device, render, [want_hit, color.is_some()])?;
    let present = [Some(&outputs.albedo), Some(&outputs.specular), Some(&outputs.normals), outputs.hit.as_ref(), outputs.reactive.as_ref()];
    let (heap, slot) =
        views_slot(list, &host.device).map_err(|e| format!("failed creating RR guide descriptor heap: {e}"))?;
    let depth_view = depth.and_then(|res| {
        // SAFETY: live D3D12 depth texture.
        let desc = unsafe { res.GetDesc() };
        (desc.Width >= u64::from(render[0]) && desc.Height >= render[1])
            .then(|| depth_srv_format(desc.Format).map(|fmt| (res, fmt)))
            .flatten()
    });
    let table = make_views(
        &host.device,
        &heap,
        slot,
        inputs,
        hit.as_ref().map(|h| h.texture),
        color,
        depth_view,
        water_hit.as_ref().map(|h| h.texture),
        &present,
    );
    let words = constants(
        render,
        view,
        hit.as_ref(),
        water_hit.as_ref(),
        color.is_some(),
        depth_view.is_some(),
        planes,
        depth_inverted,
        toksvig_strength(),
    );
    for tex in present.iter().flatten() {
        list.keep(*tex);
    }
    list.keep(&heap);

    let (to_uav, to_srv) = barriers_for(&present);
    list.note_gpu_work();
    record_textures(&list.list(), &to_uav);
    // SAFETY: open command list, the ring's shader-visible heap & compiled root signature/PSO.
    unsafe {
        list.list().SetDescriptorHeaps(&[Some(heap.clone())]);
        list.list().SetComputeRootSignature(&made.root);
        list.list().SetPipelineState(&made.pso);
        list.list().SetComputeRoot32BitConstants(0, 24, words.as_ptr().cast(), 0);
        list.list().SetComputeRootDescriptorTable(1, table);
        list.list().Dispatch(render[0].div_ceil(GROUP), render[1].div_ceil(GROUP), 1);
    }
    record_textures(&list.list(), &to_srv);
    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_hlsl_compiles_for_default_kinds() {
        let map = Map::parse(super::super::BUILT_IN).unwrap();
        let source = format!("{}{SOURCE}", Kinds::of(&map).defines());
        let code = crate::host::compile(&source, windows::core::s!("main"), windows::core::s!("cs_5_1"))
            .expect("RR convert HLSL must compile under FXC cs_5_1");
        assert!(!code.is_empty());
    }

    /// The body of the first block in [`SOURCE`] opened by `header`, braces matched.
    fn block_after(header: &str) -> &'static str {
        let start = SOURCE.find(header).unwrap_or_else(|| panic!("no `{header}` in the shader")) + header.len();
        let mut depth = 1;
        for (i, c) in SOURCE[start..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' if depth == 1 => return &SOURCE[start..start + i],
                '}' => depth -= 1,
                _ => {}
            }
        }
        panic!("`{header}` block never closes")
    }

    #[test]
    fn optional_guides_are_written_only_when_their_input_is_there() {
        // A frame without the input binds a null view for the optional target:
        // the shader writes it only under its flag.
        for (flag, write) in [("if ((flags & 1u) != 0u) {", "hit_out[id.xy] ="), ("if ((flags & 2u) != 0u) {", "reactive_out[id.xy] =")] {
            assert_eq!(SOURCE.matches(write).count(), 1, "`{write}` once in the shader");
            assert!(block_after(flag).contains(write), "`{write}` sits under `{flag}`");
        }
    }

    #[test]
    fn oct24_extracts_x_from_low_12_bits_and_y_from_high_12_bits() {
        assert!(SOURCE.contains("float2((float)(p & 0xfff), (float)((p >> 12) & 0xfff))"));
        let decode = |gba: [u8; 3]| -> [f32; 3] {
            let p = u32::from(gba[0]) | (u32::from(gba[1]) << 8) | (u32::from(gba[2]) << 16);
            let ex = (p & 0xfff) as f32 / 2047.5 - 1.0;
            let ey = ((p >> 12) & 0xfff) as f32 / 2047.5 - 1.0;
            let mut n = [ex, ey, 1.0 - ex.abs() - ey.abs()];
            let t = (-n[2]).clamp(0.0, 1.0);
            n[0] -= if n[0] >= 0.0 { t } else { -t };
            n[1] -= if n[1] >= 0.0 { t } else { -t };
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            [n[0] / len, n[1] / len, n[2] / len]
        };
        let xq = 3071u32; // ~+0.5 in [0, 4095]
        let yq = 1024u32; // ~-0.5 in [0, 4095]
        let p = xq | (yq << 12);
        let gba = [(p & 0xff) as u8, ((p >> 8) & 0xff) as u8, ((p >> 16) & 0xff) as u8];
        let n = decode(gba);
        assert!(n[0] > 0.4 && n[1] < -0.4 && n[2] < 0.1);
    }

    /// A ring slot from `ring`, its heap a count of the heaps `made` so far
    /// with the slots it was made for.
    fn slot(ring: &mut Option<Ring<(u32, usize)>>, made: &mut u32) -> Option<((u32, usize), usize, Arc<()>)> {
        ring_slot(ring, |slots| {
            *made += 1;
            Ok::<_, ()>((*made, slots))
        })
        .unwrap()
    }

    #[test]
    fn ring_holds_thirteen_views_a_slot() {
        assert_eq!(VIEWS, 13);
        assert_eq!(ring_descriptors(RING_SLOTS), 13 * RING_SLOTS as u32);
        assert_eq!(ring_descriptors(2 * RING_SLOTS), 26 * RING_SLOTS as u32);
    }

    #[test]
    fn a_slot_starts_a_whole_slot_of_views_after_the_one_before() {
        let step = 32;
        assert_eq!(slot_offset(0, step), 0);
        assert_eq!(slot_offset(1, step), 13 * 32);
        assert_eq!(slot_offset(RING_SLOTS - 1, step), (RING_SLOTS - 1) * 13 * 32);
    }

    #[test]
    fn depth_srv_format_maps_depth_and_typeless_buffers_safely() {
        assert_eq!(depth_srv_format(DXGI_FORMAT_D32_FLOAT), Some(DXGI_FORMAT_R32_FLOAT));
        assert_eq!(depth_srv_format(DXGI_FORMAT_R32_TYPELESS), Some(DXGI_FORMAT_R32_FLOAT));
        assert_eq!(
            depth_srv_format(DXGI_FORMAT_D32_FLOAT_S8X24_UINT),
            Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS)
        );
        assert_eq!(depth_srv_format(DXGI_FORMAT_D24_UNORM_S8_UINT), Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS));
        assert_eq!(depth_srv_format(DXGI_FORMAT_R8G8B8A8_UNORM), None);
        assert_eq!(parse_toksvig_strength(None), 1.0);
        assert_eq!(parse_toksvig_strength(Some("0")), 0.0);
        assert_eq!(parse_toksvig_strength(Some("off")), 0.0);
        assert_eq!(parse_toksvig_strength(Some("0.5")), 0.5);
        assert_eq!(parse_toksvig_strength(Some("2.5")), 1.0);
    }

    #[test]
    fn one_heap_serves_every_frame_once_each_list_has_run() {
        let (mut ring, mut made) = (None, 0);
        let mut slots = Vec::new();
        for _ in 0..40 {
            let (heap, at, token) = slot(&mut ring, &mut made).expect("a slot");
            assert_eq!(heap, (1, RING_SLOTS), "the ring's one heap, never another");
            slots.push(at);
            // The list ran and was reset: its hold on the slot goes.
            drop(token);
        }
        assert_eq!(made, 1);
        let walk: Vec<usize> = (0..40).map(|i| i % RING_SLOTS).collect();
        assert_eq!(slots, walk, "slots taken in turn, wrapping past the last");
    }

    #[test]
    fn a_slot_a_list_still_holds_is_never_handed_out() {
        let (mut ring, mut made) = (None, 0);
        let mut flying: Vec<(usize, Arc<()>)> = Vec::new();
        for _ in 0..RING_SLOTS * 4 {
            let (_, at, token) = slot(&mut ring, &mut made).expect("a slot");
            assert!(flying.iter().all(|(s, _)| *s != at), "slot {at} handed out while a list holds it");
            flying.push((at, token));
            // Three lists in flight: the oldest finishes as the next records.
            if flying.len() > 3 {
                flying.remove(0);
            }
        }
        assert_eq!(made, 1);
    }

    #[test]
    fn every_slot_held_grows_the_ring_into_a_new_heap() {
        let (mut ring, mut made) = (None, 0);
        let held: Vec<_> = (0..RING_SLOTS).map(|_| slot(&mut ring, &mut made).expect("a slot")).collect();
        assert!(held.iter().all(|(heap, _, _)| *heap == (1, RING_SLOTS)));
        let (heap, at, _token) = slot(&mut ring, &mut made).expect("a slot of a grown ring");
        assert_eq!(heap, (2, 2 * RING_SLOTS));
        assert_eq!(at, 0);
        // The old heap's slots stay held by their lists, untouched.
        assert!(held.iter().all(|(_, _, token)| Arc::strong_count(token) == 1));
    }

    #[test]
    fn the_ring_stops_growing_at_its_most() {
        let (mut ring, mut made) = (None, 0);
        let mut held = Vec::new();
        while let Some(taken) = slot(&mut ring, &mut made) {
            held.push(taken);
            assert!(held.len() <= 2 * RING_MOST, "the ring grows without end");
        }
        let largest = held.iter().map(|((_, slots), _, _)| *slots).max();
        assert_eq!(largest, Some(RING_MOST));
    }

    #[test]
    #[ignore = "requires D3D12; real guide textures and the ring's heap, no title"]
    fn conversions_on_one_list_share_the_ring_heap_until_the_list_is_released() {
        let host = crate::host::host().unwrap();
        let size = [64, 32];
        let textures: Vec<_> = (0..4).map(|_| create_texture(&host.device, size, FORMAT).unwrap()).collect();
        let inputs: [Input<'_>; 4] = std::array::from_fn(|i| Input { texture: &textures[i], view_format: 0 });
        let kinds = Kinds::of(&Map::parse(super::super::BUILT_IN).unwrap());
        let list = host.new_list().unwrap();
        let first = record(&list, size, kinds, &inputs, None, None, None, None, [0.1, 1000.0], true, None).unwrap();
        let second = record(&list, size, kinds, &inputs, None, None, Some(&textures[0]), None, [0.1, 1000.0], true, None).unwrap();
        assert!(first.hit.is_none() && first.reactive.is_none());
        assert!(second.reactive.is_some(), "a colour input makes the reactive mask");
        assert_eq!(first.albedo, second.albedo, "the guides are kept, not made again");
        let held = |ring: &Ring<ID3D12DescriptorHeap>| ring.tokens.iter().filter(|t| Arc::strong_count(t) > 1).count();
        {
            let ring = RING.lock().unwrap();
            let ring = ring.0.as_ref().expect("the ring is made");
            assert_eq!(ring.tokens.len(), RING_SLOTS, "two conversions fit the first ring");
            assert!(list.kept_for_test(&ring.heap), "the list keeps the ring's heap");
            assert_eq!(held(ring), 2, "each conversion holds its own slot");
        }
        list.close();
        list.release();
        {
            let ring = RING.lock().unwrap();
            assert_eq!(held(ring.0.as_ref().unwrap()), 0, "a released list holds no slot");
        }
        release_targets();
    }

    fn fill_counted(
        held: &mut Option<Targets<(Guide, u32)>>,
        size: [u32; 2],
        want: [bool; 2],
        made: &mut Vec<Guide>,
    ) -> Outputs<(Guide, u32)> {
        fill(held, size, want, |g| {
            made.push(g);
            Ok::<_, ()>((g, made.len() as u32))
        })
        .unwrap()
    }

    #[test]
    fn no_hit_distance_or_colour_makes_only_the_three_guides() {
        let (mut held, mut made) = (None, Vec::new());
        let out = fill_counted(&mut held, [1920, 1080], [false, false], &mut made);
        assert_eq!(made, [Guide::Albedo, Guide::Specular, Guide::Normals]);
        assert!(out.hit.is_none() && out.reactive.is_none());
    }

    #[test]
    fn an_optional_target_is_made_when_first_asked_and_kept_while_unasked() {
        let (mut held, mut made) = (None, Vec::new());
        fill_counted(&mut held, [1920, 1080], [false, false], &mut made);
        let asked = fill_counted(&mut held, [1920, 1080], [true, true], &mut made);
        assert_eq!(made[3..], [Guide::Hit, Guide::Reactive]);
        let unasked = fill_counted(&mut held, [1920, 1080], [false, false], &mut made);
        assert!(unasked.hit.is_none() && unasked.reactive.is_none(), "not bound when its input is absent");
        let again = fill_counted(&mut held, [1920, 1080], [true, false], &mut made);
        assert_eq!(made.len(), 5, "nothing made again for a hit distance that comes back");
        assert_eq!(again.hit, asked.hit);
        assert!(again.reactive.is_none());
    }

    #[test]
    fn a_new_render_size_makes_the_targets_again() {
        let (mut held, mut made) = (None, Vec::new());
        let first = fill_counted(&mut held, [1920, 1080], [true, false], &mut made);
        let second = fill_counted(&mut held, [2560, 1440], [false, false], &mut made);
        assert_eq!(made[4..], [Guide::Albedo, Guide::Specular, Guide::Normals]);
        assert_ne!(first.albedo, second.albedo);
        let third = fill_counted(&mut held, [2560, 1440], [true, false], &mut made);
        assert_eq!(made.last(), Some(&Guide::Hit), "the hit target of the old size went with it");
        assert_ne!(third.hit, first.hit);
    }
}
