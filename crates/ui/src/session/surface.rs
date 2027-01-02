use super::{AsyncUi, ClientUi, ModelId, Task, Work};
use super::{Model, ModelCx};
use crate::scene::ViewKey;
use fuju::{Cx, Dependency, Point, Rect, Size, WindowHandle, WindowInfo};
use std::{
    any::{Any, TypeId},
    cell::Cell,
    collections::HashMap,
    mem,
    rc::Rc,
};

#[derive(Default)]
pub(crate) struct Locals {
    prefix: Option<ViewKey>,
    used: HashMap<(ViewKey, TypeId), Box<dyn Any>>,
    previous: HashMap<(ViewKey, TypeId), Box<dyn Any>>,
}

pub(crate) struct Projection {
    pub owner: ModelId,
    pub signal: Dependency,
    queued: Cell<bool>,
}

impl Projection {
    pub fn redraw(self: &Rc<Self>, cx: &mut ClientUi) {
        let view = self.clone();
        cx.request(move |_, cx| view.signal.invalidate(cx));
    }

    pub fn new(owner: ModelId) -> Rc<Self> {
        Rc::new(Self {
            owner,
            signal: Dependency::default(),
            queued: Cell::new(false),
        })
    }
}

pub struct Surface {
    pub info: WindowInfo,
    pub fonts: Rc<dyn fuju::TextSystem>,
    pub(super) environment: Dependency,
    pub(crate) projection: Option<Rc<Projection>>,
    window: WindowHandle,
    environment_changed: bool,
    pub(crate) mouse: Point,
    pub(crate) prevent: bool,
    pub(crate) modifiers: fuju::Modifiers,
    pub(crate) keyboard: bool,
    pub(crate) touch: bool,
    locals: Locals,
    pub(crate) focused: Option<super::WeakFocus>,
    title: Option<String>,
    repaint: Vec<Rc<Projection>>,
    next: Vec<Work>,
    frame_requested: bool,
}

impl Surface {
    pub(super) fn new(
        info: WindowInfo,
        window: WindowHandle,
        fonts: Rc<dyn fuju::TextSystem>,
    ) -> Self {
        Self {
            info,
            fonts,
            environment: Dependency::default(),
            projection: None,
            window,
            environment_changed: false,
            mouse: Point::ZERO,
            prevent: false,
            modifiers: Default::default(),
            keyboard: false,
            touch: false,
            locals: Locals::default(),
            focused: None,
            title: None,
            repaint: Vec::new(),
            next: Vec::new(),
            frame_requested: false,
        }
    }

    pub(super) fn set_info(&mut self, mut info: WindowInfo, cx: &mut ClientUi) {
        if crate::window_caption::has_traffic_lights(cx) && !info.fullscreen {
            info.safe_area.top = 0.;
        }
        if info != self.info {
            self.info = info;
            let environment = cx.global::<Model<WindowInfo>>().clone();
            environment.update(cx, |current, cx| {
                *current = info;
                cx.changed();
            });
            self.environment_changed = true;
        }
    }

    #[cfg(test)]
    pub(crate) fn animating(&self) -> bool {
        self.frame_requested || !self.repaint.is_empty() || !self.next.is_empty()
    }

    pub(super) fn has_pending(&self) -> bool {
        self.environment_changed
            || self.title.is_some()
            || !self.frame_requested && (!self.repaint.is_empty() || !self.next.is_empty())
    }

    pub(super) fn publish(&mut self, cx: &mut Cx, client: &mut ClientUi) {
        if mem::take(&mut self.environment_changed) {
            self.environment.invalidate(cx)
        }
        if let Some(title) = self.title.take() {
            self.window.title(cx, title);
        }
        if !self.frame_requested && (!self.repaint.is_empty() || !self.next.is_empty()) {
            self.frame_requested = true;
            let page = client.page();
            cx.next_window_frame(move |cx| {
                if let Some(page) = page.0.upgrade() {
                    for view in page.borrow_mut().surface.repaint.drain(..) {
                        view.queued.set(false);
                        view.signal.invalidate(cx);
                    }
                    super::Page(page).event(cx, |surface, client| {
                        surface.frame_requested = false;
                        for f in mem::take(&mut surface.next) {
                            f(surface, client);
                        }
                    });
                }
            });
        }
    }

    pub(crate) fn current_view(&self) -> ModelId {
        self.current_projection().owner
    }

    pub(crate) fn current_projection(&self) -> &Rc<Projection> {
        self.projection
            .as_ref()
            .expect("a mounted view owns this control")
    }
    pub fn viewport_size(&self) -> Size {
        self.info.size
    }

