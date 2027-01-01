// Adapted for Fuju.rs from Fuju.hlsl, Copyright 2026 Tryanks, Apache-2.0.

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
    uint texture_id;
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
    uint texture_id;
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


cbuffer Uniforms : register(b0)
{
    float2 viewport;
    uint clip_count;
    float text_contrast;
    float2 origin;
    float2 reserved1;
    float4 text_gamma;
};


StructuredBuffer<Quad> quads : register(t0);
StructuredBuffer<MonoSprite> sprites : register(t1);
StructuredBuffer<ClipRect> clips : register(t2);
Texture2D<float> mask : register(t3);
StructuredBuffer<Shadow> shadows : register(t4);

StructuredBuffer<PolySprite> poly_sprites : register(t6);

Texture2D<float4> image : register(t8);

SamplerState linear_sampler : register(s0);

static const float antialias_threshold = 0.5;


float4 to_clip_space(float2 position)
{
    return float4((position - origin) / viewport * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

float2 window_point(float4 position)
{
    return position.xy + origin;
}

float2 unit_corner(uint vertex_id)
{
    return float2(float(vertex_id & 1u), float((vertex_id >> 1) & 1u));
}

float2 clamp_corner(uint vertex_id, float2 lo, float2 hi, float4 clip_bounds)
{
    lo = max(lo, clip_bounds.xy);
    hi = min(hi, clip_bounds.xy + clip_bounds.zw);
    if (any(hi <= lo))
        return lo;
    return lerp(lo, hi, unit_corner(vertex_id));
}

uint checked_clip(uint clip)
{
    return clip < clip_count ? clip : 0u;
}


bool is_scale_translate(ClipRect clip)
{
    return clip.transform.y == 0.0 && clip.transform.z == 0.0 && clip.transform.x == clip.transform.w && clip.transform.x > 0.0;
}

float4 scale_offset(ClipRect clip)
{
    return float4(clip.transform.x, clip.transform_offset.xy, 0.0);
}

bool is_identity(float4 t)
{
    return t.x == 1.0 && t.y == 0.0 && t.z == 0.0;
}

float4 inverse_linear(float4 m)
{
    return float4(m.w, -m.y, -m.z, m.x) / (m.x * m.w - m.y * m.z);
}

float2 map_point(ClipRect clip, float2 p)
{
    return float2(clip.transform.x * p.x + clip.transform.z * p.y, clip.transform.y * p.x + clip.transform.w * p.y) +
        clip.transform_offset.xy;
}

float4 map_bounds(ClipRect clip, float4 r)
{
    float2 half_size = r.zw * 0.5;
    float2 centre = map_point(clip, r.xy + half_size);
    float2 extent = float2(abs(clip.transform.x) * half_size.x + abs(clip.transform.z) * half_size.y,
        abs(clip.transform.y) * half_size.x + abs(clip.transform.w) * half_size.y);
    return float4(centre - extent, extent * 2.0);
}

float2 local_margin(float4 inverse)
{
    return float2(length(float2(inverse.x, inverse.z)), length(float2(inverse.y, inverse.w)));
}

float antialias_width(float4 inverse, float2 n)
{
    return length(float2(n.x * inverse.x + n.y * inverse.y, n.x * inverse.z + n.y * inverse.w));
}

bool in_box(float2 p, float4 box)
{
    return all(p >= box.xy) && all(p < box.xy + box.zw);
}

bool is_aligned(float4 r)
{
    float4 edges = float4(r.xy, r.xy + r.zw);
    return all(floor(edges) == edges);
}

bool keeps_texels(float4 t)
{
    return t.x == 1.0 && all(floor(t.yz) == t.yz);
}

float4 map_rect(float4 r, float4 t)
{
    return float4(r.xy * t.x + t.yz, r.zw * t.x);
}

uint transform_clip(uint clip_index, ClipRect clip)
{
    return is_identity(scale_offset(clip)) && is_scale_translate(clip) ? 0u : clip_index;
}

float4 premultiply(float4 color)
{
    return float4(color.rgb * color.a, color.a);
}

float pick_corner_radius(float2 center_to_point, float4 radii)
{
    float2 side = center_to_point.x < 0.0 ? radii.xw : radii.yz;
    return center_to_point.y < 0.0 ? side.x : side.y;
}

float rounded_rect_sdf_impl(float2 corner_center_to_point, float corner_radius)
{
    float square = max(corner_center_to_point.x, corner_center_to_point.y);
    float outside = length(max((float2)0.0, corner_center_to_point));
    float inside = min(0.0, square);
    return corner_radius == 0.0 ? square : outside + inside - corner_radius;
}

float rounded_rect_sdf(float2 p, float4 bounds, float4 radii)
{
    float2 half_size = bounds.zw * 0.5;
    float2 center_to_point = p - (bounds.xy + half_size);
    float corner_radius = pick_corner_radius(center_to_point, radii);
    float2 corner_to_point = abs(center_to_point) - half_size;
    return rounded_rect_sdf_impl(corner_to_point + corner_radius, corner_radius);
}

float2 rounded_rect_normal(float2 p, float4 bounds, float4 radii)
{
    float2 half_size = bounds.zw * 0.5;
    float2 center_to_point = p - (bounds.xy + half_size);
    float corner_radius = pick_corner_radius(center_to_point, radii);
    float2 k = abs(center_to_point) - half_size + corner_radius;
    float2 side = float2(center_to_point.x < 0.0 ? -1.0 : 1.0, center_to_point.y < 0.0 ? -1.0 : 1.0);
    float2 normal = k.x > k.y ? float2(side.x, 0.0) : float2(0.0, side.y);
    if (corner_radius > 0.0 && k.x > 0.0 && k.y > 0.0)
        normal = side * k / length(k);
    return normal;
}

float edge_coverage(float2 local, float4 bounds, float4 radii, float4 inverse)
{
    float w = antialias_width(inverse, rounded_rect_normal(local, bounds, radii));
    return saturate(antialias_threshold - rounded_rect_sdf(local, bounds, radii) / w);
}

bool is_identity_frame(ClipRect clip)
{
    return clip.frame_offset.z == 0.0 && all(clip.frame == float4(1.0, 0.0, 0.0, 1.0)) && all(clip.frame_offset.xy == (float2)0.0);
}

bool needs_shape(ClipRect clip)
{
    return clip.outer != 0u || any(clip.corner_radii != 0.0) || !is_identity_frame(clip) ||
        any(clip.shape != clip.bounds);
}

float shape_coverage(float2 p, ClipRect clip)
{
    float coverage;
    if (is_identity_frame(clip))
    {
        coverage = saturate(antialias_threshold - rounded_rect_sdf(p, clip.shape, clip.corner_radii));
    }
    else
    {
        float2 q = float2(clip.frame.x * p.x + clip.frame.z * p.y, clip.frame.y * p.x + clip.frame.w * p.y) +
            clip.frame_offset.xy;
        coverage = edge_coverage(q, clip.shape, clip.corner_radii, clip.frame);
        if (clip.frame_offset.z != 0.0)
            coverage *= saturate((clip.frame_offset.w - q.x) * clip.frame_offset.z);
    }

    return coverage;
}

float clip_coverage(float2 p, uint index)
{
    float coverage = 1.0;
    [loop]
    for (uint i = 0u; i < clip_count; i++)
    {
        if (index == 0u || index >= clip_count)
            break;
        ClipRect clip = clips[index];
        coverage = min(coverage, shape_coverage(p, clip));
        index = clip.outer < index ? clip.outer : 0u;
    }

    return coverage;
}

float quarter_ellipse_sdf(float2 p, float2 radii)
{
    float2 circle_vector = p / radii;
    float unit_circle_sdf = length(circle_vector) - 1.0;
    return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}


Quad map_quad(Quad q, float4 t)
{
    q.bounds = map_rect(q.bounds, t);
    q.corner_radii *= t.x;
    q.border_widths *= t.x;
    return q;
}

Shadow map_shadow(Shadow s, float4 t)
{
    s.bounds = map_rect(s.bounds, t);
    s.corner_radii *= t.x;
    s.shape_bounds = map_rect(s.shape_bounds, t);
    s.shape_radii *= t.x;
    s.sigma *= t.x;
    return s;
}


float2 sprite_texel(float2 p, float4 bounds, float4 source, uint orientation)
{
    float2 uv = (p - bounds.xy) / bounds.zw;
    uv = (orientation & 4u) != 0u ? uv.yx : uv;
    uv.x = (orientation & 1u) != 0u ? 1.0 - uv.x : uv.x;
    uv.y = (orientation & 2u) != 0u ? 1.0 - uv.y : uv.y;
    return source.xy + uv * source.zw;
}

float4 sprite_alpha(float4 texel, uint alpha)
{
    float4 straight = float4(texel.rgb * texel.a, texel.a);
    return alpha == 1u ? straight : alpha == 2u ? float4(texel.rgb, 1.0) : texel;
}

PolySprite map_poly_sprite(PolySprite p, float4 t)
{
    p.bounds = map_rect(p.bounds, t);
    p.corner_radii *= t.x;
    return p;
}


struct QuadVaryings
{
    float4 position : SV_Position;
    nointerpolation uint quad : QUAD;
    nointerpolation uint rounded_clip : ROUNDED_CLIP;
    nointerpolation uint simple : SIMPLE;
    nointerpolation uint transform_clip : TRANSFORM_CLIP;
    nointerpolation uint general : GENERAL;
    float2 local : LOCAL;
};

QuadVaryings quad_vertex(uint vertex_id : SV_VertexID, uint instance : INSTANCE)
{
    Quad quad = quads[instance];
    uint clip_index = checked_clip(quad.clip);
    ClipRect clip = clips[clip_index];
    bool rounded_clip = needs_shape(clip);
    QuadVaryings output;
    output.quad = instance;
    output.rounded_clip = rounded_clip ? clip_index : 0u;
    output.transform_clip = transform_clip(clip_index, clip);
    if (!is_scale_translate(clip))
    {
        float2 margin = local_margin(inverse_linear(clip.transform));
        float2 lo = quad.bounds.xy - margin;
        float2 hi = quad.bounds.xy + quad.bounds.zw + margin;
        output.local = lerp(lo, hi, unit_corner(vertex_id));
        output.position = to_clip_space(map_point(clip, output.local));
        output.simple = 0u;
        output.general = 1u;
        return output;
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

    output.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds));
    output.simple = (!shaped && aligned && !rounded_clip) ? 1u : 0u;
    output.general = 0u;
    output.local = (float2)0.0;
    return output;
}

// A port of GPUI's quad shading (crates/gpui_apple/src/shaders.metal at ed8dc1b6), done in
// premultiplied space so that a transparent fill does not darken the inner edge of a border.
float4 shade_quad(float2 p, Quad quad)
{
    float4 background = premultiply(quad.background);

    float2 half_size = quad.bounds.zw * 0.5;
    float2 center_to_point = p - (quad.bounds.xy + half_size);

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
        float2 ellipse_radii = max((float2)0.0, corner_radius.xx - reduced_border);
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
        color = lerp(background, border_over_background, saturate(antialias_threshold - inner_sdf));
    }

    return color * saturate(antialias_threshold - outer_sdf);
}

