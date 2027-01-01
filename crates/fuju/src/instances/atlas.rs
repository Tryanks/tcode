//! Device-independent placement and caching shared by the native renderers.
//! Each renderer drains pending uploads before encoding the first draw.
use super::Instances;
use crate::{Color, Draw, Image, Paint, Path, Point, Rect, Scene, Size, Verb, rasterize_path};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

const PAGE: u32 = 1024;
const MAX_BYTES: usize = 128 * 1024 * 1024;

#[derive(Default)]
struct Shelf {
    texture: Option<u32>,
    x: u32,
    y: u32,
    height: u32,
}

#[derive(Copy, Clone)]
pub(crate) struct Tile {
    pub texture: u32,
    pub rect: Rect,
    pub offset: Point,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) type GlyphKey = cosmic_text::CacheKey;

#[cfg(any(target_vendor = "apple", target_os = "windows"))]
#[derive(PartialEq, Eq, Hash)]
pub(crate) struct GlyphKey {
    pub face: usize,
    pub glyph: u16,
    pub scale: u32,
    pub x: u8,
    pub y: u8,
    pub ink: u32,
}

#[repr(C)]
pub(crate) struct Upload {
    pub offset: usize,
    pub texture: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub row_pitch: u32,
}

pub(crate) trait Device {
    type Texture;
    fn texture(&self, w: u32, h: u32, color: bool) -> Result<Self::Texture, String>;

    /// A constrained device may have to resample large images or paths.
    /// The caller supplies premultiplied RGBA or one byte of coverage.
    fn max_edge(&self) -> u32 {
        16384
    }
    fn fit(
        &self,
        width: u32,
        height: u32,
        _color: bool,
        _bytes: &[u8],
    ) -> Result<(u32, u32, Vec<u8>), String> {
        Err(format!("Unsupported atlas upload size {width} × {height}"))
    }
}

type VectorCache = HashMap<(usize, u32), (Arc<crate::Vector>, Rect, Tile)>;
type ImageCache = HashMap<(usize, u32, u32), (Arc<[u8]>, Tile)>;

// Paths can occur many times in a scene (for example, identical icons in
// different rows). Hash geometry without allocating a byte representation.
// Equality is checked on a hit so even colliding keys cannot display stale art.
fn path_hash(path: &Path) -> u64 {
    let mut hash = DefaultHasher::new();
    fn point(hash: &mut DefaultHasher, p: Point) {
        hash.write_u32(p.x.to_bits());
        hash.write_u32(p.y.to_bits());
    }
    for verb in &path.verbs {
        std::mem::discriminant(verb).hash(&mut hash);
        match *verb {
            Verb::Move(a) | Verb::Line(a) => point(&mut hash, a),
            Verb::Quad(a, b) => {
                point(&mut hash, a);
                point(&mut hash, b);
            }
            Verb::Cubic(a, b, c) => {
                point(&mut hash, a);
                point(&mut hash, b);
                point(&mut hash, c);
            }
            Verb::Close => {}
        }
    }
    hash.finish()
}

pub(crate) struct Atlas<T> {
    pub textures: Vec<T>,
    pub uploads: Vec<Upload>,
    pub pixels: Vec<u8>,
    shelves: [Shelf; 2],
    bytes: usize,
    // Keep the Arc alive while its allocation address is a cache key.
    images: ImageCache,
    vectors: VectorCache,
    paths: HashMap<(u64, u32, u32), (Path, Rect, Tile)>,
    glyphs: HashMap<GlyphKey, Option<Tile>>,
}

impl<T> Atlas<T> {
    pub fn new() -> Self {
        Self {
            textures: Vec::new(),
            uploads: Vec::new(),
            pixels: Vec::new(),
            shelves: Default::default(),
            bytes: 0,
            images: HashMap::new(),
            vectors: HashMap::new(),
            paths: HashMap::new(),
            glyphs: HashMap::new(),
        }
    }

    fn allocate(
        &mut self,
        device: &impl Device<Texture = T>,
        width: u32,
        height: u32,
        color: bool,
    ) -> Result<(u32, u32, u32), String> {
        let mut create = |w, h| -> Result<u32, String> {
            let texture = device.texture(w, h, color)?;
            self.bytes += (w as usize) * (h as usize) * if color { 4 } else { 1 };
            let id = self.textures.len() as u32;
            self.textures.push(texture);
            Ok(id)
        };
        if width > PAGE || height > PAGE {
            return Ok((create(width, height)?, 0, 0));
        }
        let shelf = &mut self.shelves[usize::from(color)];
        if shelf.x + width > PAGE {
            shelf.x = 0;
            shelf.y += shelf.height;
            shelf.height = 0;
        }
        if shelf.texture.is_none() || shelf.y + height > PAGE {
            *shelf = Shelf {
                texture: Some(create(PAGE, PAGE)?),
                ..Shelf::default()
            };
        }
        let place = (shelf.texture.unwrap(), shelf.x, shelf.y);
        shelf.x += width;
        shelf.height = shelf.height.max(height);
        Ok(place)
    }

