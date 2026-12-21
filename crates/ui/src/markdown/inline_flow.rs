use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex},
};

use crate::widgets::tooltip::{Tooltip, tooltip_area};
use gpui::{
    AbsoluteLength, AvailableSpace, Bounds, Element, GlobalElementId, HighlightStyle, Hsla,
    InspectorElementId, LayoutId, LineFragment as WrapLineFragment, MouseButton, ObjectFit, Role,
    SharedUri, Size, StyledImage as _, TextStyle, WhiteSpace, img, point, relative, size,
};

use super::{
    inline::{Inline, InlineState, text_runs},
    nodes::LinkMark,
    selection::RunOrigin,
    state::{MarkdownState, PendingContextTarget},
};

const ELEMENT_LEN: usize = 1;
const INLINE_CODE_PADDING_X: Pixels = px(4.);
const INLINE_CODE_PADDING_Y: Pixels = px(1.);

#[derive(Clone)]
pub(super) struct InlineCodeStyle {
    pub(super) font_family: SharedString,
    pub(super) font_size: Pixels,
    pub(super) background: Hsla,
    pub(super) radius: Pixels,
}

impl InlineCodeStyle {
    fn line_height(&self) -> Pixels {
        self.font_size + px(3.)
    }
}

pub(super) struct InlineFlow {
    id: ElementId,
    path: Rc<[u32]>,
    view: Entity<MarkdownState>,
    items: Vec<InlineFlowItem>,
}

#[derive(Clone)]
pub(super) struct TextRun {
    pub(super) text: SharedString,
    pub(super) links: Vec<(Range<usize>, LinkMark)>,
    pub(super) highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub(super) font_overrides: Vec<(Range<usize>, SharedString)>,
    pub(super) code_style: Option<InlineCodeStyle>,
}

pub(super) enum InlineFlowItem {
    Math {
        math: super::math_parse::MathSpan,
        state: Arc<Mutex<InlineState>>,
        base: usize,
        path: String,
    },
    Text {
        state: Arc<Mutex<InlineState>>,
        base: usize,
        run: TextRun,
    },
    Image {
        url: SharedUri,
        link: Option<LinkMark>,
        title: String,
    },
    ImageLink {
        url: SharedString,
        label: SharedString,
    },
    Mention {
        url: SharedString,
        label: SharedString,
    },
    Quote {
        source: tcode_core::quote::QuoteSource,
        text: SharedString,
    },
}

#[derive(Default)]
pub(super) struct InlineFlowLayoutState {
    layout: Arc<Mutex<Option<InlineFlowLayout>>>,
}

#[derive(Default)]
struct InlineFlowLayout {
    fragments: Vec<PositionedFragment>,
    size: Size<Pixels>,
}

#[derive(Clone)]
enum PositionedFragment {
    Text {
        item_ix: usize,
        origin: gpui::Point<Pixels>,
        size: Size<Pixels>,
        source_range: Range<usize>,
        run: TextRun,
    },
    Element {
        item_ix: usize,
        origin: gpui::Point<Pixels>,
        size: Size<Pixels>,
    },
}

enum MeasureItem {
    Text { run: TextRun, breaks: Vec<usize> },
    Image,
    Inline,
}

struct LineFragmentLayout {
    item_ix: usize,
    kind: LineFragmentKind,
    size: Size<Pixels>,
    source_range: Range<usize>,
}

enum LineFragmentKind {
    Text(TextRun),
    Element,
}

impl InlineFlow {
    pub(super) fn new(
        id: String,
        path: Rc<[u32]>,
        view: Entity<MarkdownState>,
        items: Vec<InlineFlowItem>,
    ) -> Self {
        Self {
            id: id.into(),
            path,
            view,
            items,
        }
    }

    fn image_glide(&self, ix: usize, cx: &App) -> crate::motion::GlideState {
        self.view.read(cx).glide(&format!("{}/image/{ix}", self.id))
    }
}

