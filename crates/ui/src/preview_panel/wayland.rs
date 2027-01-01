use crate::{scene::Widget, session::ClientUi};
use fuju::{
    Addr, Button, Cursor, Cx, Element, Event, Invalidate, KeyInput, Modifiers, Point, Read, Rect,
    Role, Rx, ScrollSource, Size, bind,
    native::{
        WHEEL_LINE_SIZE,
        composition::{LayerClient, LayerPlacement},
        winit::event_loop::OwnedDisplayHandle,
    },
};
use gtk::prelude::*;
use raw_window_handle::{HasDisplayHandle as _, RawDisplayHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};
use wayland_nest::{Caret, Crop, Nest, Placement, Pointer, ViewId, modifier};
use webkit2gtk::{HitTestResultExt as _, WebViewExt as _};
use wry::{WebViewBuilderExtUnix as _, WebViewExtUnix as _};

pub(super) fn display(cx: &mut ClientUi) -> async_channel::Receiver<Option<OwnedDisplayHandle>> {
    let (send, receive) = async_channel::bounded(1);
    cx.native(move |host| {
        let wayland = fuju::native::composition::supported(host.window);
        let _ = send.try_send(wayland.then(|| host.events.owned_display_handle()));
    });
    receive
}

struct Host {
    nest: Nest,
    _display: OwnedDisplayHandle,
    views: RefCell<HashMap<ViewId, Weak<View>>>,
    next_view: Cell<u64>,
    cursors: Vec<(gdk::Cursor, Cursor)>,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.nest.leave_host();
    }
}

impl Host {
    fn get(display: OwnedDisplayHandle, cx: &mut ClientUi) -> Result<Rc<Self>, String> {
        if let Some(host) = cx.try_global::<Rc<Self>>() {
            return Ok(host.clone());
        }
        let RawDisplayHandle::Wayland(handle) = display
            .display_handle()
            .map_err(|e| e.to_string())?
            .as_raw()
        else {
            return Err("the window is not on Wayland".into());
        };
        // SAFETY: Host holds the owned display until leave_host has detached the compositor.
        let nest = unsafe { Nest::start(handle.display) }
            .map_err(|error| format!("nested compositor: {error}"))?;
        if let Err(error) = nest.start_gtk() {
            nest.leave_host();
            return Err(error);
        }
        cx.spawn(async |_| {
            wayland_nest::run_gtk().await;
        })
        .detach();
        let host = Rc::new(Self {
            nest,
            _display: display,
            views: RefCell::default(),
            next_view: Cell::new(0),
            cursors: css_cursors(),
        });
        let events = host.nest.events();
        let weak = Rc::downgrade(&host);
        cx.spawn(async move |cx| {
            use wayland_nest::Event;
            while let Ok(event) = events.recv().await {
                let Some(host) = weak.upgrade() else {
                    break;
                };
                match event {
                    Event::Copied(text) => cx.update(|cx| cx.copy_text(text)),
                    Event::Paste(paste) => cx.update(|cx| {
                        cx.read_clipboard_text(move |text, _, _| paste.answer(text));
                    }),
                    Event::TextInput { view, caret } => {
                        if let Some(view) = host.views.borrow().get(&view).and_then(Weak::upgrade) {
                            view.caret.set(caret);
                            view.changed();
                        }
                    }
                }
            }
        })
        .detach();
        cx.set_global(host.clone());
        Ok(host)
    }
}

const CSS_CURSORS: &[(&str, Cursor)] = &[
    ("default", Cursor::Default),
    ("pointer", Cursor::Pointer),
    ("text", Cursor::Text),
    ("vertical-text", Cursor::VerticalText),
    ("crosshair", Cursor::Crosshair),
    ("grab", Cursor::Grab),
    ("grabbing", Cursor::Grabbing),
    ("not-allowed", Cursor::NotAllowed),
    ("no-drop", Cursor::NotAllowed),
    ("alias", Cursor::Alias),
    ("copy", Cursor::Copy),
    ("context-menu", Cursor::ContextMenu),
    ("col-resize", Cursor::ResizeColumn),
    ("row-resize", Cursor::ResizeRow),
    ("ew-resize", Cursor::ResizeHorizontal),
    ("e-resize", Cursor::ResizeHorizontal),
    ("w-resize", Cursor::ResizeHorizontal),
    ("ns-resize", Cursor::ResizeVertical),
    ("n-resize", Cursor::ResizeVertical),
    ("s-resize", Cursor::ResizeVertical),
    ("nwse-resize", Cursor::ResizeNwSe),
    ("nw-resize", Cursor::ResizeNwSe),
    ("se-resize", Cursor::ResizeNwSe),
    ("nesw-resize", Cursor::ResizeNeSw),
    ("ne-resize", Cursor::ResizeNeSw),
    ("sw-resize", Cursor::ResizeNeSw),
];