float4 quad_fragment(QuadVaryings input) : SV_Target
{
    Quad quad = quads[input.quad];
    if (input.simple != 0u)
        return premultiply(quad.background);
    float2 p = window_point(input.position);
    float4 color = (float4)0.0;
    if (input.general != 0u)
    {
        ClipRect clip = clips[input.transform_clip];
        if (!in_box(p, clip.bounds))
            return (float4)0.0;
        float4 inverse = inverse_linear(clip.transform);
        float w = antialias_width(inverse, rounded_rect_normal(input.local, quad.bounds, quad.corner_radii));
        quad.bounds /= w;
        quad.corner_radii /= w;
        quad.border_widths /= w;
        color = shade_quad(input.local / w, quad);
    }
    else
    {
        if (input.transform_clip != 0u)
            quad = map_quad(quad, scale_offset(clips[input.transform_clip]));
        color = shade_quad(p, quad);
    }

    if (input.rounded_clip != 0u)
        color *= clip_coverage(p, input.rounded_clip);
    return color;
}


struct SpriteVaryings
{
    float4 position : SV_Position;
    float2 texel : TEXEL;
    nointerpolation uint sprite : SPRITE;
    nointerpolation uint rounded_clip : ROUNDED_CLIP;
    nointerpolation uint filtered : FILTERED;
    nointerpolation uint general : GENERAL;
    float2 local : LOCAL;
};

