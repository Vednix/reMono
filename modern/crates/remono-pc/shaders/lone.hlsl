// Pre-upscaler lone bright/dark pixel despike filter for Non-RT rendering (`src/render/lone.rs`).
//
//   dxc -T cs_6_0 -E main -Fo lone.dxil lone.hlsl
//
// Clamps isolated firefly pixels to at most `most` times the brightest of their
// eight neighbours and lifts isolated dark specks to half the darkest neighbour,
// preserving real edges and fine lines before temporal upscaling.
cbuffer Constants : register(b0) {
    int2 size;
    float most;
};
Texture2D<float4> from : register(t0);
RWTexture2D<float4> into : register(u0);

static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

float3 sound(float3 c) {
    return any((asuint(c) & 0x7f800000u) == 0x7f800000u) ? 0.0 : clamp(c, 0.0, 65504.0);
}

[numthreads(8, 8, 1)]
void main(int2 p : SV_DispatchThreadID) {
    if (any(p >= size)) return;
    float4 here = from[p];
    float3 c = sound(here.rgb);
    float brightest = 0.0, darkest = 65504.0;
    for (int y = -1; y <= 1; ++y) {
        for (int x = -1; x <= 1; ++x) {
            if (x == 0 && y == 0) continue;
            float b = dot(sound(from[clamp(p + int2(x, y), 0, size - 1)].rgb), LUMA);
            brightest = max(brightest, b);
            darkest = min(darkest, b);
        }
    }
    float own = dot(c, LUMA), cap = max(brightest * most, 1e-5);
    if (own > cap) c *= cap / own;
    if (own < 0.5 * darkest) c += 0.5 * darkest - own;
    into[p] = float4(c, sound(here.aaa).x);
}