fn css_cursors() -> Vec<(gdk::Cursor, Cursor)> {
    let Some(display) = gdk::Display::default() else {
        return Vec::new();
    };
    CSS_CURSORS
        .iter()
        .filter_map(|&(name, style)| Some((gdk::Cursor::from_name(&display, name)?, style)))
        .collect()
}

pub(super) fn open(
    builder: wry::WebViewBuilder<'_>,
    display: OwnedDisplayHandle,
    cx: &mut ClientUi,
) -> Result<(wry::WebView, Rc<View>), String> {
    let host = Host::get(display, cx)?;
    let id = ViewId(host.next_view.get());
    host.next_view.set(id.0 + 1);
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(&id.title());
    window.set_decorated(false);
    window.set_default_size(1024, 768);
    let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
    window.add(&container);
    let raw = builder.build_gtk(&container).map_err(|e| e.to_string())?;
    let view = Rc::new(View {
        id,
        host: host.clone(),
        window,
        shown: Cell::new(false),
        appearance: Cell::default(),
        bounds: Cell::default(),
        cursor: Cell::default(),
        css_cursor: Cell::default(),
        caret: Cell::default(),
        notify: RefCell::default(),
        focused: Cell::default(),
        modifiers: Cell::default(),
        held: RefCell::default(),
        pressed: Cell::default(),
    });
    host.views.borrow_mut().insert(id, Rc::downgrade(&view));
    let webkit = raw.webview();
    wayland_nest::redraw_webkit_on_scale_change(&webkit);
    let pointed = Rc::downgrade(&view);
    webkit.connect_mouse_target_changed(move |_, hit, _| {
        let Some(view) = pointed.upgrade() else {
            return;
        };
        let cursor = if hit.context_is_link() {
            Cursor::Pointer
        } else if hit.context_is_editable() {
            Cursor::Text
        } else {
            Cursor::Default
        };
        if view.cursor.replace(cursor) != cursor {
            view.changed();
        }
    });
    let realized = Rc::downgrade(&view);
    webkit.connect_realize(move |webkit| {
        let Some(window) = webkit.window() else {
            return;
        };
        let realized = realized.clone();
        window.connect_notify_local(Some("cursor"), move |window, _| {
            let Some(view) = realized.upgrade() else {
                return;
            };
            let style = window.cursor().and_then(|cursor| {
                view.host
                    .cursors
                    .iter()
                    .find(|(known, _)| *known == cursor)
                    .map(|&(_, style)| style)
            });
            if view.css_cursor.replace(style) != style {
                view.changed();
            }
        });
    });
    view.window.show_all();
    Ok((raw, view))
}

#[derive(Clone, Copy, PartialEq)]
struct Presentation {
    cursor: Cursor,
    caret: Option<Rect>,
    shown: bool,
    opacity: f32,
    interactive: bool,
}

pub(super) struct View {
    id: ViewId,
    host: Rc<Host>,
    window: gtk::Window,
    shown: Cell<bool>,
    appearance: Cell<(f32, bool)>,
    bounds: Cell<Rect>,
    cursor: Cell<Cursor>,
    css_cursor: Cell<Option<Cursor>>,
    caret: Cell<Option<Caret>>,
    notify: RefCell<Option<Addr<Presentation>>>,
    focused: Cell<bool>,
    modifiers: Cell<Modifiers>,
    held: RefCell<HashMap<String, u32>>,
    pressed: Cell<Option<u32>>,
}

impl Drop for View {
    fn drop(&mut self) {
        self.focus(false);
        self.host.views.borrow_mut().remove(&self.id);
        self.window.close();
    }
}

struct Layer(Rc<View>);

impl Drop for Layer {
    fn drop(&mut self) {
        let view = &self.0;
        view.focus(false);
        view.host.nest.detach(view.id);
    }
}