pub(super) fn image_with_actions<E: IntoElement>(
    ix: usize,
    view: &Entity<MarkdownState>,
    (url, link, title): (&SharedUri, Option<&LinkMark>, &str),
    grow_unpreviewed: bool,
    wrap: impl FnOnce(crate::material::Clickable<gpui::Img>, gpui::ImageSource, &mut App) -> E,
    cx: &mut App,
) -> AnyElement {
    let source = view.read(cx).image_source(url);
    let opened = view.read(cx).opened_image_source(url);
    let link = link.cloned();
    let has_link = link.is_some();
    let title = title.to_owned();
    let tooltip_title = title.clone();
    let context_view = view.clone();
    let context_url = url.clone();
    let context_title = title.clone();
    let view = view.clone();
    let label = if !title.trim().is_empty() {
        title.clone()
    } else if let Some(link) = &link {
        link.url.to_string()
    } else {
        tr_s!("markdown.open_image")
    };
    let role = if has_link { Role::Link } else { Role::Button };
    let image = crate::material::accessible_clickable(img(source.clone()), ix, role, label, cx)
        .object_fit(ObjectFit::Contain)
        .with_fallback(crate::image_viewer::unpreviewed(grow_unpreviewed, true, cx))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Right,
            update_cb!(context_view => |state, cx| {
                state.set_pending_context(
                    Some(PendingContextTarget::Image {
                        url: context_url.clone(),
                        title: context_title.clone(),
                    }),
                    cx,
                )
            }),
        )
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if let Some(link) = &link {
                MarkdownState::open_link(&view, &link.url, window, cx);
            } else {
                crate::image_viewer::open(opened.clone(), title.clone(), window, cx);
            }
        });
    let wrapped = wrap(image, source, cx);
    if has_link {
        tooltip_area(("image-tooltip", ix), wrapped, move |_, _| {
            Tooltip::new(tooltip_title.clone())
        })
        .into_any_element()
    } else {
        wrapped.into_any_element()
    }
}

