//! A GTK child for X11. Wayland connections cannot exchange child
//! windows. There we put WebKit's frames into the ordinary paint stream.
use super::*;
use crate::{Canvas, Element, Event, Font, Image, Invalidate, Rx, Size};
use gtk::prelude::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::{Cell, RefCell};
use webkit2gtk::WebViewExt;
use wry::{WebView, WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix};
mod ime;
mod input;

#[derive(Clone)]
pub(super) struct Link {
    pub size: Rc<Cell<Size>>,
    allocation: Rc<Cell<Size>>,
    enabled: Rc<Cell<bool>>,
    caret: Addr<Option<Rect>>,
    input: Rc<RefCell<Vec<input::Input>>>,
    output: Addr<(u64, Option<Image>)>,
    generation: Rc<Cell<u64>>,
}

impl Link {
    pub fn mount<'a>(ui: &'a mut Ui) -> (View<'a>, Self) {
        let value = ui.state(None);
        let generation = Rc::new(Cell::new(0u64));
        let current = generation.clone();
        let output = ui.inbox(move |cx, (epoch, image)| {
            if current.get() == epoch {
                value.update(cx, |v| *v = image);
            }
        });
        let cursor = ui.state(None);
        let caret = ui.inbox(move |cx, r| {
            cursor.set(cx, r);
        });
        let link = Self {
            caret,
            output,
            generation,
            enabled: Default::default(),
            input: Default::default(),
            size: Default::default(),
            allocation: Default::default(),
        };
        let element = Content {
            link: link.clone(),
            source: value.read(),
            image: None,
            cursor: cursor.read(),
            caret: None,
        };
        (ui.element(element).role(Role::Document).focusable(), link)
    }

    fn reset(&self) {
        let next = self.generation.get().wrapping_add(1);
        self.generation.set(next);
        let _ = self.output.send((next, None));
        self.input.borrow_mut().clear();
        let _ = self.caret.send(None);
    }
}

struct Content {
    link: Link,
    source: crate::Read<Option<Image>>,
    image: Option<Image>,
    caret: Option<Rect>,
    cursor: crate::Read<Option<Rect>>,
}
impl Element for Content {
    fn update(&mut self, rx: &Rx, inv: &mut Invalidate) {
        self.image = self.source.cloned(rx);
        self.caret = self.cursor.get(rx);
        inv.paint();
    }
    fn caret(&self) -> Option<Rect> {
        if !self.link.enabled.get() {
            return None;
        }
        let r = self.caret?;
        let allocated = self.link.allocation.get();
        let size = self.link.size.get();
        let x = size.width / allocated.width.max(1.);
        let y = size.height / allocated.height.max(1.);
        Some(Rect::new(r.x * x, r.y * y, r.width * x, r.height * y))
    }
    fn arrange(&mut self, size: Size, _: &Font, _: &dyn crate::TextSystem) {
        self.link.size.set(size);
    }
    fn paint(&self, c: &mut Canvas) {
        if let Some(image) = &self.image {
            c.image(image.clone(), c.size.into(), 0.);
        }
    }
    fn event(&mut self, cx: &mut Cx, event: &Event, inv: &mut Invalidate) -> bool {
        if !self.link.enabled.get() {
            return false;
        }
        if let Some(input) = input::Input::new(event, cx) {
            self.link.input.borrow_mut().push(input);
            inv.paint();
            return true;
        }
        false
    }
}

pub(super) fn composited(window: &Window, req: &Request) -> bool {
    req.options.composited
        || matches!(
            window.window_handle().map(|h| h.as_raw()),
            Ok(RawWindowHandle::Wayland(_))
        )
}

pub(super) fn prepare(window: &Window) -> Result<(), String> {
    let wayland = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
        RawWindowHandle::Wayland(_) => true,
        RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => false,
        _ => return Err("Unsupported Linux display".into()),
    };
    if !gtk::is_initialized() {
        gtk::gdk::set_allowed_backends(if wayland { "wayland" } else { "x11" });
        gtk::init().map_err(|e| e.to_string())?;
    }
    if !gtk::is_initialized_main_thread() {
        return Err("GTK must run on the window thread".into());
    }
    let display = gtk::gdk::Display::default().ok_or("Missing GTK display")?;
    if display.backend().is_wayland() != wayland {
        return Err("The GTK and window displays use different backends".into());
    }
    Ok(())
}

pub(super) enum Host {
    Child {
        parent: gdkx11::X11Window,
        top: gtk::Window,
    },
    Painted(Offscreen),
}

