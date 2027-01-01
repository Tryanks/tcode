use std::collections::HashMap;
use std::ffi::c_void;
use std::io;
use std::os::fd::AsFd as _;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use calloop::{LoopHandle, RegistrationToken};
use calloop_wayland_source::WaylandSource;
use memmap2::MmapMut;
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::{self, WlBuffer};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};

use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};

use crate::compose::Canvas;
use crate::server::State;
use crate::{Crop, Placement, ViewId};

pub(crate) struct HostPtr(pub NonNull<c_void>);

// SAFETY: libwayland's display and proxies may be used from any thread; the
// pointer is only handed to libwayland.
unsafe impl Send for HostPtr {}

pub(crate) struct Host {
    connection: Connection,
    qh: QueueHandle<State>,
    source: RegistrationToken,
    shm: WlShm,
    viewporter: Option<WpViewporter>,
    pub targets: HashMap<ViewId, Target>,
}

impl Host {
    /// # Safety
    ///
    /// `display` is a live `wl_display` until [`Host::leave`] returns.
    pub(crate) unsafe fn join(
        display: HostPtr,
        handle: &LoopHandle<'_, State>,
    ) -> io::Result<Self> {
        // SAFETY: guaranteed by the caller.
        let backend = unsafe {
            Backend::from_foreign_display(
                display.0.as_ptr().cast::<wayland_sys::client::wl_display>(),
            )
        };
        let connection = Connection::from_backend(backend);
        let (globals, queue) =
            registry_queue_init::<State>(&connection).map_err(io::Error::other)?;
        let qh = queue.handle();
        let shm = globals
            .bind::<WlShm, _, _>(&qh, 1..=1, ())
            .map_err(io::Error::other)?;
        let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).ok();
        let source = WaylandSource::new(connection.clone(), queue)
            .insert(handle.clone())
            .map_err(|error| io::Error::other(error.error))?;
        Ok(Self {
            connection,
            qh,
            source,
            shm,
            viewporter,
            targets: HashMap::new(),
        })
    }

    pub(crate) fn leave(self, handle: &LoopHandle<'_, State>) {
        handle.remove(self.source);
    }

    /// # Safety
    ///
    /// `surface` is a live `wl_surface` of the host's display until the
    /// target is removed.
    pub(crate) unsafe fn attach(&mut self, view: ViewId, surface: HostPtr) -> io::Result<()> {
        // SAFETY: guaranteed by the caller.
        let id = unsafe {
            ObjectId::from_ptr(
                WlSurface::interface(),
                surface.0.as_ptr().cast::<wayland_sys::client::wl_proxy>(),
            )
        }
        .map_err(io::Error::other)?;
        let surface = WlSurface::from_id(&self.connection, id).map_err(io::Error::other)?;
        self.targets.insert(
            view,
            Target {
                viewport: self
                    .viewporter
                    .as_ref()
                    .map(|v| v.get_viewport(&surface, &self.qh, ())),
                surface,
                buffers: Vec::new(),
                placement: None,
                frame: None,
                stale: false,
            },
        );
        Ok(())
    }

    pub(crate) fn flush(&self) {
        if let Err(error) = self.connection.flush() {
            log::error!("wayland nest: the session's connection failed: {error}");
        }
    }
}

pub(crate) struct Target {
    viewport: Option<WpViewport>,
    surface: WlSurface,
    buffers: Vec<ShmBuffer>,
    pub placement: Option<Placement>,
    frame: Option<WlCallback>,
    pub stale: bool,
}

impl Drop for Target {
    fn drop(&mut self) {
        if let Some(viewport) = self.viewport.take() {
            viewport.destroy();
        }
    }
}

impl Target {
    pub(crate) fn awaits_session(&self) -> bool {
        self.frame.is_some()
    }

    pub(crate) fn place(&mut self, placement: Option<Placement>) {
        if self.placement == placement {
            return;
        }
        self.stale = placement.is_some();
        if placement.is_none() {
            self.frame = None;
        }
        self.placement = placement;
    }

