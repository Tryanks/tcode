mod autoscroll;
pub(crate) mod gesture;
mod mask;
mod reveal;
mod sticky;

pub(crate) use autoscroll::{AutoscrollTarget, MiddleAutoscroll, report_room};
pub(crate) use gesture::{recorder as gesture_recorder, still_surface, watch};
pub(crate) use mask::AreaMask;
pub(crate) use sticky::{StickyHeader, sticky_header};

use crate::dsl::StyledUiExt as _;
use std::{ops::Range, panic::Location, rc::Rc};

use crate::motion::Instant;
use crate::motion::{ListScroll, ScrollTarget};
use crate::widgets::scrollbar::{Scrollbar, TRACK};

use gpui::{
    AnyElement, App, AvailableSpace, Axis, Bounds, Div, Element, ElementId, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, ListAlignment, ListOffset,
    ListSizingBehavior, ListState, ParentElement, Pixels, Refineable as _, RenderOnce,
    ScrollHandle, ScrollStrategy, Stateful, StatefulInteractiveElement, Style, StyleRefinement,
    Styled, UniformListScrollHandle, Window, canvas, div, list, prelude::FluentBuilder as _, px,
    relative, size, uniform_list,
};
use gpui_base::{InteractiveElementExt as _, ScrollBounce, ScrollbarHandle, StyledExt as _};

pub(crate) trait ScrollableElement:
    InteractiveElement + Styled + ParentElement + Element
{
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

#[track_caller]
pub(crate) fn page_viewport<H: ScrollbarHandle + Clone + 'static>(
    id: impl Into<ElementId>,
    handle: &H,
    element: impl IntoElement,
) -> impl IntoElement {
    let id = id.into();
    let element = reveal::reveals((id.clone(), "reveals"), handle, element);
    report_room(handle, ScrollBounce::new(id, handle, element)).page()
}

const TAIL_ESCAPE: Pixels = px(2.);
const FITTING_ROOM: Pixels = px(0.005);

#[derive(Clone)]
pub(crate) struct FollowedList {
    list: ListState,
    rise: Rc<std::cell::Cell<Pixels>>,
}

impl FollowedList {
    pub(crate) fn new(list: &ListState) -> Self {
        Self {
            list: list.clone(),
            rise: Rc::default(),
        }
    }

    fn fits(&self) -> bool {
        self.list.max_offset_for_scrollbar().y <= px(0.)
    }
}

impl ScrollbarHandle for FollowedList {
    fn viewport_bounds(&self) -> gpui::Bounds<Pixels> {
        ScrollbarHandle::viewport_bounds(&self.list)
    }

    fn offset(&self) -> gpui::Point<Pixels> {
        ScrollbarHandle::offset(&self.list)
    }

    fn set_offset(&self, mut offset: gpui::Point<Pixels>) {
        if self.fits() {
            return;
        }
        if !self.list.is_following_tail() {
            self.rise.set(px(0.));
            self.list.set_offset_from_scrollbar(offset);
            return;
        }
        let end = -self.list.max_offset_for_scrollbar().y;
        let rise = offset.y - self.list.scroll_px_offset_for_scrollbar().y.max(end);
        if rise > px(0.) {
            let rise = self.rise.get() + rise;
            if rise < TAIL_ESCAPE {
                self.rise.set(rise);
                return;
            }
            offset.y = end + rise;
        }
        self.rise.set(px(0.));
        self.list.set_offset_from_scrollbar(offset);
    }

    fn content_size(&self) -> gpui::Size<Pixels> {
        let mut size = ScrollbarHandle::content_size(&self.list);
        if self.fits() {
            size.height += FITTING_ROOM;
        }
        size
    }

    fn start_drag(&self) {
        ScrollbarHandle::start_drag(&self.list);
    }

    fn end_drag(&self) {
        ScrollbarHandle::end_drag(&self.list);
    }
}

