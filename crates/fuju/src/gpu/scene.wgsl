// Adapted from Fuju.wgsl, eimsound/Fuju. Copyright 2026 Tryanks, Apache-2.0.
// Only the definitions used by the Rust scene pipelines are included.

struct Quad {
    order: u32,
    clip: u32,
    reserved0: u32,
    reserved1: u32,
    bounds: vec4<f32>,        // x, y, width, height
    background: vec4<f32>,    // straight alpha
    border_color: vec4<f32>,  // straight alpha
    corner_radii: vec4<f32>,  // top-left, top-right, bottom-right, bottom-left
    border_widths: vec4<f32>, // left, top, right, bottom
}

struct MonoSprite {
    order: u32,
    clip: u32,
    texture_id: u32,          // "texture" in Fuju.metal; kept as in Fuju.hlsl
    reserved0: u32,
    bounds: vec4<f32>,        // x, y, width, height
    color: vec4<f32>,         // straight alpha
    source: vec4<f32>,        // x, y, width, height, in texels
}

struct ClipRect {
    bounds: vec4<f32>,           // x, y, width, height: a box of the target holding all the entry lets through
    corner_radii: vec4<f32>,     // of the shape: top-left, top-right, bottom-right, bottom-left
    transform: vec4<f32>,        // m11, m12, m21, m22: target = (m11 x + m21 y, m12 x + m22 y) + offset
    transform_offset: vec4<f32>, // offset x, offset y, reserved
    shape: vec4<f32>,            // x, y, width, height, in the frame's coordinates
    frame: vec4<f32>,            // m11, m12, m21, m22 of the map from the target to the shape's frame
    frame_offset: vec4<f32>,     // offset x, offset y, signed inverse fade width, transparent edge
    outer: u32,                  // another entry whose shape applies too, or 0
    reserved0: u32,
    reserved1: u32,
    reserved2: u32,
}

struct Shadow {
    order: u32,
    clip: u32,
    layer: u32,
    inset: u32,               // non-zero: inside the box
    bounds: vec4<f32>,        // the box that casts the shadow
    corner_radii: vec4<f32>,
    shape_bounds: vec4<f32>,  // the blurred shape: the box offset and spread
    shape_radii: vec4<f32>,
    color: vec4<f32>,         // straight alpha
    sigma: f32,               // standard deviation of the blur, device pixels
    reserved0: f32,
    reserved1: f32,
    reserved2: f32,
}

struct PolySprite {
    order: u32,
    clip: u32,
    texture_id: u32,          // "texture" in Fuju.metal, as in MonoSprite
    layer: u32,
    bounds: vec4<f32>,
    source: vec4<f32>,        // texels
    corner_radii: vec4<f32>,
    tint: vec4<f32>,          // straight alpha
    nearest: u32,
    orientation: u32,
    alpha: u32,
    reserved0: u32,
}

// Per-pass values, mirrored by WgpuRenderer.Uniforms. A pass draws into a target that covers the rectangle (origin,
// viewport) of window device pixels: the whole surface, or a layer's texture.
struct Uniforms {
    viewport: vec2<f32>,      // target size in device pixels
    clip_count: u32,          // entries in the clip table
    text_contrast: f32,       // Scene.GlyphCorrection: the enhanced contrast
    origin: vec2<f32>,        // window position of the target's top-left pixel
    reserved1: vec2<f32>,
    text_gamma: vec4<f32>,    // Scene.GlyphCorrection: the coefficients of the alpha correction
}

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

@group(1) @binding(0) var bound_texture: texture_2d<f32>;
@group(1) @binding(1) var linear_sampler: sampler;

// A pixel whose centre lies this far inside an edge is fully covered; one this far outside is not covered at all.
// Between the two, coverage is linear in the signed distance, which is exact for a straight edge crossing the pixel.
const antialias_threshold: f32 = 0.5;

// ---- Shared helpers -------------------------------------------------------------------------------------------------

