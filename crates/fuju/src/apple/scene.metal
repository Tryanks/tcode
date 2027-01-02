// Adapted for Fuju.rs from Fuju.metal, Copyright 2026 Tryanks, Apache-2.0.

#include <metal_stdlib>

using namespace metal;

struct Quad
{
    uint order;
    uint clip;
    uint reserved0;
    uint reserved1;
    float4 bounds;
    float4 background;
    float4 border_color;
    float4 corner_radii;
    float4 border_widths;
};

struct MonoSprite
{
    uint order;
    uint clip;
    uint texture;
    uint reserved0;
    float4 bounds;
    float4 color;
    float4 source;
};

struct ClipRect
{
    float4 bounds;
    float4 corner_radii;
    float4 transform;
    float4 transform_offset;
    float4 shape;
    float4 frame;
    float4 frame_offset;
    uint outer;
    uint reserved0;
    uint reserved1;
    uint reserved2;
};

static_assert(sizeof(Quad) == 96, "Quad must be 96 bytes");
static_assert(__builtin_offsetof(Quad, order) == 0, "Quad.order");
static_assert(__builtin_offsetof(Quad, clip) == 4, "Quad.clip");
static_assert(__builtin_offsetof(Quad, bounds) == 16, "Quad.bounds");
static_assert(__builtin_offsetof(Quad, background) == 32, "Quad.background");
static_assert(__builtin_offsetof(Quad, border_color) == 48, "Quad.border_color");
static_assert(__builtin_offsetof(Quad, corner_radii) == 64, "Quad.corner_radii");
static_assert(__builtin_offsetof(Quad, border_widths) == 80, "Quad.border_widths");

static_assert(sizeof(MonoSprite) == 64, "MonoSprite must be 64 bytes");
static_assert(__builtin_offsetof(MonoSprite, order) == 0, "MonoSprite.order");
static_assert(__builtin_offsetof(MonoSprite, clip) == 4, "MonoSprite.clip");
static_assert(__builtin_offsetof(MonoSprite, texture) == 8, "MonoSprite.texture");
static_assert(__builtin_offsetof(MonoSprite, bounds) == 16, "MonoSprite.bounds");
static_assert(__builtin_offsetof(MonoSprite, color) == 32, "MonoSprite.color");
static_assert(__builtin_offsetof(MonoSprite, source) == 48, "MonoSprite.source");

static_assert(sizeof(ClipRect) == 128, "ClipRect must be 128 bytes");
static_assert(__builtin_offsetof(ClipRect, bounds) == 0, "ClipRect.bounds");
static_assert(__builtin_offsetof(ClipRect, corner_radii) == 16, "ClipRect.corner_radii");
static_assert(__builtin_offsetof(ClipRect, transform) == 32, "ClipRect.transform");
static_assert(__builtin_offsetof(ClipRect, transform_offset) == 48, "ClipRect.transform_offset");
static_assert(__builtin_offsetof(ClipRect, shape) == 64, "ClipRect.shape");
static_assert(__builtin_offsetof(ClipRect, frame) == 80, "ClipRect.frame");
static_assert(__builtin_offsetof(ClipRect, frame_offset) == 96, "ClipRect.frame_offset");
static_assert(__builtin_offsetof(ClipRect, outer) == 112, "ClipRect.outer");

struct Shadow
{
    uint order;
    uint clip;
    uint layer;
    uint inset;
    float4 bounds;
    float4 corner_radii;
    float4 shape_bounds;
    float4 shape_radii;
    float4 color;
    float sigma;
    float reserved0;
    float reserved1;
    float reserved2;
};

struct PolySprite
{
    uint order;
    uint clip;
    uint texture;
    uint layer;
    float4 bounds;
    float4 source;
    float4 corner_radii;
    float4 tint;
    uint nearest;
    uint orientation;
    uint alpha;
    uint reserved0;
};

static_assert(sizeof(Shadow) == 112, "Shadow must be 112 bytes");
static_assert(__builtin_offsetof(Shadow, inset) == 12, "Shadow.inset");
static_assert(__builtin_offsetof(Shadow, bounds) == 16, "Shadow.bounds");
static_assert(__builtin_offsetof(Shadow, corner_radii) == 32, "Shadow.corner_radii");
static_assert(__builtin_offsetof(Shadow, shape_bounds) == 48, "Shadow.shape_bounds");
static_assert(__builtin_offsetof(Shadow, shape_radii) == 64, "Shadow.shape_radii");
static_assert(__builtin_offsetof(Shadow, color) == 80, "Shadow.color");
static_assert(__builtin_offsetof(Shadow, sigma) == 96, "Shadow.sigma");