#[derive(IntoElement)]
pub(crate) struct Scrollable<E: InteractiveElement + Styled + ParentElement + Element> {
    id: ElementId,
    element: E,
}

impl<E> Scrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    #[track_caller]
    fn new(element: E) -> Self {
        Self {
            id: caller_id(),
            element,
        }
    }
}

impl<E> Styled for Scrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}

impl<E> ParentElement for Scrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
        self.element.extend(elements);
    }
}

impl<E> InteractiveElement for Scrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.element.interactivity()
    }
}

impl<E> RenderOnce for Scrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element + 'static,
{
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll_handle = window
            .use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::default())
            .read(cx)
            .clone();
        let root_style = root_style_from(self.element.style());
        let content = self
            .element
            .id((self.id.clone(), "content"))
            .flex_none()
            .h_auto()
            .min_h_full();
        let scroll_area = div()
            .id((self.id.clone(), "area"))
            .size_full()
            .flex()
            .flex_col()
            .track_scroll(&scroll_handle)
            .overflow_y_scroll()
            .lock_scroll_axis()
            .child(content);
        let scroll_area =
            reveal::reveals((self.id.clone(), "reveals"), &scroll_handle, scroll_area);

        crate::kids!(
            div()
                .id(self.id.clone())
                .size_full()
                .refine_style(&root_style)
                .relative(),
            scroll_area,
            AreaMask::new(Axis::Vertical, &scroll_handle, (self.id.clone(), "mask"),),
            ScrollbarLayer {
                id: (self.id, "scrollbar").into(),
                scroll_handle: Rc::new(scroll_handle),
            }
        )
    }
}

impl ScrollableElement for Div {}
impl<E> ScrollableElement for Stateful<E>
where
    E: ParentElement + Styled + Element,
    Self: InteractiveElement,
{
}

#[derive(IntoElement)]
pub(crate) struct ScrollArea<E: InteractiveElement + Styled + ParentElement + Element> {
    id: ElementId,
    axis: Axis,
    element: E,
    handle: Option<ScrollHandle>,
    wheel_sideways: bool,
    edge_fades: Option<(Hsla, Pixels)>,
    sideways_bar: bool,
}

impl<E> ScrollArea<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    #[track_caller]
    fn new(element: E, axis: Axis) -> Self {
        let fallback = caller_id();
        Self {
            id: Element::id(&element).unwrap_or(fallback),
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

    pub(crate) fn edge_fades(mut self, surface: Hsla, radius: Pixels) -> Self {
        self.edge_fades = Some((surface, radius));
        self
    }

    pub(crate) fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
}

impl<E> Styled for ScrollArea<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}

impl<E> ParentElement for ScrollArea<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
        self.element.extend(elements);
    }
}

impl<E> InteractiveElement for ScrollArea<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.element.interactivity()
    }
}

impl<E> RenderOnce for ScrollArea<E>
where
    E: InteractiveElement + Styled + ParentElement + Element + 'static,
{
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll_handle = self.handle.take().unwrap_or_else(|| {
            window
                .use_keyed_state((self.id.clone(), "scroll"), cx, |_, _| {
                    ScrollHandle::default()
                })
                .read(cx)
                .clone()
        });
        let root_style = root_style_from(self.element.style());
        let bounded = self.element.style().max_size.height.is_some();
        let viewport = self
            .element
            .id(self.id.clone())
            .track_scroll(&scroll_handle);
        let viewport = match self.axis {
            Axis::Horizontal => viewport.overflow_hidden().into_any_element(),
            Axis::Vertical => reveal::reveals(
                (self.id.clone(), "reveals"),
                &scroll_handle,
                viewport
                    .when(!bounded, |viewport| viewport.max_h_full())
                    .overflow_y_scroll()
                    .lock_scroll_axis(),
            )
            .into_any_element(),
        };
        crate::kids!(
            div().relative().refine_style(&root_style),
            viewport,
            ..self.edge_fades.map(|(surface, radius)| edge_fades(
                scroll_handle.clone(),
                surface,
                radius
            )),
            AreaMask::new(self.axis, &scroll_handle, (self.id.clone(), "mask"))
                .wheel_sideways(self.wheel_sideways),
            if self.sideways_bar && !window.is_inspector_picking(cx) => div().fill_abs().child(
                gpui_base::Scrollbar::horizontal(&scroll_handle)
                    .id((self.id, "scrollbar"))
                    .mode(gpui_base::ScrollbarMode::Always),
            )
        )
    }
}