    pub fn upload(
        &mut self,
        device: &impl Device<Texture = T>,
        width: u32,
        height: u32,
        color: bool,
        bytes: &[u8],
        offset: Point,
    ) -> Result<Tile, String> {
        let fitted;
        let (width, height, bytes) = if width.max(height) > device.max_edge() {
            let (w, h, data) = device.fit(width, height, color, bytes)?;
            fitted = data;
            (w, h, fitted.as_slice())
        } else {
            (width, height, bytes)
        };
        if !(1..=16384).contains(&width) || !(1..=16384).contains(&height) {
            return Err(format!("Unsupported atlas upload size {width} × {height}"));
        }
        let (texture, x, y) = self.allocate(device, width, height, color)?;
        let row = width as usize * if color { 4 } else { 1 };
        let pitch = row.next_multiple_of(256);
        assert!(row > 0 && height > 0 && bytes.len() == row * height as usize);
        let start = self.pixels.len();
        self.pixels.resize(start + pitch * height as usize, 0);
        for (dst, src) in self.pixels[start..]
            .chunks_exact_mut(pitch)
            .zip(bytes.chunks_exact(row))
        {
            dst[..row].copy_from_slice(src);
        }
        self.uploads.push(Upload {
            offset: start,
            texture,
            x,
            y,
            width,
            height,
            row_pitch: pitch as u32,
        });
        Ok(Tile {
            texture,
            rect: Rect::new(x as f32, y as f32, width as f32, height as f32),
            offset,
        })
    }

    fn image(&mut self, device: &impl Device<Texture = T>, image: &Image) -> Result<Tile, String> {
        if !image.is_valid() {
            return Err("Invalid RGBA image".into());
        }
        let key = (image.pixels.as_ptr() as usize, image.width, image.height);
        if let Some((_, tile)) = self.images.get(&key) {
            return Ok(*tile);
        }
        // Caller-supplied RGBA is straight. Premultiply before any
        // filtering. Normally this can happen in the staging buffer.
        let large = image.width.max(image.height) > device.max_edge();
        let mut resized;
        let bytes = if large {
            resized = image.pixels.to_vec();
            super::premultiply(&mut resized);
            &resized[..]
        } else {
            &image.pixels
        };
        let tile = self.upload(device, image.width, image.height, true, bytes, Point::ZERO)?;
        if !large {
            let start = self.uploads.last().unwrap().offset;
            super::premultiply(&mut self.pixels[start..]);
        }
        self.images.insert(key, (image.pixels.clone(), tile));
        Ok(tile)
    }

    fn path(
        &mut self,
        device: &impl Device<Texture = T>,
        path: &Path,
        stroke: f32,
        scale: f32,
    ) -> Result<Option<(Rect, Tile)>, String> {
        let key = (path_hash(path), stroke.to_bits(), scale.to_bits());
        if let Some((prior, rect, tile)) = self.paths.get(&key)
            && prior == path
        {
            return Ok(Some((*rect, *tile)));
        }
        let Some((rect, image)) = rasterize_path(path, stroke, scale) else {
            return Ok(None);
        };
        let coverage: Vec<u8> = image.pixels.iter().skip(3).step_by(4).copied().collect();
        let tile = self.upload(
            device,
            image.width,
            image.height,
            false,
            &coverage,
            Point::ZERO,
        )?;
        self.paths.insert(key, (path.clone(), rect, tile));
        Ok(Some((rect, tile)))
    }

    pub fn glyph(
        &mut self,
        key: GlyphKey,
        raster: impl FnOnce(&mut Self) -> Result<Option<Tile>, String>,
    ) -> Result<Option<Tile>, String> {
        if let Some(tile) = self.glyphs.get(&key) {
            return Ok(*tile);
        }
        let tile = raster(self)?;
        self.glyphs.insert(key, tile);
        Ok(tile)
    }