static_assert(sizeof(PolySprite) == 96, "PolySprite must be 96 bytes");
static_assert(__builtin_offsetof(PolySprite, texture) == 8, "PolySprite.texture");
static_assert(__builtin_offsetof(PolySprite, bounds) == 16, "PolySprite.bounds");
static_assert(__builtin_offsetof(PolySprite, source) == 32, "PolySprite.source");
static_assert(__builtin_offsetof(PolySprite, corner_radii) == 48, "PolySprite.corner_radii");
static_assert(__builtin_offsetof(PolySprite, tint) == 64, "PolySprite.tint");
static_assert(__builtin_offsetof(PolySprite, nearest) == 80, "PolySprite.nearest");
static_assert(__builtin_offsetof(PolySprite, orientation) == 84, "PolySprite.orientation");
static_assert(__builtin_offsetof(PolySprite, alpha) == 88, "PolySprite.alpha");

struct Uniforms
{
    float2 viewport;
    uint clip_count;
    float text_contrast;
    float2 origin;
    float2 reserved1;
    float4 text_gamma;
};

static_assert(sizeof(Uniforms) == 48, "Uniforms must be 48 bytes");
static_assert(__builtin_offsetof(Uniforms, text_contrast) == 12, "Uniforms.text_contrast");
static_assert(__builtin_offsetof(Uniforms, text_gamma) == 32, "Uniforms.text_gamma");
static_assert(__builtin_offsetof(Uniforms, origin) == 16, "Uniforms.origin");

enum BufferIndex
{
    BufferIndexPrimitives = 0,
    BufferIndexClips = 1,
    BufferIndexUniforms = 2,
    BufferIndexComposite = 3,
};

enum TextureIndex
{
    TextureIndexMask = 0,
    TextureIndexBackdrop = 1,
    TextureIndexPathColor = 2,
};

constant float antialias_threshold = 0.5;