impl Host {
    pub fn create(
        window: &Window,
        req: &Request,
        builder: WebViewBuilder<'_>,
        bounds: Bounds,
    ) -> Result<(WebView, Self), String> {
        let host = if composited(window, req) {
            Self::Painted(Offscreen::new(req))
        } else {
            let raw = window.window_handle().map_err(|e| e.to_string())?.as_raw();
            let xid = match raw {
                RawWindowHandle::Xlib(h) => h.window,
                RawWindowHandle::Xcb(h) => h.window.get().into(),
                _ => return Err("An X11 window is required".into()),
            };
            let display = gtk::gdk::Display::default()
                .and_then(|x| x.downcast::<gdkx11::X11Display>().ok())
                .ok_or("Missing X11 display")?;
            let parent = gdkx11::X11Window::foreign_new_for_display(&display, xid);
            let top = gtk::Window::new(gtk::WindowType::Popup);
            top.set_decorated(false);
            Self::Child { parent, top }
        };
        let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let top = host.window();
        top.add(&container);
        let engine = builder.build_gtk(&container).map_err(|e| e.to_string())?;
        let page = engine.webview();
        if let Self::Painted(layer) = &host {
            layer.bind(&page);
        }
        host.place(&engine, bounds);
        if let Self::Child { parent, top } = &host {
            // Use a real GTK-owned surface with its own frame clock. Giving
            // GTK a foreign XID as its own window loses that clock.
            top.realize();
            let child = top.window().ok_or("GTK failed to realize the browser")?;
            child.reparent(parent.upcast_ref(), 0, 0);
        }
        Ok((engine, host))
    }
    fn window(&self) -> &gtk::Window {
        match self {
            Self::Child { top, .. } => top,
            Self::Painted(layer) => layer.host.upcast_ref(),
        }
    }
    fn place(&self, engine: &WebView, b: Bounds) -> bool {
        let view = engine.webview();
        let scale = view.scale_factor().max(1) as u32;
        let w = b.right.abs_diff(b.left).div_ceil(scale).max(1) as i32;
        let h = b.bottom.abs_diff(b.top).div_ceil(scale).max(1) as i32;
        if let Self::Painted(layer) = self {
            layer.link.allocation.set(Size::new(w as f32, h as f32));
        }
        let top = self.window();
        top.set_default_size(w, h);
        view.set_size_request(w, h);
        top.resize(w, h);
        if let Self::Child { top, .. } = self
            && let Some(child) = top.window()
        {
            let scale = scale as i32;
            let x = b.left.div_euclid(scale);
            let y = b.top.div_euclid(scale);
            child.move_resize(x, y, w, h);
            if !clip_child(&child, b, x.saturating_mul(scale), y.saturating_mul(scale)) {
                return false;
            }
        }
        top.size_allocate(&gtk::Allocation::new(0, 0, w, h));
        true
    }
    pub fn show(&self, engine: &WebView, bounds: Option<Bounds>) {
        if let Self::Painted(layer) = self {
            if layer.link.enabled.replace(bounds.is_some()) && bounds.is_none() {
                layer.link.input.borrow_mut().clear();
                layer.buttons.set(0);
                layer.ime.preedit("", None);
            }
            layer.dirty.set(true);
        }
        if let Some(b) = bounds
            && self.place(engine, b)
        {
            self.window().show_all();
        } else {
            self.window().hide();
        }
    }
    pub fn detach(&self, engine: &WebView) {
        self.show(engine, None);
        let page = engine.webview();
        if let Some(container) = page
            .parent()
            .and_then(|p| p.downcast::<gtk::Container>().ok())
        {
            container.remove(&page);
        }
    }
    pub fn navigate(&self) {
        if let Self::Painted(layer) = self {
            layer.link.reset();
            layer.dirty.set(true);
        }
    }
    pub fn pump(&self, engine: &WebView) {
        if let Self::Painted(layer) = self {
            layer.pump(&engine.webview());
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        if let Self::Painted(layer) = self {
            layer.link.enabled.set(false);
            layer.link.reset();
        }
        // The Wry child has been dropped or detached from this window.
        unsafe {
            self.window().destroy();
        }
    }
}

pub(super) struct Offscreen {
    host: gtk::OffscreenWindow,
    dirty: Rc<Cell<bool>>,
    drawing: Rc<Cell<bool>>,
    awaiting_click: Rc<Cell<usize>>,
    link: Link,
    events: Listeners,
    buttons: Cell<u32>,
    ime: ime::Context,
}
impl Offscreen {
    fn new(req: &Request) -> Self {
        Self {
            host: gtk::OffscreenWindow::new(),
            dirty: Rc::new(Cell::new(true)),
            drawing: Default::default(),
            awaiting_click: Default::default(),
            link: req.link.clone(),
            events: req.listeners.clone(),
            buttons: Cell::new(0),
            ime: ime::Context::new(req.link.caret.clone()),
        }
    }
    fn bind(&self, page: &webkit2gtk::WebView) {
        page.set_input_method_context(Some(&self.ime));
        let dirty = self.dirty.clone();
        page.connect_draw(move |_, _| {
            dirty.set(true);
            gtk::glib::Propagation::Proceed
        });
        let dirty = self.dirty.clone();
        page.connect_load_changed(move |_, _| dirty.set(true));
    }
    fn pump(&self, page: &webkit2gtk::WebView) {
        if !self.link.enabled.get() {
            return;
        }
        let input = std::mem::take(&mut *self.link.input.borrow_mut());
        let mut input = input.into_iter();
        while let Some(event) = input.next() {
            if self.awaiting_click.get() != 0 && event.is_keyboard() {
                let mut remaining = self.link.input.borrow_mut();
                remaining.push(event);
                remaining.extend(input);
                break;
            }
            let down = event.is_down();
            event.send(page, self.link.size.get(), &self.buttons, &self.ime);
            if down {
                // WebKit queues pointer and keyboard input independently.
                // Wait for a web process round trip after a press, or a key
                // in the same batch can land in the previously focused field.
                let done = self.awaiting_click.clone();
                done.set(done.get() + 1);
                page.run_javascript("0", None::<&gtk::gio::Cancellable>, move |_| {
                    done.set(done.get().saturating_sub(1))
                });
            }
        }
        if self.drawing.get() || !self.dirty.replace(false) {
            return;
        }
        self.drawing.set(true);
        let drawing = self.drawing.clone();
        let output = self.link.output.clone();
        let events = self.events.clone();
        let epoch = self.link.generation.get();
        // One snapshot in flight. An intervening GTK draw sets dirty for
        // the next pump, without keeping a continuous UI animation alive.
        page.snapshot(
            webkit2gtk::SnapshotRegion::Visible,
            webkit2gtk::SnapshotOptions::empty(),
            None::<&gtk::gio::Cancellable>,
            move |result| {
                drawing.set(false);
                match result.map_err(|e| e.to_string()).and_then(pixels) {
                    Ok(frame) => {
                        let _ = output.send((epoch, Some(frame)));
                    }
                    Err(error) => events.emit(WebEvent::Error(error)),
                }
            },
        );
    }
}

fn pixels(surface: cairo::Surface) -> Result<Image, String> {
    let data =
        cairo::ImageSurface::try_from(surface).map_err(|_| "WebKit did not return an image")?;
    let w = data.width() as u32;
    let h = data.height() as u32;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 67_108_864 {
        return Err("Invalid WebKit frame dimensions".into());
    }
    let opaque = match data.format() {
        cairo::Format::ARgb32 => false,
        cairo::Format::Rgb24 => true,
        _ => return Err("Unknown WebKit frame format".into()),
    };
    let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
    data.with_data(|bytes| {
        for line in bytes.chunks_exact(data.stride() as usize) {
            for p in line[..w as usize * 4].as_chunks::<4>().0 {
                let value = u32::from_ne_bytes(*p);
                let a = if opaque { 255 } else { value >> 24 };
                if a == 255 {
                    let [_, r, g, b] = value.to_be_bytes();
                    pixels.extend_from_slice(&[r, g, b, 255]);
                    continue;
                }
                let channel = |n: u32| {
                    (((value >> n) & 255) * 255 + a / 2)
                        .checked_div(a)
                        .unwrap_or(0)
                        .min(255) as u8
                };
                pixels.extend_from_slice(&[channel(16), channel(8), channel(0), a as u8]);
            }
        }
    })
    .map_err(|e| e.to_string())?;
    Image::rgba(w, h, pixels)
}

// GDK defers a bounding shape until its next frame. A move takes effect
// sooner, leaving the previous viewport exposed at the new position.
// Enqueue both shapes with the move on GTK's own display connection.
fn clip_child(window: &gtk::gdk::Window, b: Bounds, x: i32, y: i32) -> bool {
    use gdkx11::x11::xlib::{Display, Window, XRectangle};
    #[link(name = "Xext")]
    unsafe extern "C" {
        fn XShapeCombineRectangles(
            display: *mut Display,
            child: Window,
            kind: i32,
            x: i32,
            y: i32,
            rects: *mut XRectangle,
            count: i32,
            operation: i32,
            order: i32,
        );
    }
    let [l, t, r, bottom] = b.viewport;
    let display = window.display();
    if !display.supports_shapes() {
        return [b.left, b.top, b.right, b.bottom] == b.viewport;
    }
    let input = display.supports_input_shapes();
    let Ok(display) = display.downcast::<gdkx11::X11Display>() else {
        return false;
    };
    let Some(child) = window.downcast_ref::<gdkx11::X11Window>() else {
        return false;
    };
    let (Ok(x), Ok(y), Ok(width), Ok(height)) = (
        i16::try_from(l.saturating_sub(x)),
        i16::try_from(t.saturating_sub(y)),
        u16::try_from(r.abs_diff(l)),
        u16::try_from(bottom.abs_diff(t)),
    ) else {
        return false;
    };
    let mut region = XRectangle {
        x,
        y,
        width,
        height,
    };
    // ShapeSet, one unsorted rectangle in physical pixels. The display
    // and realized GTK child stay alive on this thread throughout.
    unsafe {
        let native = gdkx11::ffi::gdk_x11_display_get_xdisplay(display.as_ptr());
        XShapeCombineRectangles(native, child.xid(), 0, 0, 0, &mut region, 1, 0, 0);
        if input {
            XShapeCombineRectangles(native, child.xid(), 2, 0, 0, &mut region, 1, 0, 0);
        }
    }
    true
}
