//! Shared primitive ABI for Metal, D3D11 and wgpu. Coordinates in the primitive
//! arrays are local. A clip carries both its window-space shape in device pixels
//! and the full local-to-device transform. Index zero always means identity.
//! Adapted from Fuju's Graphics/Primitives.cs, Copyright 2026 Tryanks (Apache-2.0).

use crate::{Color, Draw, Image, Paint, Rect, Size};
use bytemuck::{Pod, Zeroable};

/// All hardware targets store premultiplied colors. Image uses straight RGBA.
pub(crate) fn straight(w: u32, h: u32, mut pixels: Vec<u8>, bgra: bool) -> Result<Image, String> {
    for p in pixels.as_chunks_mut::<4>().0 {
        if bgra {
            p.swap(0, 2)
        }
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            for v in &mut p[..3] {
                *v = ((u32::from(*v) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Image::rgba(w, h, pixels)
}

pub(crate) fn dimensions(size: Size, scale: f32, readback: bool) -> Result<(u32, u32), String> {
    let width = (size.width * scale).round() as u32;
    let height = (size.height * scale).round() as u32;
    if !scale.is_finite()
        || scale <= 0.
        || !(1..=16384).contains(&width)
        || !(1..=16384).contains(&height)
        || (readback && width * height > 64 * 1024 * 1024)
    {
        return Err("Invalid render target dimensions".into());
    }
    Ok((width, height))
}

/// Every renderer must reshape the same run when any shaping input changes.
#[derive(PartialEq, Eq, Hash)]
pub(crate) struct RunKey {
    text: std::sync::Arc<str>,
    family: std::sync::Arc<str>,
    size: u32,
    weight: u16,
    italic: bool,
    fallbacks: std::sync::Arc<[std::sync::Arc<str>]>,
    features: std::sync::Arc<[crate::FontFeature]>,
}

impl RunKey {
    pub fn new(text: &std::sync::Arc<str>, font: &crate::Font) -> Self {
        Self {
            text: text.clone(),
            family: font.family.clone(),
            size: font.size.to_bits(),
            weight: font.weight,
            italic: font.italic,
            fallbacks: font.fallbacks.clone(),
            features: font.features.clone(),
        }
    }
}

type Vec4 = [f32; 4];
const IDENTITY: Vec4 = [1.0, 0.0, 0.0, 1.0];

#[derive(Copy, Clone, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Clip {
    pub bounds: Vec4,
    pub corner_radii: Vec4,
    pub transform: Vec4,
    pub transform_offset: Vec4,
    pub shape: Vec4,
    pub frame: Vec4,
    pub frame_offset: Vec4,
    pub outer: [u32; 4],
}

#[derive(Copy, Clone, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Quad {
    order: u32,
    clip: u32,
    reserved: [u32; 2],
    bounds: Vec4,
    background: Vec4,
    border_color: Vec4,
    corner_radii: Vec4,
    border_widths: Vec4,
}

#[derive(Copy, Clone, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Mask {
    order: u32,
    clip: u32,
    texture: u32,
    reserved: u32,
    bounds: Vec4,
    color: Vec4,
    source: Vec4,
}

#[derive(Copy, Clone, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Shadow {
    order: u32,
    clip: u32,
    layer: u32,
    inset: u32,
    bounds: Vec4,
    corner_radii: Vec4,
    shape_bounds: Vec4,
    shape_radii: Vec4,
    color: Vec4,
    sigma: f32,
    reserved: [f32; 3],
}

