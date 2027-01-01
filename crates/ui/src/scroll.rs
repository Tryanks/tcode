mod autoscroll;
mod edge;
mod sticky;
pub(crate) use autoscroll::MiddleAutoscroll;
pub(crate) use edge::EdgeScroll;
pub(crate) use sticky::{StickyHeader, sticky_header};

use crate::dsl::StyledUiExt as _;
use crate::motion::{Instant, ListScroll};
use crate::scene::{
    Axis, Block, Build as _, Container, Control, Decorate, Input, Interactive, IntoWidget, RowList,
    Scroller, Skin, ViewKey, Widget, block, fraction, list,
};
use crate::session::{ClientUi, Surface};
use crate::widgets::scrollbar::{Scrollbar, TRACK};
use fuju::{Color, Point, PointerEvents, Rect, taffy::prelude::auto};
use std::{ops::Range, panic::Location, rc::Rc};

pub(crate) trait ScrollPort: 'static {
    fn viewport(&self) -> Rect;
    fn position(&self) -> Point;
    fn limit(&self) -> Point;
    fn scroll(&self, to: Point);
    fn drag(&self, _active: bool) {}
}

impl ScrollPort for Scroller {
    fn viewport(&self) -> Rect {
        self.bounds()
    }
    fn position(&self) -> Point {
        self.offset()
    }
    fn limit(&self) -> Point {
        self.max_offset()
    }
    fn scroll(&self, to: Point) {
        self.set_offset(to);
    }
}
impl ScrollPort for RowList {
    fn viewport(&self) -> Rect {
        self.viewport()
    }
    fn position(&self) -> Point {
        Point::new(0., self.offset())
    }
    fn limit(&self) -> Point {
        Point::new(0., self.limit())
    }
    fn scroll(&self, to: Point) {
        self.set_offset(to.y);
    }
    fn drag(&self, active: bool) {
        self.set_dragging(active);
    }
}

pub(crate) trait ScrollableElement: Interactive + Decorate + Container + IntoWidget {
    #[track_caller]
    fn overflow_y_scrollbar(self) -> Scrollable<Self> {
        Scrollable::new(self)
    }

    #[track_caller]
    fn overflow_y_scroll_area(self) -> ScrollArea<Self> {
        ScrollArea::new(self, Axis::Vertical)
    }

    #[track_caller]
    fn overflow_x_scroll_area(self) -> ScrollArea<Self> {
        ScrollArea::new(self, Axis::Horizontal)
    }
}

pub(crate) fn page_viewport<H: ScrollPort + Clone>(
    id: impl Into<ViewKey>,
    handle: &H,
    element: impl IntoWidget,
) -> Widget {
    let id = id.into();
    let handle = handle.clone();
    let element = element.widget();
    Widget::build(move |window, cx| {
        let pull = window.remember::<Rc<std::cell::Cell<f32>>>(id.clone());
        let amount = pull.get();
        let offset = crate::motion::owned::spring(
            (id.clone(), "bounce"),
            amount,
            crate::motion::owned::Spring::new(crate::motion::KEYSTROKE),
            window,
            cx,
        );
        if amount != 0. {
            pull.set(if amount.abs() < 0.5 { 0. } else { amount * 0.8 });
            window.request_animation_frame();
        }
        let owner = window.current_view();
        block()
            .id(id)
            .fill()
            .clip()
            .child(element.positioned(move |at, _, _| at.translate(Point::new(0., offset))))
            .on_wheel(move |wheel, _, cx| {
                if cx.reduce_motion()
                    || wheel.source != fuju::ScrollSource::Trackpad
                    || wheel.delta.y.abs() <= wheel.delta.x.abs()
                {
                    return;
                }
                let y = handle.position().y;
                if y <= 0. && wheel.delta.y < 0. || y >= handle.limit().y && wheel.delta.y > 0. {
                    let bound = (handle.viewport().height * 0.16).min(72.);
                    pull.set((pull.get() - wheel.delta.y * 0.42).clamp(-bound, bound));
                    cx.redraw(owner);
                    cx.stop_propagation();
                }
            })
            .widget()
    })
}

