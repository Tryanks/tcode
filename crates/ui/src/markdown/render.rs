use crate::ui_prelude::*;
use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

use crate::highlight::HighlightTheme;
use crate::scene::RunStyle;
use crate::scene::{ImageFit, PointerButton, em};
use crate::widgets::copy::copy_button;
use crate::widgets::menu::ContextMenuExt as _;

use crate::highlight;

use super::{
    fitted_image::FittedImage,
    inline::{Inline, InlineState},
    inline_flow::{InlineCodeStyle, InlineFlow, InlineFlowItem, TextRun, image_with_actions},
    mermaid,
    nodes::{BlockNode, CodeBlock, ColumnAlign, HeldHighlights, Paragraph, Table, TextMark},
    selection::RunOrigin,
    state::{MarkdownState, PendingContextTarget},
    utils::list_item_prefix,
};

const BLOCK_OVERDRAW: f32 = 300.;
const CODE_LINES_PER_ITEM: usize = 32;
const LIST_ITEMS_PER_ITEM: usize = 8;
const TABLE_BORDER_PX: f32 = 1.;
pub(super) const BLOCK_GAP: f32 = 14.;
pub(super) const CODE_BLOCK_RADIUS: f32 = 12.;
pub(super) const CODE_BLOCK_PADDING: f32 = 14.;
type HighlightRuns = Vec<(Range<usize>, RunStyle)>;
type SharedHighlightRuns = Arc<highlight::HighlightedSource>;
type LinkRuns = Vec<(Range<usize>, super::nodes::LinkMark)>;
type FontOverrides = Vec<(Range<usize>, SmolStr)>;
type ParagraphTextStyle = (String, LinkRuns, HighlightRuns, FontOverrides);
type MarkRuns = (LinkRuns, HighlightRuns, FontOverrides);

#[derive(Clone)]
struct RenderOptions {
    path: String,
    in_list: bool,
    ordered: bool,
    list_start: u32,
    depth: usize,
    is_last: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            path: "root".to_string(),
            in_list: false,
            ordered: false,
            list_start: 1,
            depth: 0,
            is_last: true,
        }
    }
}

impl RenderOptions {
    fn child(&self, ix: usize, is_last: bool) -> Self {
        Self {
            path: format!("{}-{ix}", self.path),
            is_last,
            ..self.clone()
        }
    }