static float4 to_clip_space(float2 position, constant Uniforms &uniforms)
{
    return float4((position - uniforms.origin) / uniforms.viewport * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

static float2 window_point(float4 frag_position, constant Uniforms &uniforms)
{
    return frag_position.xy + uniforms.origin;
}

static float2 unit_corner(uint vertex_id)
{
    return float2(float(vertex_id & 1u), float((vertex_id >> 1) & 1u));
}

static float2 clamp_corner(uint vertex_id, float2 lo, float2 hi, float4 clip_bounds)
{
    lo = max(lo, clip_bounds.xy);
    hi = min(hi, clip_bounds.xy + clip_bounds.zw);
    if (any(hi <= lo))
        return lo;
    return mix(lo, hi, unit_corner(vertex_id));
}

static uint checked_clip(uint clip, constant Uniforms &uniforms)
{
    return clip < uniforms.clip_count ? clip : 0u;
}


static bool is_scale_translate(ClipRect clip)
{
    return clip.transform.y == 0.0 && clip.transform.z == 0.0 && clip.transform.x == clip.transform.w && clip.transform.x > 0.0;
}

static float4 scale_offset(ClipRect clip)
{
    return float4(clip.transform.x, clip.transform_offset.xy, 0.0);
}

static bool is_identity(float4 t)
{
    return t.x == 1.0 && t.y == 0.0 && t.z == 0.0;
}

static float4 inverse_linear(float4 m)
{
    return float4(m.w, -m.y, -m.z, m.x) / (m.x * m.w - m.y * m.z);
}

static float2 map_point(ClipRect clip, float2 p)
{
    return float2(clip.transform.x * p.x + clip.transform.z * p.y, clip.transform.y * p.x + clip.transform.w * p.y) +
        clip.transform_offset.xy;
}

static float2 local_margin(float4 inverse)
{
    return float2(length(float2(inverse.x, inverse.z)), length(float2(inverse.y, inverse.w)));
}

static float antialias_width(float4 inverse, float2 n)
{
    return length(float2(n.x * inverse.x + n.y * inverse.y, n.x * inverse.z + n.y * inverse.w));
}

static bool in_box(float2 point, float4 box)
{
    return all(point >= box.xy) && all(point < box.xy + box.zw);
}

static bool is_aligned(float4 r)
{
    float4 edges = float4(r.xy, r.xy + r.zw);
    return all(floor(edges) == edges);
}

static bool keeps_texels(float4 t)
{
    return t.x == 1.0 && all(floor(t.yz) == t.yz);
}

static float4 map_rect(float4 r, float4 t)
{
    return float4(r.xy * t.x + t.yz, r.zw * t.x);
}

static uint transform_clip(uint clip_index, ClipRect clip)
{
    return is_identity(scale_offset(clip)) && is_scale_translate(clip) ? 0u : clip_index;
}

static float4 premultiply(float4 color)
{
    return float4(color.rgb * color.a, color.a);
}

static float pick_corner_radius(float2 center_to_point, float4 radii)
{
    if (center_to_point.x < 0.0)
        return center_to_point.y < 0.0 ? radii.x : radii.w;
    return center_to_point.y < 0.0 ? radii.y : radii.z;
}

static float rounded_rect_sdf_impl(float2 corner_center_to_point, float corner_radius)
{
    if (corner_radius == 0.0)
        return max(corner_center_to_point.x, corner_center_to_point.y);

    float outside = length(max(float2(0.0), corner_center_to_point));
    float inside = min(0.0, max(corner_center_to_point.x, corner_center_to_point.y));
    return outside + inside - corner_radius;
}

static float rounded_rect_sdf(float2 point, float4 bounds, float4 radii)
{
    float2 half_size = bounds.zw * 0.5;
    float2 center_to_point = point - (bounds.xy + half_size);
    float corner_radius = pick_corner_radius(center_to_point, radii);
    float2 corner_to_point = abs(center_to_point) - half_size;
    return rounded_rect_sdf_impl(corner_to_point + corner_radius, corner_radius);
}

static float2 rounded_rect_normal(float2 point, float4 bounds, float4 radii)
{
    float2 half_size = bounds.zw * 0.5;
    float2 center_to_point = point - (bounds.xy + half_size);
    float corner_radius = pick_corner_radius(center_to_point, radii);
    float2 k = abs(center_to_point) - half_size + corner_radius;
    float2 side = float2(center_to_point.x < 0.0 ? -1.0 : 1.0, center_to_point.y < 0.0 ? -1.0 : 1.0);
    if (corner_radius > 0.0 && k.x > 0.0 && k.y > 0.0)
        return side * k / length(k);
    return k.x > k.y ? float2(side.x, 0.0) : float2(0.0, side.y);
}

static float edge_coverage(float2 local, float4 bounds, float4 radii, float4 inverse)
{
    float w = antialias_width(inverse, rounded_rect_normal(local, bounds, radii));
    return saturate(antialias_threshold - rounded_rect_sdf(local, bounds, radii) / w);
}

static bool is_identity_frame(ClipRect clip)
{
    return clip.frame_offset.z == 0.0 && all(clip.frame == float4(1.0, 0.0, 0.0, 1.0)) && all(clip.frame_offset.xy == float2(0.0));
}

static bool needs_shape(ClipRect clip)
{
    return clip.outer != 0u || any(clip.corner_radii != 0.0) || !is_identity_frame(clip) ||
        any(clip.shape != clip.bounds);
}

static float shape_coverage(float2 point, ClipRect clip)
{
    if (is_identity_frame(clip))
        return saturate(antialias_threshold - rounded_rect_sdf(point, clip.shape, clip.corner_radii));
    float2 q = float2(clip.frame.x * point.x + clip.frame.z * point.y, clip.frame.y * point.x + clip.frame.w * point.y) +
        clip.frame_offset.xy;
    float coverage = edge_coverage(q, clip.shape, clip.corner_radii, clip.frame);
    if (clip.frame_offset.z != 0.0) {
        return coverage * saturate((clip.frame_offset.w - q.x) * clip.frame_offset.z);
    }
    return coverage;
}

static float clip_coverage(float2 point, device const ClipRect *clips, uint index, constant Uniforms &uniforms)
{
    float coverage = 1.0;
    for (uint i = 0u; i < uniforms.clip_count; i++)
    {
        if (index == 0u || index >= uniforms.clip_count)
            break;
        ClipRect clip = clips[index];
        coverage = min(coverage, shape_coverage(point, clip));
        index = clip.outer < index ? clip.outer : 0u;
    }

    return coverage;
}

static float quarter_ellipse_sdf(float2 point, float2 radii)
{
    float2 circle_vector = point / radii;
    float unit_circle_sdf = length(circle_vector) - 1.0;
    return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}


static Quad map_quad(Quad q, float4 t)
{
    q.bounds = map_rect(q.bounds, t);
    q.corner_radii *= t.x;
    q.border_widths *= t.x;
    return q;
}

static Shadow map_shadow(Shadow s, float4 t)
{
    s.bounds = map_rect(s.bounds, t);
    s.corner_radii *= t.x;
    s.shape_bounds = map_rect(s.shape_bounds, t);
    s.shape_radii *= t.x;
    s.sigma *= t.x;
    return s;
}

static float2 sprite_texel(float2 p, float4 bounds, float4 source, uint orientation)
{
    float2 uv = (p - bounds.xy) / bounds.zw;
    uv = (orientation & 4u) != 0u ? uv.yx : uv;
    uv.x = (orientation & 1u) != 0u ? 1.0 - uv.x : uv.x;
    uv.y = (orientation & 2u) != 0u ? 1.0 - uv.y : uv.y;
    return source.xy + uv * source.zw;
}

static float4 sprite_alpha(float4 texel, uint alpha)
{
    float4 straight = float4(texel.rgb * texel.a, texel.a);
    return alpha == 1u ? straight : alpha == 2u ? float4(texel.rgb, 1.0) : texel;
}

static PolySprite map_poly_sprite(PolySprite p, float4 t)
{
    p.bounds = map_rect(p.bounds, t);
    p.corner_radii *= t.x;
    return p;
}


struct QuadVaryings
{
    float4 position [[position]];
    uint quad [[flat]];
    uint rounded_clip [[flat]];
    uint simple [[flat]];
    uint transform_clip [[flat]];
    uint general [[flat]];
    float2 local;
};

vertex QuadVaryings quad_vertex(
    uint vertex_id [[vertex_id]],
    uint instance_id [[instance_id]],
    device const Quad *quads [[buffer(BufferIndexPrimitives)]],
    device const ClipRect *clips [[buffer(BufferIndexClips)]],
    constant Uniforms &uniforms [[buffer(BufferIndexUniforms)]])
{
    Quad quad = quads[instance_id];
    uint clip_index = checked_clip(quad.clip, uniforms);
    ClipRect clip = clips[clip_index];
    bool rounded_clip = needs_shape(clip);
    QuadVaryings out;
    out.quad = instance_id;
    out.rounded_clip = rounded_clip ? clip_index : 0u;
    out.transform_clip = transform_clip(clip_index, clip);
    if (!is_scale_translate(clip))
    {
        float2 margin = local_margin(inverse_linear(clip.transform));
        float2 lo = quad.bounds.xy - margin;
        float2 hi = quad.bounds.xy + quad.bounds.zw + margin;
        out.local = mix(lo, hi, unit_corner(vertex_id));
        out.position = to_clip_space(map_point(clip, out.local), uniforms);
        out.simple = 0u;
        out.general = 1u;
        return out;
    }

    quad = map_quad(quad, scale_offset(clip));
    float2 lo = quad.bounds.xy;
    float2 hi = quad.bounds.xy + quad.bounds.zw;
    bool shaped = any(quad.corner_radii != 0.0) || any(quad.border_widths != 0.0);
    bool aligned = is_aligned(quad.bounds);

    if (shaped || !aligned)
    {
        lo -= 1.0;
        hi += 1.0;
    }

    out.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds), uniforms);
    out.simple = (!shaped && aligned && !rounded_clip) ? 1u : 0u;
    out.general = 0u;
    out.local = float2(0.0);
    return out;
}