pub(crate) struct Scrollable<E: Interactive + Decorate + Container + IntoWidget> {
    id: ViewKey,
    element: E,
}

impl<E> Scrollable<E>
where
    E: Interactive + Decorate + Container + IntoWidget,
{
    #[track_caller]
    fn new(element: E) -> Self {
        Self {
            id: caller_id(),
            element,
        }
    }
}

impl<E> Decorate for Scrollable<E>
where
    E: Interactive + Decorate + Container + IntoWidget,
{
    fn style(&mut self) -> &mut Skin {
        self.element.style()
    }
}

impl<E> Container for Scrollable<E>
where
    E: Interactive + Decorate + Container + IntoWidget,
{
    fn children_mut(&mut self) -> &mut Vec<crate::scene::Widget> {
        self.element.children_mut()
    }
}

impl<E> Interactive for Scrollable<E>
where
    E: Interactive + Decorate + Container + IntoWidget,
{
    fn input(&mut self) -> &mut Input {
        self.element.input()
    }
}

impl<E> Control for Scrollable<E>
where
    E: Interactive + Decorate + Container + IntoWidget + 'static,
{
    fn compose(mut self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let scroll_handle = window
            .local(self.id.clone(), cx, |_, _| Scroller::default())
            .read(cx)
            .clone();
        let root_style = root_style_from(self.element.style());
        let content = self
            .element
            .id((self.id.clone(), "content"))
            .fixed()
            .layout(|s| s.size.height = auto())
            .min_height(crate::scene::fraction(1.));
        let scroll_area = block()
            .id((self.id.clone(), "area"))
            .fill()
            .vertical()
            .track_scroll(&scroll_handle)
            .overflow_y_scroll()
            .child(content);
        crate::kids!(
            block().id(self.id.clone()).fill().refine_style(&root_style),
            scroll_area,
            ScrollbarLayer {
                id: (self.id, "scrollbar").into(),
                scroll_handle: Rc::new(scroll_handle),
            }
        )
    }
}

impl ScrollableElement for Block {}
pub(crate) struct ScrollArea<E: Interactive + Decorate + Container + IntoWidget> {
    id: ViewKey,
    axis: Axis,
    element: E,
    handle: Option<Scroller>,
    wheel_sideways: bool,
    edge_fades: Option<(Color, f32)>,
    sideways_bar: bool,
}

impl<E> ScrollArea<E>
where
    E: Interactive + Decorate + Container + IntoWidget,
{
    #[track_caller]
    fn new(mut element: E, axis: Axis) -> Self {
        let fallback = caller_id();
        Self {
            id: element.input().id.clone().unwrap_or(fallback),
            axis,
            element,
            handle: None,
            wheel_sideways: false,
            edge_fades: None,
            sideways_bar: false,
        }
    }

    crate::builders!(flag => pub(crate) sideways_bar);

    pub(crate) fn wheel_sideways(mut self) -> Self {
        self.wheel_sideways = true;
        self
    }

    pub(crate) fn edge_fades(mut self, surface: Color, radius: f32) -> Self {
        self.edge_fades = Some((surface, radius));
        self
    }

    pub(crate) fn track_scroll(mut self, handle: &Scroller) -> Self {
        self.handle = Some(handle.clone());
        self
    }
}

impl<E> Decorate for ScrollArea<E>
where
    E: Interactive + Decorate + Container + IntoWidget,
{
    fn style(&mut self) -> &mut Skin {
        self.element.style()
    }
}

impl<E> Container for ScrollArea<E>
where
    E: Interactive + Decorate + Container + IntoWidget,
{
    fn children_mut(&mut self) -> &mut Vec<crate::scene::Widget> {
        self.element.children_mut()
    }
}

impl<E> Interactive for ScrollArea<E>
where
    E: Interactive + Decorate + Container + IntoWidget,
{
    fn input(&mut self) -> &mut Input {
        self.element.input()
    }
}

