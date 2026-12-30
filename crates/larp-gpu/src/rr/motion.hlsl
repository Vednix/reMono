// Clean-room virtual mirror-image specular reflection motion vectors for
// DLSS Ray Reconstruction (`GBuffer.SpecularMvec`, RG16F at render size).
//
// For smooth reflective surfaces (wet asphalt, puddles, calm water, painted
// metal), the virtual reflected image sits at depth `z + hit_dist * ray_scale`
// along the view ray. Reprojecting that virtual point into the previous frame's
// camera produces motion vectors aligned with the reflected scene instead of
// the underlying road/water surface, preventing temporal smearing & salt-and-
// pepper noise when the camera moves.
//
// Compiled on demand (`cs_5_1`); does not touch `crates/larp-shader`.

#define RS "RootConstants(num32BitConstants=24, b0), DescriptorTable(SRV(t0, numDescriptors=4), UAV(u0, numDescriptors=1))"

cbuffer SpecMvParams : register(b0) {
    uint2 g_size;
    uint g_flags;         // bit 0: has prev camera, bit 1: depth inverted
    uint g_pad;
    float2 g_to_pixels;   // scale from title MV units to render pixels
    float2 g_planes;      // near, far
    float2 g_lens;        // current proj (m00, m11)
    float2 g_lens_prev;   // previous proj (m00, m11)
    float4 g_prev_right;  // row 0: current view space -> previous view space
    float4 g_prev_up;     // row 1
    float4 g_prev_back;   // row 2
};

Texture2D<float4> g_normals : register(t0);  // world normal + linear roughness in alpha
Texture2D<float> g_depth : register(t1);
Texture2D<float2> g_vectors : register(t2);
Texture2D<float> g_hit : register(t3);       // hit distance (metres)
RWTexture2D<float2> o_spec_mv : register(u0);

static const float FAR_HIT = 65504.0;
static const float ROUGH_OFF = 0.65;
static const float ROUGH_BLEND = 0.40;

float linear_depth(float d) {
    float rz = (g_flags & 2u) != 0u ? d : (1.0 - d);
    if (!(rz > 1e-6) || !isfinite(rz)) {
        return 0.0;
    }
    return (g_planes.x * g_planes.y) / (g_planes.x + rz * (g_planes.y - g_planes.x));
}

float inv_depth_safe(float z, float hit_dist, float ray_len_inv) {
    return hit_dist >= FAR_HIT ? 0.0 : rcp(max(z + hit_dist * ray_len_inv, 0.05));
}

bool project_prev(float3 view_dir, float inv_z, float2 ndc, out float2 delta_px) {
    float4 p = float4(view_dir, inv_z);
    float3 prev = float3(dot(g_prev_right, p), dot(g_prev_up, p), dot(g_prev_back, p));
    delta_px = float2(0.0, 0.0);
    if (!(prev.z < -1e-4) || !all(isfinite(prev))) {
        return false;
    }
    float2 prev_ndc = prev.xy * g_lens_prev / -prev.z;
    delta_px = (prev_ndc - ndc) * float2(0.5, -0.5) * float2(g_size);
    return all(isfinite(delta_px));
}

[RootSignature(RS)]
[numthreads(8, 8, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    if (tid.x >= g_size.x || tid.y >= g_size.y) {
        return;
    }
    uint2 p = tid.xy;
    float2 own = g_vectors.Load(int3(p, 0));
    if (!all(isfinite(own)) || any(abs(own) > FAR_HIT)) {
        o_spec_mv[p] = float2(0.0, 0.0);
        return;
    }
    if ((g_flags & 1u) == 0u) {
        o_spec_mv[p] = own;
        return;
    }
    float4 nr = g_normals.Load(int3(p, 0));
    if (!all(isfinite(nr)) || nr.a >= ROUGH_OFF || dot(nr.xyz, nr.xyz) < 0.5) {
        o_spec_mv[p] = own;
        return;
    }
    float z = linear_depth(g_depth.Load(int3(p, 0)));
    float hit = g_hit.Load(int3(p, 0));
    if (!(z > 0.0) || !(hit > 0.0) || !isfinite(z) || !isfinite(hit)) {
        o_spec_mv[p] = own;
        return;
    }

    float2 ndc = ((float2(p) + 0.5) / float2(g_size)) * float2(2.0, -2.0) + float2(-1.0, 1.0);
    float3 view_dir = float3(ndc / g_lens, -1.0);
    float ray_len_inv = rsqrt(dot(view_dir, view_dir));

    // Reject self-moving reflectors (e.g. moving cars) where surface MV diverges
    // from static camera reprojection by > 1 px.
    float2 still_px;
    if (!project_prev(view_dir, rcp(z), ndc, still_px)) {
        o_spec_mv[p] = own;
        return;
    }
    float self_move = smoothstep(0.75, 1.5, length(still_px - own * g_to_pixels));
    float blend_own = max(saturate((nr.a - ROUGH_BLEND) / (ROUGH_OFF - ROUGH_BLEND)), self_move);
    if (blend_own >= 1.0) {
        o_spec_mv[p] = own;
        return;
    }

    // 3x3 bilateral harmonic mean of virtual depth to reduce single-ray jitter.
    float sum_inv = inv_depth_safe(z, hit, ray_len_inv);
    float count = 1.0;
    [unroll] for (int dy = -1; dy <= 1; ++dy) {
        [unroll] for (int dx = -1; dx <= 1; ++dx) {
            if (dx == 0 && dy == 0) {
                continue;
            }
            int2 q = int2(p) + int2(dx, dy);
            if (q.x < 0 || q.y < 0 || q.x >= (int)g_size.x || q.y >= (int)g_size.y) {
                continue;
            }
            float q_hit = g_hit.Load(int3(q, 0));
            if (!(q_hit > 0.0) || !isfinite(q_hit)) {
                continue;
            }
            float4 q_nr = g_normals.Load(int3(q, 0));
            if (q_nr.a >= ROUGH_OFF || dot(nr.xyz, q_nr.xyz) < 0.94) {
                continue;
            }
            float q_z = linear_depth(g_depth.Load(int3(q, 0)));
            if (abs(q_z - z) > 0.025 * z) {
                continue;
            }
            sum_inv += inv_depth_safe(z, q_hit, ray_len_inv);
            count += 1.0;
        }
    }

    float2 refl_px;
    if (!project_prev(view_dir, sum_inv / count, ndc, refl_px)) {
        o_spec_mv[p] = own;
        return;
    }
    float2 refl_mv = refl_px / g_to_pixels;
    if (!all(isfinite(refl_mv)) || any(abs(refl_mv) > FAR_HIT)) {
        o_spec_mv[p] = own;
        return;
    }
    o_spec_mv[p] = lerp(refl_mv, own, blend_own);
}