pub(crate) struct SidewaysBarRoom {
    pub(crate) content_width: Pixels,
}

impl Element for SidewaysBarRoom {
    crate::element_head!((), ());

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let content_width = self.content_width;
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(style, move |known, available, _, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
            });
            let overflows = width.is_some_and(|width| width < content_width);
            size(
                width.unwrap_or_default(),
                if overflows { TRACK } else { px(0.) },
            )
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

const EDGE_FADE: f32 = 24.;

fn edge_fades(handle: ScrollHandle, surface: Hsla, radius: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (offset, max) = (handle.offset().x, handle.max_offset().x);
            let clear = surface.opacity(0.);
            let fade = px(EDGE_FADE).min(bounds.size.width / 2.);
            let none = px(0.);
            let edges = [
                (
                    offset < px(0.),
                    bounds.origin,
                    270.,
                    gpui::Corners {
                        top_left: radius,
                        bottom_left: radius,
                        top_right: none,
                        bottom_right: none,
                    },
                ),
                (
                    -offset < max,
                    gpui::point(bounds.right() - fade, bounds.top()),
                    90.,
                    gpui::Corners {
                        top_left: none,
                        bottom_left: none,
                        top_right: radius,
                        bottom_right: radius,
                    },
                ),
            ];
            for (shown, origin, angle, corners) in edges {
                if shown {
                    window.paint_quad(
                        gpui::fill(
                            Bounds::new(origin, gpui::size(fade, bounds.size.height)),
                            gpui::linear_gradient(
                                angle,
                                gpui::linear_color_stop(surface, 1.),
                                gpui::linear_color_stop(clear, 0.),
                            ),
                        )
                        .corner_radii(corners),
                    );
                }
            }
        },
    )
    .fill_abs()
}