// A port of GPUI's quad shading (crates/gpui_apple/src/shaders.metal at ed8dc1b6), done in
// premultiplied space so that a transparent fill does not darken the inner edge of a border.
static float4 shade_quad(float2 point, Quad quad)
{
    float4 background = premultiply(quad.background);

    float2 half_size = quad.bounds.zw * 0.5;
    float2 center_to_point = point - (quad.bounds.xy + half_size);

    float corner_radius = pick_corner_radius(center_to_point, quad.corner_radii);

    float2 border = float2(
        center_to_point.x < 0.0 ? quad.border_widths.x : quad.border_widths.z,
        center_to_point.y < 0.0 ? quad.border_widths.y : quad.border_widths.w);

    float2 reduced_border = float2(
        border.x == 0.0 ? -antialias_threshold : border.x,
        border.y == 0.0 ? -antialias_threshold : border.y);

    float2 corner_to_point = abs(center_to_point) - half_size;

    float2 corner_center_to_point = corner_to_point + corner_radius;

    bool is_near_rounded_corner = corner_center_to_point.x >= 0.0 && corner_center_to_point.y >= 0.0;

    float2 straight_border_inner_corner_to_point = corner_to_point + reduced_border;

    bool is_beyond_inner_straight_border =
        straight_border_inner_corner_to_point.x > 0.0 || straight_border_inner_corner_to_point.y > 0.0;

    bool is_within_inner_straight_border =
        straight_border_inner_corner_to_point.x < -antialias_threshold &&
        straight_border_inner_corner_to_point.y < -antialias_threshold &&
        corner_to_point.x <= -antialias_threshold && corner_to_point.y <= -antialias_threshold;

    if (is_within_inner_straight_border && !is_near_rounded_corner)
        return background;

    float outer_sdf = rounded_rect_sdf_impl(corner_center_to_point, corner_radius);

    float inner_sdf;
    if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0)
    {
        inner_sdf = -max(straight_border_inner_corner_to_point.x, straight_border_inner_corner_to_point.y);
    }
    else if (is_beyond_inner_straight_border)
    {
        inner_sdf = -1.0;
    }
    else if (reduced_border.x == reduced_border.y)
    {
        inner_sdf = -(outer_sdf + reduced_border.x);
    }
    else
    {
        float2 ellipse_radii = max(float2(0.0), float2(corner_radius) - reduced_border);
        if (ellipse_radii.x <= 0.0 || ellipse_radii.y <= 0.0)
            inner_sdf = -max(straight_border_inner_corner_to_point.x, straight_border_inner_corner_to_point.y);
        else
            inner_sdf = quarter_ellipse_sdf(corner_center_to_point, ellipse_radii);
    }

    float4 color = background;
    float border_sdf = max(inner_sdf, outer_sdf);
    if (border_sdf < antialias_threshold)
    {
        float4 border_color = premultiply(quad.border_color);
        float4 border_over_background = border_color + background * (1.0 - border_color.a);
        color = mix(background, border_over_background, saturate(antialias_threshold - inner_sdf));
    }

    return color * saturate(antialias_threshold - outer_sdf);
}

