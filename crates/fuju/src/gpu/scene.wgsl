// Adapted from Fuju.wgsl, eimsound/Fuju. Copyright 2026 Tryanks, Apache-2.0.

struct Quad {
    order: u32,
    clip: u32,
    reserved0: u32,
    reserved1: u32,
    bounds: vec4<f32>,
    background: vec4<f32>,
    border_color: vec4<f32>,
    corner_radii: vec4<f32>,
    border_widths: vec4<f32>,
}

struct MonoSprite {
    order: u32,
    clip: u32,
    texture_id: u32,
    reserved0: u32,
    bounds: vec4<f32>,
    color: vec4<f32>,
    source: vec4<f32>,
}

struct ClipRect {
    bounds: vec4<f32>,
    corner_radii: vec4<f32>,
    transform: vec4<f32>,
    transform_offset: vec4<f32>,
    shape: vec4<f32>,
    frame: vec4<f32>,
    frame_offset: vec4<f32>,
    outer: u32,
    reserved0: u32,
    reserved1: u32,
    reserved2: u32,
}

struct Shadow {
    order: u32,
    clip: u32,
    layer: u32,
    inset: u32,
    bounds: vec4<f32>,
    corner_radii: vec4<f32>,
    shape_bounds: vec4<f32>,
    shape_radii: vec4<f32>,
    color: vec4<f32>,
    sigma: f32,
    reserved0: f32,
    reserved1: f32,
    reserved2: f32,
}

struct PolySprite {
    order: u32,
    clip: u32,
    texture_id: u32,
    layer: u32,
    bounds: vec4<f32>,
    source: vec4<f32>,
    corner_radii: vec4<f32>,
    tint: vec4<f32>,
    nearest: u32,
    orientation: u32,
    alpha: u32,
    reserved0: u32,
}

struct Uniforms {
    viewport: vec2<f32>,
    clip_count: u32,
    text_contrast: f32,
    origin: vec2<f32>,
    reserved1: vec2<f32>,
    text_gamma: vec4<f32>,
}

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

@group(1) @binding(0) var bound_texture: texture_2d<f32>;
@group(1) @binding(1) var linear_sampler: sampler;

const antialias_threshold: f32 = 0.5;