impl Element for InlineFlow {
    crate::element_head!(
        InlineFlowLayoutState,
        Vec<AnyElement>,
        this => Some(this.id.clone())
    );

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let measure_items = self.items.iter().map(MeasureItem::from).collect::<Vec<_>>();
        let text_style = window.text_style();
        let rem_size = window.rem_size();
        let line_height = text_style.line_height_in_pixels(rem_size);
        let element_sizes = self
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| match item {
                InlineFlowItem::Image { url, .. } => {
                    let intrinsic = intrinsic_image_size(ix, url, &self.view, window, cx);
                    let target = inline_image_size_for_line(intrinsic, line_height);
                    Some(self.image_glide(ix, cx).toward(
                        crate::motion::size_key(intrinsic.unwrap_or_default()),
                        target,
                        cx,
                    ))
                }
                InlineFlowItem::ImageLink { url, label } => {
                    let mut badge = super::image_link::badge(
                        ix,
                        self.view.clone(),
                        url.clone(),
                        label.clone(),
                        window,
                        cx,
                    )
                    .into_any_element();
                    Some(badge.layout_as_root(AvailableSpace::min_size(), window, cx))
                }
                InlineFlowItem::Mention { url, label } => {
                    let mut chip = mention_chip(ix, &self.view, url, label, window, cx);
                    Some(chip.layout_as_root(AvailableSpace::min_size(), window, cx))
                }
                InlineFlowItem::Quote { source, text } => {
                    let mut chip = quote_chip(ix, &self.view, source, text, cx);
                    Some(chip.layout_as_root(AvailableSpace::min_size(), window, cx))
                }
                InlineFlowItem::Math {
                    math,
                    state,
                    base,
                    path,
                } => {
                    let origin = RunOrigin::new(self.path.clone()).offset(*base);
                    let mut element =
                        super::math::inline(math, state, path, origin, &self.view, window, cx);
                    Some(element.layout_as_root(AvailableSpace::min_size(), window, cx))
                }
                InlineFlowItem::Text { .. } => None,
            })
            .collect::<Vec<_>>();
        let state = InlineFlowLayoutState::default();
        let layout_ref = state.layout.clone();
        let fallback = self.view.read(cx).render_fallback_flag();
        let layout_id = window.request_measured_layout(Default::default(), {
            move |known_dimensions, available_space, window, _| {
                let wrap_width = if text_style.white_space == WhiteSpace::Normal {
                    known_dimensions.width.or(match available_space.width {
                        AvailableSpace::Definite(width) => Some(width),
                        _ => None,
                    })
                } else {
                    None
                };
                let element_sizes = element_sizes
                    .iter()
                    .enumerate()
                    .map(|(ix, measured)| {
                        let mut measured = *measured;
                        if matches!(measure_items[ix], MeasureItem::Inline)
                            && let (Some(size), Some(width)) = (&mut measured, wrap_width)
                        {
                            size.width = size.width.min(width);
                        }
                        measured
                    })
                    .collect::<Vec<_>>();
                let layout = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    layout_flow(
                        &measure_items,
                        &element_sizes,
                        &text_style,
                        rem_size,
                        wrap_width,
                        window,
                    )
                })) {
                    Ok(layout) => layout,
                    Err(_) => {
                        log::error!(
                            "inline markdown flow panicked during layout; falling back to plain text"
                        );
                        fallback.store(true, std::sync::atomic::Ordering::Relaxed);
                        window.refresh();
                        InlineFlowLayout::default()
                    }
                };
                let size = layout.size;
                *layout_ref.lock().unwrap() = Some(layout);
                size
            }
        });
        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let fragments = request_layout
            .layout
            .lock()
            .unwrap()
            .as_ref()
            .map(|layout| layout.fragments.clone())
            .unwrap_or_default();
        let mut elements = Vec::with_capacity(fragments.len());
        for fragment in fragments {
            let (origin, fragment_size, mut element) = match fragment {
                PositionedFragment::Text {
                    item_ix,
                    origin,
                    size: fragment_size,
                    source_range,
                    run,
                } => {
                    let (state, base) = match &self.items[item_ix] {
                        InlineFlowItem::Text { state, base, run }
                            if source_range == (0..run.text.len()) =>
                        {
                            (state.clone(), *base)
                        }
                        InlineFlowItem::Text { base, .. } => {
                            (Arc::new(Mutex::new(InlineState::default())), *base)
                        }
                        _ => (Arc::new(Mutex::new(InlineState::default())), 0),
                    };
                    let run_origin =
                        RunOrigin::new(self.path.clone()).offset(base + source_range.start);
                    let len = run.text.len();
                    state.lock().unwrap().set_text(run.text);
                    let inline = Inline::new(
                        elements.len(),
                        self.view.clone(),
                        state,
                        run.links,
                        run.highlights,
                        run.font_overrides,
                    )
                    .origin(Some(run_origin.clone()));
                    let element = match run.code_style {
                        Some(code) => {
                            let line_height = code.line_height();
                            let fades = self.view.read(cx).fades(&run_origin, len);
                            div()
                                .flex_none()
                                .px(INLINE_CODE_PADDING_X)
                                .py(INLINE_CODE_PADDING_Y)
                                .rounded(code.radius)
                                .bg(code
                                    .background
                                    .opacity(super::stream_fade::surround_opacity(&fades, len)))
                                .font_family(code.font_family)
                                .text_size(code.font_size)
                                .line_height(line_height)
                                .child(inline)
                                .into_any_element()
                        }
                        None => inline.into_any_element(),
                    };
                    (origin, fragment_size, element)
                }
                PositionedFragment::Element {
                    item_ix,
                    origin,
                    size: fragment_size,
                } => {
                    let element = match &self.items[item_ix] {
                        InlineFlowItem::Image { url, link, title } => {
                            self.image_glide(item_ix, cx)
                                .painted_at(fragment_size, window);
                            let path = format!("{}/image/{item_ix}", self.id);
                            let idx = elements.len();
                            image_with_actions(
                                idx,
                                &self.view,
                                (url, link.as_ref(), title),
                                false,
                                |image, source, cx| {
                                    let arrived = crate::motion::image_arrival(
                                        crate::motion::Clock::from(&self.view.read(cx).motion()),
                                        path,
                                        &source,
                                        STEP,
                                        window,
                                        cx,
                                    );
                                    image
                                        .opacity(arrived)
                                        .max_w(relative(1.))
                                        .w(fragment_size.width)
                                        .h(fragment_size.height)
                                },
                                cx,
                            )
                        }
                        InlineFlowItem::ImageLink { url, label } => super::image_link::badge(
                            item_ix,
                            self.view.clone(),
                            url.clone(),
                            label.clone(),
                            window,
                            cx,
                        )
                        .w(fragment_size.width)
                        .h(fragment_size.height)
                        .into_any_element(),
                        InlineFlowItem::Mention { url, label } => {
                            mention_chip(item_ix, &self.view, url, label, window, cx)
                        }
                        InlineFlowItem::Quote { source, text } => {
                            quote_chip(item_ix, &self.view, source, text, cx)
                        }
                        InlineFlowItem::Math {
                            math,
                            state,
                            base,
                            path,
                        } => {
                            let origin = RunOrigin::new(self.path.clone()).offset(*base);
                            super::math::inline(math, state, path, origin, &self.view, window, cx)
                        }
                        InlineFlowItem::Text { .. } => unreachable!(),
                    };
                    (origin, fragment_size, element)
                }
            };
            element.prepaint_as_root(
                bounds.origin + origin,
                size(
                    AvailableSpace::Definite(fragment_size.width),
                    AvailableSpace::Definite(fragment_size.height),
                ),
                window,
                cx,
            );
            elements.push(element);
        }
        elements
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        elements: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for element in elements {
            element.paint(window, cx);
        }
    }
}

