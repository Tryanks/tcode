//! Native Apple backend. Core Text shapes and rasterizes runs, ImageIO decodes
//! images, and a CAMetalLayer presents Metal draws on AppKit or UIKit.
mod bridge;
mod text;
pub use text::Fonts;

use self::{bridge::*, text::Shaper};
use crate::{
    Color, Draw, Image, Paint, Point, Rect, Scene, Size,
    instances::{Instances, atlas::*, rgba},
};
use raw_window_handle::RawWindowHandle;
use std::{
    ffi::c_void,
    ptr::{self, NonNull},
};

#[repr(transparent)]
struct Object(NonNull<c_void>);

impl Drop for Object {
    fn drop(&mut self) {
        // Metal bridge constructors return retained objects.
        unsafe { fj_metal_release(self.0.as_ptr()) }
    }
}

impl Device for Object {
    type Texture = Object;
    fn texture(&self, w: u32, h: u32, color: bool) -> Result<Object, String> {
        let result = unsafe { fj_metal_texture(self.0.as_ptr(), w, h, color) };
        NonNull::new(result)
            .map(Object)
            .ok_or_else(|| format!("Could not allocate {w} × {h} Metal texture"))
    }
}

/// Decode the first frame in sRGB, applying any EXIF orientation.
pub fn decode_image(bytes: &[u8]) -> Result<Image, String> {
    let mut bmp = Bitmap::default();
    if !unsafe { fj_apple_decode(Slice::new(bytes), &mut bmp) } {
        return Err(
            "ImageIO could not decode this image or its dimensions exceed the limit".into(),
        );
    }
    // On success ImageIO has filled width * height pixels, four bytes each.
    let pixels = unsafe {
        std::slice::from_raw_parts(bmp.pixels, bmp.width as usize * bmp.height as usize * 4)
    };
    straight(bmp.width, bmp.height, pixels.to_vec(), false)
}

fn straight(w: u32, h: u32, mut pixels: Vec<u8>, bgra: bool) -> Result<Image, String> {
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

/// A thread-bound renderer with its own Metal command queue and glyph atlas.
pub struct Renderer {
    device: Object,
    shaper: Shaper,
    atlas: Atlas<Object>,
    instances: Instances,
    smooth: bool,
}

impl Renderer {
    /// Set the font inventory used by the layout engine and discard
    /// cached glyphs that belonged to the previous inventory.
    pub fn set_fonts(&mut self, fonts: Fonts) {
        self.shaper.reset(fonts);
        self.atlas = Atlas::new();
    }

    /// Attach a layer to an existing NSView or UIView.
    ///
    /// # Safety
    /// Call from the main thread with a live native view. Keep the view alive
    /// until the renderer is dropped, and render and drop on the same thread.
    pub unsafe fn new(handle: RawWindowHandle) -> Result<Self, String> {
        let view = match handle {
            #[cfg(target_os = "macos")]
            RawWindowHandle::AppKit(h) => h.ns_view.as_ptr(),
            #[cfg(target_os = "ios")]
            RawWindowHandle::UiKit(h) => h.ui_view.as_ptr(),
            _ => return Err("Expected an Apple view handle".into()),
        };
        Self::create(view)
    }

    /// Create a Metal renderer for offscreen targets only.
    pub fn offscreen() -> Result<Self, String> {
        Self::create(ptr::null_mut())
    }

    fn create(view: *mut c_void) -> Result<Self, String> {
        let mut error = [0u8; 2048];
        let shader = Slice::new(include_bytes!("scene.metal"));
        let raw = unsafe { fj_metal_create(view, shader, error.as_mut_ptr(), error.len()) };
        let device = Object(NonNull::new(raw).ok_or_else(|| {
            let end = error.iter().position(|&b| b == 0).unwrap_or(error.len());
            String::from_utf8_lossy(&error[..end]).into_owned()
        })?);
        Ok(Self {
            device,
            shaper: Shaper::default(),
            atlas: Atlas::new(),
            instances: Instances::default(),
            smooth: unsafe { fj_apple_smoothing() },
        })
    }

    /// Present a frame. The logical viewport and backing-store scale are
    /// independent, so a display change does not require another layout.
    pub fn render(&mut self, scene: &Scene, size: Size, scale: f32) -> Result<(), String> {
        if size.width == 0. || size.height == 0. {
            return Ok(());
        }
        self.submit(scene, size, scale, false).map(|_| ())
    }

    /// Render to an independent target and read back straight-alpha RGBA.
    pub fn render_pixels(
        &mut self,
        scene: &Scene,
        size: Size,
        scale: f32,
    ) -> Result<Image, String> {
        let (w, h, bytes) = self.submit(scene, size, scale, true)?;
        straight(w, h, bytes, true)
    }

    fn submit(
        &mut self,
        scene: &Scene,
        size: Size,
        scale: f32,
        readback: bool,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let width = (size.width * scale).round() as u32;
        let height = (size.height * scale).round() as u32;
        if scale <= 0.
            || !(1..=16384).contains(&width)
            || !(1..=16384).contains(&height)
            || readback && width * height > 64 * 1024 * 1024
        {
            return Err("Invalid Metal target dimensions".into());
        }
        if self.shaper.full() {
            self.set_fonts(self.shaper.fonts.clone());
        }
        let device = &self.device;
        let result = self.atlas.encode(
            device,
            &mut self.instances,
            scene,
            size,
            scale,
            |atlas, list, draw, clip| {
                encode_text(
                    device,
                    &mut self.shaper,
                    self.smooth,
                    atlas,
                    list,
                    draw,
                    clip,
                )
            },
        );
        if let Err(error) = result {
            // A failed frame may contain new cache entries not on the GPU.
            self.atlas = Atlas::new();
            return Err(error);
        }
        let f = &self.instances;
        let a = &self.atlas;
        let frame = Frame {
            clips: Slice::new(&f.clips),
            quads: Slice::new(&f.quads),
            masks: Slice::new(&f.masks),
            shadows: Slice::new(&f.shadows),
            sprites: Slice::new(&f.sprites),
            pixels: Slice::new(&a.pixels),
            batches: f.batches.as_ptr(),
            batch_count: f.batches.len(),
            textures: a.textures.as_ptr(),
            uploads: a.uploads.as_ptr(),
            upload_count: a.uploads.len(),
            width,
            height,
            scale,
            clear: rgba(scene.clear, 1.),
        };
        let mut bytes = Vec::new();
        let out = if readback {
            bytes.resize((width * height * 4) as usize, 0);
            bytes.as_mut_ptr()
        } else {
            ptr::null_mut()
        };
        // Native code copies the borrowed frame contents before returning and
        // waits for completion when a destination buffer is provided.
        if !unsafe { fj_metal_submit(device.0.as_ptr(), &frame, out) } {
            self.atlas = Atlas::new();
            return Err("Metal could not submit the frame".into());
        }
        Ok((width, height, bytes))
    }
}

fn tone(color: Color) -> u32 {
    fn linear(c: u8) -> f32 {
        let x = f32::from(c) / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    }
    (4. * (0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b))).round()
        as u32
}