fn to_clip_space(position: vec2<f32>) -> vec4<f32> {
    return vec4<f32>((position - uniforms.origin) / uniforms.viewport * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

fn window_point(frag_position: vec4<f32>) -> vec2<f32> {
    return frag_position.xy + uniforms.origin;
}

fn unit_corner(vertex_id: u32) -> vec2<f32> {
    return vec2<f32>(f32(vertex_id & 1u), f32((vertex_id >> 1u) & 1u));
}

fn clamp_corner(vertex_id: u32, lo_in: vec2<f32>, hi_in: vec2<f32>, clip_bounds: vec4<f32>) -> vec2<f32> {
    let lo = max(lo_in, clip_bounds.xy);
    let hi = min(hi_in, clip_bounds.xy + clip_bounds.zw);
    if (any(hi <= lo)) {
        return lo;
    }
    return mix(lo, hi, unit_corner(vertex_id));
}

fn checked_clip(clip: u32) -> u32 {
    return select(0u, clip, clip < uniforms.clip_count);
}


fn is_scale_translate(clip: ClipRect) -> bool {
    return clip.transform.y == 0.0 && clip.transform.z == 0.0 && clip.transform.x == clip.transform.w && clip.transform.x > 0.0;
}

fn scale_offset(clip: ClipRect) -> vec4<f32> {
    return vec4<f32>(clip.transform.x, clip.transform_offset.xy, 0.0);
}

fn is_identity(t: vec4<f32>) -> bool {
    return t.x == 1.0 && t.y == 0.0 && t.z == 0.0;
}

fn inverse_linear(m: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(m.w, -m.y, -m.z, m.x) / (m.x * m.w - m.y * m.z);
}

fn map_point(clip: ClipRect, p: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(clip.transform.x * p.x + clip.transform.z * p.y, clip.transform.y * p.x + clip.transform.w * p.y) +
        clip.transform_offset.xy;
}

fn map_bounds(clip: ClipRect, r: vec4<f32>) -> vec4<f32> {
    let half_size = r.zw * 0.5;
    let centre = map_point(clip, r.xy + half_size);
    let extent = vec2<f32>(abs(clip.transform.x) * half_size.x + abs(clip.transform.z) * half_size.y,
        abs(clip.transform.y) * half_size.x + abs(clip.transform.w) * half_size.y);
    return vec4<f32>(centre - extent, extent * 2.0);
}

fn local_margin(inverse: vec4<f32>) -> vec2<f32> {
    return vec2<f32>(length(vec2<f32>(inverse.x, inverse.z)), length(vec2<f32>(inverse.y, inverse.w)));
}

fn antialias_width(inverse: vec4<f32>, n: vec2<f32>) -> f32 {
    return length(vec2<f32>(n.x * inverse.x + n.y * inverse.y, n.x * inverse.z + n.y * inverse.w));
}

fn in_box(point: vec2<f32>, box: vec4<f32>) -> bool {
    return all(point >= box.xy) && all(point < box.xy + box.zw);
}

fn is_aligned(r: vec4<f32>) -> bool {
    let edges = vec4<f32>(r.xy, r.xy + r.zw);
    return all(floor(edges) == edges);
}

fn keeps_texels(t: vec4<f32>) -> bool {
    return t.x == 1.0 && all(floor(t.yz) == t.yz);
}

fn map_rect(r: vec4<f32>, t: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(r.xy * t.x + t.yz, r.zw * t.x);
}

fn transform_clip(clip_index: u32, clip: ClipRect) -> u32 {
    return select(clip_index, 0u, is_identity(scale_offset(clip)) && is_scale_translate(clip));
}

fn premultiply(color: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(color.rgb * color.a, color.a);
}

fn pick_corner_radius(center_to_point: vec2<f32>, radii: vec4<f32>) -> f32 {
    if (center_to_point.x < 0.0) {
        return select(radii.w, radii.x, center_to_point.y < 0.0);
    }
    return select(radii.z, radii.y, center_to_point.y < 0.0);
}

fn rounded_rect_sdf_impl(corner_center_to_point: vec2<f32>, corner_radius: f32) -> f32 {
    if (corner_radius == 0.0) {
        return max(corner_center_to_point.x, corner_center_to_point.y);
    }

    let outside = length(max(vec2<f32>(0.0), corner_center_to_point));
    let inside = min(0.0, max(corner_center_to_point.x, corner_center_to_point.y));
    return outside + inside - corner_radius;
}

fn rounded_rect_sdf(point: vec2<f32>, bounds: vec4<f32>, radii: vec4<f32>) -> f32 {
    let half_size = bounds.zw * 0.5;
    let center_to_point = point - (bounds.xy + half_size);
    let corner_radius = pick_corner_radius(center_to_point, radii);
    let corner_to_point = abs(center_to_point) - half_size;
    return rounded_rect_sdf_impl(corner_to_point + corner_radius, corner_radius);
}

fn rounded_rect_normal(point: vec2<f32>, bounds: vec4<f32>, radii: vec4<f32>) -> vec2<f32> {
    let half_size = bounds.zw * 0.5;
    let center_to_point = point - (bounds.xy + half_size);
    let corner_radius = pick_corner_radius(center_to_point, radii);
    let k = abs(center_to_point) - half_size + corner_radius;
    let side = vec2<f32>(select(1.0, -1.0, center_to_point.x < 0.0), select(1.0, -1.0, center_to_point.y < 0.0));
    if (corner_radius > 0.0 && k.x > 0.0 && k.y > 0.0) {
        return side * k / length(k);
    }
    return select(vec2<f32>(0.0, side.y), vec2<f32>(side.x, 0.0), k.x > k.y);
}

fn edge_coverage(local: vec2<f32>, bounds: vec4<f32>, radii: vec4<f32>, inverse: vec4<f32>) -> f32 {
    let w = antialias_width(inverse, rounded_rect_normal(local, bounds, radii));
    return saturate(antialias_threshold - rounded_rect_sdf(local, bounds, radii) / w);
}

fn is_identity_frame(clip: ClipRect) -> bool {
    return clip.frame_offset.z == 0.0 && all(clip.frame == vec4<f32>(1.0, 0.0, 0.0, 1.0)) && all(clip.frame_offset.xy == vec2<f32>(0.0));
}

fn needs_shape(clip: ClipRect) -> bool {
    return clip.outer != 0u || any(clip.corner_radii != vec4<f32>(0.0)) || !is_identity_frame(clip) ||
        any(clip.shape != clip.bounds);
}

fn shape_coverage(point: vec2<f32>, clip: ClipRect) -> f32 {
    if (is_identity_frame(clip)) {
        return saturate(antialias_threshold - rounded_rect_sdf(point, clip.shape, clip.corner_radii));
    }
    let q = vec2<f32>(clip.frame.x * point.x + clip.frame.z * point.y, clip.frame.y * point.x + clip.frame.w * point.y) +
        clip.frame_offset.xy;
    let coverage = edge_coverage(q, clip.shape, clip.corner_radii, clip.frame);
    if (clip.frame_offset.z != 0.0) {
        return coverage * saturate((clip.frame_offset.w - q.x) * clip.frame_offset.z);
    }
    return coverage;
}

fn clip_coverage(point: vec2<f32>, index_in: u32) -> f32 {
    var coverage = 1.0;
    var index = index_in;
    for (var i = 0u; i < uniforms.clip_count; i++) {
        if (index == 0u || index >= uniforms.clip_count) {
            break;
        }
        let clip = load_clip(index);
        coverage = min(coverage, shape_coverage(point, clip));
        index = select(0u, clip.outer, clip.outer < index);
    }

    return coverage;
}

fn quarter_ellipse_sdf(point: vec2<f32>, radii: vec2<f32>) -> f32 {
    let circle_vector = point / radii;
    let unit_circle_sdf = length(circle_vector) - 1.0;
    return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}


fn map_quad(q_in: Quad, t: vec4<f32>) -> Quad {
    var q = q_in;
    q.bounds = map_rect(q.bounds, t);
    q.corner_radii *= t.x;
    q.border_widths *= t.x;
    return q;
}

fn map_shadow(s_in: Shadow, t: vec4<f32>) -> Shadow {
    var s = s_in;
    s.bounds = map_rect(s.bounds, t);
    s.corner_radii *= t.x;
    s.shape_bounds = map_rect(s.shape_bounds, t);
    s.shape_radii *= t.x;
    s.sigma *= t.x;
    return s;
}

fn sprite_texel(p: vec2<f32>, bounds: vec4<f32>, source: vec4<f32>, orientation: u32) -> vec2<f32> {
    var uv = (p - bounds.xy) / bounds.zw;
    uv = select(uv, uv.yx, (orientation & 4u) != 0u);
    uv.x = select(uv.x, 1.0 - uv.x, (orientation & 1u) != 0u);
    uv.y = select(uv.y, 1.0 - uv.y, (orientation & 2u) != 0u);
    return source.xy + uv * source.zw;
}

fn sprite_alpha(texel: vec4<f32>, alpha: u32) -> vec4<f32> {
    let straight = vec4<f32>(texel.rgb * texel.a, texel.a);
    return select(select(texel, vec4<f32>(texel.rgb, 1.0), alpha == 2u), straight, alpha == 1u);
}

fn map_poly_sprite(p_in: PolySprite, t: vec4<f32>) -> PolySprite {
    var p = p_in;
    p.bounds = map_rect(p.bounds, t);
    p.corner_radii *= t.x;
    return p;
}


struct QuadVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat, either) quad: u32,
    @location(1) @interpolate(flat, either) rounded_clip: u32,
    @location(2) @interpolate(flat, either) simple: u32,
    @location(3) @interpolate(flat, either) transform_clip: u32,
    @location(4) @interpolate(flat, either) general: u32,
    @location(5) local: vec2<f32>,
}