impl From<&InlineFlowItem> for MeasureItem {
    fn from(item: &InlineFlowItem) -> Self {
        match item {
            InlineFlowItem::Text { run, .. } => Self::Text {
                run: TextRun {
                    text: if run.text.contains(['\n', '\r']) {
                        run.text.replace(['\n', '\r'], " ").into()
                    } else {
                        run.text.clone()
                    },
                    ..run.clone()
                },
                breaks: if run.code_style.is_some() {
                    Vec::new()
                } else {
                    run.text.match_indices('\n').map(|(at, _)| at).collect()
                },
            },
            InlineFlowItem::Math { .. } | InlineFlowItem::Image { .. } => Self::Image,
            InlineFlowItem::ImageLink { .. }
            | InlineFlowItem::Mention { .. }
            | InlineFlowItem::Quote { .. } => Self::Inline,
        }
    }
}

impl MeasureItem {
    fn len(&self) -> usize {
        match self {
            Self::Text { run, .. } => run.text.len(),
            Self::Image | Self::Inline => ELEMENT_LEN,
        }
    }
}

fn layout_flow(
    items: &[MeasureItem],
    element_sizes: &[Option<Size<Pixels>>],
    text_style: &TextStyle,
    rem_size: Pixels,
    wrap_width: Option<Pixels>,
    window: &mut Window,
) -> InlineFlowLayout {
    let line_height = text_style.line_height_in_pixels(rem_size);
    let font_size = text_style.font_size.to_pixels(rem_size);
    let total_len = items.iter().map(MeasureItem::len).sum::<usize>();
    if total_len == 0 {
        return InlineFlowLayout::default();
    }
    let mut fragments = Vec::new();
    let mut max_width = Pixels::ZERO;
    let mut y = Pixels::ZERO;
    for line_range in line_ranges(
        items,
        element_sizes,
        text_style,
        font_size,
        wrap_width,
        window,
    ) {
        let mut line_fragments = Vec::new();
        let mut line_width = Pixels::ZERO;
        let mut actual_line_height = line_height;
        let mut item_start = 0;
        for (item_ix, item) in items.iter().enumerate() {
            let item_end = item_start + item.len();
            if item_end <= line_range.start {
                item_start = item_end;
                continue;
            }
            if item_start >= line_range.end {
                break;
            }
            match item {
                MeasureItem::Text {
                    run:
                        TextRun {
                            text,
                            links,
                            highlights,
                            font_overrides,
                            code_style,
                        },
                    ..
                } => {
                    let local_start = text.floor_char_boundary(
                        (line_range.start.max(item_start) - item_start).min(text.len()),
                    );
                    let local_end = text.ceil_char_boundary(
                        (line_range.end.min(item_end) - item_start).min(text.len()),
                    );
                    if local_start < local_end {
                        let subtext: SharedString = text[local_start..local_end].to_string().into();
                        let highlights =
                            slice_ranges(highlights, local_start, local_end, |range, style| {
                                (range, *style)
                            });
                        let links = slice_ranges(links, local_start, local_end, |range, link| {
                            (range, link.clone())
                        });
                        let font_overrides = slice_ranges(
                            font_overrides,
                            local_start,
                            local_end,
                            |range, family| (range, family.clone()),
                        );
                        let (fragment_style, fragment_font_size, padding, height) = code_style
                            .as_ref()
                            .map(|code| {
                                let mut text_style = text_style.clone();
                                text_style.font_family = code.font_family.clone();
                                text_style.font_size = AbsoluteLength::Pixels(code.font_size);
                                (
                                    text_style,
                                    code.font_size,
                                    INLINE_CODE_PADDING_X * 2.,
                                    code.line_height() + INLINE_CODE_PADDING_Y * 2.,
                                )
                            })
                            .unwrap_or_else(|| {
                                (text_style.clone(), font_size, Pixels::ZERO, line_height)
                            });
                        let runs = text_runs(&subtext, &fragment_style, &highlights);
                        let shaped = window.text_system().shape_line(
                            subtext.clone(),
                            fragment_font_size,
                            &runs,
                            None,
                        );
                        let width = shaped.width() + padding;
                        line_width += width;
                        actual_line_height = actual_line_height.max(height);
                        line_fragments.push(LineFragmentLayout {
                            item_ix,
                            kind: LineFragmentKind::Text(TextRun {
                                text: subtext,
                                links,
                                highlights,
                                font_overrides,
                                code_style: code_style.clone(),
                            }),
                            size: size(width, height),
                            source_range: local_start..local_end,
                        });
                    }
                }
                MeasureItem::Image | MeasureItem::Inline => {
                    if line_range.start <= item_start && item_end <= line_range.end {
                        let image_size =
                            element_sizes[item_ix].unwrap_or(size(line_height, line_height));
                        line_width += image_size.width;
                        actual_line_height = actual_line_height.max(image_size.height);
                        line_fragments.push(LineFragmentLayout {
                            item_ix,
                            kind: LineFragmentKind::Element,
                            size: image_size,
                            source_range: 0..ELEMENT_LEN,
                        });
                    }
                }
            }
            item_start = item_end;
        }
        let mut x = Pixels::ZERO;
        for fragment in line_fragments {
            let origin = point(x, y + (actual_line_height - fragment.size.height) / 2.);
            let positioned = match fragment.kind {
                LineFragmentKind::Text(run) => PositionedFragment::Text {
                    item_ix: fragment.item_ix,
                    origin,
                    size: fragment.size,
                    source_range: fragment.source_range,
                    run,
                },
                LineFragmentKind::Element => PositionedFragment::Element {
                    item_ix: fragment.item_ix,
                    origin,
                    size: fragment.size,
                },
            };
            x += fragment.size.width;
            fragments.push(positioned);
        }
        max_width = max_width.max(line_width);
        y += actual_line_height;
    }
    InlineFlowLayout {
        fragments,
        size: size(max_width, y),
    }
}

