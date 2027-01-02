use crate::ui_prelude::*;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::scene::Block;
use fuju::Rect;
use fuju::{Element, Interpolate, LayoutChildren, Limits, Point, Size};

#[derive(Clone, Default)]
pub(crate) struct Origins {
    origins: Rc<RefCell<Marks>>,
    scene: super::InScene,
}

#[derive(Default)]
struct Marks {
    frame: u64,
    marks: HashMap<SmolStr, Mark>,
}

#[derive(Clone, Copy)]
struct Mark {
    shown: Option<(Rect, f32)>,
    frame: u64,
}

impl Origins {
    pub(crate) fn in_scene(epoch: &super::Epoch) -> Self {
        Self {
            origins: Rc::default(),
            scene: super::InScene::new(epoch),
        }
    }

    fn marks(&self) -> std::cell::RefMut<'_, Marks> {
        let mut marks = self.origins.borrow_mut();
        if self.scene.entered() {
            marks.marks.clear();
        }
        marks
    }

    pub(crate) fn begin_frame(&self) {
        let mut marks = self.marks();
        marks.frame += 1;
        let frame = marks.frame;
        marks.marks.retain(|_, mark| mark.frame + 2 >= frame);
    }

    pub(crate) fn resolve(&self, key: &str) -> Option<(Rect, f32)> {
        let marks = self.marks();
        marks
            .marks
            .get(key)
            .filter(|mark| mark.frame + 1 >= marks.frame)
            .and_then(|mark| mark.shown)
    }

    fn record(&self, key: SmolStr, bounds: Rect, radius: f32, clip: Rect) {
        let visible = bounds.intersection(clip);
        let shown = (visible.width > 0. && visible.height > 0.).then_some((visible, radius));
        let mut marks = self.marks();
        let frame = marks.frame;
        marks.marks.insert(key, Mark { shown, frame });
    }

    pub(crate) fn mark(
        &self,
        key: impl Into<SmolStr>,
        radius: f32,
        child: impl IntoWidget,
    ) -> Widget {
        let key = key.into();
        let origins = self.clone();
        child
            .widget()
            .positioned(move |at, _, _| origins.record(key.clone(), at.bounds(), radius, at.clip))
    }
}

pub(crate) struct Morph {
    from: Option<(Rect, f32)>,
    growth: f32,
    held: Option<(Rect, f32)>,
    laid: Option<Rect>,
    surface: f32,
    mark: Option<(Origins, SmolStr, SmolStr)>,
    frame: Block,
    radius: f32,
    border: f32,
    content: Widget,
}

impl Morph {
    pub(crate) fn new(frame: Block, radius: f32, border: f32, content: Widget) -> Self {
        Self {
            from: None,
            growth: 1.,
            held: None,
            laid: None,
            surface: 1.,
            mark: None,
            frame,
            radius,
            border,
            content,
        }
    }

    pub(crate) fn from(mut self, from: Option<(Rect, f32)>, growth: f32) -> Self {
        self.from = from;
        self.growth = growth;
        self
    }

    pub(crate) fn held(mut self, held: Option<(Rect, f32)>) -> Self {
        self.held = held;
        self
    }

    pub(crate) fn laid(mut self, laid: Option<Rect>) -> Self {
        self.laid = laid;
        self
    }

    pub(crate) fn surface(mut self, surface: f32) -> Self {
        self.surface = surface;
        self
    }

    pub(crate) fn mark(
        mut self,
        origins: &Origins,
        frame: impl Into<SmolStr>,
        content: impl Into<SmolStr>,
    ) -> Self {
        self.mark = Some((origins.clone(), frame.into(), content.into()));
        self
    }
}

impl crate::scene::Control for Morph {
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        let t = self.growth.clamp(0., 1.);
        let rest = self.held.map_or(self.radius, |(_, radius)| radius);
        let radius = self
            .from
            .map_or(rest, |(_, from)| from.interpolate(rest, t));
        let border = self.border;
        let measured = Rc::new(std::cell::Cell::new(Size::default()));
        let layout = PanelMotion {
            measured: measured.clone(),
            from: self.from.map(|v| v.0),
            t,
            held: self.held.map(|v| v.0),
            laid: self.laid,
            border,
        };
        let position = Rc::new(std::cell::Cell::new(Point::ZERO));
        let anchor = position.clone();
        let frame = self
            .frame
            .fill()
            .round(radius)
            .opacity(self.surface.clamp(0., 1.));
        let content = block()
            .clip()
            .round((radius - border).max(0.))
            .layout_children(ContentSize(measured))
            .child(
                self.content
                    .positioned(move |at, _, _| at.translate(position.get())),
            );
        let (held, from, laid) = (layout.held, layout.from, layout.laid);
        block()
            .fill()
            .layout_children(layout)
            .child(frame)
            .child(content)
            .widget()
            .positioned(move |at, _, _| {
                let place = at.bounds();
                let rest = held.unwrap_or(place);
                let now = from.map_or(rest, |from| from.interpolate(rest, t));
                let laid = laid.unwrap_or(place);
                if let Some((origins, frame, content)) = &self.mark {
                    origins.record(frame.clone(), now, radius, at.clip);
                    origins.record(content.clone(), laid, 0., at.clip);
                }
                at.translate(now.origin() - place.origin());
                anchor.set(laid.origin() - now.origin());
            })
    }
}

struct PanelMotion {
    measured: Rc<std::cell::Cell<Size>>,
    from: Option<Rect>,
    t: f32,
    held: Option<Rect>,
    laid: Option<Rect>,
    border: f32,
}

fn inset(size: Size, border: f32) -> Size {
    Size::new(
        (size.width - 2. * border).max(0.),
        (size.height - 2. * border).max(0.),
    )
}

impl Element for PanelMotion {
    fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
        let slot = limits.min;
        let rest = self.held.map_or(slot, Rect::size);
        let size = self
            .from
            .map_or(rest, |from| from.size().interpolate(rest, self.t));
        if children.is_final() {
            self.measured
                .set(inset(self.laid.map_or(slot, Rect::size), self.border));
        }
        children.place(0, size.into());
        children.place(
            1,
            Rect::at(
                Point::new(self.border, self.border),
                inset(size, self.border),
            ),
        );
        slot
    }
}

struct ContentSize(Rc<std::cell::Cell<Size>>);

impl Element for ContentSize {
    fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
        let panel = limits.min;
        let size = self.0.get();
        for i in 0..children.len() {
            children.place(i, size.into());
        }
        panel
    }
}