impl<E> Control for ScrollArea<E>
where
    E: Interactive + Decorate + Container + IntoWidget + 'static,
{
    fn compose(mut self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let scroll_handle = self.handle.take().unwrap_or_else(|| {
            window
                .local((self.id.clone(), "scroll"), cx, |_, _| Scroller::default())
                .read(cx)
                .clone()
        });
        let root_style = root_style_from(self.element.style());
        let bounded = self.element.style().props.layout.max_size.height != auto();
        let handle = scroll_handle.clone();
        let viewport = self
            .element
            .id(self.id.clone())
            .track_scroll(&scroll_handle);
        let viewport = match self.axis {
            Axis::Horizontal => viewport.overflow_x_scroll().when(self.wheel_sideways, |v| {
                v.on_wheel(move |wheel, _, cx| {
                    if wheel.delta.x != 0.
                        || wheel.delta.y == 0.
                        || wheel.source != fuju::ScrollSource::Wheel
                    {
                        return;
                    }
                    let x = handle.offset().x;
                    let next = (x + wheel.delta.y).clamp(0., handle.max_offset().x);
                    if next != x {
                        handle.set_offset(Point::new(next, 0.));
                        cx.stop_propagation();
                    }
                })
            }),
            Axis::Vertical => viewport
                .when(!bounded, |v| v.max_height(fraction(1.)))
                .overflow_y_scroll(),
        };
        block()
            .refine_style(&root_style)
            .child(viewport)
            .child(
                self.edge_fades
                    .map(|(color, radius)| edge_fades(&scroll_handle, color, radius)),
            )
            .when(self.sideways_bar, |root| {
                root.child(Scrollbar::horizontal(&scroll_handle).id((self.id, "scrollbar")))
            })
    }
}

pub(crate) struct SidewaysBarRoom {
    pub(crate) content_width: f32,
}

impl fuju::Element for SidewaysBarRoom {
    fn measure(&mut self, limits: fuju::Limits, _: &dyn fuju::TextSystem) -> fuju::Size {
        let width = limits.max.width;
        limits.constrain(fuju::Size::new(
            if width.is_finite() { width } else { 0. },
            if width < self.content_width {
                TRACK
            } else {
                0.
            },
        ))
    }
}
impl Control for SidewaysBarRoom {
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        block().fill_width().fixed().element(self)
    }
}

fn edge_fades(handle: &Scroller, surface: Color, radius: f32) -> impl IntoWidget {
    let edge = |direction| {
        block()
            .absolute()
            .top(0.)
            .bottom(0.)
            .width(24.)
            .max_width(fraction(0.5))
            .gradient(direction, surface, surface.opacity(0.))
    };
    block()
        .fill_abs()
        .pointer_events(PointerEvents::None)
        .clip()
        .round(radius)
        .when(handle.offset().x > 0., |layer| {
            layer.child(edge(90.).left(0.))
        })
        .when(handle.offset().x < handle.max_offset().x, |layer| {
            layer.child(edge(270.).right(0.))
        })
}

type RenderRows = Box<dyn Fn(Range<usize>, &mut Surface, &mut ClientUi) -> Vec<Widget>>;
type RenderRow = Box<dyn FnMut(usize, &mut Surface, &mut ClientUi) -> Widget>;

enum Rows {
    Uniform { render: RenderRows, measure: usize },
    Measured(RenderRow),
}

pub(crate) struct VirtualList {
    id: ViewKey,
    count: usize,
    rows: Rows,
    style: Skin,
    scrollbar: bool,
    reveal: Option<usize>,
    keyed: Option<Keyed>,
    measure_all: bool,
    page: bool,
}

struct Keyed {
    keys: Rc<[u64]>,
    duration: std::time::Duration,
    leaving: LeavingRow,
    live: bool,
}

type LeavingRow = Box<dyn FnMut(u64, &mut Surface, &mut ClientUi) -> Option<Widget>>;

pub(crate) struct LeftRows<T> {
    drawn: std::collections::HashMap<u64, T>,
    left: std::collections::HashMap<u64, (T, Instant)>,
    duration: std::time::Duration,
}

impl<T: Clone> LeftRows<T> {
    pub(crate) fn over(duration: std::time::Duration) -> Self {
        Self {
            drawn: Default::default(),
            left: Default::default(),
            duration,
        }
    }