fragment float4 quad_fragment(
    QuadVaryings in [[stage_in]],
    device const Quad *quads [[buffer(BufferIndexPrimitives)]],
    device const ClipRect *clips [[buffer(BufferIndexClips)]],
    constant Uniforms &uniforms [[buffer(BufferIndexUniforms)]])
{
    Quad quad = quads[in.quad];
    if (in.simple != 0u)
        return premultiply(quad.background);
    float2 point = window_point(in.position, uniforms);
    float4 color;
    if (in.general != 0u)
    {
        ClipRect clip = clips[in.transform_clip];
        if (!in_box(point, clip.bounds))
            return float4(0.0);
        float4 inverse = inverse_linear(clip.transform);
        float w = antialias_width(inverse, rounded_rect_normal(in.local, quad.bounds, quad.corner_radii));
        quad.bounds /= w;
        quad.corner_radii /= w;
        quad.border_widths /= w;
        color = shade_quad(in.local / w, quad);
    }
    else
    {
        if (in.transform_clip != 0u)
            quad = map_quad(quad, scale_offset(clips[in.transform_clip]));
        color = shade_quad(point, quad);
    }

    if (in.rounded_clip != 0u)
        color *= clip_coverage(point, clips, in.rounded_clip, uniforms);
    return color;
}


struct SpriteVaryings
{
    float4 position [[position]];
    float2 texel;
    uint sprite [[flat]];
    uint rounded_clip [[flat]];
    uint filtered [[flat]];
    uint general [[flat]];
    float2 local;
};

vertex SpriteVaryings mono_sprite_vertex(
    uint vertex_id [[vertex_id]],
    uint instance_id [[instance_id]],
    device const MonoSprite *sprites [[buffer(BufferIndexPrimitives)]],
    device const ClipRect *clips [[buffer(BufferIndexClips)]],
    constant Uniforms &uniforms [[buffer(BufferIndexUniforms)]])
{
    MonoSprite sprite = sprites[instance_id];
    uint clip_index = checked_clip(sprite.clip, uniforms);
    ClipRect clip = clips[clip_index];
    SpriteVaryings out;
    out.sprite = instance_id;
    out.rounded_clip = needs_shape(clip) ? clip_index : 0u;
    if (!is_scale_translate(clip))
    {
        float2 margin = local_margin(inverse_linear(clip.transform));
        float2 lo = sprite.bounds.xy - margin;
        float2 hi = sprite.bounds.xy + sprite.bounds.zw + margin;
        out.local = mix(lo, hi, unit_corner(vertex_id));
        out.position = to_clip_space(map_point(clip, out.local), uniforms);
        out.texel = sprite.source.xy + (out.local - sprite.bounds.xy) * (sprite.source.zw / sprite.bounds.zw);
        out.filtered = 1u;
        out.general = clip_index;
        return out;
    }

    sprite.bounds = map_rect(sprite.bounds, scale_offset(clip));
    float2 lo = sprite.bounds.xy;
    float2 hi = sprite.bounds.xy + sprite.bounds.zw;
    float2 position = clamp_corner(vertex_id, lo, hi, clip.bounds);
    out.position = to_clip_space(position, uniforms);
    out.texel = sprite.source.xy + (position - lo) * (sprite.source.zw / sprite.bounds.zw);
    out.filtered = keeps_texels(scale_offset(clip)) ? 0u : 1u;
    out.general = 0u;
    out.local = float2(0.0);
    return out;
}

