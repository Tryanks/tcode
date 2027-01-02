use super::{ClientUi, Model, ModelCx, Page, Subscription, Surface};
use fuju::{Event, Target, View};
use std::{
    cell::{Cell, RefCell},
    fmt,
    rc::{Rc, Weak},
};

#[derive(Clone, Default)]
pub struct Focus(Rc<Destination>);

#[derive(Clone)]
pub struct WeakFocus(Weak<Destination>);

pub trait Focusable {
    fn focus_handle(&self, cx: &ClientUi) -> Focus;
}

impl<T: Focusable> Focusable for Model<T> {
    fn focus_handle(&self, cx: &ClientUi) -> Focus {
        self.read(cx).focus_handle(cx)
    }
}

#[derive(Default)]
struct Destination {
    target: Cell<Option<Target>>,
    tab: Cell<Option<i32>>,
    pending: Cell<bool>,
    focused: Cell<bool>,
    contains: Cell<bool>,
    leaving: Cell<bool>,
    watch: RefCell<Vec<Watch>>,
    viewer: Cell<Option<super::ModelId>>,
    key: RefCell<Option<FocusKey>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Interest {
    Direct,
    Enter,
    Leave,
}

type Handler = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

struct Watch {
    live: Rc<Cell<bool>>,
    interest: Interest,
    handle: Handler,
}

impl PartialEq for Focus {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Focus {}
impl PartialEq for WeakFocus {
    fn eq(&self, other: &Self) -> bool {
        Weak::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for WeakFocus {}
impl PartialEq<WeakFocus> for Focus {
    fn eq(&self, other: &WeakFocus) -> bool {
        std::ptr::eq(Rc::as_ptr(&self.0), other.0.as_ptr())
    }
}
impl fmt::Debug for Focus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Focus")
            .field(&self.target().map(Target::id))
            .finish()
    }
}

type FocusKey = (Option<super::ModelId>, crate::scene::ViewKey);
impl Focus {
    pub(crate) fn with_key(self, key: FocusKey) -> Self {
        self.0.key.replace(Some(key));
        self
    }
    pub(crate) fn key(&self) -> Option<FocusKey> {
        self.0.key.borrow().clone()
    }
    pub fn downgrade(&self) -> WeakFocus {
        WeakFocus(Rc::downgrade(&self.0))
    }

    pub fn focus(&self, _: &mut Surface, cx: &mut ClientUi) {
        if let Some(target) = self.target() {
            let focus = self.downgrade();
            cx.request(move |_, cx| target.focus(cx));
            cx.after_requests(move |_, cx| {
                if let Some(focus) = focus.upgrade()
                    && !focus.0.focused.get()
                    && let Some(current) = focus.target()
                    && current.id() != target.id()
                {
                    cx.request(move |_, cx| current.focus(cx));
                }
            });
        } else {
            self.0.pending.set(true);
        }
    }

    pub(crate) fn is_rendered(&self, _: &Surface) -> bool {
        self.target().is_some()
    }
    pub fn is_focused(&self, surface: &Surface) -> bool {
        if let Some(view) = &surface.projection {
            self.0.viewer.set(Some(view.owner));
        }
        self.0.focused.get()
    }

    pub fn contains_focused(&self, _: &Surface, _: &ClientUi) -> bool {
        self.0.contains.get()
    }

    pub fn tab_stop(self, enabled: bool) -> Self {
        self.0.tab.set(enabled.then_some(0));
        self
    }

    pub fn tab_index(self, index: i32) -> Self {
        self.0.tab.set(Some(index));
        self
    }

    pub(crate) fn tab_order(&self) -> i32 {
        self.0.tab.get().unwrap_or(-1)
    }

    pub fn target(&self) -> Option<Target> {
        self.0.target.get()
    }

    pub fn dispatch_action<A: Clone + 'static>(
        &self,
        action: &A,
        _: &mut Surface,
        cx: &mut ClientUi,
    ) {
        if let Some(target) = self.target() {
            let action = action.clone();
            cx.request(move |_, cx| target.action(cx, action));
        }
    }

    fn watch(
        &self,
        interest: Interest,
        handle: impl Fn(&mut Surface, &mut ClientUi) + 'static,
    ) -> Subscription {
        let live = Rc::new(Cell::new(true));
        let mut watch = self.0.watch.borrow_mut();
        watch.retain(|w| w.live.get());
        watch.push(Watch {
            live: live.clone(),
            interest,
            handle: Rc::new(handle),
        });
        Subscription::live(live)
    }

    fn entered(&self, kind: Interest, cx: &mut ClientUi) {
        let mut watch = self.0.watch.borrow_mut();
        watch.retain(|w| w.live.get());
        for item in watch.iter().filter(|w| w.interest == kind) {
            let live = item.live.clone();
            let handle = item.handle.clone();
            cx.queue(move |surface, cx| {
                if live.get() {
                    handle(surface, cx)
                }
            });
        }
    }

