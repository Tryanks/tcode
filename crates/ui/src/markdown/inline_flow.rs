use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex},
};

use crate::widgets::tooltip::{Tooltip, tooltip_area};
use gpui::{
    AvailableSpace, Bounds, Element, GlobalElementId, HighlightStyle, Hsla, InspectorElementId,
    LayoutId, ObjectFit, Role, SharedUri, Size, StyledImage as _, TextStyle, WhiteSpace,
    WrappedLine, img, point, relative, size,
};

use unicode_segmentation::UnicodeSegmentation;

use super::{
    inline::{Inline, InlineState, text_runs},
    menu_target::MenuTarget,
    nodes::LinkMark,
    selection::RunOrigin,
    state::{MarkdownState, PendingContextTarget},
};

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
    Directive(super::directive::Directive),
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
struct PositionedFragment {
    item_ix: usize,
    origin: gpui::Point<Pixels>,
    size: Size<Pixels>,
    source_range: Range<usize>,
}

enum MeasureItem {
    Text(TextRun),
    Element(Size<Pixels>),
    Badge(Size<Pixels>),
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
    let menu_view = view.clone();
    let menu_target = PendingContextTarget::Image {
        url: url.clone(),
        title: title.clone(),
    };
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
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if let Some(link) = &link {
                MarkdownState::open_link(&view, &link.url, window, cx);
            } else {
                crate::image_viewer::open(opened.clone(), title.clone(), window, cx);
            }
        });
    let wrapped = MenuTarget::new(wrap(image, source, cx), menu_view, menu_target);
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
        let mut text_style = window.text_style();
        let rem_size = window.rem_size();
        let line_height = text_style.line_height_in_pixels(rem_size);
        text_style.font_size = text_style.font_size.to_pixels(rem_size).into();
        let measure_items = self
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| match item {
                InlineFlowItem::Image { url, .. } => {
                    let intrinsic = intrinsic_image_size(ix, url, &self.view, window, cx);
                    let target = inline_image_size_for_line(intrinsic, line_height);
                    MeasureItem::Element(self.image_glide(ix, cx).toward(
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
                    MeasureItem::Badge(badge.layout_as_root(AvailableSpace::min_size(), window, cx))
                }
                InlineFlowItem::Mention { url, label } => {
                    let mut chip = mention_chip(ix, &self.view, url, label, window, cx);
                    MeasureItem::Badge(chip.layout_as_root(AvailableSpace::min_size(), window, cx))
                }
                InlineFlowItem::Quote { source, text } => {
                    let mut chip = quote_chip(ix, &self.view, source, text, cx);
                    MeasureItem::Badge(chip.layout_as_root(AvailableSpace::min_size(), window, cx))
                }
                InlineFlowItem::Directive(directive) => {
                    let mut chip = super::directive_view::chip(ix, &self.view, directive, cx);
                    MeasureItem::Badge(chip.layout_as_root(AvailableSpace::min_size(), window, cx))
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
                    MeasureItem::Element(element.layout_as_root(
                        AvailableSpace::min_size(),
                        window,
                        cx,
                    ))
                }
                InlineFlowItem::Text { run, .. } => MeasureItem::Text(run.clone()),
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
                let layout = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    layout_flow(
                        &measure_items,
                        &text_style,
                        line_height,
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
        for PositionedFragment {
            item_ix,
            origin,
            size: fragment_size,
            source_range,
        } in fragments
        {
            let item = &self.items[item_ix];
            let mut element = match item {
                InlineFlowItem::Text { state, base, run } => {
                    let run_origin =
                        RunOrigin::new(self.path.clone()).offset(base + source_range.start);
                    let whole = source_range == (0..run.text.len());
                    let run = run.slice(&source_range);
                    let len = run.text.len();
                    let state = if whole {
                        state.lock().unwrap().set_text(run.text);
                        state.clone()
                    } else {
                        InlineState::shared(run.text)
                    };
                    let inline = Inline::new(
                        elements.len(),
                        self.view.clone(),
                        state,
                        run.links,
                        run.highlights,
                        Vec::new(),
                    )
                    .origin(Some(run_origin.clone()));
                    match run.code_style {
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
                    }
                }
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
                InlineFlowItem::Directive(directive) => {
                    super::directive_view::chip(item_ix, &self.view, directive, cx)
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
            };
            let width = if matches!(item, InlineFlowItem::Text { .. }) {
                AvailableSpace::MaxContent
            } else {
                AvailableSpace::Definite(fragment_size.width)
            };
            element.prepaint_as_root(
                bounds.origin + origin,
                size(width, AvailableSpace::Definite(fragment_size.height)),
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

impl TextRun {
    fn text_in(&self, range: &Range<usize>) -> SharedString {
        let text = &self.text[range.clone()];
        if text.contains(['\n', '\r']) {
            text.replace(['\n', '\r'], " ").into()
        } else if *range == (0..self.text.len()) {
            self.text.clone()
        } else {
            text.to_string().into()
        }
    }

    fn slice(&self, range: &Range<usize>) -> Self {
        Self {
            text: self.text_in(range),
            highlights: slice_ranges(&self.highlights, range),
            links: slice_ranges(&self.links, range),
            code_style: self.code_style.clone(),
        }
    }

    fn shape(
        &self,
        range: &Range<usize>,
        style: &TextStyle,
        wrap_width: Option<Pixels>,
        window: &Window,
    ) -> WrappedLine {
        let highlights = slice_ranges(&self.highlights, range);
        let text = self.text_in(range);
        let runs = text_runs(&text, style, &highlights);
        window
            .text_system()
            .shape_text(
                text,
                style.font_size.to_pixels(window.rem_size()),
                &runs,
                wrap_width,
                None,
            )
            .expect("shape inline text")
            .pop()
            .expect("a single line")
    }

    fn fit(
        &self,
        mut range: Range<usize>,
        style: &TextStyle,
        width: Option<Pixels>,
        window: &Window,
    ) -> (Range<usize>, Pixels) {
        loop {
            let line = self.shape(&range, style, width, window);
            let Some(cut) = wrap_offsets(&line).next() else {
                return (range, line.unwrapped_layout.width);
            };
            range.end = range.start + cut;
        }
    }

    fn fit_words(
        &self,
        range: &Range<usize>,
        style: &TextStyle,
        limit: Pixels,
        split_word: bool,
        window: &Window,
    ) -> Option<(Range<usize>, Pixels)> {
        let text = &self.text[range.clone()];
        let part = |end: usize| range.start..range.start + end;
        let width = |end: usize| {
            self.shape(&part(end), style, None, window)
                .unwrapped_layout
                .width
        };
        let longest = |ends: Vec<usize>| {
            let fitting = ends.partition_point(|&end| width(end) <= limit);
            fitting.checked_sub(1).map(|ix| ends[ix])
        };
        let words = text
            .split_word_bound_indices()
            .filter(|(at, word)| {
                text[..*at].ends_with(char::is_whitespace) && !word.starts_with(char::is_whitespace)
            })
            .map(|(at, _)| at)
            .chain([text.len()])
            .collect();
        let graphemes = || {
            text.grapheme_indices(true)
                .map(|(at, grapheme)| at + grapheme.len())
                .collect::<Vec<_>>()
        };
        let end = match longest(words) {
            Some(end) => end,
            None if split_word => longest(graphemes()).or_else(|| graphemes().first().copied())?,
            None => return None,
        };
        Some((part(end), width(end)))
    }
}

fn reads_left_to_right(line: &WrappedLine) -> bool {
    line.runs()
        .iter()
        .flat_map(|run| &run.glyphs)
        .is_sorted_by_key(|glyph| glyph.index)
}

fn wrap_offsets(line: &WrappedLine) -> impl Iterator<Item = usize> {
    line.wrap_boundaries()
        .iter()
        .map(|boundary| line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix].index)
        .filter(|&offset| offset > 0)
}

fn first_line_cut(text: &str, cut: usize) -> usize {
    text.split_word_bound_indices()
        .take_while(|(at, _)| *at <= cut)
        .last()
        .map_or(cut, |(at, _)| at)
}

struct Flow<'a> {
    layout: InlineFlowLayout,
    line_start: usize,
    line_size: Size<Pixels>,
    line_height: Pixels,
    wrap_width: Option<Pixels>,
    window: &'a Window,
}

impl Flow<'_> {
    fn finish_line(&mut self) {
        for fragment in &mut self.layout.fragments[self.line_start..] {
            fragment.origin.y += (self.line_size.height - fragment.size.height) / 2.;
        }
        self.layout.size.width = self.layout.size.width.max(self.line_size.width);
        self.layout.size.height += self.line_size.height;
        self.line_start = self.layout.fragments.len();
        self.line_size = size(Pixels::ZERO, self.line_height);
    }

    fn push(&mut self, item_ix: usize, source_range: Range<usize>, size: Size<Pixels>) {
        if self.line_size.width > Pixels::ZERO
            && self
                .wrap_width
                .is_some_and(|limit| self.line_size.width + size.width > limit)
        {
            self.finish_line();
        }
        self.layout.fragments.push(PositionedFragment {
            item_ix,
            origin: point(self.line_size.width, self.layout.size.height),
            size,
            source_range,
        });
        self.line_size.width = self.window.pixel_snap(self.line_size.width + size.width);
        self.line_size.height = self.line_size.height.max(size.height);
    }

    fn text(&mut self, item_ix: usize, run: &TextRun, range: Range<usize>, style: &TextStyle) {
        let mut style = style.clone();
        let (padding, height) = if let Some(code) = &run.code_style {
            style.font_family = code.font_family.clone();
            style.font_size = gpui::AbsoluteLength::Pixels(code.font_size);
            (
                INLINE_CODE_PADDING_X * 2.,
                code.line_height() + INLINE_CODE_PADDING_Y * 2.,
            )
        } else {
            (Pixels::ZERO, self.line_height)
        };
        let mut start = range.start;
        while start < range.end {
            let partial = self.line_size.width > Pixels::ZERO && run.code_style.is_none();
            let used = if partial {
                self.line_size.width
            } else {
                Pixels::ZERO
            };
            let available = self
                .wrap_width
                .map(|width| (width - used - padding).max(Pixels::ZERO));
            let base = start;
            let line = run.shape(&(base..range.end), &style, available, self.window);
            if line.wrap_boundaries().is_empty() {
                let width = line.unwrapped_layout.width + padding;
                self.push(item_ix, start..range.end, size(width, height));
                return;
            }
            if let Some(limit) = available
                && !reads_left_to_right(&line)
            {
                if let Some((part, width)) =
                    run.fit_words(&(base..range.end), &style, limit, !partial, self.window)
                {
                    start = part.end;
                    self.push(item_ix, part, size(width + padding, height));
                }
                if start < range.end {
                    self.finish_line();
                }
                continue;
            }
            for offset in wrap_offsets(&line).chain([line.text.len()]) {
                let end = base
                    + if partial {
                        first_line_cut(&line.text, offset)
                    } else {
                        offset
                    };
                if start < end {
                    let (part, width) = run.fit(start..end, &style, available, self.window);
                    if !partial || available.is_none_or(|limit| width <= limit) {
                        start = part.end;
                        self.push(item_ix, part, size(width + padding, height));
                    }
                }
                if start < range.end {
                    self.finish_line();
                }
                if partial {
                    break;
                }
            }
        }
    }
}

fn layout_flow(
    items: &[MeasureItem],
    text_style: &TextStyle,
    line_height: Pixels,
    wrap_width: Option<Pixels>,
    window: &Window,
) -> InlineFlowLayout {
    let mut flow = Flow {
        layout: InlineFlowLayout::default(),
        line_start: 0,
        line_size: size(Pixels::ZERO, line_height),
        line_height,
        wrap_width,
        window,
    };
    for (item_ix, item) in items.iter().enumerate() {
        match item {
            MeasureItem::Text(run) => {
                let mut start = 0;
                if run.code_style.is_none() {
                    for (at, _) in run.text.match_indices('\n') {
                        flow.text(item_ix, run, start..at, text_style);
                        flow.finish_line();
                        start = at + 1;
                    }
                }
                flow.text(item_ix, run, start..run.text.len(), text_style);
            }
            MeasureItem::Element(measured) | MeasureItem::Badge(measured) => {
                let mut size = *measured;
                if matches!(item, MeasureItem::Badge(_))
                    && let Some(width) = wrap_width
                {
                    size.width = size.width.min(width);
                }
                flow.push(item_ix, 0..0, size);
            }
        }
    }
    if flow.line_start < flow.layout.fragments.len() {
        flow.finish_line();
    }
    flow.layout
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

fn slice_ranges<T: Clone>(
    ranges: &[(Range<usize>, T)],
    slice: &Range<usize>,
) -> Vec<(Range<usize>, T)> {
    ranges
        .iter()
        .filter_map(|(range, value)| {
            let start = range.start.max(slice.start);
            let end = range.end.min(slice.end);
            (start < end).then(|| (start - slice.start..end - slice.start, value.clone()))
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
    let conversation = view.read(cx).conversation(cx);
    let chip = crate::mention_chip::chip(
        ("markdown-mention", ix),
        label.clone(),
        &target,
        conversation.as_ref(),
        false,
        cx,
    )
    .dbg("markdown-mention")
    .cursor_pointer();
    let menu = crate::mention_chip::menu(target.clone(), label.clone(), base_dir, conversation);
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
