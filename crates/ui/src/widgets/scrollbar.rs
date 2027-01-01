use crate::ui_prelude::*;
use crate::{
    motion::{
        Instant, KEYSTROKE,
        owned::{Clock, Owned},
    },
    scene::{Axis, Control},
    scroll::ScrollPort,
};
use fuju::{Button as MouseButton, Event, Point, PointerEvents, Rect, Touch};
use std::{cell::Cell, rc::Rc, time::Duration};

pub(crate) const TRACK: f32 = 16.;
const MIN_THUMB: f32 = 48.;
const IDLE: Duration = Duration::from_millis(900);

pub(crate) struct Scrollbar {
    id: ViewKey,
    port: Rc<dyn ScrollPort>,
    axis: Axis,
    owner: Option<Owned>,
    layout: bool,
}

impl Scrollbar {
    #[track_caller]
    pub(crate) fn vertical<H: ScrollPort + Clone>(handle: &H) -> Self {
        Self {
            id: crate::scroll::caller_id(),
            port: Rc::new(handle.clone()),
            axis: Axis::Vertical,
            owner: None,
            layout: false,
        }
    }
    pub(crate) fn horizontal<H: ScrollPort + Clone>(handle: &H) -> Self {
        Self {
            axis: Axis::Horizontal,
            ..Self::vertical(handle)
        }
    }
    pub(crate) fn id(mut self, id: impl Into<ViewKey>) -> Self {
        self.id = id.into();
        self
    }
    pub(crate) fn motion(mut self, owner: &Owned) -> Self {
        self.owner = Some(owner.clone());
        self
    }
    pub(crate) fn viewport_from_layout(mut self) -> Self {
        self.layout = true;
        self
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    bounds: Rect,
    position: Option<(fuju::Size, f32)>,
    last: Option<Instant>,
    timer: bool,
    hover: bool,
    grab: Option<f32>,
}

#[derive(Clone, Copy)]
struct Rail {
    start: f32,
    travel: f32,
    length: f32,
    limit: f32,
}

impl Rail {
    fn new(track: f32, viewport: f32, limit: f32, offset: f32) -> Self {
        let outer = (viewport / (limit + viewport) * track)
            .max(MIN_THUMB)
            .min(track);
        let travel = track - outer;
        Self {
            start: 4. + offset / limit * travel,
            travel,
            length: (outer - 8.).max(0.),
            limit,
        }
    }
    fn pick(&self, at: f32) -> f32 {
        let grab = at - self.start;
        if (0.0..=self.length).contains(&grab) {
            grab
        } else {
            self.length * 0.5
        }
    }
    fn target(&self, at: f32, grab: f32) -> f32 {
        self.limit * ((at - 4. - grab) / self.travel.max(1.)).clamp(0., 1.)
    }
}

impl Control for Scrollbar {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let axis = self.axis;
        let vertical = axis == Axis::Vertical;
        let along = move |point: Point| if vertical { point.y } else { point.x };
        let span = move |bounds: Rect| {
            if vertical {
                bounds.height
            } else {
                bounds.width
            }
        };
        let owner = window.current_projection().clone();
        let clock = Clock::from(self.owner.as_ref());
        let state: Rc<Cell<State>> = clock.keep((self.id.clone(), "state"), window, cx);
        let port = self.port;
        let mut current = state.get();
        let bounds = port.viewport();
        let viewport = span(bounds);
        let limit = along(port.limit());
        let offset = along(port.position());
        let now = cx.clock().now();
        if current
            .position
            .replace((bounds.size(), offset))
            .is_some_and(|(size, before)| size == bounds.size() && before != offset)
        {
            current.last = Some(now);
        }
        let idle = current.last.map(|last| now.saturating_duration_since(last));
        let active = current.grab.is_some() || current.hover;
        let shown = (!vertical || active || idle.is_some_and(|age| age < IDLE)) && limit > 0.;
        if let Some(age) = idle
            && age < IDLE
            && !current.timer
        {
            current.timer = true;
            let wait = cx.clock().sleep(IDLE - age);
            let saved = Rc::downgrade(&state);
            let owner = owner.clone();
            cx.spawn(async move |cx| {
                wait.await;
                if let Some(state) = saved.upgrade() {
                    state.set(State {
                        timer: false,
                        ..state.get()
                    });
                    cx.update(|cx| owner.redraw(cx));
                }
            })
            .detach();
        }
        state.set(current);
        let opacity = clock.follow(
            (self.id.clone(), "alpha"),
            if shown { 1. } else { 0. },
            KEYSTROKE,
            window,
            cx,
        );
        let width = clock.follow(
            (self.id.clone(), "thickness"),
            if active { 8. } else { 6. },
            KEYSTROKE,
            window,
            cx,
        );
        let theme = cx.theme();
        let ink = if active {
            theme.scrollbar_thumb_hover
        } else {
            theme.scrollbar_thumb
        };
        let surface = theme.scrollbar;
        let radius = if theme.tokens.radius.md == 0. {
            0.
        } else {
            width / 2.
        };
        let track = if self.layout || !current.bounds.is_empty() {
            span(current.bounds)
        } else {
            viewport
        };
        let rail = Rail::new(track, viewport, limit.max(1.), offset);
        let measure = state.clone();
        let layout = owner.clone();
        let bar = block()
            .id(self.id)
            .absolute()
            .map_view(|v| {
                if vertical {
                    v.top(0.).bottom(0.).right(0.).width(TRACK)
                } else {
                    v.left(0.).right(0.).bottom(0.).height(TRACK)
                }
            })
            .on_layout(move |bounds, _, cx| {
                if measure.get().bounds != bounds {
                    measure.set(State {
                        bounds,
                        ..measure.get()
                    });
                    layout.redraw(cx);
                }
            });
        if limit <= 0. || viewport <= 0. {
            return bar.pointer_events(PointerEvents::None);
        }
        let thumb = block()
            .absolute()
            .pointer_events(PointerEvents::None)
            .map_view(|v| {
                if vertical {
                    v.top(rail.start)
                        .left((TRACK - width) * 0.5)
                        .width(width)
                        .height(rail.length)
                } else {
                    v.left(rail.start)
                        .top((TRACK - width) * 0.5)
                        .width(rail.length)
                        .height(width)
                }
            })
            .background(ink.opacity(opacity))
            .round(radius);
        let scroll = port.clone();
        bar.background(surface.opacity(if active { opacity } else { 0. }))
            .child(thumb)
            .on_wheel(move |wheel, _, cx| {
                scroll.scroll(scroll.position() + wheel.delta);
                cx.stop_propagation();
            })
            .on_input(false, move |event, info, window, cx| {
                let mut current = state.get();
                let at = along(info.position) - along(info.bounds.origin());
                let mut move_to = false;
                match event {
                    Event::Hover(active) => current.hover = *active,
                    Event::PointerDown {
                        button: MouseButton::Primary,
                        ..
                    }
                    | Event::Touch {
                        phase: Touch::Start,
                        ..
                    } => {
                        current.grab = Some(rail.pick(at));
                        port.drag(true);
                        window.prevent_default();
                        cx.capture_pointer();
                        move_to = true;
                    }
                    Event::PointerMove(_)
                    | Event::Touch {
                        phase: Touch::Move, ..
                    } if current.grab.is_some() => move_to = true,
                    Event::PointerUp {
                        button: MouseButton::Primary,
                        ..
                    }
                    | Event::PointerCancel
                    | Event::Touch {
                        phase: Touch::End | Touch::Cancel,
                        ..
                    } if current.grab.is_some() => {
                        current.grab = None;
                        port.drag(false);
                    }
                    _ => return,
                }
                if move_to && let Some(grab) = current.grab {
                    let mut p = port.position();
                    if vertical {
                        p.y = rail.target(at, grab);
                    } else {
                        p.x = rail.target(at, grab);
                    }
                    port.scroll(p);
                }
                current.last = Some(cx.clock().now());
                state.set(current);
                owner.redraw(cx);
                if !matches!(event, Event::Hover(_)) {
                    cx.stop_propagation();
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scrolling_shows_the_thumb_across_reparenting_but_resizing_at_the_end_does_not() {
        use crate::scene::Scroller;
        use crate::test_frames::{Driver, draw_settled};

        #[derive(Default)]
        struct Page {
            scroll: Scroller,
            motion: Owned,
            lifted: bool,
        }

        impl Component for Page {
            fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
                let thumb = Scrollbar::vertical(&self.scroll).motion(&self.motion);
                block()
                    .fill()
                    .child(
                        vstack()
                            .fill()
                            .track_scroll(&self.scroll)
                            .overflow_y_scroll()
                            .child(block().fixed().height(2400.)),
                    )
                    .child(if self.lifted {
                        block().absolute().inset(0.).child(thumb).widget()
                    } else {
                        thumb.widget()
                    })
            }
        }

        let cx = &mut Driver::new();
        cx.with_client(crate::test_client::init);
        let (page, cx) = cx.mount(|_, _| Page::default());
        cx.set_reduce_motion(true);
        cx.resize(fuju::Size::new(320., 400.));
        draw_settled(cx);
        let ink = cx.update(|_, cx| cx.theme().scrollbar_thumb);
        let visible = |cx: &mut Driver| {
            draw_settled(cx);
            cx.scene()
                .items
                .into_iter()
                .any(|item| matches!(item.paint, fuju::Paint::Quad {color, ..} if color == ink))
        };
        let center = Point::new(100., 100.);
        cx.wheel(center, Point::new(0., 3000.), None);
        assert!(visible(cx));
        page.update(cx, |p, cx| {
            p.lifted = true;
            cx.changed();
        });
        assert!(visible(cx));
        cx.advance(Duration::from_secs(2));
        assert!(!visible(cx));
        let before = page.read_with(cx, |p, _| p.scroll.position());
        cx.resize(fuju::Size::new(320., 600.));
        assert!(!visible(cx), "the thumb must stay hidden after a resize");
        assert!(page.read_with(cx, |p, _| p.scroll.position().y < before.y));
    }

    #[test]
    fn a_thumb_with_minimum_length_reaches_both_edges_without_jumping() {
        let rail = Rail::new(500., 500., 9000., 4500.);
        let grab = rail.pick(rail.start + 6.);
        assert_eq!(grab, 6.);
        assert_eq!(rail.target(rail.start + grab, grab), 4500.);
        assert_eq!(rail.target(-1., grab), 0.);
        assert_eq!(rail.target(510., grab), 9000.);
    }
}