SpriteVaryings mono_sprite_vertex(uint vertex_id : SV_VertexID, uint instance : INSTANCE)
{
    MonoSprite sprite = sprites[instance];
    uint clip_index = checked_clip(sprite.clip);
    ClipRect clip = clips[clip_index];
    SpriteVaryings output;
    output.sprite = instance;
    output.rounded_clip = needs_shape(clip) ? clip_index : 0u;
    if (!is_scale_translate(clip))
    {
        float2 margin = local_margin(inverse_linear(clip.transform));
        float2 lo = sprite.bounds.xy - margin;
        float2 hi = sprite.bounds.xy + sprite.bounds.zw + margin;
        output.local = lerp(lo, hi, unit_corner(vertex_id));
        output.position = to_clip_space(map_point(clip, output.local));
        output.texel = sprite.source.xy + (output.local - sprite.bounds.xy) * (sprite.source.zw / sprite.bounds.zw);
        output.filtered = 1u;
        output.general = clip_index;
        return output;
    }

    sprite.bounds = map_rect(sprite.bounds, scale_offset(clip));
    float2 lo = sprite.bounds.xy;
    float2 hi = sprite.bounds.xy + sprite.bounds.zw;
    float2 position = clamp_corner(vertex_id, lo, hi, clip.bounds);
    output.position = to_clip_space(position);
    output.texel = sprite.source.xy + (position - lo) * (sprite.source.zw / sprite.bounds.zw);
    output.filtered = keeps_texels(scale_offset(clip)) ? 0u : 1u;
    output.general = 0u;
    output.local = (float2)0.0;
    return output;
}

