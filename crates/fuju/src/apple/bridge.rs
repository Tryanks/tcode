use super::Object;
use crate::instances::Batch;
use std::ffi::c_void;

#[repr(C)]
pub(super) struct FaceRequest {
    pub family: Slice,
    pub descriptor: *const c_void,
    pub axis_weight: f32,
}

#[repr(C)]
pub(super) struct Slice {
    bytes: *const c_void,
    len: usize,
}

impl Slice {
    pub fn new<T>(s: &[T]) -> Self {
        Self {
            bytes: s.as_ptr().cast(),
            len: size_of_val(s),
        }
    }
}

#[derive(Default)]
#[repr(C)]
pub(super) struct Metrics {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub glyphs: usize,
}

#[derive(Default)]
#[repr(C)]
pub(super) struct Caret {
    pub utf16: i64,
    pub x: f32,
    pub edges: u32,
}

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub(super) struct Glyph {
    pub font: *const c_void,
    pub x: f32,
    pub y: f32,
    pub glyph: u16,
}

#[derive(Default)]
#[repr(C)]
pub(super) struct Bitmap {
    pub pixels: *mut u8,
    pub width: u32,
    pub height: u32,
    pub left: f32,
    pub top: f32,
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe { free(self.pixels.cast()) }
    }
}

use crate::instances::atlas::Upload;

#[repr(C)]
pub(super) struct Frame {
    pub clips: Slice,
    pub quads: Slice,
    pub masks: Slice,
    pub shadows: Slice,
    pub sprites: Slice,
    pub pixels: Slice,
    pub batches: *const Batch,
    pub batch_count: usize,
    pub textures: *const Object,
    pub uploads: *const Upload,
    pub upload_count: usize,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub clear: [f32; 4],
}

unsafe extern "C" {
    pub fn fj_apple_descriptor(data: Slice) -> *const c_void;
    pub fn fj_apple_line(
        text: Slice,
        primary: FaceRequest,
        fallbacks: Slice,
        features: Slice,
        size: f32,
        weight: u16,
        italic: bool,
        metrics: *mut Metrics,
    ) -> *const c_void;
    pub fn fj_apple_carets(line: *const c_void, indices: *mut Caret, n: usize);
    pub fn fj_apple_glyphs(line: *const c_void, output: *mut Glyph);
    pub fn fj_apple_font_flags(font: *const c_void) -> u8;
    #[cfg(feature = "svg")]
    pub fn fj_apple_svg_face(
        sample: Slice,
        weight: u16,
        italic: bool,
        size: f32,
        metrics: *mut Metrics,
        name: *mut u8,
        capacity: usize,
    ) -> *const c_void;
    #[cfg(feature = "svg")]
    pub fn fj_apple_svg_outline(
        font: *const c_void,
        text: Slice,
        context: *mut c_void,
        append: unsafe extern "C" fn(*mut c_void, u32, *const [f64; 2]),
    ) -> f64;
    pub fn fj_apple_smoothing() -> bool;
    pub fn fj_apple_raster(
        font: *const c_void,
        glyph: u16,
        flags: u8,
        scale: f32,
        sx: f32,
        sy: f32,
        smooth: bool,
        ink: u32,
        bitmap: *mut Bitmap,
    ) -> bool;
    pub fn fj_apple_decode(input: Slice, bitmap: *mut Bitmap) -> bool;
    pub fn fj_metal_create(
        view: *mut c_void,
        shader: Slice,
        error: *mut u8,
        capacity: usize,
    ) -> *mut c_void;
    pub fn fj_metal_texture(ctx: *mut c_void, width: u32, height: u32, color: bool) -> *mut c_void;
    pub fn fj_metal_release(value: *mut c_void);
    pub fn fj_metal_submit(
        ctx: *mut c_void,
        frame: *const Frame,
        readback: *mut u8,
        layer: *mut c_void,
    ) -> bool;
    fn free(ptr: *mut c_void);
    pub fn CFRelease(obj: *const c_void);
    pub fn CFRetain(obj: *const c_void) -> *const c_void;
    pub fn CFEqual(a: *const c_void, b: *const c_void) -> u8;
}
