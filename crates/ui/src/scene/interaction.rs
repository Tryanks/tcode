use super::{Block, Connect, Decorate, Skin, ViewKey, connect};
pub use crate::session::Focusable;
use crate::session::{ClientUi, Focus, Page, Surface};
use fuju::{
    Accessibility, Addr, Event, EventInfo, Modifiers, Point, PointerKind, Presentation, Rect, Role,
    ScrollSource, Target, Touch, View,
};
pub use fuju::{Button as PointerButton, ImageFit, KeyInput};
use smol_str::SmolStr;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Axis {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dismiss;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Activation {
    pub position: Point,
    pub modifiers: Modifiers,
    pub clicks: u8,
    pub pointer: PointerKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    pub position: Point,
    pub button: PointerButton,
    pub modifiers: Modifiers,
    pub clicks: u8,
    pub pointer: PointerKind,
    pub pressed: bool,
}
impl Pointer {
    fn from_info(info: EventInfo, button: PointerButton) -> Self {
        Self {
            position: info.position,
            button,
            modifiers: info.modifiers,
            clicks: info.clicks,
            pointer: info.pointer,
            pressed: info.pressed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub id: u64,
    pub phase: Touch,
    pub position: Point,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pinch {
    pub phase: Touch,
    pub center: Point,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wheel {
    pub position: Point,
    pub modifiers: Modifiers,
    pub delta: Point,
    pub source: ScrollSource,
}

#[derive(Clone, Default)]
pub struct Scroller(Rc<ScrollState>);

#[derive(Default)]
struct ScrollState {
    link: RefCell<Option<(Target, Addr<Point>)>>,
    geometry: Cell<fuju::Geometry>,
    last_scroll: Cell<Point>,
    queued: Cell<Option<Point>>,
    children: RefCell<Vec<Rect>>,
    reveal: Cell<Option<usize>>,
}

impl Scroller {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn bounds_for_item(&self, index: usize) -> Option<Rect> {
        self.0.children.borrow().get(index).copied()
    }
    pub fn scroll_to_item(&self, index: usize) {
        let viewport = self.bounds();
        let Some(item) = self.bounds_for_item(index).filter(|_| !viewport.is_empty()) else {
            self.0.reveal.set(Some(index));
            return;
        };
        self.0.reveal.set(None);
        let shift = |a: f32, b: f32, c: f32, d: f32| {
            if a < c {
                a - c
            } else if b > d {
                b - d
            } else {
                0.
            }
        };
        let delta = Point::new(
            shift(item.x, item.right(), viewport.x, viewport.right()),
            shift(item.y, item.bottom(), viewport.y, viewport.bottom()),
        );
        if delta != Point::ZERO {
            self.scroll_by(delta);
        }
    }
    pub fn offset(&self) -> Point {
        self.0.queued.get().unwrap_or(self.0.geometry.get().scroll)
    }
    pub fn max_offset(&self) -> Point {
        self.0.geometry.get().max_scroll
    }
    pub fn bounds(&self) -> Rect {
        self.0.geometry.get().bounds
    }
    pub fn set_offset(&self, offset: Point) {
        if let Some((_, send)) = self.0.link.borrow().as_ref()
            && send.send(offset).is_ok()
        {
            let mut geometry = self.0.geometry.get();
            geometry.scroll = Point::new(
                offset.x.clamp(0., geometry.max_scroll.x),
                offset.y.clamp(0., geometry.max_scroll.y),
            );
            self.0.geometry.set(geometry);
        } else {
            self.0.queued.set(Some(offset));
        }
    }
    pub fn scroll_by(&self, delta: Point) {
        self.set_offset(self.offset() + delta);
    }

    fn attach(&self, view: &mut View) {
        let target = view.target();
        if self
            .0
            .link
            .borrow()
            .as_ref()
            .is_some_and(|(v, _)| v.id() == target.id())
        {
            return;
        }
        let send = view.inbox(move |cx, offset| target.scroll_to(cx, offset));
        if let Some(offset) = self.0.queued.take() {
            let _ = send.send(offset);
        }
        self.0.link.replace(Some((target, send)));
        let owner = self.clone();
        view.on_dispose(move || {
            if owner
                .0
                .link
                .borrow()
                .as_ref()
                .is_some_and(|(v, _)| v.id() == target.id())
            {
                owner.0.link.take();
            }
        });
    }
}

type Setup = Box<dyn FnOnce(Block, &mut Surface, &mut ClientUi) -> Block>;
type ChildLayout = Box<dyn FnMut(&[Rect], &mut Surface, &mut ClientUi)>;
type LayoutHandler = Box<dyn FnMut(fuju::Geometry, &mut Surface, &mut ClientUi)>;

#[derive(Default)]
pub struct Input {
    pub(super) fallback: Option<Box<dyn FnOnce() -> super::Widget>>,
    pub(crate) id: Option<ViewKey>,
    pub(crate) focus: Option<Focus>,
    area: Option<SmolStr>,
    pub(crate) handlers: Vec<Connect>,
    pub(crate) setup: Vec<Setup>,
    scroll: Option<Scroller>,
    pub(super) scroll_owner: Option<crate::session::ModelId>,
    positioned: Vec<LayoutHandler>,
    children: Option<ChildLayout>,
    intercept: bool,
    activate: bool,
    pub(crate) ring: Option<fuju::BoxShadow>,
}

impl Input {
    pub(super) fn describe(&self, props: &mut Presentation) {
        if self.activate {
            props.clickable = true;
            if props.role == Role::Group {
                props.role = Role::Button;
            }
        }
        if let Some(focus) = &self.focus {
            props.focusable = true;
            props.tab_index = focus.tab_order();
        }
        if props.pointer_events == fuju::PointerEvents::Auto
            && !self.intercept
            && self.handlers.is_empty()
            && self.scroll.is_none()
            && !props.clickable
            && !props.focusable
            && props.popup.is_none()
            && props.editor.is_none()
            && props.hover.is_none()
            && props.pressed.is_none()
            && props.cursor.is_none()
            && props.links.is_empty()
            && props.layout.overflow.x != fuju::taffy::Overflow::Scroll
            && props.layout.overflow.y != fuju::taffy::Overflow::Scroll
        {
            props.pointer_events = fuju::PointerEvents::Children;
        }
    }

    pub(crate) fn attach(self, page: &Page, mut view: View, _: bool) {
        if let Some(focus) = self.focus {
            view = focus.attach(view, page);
        }
        if let Some(area) = self.area {
            view = page.apply_keys(view, Some(&area));
        }
        if self.children.is_some() || self.scroll.is_some() {
            let mut handler = self.children;
            let scroll = self.scroll.clone();
            let page = page.clone();
            view.observe_children(move |cx, bounds| {
                if let Some(scroll) = &scroll {
                    bounds.clone_into(&mut scroll.0.children.borrow_mut());
                    if let Some(index) = scroll.0.reveal.get() {
                        scroll.scroll_to_item(index);
                    }
                }
                if let Some(f) = &mut handler {
                    page.event(cx, |w, cx| f(bounds, w, cx));
                }
            });
        }
        if self.scroll.is_some() || !self.positioned.is_empty() {
            let owner = self.scroll_owner;
            let scroll = self.scroll;
            if let Some(scroller) = &scroll {
                scroller.attach(&mut view);
            }
            let mut handlers = self.positioned;
            let page = page.clone();
            view.observe_geometry(move |cx, geometry| {
                if let Some(scroll) = &scroll {
                    let old = scroll.0.geometry.replace(geometry);
                    let scrolled = scroll.0.last_scroll.replace(geometry.scroll) != geometry.scroll;
                    if let Some(index) = scroll.0.reveal.get() {
                        scroll.scroll_to_item(index);
                    }
                    if (scrolled || old != geometry)
                        && let Some(owner) = owner
                    {
                        page.event(cx, |_, client| client.redraw(owner));
                    }
                }
                if !handlers.is_empty() {
                    page.event(cx, |surface, cx| {
                        for handler in &mut handlers {
                            handler(geometry, surface, cx);
                        }
                    });
                }
            });
        }
        for handler in self.handlers {
            view = handler(page, view);
        }
    }
}

type Respond<E> = dyn Fn(&E, &mut Surface, &mut ClientUi);

pub struct DragMove {
    pub bounds: Rect,
    pub position: Point,
    pub leaving: bool,
}

pub trait Interactive: Decorate {
    fn input(&mut self) -> &mut Input;

    fn prepare(
        mut self,
        f: impl FnOnce(Block, &mut Surface, &mut ClientUi) -> Block + 'static,
    ) -> Self {
        self.input().setup.push(Box::new(f));
        self
    }
    fn intercept_pointer(mut self) -> Self {
        self.input().intercept = true;
        self
    }
    fn id(mut self, value: impl Into<ViewKey>) -> Self {
        self.input().id = Some(value.into());
        self
    }
    fn test_id(mut self, get: impl FnOnce() -> String) -> Self {
        self.style().props.test_id = get();
        self
    }

    fn tab_scope(mut self, focus: &Focus) -> Self {
        self.style().props.tab_scope = true;
        self.focus_target(focus)
    }

    fn focus_target(mut self, focus: &Focus) -> Self {
        self.input().focus = Some(focus.clone());
        self
    }
    fn shortcuts(mut self, context: impl Into<SmolStr>) -> Self {
        self.input().area = Some(context.into());
        self
    }
    fn track_scroll(mut self, scroller: &Scroller) -> Self {
        self.input().scroll = Some(scroller.clone());
        self
    }
    fn on_children_layout(
        mut self,
        handler: impl FnMut(&[Rect], &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.input().children = Some(Box::new(handler));
        self
    }
    fn bind_layout(mut self, f: impl FnOnce(fuju::LayoutRef, Target) + 'static) -> Self {
        self.input().handlers.push(Box::new(move |_, view| {
            f(view.layout_ref(), view.target());
            view
        }));
        self
    }
    fn on_layout(self, mut f: impl FnMut(Rect, &mut Surface, &mut ClientUi) + 'static) -> Self {
        self.on_geometry(move |g, w, cx| f(g.bounds, w, cx))
    }
    fn on_geometry(
        mut self,
        f: impl FnMut(fuju::Geometry, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.input().positioned.push(Box::new(f));
        self
    }
    fn on_back(mut self, enabled: bool, f: impl Fn(&mut Surface, &mut ClientUi) + 'static) -> Self {
        self.input().handlers.push(Box::new(move |page, view| {
            let page = page.clone();
            view.on_back(enabled, move |cx| {
                page.event(cx, |window, cx| f(window, cx))
            })
        }));
        self
    }

    fn on_cancel(self, close: impl Fn(&mut Surface, &mut ClientUi) + Clone + 'static) -> Self {
        let escape = close.clone();
        let cancel = close.clone();
        self.on_key(move |key, w, cx| {
            if key.key == "Escape" {
                escape(w, cx);
                cx.stop_propagation();
            }
        })
        .on_action(move |_: &crate::shortcut::Cancel, w, cx| cancel(w, cx))
        .on_back(true, move |w, cx| {
            if crate::window_seam::keyboard_covers_window(w) {
                w.blur(cx);
            } else {
                close(w, cx);
            }
        })
    }

    fn on_paste(mut self, f: impl Fn(&mut Surface, &mut ClientUi) + 'static) -> Self {
        self.input().handlers.push(Box::new(move |page, view| {
            let page = page.clone();
            view.on_paste(move |cx| page.route(cx, false, |window, cx| f(window, cx)))
        }));
        self
    }
    fn on_action<A: 'static>(
        mut self,
        f: impl Fn(&A, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.input().handlers.push(connect(false, f));
        self
    }
    fn capture_action<A: 'static>(
        mut self,
        f: impl Fn(&A, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.input().handlers.push(connect(true, f));
        self
    }
    fn on_activate(
        mut self,
        f: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.input().activate = true;
        self.input().handlers.push(Box::new(move |page, v| {
            let page = page.clone();
            v.on_event(move |cx, event| {
                if *event != Event::Activate {
                    return false;
                }
                let press = cx
                    .event_info()
                    .map(|info| Activation {
                        position: info.position,
                        modifiers: info.modifiers,
                        clicks: info.clicks,
                        pointer: info.pointer,
                    })
                    .unwrap_or_default();
                page.route(cx, true, |w, cx| f(&press, w, cx))
            })
        }));
        self
    }
    fn on_hover(self, f: impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static) -> Self {
        self.on_input(false, move |e, _, w, cx| {
            if let Event::Hover(hover) = e {
                f(hover, w, cx)
            }
        })
    }

    fn on_input(
        mut self,
        capture: bool,
        f: impl Fn(&Event, EventInfo, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.input().handlers.push(Box::new(move |page, v| {
            let page = page.clone();
            let handler = move |cx: &mut fuju::Cx, e: &Event| {
                let Some(info) = cx.event_info() else {
                    return false;
                };
                let handled = page.route(cx, false, |window, client| f(e, info, window, client));
                if handled && matches!(e, Event::PointerDown { .. }) {
                    cx.keep_focus_on_press();
                }
                handled
            };
            if capture {
                v.on_capture(handler)
            } else {
                v.on_event(handler)
            }
        }));
        self
    }

    fn stop_press(self) -> Self {
        self.on_press(PointerButton::Primary, |_, _, cx| cx.stop_propagation())
    }

    fn on_press(
        self,
        button: PointerButton,
        f: impl Fn(&Pointer, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.on_input(false, move |e, info, w, cx| {
            if matches!(e,Event::PointerDown{button:b,..} if *b==button) {
                f(&Pointer::from_info(info, button), w, cx)
            }
        })
    }
    fn on_any_press(self, f: impl Fn(&Pointer, &mut Surface, &mut ClientUi) + 'static) -> Self {
        self.on_input(false, move |e, info, w, cx| {
            if let Event::PointerDown { button, .. } = e {
                f(&Pointer::from_info(info, *button), w, cx)
            }
        })
    }
    fn capture_any_mouse_down(
        self,
        f: impl Fn(&Pointer, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.on_input(true, move |e, info, w, cx| {
            if let Event::PointerDown { button, .. } = e {
                f(&Pointer::from_info(info, *button), w, cx)
            }
        })
    }
    fn on_move_pointer(self, f: impl Fn(&Pointer, &mut Surface, &mut ClientUi) + 'static) -> Self {
        self.on_input(false, move |e, info, w, cx| {
            if matches!(e, Event::PointerMove(_)) {
                f(&Pointer::from_info(info, PointerButton::Primary), w, cx)
            }
        })
    }
    fn on_release_pointer(
        self,
        button: PointerButton,
        f: impl Fn(&Pointer, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.on_input(false, move |e, info, w, cx| {
            if matches!(e,Event::PointerUp{button:b,..} if *b==button) {
                f(&Pointer::from_info(info, button), w, cx)
            }
        })
    }

    fn on_press_outside(
        mut self,
        f: impl Fn(&Pointer, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.input().handlers.push(Box::new(move |page, v| {
            let page = page.clone();
            v.on_pointer_down_outside(move |cx, button, _| {
                let event = Pointer::from_info(cx.event_info().unwrap(), button);
                page.route(cx, false, |w, cx| f(&event, w, cx))
            })
        }));
        self
    }

    fn drag_source<T: Clone + 'static>(
        self,
        value: T,
        start: impl Fn(&T, Point, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.prepare(move |mut b, w, _| {
            let owner = w.current_view();
            b.input.handlers.push(Box::new(move |page, v| {
                let page = page.clone();
                v.drag_source(move |cx, grab| {
                    page.event(cx, |w, cx| {
                        cx.drag_owner = Some(owner);
                        start(&value, grab, w, cx);
                        Some(value.clone())
                    })
                })
            }));
            b
        })
    }

    fn on_drag_move<T: 'static>(
        self,
        handler: impl Fn(&DragMove, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        let handler = Rc::new(handler);
        let leave = handler.clone();
        self.on_input(true, move |e, info, w, cx| {
            if let Event::Drag {
                phase: fuju::DragPhase::Over,
                data,
                ..
            } = e
                && data.get::<T>().is_some()
            {
                handler(
                    &DragMove {
                        bounds: info.bounds,
                        position: info.position,
                        leaving: false,
                    },
                    w,
                    cx,
                );
            }
        })
        .on_input(false, move |e, info, w, cx| {
            if let Event::Drag {
                phase: fuju::DragPhase::Leave,
                data,
                ..
            } = e
                && data.get::<T>().is_some()
            {
                leave(
                    &DragMove {
                        bounds: info.bounds,
                        position: info.position,
                        leaving: true,
                    },
                    w,
                    cx,
                );
            }
        })
    }

    fn on_drop<T: 'static>(
        mut self,
        handler: impl Fn(&T, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.input().handlers.push(Box::new(move |page, v| {
            let page = page.clone();
            v.on_drop(move |cx, data, _| page.route(cx, true, |w, cx| handler(data, w, cx)))
        }));
        self
    }

    fn highlight_drop<T: 'static>(
        self,
        f: impl Fn(Block, &T, &mut Surface, &mut ClientUi) -> Block + 'static,
    ) -> Self {
        self.prepare(move |b, w, cx| {
            let value: Rc<RefCell<Option<fuju::DragData>>> = w.remember("drop-highlight");
            let owner = w.current_view();
            let b = if let Some(item) = value.borrow().as_ref().and_then(|d| d.get::<T>()) {
                f(b, item, w, cx)
            } else {
                b
            };
            b.on_input(false, move |event, _, _, cx| {
                if let Event::Drag { phase, data, .. } = event
                    && data.get::<T>().is_some()
                {
                    match phase {
                        fuju::DragPhase::Enter => {
                            value.replace(Some(data.clone()));
                            cx.invalidate(owner);
                        }
                        fuju::DragPhase::Leave => {
                            value.take();
                            cx.invalidate(owner);
                        }
                        _ => {}
                    }
                }
            })
        })
    }

    fn on_pinch(self, f: impl Fn(&Pinch, &mut Surface, &mut ClientUi) + 'static) -> Self {
        self.on_input(false, move |event, info, w, cx| {
            if let Event::Pinch {
                phase,
                center,
                scale,
                ..
            } = event
            {
                f(
                    &Pinch {
                        phase: *phase,
                        center: *center + info.bounds.origin(),
                        scale: *scale,
                    },
                    w,
                    cx,
                );
                cx.stop_propagation();
            }
        })
    }
    fn on_wheel(self, f: impl Fn(&Wheel, &mut Surface, &mut ClientUi) + 'static) -> Self {
        self.on_input(false, move |e, info, w, cx| {
            if let Event::Scroll { delta, .. } = e {
                f(
                    &Wheel {
                        delta: *delta,
                        position: info.position,
                        modifiers: info.modifiers,
                        source: info.scroll_source,
                    },
                    w,
                    cx,
                )
            }
        })
    }

    fn on_key(self, f: impl Fn(&KeyInput, &mut Surface, &mut ClientUi) + 'static) -> Self {
        self.keys(false, true, Box::new(f))
    }
    fn capture_key_down(
        self,
        f: impl Fn(&KeyInput, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.keys(true, true, Box::new(f))
    }
    fn on_key_release(self, f: impl Fn(&KeyInput, &mut Surface, &mut ClientUi) + 'static) -> Self {
        self.keys(false, false, Box::new(f))
    }
    fn keys(mut self, capture: bool, down: bool, f: Box<Respond<KeyInput>>) -> Self {
        self.input().handlers.push(Box::new(move |page, v| {
            let page = page.clone();
            let handler = move |cx: &mut fuju::Cx, e: &Event| {
                if !matches!(e,Event::Key{down:d,..} if *d==down) {
                    return false;
                }
                let Some(k) = cx.key_input().cloned() else {
                    return false;
                };
                page.route(cx, false, |window, client| f(&k, window, client))
            };
            if capture {
                v.on_capture(handler)
            } else {
                v.on_event(handler)
            }
        }));
        self
    }

    fn hover(mut self, f: impl FnOnce(Skin) -> Skin) -> Self {
        let skin = f(Skin::default());
        self.style().props.hover = Some(skin.props.background);
        self
    }
    fn active(mut self, f: impl FnOnce(Skin) -> Skin) -> Self {
        let skin = f(Skin::default());
        self.style().props.pressed = Some(skin.props.background);
        self
    }
    fn disabled(mut self, value: bool) -> Self {
        self.style().props.enabled = !value;
        self
    }
    fn checked(self, value: bool) -> Self {
        self.aria_toggled(if value {
            fuju::Toggle::On
        } else {
            fuju::Toggle::Off
        })
    }
    fn set_position(mut self, position: usize, count: usize) -> Self {
        let access = self.accessibility();
        access.position = Some(position);
        access.count = Some(count);
        self
    }
    fn role(mut self, role: Role) -> Self {
        self.style().props.role = role;
        self
    }
    fn aria_active_descendant(mut self) -> Self {
        self.accessibility().active_option = true;
        self
    }
    fn aria_label(mut self, name: impl AsRef<str>) -> Self {
        self.style().props.name = name.as_ref().to_owned();
        self
    }
    fn aria_selected(mut self, value: bool) -> Self {
        self.style().props.selected = value;
        self
    }
    fn aria_expanded(mut self, value: bool) -> Self {
        self.accessibility().expanded = Some(value);
        self
    }
    fn aria_tooltip(mut self, value: impl AsRef<str>) -> Self {
        self.accessibility().description = value.as_ref().to_owned();
        self
    }
    fn aria_toggled(mut self, value: fuju::Toggle) -> Self {
        self.accessibility().checked = Some(value);
        self
    }
    fn accessibility(&mut self) -> &mut Accessibility {
        Arc::make_mut(self.style().props.access.get_or_insert_with(Arc::default))
    }
}