float sample_mask(float2 texel, float4 source)
{
    float2 lo = source.xy + 0.5;
    float2 hi = max(lo, source.xy + source.zw - 0.5);
    float2 f = clamp(texel, lo, hi) - 0.5;
    float2 base = floor(f);
    float2 t = f - base;
    uint width;
    uint height;
    mask.GetDimensions(width, height);
    int2 limit = int2(width, height) - 1;
    int2 p0 = min(int2(base), limit);
    int2 p1 = min(int2(base) + 1, limit);
    float top = lerp(mask.Load(int3(p0.x, p0.y, 0)), mask.Load(int3(p1.x, p0.y, 0)), t.x);
    float bottom = lerp(mask.Load(int3(p0.x, p1.y, 0)), mask.Load(int3(p1.x, p1.y, 0)), t.x);
    return lerp(top, bottom, t.y);
}

float correct_coverage(float coverage, float3 color)
{
    float contrast = text_contrast * saturate(3.0 - 4.0 * dot(color, float3(0.30, 0.59, 0.11)));
    float intensity = dot(color, float3(0.25, 0.5, 0.25));
    float a = coverage * (contrast + 1.0) / (coverage * contrast + 1.0);
    float4 g = text_gamma;
    return a + a * (1.0 - a) * ((g.x * intensity + g.y) * a + (g.z * intensity + g.w));
}