fn encode_text(
    device: &Object,
    shaper: &mut Shaper,
    smooth: bool,
    atlas: &mut Atlas<Object>,
    list: &mut Instances,
    draw: &Draw,
    clip: u32,
) -> Result<(), String> {
    let Paint::Text {
        origin,
        text,
        font,
        color,
        ..
    } = &draw.paint
    else {
        unreachable!()
    };
    let (clip, scale, offset) = glyph_space(list, clip);
    let (glyphs, faces) = shaper.shape(text, font);
    let gray = if smooth { tone(*color) } else { 0 };
    let rgb = u32::from_be_bytes([0, color.r, color.g, color.b]);
    for g in glyphs {
        let (x, sx) = quarter((origin.x + g.x) * scale + offset.x);
        let (y, sy) = quarter((origin.y + g.y) * scale + offset.y);
        let face = &faces[g.face];
        let colored = face.flags & 1 != 0;
        let ink = if colored { rgb } else { gray };
        let key = GlyphKey {
            face: g.face,
            glyph: g.glyph,
            scale: scale.to_bits(),
            x: sx,
            y: sy,
            ink,
        };
        let tile = atlas.glyph(key, |a| {
            let mut bmp = Bitmap::default();
            if !unsafe {
                fj_apple_raster(
                    face.raw(),
                    g.glyph,
                    face.flags,
                    scale,
                    f32::from(sx) * 0.25,
                    f32::from(sy) * 0.25,
                    smooth,
                    ink,
                    &mut bmp,
                )
            } {
                return Err("Core Text could not rasterize a glyph".into());
            }
            if bmp.pixels.is_null() {
                return Ok(None);
            }
            let len = bmp.width as usize * bmp.height as usize * if colored { 4 } else { 1 };
            // The font color bit controls both the C allocation and its stride.
            let pixels = unsafe { std::slice::from_raw_parts(bmp.pixels, len) };
            a.upload(
                device,
                bmp.width,
                bmp.height,
                colored,
                pixels,
                Point::new(bmp.left, bmp.top),
            )
            .map(Some)
        })?;
        let Some(tile) = tile else { continue };
        let rect = Rect::new(
            x + tile.offset.x,
            y + tile.offset.y,
            tile.rect.width,
            tile.rect.height,
        );
        if colored {
            list.sprite(
                clip,
                rect,
                tile.texture,
                tile.rect,
                0.,
                Color::WHITE,
                draw.opacity * f32::from(color.a) / 255.,
                true,
            );
        } else {
            list.mask(clip, rect, tile.texture, tile.rect, *color, draw.opacity);
        }
    }
    Ok(())
}
