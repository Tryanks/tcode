use std::sync::Mutex;

use fuju::native::winit::window::Window;
use raw_window_handle::{
    HasDisplayHandle as _, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::{
    Connection, Dispatch, Proxy as _, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_surface::WlSurface},
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::{self, XdgActivationV1};

static TOKEN: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn provide(token: String) {
    if !token.is_empty() {
        *TOKEN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(token);
    }
}

pub(crate) fn activate(window: &Window) {
    let token = TOKEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(token) = token {
        let _ = use_token(window, token);
    }
}

fn use_token(window: &Window, token: String) -> Option<()> {
    let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
        return None;
    };
    let RawWindowHandle::Wayland(surface) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    // SAFETY: both pointers are the open window's own, and nothing made from
    // them outlives this call, during which the window is borrowed.
    let (connection, surface) = unsafe {
        let backend = Backend::from_foreign_display(display.display.as_ptr().cast());
        let surface = ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast());
        (Connection::from_backend(backend), surface.ok()?)
    };
    let surface = WlSurface::from_id(&connection, surface).ok()?;
    let (globals, queue) = registry_queue_init::<Activation>(&connection).ok()?;
    let activation: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
    activation.activate(token, &surface);
    activation.destroy();
    connection.flush().ok()
}

struct Activation;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Activation {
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

impl Dispatch<XdgActivationV1, ()> for Activation {
    fn event(
        _: &mut Self,
        _: &XdgActivationV1,
        _: xdg_activation_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
