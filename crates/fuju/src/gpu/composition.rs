//! A Wayland child occupies the clipped portion of the document. Pass an
//! empty input region to the compositor so the window continues to receive
//! events for all children, including the transparent foreground.
use super::{Present, Presentation, Renderer, Scene, Size, State};
use crate::native::composition::{LayerPlacement, LayerTarget};
use raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WaylandWindowHandle,
    WindowHandle,
};
use std::{fs::File, io::Write, os::fd::AsFd, ptr::NonNull, sync::Arc};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_region::WlRegion,
        wl_registry,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use winit::window::Window;

struct Events;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Events: ignore WlSurface);
delegate_noop!(Events: ignore WlCompositor);
delegate_noop!(Events: ignore WlRegion);
delegate_noop!(Events: ignore WlSubcompositor);
delegate_noop!(Events: ignore WlSubsurface);
delegate_noop!(Events: ignore WpViewporter);
delegate_noop!(Events: ignore WpViewport);
delegate_noop!(Events: ignore WlShm);
delegate_noop!(Events: ignore WlShmPool);
delegate_noop!(Events: ignore WlBuffer);

pub(crate) struct Platform {
    parent: WlSurface,
    compositor: WlCompositor,
    sub: WlSubcompositor,
    viewporter: Option<WpViewporter>,
    shm: WlShm,
    queue: EventQueue<Events>,
    conn: Connection,
    // The guest connection and all of its objects drop before this window.
    window: Arc<Window>,
}
fn error(e: impl std::fmt::Display) -> String {
    format!("Wayland composition: {e}")
}
impl Platform {
    pub(crate) fn new(window: &Arc<Window>, _: &mut Renderer) -> Result<Self, String> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().map_err(error)?.as_raw()
        else {
            return Err("Native composition requires a Wayland window".into());
        };
        let RawWindowHandle::Wayland(parent) = window.window_handle().map_err(error)?.as_raw()
        else {
            return Err("Expected a Wayland surface".into());
        };
        // winit owns both objects. A guest backend uses a private callback
        // queue on the original display and never disconnects it.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let id =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), parent.surface.as_ptr().cast()) }
                .map_err(error)?;
        let parent = WlSurface::from_id(&conn, id).map_err(error)?;
        let (globals, queue) = registry_queue_init::<Events>(&conn).map_err(error)?;
        let q = queue.handle();
        Ok(Self {
            compositor: globals.bind(&q, 3..=6, ()).map_err(error)?,
            sub: globals.bind(&q, 1..=1, ()).map_err(error)?,
            viewporter: globals.bind(&q, 1..=1, ()).ok(),
            shm: globals.bind(&q, 1..=1, ()).map_err(error)?,
            parent,
            queue,
            conn,
            window: window.clone(),
        })
    }

    pub(crate) fn create(&self) -> Result<Layer, String> {
        let content = Plane::new(self, false);
        content.handle()?;
        Ok(Layer {
            content,
            foreground: None,
        })
    }

    pub(crate) fn finish<'a>(
        &mut self,
        layers: impl Iterator<Item = &'a Layer>,
        reorder: bool,
    ) -> Result<(), String> {
        if reorder {
            let mut previous = &self.parent;
            for layer in layers {
                for plane in std::iter::once(&layer.content)
                    .chain(layer.foreground.as_ref().map(|f| &f.plane))
                {
                    let role = plane
                        .role
                        .as_ref()
                        .ok_or("Missing Wayland subsurface role")?;
                    role.place_above(previous);
                    previous = &plane.surface;
                }
            }
        }
        // Positions and stacking become visible with the parent presentation.
        // Never wait for another event here. winit owns the display read.
        self.conn.backend().dispatch_inner_queue().map_err(error)?;
        self.queue.dispatch_pending(&mut Events).map_err(error)?;
        Ok(())
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        if let Some(v) = &self.viewporter {
            v.destroy()
        }
        self.sub.destroy();
        let _ = self.conn.flush();
    }
}

struct Plane {
    surface: WlSurface,
    role: Option<WlSubsurface>,
    viewport: Option<WpViewport>,
}
impl Plane {
    fn new(p: &Platform, full_window: bool) -> Self {
        let q = p.queue.handle();
        let surface = p.compositor.create_surface(&q, ());
        let empty = p.compositor.create_region(&q, ());
        surface.set_input_region(Some(&empty));
        empty.destroy();
        // The client may set its own viewport on a document surface.
        let viewport = if full_window {
            p.viewporter
                .as_ref()
                .map(|v| v.get_viewport(&surface, &q, ()))
        } else {
            None
        };
        let mut plane = Self {
            surface,
            role: None,
            viewport,
        };
        plane.show(p);
        plane
    }
    fn show(&mut self, p: &Platform) -> &WlSubsurface {
        self.role.get_or_insert_with(|| {
            let role = p
                .sub
                .get_subsurface(&self.surface, &p.parent, &p.queue.handle(), ());
            role.set_desync();
            role
        })
    }
    fn hide(&mut self) {
        // Destroying the role unmaps the child immediately. Its wl_surface
        // stays alive and may take the subsurface role again on reappearance.
        if let Some(role) = self.role.take() {
            role.destroy()
        }
    }
    fn handle(&self) -> Result<WindowHandle<'_>, String> {
        let surface =
            NonNull::new(self.surface.id().as_ptr().cast()).ok_or("Missing child surface")?;
        let raw = RawWindowHandle::Wayland(WaylandWindowHandle::new(surface));
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}
impl Drop for Plane {
    fn drop(&mut self) {
        self.hide();
        if let Some(viewport) = &self.viewport {
            viewport.destroy()
        }
        self.surface.destroy();
    }
}