static float sample_mask(texture2d<float, access::read> mask, float2 texel, float4 source)
{
    float2 lo = source.xy + 0.5;
    float2 hi = max(lo, source.xy + source.zw - 0.5);
    float2 f = clamp(texel, lo, hi) - 0.5;
    float2 base = floor(f);
    float2 t = f - base;
    uint2 limit = uint2(mask.get_width() - 1, mask.get_height() - 1);
    uint2 p0 = min(uint2(base), limit);
    uint2 p1 = min(uint2(base) + 1u, limit);
    float top = mix(mask.read(uint2(p0.x, p0.y)).r, mask.read(uint2(p1.x, p0.y)).r, t.x);
    float bottom = mix(mask.read(uint2(p0.x, p1.y)).r, mask.read(uint2(p1.x, p1.y)).r, t.x);
    return mix(top, bottom, t.y);
}

static float correct_coverage(float coverage, float3 color, constant Uniforms &uniforms)
{
    float contrast = uniforms.text_contrast * saturate(3.0 - 4.0 * dot(color, float3(0.30, 0.59, 0.11)));
    float intensity = dot(color, float3(0.25, 0.5, 0.25));
    float a = coverage * (contrast + 1.0) / (coverage * contrast + 1.0);
    float4 g = uniforms.text_gamma;
    return a + a * (1.0 - a) * ((g.x * intensity + g.y) * a + (g.z * intensity + g.w));
}

fragment float4 mono_sprite_fragment(
    SpriteVaryings in [[stage_in]],
    device const MonoSprite *sprites [[buffer(BufferIndexPrimitives)]],
    device const ClipRect *clips [[buffer(BufferIndexClips)]],
    constant Uniforms &uniforms [[buffer(BufferIndexUniforms)]],
    texture2d<float, access::read> mask [[texture(TextureIndexMask)]])
{
    MonoSprite sprite = sprites[in.sprite];
    float coverage;
    if (in.filtered != 0u)
    {
        coverage = sample_mask(mask, in.texel, sprite.source);
    }
    else
    {
        float2 first = sprite.source.xy;
        float2 last = sprite.source.xy + sprite.source.zw - 1.0;
        coverage = mask.read(uint2(clamp(floor(in.texel), first, last))).r;
    }

    float alpha = sprite.color.a * correct_coverage(coverage, sprite.color.rgb, uniforms);
    float2 point = window_point(in.position, uniforms);
    if (in.general != 0u)
    {
        ClipRect clip = clips[in.general];
        if (!in_box(point, clip.bounds))
            return float4(0.0);
        alpha *= edge_coverage(in.local, sprite.bounds, float4(0.0), inverse_linear(clip.transform));
    }
    if (in.rounded_clip != 0u)
        alpha *= clip_coverage(point, clips, in.rounded_clip, uniforms);
    return float4(sprite.color.rgb * alpha, alpha);
}


static float erf_approx(float x)
{
    float a = abs(x);
    float t = 1.0 / (1.0 + 0.3275911 * a);
    float poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    float y = 1.0 - poly * exp(-a * a);
    return x < 0.0 ? -y : y;
}

static float row_coverage(float x0, float x1, float px, float k)
{
    if (x1 <= x0)
        return 0.0;
    return 0.5 * (erf_approx((x1 - px) * k) - erf_approx((x0 - px) * k));
}

static float band_coverage(float2 p, float band_lo, float band_hi, float centre_y, float r, float x0, float x1, float sigma, float k)
{
    float lo = max(band_lo, p.y - 3.0 * sigma);
    float hi = min(band_hi, p.y + 3.0 * sigma);
    if (hi <= lo || r <= 0.0)
        return 0.0;

    float side = band_lo < centre_y ? -1.0 : 1.0;
    float angle_lo = acos(min(1.0, abs(lo - centre_y) / r));
    float angle_hi = acos(min(1.0, abs(hi - centre_y) / r));
    float step_angle = (angle_hi - angle_lo) / 6.0;
    float previous_y = lo;
    float previous = erf_approx((lo - p.y) * k);
    float total = 0.0;
    for (int i = 1; i <= 6; i++)
    {
        float y = i == 6 ? hi : centre_y + side * r * cos(angle_lo + step_angle * float(i));
        float next = erf_approx((y - p.y) * k);
        float dy = abs(0.5 * (previous_y + y) - centre_y);
        float inset = r - sqrt(max(0.0, r * r - dy * dy));
        total += 0.5 * abs(next - previous) * row_coverage(x0 + inset, x1 - inset, p.x, k);
        previous = next;
        previous_y = y;
    }

    return total;
}