@vertex
fn quad_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> QuadVaryings {
    var quad = load_quad(instance_id);
    let clip_index = checked_clip(quad.clip);
    let clip = load_clip(clip_index);
    let rounded_clip = needs_shape(clip);
    var output: QuadVaryings;
    output.quad = instance_id;
    output.rounded_clip = select(0u, clip_index, rounded_clip);
    output.transform_clip = transform_clip(clip_index, clip);
    if (!is_scale_translate(clip)) {
        let margin = local_margin(inverse_linear(clip.transform));
        let lo = quad.bounds.xy - margin;
        let hi = quad.bounds.xy + quad.bounds.zw + margin;
        output.local = mix(lo, hi, unit_corner(vertex_id));
        output.position = to_clip_space(map_point(clip, output.local));
        output.simple = 0u;
        output.general = 1u;
        return output;
    }

    quad = map_quad(quad, scale_offset(clip));
    var lo = quad.bounds.xy;
    var hi = quad.bounds.xy + quad.bounds.zw;
    let shaped = any(quad.corner_radii != vec4<f32>(0.0)) || any(quad.border_widths != vec4<f32>(0.0));
    let aligned = is_aligned(quad.bounds);

    if (shaped || !aligned) {
        lo -= vec2<f32>(1.0);
        hi += vec2<f32>(1.0);
    }

    output.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds));
    output.simple = select(0u, 1u, !shaped && aligned && !rounded_clip);
    output.general = 0u;
    output.local = vec2<f32>(0.0);
    return output;
}