fn line_ranges(
    items: &[MeasureItem],
    element_sizes: &[Option<Size<Pixels>>],
    text_style: &TextStyle,
    font_size: Pixels,
    wrap_width: Option<Pixels>,
    window: &mut Window,
) -> Vec<Range<usize>> {
    let total_len = items.iter().map(MeasureItem::len).sum::<usize>();
    let mut segments = Vec::new();
    let mut segment_start = 0;
    let mut item_start = 0;
    for item in items {
        if let MeasureItem::Text { breaks, .. } = item {
            for at in breaks {
                segments.push(segment_start..item_start + at + 1);
                segment_start = item_start + at + 1;
            }
        }
        item_start += item.len();
    }
    if segment_start < total_len || segments.is_empty() {
        segments.push(segment_start..total_len);
    }
    let Some(wrap_width) = wrap_width else {
        return segments;
    };
    let mut ranges = Vec::new();
    for segment in segments {
        let mut fragments = Vec::new();
        let mut item_start = 0;
        for (ix, item) in items.iter().enumerate() {
            let item_end = item_start + item.len();
            let (from, to) = (segment.start.max(item_start), segment.end.min(item_end));
            if from < to {
                fragments.push(match item {
                    MeasureItem::Text {
                        run:
                            TextRun {
                                text,
                                highlights,
                                code_style: Some(code),
                                ..
                            },
                        ..
                    } => {
                        let mut code_text_style = text_style.clone();
                        code_text_style.font_family = code.font_family.clone();
                        code_text_style.font_size = AbsoluteLength::Pixels(code.font_size);
                        let runs = text_runs(text, &code_text_style, highlights);
                        let width = window
                            .text_system()
                            .shape_line(text.clone(), code.font_size, &runs, None)
                            .width()
                            + INLINE_CODE_PADDING_X * 2.;
                        WrapLineFragment::element(width, text.len())
                    }
                    MeasureItem::Text {
                        run: TextRun { text, .. },
                        ..
                    } => {
                        let start = text.floor_char_boundary((from - item_start).min(text.len()));
                        let end = text.ceil_char_boundary((to - item_start).min(text.len()));
                        WrapLineFragment::text(&text[start..end])
                    }
                    MeasureItem::Image | MeasureItem::Inline => WrapLineFragment::element(
                        element_sizes[ix].unwrap_or_default().width,
                        ELEMENT_LEN,
                    ),
                });
            }
            item_start = item_end;
        }
        let boundaries = window
            .text_system()
            .line_wrapper(text_style.font(), font_size)
            .wrap_line(&fragments, wrap_width, Default::default())
            .map(|boundary| (segment.start + boundary.ix).min(segment.end))
            .collect::<Vec<_>>();
        let mut start = segment.start;
        for end in boundaries {
            if start < end {
                ranges.push(start..end);
            }
            start = end;
        }
        if start < segment.end {
            ranges.push(start..segment.end);
        }
    }
    ranges
}