float4 mono_sprite_fragment(SpriteVaryings input) : SV_Target
{
    MonoSprite sprite = sprites[input.sprite];
    float coverage;
    if (input.filtered != 0u)
    {
        coverage = sample_mask(input.texel, sprite.source);
    }
    else
    {
        float2 first = sprite.source.xy;
        float2 last = sprite.source.xy + sprite.source.zw - 1.0;
        coverage = mask.Load(int3(int2(clamp(floor(input.texel), first, last)), 0));
    }

    float alpha = sprite.color.a * (sprite.reserved0 == 0u ? correct_coverage(coverage, sprite.color.rgb) : coverage);
    float2 p = window_point(input.position);
    if (input.general != 0u)
    {
        ClipRect clip = clips[input.general];
        if (!in_box(p, clip.bounds))
            return (float4)0.0;
        alpha *= edge_coverage(input.local, sprite.bounds, (float4)0.0, inverse_linear(clip.transform));
    }
    if (input.rounded_clip != 0u)
        alpha *= clip_coverage(p, input.rounded_clip);
    return float4(sprite.color.rgb * alpha, alpha);
}



float erf_approx(float x)
{
    float a = abs(x);
    float t = 1.0 / (1.0 + 0.3275911 * a);
    float poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    float y = 1.0 - poly * exp(-a * a);
    return x < 0.0 ? -y : y;
}

float row_coverage(float x0, float x1, float px, float k)
{
    if (x1 <= x0)
        return 0.0;
    return 0.5 * (erf_approx((x1 - px) * k) - erf_approx((x0 - px) * k));
}

float band_coverage(float2 p, float band_lo, float band_hi, float centre_y, float r, float x0, float x1, float sigma, float k)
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
    [unroll]
    for (int i = 1; i <= 6; i++)
    {
        float y = i == 6 ? hi : centre_y + side * r * cos(angle_lo + step_angle * float(i));
        float next = erf_approx((y - p.y) * k);
        float dy = abs(0.5 * (previous_y + y) - centre_y);
        float band_inset = r - sqrt(max(0.0, r * r - dy * dy));
        total += 0.5 * abs(next - previous) * row_coverage(x0 + band_inset, x1 - band_inset, p.x, k);
        previous = next;
        previous_y = y;
    }

    return total;
}

float blurred_rounded_rect(float2 p, float4 rect, float4 radii, float sigma)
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
    float4 position : SV_Position;
    nointerpolation uint shadow : SHADOW;
    nointerpolation uint rounded_clip : ROUNDED_CLIP;
    nointerpolation uint transform_clip : TRANSFORM_CLIP;
    nointerpolation uint general : GENERAL;
    float2 local : LOCAL;
};

ShadowVaryings shadow_vertex(uint vertex_id : SV_VertexID, uint instance : INSTANCE)
{
    Shadow shadow = shadows[instance];
    uint clip_index = checked_clip(shadow.clip);
    ClipRect clip = clips[clip_index];
    bool general = !is_scale_translate(clip);
    if (!general)
        shadow = map_shadow(shadow, scale_offset(clip));

    float2 margin = general ? local_margin(inverse_linear(clip.transform)) : (float2)1.0;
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

    ShadowVaryings output;
    output.shadow = instance;
    output.rounded_clip = needs_shape(clip) ? clip_index : 0u;
    output.transform_clip = transform_clip(clip_index, clip);
    if (general)
    {
        output.local = lerp(lo, hi, unit_corner(vertex_id));
        output.position = to_clip_space(map_point(clip, output.local));
        output.general = 1u;
        return output;
    }

    output.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds));
    output.general = 0u;
    output.local = (float2)0.0;
    return output;
}

float4 shadow_fragment(ShadowVaryings input) : SV_Target
{
    Shadow shadow = shadows[input.shadow];
    float2 window = window_point(input.position);
    float2 p = window;
    if (input.general != 0u)
    {
        ClipRect clip = clips[input.transform_clip];
        if (!in_box(window, clip.bounds))
            return (float4)0.0;
        float w = antialias_width(inverse_linear(clip.transform), rounded_rect_normal(input.local, shadow.bounds, shadow.corner_radii));
        shadow.bounds /= w;
        shadow.corner_radii /= w;
        shadow.shape_bounds /= w;
        shadow.shape_radii /= w;
        shadow.sigma /= w;
        p = input.local / w;
    }
    else if (input.transform_clip != 0u)
    {
        shadow = map_shadow(shadow, scale_offset(clips[input.transform_clip]));
    }

    float box = saturate(antialias_threshold - rounded_rect_sdf(p, shadow.bounds, shadow.corner_radii));
    float shape = shadow.sigma > 0.0
        ? blurred_rounded_rect(p, shadow.shape_bounds, shadow.shape_radii, shadow.sigma)
        : (shadow.shape_bounds.z > 0.0 && shadow.shape_bounds.w > 0.0
            ? saturate(antialias_threshold - rounded_rect_sdf(p, shadow.shape_bounds, shadow.shape_radii))
            : 0.0);

    float alpha = shadow.inset != 0u ? (1.0 - shape) * box : shape * (1.0 - box);
    alpha *= shadow.color.a;
    if (input.rounded_clip != 0u)
        alpha *= clip_coverage(window, input.rounded_clip);
    return float4(shadow.color.rgb * alpha, alpha);
}