// Premultiplied colour of a quad at a pixel centre, including the coverage of its outer edge. A port of GPUI's quad
// shading (crates/gpui_apple/src/shaders.metal at ed8dc1b6), done in premultiplied space so that a transparent fill
// does not darken the inner edge of a border.
fn shade_quad(point: vec2<f32>, quad: Quad) -> vec4<f32> {
    let background = premultiply(quad.background);

    let half_size = quad.bounds.zw * 0.5;
    let center_to_point = point - (quad.bounds.xy + half_size);

    let corner_radius = pick_corner_radius(center_to_point, quad.corner_radii);

    let border = vec2<f32>(
        select(quad.border_widths.z, quad.border_widths.x, center_to_point.x < 0.0),
        select(quad.border_widths.w, quad.border_widths.y, center_to_point.y < 0.0));

    let reduced_border = vec2<f32>(
        select(border.x, -antialias_threshold, border.x == 0.0),
        select(border.y, -antialias_threshold, border.y == 0.0));

    let corner_to_point = abs(center_to_point) - half_size;

    let corner_center_to_point = corner_to_point + corner_radius;

    let is_near_rounded_corner = corner_center_to_point.x >= 0.0 && corner_center_to_point.y >= 0.0;

    let straight_border_inner_corner_to_point = corner_to_point + reduced_border;

    let is_beyond_inner_straight_border =
        straight_border_inner_corner_to_point.x > 0.0 || straight_border_inner_corner_to_point.y > 0.0;

    let is_within_inner_straight_border =
        straight_border_inner_corner_to_point.x < -antialias_threshold &&
        straight_border_inner_corner_to_point.y < -antialias_threshold &&
        corner_to_point.x <= -antialias_threshold && corner_to_point.y <= -antialias_threshold;

    if (is_within_inner_straight_border && !is_near_rounded_corner) {
        return background;
    }

    let outer_sdf = rounded_rect_sdf_impl(corner_center_to_point, corner_radius);

    var inner_sdf: f32;
    if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0) {
        inner_sdf = -max(straight_border_inner_corner_to_point.x, straight_border_inner_corner_to_point.y);
    } else if (is_beyond_inner_straight_border) {
        inner_sdf = -1.0;
    } else if (reduced_border.x == reduced_border.y) {
        inner_sdf = -(outer_sdf + reduced_border.x);
    } else {
        let ellipse_radii = max(vec2<f32>(0.0), vec2<f32>(corner_radius) - reduced_border);
        if (ellipse_radii.x <= 0.0 || ellipse_radii.y <= 0.0) {
            inner_sdf = -max(straight_border_inner_corner_to_point.x, straight_border_inner_corner_to_point.y);
        } else {
            inner_sdf = quarter_ellipse_sdf(corner_center_to_point, ellipse_radii);
        }
    }

    var color = background;
    let border_sdf = max(inner_sdf, outer_sdf);
    if (border_sdf < antialias_threshold) {
        let border_color = premultiply(quad.border_color);
        let border_over_background = border_color + background * (1.0 - border_color.a);
        color = mix(background, border_over_background, saturate(antialias_threshold - inner_sdf));
    }

    return color * saturate(antialias_threshold - outer_sdf);
}