fn intrinsic_image_size(
    ix: usize,
    url: &SharedUri,
    view: &Entity<MarkdownState>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Size<Pixels>> {
    let mut image = img(view.read(cx).image_source(url))
        .id(ix)
        .object_fit(ObjectFit::Contain)
        .max_w(relative(1.))
        .into_any_element();
    let measured = image.layout_as_root(AvailableSpace::min_size(), window, cx);
    (measured.width > Pixels::ZERO && measured.height > Pixels::ZERO).then_some(measured)
}

fn inline_image_size_for_line(
    intrinsic: Option<Size<Pixels>>,
    line_height: Pixels,
) -> Size<Pixels> {
    let height = line_height * 0.75;
    let ratio = intrinsic
        .filter(|size| size.width > Pixels::ZERO && size.height > Pixels::ZERO)
        .map(|size| size.width / size.height)
        .unwrap_or(1.);
    size((height * ratio).max(px(1.)), height.max(px(1.)))
}

fn slice_ranges<T, U>(
    ranges: &[(Range<usize>, T)],
    start: usize,
    end: usize,
    map: impl Fn(Range<usize>, &T) -> U,
) -> Vec<U> {
    ranges
        .iter()
        .filter_map(|(range, value)| {
            let clipped_start = range.start.max(start);
            let clipped_end = range.end.min(end);
            (clipped_start < clipped_end)
                .then(|| map((clipped_start - start)..(clipped_end - start), value))
        })
        .collect()
}

fn quote_chip(
    ix: usize,
    view: &Entity<MarkdownState>,
    source: &tcode_core::quote::QuoteSource,
    text: &SharedString,
    cx: &App,
) -> AnyElement {
    let opened = super::state::QuoteOpened {
        source: source.clone(),
        text: text.to_string(),
    };
    let view = view.clone();
    crate::quote_chip::chip(("markdown-quote", ix), text, false, cx)
        .dbg("quote-chip")
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            view.update(cx, |_, cx| cx.emit(opened.clone()));
        })
        .into_any_element()
}

fn mention_chip(
    ix: usize,
    view: &Entity<MarkdownState>,
    url: &SharedString,
    label: &SharedString,
    _window: &Window,
    cx: &App,
) -> AnyElement {
    use tcode_core::mention::MentionRef;
    let target = MentionRef::parse(url).unwrap_or_else(|| MentionRef::DecodedPath(url.to_string()));
    let base_dir = view.read(cx).base_dir().map(std::path::Path::to_path_buf);
    let chip =
        crate::mention_chip::chip(("markdown-mention", ix), label.clone(), &target, false, cx)
            .cursor_pointer();
    let menu = crate::mention_chip::menu(target.clone(), label.clone(), base_dir);
    match target {
        MentionRef::Agent { .. } | MentionRef::Project { .. } => {
            crate::widgets::menu::DropdownMenu::dropdown_menu(chip, menu).into_any_element()
        }
        MentionRef::Thread { .. } | MentionRef::DecodedPath(_) => {
            let view = view.clone();
            let url = url.clone();
            crate::widgets::menu::ContextMenuExt::context_menu(
                chip.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    MarkdownState::open_link(&view, &url, window, cx);
                }),
                menu,
            )
            .into_any_element()
        }
    }
}