pub(crate) struct Layer {
    content: Plane,
    foreground: Option<Foreground>,
}
impl Layer {
    pub(crate) fn target<'a>(&'a self, window: &'a Window) -> Result<LayerTarget<'a>, String> {
        Ok(LayerTarget {
            window,
            surface: self.content.handle()?,
        })
    }

    pub(crate) fn place(
        &mut self,
        p: &mut Platform,
        placement: Option<LayerPlacement>,
    ) -> Result<(), String> {
        if let Some(pos) = placement {
            self.content
                .show(p)
                .set_position(pos.viewport.x.round() as i32, pos.viewport.y.round() as i32);
        } else {
            self.foreground = None;
            self.content.hide();
        }
        Ok(())
    }

    pub(crate) fn foreground(
        &mut self,
        p: &mut Platform,
        renderer: &mut Renderer,
        scene: &Scene,
        size: Size,
        scale: f32,
    ) -> Result<bool, String> {
        if scene.items.is_empty() {
            return Ok(self.foreground.take().is_some());
        }
        renderer.ensure_device()?;
        let state = renderer.state.as_mut().unwrap();
        let stale = self
            .foreground
            .as_ref()
            .is_none_or(|f| !Arc::ptr_eq(&f.device, &state.lost));
        if stale {
            self.foreground = Some(Foreground::new(p, state)?);
        }
        let fg = self.foreground.as_mut().unwrap();
        if let Some(viewport) = &fg.plane.viewport {
            viewport.set_destination(
                (size.width.round() as i32).max(1),
                (size.height.round() as i32).max(1),
            );
        } else {
            fg.plane
                .surface
                .set_buffer_scale((scale.round() as i32).max(1));
        }
        if let Some(target) = &mut fg.target {
            match target.present(&mut state.painter, scene, size, scale, None)? {
                Present::Done => {}
                Present::Retry | Present::Later => p.window.request_redraw(),
                Present::Lost => {
                    self.foreground = None;
                    p.window.request_redraw();
                    return Ok(true);
                }
            }
        } else if fg.last.as_ref().is_none_or(|last| {
            last.size != size
                || last.scale != scale
                || last.font_revision != state.font_revision
                || last.items != scene.items
        }) {
            // A cursor blink elsewhere in the window must not transfer a
            // full-size static overlay through shared memory.
            fg.transfer(p, state, scene, size, scale)?;
            fg.last = Some(LastTransfer {
                size,
                scale,
                font_revision: state.font_revision,
                items: scene.items.clone(),
            });
        }
        Ok(stale)
    }
}

struct LastTransfer {
    size: Size,
    scale: f32,
    font_revision: u64,
    items: Vec<crate::Draw>,
}

struct Foreground {
    last: Option<LastTransfer>,
    // Drop the wgpu surface before destroying its wl_surface.
    target: Option<Presentation>,
    plane: Plane,
    device: Arc<std::sync::atomic::AtomicBool>,
}
impl Foreground {
    fn new(p: &Platform, state: &State) -> Result<Self, String> {
        let plane = Plane::new(p, true);
        let target = Self::transparent(p, &plane, state)?;
        Ok(Self {
            target,
            plane,
            device: state.lost.clone(),
            last: None,
        })
    }
    fn transparent(
        p: &Platform,
        plane: &Plane,
        state: &State,
    ) -> Result<Option<Presentation>, String> {
        // wgpu's GLES surface only advertises opaque composition. Use the
        // same GPU shader with an alpha-preserving transfer on such devices.
        if state.adapter.get_info().backend != wgpu::Backend::Vulkan {
            return Ok(None);
        }
        let raw = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(p.window.display_handle().map_err(error)?.as_raw()),
            raw_window_handle: plane.handle()?.as_raw(),
        };
        // Stack drops the presentation, plane and guest connection in that
        // order. The window keeps the original display alive throughout.
        let surface = unsafe { state.instance.create_surface_unsafe(raw) }.map_err(error)?;
        let caps = surface.get_capabilities(&state.adapter);
        let mut config = state.presentation.as_ref().unwrap().config.clone();
        if !caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
            || !caps.formats.contains(&config.format)
        {
            return Ok(None);
        }
        config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
        Ok(Some(Presentation {
            surface,
            config,
            configured: false,
        }))
    }

    fn transfer(
        &self,
        p: &Platform,
        state: &mut State,
        scene: &Scene,
        size: Size,
        scale: f32,
    ) -> Result<(), String> {
        let mut image = state.painter.readback(scene, size, scale, state.format)?;
        // wl_shm ARGB8888 is a native-endian premultiplied word.
        for pixel in image.bytes.as_chunks_mut::<4>().0 {
            if !image.bgra {
                pixel.swap(0, 2)
            }
            if cfg!(target_endian = "big") {
                pixel.reverse()
            }
        }
        let fd = rustix::fs::memfd_create(c"fuju-overlay", rustix::fs::MemfdFlags::CLOEXEC)
            .map_err(error)?;
        let mut file = File::from(fd);
        file.write_all(&image.bytes).map_err(error)?;
        let q = p.queue.handle();
        let pool = p
            .shm
            .create_pool(file.as_fd(), image.bytes.len() as i32, &q, ());
        let buffer = pool.create_buffer(
            0,
            image.width as i32,
            image.height as i32,
            image.width as i32 * 4,
            wl_shm::Format::Argb8888,
            &q,
            (),
        );
        pool.destroy();
        self.plane.surface.attach(Some(&buffer), 0, 0);
        self.plane.surface.damage(0, 0, i32::MAX, i32::MAX);
        self.plane.surface.commit();
        // The fd is unique to this commit and will never be written again.
        buffer.destroy();
        Ok(())
    }
}