@fragment
fn quad_fragment(input: QuadVaryings) -> @location(0) vec4<f32> {
    var quad = load_quad(input.quad);
    if (input.simple != 0u) {
        return premultiply(quad.background);
    }
    let point = window_point(input.position);
    var color: vec4<f32>;
    if (input.general != 0u) {
        let clip = load_clip(input.transform_clip);
        if (!in_box(point, clip.bounds)) {
            return vec4<f32>(0.0);
        }
        let inverse = inverse_linear(clip.transform);
        let w = antialias_width(inverse, rounded_rect_normal(input.local, quad.bounds, quad.corner_radii));
        quad.bounds /= w;
        quad.corner_radii /= w;
        quad.border_widths /= w;
        color = shade_quad(input.local / w, quad);
    } else {
        if (input.transform_clip != 0u) {
            quad = map_quad(quad, scale_offset(load_clip(input.transform_clip)));
        }
        color = shade_quad(point, quad);
    }

    if (input.rounded_clip != 0u) {
        color *= clip_coverage(point, input.rounded_clip);
    }
    return color;
}


struct SpriteVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) @interpolate(flat, either) sprite: u32,
    @location(2) @interpolate(flat, either) rounded_clip: u32,
    @location(3) @interpolate(flat, either) filtered: u32,
    @location(4) @interpolate(flat, either) general: u32,
    @location(5) local: vec2<f32>,
}

@vertex
fn mono_sprite_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> SpriteVaryings {
    var sprite = load_sprite(instance_id);
    let clip_index = checked_clip(sprite.clip);
    let clip = load_clip(clip_index);
    var output: SpriteVaryings;
    output.sprite = instance_id;
    output.rounded_clip = select(0u, clip_index, needs_shape(clip));
    if (!is_scale_translate(clip)) {
        let margin = local_margin(inverse_linear(clip.transform));
        let lo = sprite.bounds.xy - margin;
        let hi = sprite.bounds.xy + sprite.bounds.zw + margin;
        output.local = mix(lo, hi, unit_corner(vertex_id));
        output.position = to_clip_space(map_point(clip, output.local));
        output.texel = sprite.source.xy + (output.local - sprite.bounds.xy) * (sprite.source.zw / sprite.bounds.zw);
        output.filtered = 1u;
        output.general = clip_index;
        return output;
    }

    sprite.bounds = map_rect(sprite.bounds, scale_offset(clip));
    let lo = sprite.bounds.xy;
    let hi = sprite.bounds.xy + sprite.bounds.zw;
    let position = clamp_corner(vertex_id, lo, hi, clip.bounds);
    output.position = to_clip_space(position);
    output.texel = sprite.source.xy + (position - lo) * (sprite.source.zw / sprite.bounds.zw);
    output.filtered = select(1u, 0u, keeps_texels(scale_offset(clip)));
    output.general = 0u;
    output.local = vec2<f32>(0.0);
    return output;
}

fn sample_mask(mask: texture_2d<f32>, texel: vec2<f32>, source: vec4<f32>) -> f32 {
    let lo = source.xy + 0.5;
    let hi = max(lo, source.xy + source.zw - 0.5);
    let f = clamp(texel, lo, hi) - 0.5;
    let base = floor(f);
    let t = f - base;
    let limit = textureDimensions(mask) - vec2<u32>(1u);
    let p0 = min(vec2<u32>(base), limit);
    let p1 = min(vec2<u32>(base) + 1u, limit);
    let top = mix(textureLoad(mask, vec2<u32>(p0.x, p0.y), 0).r, textureLoad(mask, vec2<u32>(p1.x, p0.y), 0).r, t.x);
    let bottom = mix(textureLoad(mask, vec2<u32>(p0.x, p1.y), 0).r, textureLoad(mask, vec2<u32>(p1.x, p1.y), 0).r, t.x);
    return mix(top, bottom, t.y);
}

