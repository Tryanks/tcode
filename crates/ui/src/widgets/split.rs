use crate::scene::{Axis, Control};
use crate::ui_prelude::*;
use fuju::{Button as Mouse, Cursor, Element, Event, LayoutChildren, Limits, Point, Rect, Size};
use std::{cell::Cell, ops::Range, rc::Rc};

pub(crate) const MIN_PANE: f32 = 100.;
pub(crate) const GRIP: f32 = 9.;

#[derive(Default, Clone, Copy)]
struct Measured {
    sizes: [f32; 2],
    count: usize,
    low: f32,
    high: f32,
}

impl Measured {
    fn available(self) -> f32 {
        self.sizes.iter().sum()
    }
    fn choose(&mut self, slot: usize, desired: f32) {
        let available = self.available();
        let first = if slot == 0 {
            desired
        } else {
            available - desired
        };
        let first = first.clamp(self.low, self.high);
        self.sizes = [first, available - first];
    }
}

#[derive(Default)]
pub(crate) struct SplitState {
    actual: Rc<Cell<Measured>>,
    requested: Option<(usize, f32)>,
}

impl SplitState {
    pub(crate) fn sizes(&self) -> Vec<f32> {
        let m = self.actual.get();
        m.sizes[..m.count].to_vec()
    }

    pub(crate) fn clear(&mut self) {
        self.requested = None;
    }

    pub(crate) fn set(&mut self, index: usize, extent: f32, cx: &mut ModelCx<Self>) {
        let mut m = self.actual.get();
        if m.count == 2 {
            m.choose(index, extent);
        }
        self.actual.set(m);
        if self.requested.replace((index, extent)) != Some((index, extent)) {
            cx.changed();
        }
    }

    pub(crate) fn halve(&mut self, cx: &mut ModelCx<Self>) {
        self.set(0, self.actual.get().available() / 2., cx);
    }
}

pub(crate) struct Pane {
    content: Widget,
    range: Range<f32>,
    preferred: Option<f32>,
}

impl Pane {
    pub(crate) fn new(range: Range<f32>, content: impl IntoWidget) -> Self {
        Self {
            content: content.widget(),
            range,
            preferred: None,
        }
    }
    pub(crate) fn preferred(mut self, size: f32) -> Self {
        self.preferred = Some(size);
        self
    }
}

type Change = Rc<dyn Fn(&Model<SplitState>, &mut ClientUi)>;

pub(crate) struct Split {
    id: ViewKey,
    axis: Axis,
    state: Model<SplitState>,
    first: Pane,
    second: Option<Pane>,
    overlay: bool,
    reset: Option<Change>,
    resized: Option<Change>,
}

impl Split {
    pub(crate) fn new(
        id: impl Into<ViewKey>,
        axis: Axis,
        state: &Model<SplitState>,
        first: Pane,
        second: Option<Pane>,
    ) -> Self {
        Self {
            id: id.into(),
            axis,
            state: state.clone(),
            first,
            second,
            overlay: false,
            reset: None,
            resized: None,
        }
    }
    pub(crate) fn overlay_second(mut self) -> Self {
        self.overlay = true;
        self
    }
    pub(crate) fn on_reset(
        mut self,
        f: impl Fn(&Model<SplitState>, &mut ClientUi) + 'static,
    ) -> Self {
        self.reset = Some(Rc::new(f));
        self
    }
    pub(crate) fn on_resize(
        mut self,
        f: impl Fn(&Model<SplitState>, &mut ClientUi) + 'static,
    ) -> Self {
        self.resized = Some(Rc::new(f));
        self
    }
}