pub(crate) fn list_height_hint(state: &ListState, row_height: Pixels) -> impl IntoElement {
    let list = state.clone();
    canvas(
        move |_, _, _| {
            if list.is_scrolled_to_end().is_none() && list.max_offset_for_scrollbar().y > px(0.) {
                list.clone().with_uniform_item_height(row_height);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

type RenderRows = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;
type RenderRow = Box<dyn FnMut(usize, &mut Window, &mut App) -> AnyElement>;

enum Rows {
    Uniform { render: RenderRows, measure: usize },
    Measured(RenderRow),
}

/// A bounded vertical viewport that lays out only the rows in view, for
/// lists that can grow to hundreds of rows. It scrolls like
/// [`ScrollableElement::overflow_y_scroll_area`], keeps its position while it
/// stays rendered, and without a definite height shrinks to its rows up to its
/// maximum height. Row gaps belong to the rows.
///
/// Gap: gpui-base's `VirtualList` takes every row's size before it lays the
/// rows out; measured rows here get theirs only as they come into view, which
/// GPUI's `list` does and gpui-base has no counterpart for.
#[derive(IntoElement)]
pub(crate) struct VirtualList {
    id: ElementId,
    count: usize,
    rows: Rows,
    style: StyleRefinement,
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

type LeavingRow = Box<dyn FnMut(u64, &mut Window, &mut App) -> Option<AnyElement>>;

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

    pub(crate) fn update(&mut self, rows: impl IntoIterator<Item = (u64, T)>, cx: &App) {
        let now = cx.background_executor().now();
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
    pub(crate) fn uniform<R: IntoElement>(
        id: impl Into<ElementId>,
        count: usize,
        render: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<R> + 'static,
    ) -> Self {
        Self::new(
            id,
            count,
            Rows::Uniform {
                render: Box::new(move |range, window, cx| {
                    render(range, window, cx)
                        .into_iter()
                        .map(|row| div().whitespace_nowrap().child(row).into_any_element())
                        .collect()
                }),
                measure: 0,
            },
        )
    }

    pub(crate) fn measured<R: IntoElement>(
        id: impl Into<ElementId>,
        count: usize,
        mut render: impl FnMut(usize, &mut Window, &mut App) -> R + 'static,
    ) -> Self {
        Self::new(
            id,
            count,
            Rows::Measured(Box::new(move |index, window, cx| {
                render(index, window, cx).into_any_element()
            })),
        )
    }

    fn new(id: impl Into<ElementId>, count: usize, rows: Rows) -> Self {
        Self {
            id: id.into(),
            count,
            rows,
            style: StyleRefinement::default(),
            scrollbar: false,
            reveal: None,
            keyed: None,
            measure_all: false,
            page: false,
        }
    }

    pub(crate) fn keyed<E: IntoElement + 'static>(
        mut self,
        keys: impl Into<Rc<[u64]>>,
        duration: std::time::Duration,
        mut leaving: impl FnMut(u64, &mut Window, &mut App) -> Option<E> + 'static,
    ) -> Self {
        self.keyed = Some(Keyed {
            keys: keys.into(),
            duration,
            leaving: Box::new(move |key, window, cx| {
                leaving(key, window, cx).map(IntoElement::into_any_element)
            }),
            live: false,
        });
        self
    }

    pub(crate) fn keyed_live<E: IntoElement + 'static>(
        mut self,
        keys: impl Into<Rc<[u64]>>,
        duration: std::time::Duration,
        leaving: impl FnMut(u64, &mut Window, &mut App) -> Option<E> + 'static,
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

impl RenderOnce for VirtualList {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let root_style = root_style_from(&self.style);
        let revealed = window.use_keyed_state((self.id.clone(), "revealed"), cx, |_, _| None);
        let mut last_revealed = *revealed.read(cx);
        let mut width_probe = None;
        let (viewport, mask, scrollbar) = match self.rows {
            Rows::Uniform { render, measure } => {
                let scroll = window
                    .use_keyed_state((self.id.clone(), "scroll"), cx, |_, _| {
                        UniformListScrollHandle::new()
                    })
                    .read(cx)
                    .clone();
                let viewport = uniform_list(self.id.clone(), self.count, render)
                    .with_sizing_behavior(ListSizingBehavior::Infer)
                    .with_width_from_item(Some(measure))
                    .track_scroll(&scroll)
                    .min_h_0()
                    .refine_style(&self.style);
                if let Some(index) = reveal_next(self.reveal, self.count, last_revealed) {
                    scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                }
                let base = scroll.0.borrow().base_handle.clone();
                let (mask, scrollbar) = overlays(&self.id, &base, self.scrollbar);
                (viewport.into_any_element(), Some(mask), scrollbar)
            }
            Rows::Measured(mut render) => {
                let count = self.count;
                let measure_all = self.measure_all;
                let state = window
                    .use_keyed_state((self.id.clone(), "list"), cx, |window, _| {
                        let state = ListState::new(
                            count,
                            ListAlignment::Top,
                            window.viewport_size().height,
                        );
                        if measure_all {
                            state.measure_all()
                        } else {
                            state
                        }
                    })
                    .read(cx)
                    .clone();
                let glide = window
                    .use_keyed_state((self.id.clone(), "glide"), cx, |_, _| ListScroll::default())
                    .read(cx)
                    .clone();
                let motion = self.keyed.take().map(|keyed| {
                    let duration = keyed.duration;
                    let live = keyed.live;
                    let motion = window
                        .use_keyed_state((self.id.clone(), "rows"), cx, move |_, _| {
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
                        rows.rows.replace(
                            &old,
                            &new,
                            |_, _| Some(()),
                            |index| Some(old[index]),
                            cx,
                        );
                        if live {
                            splice_rows(&state, &old, &new);
                        } else if state.item_count() == count {
                            state.reset(count);
                        }
                    }
                    rows.keys = Some(new.clone());
                    rows.rows.settle_list(&state, &new, window, cx);
                    drop(rows);
                    (motion, new, keyed.leaving)
                });
                if state.item_count() != count {
                    glide.cancel();
                    state.reset(count);
                    last_revealed = None;
                }
                if let Some(index) = reveal_next(self.reveal, self.count, last_revealed) {
                    let here = state.logical_scroll_top();
                    reveal_row(&state, index);
                    let to = state.logical_scroll_top();
                    if to != here {
                        state.scroll_to(here);
                        glide.scroll_to(&state, ScrollTarget::Row(to), cx);
                    }
                }
                glide.step(&state, window, cx);
                let bounds = state.viewport_bounds();
                let mut style = gpui::Style::default();
                style.refine(&self.style);
                let padding = style
                    .padding
                    .to_pixels(bounds.size.into(), window.rem_size());
                let width = bounds.size.width;
                let row_width = (width > px(0.)).then(|| width - padding.left - padding.right);
                let mut motion = motion;
                let render = move |index, window: &mut Window, cx: &mut App| {
                    let row = render(index, window, cx);
                    let row = match &mut motion {
                        Some((motion, keys, leaving)) => match keys.get(index).copied() {
                            Some(key) => {
                                let around = motion.borrow().rows.around(key, cx);
                                let mut left: std::collections::HashMap<u64, AnyElement> = around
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
                                            .unwrap_or_else(|| gpui::Empty.into_any_element())
                                    },
                                    window,
                                );
                                motion.borrow().flip.row(index, ("virtual-row", key), row)
                            }
                            None => row,
                        },
                        None => row,
                    };
                    div()
                        .when_some(row_width, |cell, width| cell.w(width))
                        .child(row)
                        .into_any_element()
                };
                let rows = self.measure_all.then(|| rows_height(&state));
                width_probe = Some(width_probe_for(state.clone(), width, rows));
                let rows = rows.flatten();
                let viewport = list(state.clone(), render)
                    .with_sizing_behavior(if rows.is_some() {
                        ListSizingBehavior::Auto
                    } else {
                        ListSizingBehavior::Infer
                    })
                    .min_h_0()
                    .refine_style(&self.style)
                    .when_some(rows, |list, rows| {
                        list.h(rows + padding.top + padding.bottom)
                    });
                let (mask, scrollbar) = overlays(&self.id, &state, self.scrollbar);
                if self.page {
                    let viewport = page_viewport((self.id.clone(), "bounce"), &state, viewport)
                        .into_any_element();
                    (viewport, None, scrollbar)
                } else {
                    (viewport.into_any_element(), Some(mask), scrollbar)
                }
            }
        };
        let reveal = self.reveal.or(last_revealed);
        revealed.update(cx, |revealed, _| *revealed = reveal);
        crate::kids!(
            div()
                .id((self.id, "area"))
                .relative()
                .flex()
                .flex_col()
                .refine_style(&root_style),
            viewport,
            ..width_probe,
            ..mask,
            ..scrollbar
        )
    }
}

fn rows_height(list: &ListState) -> Option<Pixels> {
    let last = list.bounds_for_item(list.item_count().checked_sub(1)?)?;
    Some(last.bottom() - list.viewport_bounds().top() - list.scroll_px_offset_for_scrollbar().y)
}

fn splice_rows(list: &ListState, old: &[u64], new: &[u64]) {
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

fn reveal_row(state: &ListState, index: usize) {
    let viewport = state.viewport_bounds();
    match state.bounds_for_item(index) {
        Some(row) if row.top() >= viewport.top() && row.bottom() <= viewport.bottom() => {}
        None if index > state.logical_scroll_top().item_ix => state.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        }),
        _ => state.scroll_to_reveal_item(index),
    }
}

fn width_probe_for(state: ListState, width: Pixels, rows: Option<Option<Pixels>>) -> AnyElement {
    canvas(
        move |_, window, _| {
            if state.viewport_bounds().size.width != width
                || rows.is_some_and(|rows| rows != rows_height(&state))
            {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .into_any_element()
}

fn overlays<H: ScrollbarHandle + Clone>(
    id: &ElementId,
    handle: &H,
    scrollbar: bool,
) -> (AnyElement, Option<AnyElement>) {
    let mask = AreaMask::new(Axis::Vertical, handle, (id.clone(), "mask")).into_any_element();
    let scrollbar = scrollbar.then(|| {
        ScrollbarLayer {
            id: (id.clone(), "scrollbar").into(),
            scroll_handle: Rc::new(handle.clone()),
        }
        .into_any_element()
    });
    (mask, scrollbar)
}

#[derive(IntoElement)]
struct ScrollbarLayer<H: ScrollbarHandle + Clone> {
    id: ElementId,
    scroll_handle: Rc<H>,
}

impl<H> RenderOnce for ScrollbarLayer<H>
where
    H: ScrollbarHandle + Clone + 'static,
{
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if window.is_inspector_picking(cx) {
            return div();
        }
        div().fill_abs().child(
            Scrollbar::vertical(self.scroll_handle.as_ref())
                .id(self.id)
                .viewport_from_layout(),
        )
    }
}

#[track_caller]
fn caller_id() -> ElementId {
    ElementId::CodeLocation(*Location::caller())
}

fn root_style_from(style: &StyleRefinement) -> StyleRefinement {
    StyleRefinement {
        size: style.size.clone(),
        min_size: style.min_size.clone(),
        max_size: style.max_size.clone(),
        flex_grow: style.flex_grow,
        flex_shrink: style.flex_shrink,
        flex_basis: style.flex_basis,
        align_self: style.align_self,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, point, px};

    struct Live(Vec<u64>);

    impl Render for Live {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let keys = self.0.clone();
            let row = |key: u64| {
                div()
                    .debug_selector(move || format!("live-{key}"))
                    .h(px(20.))
                    .flex_none()
                    .into_any_element()
            };
            div().w(px(200.)).h(px(600.)).child(
                div().debug_selector(|| "live".into()).child(
                    VirtualList::measured("live-list", keys.len(), move |index, _, _| {
                        row(keys[index])
                    })
                    .keyed_live(self.0.clone(), crate::motion::KEYSTROKE, |_, _, _| {
                        None::<AnyElement>
                    })
                    .measure_all()
                    .w_full()
                    .max_h(px(100.)),
                ),
            )
        }
    }

    #[gpui::test]
    fn a_live_list_keeps_the_readers_place_as_its_rows_change(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let (view, cx) = cx.add_window_view(|_, _| Live((0..40).collect()));
        crate::test_frames::draw_settled(cx);
        let viewport = cx.debug_bounds("live").unwrap();
        cx.simulate_event(gpui::ScrollEvent {
            position: viewport.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-300.))),
            ..Default::default()
        });
        crate::test_frames::draw_settled(cx);
        let read = cx.debug_bounds("live-16").expect("the row read is in view");
        assert!(
            viewport.contains(&read.center()),
            "{read:?} in {viewport:?}"
        );

        view.update(cx, |view, cx| {
            view.0.retain(|key| ![3, 7].contains(key));
            view.0.insert(0, 100);
            view.0.insert(30, 101);
            cx.notify();
        });
        crate::test_frames::draw_settled(cx);
        let now = cx
            .debug_bounds("live-16")
            .expect("the row read is still drawn");
        assert!(
            viewport.contains(&now.center()),
            "the row read stays in view: {now:?} in {viewport:?}"
        );
    }
}