fn correct_coverage(coverage: f32, color: vec3<f32>) -> f32 {
    let contrast = uniforms.text_contrast * saturate(3.0 - 4.0 * dot(color, vec3<f32>(0.30, 0.59, 0.11)));
    let intensity = dot(color, vec3<f32>(0.25, 0.5, 0.25));
    let a = coverage * (contrast + 1.0) / (coverage * contrast + 1.0);
    let g = uniforms.text_gamma;
    return a + a * (1.0 - a) * ((g.x * intensity + g.y) * a + (g.z * intensity + g.w));
}

@fragment
fn mono_sprite_fragment(input: SpriteVaryings) -> @location(0) vec4<f32> {
    let sprite = load_sprite(input.sprite);
    var coverage: f32;
    if (input.filtered != 0u) {
        coverage = sample_mask(bound_texture, input.texel, sprite.source);
    } else {
        let first = sprite.source.xy;
        let last = sprite.source.xy + sprite.source.zw - 1.0;
        coverage = textureLoad(bound_texture, vec2<i32>(clamp(floor(input.texel), first, last)), 0).r;
    }

    var alpha = sprite.color.a * correct_coverage(coverage, sprite.color.rgb);
    let point = window_point(input.position);
    if (input.general != 0u) {
        let clip = load_clip(input.general);
        if (!in_box(point, clip.bounds)) {
            return vec4<f32>(0.0);
        }
        alpha *= edge_coverage(input.local, sprite.bounds, vec4<f32>(0.0), inverse_linear(clip.transform));
    }
    if (input.rounded_clip != 0u) {
        alpha *= clip_coverage(point, input.rounded_clip);
    }
    return vec4<f32>(sprite.color.rgb * alpha, alpha);
}


fn erf_approx(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    let y = 1.0 - poly * exp(-a * a);
    return select(y, -y, x < 0.0);
}

fn row_coverage(x0: f32, x1: f32, px: f32, k: f32) -> f32 {
    if (x1 <= x0) {
        return 0.0;
    }
    return 0.5 * (erf_approx((x1 - px) * k) - erf_approx((x0 - px) * k));
}

fn band_coverage(p: vec2<f32>, band_lo: f32, band_hi: f32, centre_y: f32, r: f32, x0: f32, x1: f32, sigma: f32, k: f32) -> f32 {
    let lo = max(band_lo, p.y - 3.0 * sigma);
    let hi = min(band_hi, p.y + 3.0 * sigma);
    if (hi <= lo || r <= 0.0) {
        return 0.0;
    }

    let side = select(1.0, -1.0, band_lo < centre_y);
    let angle_lo = acos(min(1.0, abs(lo - centre_y) / r));
    let angle_hi = acos(min(1.0, abs(hi - centre_y) / r));
    let step_angle = (angle_hi - angle_lo) / 6.0;
    var previous_y = lo;
    var previous = erf_approx((lo - p.y) * k);
    var total = 0.0;
    for (var i = 1; i <= 6; i++) {
        let y = select(centre_y + side * r * cos(angle_lo + step_angle * f32(i)), hi, i == 6);
        let next = erf_approx((y - p.y) * k);
        let dy = abs(0.5 * (previous_y + y) - centre_y);
        let inset = r - sqrt(max(0.0, r * r - dy * dy));
        total += 0.5 * abs(next - previous) * row_coverage(x0 + inset, x1 - inset, p.x, k);
        previous = next;
        previous_y = y;
    }

    return total;
}