struct PolySpriteVaryings
{
    float4 position : SV_Position;
    float2 texel : TEXEL;
    nointerpolation uint sprite : SPRITE;
    nointerpolation uint rounded_clip : ROUNDED_CLIP;
    nointerpolation uint transform_clip : TRANSFORM_CLIP;
    nointerpolation uint general : GENERAL;
    float2 local : LOCAL;
};

PolySpriteVaryings poly_sprite_vertex(uint vertex_id : SV_VertexID, uint instance : INSTANCE)
{
    PolySprite sprite = poly_sprites[instance];
    uint clip_index = checked_clip(sprite.clip);
    ClipRect clip = clips[clip_index];
    PolySpriteVaryings output;
    output.sprite = instance;
    output.rounded_clip = needs_shape(clip) ? clip_index : 0u;
    output.transform_clip = transform_clip(clip_index, clip);
    if (!is_scale_translate(clip))
    {
        float2 margin = local_margin(inverse_linear(clip.transform));
        float2 lo = sprite.bounds.xy - margin;
        float2 hi = sprite.bounds.xy + sprite.bounds.zw + margin;
        output.local = lerp(lo, hi, unit_corner(vertex_id));
        output.position = to_clip_space(map_point(clip, output.local));
        output.texel = sprite_texel(output.local, sprite.bounds, sprite.source, sprite.orientation);
        output.general = 1u;
        return output;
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
    output.position = to_clip_space(position);
    output.texel = sprite_texel(position, sprite.bounds, sprite.source, sprite.orientation);
    output.general = 0u;
    output.local = (float2)0.0;
    return output;
}

float4 poly_sprite_fragment(PolySpriteVaryings input) : SV_Target
{
    PolySprite sprite = poly_sprites[input.sprite];
    if (input.transform_clip != 0u && input.general == 0u)
        sprite = map_poly_sprite(sprite, scale_offset(clips[input.transform_clip]));
    float2 size;
    image.GetDimensions(size.x, size.y);
    float2 lo = sprite.source.xy + 0.5;
    float2 hi = max(lo, sprite.source.xy + sprite.source.zw - 0.5);
    float4 texel = image.Sample(linear_sampler, clamp(input.texel, lo, hi) / size);
    if (sprite.nearest != 0u)
    {
        float2 first = sprite.source.xy;
        float2 last = sprite.source.xy + sprite.source.zw - 1.0;
        texel = image.Load(int3(int2(clamp(floor(input.texel), first, last)), 0));
    }

    texel = sprite_alpha(texel, sprite.alpha);
    float2 p = window_point(input.position);
    float coverage = sprite.tint.a;
    if (input.general != 0u)
    {
        ClipRect clip = clips[input.transform_clip];
        if (!in_box(p, clip.bounds))
            return (float4)0.0;
        coverage *= edge_coverage(input.local, sprite.bounds, sprite.corner_radii, inverse_linear(clip.transform));
    }
    else if (any(sprite.corner_radii != 0.0) || !is_aligned(sprite.bounds))
    {
        coverage *= saturate(antialias_threshold - rounded_rect_sdf(p, sprite.bounds, sprite.corner_radii));
    }
    if (input.rounded_clip != 0u)
        coverage *= clip_coverage(p, input.rounded_clip);
    return float4(texel.rgb * sprite.tint.rgb, texel.a) * coverage;
}