static float blurred_rounded_rect(float2 p, float4 rect, float4 radii, float sigma)
{
    float x0 = rect.x;
    float y0 = rect.y;
    float x1 = rect.x + rect.z;
    float y1 = rect.y + rect.w;
    if (rect.z <= 0.0 || rect.w <= 0.0)
        return 0.0;

    float k = 1.0 / (sigma * 1.41421356);
    bool left = p.x < x0 + rect.z * 0.5;
    float limit = 0.5 * min(rect.z, rect.w);
    float r_top = min(left ? radii.x : radii.y, limit);
    float r_bottom = min(left ? radii.w : radii.z, limit);

    float middle = row_coverage(x0, x1, p.x, k) *
        0.5 * (erf_approx((y1 - r_bottom - p.y) * k) - erf_approx((y0 + r_top - p.y) * k));
    float top = band_coverage(p, y0, y0 + r_top, y0 + r_top, r_top, x0, x1, sigma, k);
    float bottom = band_coverage(p, y1 - r_bottom, y1, y1 - r_bottom, r_bottom, x0, x1, sigma, k);
    return saturate(middle + top + bottom);
}

struct ShadowVaryings
{
    float4 position [[position]];
    uint shadow [[flat]];
    uint rounded_clip [[flat]];
    uint transform_clip [[flat]];
    uint general [[flat]];
    float2 local;
};

vertex ShadowVaryings shadow_vertex(
    uint vertex_id [[vertex_id]],
    uint instance_id [[instance_id]],
    device const Shadow *shadows [[buffer(BufferIndexPrimitives)]],
    device const ClipRect *clips [[buffer(BufferIndexClips)]],
    constant Uniforms &uniforms [[buffer(BufferIndexUniforms)]])
{
    Shadow shadow = shadows[instance_id];
    uint clip_index = checked_clip(shadow.clip, uniforms);
    ClipRect clip = clips[clip_index];
    bool general = !is_scale_translate(clip);
    if (!general)
        shadow = map_shadow(shadow, scale_offset(clip));

    float2 margin = general ? local_margin(inverse_linear(clip.transform)) : float2(1.0);
    float2 lo;
    float2 hi;
    if (shadow.inset != 0u)
    {
        lo = shadow.bounds.xy - margin;
        hi = shadow.bounds.xy + shadow.bounds.zw + margin;
    }
    else
    {
        float2 reach = 3.0 * shadow.sigma + margin;
        lo = shadow.shape_bounds.xy - reach;
        hi = shadow.shape_bounds.xy + shadow.shape_bounds.zw + reach;
    }

    ShadowVaryings out;
    out.shadow = instance_id;
    out.rounded_clip = needs_shape(clip) ? clip_index : 0u;
    out.transform_clip = transform_clip(clip_index, clip);
    if (general)
    {
        out.local = mix(lo, hi, unit_corner(vertex_id));
        out.position = to_clip_space(map_point(clip, out.local), uniforms);
        out.general = 1u;
        return out;
    }

    out.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds), uniforms);
    out.general = 0u;
    out.local = float2(0.0);
    return out;
}

fragment float4 shadow_fragment(
    ShadowVaryings in [[stage_in]],
    device const Shadow *shadows [[buffer(BufferIndexPrimitives)]],
    device const ClipRect *clips [[buffer(BufferIndexClips)]],
    constant Uniforms &uniforms [[buffer(BufferIndexUniforms)]])
{
    Shadow shadow = shadows[in.shadow];
    float2 window = window_point(in.position, uniforms);
    float2 point = window;
    if (in.general != 0u)
    {
        ClipRect clip = clips[in.transform_clip];
        if (!in_box(window, clip.bounds))
            return float4(0.0);
        float w = antialias_width(inverse_linear(clip.transform), rounded_rect_normal(in.local, shadow.bounds, shadow.corner_radii));
        shadow.bounds /= w;
        shadow.corner_radii /= w;
        shadow.shape_bounds /= w;
        shadow.shape_radii /= w;
        shadow.sigma /= w;
        point = in.local / w;
    }
    else if (in.transform_clip != 0u)
    {
        shadow = map_shadow(shadow, scale_offset(clips[in.transform_clip]));
    }

    float box = saturate(antialias_threshold - rounded_rect_sdf(point, shadow.bounds, shadow.corner_radii));
    float shape = shadow.sigma > 0.0
        ? blurred_rounded_rect(point, shadow.shape_bounds, shadow.shape_radii, shadow.sigma)
        : (shadow.shape_bounds.z > 0.0 && shadow.shape_bounds.w > 0.0
            ? saturate(antialias_threshold - rounded_rect_sdf(point, shadow.shape_bounds, shadow.shape_radii))
            : 0.0);

    float alpha = shadow.inset != 0u ? (1.0 - shape) * box : shape * (1.0 - box);
    alpha *= shadow.color.a;
    if (in.rounded_clip != 0u)
        alpha *= clip_coverage(window, clips, in.rounded_clip, uniforms);
    return float4(shadow.color.rgb * alpha, alpha);
}