fn blurred_rounded_rect(p: vec2<f32>, rect: vec4<f32>, radii: vec4<f32>, sigma: f32) -> f32 {
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.z;
    let y1 = rect.y + rect.w;
    if (rect.z <= 0.0 || rect.w <= 0.0) {
        return 0.0;
    }

    let k = 1.0 / (sigma * 1.41421356);
    let left = p.x < x0 + rect.z * 0.5;
    let limit = 0.5 * min(rect.z, rect.w);
    let r_top = min(select(radii.y, radii.x, left), limit);
    let r_bottom = min(select(radii.z, radii.w, left), limit);

    let middle = row_coverage(x0, x1, p.x, k) *
        0.5 * (erf_approx((y1 - r_bottom - p.y) * k) - erf_approx((y0 + r_top - p.y) * k));
    let top = band_coverage(p, y0, y0 + r_top, y0 + r_top, r_top, x0, x1, sigma, k);
    let bottom = band_coverage(p, y1 - r_bottom, y1, y1 - r_bottom, r_bottom, x0, x1, sigma, k);
    return saturate(middle + top + bottom);
}

struct ShadowVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat, either) shadow: u32,
    @location(1) @interpolate(flat, either) rounded_clip: u32,
    @location(2) @interpolate(flat, either) transform_clip: u32,
    @location(3) @interpolate(flat, either) general: u32,
    @location(4) local: vec2<f32>,
}

@vertex
fn shadow_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> ShadowVaryings {
    var shadow = load_shadow(instance_id);
    let clip_index = checked_clip(shadow.clip);
    let clip = load_clip(clip_index);
    let general = !is_scale_translate(clip);
    if (!general) {
        shadow = map_shadow(shadow, scale_offset(clip));
    }

    var margin = vec2<f32>(1.0);
    if (general) {
        margin = local_margin(inverse_linear(clip.transform));
    }
    var lo: vec2<f32>;
    var hi: vec2<f32>;
    if (shadow.inset != 0u) {
        lo = shadow.bounds.xy - margin;
        hi = shadow.bounds.xy + shadow.bounds.zw + margin;
    } else {
        let reach = 3.0 * shadow.sigma + margin;
        lo = shadow.shape_bounds.xy - reach;
        hi = shadow.shape_bounds.xy + shadow.shape_bounds.zw + reach;
    }

    var output: ShadowVaryings;
    output.shadow = instance_id;
    output.rounded_clip = select(0u, clip_index, needs_shape(clip));
    output.transform_clip = transform_clip(clip_index, clip);
    if (general) {
        output.local = mix(lo, hi, unit_corner(vertex_id));
        output.position = to_clip_space(map_point(clip, output.local));
        output.general = 1u;
        return output;
    }

    output.position = to_clip_space(clamp_corner(vertex_id, lo, hi, clip.bounds));
    output.general = 0u;
    output.local = vec2<f32>(0.0);
    return output;
}

@fragment
fn shadow_fragment(input: ShadowVaryings) -> @location(0) vec4<f32> {
    var shadow = load_shadow(input.shadow);
    let window = window_point(input.position);
    var point = window;
    if (input.general != 0u) {
        let clip = load_clip(input.transform_clip);
        if (!in_box(window, clip.bounds)) {
            return vec4<f32>(0.0);
        }
        let w = antialias_width(inverse_linear(clip.transform), rounded_rect_normal(input.local, shadow.bounds, shadow.corner_radii));
        shadow.bounds /= w;
        shadow.corner_radii /= w;
        shadow.shape_bounds /= w;
        shadow.shape_radii /= w;
        shadow.sigma /= w;
        point = input.local / w;
    } else if (input.transform_clip != 0u) {
        shadow = map_shadow(shadow, scale_offset(load_clip(input.transform_clip)));
    }

    let box = saturate(antialias_threshold - rounded_rect_sdf(point, shadow.bounds, shadow.corner_radii));
    var shape = 0.0;
    if (shadow.sigma > 0.0) {
        shape = blurred_rounded_rect(point, shadow.shape_bounds, shadow.shape_radii, shadow.sigma);
    } else if (shadow.shape_bounds.z > 0.0 && shadow.shape_bounds.w > 0.0) {
        shape = saturate(antialias_threshold - rounded_rect_sdf(point, shadow.shape_bounds, shadow.shape_radii));
    }

    var alpha = select(shape * (1.0 - box), (1.0 - shape) * box, shadow.inset != 0u);
    alpha *= shadow.color.a;
    if (input.rounded_clip != 0u) {
        alpha *= clip_coverage(window, input.rounded_clip);
    }
    return vec4<f32>(shadow.color.rgb * alpha, alpha);
}