    pub fn scale_factor(&self) -> f32 {
        self.info.scale
    }

    pub fn visual_viewport(&self) -> Rect {
        self.info.visual_viewport()
    }

    pub fn is_fullscreen(&self) -> bool {
        self.info.fullscreen
    }
    pub fn is_maximized(&self) -> bool {
        self.info.maximized
    }

    pub fn is_active(&self) -> bool {
        self.info.focused && !self.info.occluded && !self.info.suspended
    }

    pub fn last_input_was_keyboard(&self) -> bool {
        self.keyboard
    }
    pub fn last_input_was_touch(&self) -> bool {
        self.touch
    }
    pub fn modifiers(&self) -> fuju::Modifiers {
        self.modifiers
    }
    pub(crate) fn with_id<R>(
        &mut self,
        id: impl Into<ViewKey>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let parent = self.enter(Some(&id.into()));
        let result = f(self);
        self.leave(parent);
        result
    }

    pub fn mouse_position(&self) -> Point {
        self.mouse
    }

    pub fn set_title(&mut self, title: &str) {
        self.title = Some(title.to_owned());
    }

    pub fn defer(&self, cx: &mut ClientUi, f: impl FnOnce(&mut Surface, &mut ClientUi) + 'static) {
        cx.queue(f);
    }

    pub fn next_frame(&mut self, f: impl FnOnce(&mut Surface, &mut ClientUi) + 'static) {
        self.next.push(Box::new(f))
    }

    pub fn request_animation_frame(&mut self) {
        if let Some(view) = &self.projection {
            if !view.queued.replace(true) {
                self.repaint.push(view.clone());
            }
        } else {
            self.next.push(Box::new(|surface, _| surface.refresh()))
        }
    }

    pub fn refresh(&mut self) {
        self.environment_changed = true;
    }

    pub fn spawn<R: 'static>(
        &self,
        cx: &ClientUi,
        f: impl AsyncFnOnce(&mut AsyncUi) -> R + 'static,
    ) -> Task<R> {
        cx.spawn(f)
    }
}

impl Surface {
    pub(crate) fn begin(&mut self, locals: &mut Locals) {
        mem::swap(&mut self.locals, locals);
        let Locals { used, previous, .. } = &mut self.locals;
        mem::swap(used, previous);
    }

    pub(crate) fn end(&mut self, locals: &mut Locals) {
        self.locals.previous.clear();
        mem::swap(&mut self.locals, locals);
    }

    pub(crate) fn enter(&mut self, name: Option<&ViewKey>) -> Option<ViewKey> {
        let parent = self.locals.prefix.clone();
        if let Some(name) = name {
            self.locals.prefix = Some(self.scoped_key(name.clone()));
        }
        parent
    }

    pub(crate) fn leave(&mut self, parent: Option<ViewKey>) {
        self.locals.prefix = parent;
    }

    pub(crate) fn scoped_key(&self, name: ViewKey) -> ViewKey {
        if let Some(parent) = &self.locals.prefix {
            (parent.clone(), name).into()
        } else {
            name
        }
    }

    pub(crate) fn remember<T: Clone + Default + 'static>(&mut self, name: impl Into<ViewKey>) -> T {
        self.remember_with(name, T::default)
    }

    pub(crate) fn remember_with<T: Clone + 'static>(
        &mut self,
        name: impl Into<ViewKey>,
        initial: impl FnOnce() -> T,
    ) -> T {
        let key = (self.scoped_key(name.into()), TypeId::of::<(T,)>());
        let Locals { used, previous, .. } = &mut self.locals;
        let entry = used
            .entry(key.clone())
            .or_insert_with(|| previous.remove(&key).unwrap_or_else(|| Box::new(initial())));
        entry
            .downcast_ref::<T>()
            .expect("typed local state")
            .clone()
    }

    pub(crate) fn local<T: 'static>(
        &mut self,
        name: impl Into<ViewKey>,
        cx: &mut ClientUi,
        build: impl FnOnce(&mut Surface, &mut ModelCx<T>) -> T,
    ) -> Model<T> {
        let key = (self.scoped_key(name.into()), TypeId::of::<T>());
        if !self.locals.used.contains_key(&key) {
            let owner = self
                .locals
                .previous
                .remove(&key)
                .unwrap_or_else(|| Box::new(cx.model(|cx| build(self, cx))));
            self.locals.used.insert(key.clone(), owner);
        }
        let model = self.locals.used[&key].downcast_ref::<Model<T>>().unwrap();
        cx.track_model(model.id());
        model.clone()
    }
}