    pub(crate) fn present(
        &mut self,
        host: &Host,
        view: ViewId,
        placement: Placement,
        draw: impl FnOnce(&mut Canvas<'_>),
    ) -> io::Result<()> {
        let scale = placement.scale.max(1);
        let bounds = placement.crop;
        let crop = Crop {
            x: bounds.x * scale,
            y: bounds.y * scale,
            width: bounds.width * scale,
            height: bounds.height * scale,
        };
        let index = self.free_buffer(host, crop.width, crop.height)?;
        let buffer = &mut self.buffers[index];
        buffer.map.fill(0);
        draw(&mut Canvas {
            pixels: &mut buffer.map,
            crop,
        });
        if placement.opacity < 1. {
            let alpha = (placement.opacity.max(0.) * 255.).round() as u16;
            for channel in &mut buffer.map[..] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
        if let Some(viewport) = &self.viewport {
            viewport.set_destination(bounds.width, bounds.height);
        } else if self.surface.version() >= 3 {
            self.surface.set_buffer_scale(scale);
        }
        self.surface.attach(Some(&buffer.buffer), 0, 0);
        self.surface.damage_buffer(0, 0, crop.width, crop.height);
        if self.frame.is_none() {
            self.frame = Some(self.surface.frame(&host.qh, view));
        }
        self.surface.commit();
        buffer.busy.store(true, Ordering::Relaxed);
        self.stale = false;
        Ok(())
    }

    fn free_buffer(&mut self, host: &Host, width: i32, height: i32) -> io::Result<usize> {
        self.buffers
            .retain(|b| b.busy.load(Ordering::Relaxed) || (b.width == width && b.height == height));
        if let Some(index) = self
            .buffers
            .iter()
            .position(|b| !b.busy.load(Ordering::Relaxed))
        {
            return Ok(index);
        }
        self.buffers.push(ShmBuffer::new(host, width, height)?);
        Ok(self.buffers.len() - 1)
    }
}

struct ShmBuffer {
    buffer: WlBuffer,
    map: MmapMut,
    width: i32,
    height: i32,
    busy: Arc<AtomicBool>,
}

impl ShmBuffer {
    fn new(host: &Host, width: i32, height: i32) -> io::Result<Self> {
        let stride = width * 4;
        let len = stride as usize * height as usize;
        let fd = rustix::fs::memfd_create("tcode-nest", rustix::fs::MemfdFlags::CLOEXEC)?;
        rustix::fs::ftruncate(&fd, len as u64)?;
        let file = std::fs::File::from(fd);
        // SAFETY: the memfd is private to this buffer and the session's
        // compositor, which only reads it.
        let map = unsafe { MmapMut::map_mut(&file) }?;
        let pool = host.shm.create_pool(file.as_fd(), len as i32, &host.qh, ());
        let busy = Arc::new(AtomicBool::new(false));
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            stride,
            wl_shm::Format::Argb8888,
            &host.qh,
            busy.clone(),
        );
        pool.destroy();
        Ok(Self {
            buffer,
            map,
            width,
            height,
            busy,
        })
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlBuffer, Arc<AtomicBool>> for State {
    fn event(
        _: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        busy: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            busy.store(false, Ordering::Relaxed);
        }
    }
}

impl Dispatch<WlCallback, ViewId> for State {
    fn event(
        state: &mut Self,
        callback: &WlCallback,
        event: wl_callback::Event,
        view: &ViewId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let wl_callback::Event::Done { .. } = event else {
            return;
        };
        let Some(target) = state
            .host
            .as_mut()
            .and_then(|host| host.targets.get_mut(view))
        else {
            return;
        };
        if target.frame.as_ref() == Some(callback) {
            target.frame = None;
            state.session_wants_frame(*view);
        }
    }
}

delegate_noop!(State: ignore WpViewporter);
delegate_noop!(State: ignore WpViewport);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WlSurface);