struct PolySpriteVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) @interpolate(flat, either) sprite: u32,
    @location(2) @interpolate(flat, either) rounded_clip: u32,
    @location(3) @interpolate(flat, either) transform_clip: u32,
    @location(4) @interpolate(flat, either) general: u32,
    @location(5) local: vec2<f32>,
}

@vertex
fn poly_sprite_vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> PolySpriteVaryings {
    var sprite = load_poly_sprite(instance_id);
    let clip_index = checked_clip(sprite.clip);
    let clip = load_clip(clip_index);
    var output: PolySpriteVaryings;
    output.sprite = instance_id;
    output.rounded_clip = select(0u, clip_index, needs_shape(clip));
    output.transform_clip = transform_clip(clip_index, clip);
    if (!is_scale_translate(clip)) {
        let margin = local_margin(inverse_linear(clip.transform));
        let lo = sprite.bounds.xy - margin;
        let hi = sprite.bounds.xy + sprite.bounds.zw + margin;
        output.local = mix(lo, hi, unit_corner(vertex_id));
        output.position = to_clip_space(map_point(clip, output.local));
        output.texel = sprite_texel(output.local, sprite.bounds, sprite.source, sprite.orientation);
        output.general = 1u;
        return output;
    }

    sprite = map_poly_sprite(sprite, scale_offset(clip));
    var lo = sprite.bounds.xy;
    var hi = sprite.bounds.xy + sprite.bounds.zw;
    if (!is_aligned(sprite.bounds)) {
        lo -= vec2<f32>(1.0);
        hi += vec2<f32>(1.0);
    }

    let position = clamp_corner(vertex_id, lo, hi, clip.bounds);
    output.position = to_clip_space(position);
    output.texel = sprite_texel(position, sprite.bounds, sprite.source, sprite.orientation);
    output.general = 0u;
    output.local = vec2<f32>(0.0);
    return output;
}

@fragment
fn poly_sprite_fragment(input: PolySpriteVaryings) -> @location(0) vec4<f32> {
    var sprite = load_poly_sprite(input.sprite);
    if (input.transform_clip != 0u && input.general == 0u) {
        sprite = map_poly_sprite(sprite, scale_offset(load_clip(input.transform_clip)));
    }
    let size = vec2<f32>(textureDimensions(bound_texture));
    let lo = sprite.source.xy + 0.5;
    let hi = max(lo, sprite.source.xy + sprite.source.zw - 0.5);
    var texel = textureSample(bound_texture, linear_sampler, clamp(input.texel, lo, hi) / size);
    if (sprite.nearest != 0u) {
        let first = sprite.source.xy;
        let last = sprite.source.xy + sprite.source.zw - 1.0;
        texel = textureLoad(bound_texture, vec2<i32>(clamp(floor(input.texel), first, last)), 0);
    }

    texel = sprite_alpha(texel, sprite.alpha);
    let point = window_point(input.position);
    var coverage = sprite.tint.a;
    if (input.general != 0u) {
        let clip = load_clip(input.transform_clip);
        if (!in_box(point, clip.bounds)) {
            return vec4<f32>(0.0);
        }
        coverage *= edge_coverage(input.local, sprite.bounds, sprite.corner_radii, inverse_linear(clip.transform));
    } else if (any(sprite.corner_radii != vec4<f32>(0.0)) || !is_aligned(sprite.bounds)) {
        coverage *= saturate(antialias_threshold - rounded_rect_sdf(point, sprite.bounds, sprite.corner_radii));
    }
    if (input.rounded_clip != 0u) {
        coverage *= clip_coverage(point, input.rounded_clip);
    }
    return vec4<f32>(texel.rgb * sprite.tint.rgb, texel.a) * coverage;
}