    pub(crate) fn update(&mut self, rows: impl IntoIterator<Item = (u64, T)>, cx: &ClientUi) {
        let now = cx.clock().now();
        let drawn: std::collections::HashMap<u64, T> = rows.into_iter().collect();
        for (key, value) in self.drawn.drain() {
            if !drawn.contains_key(&key) {
                self.left.insert(key, (value, now));
            }
        }
        let keep = self.duration * 2;
        self.left.retain(|key, (_, at)| {
            !drawn.contains_key(key) && now.saturating_duration_since(*at) <= keep
        });
        self.drawn = drawn;
    }

    pub(crate) fn get(&self, key: u64) -> Option<&T> {
        self.left.get(&key).map(|(value, _)| value)
    }
}

pub(crate) fn row_key(name: impl std::hash::Hash) -> u64 {
    crate::hash_key(&name)
}

struct RowsMotion {
    keys: Option<Rc<[u64]>>,
    rows: crate::motion::list_rows::ListRows<(), u64>,
    flip: crate::motion::ListFlip,
}

impl VirtualList {
    pub(crate) fn uniform<R: IntoWidget>(
        id: impl Into<ViewKey>,
        count: usize,
        render: impl Fn(Range<usize>, &mut Surface, &mut ClientUi) -> Vec<R> + 'static,
    ) -> Self {
        Self::new(
            id,
            count,
            Rows::Uniform {
                render: Box::new(move |range, window, cx| {
                    render(range, window, cx)
                        .into_iter()
                        .map(|row| block().single_line().child(row).widget())
                        .collect()
                }),
                measure: 0,
            },
        )
    }

    pub(crate) fn measured<R: IntoWidget>(
        id: impl Into<ViewKey>,
        count: usize,
        mut render: impl FnMut(usize, &mut Surface, &mut ClientUi) -> R + 'static,
    ) -> Self {
        Self::new(
            id,
            count,
            Rows::Measured(Box::new(move |index, window, cx| {
                render(index, window, cx).widget()
            })),
        )
    }

    fn new(id: impl Into<ViewKey>, count: usize, rows: Rows) -> Self {
        Self {
            id: id.into(),
            count,
            rows,
            style: Skin::default(),
            scrollbar: false,
            reveal: None,
            keyed: None,
            measure_all: false,
            page: false,
        }
    }

    pub(crate) fn keyed<E: IntoWidget + 'static>(
        mut self,
        keys: impl Into<Rc<[u64]>>,
        duration: std::time::Duration,
        mut leaving: impl FnMut(u64, &mut Surface, &mut ClientUi) -> Option<E> + 'static,
    ) -> Self {
        self.keyed = Some(Keyed {
            keys: keys.into(),
            duration,
            leaving: Box::new(move |key, window, cx| {
                leaving(key, window, cx).map(IntoWidget::widget)
            }),
            live: false,
        });
        self
    }

    pub(crate) fn keyed_live<E: IntoWidget + 'static>(
        mut self,
        keys: impl Into<Rc<[u64]>>,
        duration: std::time::Duration,
        leaving: impl FnMut(u64, &mut Surface, &mut ClientUi) -> Option<E> + 'static,
    ) -> Self {
        self = self.keyed(keys, duration, leaving);
        if let Some(keyed) = &mut self.keyed {
            keyed.live = true;
        }
        self
    }

    crate::builders!(flag => pub(crate) measure_all, pub(crate) page, pub(crate) scrollbar);
    crate::builders!(val => pub(crate) reveal(Option<usize>));

    pub(crate) fn width_from_row(mut self, index: usize) -> Self {
        if let Rows::Uniform { measure, .. } = &mut self.rows {
            *measure = index;
        }
        self
    }
}

crate::impl_styled!(VirtualList => style);