impl Control for Split {
    fn compose(self, _: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let Self {
            id,
            axis,
            state,
            first,
            second,
            overlay,
            reset,
            resized,
        } = self;
        let model = state.read(cx);
        let trailing = second.as_ref().is_some_and(|p| p.preferred.is_some());
        let layout = Place {
            axis,
            actual: model.actual.clone(),
            first: first.range,
            second: second.as_ref().map(|p| p.range.clone()),
            requested: model
                .requested
                .or_else(|| first.preferred.map(|v| (0, v)))
                .or_else(|| second.as_ref()?.preferred.map(|v| (1, v))),
        };
        let group = block()
            .id(id)
            .fill()
            .layout_children(layout)
            .child(block().fill().clip().child(first.content));
        let Some(second) = second else { return group };
        let button = state.clone();
        let reset_resize = resized.clone();
        group
            .child(
                block()
                    .fill()
                    .when(!overlay, |slot| slot.clip())
                    .child(second.content),
            )
            .child(grip(
                "split-grip",
                axis,
                move |_, _, cx| {
                    if let Some(reset) = &reset {
                        reset(&button, cx);
                    }
                    if let Some(resized) = &reset_resize
                        && button.read(cx).requested.is_some()
                    {
                        resized(&button, cx);
                    }
                },
                move |delta, _, cx| {
                    state.update(cx, |state, cx| {
                        let mut actual = state.actual.get();
                        let original = actual.sizes;
                        actual.choose(0, original[0] + delta);
                        if actual.sizes != original {
                            let index = usize::from(trailing);
                            state.set(index, actual.sizes[index], cx);
                        }
                    });
                    if let Some(resized) = &resized {
                        resized(&state, cx);
                    }
                },
            ))
    }
}

struct Place {
    axis: Axis,
    actual: Rc<Cell<Measured>>,
    first: Range<f32>,
    second: Option<Range<f32>>,
    requested: Option<(usize, f32)>,
}

impl Place {
    fn resolve(&self, extent: f32) -> Measured {
        let Some(second) = &self.second else {
            return Measured {
                sizes: [extent, 0.],
                count: 1,
                ..Default::default()
            };
        };
        let fixed = |range: &Range<f32>| range.start == range.end;
        let gap = if fixed(&self.first) && self.first.end == 0. || fixed(second) && second.end == 0.
        {
            0.
        } else {
            1.
        };
        let space = (extent - gap).max(0.);
        let mut low = self.first.start.max(space - second.end).clamp(0., space);
        let mut high = self.first.end.min(space - second.start).clamp(0., space);
        if high < low {
            let preferred = if fixed(second) {
                space - second.start
            } else if fixed(&self.first) {
                self.first.start
            } else {
                space * self.first.start / (self.first.start + second.start).max(1.)
            };
            low = preferred.clamp(0., space);
            high = low;
        }
        let mut m = Measured {
            sizes: [space, 0.],
            count: 2,
            low,
            high,
        };
        let (index, desired) = self.requested.unwrap_or((0, space / 2.));
        m.choose(index, desired);
        m
    }
}

impl Element for Place {
    fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
        let size = limits.min;
        let extent = match self.axis {
            Axis::Horizontal => size.width,
            Axis::Vertical => size.height,
        };
        let rect = |start, span| match self.axis {
            Axis::Horizontal => Rect::new(start, 0., span, size.height),
            Axis::Vertical => Rect::new(0., start, size.width, span),
        };
        let m = self.resolve(extent);
        if children.is_final() {
            self.actual.set(m);
        }
        let [a, b] = m.sizes;
        children.place(0, rect(0., a));
        if m.count == 2 {
            children.place(1, rect(extent - b, b));
            if a > 0. && b > 0. {
                children.place(2, rect(a - (GRIP - 1.) / 2., GRIP));
            }
        }
        size
    }
}

pub(crate) fn grip(
    id: impl Into<ViewKey>,
    axis: Axis,
    reset: impl Fn(Point, &mut Surface, &mut ClientUi) + 'static,
    drag: impl Fn(f32, &mut Surface, &mut ClientUi) + 'static,
) -> Block {
    drag_band(id, axis, reset, drag).prepare(move |b, w, cx| {
        let status: Rc<Cell<GripStatus>> = w.remember("activity");
        let fill = if status.get().active() {
            cx.theme().ring
        } else {
            cx.theme().border
        };
        let rule = match axis {
            Axis::Horizontal => block().fill_height().width(1.),
            Axis::Vertical => block().fill_width().height(1.),
        };
        b.center().child(
            rule.background(fill)
                .pointer_events(fuju::PointerEvents::None),
        )
    })
}