struct PolySpriteVaryings
{
    float4 position [[position]];
    float2 texel;
    uint sprite [[flat]];
    uint rounded_clip [[flat]];
    uint transform_clip [[flat]];
    uint general [[flat]];
    float2 local;
};

vertex PolySpriteVaryings poly_sprite_vertex(
    uint vertex_id [[vertex_id]],
    uint instance_id [[instance_id]],
    device const PolySprite *poly_sprites [[buffer(BufferIndexPrimitives)]],
    device const ClipRect *clips [[buffer(BufferIndexClips)]],
    constant Uniforms &uniforms [[buffer(BufferIndexUniforms)]])
{
    PolySprite sprite = poly_sprites[instance_id];
    uint clip_index = checked_clip(sprite.clip, uniforms);
    ClipRect clip = clips[clip_index];
    PolySpriteVaryings out;
    out.sprite = instance_id;
    out.rounded_clip = needs_shape(clip) ? clip_index : 0u;
    out.transform_clip = transform_clip(clip_index, clip);
    if (!is_scale_translate(clip))
    {
        float2 margin = local_margin(inverse_linear(clip.transform));
        float2 lo = sprite.bounds.xy - margin;
        float2 hi = sprite.bounds.xy + sprite.bounds.zw + margin;
        out.local = mix(lo, hi, unit_corner(vertex_id));
        out.position = to_clip_space(map_point(clip, out.local), uniforms);
        out.texel = sprite_texel(out.local, sprite.bounds, sprite.source, sprite.orientation);
        out.general = 1u;
        return out;
    }

    sprite = map_poly_sprite(sprite, scale_offset(clip));
    float2 lo = sprite.bounds.xy;
    float2 hi = sprite.bounds.xy + sprite.bounds.zw;
    if (!is_aligned(sprite.bounds))
    {
        lo -= 1.0;
        hi += 1.0;
    }

    float2 position = clamp_corner(vertex_id, lo, hi, clip.bounds);
    out.position = to_clip_space(position, uniforms);
    out.texel = sprite_texel(position, sprite.bounds, sprite.source, sprite.orientation);
    out.general = 0u;
    out.local = float2(0.0);
    return out;
}

fragment float4 poly_sprite_fragment(
    PolySpriteVaryings in [[stage_in]],
    device const PolySprite *poly_sprites [[buffer(BufferIndexPrimitives)]],
    device const ClipRect *clips [[buffer(BufferIndexClips)]],
    constant Uniforms &uniforms [[buffer(BufferIndexUniforms)]],
    texture2d<float> image [[texture(TextureIndexMask)]])
{
    constexpr sampler linear_sampler(coord::normalized, address::clamp_to_edge, filter::linear, mip_filter::linear);

    PolySprite sprite = poly_sprites[in.sprite];
    if (in.transform_clip != 0u && in.general == 0u)
        sprite = map_poly_sprite(sprite, scale_offset(clips[in.transform_clip]));
    float2 size = float2(image.get_width(), image.get_height());
    float4 texel;
    if (sprite.nearest != 0u)
    {
        float2 first = sprite.source.xy;
        float2 last = sprite.source.xy + sprite.source.zw - 1.0;
        texel = image.read(uint2(clamp(floor(in.texel), first, last)));
    }
    else
    {
        float2 lo = sprite.source.xy + 0.5;
        float2 hi = max(lo, sprite.source.xy + sprite.source.zw - 0.5);
        texel = image.sample(linear_sampler, clamp(in.texel, lo, hi) / size);
    }

    texel = sprite_alpha(texel, sprite.alpha);
    float2 point = window_point(in.position, uniforms);
    float coverage = sprite.tint.a;
    if (in.general != 0u)
    {
        ClipRect clip = clips[in.transform_clip];
        if (!in_box(point, clip.bounds))
            return float4(0.0);
        coverage *= edge_coverage(in.local, sprite.bounds, sprite.corner_radii, inverse_linear(clip.transform));
    }
    else if (any(sprite.corner_radii != 0.0) || !is_aligned(sprite.bounds))
    {
        coverage *= saturate(antialias_threshold - rounded_rect_sdf(point, sprite.bounds, sprite.corner_radii));
    }
    if (in.rounded_clip != 0u)
        coverage *= clip_coverage(point, clips, in.rounded_clip, uniforms);
    return float4(texel.rgb * sprite.tint.rgb, texel.a) * coverage;
}