impl Control for VirtualList {
    fn compose(mut self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let root_style = root_style_from(&self.style);
        let revealed = window.local((self.id.clone(), "revealed"), cx, |_, _| None);
        let mut last_revealed = *revealed.read(cx);
        let count = self.count;
        let overscan = window.viewport_size().height;
        let state = window
            .local((self.id.clone(), "list"), cx, move |_, _| {
                RowList::new(count, overscan)
            })
            .read(cx)
            .clone();
        let glide = window
            .local((self.id.clone(), "glide"), cx, |_, _| ListScroll::default())
            .read(cx)
            .clone();
        let mut probe = None;
        let mut render: RenderRow = match self.rows {
            Rows::Uniform { render, measure } => {
                if measure < count && measure > 0 {
                    probe = Some(
                        block()
                            .height(0.)
                            .clip()
                            .invisible()
                            .pointer_events(PointerEvents::None)
                            .children(render(measure..measure + 1, window, cx)),
                    );
                }
                Box::new(move |ix, w, cx| {
                    render(ix..ix + 1, w, cx)
                        .into_iter()
                        .next()
                        .unwrap_or_else(crate::empty)
                })
            }
            Rows::Measured(render) => render,
        };
        let motion = self.keyed.take().map(|keyed| {
            let duration = keyed.duration;
            let live = keyed.live;
            let motion = window
                .local((self.id.clone(), "rows"), cx, move |_, _| {
                    Rc::new(std::cell::RefCell::new(RowsMotion {
                        keys: None,
                        rows: crate::motion::list_rows::ListRows::over(duration),
                        flip: crate::motion::ListFlip::default(),
                    }))
                })
                .read(cx)
                .clone();
            let mut rows = motion.borrow_mut();
            let new = keyed.keys.clone();
            if let Some(old) = rows.keys.clone()
                && old != new
                && !old.is_empty()
            {
                rows.flip
                    .replace(&state, |index| old.get(index).copied(), &new, window);
                rows.rows
                    .replace(&old, &new, |_, _| Some(()), |index| Some(old[index]), cx);
                if live {
                    splice_rows(&state, &old, &new);
                } else if state.len() == count {
                    state.reset(count);
                }
            }
            rows.keys = Some(new.clone());
            rows.rows.settle_list(&state, &new, window, cx);
            drop(rows);
            (motion, new, keyed.leaving)
        });

        if state.len() != count {
            glide.cancel();
            state.reset(count);
            last_revealed = None;
        }
        if let Some(index) = reveal_next(self.reveal, count, last_revealed) {
            glide.reveal(&state, index, cx);
        }
        let reveal = self.reveal.or(last_revealed);
        revealed.update(cx, |revealed, _| *revealed = reveal);
        glide.step(&state, window, cx);
        let mut motion = motion;
        let render = move |index, window: &mut Surface, cx: &mut ClientUi| {
            let row = render(index, window, cx);
            let row = match &mut motion {
                Some((motion, keys, leaving)) => match keys.get(index).copied() {
                    Some(key) => {
                        let around = motion.borrow().rows.around(key, cx);
                        let mut left: std::collections::HashMap<u64, Widget> = around
                            .above
                            .iter()
                            .chain(&around.below)
                            .filter_map(|(key, _, _)| {
                                leaving(*key, window, cx).map(|row| (*key, row))
                            })
                            .collect();
                        let row = around.draw(
                            "virtual-row",
                            key,
                            crate::motion::list_rows::Glide::Rest,
                            row,
                            |key, _| {
                                left.remove(key)
                                    .unwrap_or_else(|| crate::scene::block().widget())
                            },
                            window,
                        );
                        motion.borrow().flip.row(index, ("virtual-row", key), row)
                    }
                    None => row,
                },
                None => row,
            };
            block().fill_width().child(row).widget()
        };
        let auto_height = root_style.props.layout.size.height == auto()
            && root_style.props.layout.flex_grow == 0.;
        let mut viewport = list(state.clone(), render)
            .min_height(0.)
            .refine_style(&self.style);
        if self.measure_all || auto_height {
            viewport = viewport.height(state.extent());
        }
        let viewport = if self.page {
            page_viewport((self.id.clone(), "page"), &state, viewport)
        } else {
            viewport.widget()
        };
        block()
            .id((self.id.clone(), "area"))
            .vertical()
            .refine_style(&root_style)
            .child(probe)
            .child(viewport)
            .when(self.scrollbar, |area| {
                area.child(ScrollbarLayer {
                    id: (self.id, "bar").into(),
                    scroll_handle: Rc::new(state),
                })
            })
    }
}