impl LayerClient for Layer {
    fn place(&mut self, placement: Option<LayerPlacement>) -> Result<(), String> {
        let view = &self.0;
        let placement = placement.map(|pos| {
            let scale = pos.scale.ceil().max(1.) as i32;
            let logical = LayerPlacement { scale: 1., ..pos };
            let full = logical.pixels();
            let crop = logical.crop();
            view.bounds.set(pos.bounds);
            Placement {
                width: full.width,
                height: full.height,
                crop: Crop {
                    x: crop.x,
                    y: crop.y,
                    width: crop.width as i32,
                    height: crop.height as i32,
                },
                scale,
                opacity: pos.opacity,
            }
        });
        if placement.is_none() {
            view.focus(false);
        }
        view.host.nest.place(view.id, placement);
        Ok(())
    }
}

struct Input {
    view: Rc<View>,
    state: Read<Presentation>,
    caret: Option<Rect>,
}

impl Element for Input {
    fn update(&mut self, rx: &Rx, inv: &mut Invalidate) {
        self.caret = self.state.get(rx).caret;
        inv.paint();
    }

    fn caret(&self) -> Option<Rect> {
        self.caret
    }

    fn event(&mut self, cx: &mut Cx, event: &Event, _: &mut Invalidate) -> bool {
        self.view.event(cx, event)
    }
}

impl View {
    pub(super) fn bounds(&self) -> Rect {
        self.bounds.get()
    }

    pub(super) fn visible(&self) -> bool {
        self.shown.get()
    }

    pub(super) fn stage(&self, size: Size) {
        self.window
            .resize(size.width.round() as i32, size.height.round() as i32);
    }

    pub(super) fn set_visible(&self, shown: bool) {
        if self.shown.replace(shown) != shown {
            if !shown {
                self.focus(false);
            }
            self.changed();
        }
    }

    pub(super) fn present(&self, opacity: f32, interactive: bool) {
        let next = (opacity, interactive);
        if self.appearance.replace(next) != next {
            if !interactive {
                self.focus(false);
            }
            self.changed();
        }
    }

    fn presentation(&self) -> Presentation {
        let (opacity, interactive) = self.appearance.get();
        Presentation {
            cursor: self.css_cursor.get().unwrap_or(self.cursor.get()),
            caret: self
                .caret
                .get()
                .map(|r| Rect::new(r.x as f32, r.y as f32, r.width as f32, r.height as f32)),
            shown: self.visible(),
            opacity,
            interactive,
        }
    }

    fn changed(&self) {
        if let Some(sink) = self.notify.borrow().as_ref() {
            let _ = sink.send(self.presentation());
        }
    }

    pub(super) fn widget(self: &Rc<Self>) -> Widget {
        let view = self.clone();
        Widget::retained(None, move |branch, key, _, _| {
            branch.bind(key, (), move |ui, _| {
                let state = ui.state(view.presentation());
                *view.notify.borrow_mut() = Some(ui.inbox(move |cx, next| {
                    state.set(cx, next);
                }));
                ui.element(Input {
                    view: view.clone(),
                    state: state.read(),
                    caret: None,
                })
                .fill()
                .role(Role::Document)
                .focusable()
                .cursor(bind(move |rx| state.get(rx).cursor))
                .visible(bind(move |rx| state.get(rx).shown))
                .opacity(bind(move |rx| state.get(rx).opacity))
                .enabled(bind(move |rx| state.get(rx).interactive))
                .native_layer(move |target| {
                    let RawWindowHandle::Wayland(handle) = target.surface.as_raw() else {
                        return Err("expected a Wayland surface".into());
                    };
                    // SAFETY: Fuju retains the surface until Layer drops and synchronously detaches.
                    unsafe { view.host.nest.attach(view.id, handle.surface) };
                    Ok(Layer(view.clone()))
                });
            });
        })
    }

    fn focus(&self, focused: bool) {
        if self.focused.replace(focused) == focused {
            return;
        }
        if !focused {
            for (_, code) in self.held.borrow_mut().drain() {
                self.host.nest.key(code, false);
            }
            self.sync_modifiers(Modifiers::default());
        }
        self.host.nest.focus(focused.then_some(self.id));
    }