    fn change(&self, event: &Event, surface: &mut Surface, cx: &mut ClientUi) {
        match *event {
            Event::Focus(value) if self.0.focused.replace(value) != value => {
                if let Some(id) = self.0.viewer.get() {
                    cx.invalidate(id);
                }
                if value {
                    surface.focused = Some(self.downgrade());
                    self.entered(Interest::Direct, cx);
                } else if surface
                    .focused
                    .as_ref()
                    .and_then(WeakFocus::upgrade)
                    .as_ref()
                    == Some(self)
                {
                    surface.focused = None;
                }
            }
            Event::FocusWithin(true) if !self.0.contains.replace(true) => {
                if !self.0.leaving.take() {
                    self.entered(Interest::Enter, cx);
                }
            }
            Event::FocusWithin(false) if self.0.contains.replace(false) => {
                self.0.leaving.set(true);
                let focus = self.downgrade();
                cx.after_requests(move |_, cx| {
                    if let Some(focus) = focus.upgrade()
                        && focus.0.leaving.take()
                    {
                        focus.entered(Interest::Leave, cx);
                    }
                });
            }
            _ => {}
        }
    }

    pub(crate) fn attach<'a>(&self, mut view: View<'a>, page: &Page) -> View<'a> {
        let target = view.target();
        let id = target.id();
        let moving = self.0.target.replace(Some(target)).map(Target::id) != Some(id);
        if moving {
            let focus = self.downgrade();
            let page = page.clone();
            view.on_dispose(move || {
                if let Some(focus) = focus.upgrade()
                    && focus.target().map(Target::id) == Some(id)
                {
                    focus.0.target.set(None);
                    if focus.0.contains.get() || focus.0.focused.get() {
                        page.update(|_, cx| {
                            cx.after_requests(move |surface, cx| {
                                if focus.target().is_none() {
                                    focus.change(&Event::Focus(false), surface, cx);
                                    focus.change(&Event::FocusWithin(false), surface, cx);
                                }
                            });
                        });
                    }
                }
            });
        }
        if self.0.pending.take() || moving && self.0.focused.get() {
            view.take_focus();
        }
        let focus = self.clone();
        let page = page.clone();
        view.focusable()
            .tab_index(self.tab_order())
            .on_event(move |cx, event| {
                if matches!(event, Event::Focus(_) | Event::FocusWithin(_))
                    && focus.target().map(Target::id) == Some(id)
                {
                    page.event(cx, |surface, client| focus.change(event, surface, client));
                }
                false
            })
    }
}

impl WeakFocus {
    pub fn upgrade(&self) -> Option<Focus> {
        self.0.upgrade().map(Focus)
    }
}

impl Surface {
    pub fn focus(&mut self, handle: &Focus, cx: &mut ClientUi) {
        handle.focus(self, cx);
    }
    pub fn focused(&self, _: &ClientUi) -> Option<Focus> {
        self.focused
            .as_ref()?
            .upgrade()
            .filter(|f| f.is_focused(self))
    }
    pub fn blur(&mut self, cx: &mut ClientUi) {
        if let Some(target) = self.focused(cx).and_then(|f| f.target()) {
            cx.request(move |_, cx| target.blur(cx));
        }
    }

    pub fn on_focus_in(
        &mut self,
        focus: &Focus,
        _: &mut ClientUi,
        f: impl Fn(&mut Surface, &mut ClientUi) + 'static,
    ) -> Subscription {
        focus.watch(Interest::Enter, f)
    }

    pub fn on_focus_out(
        &mut self,
        focus: &Focus,
        _: &mut ClientUi,
        f: impl Fn(Option<Focus>, &mut Surface, &mut ClientUi) + 'static,
    ) -> Subscription {
        focus.watch(Interest::Leave, move |w, cx| f(w.focused(cx), w, cx))
    }

    pub fn listener_for<T, E, F>(
        &self,
        model: &Model<T>,
        f: F,
    ) -> impl Fn(&E, &mut Surface, &mut ClientUi) + use<T, E, F>
    where
        F: Fn(&mut T, &E, &mut Surface, &mut ModelCx<T>) + 'static,
    {
        let weak = model.downgrade();
        move |event, w, cx| {
            let _ = weak.update(cx, |v, cx| f(v, event, w, cx));
        }
    }
}

impl ClientUi {
    pub fn focus_handle(&self) -> Focus {
        Focus::default()
    }
}

impl<T> ModelCx<'_, T> {
    pub fn on_focus(
        &mut self,
        focus: &Focus,
        _: &Surface,
        f: impl Fn(&mut T, &mut Surface, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let weak = self.weak();
        focus.watch(Interest::Direct, move |w, cx| {
            let _ = weak.update(cx, |v, cx| f(v, w, cx));
        })
    }
    pub fn on_focus_in(
        &mut self,
        focus: &Focus,
        _: &Surface,
        f: impl Fn(&mut T, &mut Surface, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let weak = self.weak();
        focus.watch(Interest::Enter, move |w, cx| {
            let _ = weak.update(cx, |v, cx| f(v, w, cx));
        })
    }
    pub fn on_focus_out(
        &mut self,
        focus: &Focus,
        _: &Surface,
        f: impl Fn(&mut T, Option<Focus>, &mut Surface, &mut ModelCx<T>) + 'static,
    ) -> Subscription {
        let weak = self.weak();
        focus.watch(Interest::Leave, move |w, cx| {
            let _ = weak.update(cx, |v, cx| f(v, w.focused(cx), w, cx));
        })
    }
}