fn splice_rows(list: &RowList, old: &[u64], new: &[u64]) {
    use std::collections::HashSet;
    let stays: HashSet<u64> = new.iter().copied().collect();
    let stood: HashSet<u64> = old.iter().copied().collect();
    for index in (0..old.len()).rev() {
        if !stays.contains(&old[index]) {
            list.splice(index..index + 1, 0);
        }
    }
    for (index, key) in new.iter().enumerate() {
        if !stood.contains(key) {
            list.splice(index..index, 1);
        }
    }
    let kept = |keys: &[u64], of: &HashSet<u64>| -> Vec<u64> {
        keys.iter()
            .copied()
            .filter(|key| of.contains(key))
            .collect()
    };
    if kept(old, &stays) != kept(new, &stood) {
        list.remeasure();
    }
}

fn reveal_next(request: Option<usize>, count: usize, last: Option<usize>) -> Option<usize> {
    request.filter(|index| *index < count && last != Some(*index))
}

struct ScrollbarLayer<H: ScrollPort + Clone> {
    id: ViewKey,
    scroll_handle: Rc<H>,
}

impl<H> Control for ScrollbarLayer<H>
where
    H: ScrollPort + Clone + 'static,
{
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        block()
            .fill_abs()
            .pointer_events(PointerEvents::Children)
            .child(
                Scrollbar::vertical(self.scroll_handle.as_ref())
                    .id(self.id)
                    .viewport_from_layout(),
            )
    }
}

#[track_caller]
pub(crate) fn caller_id() -> ViewKey {
    let at = Location::caller();
    (at.file(), (at.line(), at.column())).into()
}

fn root_style_from(style: &Skin) -> Skin {
    let layout = &style.props.layout;
    Skin::default().layout(|root| {
        root.size = layout.size;
        root.min_size = layout.min_size;
        root.max_size = layout.max_size;
        root.flex_grow = layout.flex_grow;
        root.flex_shrink = layout.flex_shrink;
        root.flex_basis = layout.flex_basis;
        root.align_self = layout.align_self;
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Component;
    use crate::session::ModelCx;
    use crate::test_frames::Driver;

    struct Live(Vec<u64>);

    impl Component for Live {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            let keys = self.0.clone();
            let row = |key: u64| {
                block()
                    .test_id(move || format!("live-{key}"))
                    .height(20.)
                    .fixed()
                    .widget()
            };
            block().width(200.).height(600.).child(
                block().test_id(|| "live".into()).child(
                    VirtualList::measured("live-list", keys.len(), move |index, _, _| {
                        row(keys[index])
                    })
                    .keyed_live(self.0.clone(), crate::motion::KEYSTROKE, |_, _, _| {
                        None::<Widget>
                    })
                    .measure_all()
                    .fill_width()
                    .max_height(100.),
                ),
            )
        }
    }

    #[test]
    fn a_live_list_keeps_the_readers_place_as_its_rows_change() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        let (view, cx) = cx.mount(|_, _| Live((0..40).collect()));
        crate::test_frames::draw_settled(cx);
        let viewport = cx.bounds("live").unwrap();
        cx.event(fuju::Event::Scroll {
            position: viewport.center(),
            delta: fuju::Point::new(0., 300.),
        });
        crate::test_frames::draw_settled(cx);
        let read = cx.bounds("live-16").expect("the row read is in view");
        assert!(viewport.contains(read.center()), "{read:?} in {viewport:?}");

        view.update(cx, |view, cx| {
            view.0.retain(|key| ![3, 7].contains(key));
            view.0.insert(0, 100);
            view.0.insert(30, 101);
            cx.changed();
        });
        crate::test_frames::draw_settled(cx);
        let now = cx.bounds("live-16").expect("the row read is still drawn");
        assert!(
            viewport.contains(now.center()),
            "the row read stays in view: {now:?} in {viewport:?}"
        );
    }
}
