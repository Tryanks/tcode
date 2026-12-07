use std::{
    cell::RefCell,
    collections::HashSet,
    rc::{Rc, Weak},
};

use gpui::{App, EntityId, SharedString, Window};
#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

use super::{Curve, owned::Owned};

#[derive(Clone)]
pub(crate) struct ListHover {
    hover: Rc<RefCell<Hover>>,
    scene: super::InScene,
}

struct Hover {
    hovered: Option<(SharedString, usize)>,
    held: Vec<(SharedString, Weak<()>)>,
    fading: HashSet<SharedString>,
    fades: Owned,
    curve: Curve,
    drawn_by: Vec<EntityId>,
}

impl Hover {
    fn is_held(&self, item: &str) -> bool {
        self.held
            .iter()
            .any(|(held, hold)| held == item && hold.strong_count() > 0)
    }

    fn is_shown(&self, item: &str) -> bool {
        self.is_held(item) || self.hovered.as_ref().is_some_and(|(held, _)| held == item)
    }

    fn fade(&mut self, item: SharedString, from: f32, now: Instant) {
        if self.fading.insert(item.clone()) {
            self.fades.seed(item, from, now);
        }
    }

    fn drawn_in(&mut self, window: &Window) {
        let view = window.current_view();
        if !self.drawn_by.contains(&view) {
            self.drawn_by.push(view);
        }
    }

    fn release(&mut self, now: Instant) {
        let (live, released): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(_, hold)| hold.strong_count() > 0);
        self.held = live;
        for (item, _) in released {
            if !self.is_shown(&item) {
                self.fade(item, 1., now);
            }
        }
    }
}

pub(crate) struct HoverHold(#[allow(dead_code, reason = "held for its drop")] Rc<()>);

impl ListHover {
    pub(crate) fn new(curve: impl Into<Curve>) -> Self {
        Self {
            hover: Rc::new(RefCell::new(Hover {
                hovered: None,
                held: Vec::new(),
                fading: HashSet::new(),
                fades: Owned::default(),
                curve: curve.into(),
                drawn_by: Vec::new(),
            })),
            scene: Default::default(),
        }
    }

    pub(crate) fn in_scene(mut self, epoch: &super::Epoch) -> Self {
        self.scene = super::InScene::new(epoch);
        self
    }

    fn hover(&self) -> std::cell::RefMut<'_, Hover> {
        let mut hover = self.hover.borrow_mut();
        if self.scene.entered() {
            hover.hovered = None;
            hover.held.clear();
            hover.fading.clear();
            hover.fades = Owned::default();
        }
        hover
    }

    pub(crate) fn hovered(&self) -> Option<SharedString> {
        let hover = self.hover();
        hover
            .held
            .iter()
            .find(|(_, hold)| hold.strong_count() > 0)
            .map(|(item, _)| item)
            .or(hover.hovered.as_ref().map(|(item, _)| item))
            .cloned()
    }

    pub(crate) fn on_hover(
        &self,
        item: impl Into<SharedString>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let (hover, item) = (self.clone(), item.into());
        super::pointer_hover(move |entered, window, cx| {
            let (previous, next) = {
                let mut hover = hover.hover();
                let previous = hover.hovered.as_ref().map(|(item, _)| item.clone());
                hover.hovered = match hover.hovered.take() {
                    Some((held, parts)) if held == item => {
                        let parts = if *entered {
                            parts + 1
                        } else {
                            parts.saturating_sub(1)
                        };
                        (parts > 0).then_some((held, parts))
                    }
                    _ if *entered => Some((item.clone(), 1)),
                    other => other,
                };
                (
                    previous,
                    hover.hovered.as_ref().map(|(item, _)| item.clone()),
                )
            };
            if previous != next {
                hover.moved(previous, next, window, cx);
            }
        })
    }

    fn moved(
        &self,
        previous: Option<SharedString>,
        next: Option<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = cx.background_executor().now();
        let drawn_by = {
            let mut hover = self.hover();
            hover.release(now);
            for (item, from) in [(previous, 1f32), (next, 0.)] {
                let Some(item) = item else { continue };
                if !hover.is_held(&item) {
                    hover.fade(item, from, now);
                }
            }
            std::mem::take(&mut hover.drawn_by)
        };
        if drawn_by.is_empty() {
            window.refresh();
        }
        for view in drawn_by {
            cx.notify(view);
        }
    }

    pub(crate) fn hold(&self, item: impl Into<SharedString>, cx: &App) -> HoverHold {
        let item = item.into();
        let hold = Rc::new(());
        let mut hover = self.hover();
        if !hover.is_shown(&item) {
            hover.fade(item.clone(), 0., cx.background_executor().now());
        }
        hover.held.push((item, Rc::downgrade(&hold)));
        HoverHold(hold)
    }

    pub(crate) fn reveal(&self, item: &str, window: &mut Window, cx: &App) -> f32 {
        let mut hover = self.hover();
        hover.drawn_in(window);
        hover.release(cx.background_executor().now());
        let target = if hover.is_shown(item) { 1f32 } else { 0. };
        if !hover.fading.contains(item) {
            return target;
        }
        let key = SharedString::from(item.to_owned());
        let (value, settled) = hover
            .fades
            .glide(key.clone(), target, &hover.curve, window, cx);
        if settled {
            hover.fading.remove(item);
            hover.fades.forget_exact(key);
        }
        value
    }

    pub(crate) fn hitbox(&self, item: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
        use gpui::{InteractiveElement as _, StatefulInteractiveElement as _, Styled as _};
        gpui::div()
            .id("list-hover-layer")
            .absolute()
            .inset_0()
            .on_hover(self.on_hover(item))
    }

    pub(crate) fn layer(
        &self,
        item: impl Into<SharedString>,
        fill: gpui::Hsla,
        radius: gpui::Pixels,
    ) -> super::Sampled {
        use gpui::{IntoElement as _, Styled as _, prelude::FluentBuilder as _};
        let (hover, item) = (self.clone(), item.into());
        super::Sampled::new(move |window, cx| {
            let reveal = hover.reveal(&item, window, cx);
            hover
                .hitbox(item.clone())
                .rounded(radius)
                .when(reveal > 0., |layer| {
                    layer.bg(super::blend(fill.opacity(0.), fill, reveal))
                })
                .into_any_element()
        })
    }
}