#[derive(Copy, Clone, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Sprite {
    order: u32,
    clip: u32,
    texture: u32,
    layer: u32,
    bounds: Vec4,
    source: Vec4,
    corner_radii: Vec4,
    tint: Vec4,
    nearest: u32,
    orientation: u32,
    alpha: u32,
    reserved: u32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Batch {
    pub kind: u32,
    pub texture: u32,
    pub start: u32,
    pub count: u32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Kind {
    Quad = 0,
    Mask = 1,
    Shadow = 2,
    Sprite = 4,
}

impl Batch {
    pub fn kind(&self) -> Kind {
        match self.kind {
            0 => Kind::Quad,
            1 => Kind::Mask,
            2 => Kind::Shadow,
            4 => Kind::Sprite,
            _ => unreachable!(),
        }
    }
}

const _: () = {
    assert!(size_of::<Clip>() == 128);
    assert!(size_of::<Quad>() == 96);
    assert!(size_of::<Shadow>() == 112);
    assert!(size_of::<Mask>() == 64);
    assert!(size_of::<Sprite>() == 96);
    assert!(size_of::<Batch>() == 16);
    assert!(std::mem::offset_of!(Clip, outer) == 112);
    assert!(std::mem::offset_of!(Quad, border_widths) == 80);
    assert!(std::mem::offset_of!(Shadow, sigma) == 96);
    assert!(std::mem::offset_of!(Sprite, alpha) == 88);
};

#[derive(Default)]
pub(crate) struct Instances {
    pub clips: Vec<Clip>,
    pub quads: Vec<Quad>,
    pub masks: Vec<Mask>,
    pub shadows: Vec<Shadow>,
    pub sprites: Vec<Sprite>,
    pub batches: Vec<Batch>,
    scale: f32,
}

fn bounds(rect: Rect) -> Vec4 {
    [rect.x, rect.y, rect.width, rect.height]
}

pub(crate) fn rgba(c: Color, opacity: f32) -> Vec4 {
    let [r, g, b, a] = [c.r, c.g, c.b, c.a].map(|v| f32::from(v) / 255.0);
    [r, g, b, a * opacity.clamp(0.0, 1.0)]
}

/// Convert straight RGBA to the atlas representation before bilinear
/// filtering. Otherwise transparent texels darken or tint their neighbours.
pub(crate) fn premultiply(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let a = u16::from(pixel[3]);
        if a != 255 {
            for c in &mut pixel[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}

fn radii(rect: Rect, radius: f32) -> Vec4 {
    [radius.min(rect.width.min(rect.height) * 0.5).max(0.0); 4]
}

impl Instances {
    pub fn reset(&mut self, size: Size, scale: f32) {
        self.scale = scale;
        self.clips.clear();
        self.quads.clear();
        self.masks.clear();
        self.shadows.clear();
        self.sprites.clear();
        self.batches.clear();
        let viewport = [
            0.,
            0.,
            (size.width * scale).round(),
            (size.height * scale).round(),
        ];
        self.clips.push(Clip {
            bounds: viewport,
            shape: viewport,
            transform: IDENTITY,
            frame: IDENTITY,
            ..Clip::zeroed()
        });
    }

    // A subpixel clip needs both the covering scissor and its exact edge.
    pub fn clip(&mut self, draw: &Draw) -> u32 {
        let a = draw.transform;
        let s = self.scale;
        let mut clip = self.clips[0];
        let [_, _, w, h] = clip.bounds;
        let r = draw.clip;
        let x = (r.x * s).clamp(0., w);
        let y = (r.y * s).clamp(0., h);
        let right = (r.right() * s).clamp(0., w);
        let bottom = (r.bottom() * s).clamp(0., h);
        let det = a.a * a.d - a.b * a.c;
        if det != 0. && det.is_finite() && x < right && y < bottom {
            clip.bounds = [
                x.floor(),
                y.floor(),
                right.ceil() - x.floor(),
                bottom.ceil() - y.floor(),
            ];
            clip.shape = [x, y, right - x, bottom - y];
            clip.transform = [a.a * s, a.b * s, a.c * s, a.d * s];
            clip.transform_offset = [a.tx * s, a.ty * s, 0., 0.];
            for constraint in draw.clips.iter() {
                let Some(inv) = constraint.transform.inverse() else {
                    clip.bounds = [0.; 4];
                    break;
                };
                // Each link maps device samples directly to a local shape.
                // Only the last entry supplies the primitive transform.
                let link = Clip {
                    frame: [inv.a / s, inv.b / s, inv.c / s, inv.d / s],
                    frame_offset: [inv.tx, inv.ty, 0., 0.],
                    shape: bounds(constraint.bounds),
                    corner_radii: constraint.corners.fit(constraint.bounds).values(),
                    ..clip
                };
                clip.outer[0] = self.push_clip(link);
            }
        } else {
            clip.bounds = [0.; 4];
            clip.shape = clip.bounds;
        }
        self.push_clip(clip)
    }

    pub fn push_clip(&mut self, clip: Clip) -> u32 {
        if self.clips.len() == 1 || self.clips.last() != Some(&clip) {
            self.clips.push(clip);
        }
        (self.clips.len() - 1) as u32
    }

    fn batch(&mut self, kind: Kind, texture: u32, start: usize) {
        // Only adjacent compatible draws may be combined. Translucency makes
        // regrouping by texture across another primitive observably wrong.
        if let Some(last) = self.batches.last_mut()
            && last.kind() == kind
            && last.texture == texture
        {
            last.count += 1;
            return;
        }
        self.batches.push(Batch {
            kind: kind as u32,
            texture,
            start: start as u32,
            count: 1,
        });
    }

    pub fn shape(&mut self, clip: u32, draw: &Draw) -> bool {
        match draw.paint {
            Paint::Panel {
                rect,
                color,
                corners,
                borders,
                border_color,
            } => {
                self.batch(Kind::Quad, 0, self.quads.len());
                self.quads.push(Quad {
                    clip,
                    bounds: bounds(rect),
                    background: rgba(color, draw.opacity),
                    border_color: rgba(border_color, draw.opacity),
                    corner_radii: corners.fit(rect).values(),
                    border_widths: borders.values(),
                    ..Quad::zeroed()
                });
            }
            Paint::BoxShadow {
                rect,
                corners,
                shadow,
            } => {
                let spread = if shadow.inset {
                    -shadow.spread
                } else {
                    shadow.spread
                };
                let shape = Rect::new(
                    rect.x + shadow.offset.x - spread,
                    rect.y + shadow.offset.y - spread,
                    (rect.width + 2. * spread).max(0.),
                    (rect.height + 2. * spread).max(0.),
                );
                if !shadow.inset && shape.is_empty() {
                    return true;
                }
                let corner_radii = corners.fit(rect).values();
                let max_radius = shape.width.min(shape.height) * 0.5;
                self.batch(Kind::Shadow, 0, self.shadows.len());
                self.shadows.push(Shadow {
                    clip,
                    inset: u32::from(shadow.inset),
                    bounds: bounds(rect),
                    corner_radii,
                    shape_bounds: bounds(shape),
                    shape_radii: corner_radii.map(|r| {
                        if r > 0. {
                            (r + spread).max(0.).min(max_radius)
                        } else {
                            0.
                        }
                    }),
                    color: rgba(shadow.color, draw.opacity),
                    sigma: shadow.blur.max(0.) * 0.5,
                    ..Shadow::zeroed()
                });
            }
            Paint::Quad {
                rect,
                color,
                radius,
                border,
                border_color,
            } => self.quad(
                clip,
                rect,
                color,
                radius,
                border,
                border_color,
                draw.opacity,
            ),
            Paint::Shadow {
                rect,
                radius,
                blur,
                color,
            } => self.shadow(clip, rect, radius, blur, color, draw.opacity),
            _ => return false,
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn quad(
        &mut self,
        clip: u32,
        rect: Rect,
        color: Color,
        radius: f32,
        border: f32,
        border_color: Color,
        opacity: f32,
    ) {
        self.batch(Kind::Quad, 0, self.quads.len());
        self.quads.push(Quad {
            clip,
            bounds: bounds(rect),
            background: rgba(color, opacity),
            border_color: rgba(border_color, opacity),
            corner_radii: radii(rect, radius),
            border_widths: [border.max(0.); 4],
            ..Quad::zeroed()
        });
    }

    pub fn shadow(
        &mut self,
        clip: u32,
        rect: Rect,
        radius: f32,
        blur: f32,
        color: Color,
        opacity: f32,
    ) {
        self.batch(Kind::Shadow, 0, self.shadows.len());
        self.shadows.push(Shadow {
            clip,
            shape_bounds: bounds(rect),
            shape_radii: radii(rect, radius),
            color: rgba(color, opacity),
            sigma: blur.max(0.) * 0.5,
            ..Shadow::zeroed()
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sprite(
        &mut self,
        clip: u32,
        rect: Rect,
        texture: u32,
        source: Rect,
        radius: f32,
        tint: Color,
        opacity: f32,
        premultiplied: bool,
    ) {
        self.batch(Kind::Sprite, texture, self.sprites.len());
        self.sprites.push(Sprite {
            clip,
            texture,
            bounds: bounds(rect),
            source: bounds(source),
            corner_radii: radii(rect, radius),
            tint: rgba(tint, opacity),
            alpha: u32::from(!premultiplied),
            ..Sprite::zeroed()
        });
    }

    pub fn image_region(&mut self, draw: &Draw, clip: u32, texture: u32, tile: Rect) {
        let Paint::ImageRegion {
            rect,
            source,
            ref image,
            corners,
            tint,
            nearest,
        } = draw.paint
        else {
            return;
        };
        let w = image.width as f32;
        let h = image.height as f32;
        let src = source.intersection(Rect::new(0., 0., w, h));
        if src.is_empty() || rect.is_empty() {
            return;
        }
        let sx = tile.width / w;
        let sy = tile.height / h;
        self.batch(Kind::Sprite, texture, self.sprites.len());
        self.sprites.push(Sprite {
            clip,
            texture,
            bounds: bounds(rect),
            source: [
                tile.x + src.x * sx,
                tile.y + src.y * sy,
                src.width * sx,
                src.height * sy,
            ],
            corner_radii: corners.fit(rect).values(),
            tint: rgba(tint, draw.opacity),
            nearest: u32::from(nearest),
            ..Sprite::zeroed()
        });
    }

    pub fn mask(
        &mut self,
        clip: u32,
        rect: Rect,
        texture: u32,
        source: Rect,
        color: Color,
        opacity: f32,
    ) {
        self.batch(Kind::Mask, texture, self.masks.len());
        self.masks.push(Mask {
            clip,
            texture,
            bounds: bounds(rect),
            source: bounds(source),
            color: rgba(color, opacity),
            ..Mask::zeroed()
        });
    }
}

#[cfg(any(target_vendor = "apple", target_os = "windows"))]
pub(crate) mod atlas;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_a_feature_or_fallback_invalidates_a_shaped_run() {
        let text = "1111".into();
        let base = crate::Font::default();
        let changed = base
            .clone()
            .with_features([crate::FontFeature::TABULAR_NUMBERS]);
        let fallback = base.clone().with_fallbacks(["Symbols"]);
        let key = RunKey::new(&text, &base);
        assert!(key != RunKey::new(&text, &changed));
        assert!(key != RunKey::new(&text, &fallback));
    }

    #[test]
    fn translucent_batches_keep_painter_order() {
        let mut f = Instances::default();
        f.reset(Size::new(20., 20.), 1.);
        let r = Rect::new(0., 0., 10., 10.);
        let ink = Color::rgba(80, 80, 80, 128);
        f.mask(0, r, 1, r, ink, 0.5);
        f.mask(0, r, 1, r, ink, 0.5);
        f.mask(0, r, 2, r, ink, 0.5);
        f.quad(0, r, ink, 0., 0., ink, 0.5);
        f.mask(0, r, 1, r, ink, 0.5);
        let order = f
            .batches
            .iter()
            .map(|b| (b.kind(), b.texture, b.start, b.count))
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            [
                (Kind::Mask, 1, 0, 2),
                (Kind::Mask, 2, 2, 1),
                (Kind::Quad, 0, 0, 1),
                (Kind::Mask, 1, 3, 1),
            ]
        );
        assert_eq!(f.quads[0].background[3], 64. / 255.);
    }
}
