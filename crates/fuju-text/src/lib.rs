#![cfg(target_os = "linux")]

use std::{ptr, slice};
use swash::scale::image::{Content, Image};
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Format, Transform, Vector};
use swash::{CacheKey, FontRef};

pub struct Face {
    bytes: Box<[u8]>,
    offset: u32,
    key: CacheKey,
    context: ScaleContext,
    image: Image,
}

#[repr(C)]
pub struct GlyphMask {
    pixels: *const u8,
    width: u32,
    height: u32,
    left: i32,
    top: i32,
}

/// # Safety
/// `data` must point to `length` readable bytes for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_text_open(data: *const u8, length: usize, index: u32) -> *mut Face {
    if data.is_null() || length == 0 || length > isize::MAX as usize {
        return ptr::null_mut();
    }
    // SAFETY: the caller keeps the original data readable until it has been copied.
    let bytes: Box<[u8]> = unsafe { slice::from_raw_parts(data, length) }.into();
    let Some(font) = FontRef::from_index(&bytes, index as usize) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(Face {
        offset: font.offset,
        key: font.key,
        bytes,
        context: ScaleContext::new(),
        image: Image::new(),
    }))
}

/// # Safety
/// `face` must be null or a live handle returned by `tcode_text_open`, owned by the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_text_close(face: *mut Face) {
    if !face.is_null() {
        // SAFETY: ownership returns to Rust exactly once.
        drop(unsafe { Box::from_raw(face) });
    }
}

/// # Safety
/// `face` must be uniquely accessible, `mask` writable. The pixel buffer remains valid until the
/// next rasterization on this face or its destruction. The caller must copy it before then.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_text_lcd_mask(
    face: *mut Face,
    glyph: u16,
    device_size: f32,
    fraction: f32,
    italic: bool,
    mask: *mut GlyphMask,
) -> bool {
    // SAFETY: the caller grants exclusive access to both objects on the drawing thread.
    let (Some(face), Some(mask)) = (unsafe { face.as_mut() }, unsafe { mask.as_mut() }) else {
        return false;
    };
    if !device_size.is_finite() || device_size <= 0.0 || !fraction.is_finite() {
        return false;
    }
    let font = FontRef {
        data: &face.bytes,
        offset: face.offset,
        key: face.key,
    };
    let mut scaler = face
        .context
        .builder(font)
        .size(device_size)
        .hint(true)
        .build();
    let mut renderer = Render::new(&[Source::Bitmap(StrikeWith::ExactSize), Source::Outline]);
    renderer
        .format(Format::subpixel_bgra())
        .offset(Vector::new(fraction, 0.0));
    if italic {
        renderer.transform(Some(Transform {
            yx: 0.212_556_56,
            ..Transform::IDENTITY
        }));
    }
    face.image.clear();
    if !renderer.render_into(&mut scaler, glyph, &mut face.image)
        || face.image.content != Content::SubpixelMask
    {
        return false;
    }
    let p = face.image.placement;
    *mask = GlyphMask {
        pixels: face.image.data.as_ptr(),
        width: p.width,
        height: p.height,
        left: p.left,
        top: -p.top,
    };
    true
}