    pub fn encode(
        &mut self,
        device: &impl Device<Texture = T>,
        instances: &mut Instances,
        scene: &Scene,
        size: Size,
        scale: f32,
        mut text: impl FnMut(&mut Self, &mut Instances, &Draw, u32) -> Result<(), String>,
    ) -> Result<(), String> {
        // Never evict tiles referenced by this frame. Outstanding GPU work
        // holds native resource references until the command buffer completes.
        if self.bytes > MAX_BYTES
            || self.paths.len() + self.vectors.len() > 2048
            || self.glyphs.len() > 128 * 1024
        {
            *self = Self::new();
        }
        self.uploads.clear();
        self.pixels.clear();
        // A one-off photo must not leave a full extra copy in staging until
        // the window closes. Keep capacity for ordinary glyph uploads.
        if self.pixels.capacity() > 8 * 1024 * 1024 {
            self.pixels = Vec::new();
        }
        instances.reset(size, scale);
        for draw in &scene.items {
            if draw.opacity <= 0. || draw.clip.is_empty() {
                continue;
            }
            let clip = instances.clip(draw);
            if instances.clips[clip as usize].bounds[2] <= 0. || instances.shape(clip, draw) {
                continue;
            }
            match &draw.paint {
                Paint::Vector(vector) => {
                    let [a, b, c, d] = instances.clips[clip as usize].transform;
                    let scale = a.hypot(b).max(c.hypot(d)).clamp(0.001, 64.);
                    let key = (Arc::as_ptr(vector) as usize, scale.to_bits());
                    let (rect, tile) = if let Some((_, rect, tile)) = self.vectors.get(&key) {
                        (*rect, *tile)
                    } else {
                        let Some((rect, pix)) = vector.pixmap(scale) else {
                            continue;
                        };
                        // tiny-skia already supplies premultiplied RGBA.
                        let tile = self.upload(
                            device,
                            pix.width(),
                            pix.height(),
                            true,
                            pix.data(),
                            Point::ZERO,
                        )?;
                        self.vectors.insert(key, (vector.clone(), rect, tile));
                        (rect, tile)
                    };
                    instances.sprite(
                        clip,
                        rect,
                        tile.texture,
                        tile.rect,
                        0.,
                        Color::WHITE,
                        draw.opacity,
                        true,
                    );
                }
                Paint::ImageRegion { image, .. } if image.is_valid() => {
                    let tile = self.image(device, image)?;
                    instances.image_region(draw, clip, tile.texture, tile.rect);
                }
                Paint::Image {
                    rect,
                    image,
                    radius,
                } if !rect.is_empty() => {
                    let tile = self.image(device, image)?;
                    instances.sprite(
                        clip,
                        *rect,
                        tile.texture,
                        tile.rect,
                        *radius,
                        Color::WHITE,
                        draw.opacity,
                        true,
                    );
                }
                Paint::Path {
                    path,
                    color,
                    stroke,
                } => {
                    let [a, b, c, d] = instances.clips[clip as usize].transform;
                    let scale = a.hypot(b).max(c.hypot(d));
                    if let Some((rect, tile)) = self.path(device, path, *stroke, scale)? {
                        instances.mask(clip, rect, tile.texture, tile.rect, *color, draw.opacity);
                        // Image coverage is already final. Exclude paths from DirectWrite gamma correction.
                        instances.masks.last_mut().unwrap().reserved = 1;
                    }
                }
                Paint::Text { text: content, .. } if !content.is_empty() => {
                    text(self, instances, draw, clip)?
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// A scaled and translated run is rasterized at its final device positions.
/// General affine maps retain their linear part for texture filtering.
pub(crate) fn glyph_space(instances: &mut Instances, clip: u32) -> (u32, f32, Point) {
    let mut c = instances.clips[clip as usize];
    let [a, b, s, d] = c.transform;
    let scale = a.hypot(b).max(s.hypot(d)).clamp(0.001, 64.);
    let mut offset = Point::ZERO;
    c.transform = c.transform.map(|v| v / scale);
    if c.transform == [1., 0., 0., 1.] {
        offset = Point::new(c.transform_offset[0], c.transform_offset[1]);
        c.transform_offset = [0.; 4];
    }
    (instances.push_clip(c), scale, offset)
}

/// Keep overhangs around the visible part of a long run. Pens and clip
/// edges live in local logical pixels, before subpixel raster placement.
pub(crate) fn pen_range(draw: &Draw, x: f32, em: f32) -> std::ops::RangeInclusive<f32> {
    let Some(inverse) = draw.transform.inverse() else {
        return f32::NEG_INFINITY..=f32::INFINITY;
    };
    let visible = inverse.bounds(draw.clip);
    let margin = 4. * em;
    visible.x - x - margin..=visible.right() - x + margin
}

#[cfg(any(target_vendor = "apple", target_os = "windows", test))]
pub(crate) fn quarter(p: f32) -> (f32, u8) {
    let q = (p * 4.).round() * 0.25;
    (q.floor(), ((q - q.floor()) * 4.) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subpixel_bins_wrap_across_zero() {
        assert_eq!(quarter(-0.24), (-1., 3));
        assert_eq!(quarter(-0.11), (0., 0));
        assert_eq!(quarter(0.89), (1., 0));
    }
}
