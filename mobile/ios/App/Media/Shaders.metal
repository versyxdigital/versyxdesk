#include <metal_stdlib>
using namespace metal;

struct QuadUniforms {
    // (originX, originY, sizeW, sizeH) in normalized [0, 1] viewport coordinates (top-left origin)
    float4 rect;
    // (u0, v0, uScale, vScale) clean-aperture UV crop (e.g. crops 1088 macroblock height to 1080)
    float4 uvRect;
};

struct YCbCrUniforms {
    float3x3 matrix;
    float3 offset;
    float2 yMaxUv;
    float2 uvMaxUv;
};

struct VertexOut {
    float4 position [[position]];
    float2 texCoord;
};

vertex VertexOut versyx_quad_vertex(
    uint vertexID [[vertex_id]],
    constant QuadUniforms &quad [[buffer(0)]]
) {
    // Triangle strip corners: TL, TR, BL, BR
    constexpr float2 corners[4] = {
        float2(0.0, 0.0),
        float2(1.0, 0.0),
        float2(0.0, 1.0),
        float2(1.0, 1.0)
    };

    float2 uv = corners[vertexID];
    float2 normPos = quad.rect.xy + uv * quad.rect.zw;
    // Map [0, 1] top-left origin -> Metal NDC [-1, 1] bottom-left origin
    float2 ndc = float2(normPos.x * 2.0 - 1.0, 1.0 - normPos.y * 2.0);

    VertexOut out;
    out.position = float4(ndc, 0.0, 1.0);
    out.texCoord = quad.uvRect.xy + uv * quad.uvRect.zw;
    return out;
}

fragment float4 versyx_nv12_fragment(
    VertexOut in [[stage_in]],
    texture2d<float> yPlane [[texture(0)]],
    texture2d<float> uvPlane [[texture(1)]],
    sampler ySampler [[sampler(0)]],
    sampler uvSampler [[sampler(1)]],
    constant YCbCrUniforms &color [[buffer(0)]]
) {
    // Clamp coordinates to the last active texel center so padded macroblock rows/cols
    // (e.g. 1088 vs 1080) never bleed during linear filtering while keeping exact geometry.
    float2 yCoord = min(in.texCoord, color.yMaxUv);
    float2 uvCoord = min(in.texCoord, color.uvMaxUv);
    float y = yPlane.sample(ySampler, yCoord).r;
    float2 cbcr = uvPlane.sample(uvSampler, uvCoord).rg;
    float3 yuv = float3(y, cbcr.x, cbcr.y) + color.offset;
    float3 rgb = saturate(color.matrix * yuv);
    return float4(rgb, 1.0);
}

fragment float4 versyx_rgba_fragment(
    VertexOut in [[stage_in]],
    texture2d<float> rgbaTex [[texture(0)]],
    sampler texSampler [[sampler(0)]]
) {
    return rgbaTex.sample(texSampler, in.texCoord);
}