    fn sync_modifiers(&self, modifiers: Modifiers) {
        let old = self.modifiers.replace(modifiers);
        for (was, is, code) in [
            (old.shift, modifiers.shift, modifier::SHIFT),
            (old.ctrl, modifiers.ctrl, modifier::CONTROL),
            (old.alt, modifiers.alt, modifier::ALT),
            (old.meta, modifiers.meta, modifier::SUPER),
        ] {
            if was != is {
                self.host.nest.key(code, is);
            }
        }
    }

    fn key(&self, key: &KeyInput) -> bool {
        let nest = &self.host.nest;
        let mut modifiers = key.modifiers;
        let identity = if key.code.is_empty() {
            &key.key
        } else {
            &key.code
        };
        if !key.down {
            let released = self.held.borrow_mut().remove(identity);
            if let Some(code) = released {
                nest.key(code, false);
            }
            self.sync_modifiers(modifiers);
            return released.is_some();
        }
        let shortcut = modifiers.ctrl || modifiers.alt || modifiers.meta;
        let text = key
            .text
            .as_deref()
            .filter(|s| !shortcut && !s.is_empty() && !s.chars().any(char::is_control));
        let label = key.key.strip_prefix("Arrow").unwrap_or(&key.key);
        let label = if label.chars().count() == 1 {
            label.to_owned()
        } else {
            label.to_ascii_lowercase()
        };
        if let Some((code, shift)) = wayland_nest::evdev_key(text.unwrap_or(&label)) {
            modifiers.shift |= shift;
            self.sync_modifiers(modifiers);
            if let Some(down) = self.held.borrow_mut().insert(identity.clone(), code) {
                nest.key(down, false);
            }
            nest.key(code, true);
        } else if let Some(text) = text {
            self.sync_modifiers(modifiers);
            for c in text.chars() {
                nest.type_char(c);
            }
        } else {
            return false;
        }
        true
    }

    fn point(&self, position: Point) {
        self.host.nest.pointer(
            self.id,
            Pointer::Move {
                x: f64::from(position.x),
                y: f64::from(position.y),
            },
        );
    }

    fn event(&self, cx: &mut Cx, event: &Event) -> bool {
        let nest = &self.host.nest;
        match event {
            Event::Focus(value) => {
                self.focus(*value);
                return false;
            }
            Event::PointerDown {
                position,
                button,
                modifiers,
            }
            | Event::PointerUp {
                position,
                button,
                modifiers,
            } => {
                let button = match button {
                    Button::Primary => 0x110,
                    Button::Secondary => 0x111,
                    Button::Middle => 0x112,
                    Button::Other(4) => 0x113,
                    Button::Other(5) => 0x114,
                    _ => return false,
                };
                let pressed = matches!(event, Event::PointerDown { .. });
                if pressed {
                    cx.capture_pointer();
                }
                self.pressed.set(pressed.then_some(button));
                self.sync_modifiers(*modifiers);
                self.point(*position);
                nest.pointer(self.id, Pointer::Button { button, pressed });
            }
            Event::PointerMove(position) => self.point(*position),
            Event::Hover(false) | Event::PointerCancel => {
                if matches!(event, Event::PointerCancel)
                    && let Some(button) = self.pressed.take()
                {
                    nest.pointer(
                        self.id,
                        Pointer::Button {
                            button,
                            pressed: false,
                        },
                    );
                }
                nest.pointer(self.id, Pointer::Leave);
            }
            Event::Scroll { position, delta } => {
                self.point(*position);
                let wheel = cx
                    .event_info()
                    .is_some_and(|info| info.scroll_source == ScrollSource::Wheel);
                let units = if wheel { 1. / WHEEL_LINE_SIZE } else { 1. };
                nest.pointer(
                    self.id,
                    Pointer::Scroll {
                        x: f64::from(delta.x * units),
                        y: f64::from(delta.y * units),
                        wheel,
                    },
                );
            }
            Event::Key { .. } => return cx.key_input().is_some_and(|input| self.key(input)),
            Event::ModifiersChanged(modifiers) if self.focused.get() => {
                self.sync_modifiers(*modifiers)
            }
            Event::Preedit { text, selection } => {
                nest.compose_text(text.clone(), selection.clone())
            }
            Event::Paste(text) | Event::Text(text) => nest.commit_text(text.clone()),
            _ => return false,
        }
        true
    }
}
