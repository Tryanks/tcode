use super::*;
use crate::native::composition::{LayerPlacement, LayerTarget};
use std::sync::Arc;
use winit::window::Window;

unsafe extern "C" {
    fn fj_layer_create(owner: *mut c_void, client: *mut *mut c_void) -> *mut c_void;
    fn fj_layer_place(group: *mut c_void, rects: *const f32);
    fn fj_layer_foreground(group: *mut c_void, owner: *mut c_void, show: bool) -> *mut c_void;
    fn fj_layer_raise(group: *mut c_void);
}

pub(crate) struct Platform(Object);
pub(crate) struct Layer {
    group: Object,
    content: NonNull<c_void>,
}

impl Platform {
    pub(crate) fn new(_: &Arc<Window>, renderer: &mut Renderer) -> Result<Self, String> {
        let ctx = renderer.device.0;
        // Hold the renderer until the last attached client is disconnected.
        unsafe { CFRetain(ctx.as_ptr()) };
        Ok(Self(Object(ctx)))
    }
    pub(crate) fn create(&self) -> Result<Layer, String> {
        let mut content = ptr::null_mut();
        let group = unsafe { fj_layer_create(self.0.0.as_ptr(), &mut content) };
        Ok(Layer {
            group: Object(NonNull::new(group).ok_or("No attached Metal layer")?),
            content: NonNull::new(content).ok_or("No content layer")?,
        })
    }

    pub(crate) fn finish<'a>(
        &mut self,
        layers: impl Iterator<Item = &'a Layer>,
        reorder: bool,
    ) -> Result<(), String> {
        if reorder {
            for layer in layers {
                unsafe { fj_layer_raise(layer.group.0.as_ptr()) }
            }
        }
        Ok(())
    }
}

impl Layer {
    pub(crate) fn target<'a>(&'a self, window: &'a Window) -> Result<LayerTarget<'a>, String> {
        Ok(LayerTarget {
            window,
            layer: self.content,
        })
    }

    pub(crate) fn place(
        &mut self,
        _: &mut Platform,
        placement: Option<LayerPlacement>,
    ) -> Result<(), String> {
        let rects = placement.map(|p| {
            let r = p.bounds;
            let v = p.viewport;
            [
                r.x, r.y, r.width, r.height, v.x, v.y, v.width, v.height, p.scale,
            ]
        });
        // The bridge copies both rectangles during this call.
        unsafe {
            fj_layer_place(
                self.group.0.as_ptr(),
                rects.as_ref().map_or(ptr::null(), |r| r.as_ptr()),
            )
        }
        Ok(())
    }

    pub(crate) fn foreground(
        &mut self,
        _: &mut Platform,
        renderer: &mut Renderer,
        scene: &Scene,
        size: Size,
        scale: f32,
    ) -> Result<bool, String> {
        let show = !scene.items.is_empty();
        // The group's transparent Metal layer uses the window device, queue
        // and atlas. The client never sees or owns this layer.
        let raw =
            unsafe { fj_layer_foreground(self.group.0.as_ptr(), renderer.device.0.as_ptr(), show) };
        if show {
            let layer = NonNull::new(raw).ok_or("Failed to allocate a Metal layer")?;
            renderer.submit(scene, size, scale, false, Some(layer))?;
        }
        Ok(false)
    }
}