#[derive(Default, Clone, Copy)]
pub(crate) struct GripStatus {
    hovered: bool,
    previous: Option<f32>,
}

impl GripStatus {
    pub(crate) fn held(self) -> bool {
        self.previous.is_some()
    }
    pub(crate) fn active(self) -> bool {
        self.held() || self.hovered
    }
}

#[cfg(preview_backend)]
#[derive(Default)]
pub(crate) struct Resizing(pub bool);

pub(crate) fn drag_band(
    id: impl Into<ViewKey>,
    axis: Axis,
    reset: impl Fn(Point, &mut Surface, &mut ClientUi) + 'static,
    drag: impl Fn(f32, &mut Surface, &mut ClientUi) + 'static,
) -> Block {
    block()
        .id(id)
        .cursor(match axis {
            Axis::Horizontal => Cursor::ResizeColumn,
            Axis::Vertical => Cursor::ResizeRow,
        })
        .prepare(move |b, w, _| {
            let activity: Rc<Cell<GripStatus>> = w.remember("activity");
            let owner = w.current_view();
            b.on_input(false, move |event, info, w, cx| {
                let mut status = activity.get();
                let before = (status.hovered, status.held());
                let now = match axis {
                    Axis::Horizontal => info.position.x,
                    Axis::Vertical => info.position.y,
                };
                match *event {
                    Event::Hover(value) => status.hovered = value,
                    Event::PointerDown {
                        button: Mouse::Primary,
                        ..
                    } => {
                        if info.clicks == 2 {
                            reset(info.position, w, cx);
                        } else {
                            status.previous = Some(now);
                            cx.capture_pointer();
                        }
                        cx.stop_propagation();
                        w.prevent_default();
                    }
                    Event::PointerMove(_) if status.held() => {
                        let last = status.previous.replace(now).unwrap();
                        if last != now {
                            drag(now - last, w, cx);
                        }
                        cx.stop_propagation();
                    }
                    Event::PointerCancel
                    | Event::PointerUp {
                        button: Mouse::Primary,
                        ..
                    } => status.previous = None,
                    _ => return,
                }
                #[cfg(preview_backend)]
                if before.1 != status.held() {
                    cx.set_global(Resizing(status.held()));
                }
                activity.set(status);
                if before != (status.hovered, status.held()) {
                    cx.invalidate(owner);
                }
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frames::Driver;
    struct Pair {
        split: Model<SplitState>,
        sizes: Rc<Cell<(f32, f32)>>,
    }

    impl Component for Pair {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            let first = self.sizes.clone();
            let second = self.sizes.clone();
            Split::new(
                "panes",
                Axis::Horizontal,
                &self.split,
                Pane::new(
                    100.0..400.,
                    block()
                        .fill()
                        .on_layout(move |r, _, _| first.set((r.width, first.get().1))),
                )
                .preferred(200.),
                Some(Pane::new(
                    120.0..f32::MAX,
                    block()
                        .fill()
                        .on_layout(move |r, _, _| second.set((second.get().0, r.width))),
                )),
            )
        }
    }

    #[test]
    fn both_panes_resize_during_a_captured_drag_in_a_stationary_window() {
        let mut test = Driver::new();
        test.with_client(crate::test_client::init);
        let sizes = Rc::new(Cell::default());
        let (_, driver) = test.mount(|_, cx| Pair {
            split: cx.model(|_| SplitState::default()),
            sizes: sizes.clone(),
        });
        driver.resize(Size::new(600., 300.));
        driver.flush();
        assert_eq!(sizes.get(), (200., 399.));
        let keys = fuju::Modifiers::default();
        driver.press(Point::new(200., 150.), Mouse::Primary, keys);
        driver.move_to(Point::new(340., 150.), keys);
        assert_eq!(sizes.get(), (340., 259.));
        driver.move_to(Point::new(760., 150.), keys);
        assert_eq!(sizes.get(), (400., 199.));
        driver.release(Point::new(760., 150.), Mouse::Primary, keys);
        driver.move_to(Point::new(140., 150.), keys);
        assert_eq!(sizes.get(), (400., 199.));
    }
}