// From window device pixels to the clip space of a target covering (uniforms.origin, uniforms.viewport).
fn to_clip_space(position: vec2<f32>) -> vec4<f32> {
    return vec4<f32>((position - uniforms.origin) / uniforms.viewport * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

// The window position of a fragment's pixel centre.
fn window_point(frag_position: vec4<f32>) -> vec2<f32> {
    return frag_position.xy + uniforms.origin;
}

// Corner of the unit square for vertex 0..3 of a triangle strip: (0,0) (1,0) (0,1) (1,1).
fn unit_corner(vertex_id: u32) -> vec2<f32> {
    return vec2<f32>(f32(vertex_id & 1u), f32((vertex_id >> 1u) & 1u));
}

// The corner of [lo, hi] for this vertex after clamping the rectangle to a clip's bounds. A rectangle that the clip
// removes entirely collapses to one point, so nothing is rasterised. (WGSL parameters are immutable, hence the copies.)
fn clamp_corner(vertex_id: u32, lo_in: vec2<f32>, hi_in: vec2<f32>, clip_bounds: vec4<f32>) -> vec2<f32> {
    let lo = max(lo_in, clip_bounds.xy);
    let hi = min(hi_in, clip_bounds.xy + clip_bounds.zw);
    if (any(hi <= lo)) {
        return lo;
    }
    return mix(lo, hi, unit_corner(vertex_id));
}

// A primitive's clip index, replaced by the unbounded entry 0 when it lies outside the table, so a bad index can never
// make the GPU read past the end of the array.
fn checked_clip(clip: u32) -> u32 {
    return select(0u, clip, clip < uniforms.clip_count);
}

// ---- Transforms (see the top of this file) --------------------------------------------------------------------------

// Whether an entry's transform is a positive uniform scale with an offset, under which a primitive is mapped to the
// target and shaded there.
fn is_scale_translate(clip: ClipRect) -> bool {
    return clip.transform.y == 0.0 && clip.transform.z == 0.0 && clip.transform.x == clip.transform.w && clip.transform.x > 0.0;
}

// Such a transform as (scale, offset x, offset y, 0), the form the map_ functions below take.
fn scale_offset(clip: ClipRect) -> vec4<f32> {
    return vec4<f32>(clip.transform.x, clip.transform_offset.xy, 0.0);
}

fn is_identity(t: vec4<f32>) -> bool {
    return t.x == 1.0 && t.y == 0.0 && t.z == 0.0;
}

// The linear part (m11, m12, m21, m22) of the inverse of a linear map.
fn inverse_linear(m: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(m.w, -m.y, -m.z, m.x) / (m.x * m.w - m.y * m.z);
}

// A point mapped by an entry's transform.
fn map_point(clip: ClipRect, p: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(clip.transform.x * p.x + clip.transform.z * p.y, clip.transform.y * p.x + clip.transform.w * p.y) +
        clip.transform_offset.xy;
}

// The smallest axis-aligned rectangle holding a rectangle mapped by an entry's transform.
fn map_bounds(clip: ClipRect, r: vec4<f32>) -> vec4<f32> {
    let half_size = r.zw * 0.5;
    let centre = map_point(clip, r.xy + half_size);
    let extent = vec2<f32>(abs(clip.transform.x) * half_size.x + abs(clip.transform.z) * half_size.y,
        abs(clip.transform.y) * half_size.x + abs(clip.transform.w) * half_size.y);
    return vec4<f32>(centre - extent, extent * 2.0);
}

// How far, in a primitive's coordinates, one target pixel reaches across its vertical and its horizontal edges, for
// the inverse linear map: the rows' lengths.
fn local_margin(inverse: vec4<f32>) -> vec2<f32> {
    return vec2<f32>(length(vec2<f32>(inverse.x, inverse.z)), length(vec2<f32>(inverse.y, inverse.w)));
}

// How many units of a frame one target pixel spans along the frame's direction n, for the inverse (target to frame)
// linear map: the length of the gradient of a distance growing along n. A distance divided by it is in target pixels,
// exact for a straight edge under any affine map.
fn antialias_width(inverse: vec4<f32>, n: vec2<f32>) -> f32 {
    return length(vec2<f32>(n.x * inverse.x + n.y * inverse.y, n.x * inverse.z + n.y * inverse.w));
}

// Whether a target point lies in an entry's box, which a primitive drawn under a turn is not clamped to.
fn in_box(point: vec2<f32>, box: vec4<f32>) -> bool {
    return all(point >= box.xy) && all(point < box.xy + box.zw);
}

// Whether a rectangle's edges all lie between pixels, so that it covers each pixel wholly or not at all.
fn is_aligned(r: vec4<f32>) -> bool {
    let edges = vec4<f32>(r.xy, r.xy + r.zw);
    return all(floor(edges) == edges);
}

// Whether a scale and offset move by whole pixels only, so that a sprite still lands texel for texel.
fn keeps_texels(t: vec4<f32>) -> bool {
    return t.x == 1.0 && all(floor(t.yz) == t.yz);
}

fn map_rect(r: vec4<f32>, t: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(r.xy * t.x + t.yz, r.zw * t.x);
}

// The index of a clip entry whose transform a fragment stage must apply, or 0 for the identity.
fn transform_clip(clip_index: u32, clip: ClipRect) -> u32 {
    return select(clip_index, 0u, is_identity(scale_offset(clip)) && is_scale_translate(clip));
}

fn premultiply(color: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(color.rgb * color.a, color.a);
}

// Radius of the corner in the quadrant of `center_to_point`.
fn pick_corner_radius(center_to_point: vec2<f32>, radii: vec4<f32>) -> f32 {
    if (center_to_point.x < 0.0) {
        return select(radii.w, radii.x, center_to_point.y < 0.0);
    }
    return select(radii.z, radii.y, center_to_point.y < 0.0);
}

// Signed distance to a rounded rectangle, given the point's offset from the centre of the nearest corner's circle
// after mirroring into one quadrant.
fn rounded_rect_sdf_impl(corner_center_to_point: vec2<f32>, corner_radius: f32) -> f32 {
    if (corner_radius == 0.0) {
        return max(corner_center_to_point.x, corner_center_to_point.y);
    }

    let outside = length(max(vec2<f32>(0.0), corner_center_to_point));
    let inside = min(0.0, max(corner_center_to_point.x, corner_center_to_point.y));
    return outside + inside - corner_radius;
}

// Signed distance from `point` to a rounded rectangle (x, y, width, height); negative inside.
fn rounded_rect_sdf(point: vec2<f32>, bounds: vec4<f32>, radii: vec4<f32>) -> f32 {
    let half_size = bounds.zw * 0.5;
    let center_to_point = point - (bounds.xy + half_size);
    let corner_radius = pick_corner_radius(center_to_point, radii);
    let corner_to_point = abs(center_to_point) - half_size;
    return rounded_rect_sdf_impl(corner_to_point + corner_radius, corner_radius);
}

// The direction a rounded rectangle's distance grows in at a point: the outward normal of its nearest edge or corner.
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

// Coverage of a pixel by a rounded rectangle in a primitive's own coordinates, for the inverse of its transform.
fn edge_coverage(local: vec2<f32>, bounds: vec4<f32>, radii: vec4<f32>, inverse: vec4<f32>) -> f32 {
    let w = antialias_width(inverse, rounded_rect_normal(local, bounds, radii));
    return saturate(antialias_threshold - rounded_rect_sdf(local, bounds, radii) / w);
}

fn is_identity_frame(clip: ClipRect) -> bool {
    return clip.frame_offset.z == 0.0 && all(clip.frame == vec4<f32>(1.0, 0.0, 0.0, 1.0)) && all(clip.frame_offset.xy == vec2<f32>(0.0));
}

// Whether an entry's shapes must be evaluated per pixel: a rounded shape, one with an edge inside a pixel (its bounds are
// whole pixels around it), one in a frame of its own, or a chain.
fn needs_shape(clip: ClipRect) -> bool {
    return clip.outer != 0u || any(clip.corner_radii != vec4<f32>(0.0)) || !is_identity_frame(clip) ||
        any(clip.shape != clip.bounds);
}

// Coverage of a pixel by one entry's shape, in the shape's frame.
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

// Coverage of a pixel by an entry's shape and those of the entries it chains to, to the end of the chain: an entry's
// outer is an earlier entry, so the walk ends within the table. The least of them, so that edges that coincide, as those of
// a clip around content that clips itself to the same rectangle do, cover a pixel as one edge does. (WGSL parameters are
// immutable, hence the copy of the index.)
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

// Approximate distance to a quarter ellipse, exact on the axes. Positive inside the ellipse.
fn quarter_ellipse_sdf(point: vec2<f32>, radii: vec2<f32>) -> f32 {
    let circle_vector = point / radii;
    let unit_circle_sdf = length(circle_vector) - 1.0;
    return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}

// Primitives mapped through a clip entry's transform. (WGSL parameters are immutable, hence the copies.)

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

// The texel a point of a sprite shows: the point's place in the sprite's bounds, turned or mirrored by the sprite's
// orientation (4 swaps the axes, then 1 mirrors across and 2 mirrors down), placed in the source rectangle.
fn sprite_texel(p: vec2<f32>, bounds: vec4<f32>, source: vec4<f32>, orientation: u32) -> vec2<f32> {
    var uv = (p - bounds.xy) / bounds.zw;
    uv = select(uv, uv.yx, (orientation & 4u) != 0u);
    uv.x = select(uv.x, 1.0 - uv.x, (orientation & 1u) != 0u);
    uv.y = select(uv.y, 1.0 - uv.y, (orientation & 2u) != 0u);
    return source.xy + uv * source.zw;
}

// A sprite's texel as premultiplied colour: its texels are premultiplied (0), straight (1), or opaque, whatever their
// fourth channel holds (2).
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

// ---- Quads ----------------------------------------------------------------------------------------------------------

// Integer varyings must be flat in WGSL; "either" lets any vertex provide them (all four carry the same values),
// which is what Metal's [[flat]] means and what GL ES requires.
struct QuadVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat, either) quad: u32,
    // Index of a rounded clip to evaluate per pixel, or 0 when the clip is rectangular.
    @location(1) @interpolate(flat, either) rounded_clip: u32,
    // Non-zero for a pixel-aligned fill without radii, border or rounded clip: every rasterised pixel is fully
    // covered, so the fragment stage only returns the colour.
    @location(2) @interpolate(flat, either) simple: u32,
    // Index of the clip entry whose transform maps the quad, or 0 for the identity.
    @location(3) @interpolate(flat, either) transform_clip: u32,
    // Non-zero under a transform that is not a scale and an offset: the quad is shaded at `local`.
    @location(4) @interpolate(flat, either) general: u32,
    // The point in the quad's own coordinates, under such a transform.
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

    // Edges that are rounded or fall inside a pixel need the pixels just outside them as well, for their partial
    // coverage.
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

    // Widths of the two borders nearest to the point.
    let border = vec2<f32>(
        select(quad.border_widths.z, quad.border_widths.x, center_to_point.x < 0.0),
        select(quad.border_widths.w, quad.border_widths.y, center_to_point.y < 0.0));

    // Zero-width borders are pushed outwards so that no anti-aliasing pixels are drawn for them.
    let reduced_border = vec2<f32>(
        select(border.x, -antialias_threshold, border.x == 0.0),
        select(border.y, -antialias_threshold, border.y == 0.0));

    // From the corner of the bounds to the point, mirrored into the bottom-right quadrant.
    let corner_to_point = abs(center_to_point) - half_size;

    // From the centre of the nearest corner's circle to the point, mirrored likewise.
    let corner_center_to_point = corner_to_point + corner_radius;

    let is_near_rounded_corner = corner_center_to_point.x >= 0.0 && corner_center_to_point.y >= 0.0;

    // From the inner corner of the straight borders to the point.
    let straight_border_inner_corner_to_point = corner_to_point + reduced_border;

    let is_beyond_inner_straight_border =
        straight_border_inner_corner_to_point.x > 0.0 || straight_border_inner_corner_to_point.y > 0.0;

    // Half a pixel inside the inner edge and the outer one: a borderless quad's edge is anti-aliased on both sides.
    let is_within_inner_straight_border =
        straight_border_inner_corner_to_point.x < -antialias_threshold &&
        straight_border_inner_corner_to_point.y < -antialias_threshold &&
        corner_to_point.x <= -antialias_threshold && corner_to_point.y <= -antialias_threshold;

    // Well inside the fill and away from any rounded corner.
    if (is_within_inner_straight_border && !is_near_rounded_corner) {
        return background;
    }

    let outer_sdf = rounded_rect_sdf_impl(corner_center_to_point, corner_radius);

    // Approximate signed distance to the inner edge of the border: negative inside the border, positive inside the
    // fill.
    var inner_sdf: f32;
    if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0) {
        inner_sdf = -max(straight_border_inner_corner_to_point.x, straight_border_inner_corner_to_point.y);
    } else if (is_beyond_inner_straight_border) {
        inner_sdf = -1.0;
    } else if (reduced_border.x == reduced_border.y) {
        // Circular inner edge.
        inner_sdf = -(outer_sdf + reduced_border.x);
    } else {
        // Elliptical inner edge where the two borders differ in width.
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

// ---- Monochrome sprites ---------------------------------------------------------------------------------------------

struct SpriteVaryings {
    @builtin(position) position: vec4<f32>,
    // Position inside the texture, in texels.
    @location(0) texel: vec2<f32>,
    @location(1) @interpolate(flat, either) sprite: u32,
    @location(2) @interpolate(flat, either) rounded_clip: u32,
    // Non-zero when a transform scales the sprite or moves it by a fraction of a pixel: the mask is filtered.
    @location(3) @interpolate(flat, either) filtered: u32,
    // The clip entry of a sprite drawn under a transform that is not a scale and an offset, or 0.
    @location(4) @interpolate(flat, either) general: u32,
    // The point in the sprite's own coordinates, under such a transform.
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

// A bilinear sample of a mask at a position in texels, clamped to the centres of the source's edge texels so that no
// neighbour in the atlas is read with any weight. Four direct fetches, as Metal reads the mask without a sampler.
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

// The coverage to blend for a mask's coverage in a colour: DirectWrite's grayscale enhanced contrast, less the lighter the
// colour, and its alpha correction (dwrite_helpers.hlsl in Windows Terminal; Fuju.Typography.GlyphCorrection is the C# side).
// Zeros in the uniforms leave the coverage as it is.
fn correct_coverage(coverage: f32, color: vec3<f32>) -> f32 {
    let contrast = uniforms.text_contrast * saturate(3.0 - 4.0 * dot(color, vec3<f32>(0.30, 0.59, 0.11)));
    let intensity = dot(color, vec3<f32>(0.25, 0.5, 0.25));
    let a = coverage * (contrast + 1.0) / (coverage * contrast + 1.0);
    let g = uniforms.text_gamma;
    return a + a * (1.0 - a) * ((g.x * intensity + g.y) * a + (g.z * intensity + g.w));
}

// The mask is fetched without filtering: glyph sprites arrive pixel-aligned with a source the size of their bounds,
// so each pixel centre falls on exactly one texel. A direct fetch is exact there, cannot bleed in neighbouring atlas
// entries, and needs no sampler. The fetch is clamped to the source rectangle for the same reason. For an Rgba8
// texture the red channel is the coverage, as on Metal.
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

// ---- Shadows --------------------------------------------------------------------------------------------------------
//
// The coverage of a rounded rectangle blurred by a Gaussian of standard deviation sigma, at a point: the integral over
// the shape of the 2-D Gaussian centred on the point. The Gaussian is separable, so for each row y of the shape, whose
// horizontal extent [x0(y), x1(y)] is known exactly, the integral along x is closed-form:
// (erf((x1 - p.x) k) - erf((x0 - p.x) k)) / 2 with k = 1 / (sigma sqrt 2). Along y, rows where the extent is constant
// (between the corner arcs) integrate in closed form too; each corner band is split into six parts, each weighted by
// its exact Gaussian mass in y and using the extent at its middle row. Only the part of a band within three standard
// deviations of the point is integrated (what is left out weighs less than 0.14 % per side), so the result stays
// smooth for any ratio of radius to blur. The corner radii used for a point are those of its half of the shape (left
// or right), as for the sharp distance. Against a dense numerical integral the error is below 1 %.

// erf, Abramowitz and Stegun 7.1.26: absolute error below 1.5e-7.
fn erf_approx(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    let y = 1.0 - poly * exp(-a * a);
    return select(y, -y, x < 0.0);
}

// Horizontal Gaussian mass of [x0, x1] around px, with k = 1 / (sigma sqrt 2).
fn row_coverage(x0: f32, x1: f32, px: f32, k: f32) -> f32 {
    if (x1 <= x0) {
        return 0.0;
    }
    return 0.5 * (erf_approx((x1 - px) * k) - erf_approx((x0 - px) * k));
}

// The coverage of one corner band [band_lo, band_hi] of rows, whose corner circle (radius r) has its centre on row
// `centre_y`, for a shape spanning [x0, x1] where the band is straight. The rows are split at equal steps of the angle
// around the corner circle (row = centre -+ r cos(angle)), which puts more parts where the arc is steep, near the
// shape's edge: six parts keep the error below 1/255 for any ratio of radius to blur.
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

    // A drop shadow reaches three standard deviations past its shape; an inset one stays in its box. The margin is one
    // target pixel: in the shadow's own coordinates under a transform that is not a scale and an offset.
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
    // Metal's nested conditional, unrolled: select() would evaluate the blur for sharp shadows too.
    var shape = 0.0;
    if (shadow.sigma > 0.0) {
        shape = blurred_rounded_rect(point, shadow.shape_bounds, shadow.shape_radii, shadow.sigma);
    } else if (shadow.shape_bounds.z > 0.0 && shadow.shape_bounds.w > 0.0) {
        shape = saturate(antialias_threshold - rounded_rect_sdf(point, shadow.shape_bounds, shadow.shape_radii));
    }

    // A drop shadow is cut out where its box is; an inset shadow is the box minus the shape.
    var alpha = select(shape * (1.0 - box), (1.0 - shape) * box, shadow.inset != 0u);
    alpha *= shadow.color.a;
    if (input.rounded_clip != 0u) {
        alpha *= clip_coverage(window, input.rounded_clip);
    }
    return vec4<f32>(shadow.color.rgb * alpha, alpha);
}

// ---- Colour sprites -------------------------------------------------------------------------------------------------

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
    // Edges inside a pixel need the pixels just outside them as well, for their partial coverage.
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

// Bilinear (trilinear where the texture has mipmaps) sampling of premultiplied texels, with the sample position
// clamped to the centres of the source's edge texels so that no neighbour in an atlas is ever read; or the nearest
// texel, fetched directly. textureSample needs uniform control flow for its derivatives, so unlike Metal the filtered
// sample is always taken, before any branch, and the nearest fetch replaces it; the test of the clip's box under a
// general transform returns only after it.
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