    fn gap(&self) -> f32 {
        if self.in_list || self.is_last {
            0.
        } else {
            BLOCK_GAP
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RootItem {
    pub(super) block: usize,
    pub(super) span: Option<Range<usize>>,
}

pub(super) fn push_root_items(blocks: &[BlockNode], first_block: usize, items: &mut Vec<RootItem>) {
    for (offset, block) in blocks.iter().enumerate() {
        let block_ix = first_block + offset;
        let (len, per_item) = match block {
            BlockNode::CodeBlock(code)
                if mermaid::is_mermaid(code.lang.as_deref())
                    || super::math::is_math(code.lang.as_deref()) =>
            {
                (0, 1)
            }
            BlockNode::CodeBlock(code) => (code.prepared().lines.len(), CODE_LINES_PER_ITEM),
            BlockNode::List { children, .. } => (children.len(), LIST_ITEMS_PER_ITEM),
            _ => (0, 1),
        };
        if len <= per_item {
            items.push(RootItem {
                block: block_ix,
                span: None,
            });
            continue;
        }
        items.extend((0..len).step_by(per_item).map(|start| RootItem {
            block: block_ix,
            span: Some(start..(start + per_item).min(len)),
        }));
    }
}

pub(super) fn item_renders_alike(
    old: &BlockNode,
    old_is_last: bool,
    new: &BlockNode,
    new_is_last: bool,
    item: &RootItem,
) -> bool {
    let Some(span) = item.span.clone() else {
        return old == new && old_is_last == new_is_last;
    };
    let same_end = |old_len: usize, new_len: usize| {
        let (old_final, new_final) = (span.end == old_len, span.end == new_len);
        old_final == new_final && (!old_final || old_is_last == new_is_last)
    };
    match (old, new) {
        (BlockNode::CodeBlock(old), BlockNode::CodeBlock(new)) => {
            let (old_code, new_code) = (old.prepared(), new.prepared());
            old.lang == new.lang
                && same_end(old_code.lines.len(), new_code.lines.len())
                && span.end <= old_code.lines.len()
                && span.end <= new_code.lines.len()
                && span
                    .clone()
                    .all(|ix| old_code.line(ix) == new_code.line(ix))
        }
        (
            BlockNode::List {
                children: old_items,
                ordered: old_ordered,
                start: old_start,
            },
            BlockNode::List {
                children: new_items,
                ordered: new_ordered,
                start: new_start,
            },
        ) => {
            old_ordered == new_ordered
                && old_start == new_start
                && same_end(old_items.len(), new_items.len())
                && old_items.get(span.clone()) == new_items.get(span)
        }
        _ => false,
    }
}

pub(super) fn render_root(
    node: Rc<BlockNode>,
    items: Rc<[RootItem]>,
    heights: Rc<RefCell<ItemHeights>>,
    state: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    if !matches!(*node, BlockNode::Root { .. }) {
        return render_block(&node, RenderOptions::default(), state, window, cx);
    }
    let owner = state.clone();
    Widget::build(move |window, cx| {
        let heights_for_rows = heights.clone();
        let heights_for_view = heights.clone();
        let id = owner.id();
        let mut body = vstack()
            .id("root")
            .fill_width()
            .on_children_layout(move |rows, _, cx| {
                let mut saved = heights_for_rows.borrow_mut();
                if saved.heights.len() != rows.len() {
                    return;
                }
                for (height, row) in saved.heights.iter_mut().zip(rows) {
                    *height = Some(row.height);
                }
                if saved.update_visible() {
                    cx.redraw(id);
                }
            })
            .on_geometry(move |geometry, w, cx| {
                if !geometry.arranged {
                    return;
                }
                let mut saved = heights_for_view.borrow_mut();
                let size = (geometry.size.width, w.scale_factor());
                let resize = saved.width_scale.is_some_and(|old| old != size);
                saved.width_scale = Some(size);
                let offset = geometry.visible.y - geometry.bounds.y;
                saved.viewport = Some(
                    offset - BLOCK_OVERDRAW..offset + geometry.visible.height + BLOCK_OVERDRAW,
                );
                if resize {
                    saved.heights.fill(None);
                    cx.redraw(id);
                } else if saved.update_visible() {
                    cx.redraw(id);
                }
            });
        for ix in 0..items.len() {
            let hidden = heights.borrow().spacer(ix);
            let row = match hidden {
                Some(height) => block().fill_width().height(height).fixed().widget(),
                None => render_root_item(&node, &items, ix, &owner, window, cx),
            };
            body = body.child(row);
        }
        body.widget()
    })
}

pub(super) fn item_at(items: &[RootItem], path: &[u32], line: u32) -> usize {
    let block = path[0] as usize;
    let first = items.partition_point(|item| item.block < block);
    let place = path.get(1).copied().unwrap_or(line) as usize;
    items[first..]
        .iter()
        .position(|item| {
            item.block == block && item.span.as_ref().is_some_and(|s| s.contains(&place))
        })
        .map_or(first, |offset| first + offset)
}

pub(super) fn draws_no_text(root: &BlockNode, item: &RootItem) -> bool {
    let BlockNode::Root { children } = root else {
        return false;
    };
    matches!(
        &children[item.block],
        BlockNode::CodeBlock(code)
            if mermaid::is_mermaid(code.lang.as_deref()) || super::math::is_math(code.lang.as_deref())
    ) || matches!(
        &children[item.block],
        BlockNode::Directive { directive, .. } if !directive.draws_text()
    )
}

pub(super) fn root_block_of(path: &str) -> Option<usize> {
    let rest = path.strip_prefix("root-")?;
    let end = rest
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

pub(super) struct ItemHeights {
    width_scale: Option<(f32, f32)>,
    heights: Vec<Option<f32>>,
    viewport: Option<Range<f32>>,
    visible: Range<usize>,
}

impl ItemHeights {
    pub(super) fn new(count: usize) -> Self {
        Self {
            width_scale: None,
            heights: vec![None; count],
            viewport: None,
            visible: 0..count,
        }
    }
    pub(super) fn splice(&mut self, start: usize, count: usize) {
        self.heights.truncate(start);
        self.heights.resize(count, None);
    }
    pub(super) fn reset(&mut self, count: usize) {
        *self = Self::new(count);
    }
    pub(super) fn invalidate(&mut self, items: Range<usize>) {
        self.heights[items].fill(None);
    }
    pub(super) fn total(&self) -> f32 {
        self.top_of(self.heights.len())
    }
    pub(super) fn top_of(&self, ix: usize) -> f32 {
        self.heights[..ix.min(self.heights.len())]
            .iter()
            .flatten()
            .sum()
    }
    fn spacer(&self, index: usize) -> Option<f32> {
        if self.visible.contains(&index) {
            None
        } else {
            self.heights.get(index).copied().flatten()
        }
    }
    fn update_visible(&mut self) -> bool {
        let Some(viewport) = &self.viewport else {
            return false;
        };
        if self.heights.iter().any(Option::is_none) {
            return false;
        }
        let (mut top, mut start, mut end) = (0., 0, 0);
        for (index, height) in self.heights.iter().enumerate() {
            if top <= viewport.end {
                end = index + 1;
            }
            top += height.unwrap_or_default();
            if top < viewport.start {
                start = index + 1;
            }
        }
        let visible = start..end.max(start);
        if self.visible == visible {
            return false;
        }
        self.visible = visible;
        true
    }
}

fn render_root_item(
    root: &BlockNode,
    items: &[RootItem],
    ix: usize,
    state: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let BlockNode::Root { children } = root else {
        unreachable!("the root list renders the children of a root")
    };
    let item = &items[ix];
    let options = RenderOptions::default().child(item.block, item.block + 1 == children.len());
    let content = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match (&children[item.block], item.span.clone()) {
            (BlockNode::CodeBlock(code), Some(span)) => {
                render_code_block(code, Some(span), &options, state, window, cx)
            }
            (
                BlockNode::List {
                    children,
                    ordered,
                    start,
                },
                Some(span),
            ) => render_list(children, *ordered, *start, span, options, state, window, cx),
            (block, _) => render_block(block, options, state, window, cx),
        }
    })) {
        Ok(content) => content,
        Err(_) => {
            log::error!("markdown block render panicked; falling back to plain text");
            state.read(cx).mark_render_fallback();
            window.refresh();
            crate::empty()
        }
    };
    block()
        .fill_width()
        .fixed()
        .child(content)
        .dbg(format!("markdown-block-{ix}"))
        .widget()
}

fn render_block(
    node: &BlockNode,
    options: RenderOptions,
    state: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let gap = options.gap();
    match node {
        BlockNode::Root { children, .. } => {
            let len = children.len();
            vstack()
                .id(options.path.clone())
                .fill_width()
                .children(children.iter().enumerate().map(|(ix, child)| {
                    render_block(child, options.child(ix, ix + 1 == len), state, window, cx)
                }))
                .widget()
        }
        BlockNode::Paragraph(paragraph) => block()
            .id(options.path.clone())
            .fill_width()
            .pad_bottom(gap)
            .whitespace_normal()
            .child(
                pending_images(paragraph, &options.path, state, window, cx)
                    .unwrap_or_else(|| render_paragraph(paragraph, &options.path, state, cx)),
            )
            .widget(),
        BlockNode::Heading {
            level, children, ..
        } => {
            let (scale, weight) = match level {
                1 => (2., 700),
                2 => (1.5, 600),
                3 => (1.25, 600),
                4 => (1.125, 600),
                5 => (1., 600),
                6 => (1., 500),
                _ => (1., 400),
            };
            let typography = &cx.theme().tokens.typography;
            let size = if state.read(cx).compact_headings {
                match level {
                    1 => typography.lg.size,
                    2 => typography.md.size,
                    _ => typography.sm.size,
                }
            } else {
                typography.md.size * scale
            };
            block()
                .id(options.path.clone())
                .pad_bottom(em(0.3))
                .whitespace_normal()
                .text_size(size)
                .font_weight(weight)
                .child(render_paragraph(children, &options.path, state, cx))
                .widget()
        }
        BlockNode::Blockquote { children, .. } => {
            let len = children.len();
            block()
                .id(options.path.clone())
                .fill_width()
                .pad_bottom(gap)
                .child(
                    vstack()
                        .fill_width()
                        .muted_fg(cx)
                        .border_left(3.)
                        .border_color(cx.theme().secondary_active)
                        .pad_x(16.0)
                        .children(children.iter().enumerate().map(|(ix, child)| {
                            render_block(child, options.child(ix, ix + 1 == len), state, window, cx)
                        })),
                )
                .widget()
        }
        BlockNode::List {
            children,
            ordered,
            start,
        } => render_list(
            children,
            *ordered,
            *start,
            0..children.len(),
            options,
            state,
            window,
            cx,
        ),
        BlockNode::ListItem { .. } => render_list_item(node, 0, options, state, window, cx),
        BlockNode::CodeBlock(code) => render_code_block(code, None, &options, state, window, cx),
        BlockNode::Directive {
            directive,
            children,
        } => {
            let len = children.len();
            let drawn = if directive.draws_text() {
                children
                    .iter()
                    .enumerate()
                    .map(|(ix, child)| {
                        let mut options = options.child(ix, ix + 1 == len);
                        options.in_list = true;
                        render_block(child, options, state, window, cx)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            block()
                .id(options.path.clone())
                .fill_width()
                .pad_bottom(gap)
                .child(super::directive_view::block(
                    directive,
                    &options.path,
                    drawn,
                    state,
                    window,
                    cx,
                ))
                .widget()
        }
        BlockNode::Table(table) => render_table(table, &options, state, window, cx),
        BlockNode::HorizontalRule => block()
            .id(options.path)
            .pad_bottom(gap)
            .child(
                block()
                    .height(2.)
                    .fill_width()
                    .background(cx.theme().border),
            )
            .widget(),
        BlockNode::Unknown => crate::empty(),
    }
}

fn pending_images(
    paragraph: &Paragraph,
    path: &str,
    state: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Widget> {
    let resolver = state.read(cx).image_resolver.clone()?;
    if paragraph
        .children
        .iter()
        .any(|child| !child.text.is_empty())
    {
        return None;
    }
    let images: Vec<_> = paragraph
        .children
        .iter()
        .filter_map(|child| child.image.as_ref())
        .collect();
    let pending: Vec<_> = images
        .iter()
        .map(|image| (resolver.pending)(image.url.as_ref(), &image.title(), window, cx))
        .collect();
    if pending.iter().all(Option::is_none) {
        return None;
    }
    Some(
        vstack()
            .fill_width()
            .gap(4.0)
            .children(
                images
                    .into_iter()
                    .zip(pending)
                    .enumerate()
                    .map(|(ix, (image, pending))| {
                        let slot = format!("{path}/image/{ix}/slot");
                        let standing = pending.is_some();
                        let arrived = state.read(cx).motion().transition(
                            slot.clone(),
                            if standing { 0f32 } else { 1. },
                            window,
                            cx,
                        );
                        let content = pending.unwrap_or_else(|| {
                            let source = state.read(cx).image_source(&image.url);
                            block()
                                .fill_width()
                                .opacity(arrived)
                                .child(FittedImage::new(
                                    source.clone(),
                                    crate::scene::picture(source)
                                        .object_fit(ImageFit::Contain)
                                        .with_fallback(crate::image_viewer::unpreviewed(
                                            true, true, cx,
                                        )),
                                    state,
                                    format!("{path}/image/{ix}"),
                                    cx,
                                ))
                                .widget()
                        });
                        crate::motion::SizeGlide::new(&state.read(cx).glide(&slot), content)
                            .on_change(standing as u64)
                            .widget()
                    }),
            )
            .widget(),
    )
}

fn render_paragraph(
    paragraph: &Paragraph,
    id: &str,
    view: &Model<MarkdownState>,
    cx: &mut ClientUi,
) -> Widget {
    let has_image = paragraph.children.iter().any(|child| child.image.is_some());
    let has_text = paragraph
        .children
        .iter()
        .any(|child| !child.text.is_empty());
    let has_inline_badge = paragraph.children.iter().any(|child| {
        child.directive.is_some()
            || super::image_link::for_node(child).is_some()
            || super::link_target::mention_for_node(child).is_some()
            || super::link_target::quote_for_node(child).is_some()
    });
    if (has_image && has_text)
        || has_inline_badge
        || paragraph.children.iter().any(|child| child.math.is_some())
    {
        return InlineFlow::new(
            id.to_string(),
            super::selection::render_path(id),
            view.clone(),
            inline_flow_items(paragraph, id, cx),
        )
        .widget();
    }
    if has_image {
        let images = paragraph
            .children
            .iter()
            .filter_map(|child| child.image.as_ref());
        let view = view.clone();
        return hstack()
            .id(id.to_string())
            .flex_wrap()
            .gap(4.0)
            .children(images.enumerate().map(move |(ix, image)| {
                let image_owner = view.clone();
                let path = format!("{id}/image/{ix}");
                image_with_actions(
                    ix,
                    &view,
                    (&image.url, image.link.as_ref(), &image.title()),
                    true,
                    |image, source, cx| FittedImage::new(source, image, &image_owner, path, cx),
                    cx,
                )
            }))
            .widget();
    }

    let (text, links, highlights, fonts) = paragraph_text_style(paragraph, cx);
    paragraph.state.lock().unwrap().set_text(text.into());
    Inline::new(
        id.to_string(),
        view.clone(),
        paragraph.state.clone(),
        links,
        highlights,
        fonts,
    )
    .origin(Some(RunOrigin::new(super::selection::render_path(id))))
    .widget()
}

fn extend_links(
    links: &mut LinkRuns,
    more: impl IntoIterator<Item = (Range<usize>, super::nodes::LinkMark)>,
) {
    for (range, link) in more {
        if let Some((last_range, last_link)) = links.last_mut()
            && last_range.end == range.start
            && *last_link == link
        {
            last_range.end = range.end;
        } else {
            links.push((range, link));
        }
    }
}

fn paragraph_text_style(paragraph: &Paragraph, cx: &mut ClientUi) -> ParagraphTextStyle {
    let mut text = String::new();
    let mut links = Vec::new();
    let mut highlights = Vec::new();
    let mut fonts = Vec::new();
    for child in &paragraph.children {
        let offset = text.len();
        text.push_str(&child.text);
        let (node_links, node_highlights, node_fonts) = marks_for_node(&child.marks, offset, cx);
        extend_links(&mut links, node_links);
        highlights = crate::scene::overlay_runs(highlights, node_highlights).collect();
        fonts.extend(node_fonts);
    }
    (text, links, highlights, fonts)
}

fn marks_for_node(
    marks: &[(Range<usize>, TextMark)],
    offset: usize,
    cx: &mut ClientUi,
) -> MarkRuns {
    let links = Vec::new();
    let mut highlights = Vec::new();
    let mut fonts = Vec::new();
    for (range, mark) in marks {
        let range = (offset + range.start)..(offset + range.end);
        let mut highlight = RunStyle::default();
        if mark.bold {
            highlight.weight = Some(700);
        }
        if mark.italic {
            highlight.italic = Some(true);
        }
        if mark.strikethrough {
            highlight.strike = true;
        }
        if mark.code {
            highlight.background = Some(cx.theme().muted);
            fonts.push((range.clone(), cx.theme().mono_font_family.clone()));
        }
        if let Some(_link) = mark.link.clone() {
            highlight.color = Some(cx.theme().link);
            highlight.underline = true;
        }
        highlights.push((range, highlight));
    }
    (links, highlights, fonts)
}

fn inline_flow_items(paragraph: &Paragraph, id: &str, cx: &mut ClientUi) -> Vec<InlineFlowItem> {
    struct TextAcc {
        items: Vec<InlineFlowItem>,
        text: String,
        links: LinkRuns,
        highlights: HighlightRuns,
        state: Option<Arc<std::sync::Mutex<InlineState>>>,
        base: usize,
        fallback: Arc<std::sync::Mutex<InlineState>>,
    }
    impl TextAcc {
        fn flush(&mut self) {
            if self.text.is_empty() {
                return;
            }
            let state = self.state.take().unwrap_or_else(|| self.fallback.clone());
            state.lock().unwrap().set_text(self.text.clone().into());
            self.items.push(InlineFlowItem::Text {
                state,
                base: self.base,
                run: TextRun {
                    text: std::mem::take(&mut self.text).into(),
                    links: std::mem::take(&mut self.links),
                    highlights: std::mem::take(&mut self.highlights),
                    code_style: None,
                },
            });
        }
        fn push_run(
            &mut self,
            start: usize,
            slice: &str,
            marks: &[(Range<usize>, TextMark)],
            state: impl FnOnce() -> Arc<std::sync::Mutex<InlineState>>,
            cx: &mut ClientUi,
        ) {
            if self.text.is_empty() {
                self.state = Some(state());
                self.base = start;
            }
            let offset = self.text.len();
            self.text.push_str(slice);
            let (node_links, node_highlights, _) = marks_for_node(marks, offset, cx);
            extend_links(&mut self.links, node_links);
            self.highlights =
                crate::scene::overlay_runs(std::mem::take(&mut self.highlights), node_highlights)
                    .collect();
        }
    }
    let code_run = |text: SmolStr, marks: &[(Range<usize>, TextMark)], cx: &mut ClientUi| {
        let (links, highlights, _) = marks_for_node(marks, 0, cx);
        TextRun {
            text,
            links,
            highlights: crate::scene::overlay_runs(std::iter::empty(), highlights).collect(),
            code_style: Some(InlineCodeStyle {
                font_family: cx.theme().mono_font_family.clone(),
                font_size: cx.theme().tokens.typography.mono_md.size,
                background: cx.theme().muted,
                radius: crate::material::radius_chip(cx),
            }),
        }
    };
    let mut acc = TextAcc {
        items: Vec::new(),
        text: String::new(),
        links: Vec::new(),
        highlights: Vec::new(),
        state: None,
        base: 0,
        fallback: paragraph.state.clone(),
    };
    let mut child_end = 0;
    for (ix, child) in paragraph.children.iter().enumerate() {
        let child_start = child_end;
        child_end += child.rendered_text().len();
        if let Some(math) = &child.math {
            acc.flush();
            acc.items.push(InlineFlowItem::Math {
                math: math.clone(),
                state: child.state.clone(),
                base: child_start,
                path: format!("{id}-math-{ix}"),
            });
            continue;
        }
        if let Some(directive) = &child.directive {
            acc.flush();
            acc.items.push(InlineFlowItem::Directive(directive.clone()));
            continue;
        }
        if let Some((url, label)) = super::link_target::mention_for_node(child) {
            acc.flush();
            acc.items.push(InlineFlowItem::Mention {
                url: url.into(),
                label: label.into(),
            });
            continue;
        }
        if let Some(quote) = super::link_target::quote_for_node(child) {
            acc.flush();
            acc.items.push(InlineFlowItem::Quote {
                source: quote.source,
                text: quote.text.into(),
            });
            continue;
        }
        if let Some(link) = super::image_link::for_node(child) {
            acc.flush();
            acc.items.push(InlineFlowItem::ImageLink {
                url: link.url.clone(),
                label: child.text.clone(),
            });
            continue;
        }
        if let Some(image) = &child.image {
            acc.flush();
            acc.items.push(InlineFlowItem::Image {
                url: image.url.clone(),
                link: image.link.clone(),
                title: image.title(),
            });
            continue;
        }
        if child.marks.iter().any(|(_, mark)| mark.code) {
            if child.marks.len() == 1
                && child.marks[0].0 == (0..child.text.len())
                && child.marks[0].1.code
            {
                acc.flush();
                child.state.lock().unwrap().set_text(child.text.clone());
                acc.items.push(InlineFlowItem::Text {
                    state: child.state.clone(),
                    base: child_start,
                    run: code_run(child.text.clone(), &child.marks, cx),
                });
                continue;
            }
            let len = child.text.len();
            for (range, mark) in &child.marks {
                let start = child.text.floor_char_boundary(range.start.min(len));
                let end = child.text.ceil_char_boundary(range.end.min(len));
                if start >= end {
                    continue;
                }
                let slice = &child.text[start..end];
                let slice_marks = [(0..slice.len(), mark.clone())];
                if mark.code {
                    acc.flush();
                    let shared: SmolStr = slice.to_string().into();
                    acc.items.push(InlineFlowItem::Text {
                        state: InlineState::shared(shared.clone()),
                        base: child_start + start,
                        run: code_run(shared, &slice_marks, cx),
                    });
                } else {
                    acc.push_run(
                        child_start + start,
                        slice,
                        &slice_marks,
                        || InlineState::shared(SmolStr::default()),
                        cx,
                    );
                }
            }
            continue;
        }
        acc.push_run(
            child_start,
            &child.text,
            &child.marks,
            || child.state.clone(),
            cx,
        );
    }
    acc.flush();
    acc.items
}

fn span_id(path: &str, span: &Range<usize>) -> SmolStr {
    if span.start == 0 {
        path.to_string().into()
    } else {
        format!("{path}@{}", span.start).into()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_list(
    items: &[BlockNode],
    ordered: bool,
    start: u32,
    span: Range<usize>,
    options: RenderOptions,
    state: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let len = items.len();
    vstack()
        .id(span_id(&options.path, &span))
        .fill_width()
        .when(span.end == len, |list| list.pad_bottom(options.gap()))
        .children(items[span.clone()].iter().zip(span).map(|(item, ix)| {
            render_list_item(
                item,
                ix,
                RenderOptions {
                    ordered,
                    list_start: start,
                    is_last: ix + 1 == len,
                    path: format!("{}-{ix}", options.path),
                    ..options.clone()
                },
                state,
                window,
                cx,
            )
        }))
        .widget()
}

fn render_list_item(
    item: &BlockNode,
    index: usize,
    options: RenderOptions,
    state: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let BlockNode::ListItem {
        children,
        spread,
        checked,
        ..
    } = item
    else {
        return crate::empty();
    };
    let mut rows = Vec::new();
    for (ix, child) in children.iter().enumerate() {
        let child_options = RenderOptions {
            path: format!("{}-{ix}", options.path),
            in_list: true,
            depth: options.depth + 1,
            is_last: true,
            ..options.clone()
        };
        match child {
            BlockNode::Paragraph(_) if ix == 0 => {
                let marker_opacity = {
                    let origin = RunOrigin::new(super::selection::render_path(&child_options.path));
                    let fades = state.read(cx).fades(&origin, 1);
                    super::stream_fade::surround_opacity(&fades, 1)
                };
                let content =
                    block()
                        .grow_min()
                        .child(render_block(child, child_options, state, window, cx));
                rows.push(
                    hstack()
                        .full_min()
                        .items_start()
                        .child_if(checked.is_none(), || {
                            block()
                                .fixed()
                                .opacity(marker_opacity)
                                .child(list_item_prefix(
                                    index,
                                    options.ordered,
                                    options.list_start,
                                    options.depth,
                                ))
                        })
                        .when_some(*checked, |this, checked| {
                            this.child(
                                block()
                                    .opacity(marker_opacity)
                                    .margin_top(em(0.35))
                                    .margin_right(6.0)
                                    .size(em(0.875))
                                    .center()
                                    .round(3.)
                                    .border(1.)
                                    .border_color(cx.theme().primary)
                                    .when(checked, |this| {
                                        this.background(cx.theme().primary)
                                            .ink(cx.theme().primary_foreground)
                                            .text_size(12.)
                                            .child("✓")
                                    }),
                            )
                        })
                        .child(content),
                );
            }
            BlockNode::List { .. } => rows.push(block().margin_left(em(1.)).child(render_block(
                child,
                child_options,
                state,
                window,
                cx,
            ))),
            _ => rows.push(block().fill_width().pad_left(em(1.25)).child(render_block(
                child,
                child_options,
                state,
                window,
                cx,
            ))),
        }
    }
    vstack()
        .id(options.path.clone())
        .full_min()
        .when(*spread, |this| this.gap(8.0))
        .children(rows)
        .widget()
}

fn cached_highlights(code: &CodeBlock, theme: &HighlightTheme) -> SharedHighlightRuns {
    let prepared = code.prepared();
    let language = code.lang.clone().unwrap_or_else(|| "text".into());
    let mut cache = prepared.highlights.lock().unwrap();
    if let Some((cached_theme, held)) = cache.as_ref()
        && cached_theme == theme
        && let Some(runs) = held.get()
    {
        return runs;
    }
    let previous = prepared.previous_highlights.lock().unwrap().take();
    let (runs, held) = match previous {
        Some(previous) => {
            let runs = Arc::new(highlight::HighlightedSource::new(
                prepared.text.clone(),
                language,
                theme,
                Some(&previous),
            ));
            (runs.clone(), HeldHighlights::Own(runs))
        }
        None => {
            let runs = highlight::highlighted(prepared.text.clone(), language, theme);
            let held = HeldHighlights::Shared(Arc::downgrade(&runs));
            (runs, held)
        }
    };
    *cache = Some((theme.clone(), held));
    runs
}

fn render_code_lines(
    code: &CodeBlock,
    span: Range<usize>,
    path: &str,
    view: &Model<MarkdownState>,
    cx: &mut ClientUi,
) -> Widget {
    let scroll = view.read(cx).code_scroll(path);
    let viewport_id = ss!("{path}-lines@{}", span.start);
    let path = super::selection::render_path(path);
    let prepared = code.prepared();
    let highlighted = cached_highlights(code, &cx.theme().highlight_theme);
    let mut rendered_lines = Vec::with_capacity(span.len());
    let mono_font_family = cx.theme().mono_font_family.clone();
    for ix in span {
        let line = prepared.lines[ix].clone();
        let runs = highlighted.runs_between(line.start, line.end);
        let line_state = InlineState::shared(prepared.text[line].to_string().into());
        let line = block()
            .id(("code-line", ix))
            .min_height(18.)
            .single_line()
            .font_family(mono_font_family.clone())
            .text_size(cx.theme().tokens.typography.mono_md.size)
            .child(
                Inline::new(ix, view.clone(), line_state, Vec::new(), runs, Vec::new())
                    .origin(Some(RunOrigin::new(path.clone()).line(ix as u32))),
            )
            .dbg(format!("markdown-code-line-{ix}"));
        rendered_lines.push(line);
    }
    let lines = vstack()
        .fixed()
        .min_width(scroll.width.get())
        .children(rendered_lines);
    let (width, entity) = (scroll.width.clone(), view.id());
    block()
        .fill_width()
        .horizontal()
        .on_children_layout(move |bounds, _, cx| {
            let laid_out = bounds.first().map_or(0., |lines| lines.width);
            if laid_out > width.get() {
                width.set(laid_out);
                cx.invalidate(entity);
            }
        })
        .id(viewport_id)
        .overflow_x_scroll_area()
        .track_scroll(&scroll.handle)
        .child(lines)
        .widget()
}

fn render_code_block(
    code: &CodeBlock,
    span: Option<Range<usize>>,
    options: &RenderOptions,
    view: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let prepared = code.prepared();
    let code_text = prepared.text.as_ref();
    let span = span.unwrap_or(0..prepared.lines.len());
    if mermaid::is_mermaid(code.lang.as_deref()) {
        let lines =
            |cx: &mut ClientUi| render_code_lines(code, span.clone(), &options.path, view, cx);
        return mermaid::block(
            code,
            &options.path,
            options.is_last,
            lines,
            view,
            window,
            cx,
        );
    }
    let (first, last) = (span.start == 0, span.end == prepared.lines.len());
    let lines = render_code_lines(code, span.clone(), &options.path, view, cx);
    let radius = CODE_BLOCK_RADIUS;
    let source = &code.code;
    let whole_code: SmolStr = source
        .strip_suffix('\n')
        .map_or(source.as_ref(), |code| {
            code.strip_suffix('\r').unwrap_or(code)
        })
        .to_string()
        .into();
    let context_view = view.clone();
    let lang = code.lang.clone();
    let is_math = super::math::is_math(code.lang.as_deref());
    let copy = (first && !is_math).then(|| {
        let copied = view.read(cx).copied.is(&options.path);
        let compact = crate::window_seam::window_is_compact(window, cx);
        let buttons = view.read(cx).motion();
        let (view, path, code) = (view.clone(), options.path.clone(), whole_code.clone());
        let button = copy_button(
            &format!("code-{}", options.path),
            copied,
            compact,
            move |_, _, cx| {
                cx.stop_propagation();
                view.update(cx, |state, cx| {
                    state.copy_code(path.clone(), code.to_string(), cx)
                });
            },
            cx,
        )
        .motion(&buttons)
        .context_menu(clone_move!(lang, whole_code => move |menu, _, cx| {
            super::view::code_items(menu, &whole_code, lang.as_deref(), cx)
        }))
        .touch(crate::window_seam::is_mobile(cx));
        let corner = block()
            .absolute()
            .top(4.0)
            .right(4.0)
            .round(crate::material::radius_card(cx))
            .background(cx.theme().muted)
            .child(button);
        let path = options.path.clone();
        corner.dbg(format!("markdown-code-copy-{path}"))
    });
    let content = block()
        .id(span_id(&options.path, &span))
        .when(last && !options.is_last, |block| {
            block.pad_bottom(BLOCK_GAP)
        })
        .when(!is_math, |block| {
            block.on_press(
                PointerButton::Secondary,
                update_cb!(context_view => |state, cx| {
                    state.set_pending_context(
                        Some(PendingContextTarget::CodeBlock {
                            code: whole_code.to_string(),
                            lang: lang.clone(),
                        }),
                        cx,
                    )
                }),
            )
        })
        .child(kids!(
            block()
                .pad_x(CODE_BLOCK_PADDING)
                .when(first, |block| {
                    block.pad_top(CODE_BLOCK_PADDING).round_top(radius)
                })
                .when(last, |block| {
                    block.pad_bottom(CODE_BLOCK_PADDING).round_bottom(radius)
                })
                .background(cx.theme().muted),
            lines,
            ..copy
        ))
        .widget();
    if is_math {
        super::math::block(
            code_text,
            &code.formula,
            content,
            &options.path,
            view,
            window,
            cx,
        )
    } else {
        content
    }
}

fn render_table(
    table: &Table,
    options: &RenderOptions,
    view: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let mut column_count = 0;
    for row in &table.children {
        column_count = column_count.max(row.children.len());
    }
    render_scroll_table(table, column_count, options, view, window, cx)
}

fn table_track_width(column_widths: &[f32]) -> f32 {
    column_widths.iter().sum::<f32>()
        + TABLE_BORDER_PX * (column_widths.len().saturating_sub(1).saturating_add(2) as f32)
}

#[allow(clippy::too_many_arguments)]
fn render_scroll_table(
    table: &Table,
    column_count: usize,
    options: &RenderOptions,
    view: &Model<MarkdownState>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    const CELL_PAD_PX: f32 = 16.;
    const CELL_MIN_PX: f32 = 48.;
    const COL_MIN_PX: f32 = 100.;

    let text_style = fuju::Font {
        family: cx.theme().font_family.as_str().into(),
        size: cx.theme().tokens.typography.md.size,
        ..Default::default()
    };
    let mut widths = vec![CELL_MIN_PX; column_count];
    for (row_ix, row) in table.children.iter().enumerate() {
        for (ix, cell) in row.children.iter().enumerate() {
            let Some(slot) = widths.get_mut(ix) else {
                continue;
            };
            let mut width = 0f32;
            let mut line_width = 0f32;
            for child in &cell.children.children {
                let mut run_style = text_style.clone();
                if row_ix == 0 {
                    run_style.weight = 600;
                }
                for (_, mark) in &child.marks {
                    if mark.bold {
                        run_style.weight = 700;
                    }
                    if mark.italic {
                        run_style.italic = true;
                    }
                    if mark.code {
                        run_style.family = cx.theme().mono_font_family.as_str().into();
                    }
                }
                for (line_ix, fragment) in child.text.split('\n').enumerate() {
                    if line_ix > 0 {
                        width = width.max(line_width);
                        line_width = 0.0;
                    }
                    if fragment.is_empty() {
                        continue;
                    }
                    line_width += window.fonts.measure(fragment, &run_style).width;
                }
            }
            width = width.max(line_width);
            *slot = slot.max(f32::from(width) + CELL_PAD_PX);
        }
    }
    let minimums = widths
        .iter()
        .map(|width| width.min(COL_MIN_PX))
        .collect::<Vec<_>>();
    let total_width = table_track_width(&minimums);
    let row_count = table.children.len();
    let rows = table
        .children
        .iter()
        .enumerate()
        .map(|(row_ix, row)| {
            block()
                .id(("table-row", row_ix))
                .fill_width()
                .horizontal()
                .when(row_ix == 0, |this| {
                    this.background(cx.theme().muted).font_weight(600)
                })
                .when(row_ix + 1 < row_count, |this| {
                    this.border_bottom(1.).border_color(cx.theme().border)
                })
                .children(row.children.iter().enumerate().map(|(ix, cell)| {
                    let align = table.column_align(ix);
                    let width = widths.get(ix).copied().unwrap_or(CELL_MIN_PX);
                    let minimum = minimums.get(ix).copied().unwrap_or(CELL_MIN_PX);
                    let cell_content = block()
                        .min_width(0.0)
                        .child(render_paragraph(
                            &cell.children,
                            &format!("{}-{row_ix}-{ix}", options.path),
                            view,
                            cx,
                        ))
                        .dbg(format!("markdown-table-cell-content-{row_ix}-{ix}"));
                    block()
                        .id(("table-cell", ix))
                        .basis(width)
                        .flex_grow(width)
                        .min_width(minimum)
                        .whitespace_normal()
                        .horizontal()
                        .pad_x(8.0)
                        .pad_y(4.0)
                        .when(align == ColumnAlign::Center, |this| this.text_center())
                        .when(align == ColumnAlign::Right, |this| this.text_right())
                        .when(align == ColumnAlign::Center, |this| this.justify_center())
                        .when(align == ColumnAlign::Right, |this| this.justify_end())
                        .when(ix + 1 < row.children.len(), |this| {
                            this.border_right(1.).border_color(cx.theme().border)
                        })
                        .child(cell_content)
                }))
        })
        .collect::<Vec<_>>();
    let track = vstack()
        .min_width(crate::scene::fraction(1.))
        .width(total_width)
        .border(1.)
        .border_color(cx.theme().border)
        .round(crate::material::radius_card(cx))
        .clip()
        .children(rows);
    block()
        .id(options.path.clone())
        .fill_width()
        .pad_bottom(if options.is_last { 0. } else { BLOCK_GAP })
        .child(
            block()
                .id(ss!("{}-viewport", options.path))
                .fill_width()
                .overflow_x_scroll_area()
                .sideways_bar()
                .child(track)
                .child(crate::scroll::SidewaysBarRoom {
                    content_width: total_width,
                }),
        )
        .widget()
}
