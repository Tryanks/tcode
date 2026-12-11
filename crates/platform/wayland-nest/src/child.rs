//! Subsurface role and fractional buffer scaling for callers that supply only a parent window.
use crate::server::State;
use crate::{Crop, Placement};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_subcompositor::WlSubcompositor, wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{QueueHandle, delegate_noop};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};

pub(crate) struct Globals {
    compositor: WlCompositor,
    subsurfaces: WlSubcompositor,
    viewporter: Option<WpViewporter>,
}

impl Globals {
    pub fn bind(globals: &GlobalList, queue: &QueueHandle<State>) -> Option<Self> {
        Some(Self {
            compositor: globals.bind(queue, 4..=4, ()).ok()?,
            subsurfaces: globals.bind(queue, 1..=1, ()).ok()?,
            viewporter: globals.bind(queue, 1..=1, ()).ok(),
        })
    }

    pub fn create(&self, parent: &WlSurface, queue: &QueueHandle<State>) -> Child {
        let surface = self.compositor.create_surface(queue, ());
        let role = self.subsurfaces.get_subsurface(&surface, parent, queue, ());
        role.set_desync();
        let viewport = self
            .viewporter
            .as_ref()
            .map(|manager| manager.get_viewport(&surface, queue, ()));
        Child {
            surface,
            role,
            viewport,
        }
    }
}

pub(crate) struct Child {
    pub surface: WlSurface,
    role: WlSubsurface,
    viewport: Option<WpViewport>,
}

impl Child {
    pub fn place(
        &mut self,
        pos: (i32, i32),
        size: (i32, i32),
        crop: Crop,
        scale: f32,
    ) -> Option<Placement> {
        if crop.width <= 0 || crop.height <= 0 {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
            return None;
        }
        self.role
            .set_position(pos.0.saturating_add(crop.x), pos.1.saturating_add(crop.y));
        let scale = if let Some(viewport) = self.viewport.as_ref() {
            viewport.set_destination(crop.width, crop.height);
            scale
        } else {
            let integer = scale.round().max(1.) as i32;
            self.surface.set_buffer_scale(integer);
            integer as f32
        };
        let device = |logical: i32| (logical as f32 * scale).round() as i32;
        let left = device(crop.x);
        let top = device(crop.y);
        Some(Placement {
            width: device(size.0).max(1) as u32,
            height: device(size.1).max(1) as u32,
            scale,
            crop: Crop {
                x: left,
                y: top,
                width: (device(crop.x.saturating_add(crop.width)) - left).max(1),
                height: (device(crop.y.saturating_add(crop.height)) - top).max(1),
            },
        })
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        if let Some(viewport) = self.viewport.take() {
            viewport.destroy();
        }
        self.role.destroy();
        self.surface.destroy();
    }
}

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlSubcompositor);
delegate_noop!(State: ignore WlSubsurface);
delegate_noop!(State: ignore WpViewporter);
delegate_noop!(State: ignore WpViewport);
