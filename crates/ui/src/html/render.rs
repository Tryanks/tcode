use crate::ui_prelude::*;
use std::collections::HashSet;
use std::ops::Range;

use crate::scene::Length;
use crate::scene::RunStyle;
use crate::scene::{ImageFit, fraction};
use fuju::taffy::{
    self, GridPlacement,
    prelude::{auto, length, percent},
};
use fuju::taffy::{AlignItems, Overflow, Position};
use fuju::{Color, TextAlign};
use fuju::{LinearGradient, Rect};

use super::dom::{Document, ElementData, MAX_DEPTH, MAX_NODES, NodeId, NodeKind};
use super::style::{
    ComputedStyle, DisplayKind, GridColumns, GridTrack, ListStyleType, TextTransform,
    VerticalAlign, WhiteSpaceMode,
};
use super::svg::{MediaSlots, RasterKey, RasterState};
use super::text::{PageText, TextSink};
use super::{Computed, HtmlState, PictureOf};
use crate::theme::Theme;
use crate::widgets::checkbox::Checkbox;
use crate::widgets::progress::Progress;
use crate::widgets::tooltip::TooltipTrigger as _;

const MAX_COLSPAN: usize = 1000;
const MAX_COLUMNS: usize = 256;
const MAX_WORDS: usize = 20_000;
const MAX_MEASURED: usize = 4000;

pub(crate) enum Wanted {
    Svg {
        node: NodeId,
        key: RasterKey,
        scale: f32,
    },
    DataImage {
        node: NodeId,
        key: RasterKey,
    },
}

#[derive(Default)]
pub(crate) struct Frame {
    pub(crate) wanted: Vec<Wanted>,
    pub(crate) used: HashSet<RasterKey>,
    pub(crate) text: PageText,
}

struct RenderCtx<'a> {
    doc: &'a Document,
    computed: &'a Computed,
    media: &'a MediaSlots,
    theme: &'a Theme,
    viewport_width: f32,
    frame: Frame,
    text: TextSink,
    stretch: bool,
    capped: bool,
    words: usize,
}

pub(crate) fn render_document(
    state: &HtmlState,
    computed: &Computed,
    viewport_width: f32,
    cx: &ClientUi,
) -> (Widget, Frame) {
    let doc = &state.doc;
    let root_style = &computed.root;
    let mut ctx = RenderCtx {
        doc,
        computed,
        media: &state.media,
        theme: cx.theme(),
        viewport_width,
        frame: Frame::default(),
        text: TextSink::selecting(state.selecting()),
        stretch: false,
        capped: false,
        words: 0,
    };

    let children = render_children(&doc.roots, root_style, None, &mut ctx, cx);
    let root = kids!(
        vstack()
            .full_min()
            .ink(root_style.color)
            .font_family(root_style.font_family.clone())
            .text_size(root_style.font_size),
        ..children,
        ..left_out_notes(state, computed, cx)
    );

    ctx.frame.text = ctx.text.text;
    (root.widget(), ctx.frame)
}

fn left_out_notes(state: &HtmlState, computed: &Computed, cx: &ClientUi) -> Vec<Widget> {
    let notes = [
        (
            state.doc.left_out,
            "html-left-out-nodes",
            tr!("html.left_out_nodes", count = MAX_NODES),
        ),
        (
            state.doc.flattened,
            "html-left-out-depth",
            tr!("html.left_out_depth", count = MAX_DEPTH),
        ),
        (
            state.sheet.left_out || computed.left_out,
            "html-left-out-styles",
            tr!("html.left_out_styles"),
        ),
    ];
    notes
        .into_iter()
        .filter(|(said, _, _)| *said)
        .map(|(_, selector, note)| {
            block()
                .margin_top(8.0)
                .text_secondary(false, cx)
                .child(note.into_owned())
                .test_id(|| selector.to_owned())
                .widget()
        })
        .collect()
}

#[derive(Clone, Copy)]
struct ListContext {
    ordered: bool,
    index: usize,
    style: ListStyleType,
}

fn render_children(
    child_ids: &[NodeId],
    parent_style: &ComputedStyle,
    list_ctx: Option<ListContext>,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Vec<Widget> {
    let computed = ctx.computed;
    let mut out = Vec::new();
    let mut inline_run: Vec<NodeId> = Vec::new();
    let mut list_counter = list_ctx.map_or(1, |l| l.index);

    let is_grid = matches!(
        parent_style.display,
        DisplayKind::Grid | DisplayKind::InlineGrid
    );
    let is_flex = matches!(
        parent_style.display,
        DisplayKind::Flex | DisplayKind::InlineFlex
    );
    let is_flex_or_grid = is_flex || is_grid;
    let in_column = is_flex
        && matches!(
            parent_style.flex_direction,
            Some(fuju::taffy::FlexDirection::Column | fuju::taffy::FlexDirection::ColumnReverse)
        );
    let on_baseline =
        is_flex && !in_column && parent_style.align_items == Some(AlignItems::BASELINE);
    let across = |item: Widget, own: Option<AlignItems>| match own
        .or(parent_style.justify_items)
        .filter(|_| is_grid)
    {
        Some(AlignItems::CENTER) => block()
            .horizontal()
            .min_width(0.0)
            .justify_center()
            .child(item)
            .widget(),
        Some(AlignItems::FLEX_END) => block()
            .horizontal()
            .min_width(0.0)
            .justify_end()
            .child(item)
            .widget(),
        Some(AlignItems::FLEX_START) => block().horizontal().min_width(0.0).child(item).widget(),
        _ => item,
    };

    for &cid in child_ids {
        match &ctx.doc.nodes[cid].kind {
            NodeKind::Text(t) => {
                if is_flex_or_grid {
                    let normalized = normalize_text(t, parent_style.white_space);
                    let text = normalized.trim();
                    if !text.is_empty() {
                        let transformed = apply_text_transform(text, parent_style.text_transform);
                        let mut item = text_box(&transformed, parent_style.font_size);
                        if parent_style.white_space == WhiteSpaceMode::NoWrap {
                            item = item.single_line();
                        }
                        let item = item.child(ctx.text.run(transformed, Vec::new()));
                        out.push(across(item.widget(), None));
                    }
                } else {
                    inline_run.push(cid);
                }
            }
            NodeKind::Element(el) => {
                let Some(style) = computed.shown(cid) else {
                    continue;
                };
                if !is_flex_or_grid
                    && style.position != Position::Absolute
                    && (style.display.is_inline_like() || el.tag == "br")
                {
                    inline_run.push(cid);
                    continue;
                }
                if !inline_run.is_empty() {
                    if let Some(el) = render_inline_run(&inline_run, parent_style, ctx, cx) {
                        out.push(el);
                    }
                    inline_run.clear();
                }
                let item_list = list_ctx.map(|mut l| {
                    l.index = list_counter;
                    if el.tag == "li" {
                        list_counter = list_counter.saturating_add(1);
                    }
                    l
                });
                let held_across = style.align_self.or(parent_style.align_items);
                ctx.capped =
                    in_column && held_across.is_some_and(|across| across != AlignItems::STRETCH);
                if let Some(rendered) = render_element(cid, el, style, item_list, ctx, cx) {
                    let lifted = on_baseline
                        && style.position != Position::Absolute
                        && !has_text(ctx.doc, cid);
                    out.push(if lifted {
                        block()
                            .fixed()
                            .top(-baseline_from_bottom(parent_style))
                            .child(rendered)
                            .widget()
                    } else if style.position == Position::Absolute {
                        rendered
                    } else {
                        across(rendered, style.justify_self)
                    });
                }
            }
        }
    }

    if !inline_run.is_empty()
        && let Some(el) = render_inline_run(&inline_run, parent_style, ctx, cx)
    {
        out.push(el);
    }
    out
}

fn narrows(doc: &Document, computed: &Computed, id: NodeId, style: &ComputedStyle) -> bool {
    if matches!(style.overflow_x, Some(Overflow::Hidden | Overflow::Scroll)) {
        return true;
    }
    let wraps =
        style.white_space != WhiteSpaceMode::NoWrap && style.white_space != WhiteSpaceMode::Pre;
    doc.nodes[id]
        .children
        .iter()
        .any(|&child| match &doc.nodes[child].kind {
            NodeKind::Text(text) => wraps && can_wrap(text),
            NodeKind::Element(_) => computed
                .shown(child)
                .is_some_and(|style| narrows(doc, computed, child, style)),
        })
}

fn has_text(doc: &Document, id: NodeId) -> bool {
    doc.nodes[id]
        .children
        .iter()
        .any(|&child| match &doc.nodes[child].kind {
            NodeKind::Text(text) => !text.trim().is_empty(),
            NodeKind::Element(_) => has_text(doc, child),
        })
}

fn baseline_from_bottom(style: &ComputedStyle) -> f32 {
    let size = style.font_size;
    let line = match style.line_height {
        Some(Length::Fraction(share)) => share * size,
        Some(Length::Points(pixels)) => pixels,
        _ => 1.5 * size,
    };
    (line - 1.19 * size) / 2.0 + 0.24 * size
}

fn decorations(style: &ComputedStyle) -> Vec<Widget> {
    let mut out = Vec::new();
    if let Some(gradient) = &style.gradient {
        let gradient = gradient.clone();
        let mut under = block().absolute().top(0.0).left(0.0).fill().clip();
        style.apply_radii(&mut under.style().props.corners, None);
        let under = under.child(
            crate::scene::canvas(move |canvas| {
                let bounds = Rect::from(canvas.size);
                let horizontal = gradient.horizontal;
                let extent = f32::from(if horizontal {
                    bounds.width
                } else {
                    bounds.height
                });
                let tile = extent * gradient.tile;
                let angle = if horizontal { 90.0 } else { 180.0 };
                for index in 0..(1.0 / gradient.tile).ceil() as usize {
                    let origin = tile * index as f32;
                    let mut paint = |start: f32, end: f32, from: Color, to: Color| {
                        if end <= start || (from.a == 0 && to.a == 0) {
                            return;
                        }
                        let mut part = bounds;
                        if horizontal {
                            part.x += origin + start;
                            part.width = end - start;
                        } else {
                            part.y += origin + start;
                            part.height = end - start;
                        }
                        let brush = if from == to {
                            fuju::Brush::Solid(from)
                        } else {
                            LinearGradient::new(angle, from, to).brush(part)
                        };
                        canvas.fill_brush(part, fuju::Corners::ZERO, brush);
                    };
                    let mut previous = gradient.stops[0].0;
                    let mut start = 0.0;
                    for &(color, at) in &gradient.stops {
                        let end = (at.fraction * tile + at.pixels).clamp(start, tile);
                        paint(start, end, previous, color);
                        previous = color;
                        start = end;
                    }
                    paint(start, tile, previous, previous);
                }
            })
            .fill(),
        );
        out.push(under.widget());
    }
    for (side, width, color) in style.border_plan().strips {
        let strip = block().absolute().background(color);
        let strip = match side {
            0 => strip.top(0.0).left(0.0).fill_width().height(width),
            1 => strip.top(0.0).right(0.0).fill_height().width(width),
            2 => strip.bottom(0.0).left(0.0).fill_width().height(width),
            _ => strip.top(0.0).left(0.0).fill_height().width(width),
        };
        out.push(strip.widget());
    }
    out
}

fn render_element(
    node_id: NodeId,
    el: &ElementData,
    style: &ComputedStyle,
    list_ctx: Option<ListContext>,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Option<Widget> {
    let child = render_box(node_id, el, style, list_ctx, ctx, cx)?;
    Some(style.translate.apply(child))
}

fn render_box(
    node_id: NodeId,
    el: &ElementData,
    style: &ComputedStyle,
    list_ctx: Option<ListContext>,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Option<Widget> {
    let stretch = std::mem::take(&mut ctx.stretch);
    let capped = std::mem::take(&mut ctx.capped);
    match el.tag.as_str() {
        "svg" => return render_svg_element(node_id, el, style, ctx, cx),
        "img" => return render_img_element(node_id, el, style, ctx, cx),
        "hr" => return Some(render_hr(style, ctx)),
        "br" => return Some(block().height(style.font_size * 0.7).widget()),
        "progress" => return Some(render_progress(node_id, el, style, ctx)),
        "meter" => return Some(render_meter(node_id, el, style, ctx)),
        "input" => return Some(render_static_input(node_id, el, style, ctx)),
        "table" => return Some(render_table(node_id, style, ctx, cx)),
        "li" => return Some(render_list_item(node_id, el, style, list_ctx, ctx, cx)),
        "a" => return Some(render_link_element(node_id, el, style, ctx, cx)),
        _ => {}
    }

    if matches!(style.display, DisplayKind::Grid | DisplayKind::InlineGrid)
        && let Some(GridColumns::Tracks(tracks)) = &style.grid_columns
    {
        ctx.stretch = stretch;
        return Some(render_track_grid(node_id, style, tracks, ctx, cx));
    }

    let mut container = block();
    if narrows(ctx.doc, ctx.computed, node_id, style) {
        container = container.min_width(0.0);
    }
    style.apply_to(container.style(), ctx.viewport_width);
    if stretch {
        container.style().props.layout.flex_grow = 1.0;
    }
    if capped && style.max_width.is_none() {
        container.style().props.layout.max_size.width = taffy::prelude::percent(1.0);
    }
    if matches!(style.grid_columns, Some(GridColumns::AutoFit { .. })) {
        let items = ctx.doc.nodes[node_id]
            .children
            .iter()
            .filter(|&&child| match &ctx.doc.nodes[child].kind {
                NodeKind::Text(text) => !text.trim().is_empty(),
                NodeKind::Element(_) => ctx.computed.shown(child).is_some(),
            })
            .count();
        let count = style
            .column_count(ctx.viewport_width)
            .min(items.max(1) as u16);
        container.style().props.layout.grid_template_columns =
            taffy::style_helpers::evenly_sized_tracks(count);
    }

    let next_list_ctx = match el.tag.as_str() {
        "ul" => Some(ListContext {
            ordered: false,
            index: 1,
            style: style.list_style,
        }),
        "ol" => {
            let start = el
                .attr("start")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(1);
            Some(ListContext {
                ordered: true,
                index: start,
                style: style.list_style,
            })
        }
        _ => None,
    };

    if matches!(el.tag.as_str(), "ul" | "ol")
        && style.list_style == ListStyleType::None
        && el
            .inline_style
            .as_deref()
            .is_none_or(|s| !s.contains("padding"))
    {
        container.style().props.layout.padding.left = length(0.);
    }

    let mut children = decorations(style);
    let start = children.len();
    let before = ctx.computed.before(node_id);
    let after = ctx.computed.after(node_id);
    if let Some(before) = before {
        children.push(render_pseudo(before, ctx));
    }
    let outer_width = ctx.viewport_width;
    ctx.viewport_width = style.content_width(outer_width).max(120.0);
    children.extend(render_children(
        &ctx.doc.nodes[node_id].children,
        style,
        next_list_ctx,
        ctx,
        cx,
    ));
    ctx.viewport_width = outer_width;
    if let Some(after) = after {
        children.push(render_pseudo(after, ctx));
    }
    if style.display == DisplayKind::Inline
        && [before, after]
            .into_iter()
            .flatten()
            .any(|pseudo| pseudo.display.is_inline_like() && pseudo.position != Position::Absolute)
    {
        let line = hstack().items_baseline().children(children.drain(start..));
        children.push(line.widget());
    }

    let scrolls_x = style.overflow_x == Some(Overflow::Scroll);
    let scrolls_y = style.overflow_y == Some(Overflow::Scroll)
        && (style.height.is_some() || style.max_height.is_some());
    let container = match (scrolls_x, scrolls_y) {
        (false, false) => container.children(children).widget(),
        (true, false) => container
            .id(("html-scroll-x", node_id))
            .overflow_x_scroll_area()
            .children(children)
            .widget(),
        (false, true) => container
            .id(("html-scroll-y", node_id))
            .overflow_y_scroll_area()
            .children(children)
            .widget(),
        (true, true) => {
            let mut strip = block().id(("html-scroll-x", node_id)).full_min();
            style.apply_flow_to(strip.style(), ctx.viewport_width);
            container
                .id(("html-scroll-y", node_id))
                .overflow_y_scroll_area()
                .child(strip.overflow_x_scroll_area().children(children))
                .widget()
        }
    };
    Some(container)
}

fn render_pseudo(style: &ComputedStyle, ctx: &mut RenderCtx<'_>) -> Widget {
    let text = style.content.clone().unwrap_or_default();
    let transformed = apply_text_transform(&text, style.text_transform);
    let mut el = block().flex_shrink(0.);
    style.apply_to(el.style(), ctx.viewport_width);
    el = el.children(decorations(style));
    if !transformed.is_empty() {
        el = el.child(transformed);
    }
    style.translate.apply(el.widget())
}

fn render_hr(style: &ComputedStyle, ctx: &RenderCtx<'_>) -> Widget {
    let mut el = block();
    style.apply_to(el.style(), ctx.viewport_width);
    el.widget()
}

fn render_list_item(
    node_id: NodeId,
    _el: &ElementData,
    style: &ComputedStyle,
    list_ctx: Option<ListContext>,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Widget {
    let list_style = match style.list_style {
        ListStyleType::Default => list_ctx.map_or(ListStyleType::Disc, |l| {
            if l.style != ListStyleType::Default {
                l.style
            } else if l.ordered {
                ListStyleType::Decimal
            } else {
                ListStyleType::Disc
            }
        }),
        explicit => explicit,
    };

    let children = render_children(&ctx.doc.nodes[node_id].children, style, None, ctx, cx);
    if list_style == ListStyleType::None {
        let mut item = block().min_width(0.0);
        style.apply_to(item.style(), ctx.viewport_width);
        return item.children(children).widget();
    }

    let marker = match list_style {
        ListStyleType::Decimal => format!("{}.", list_ctx.map_or(1, |l| l.index)),
        ListStyleType::Circle => "◦".to_string(),
        ListStyleType::Square => "▪".to_string(),
        ListStyleType::Disc | ListStyleType::Default => "•".to_string(),
        ListStyleType::None => String::new(),
    };

    let mut row = vstack().min_width(0.0);
    style.apply_to(row.style(), ctx.viewport_width);
    kids!(
        row,
        block()
            .absolute()
            .right(fraction(1.0))
            .margin_right(6.0)
            .single_line()
            .child(marker),
        ..children
    )
    .widget()
}

fn render_link_element(
    node_id: NodeId,
    el: &ElementData,
    style: &ComputedStyle,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Widget {
    let href = el.attr("href").and_then(safe_href);
    let outer = ctx.text.enter_link();
    let children = render_children(&ctx.doc.nodes[node_id].children, style, None, ctx, cx);
    ctx.text.leave(outer);
    let mut node = hstack().items_center().flex_wrap();
    style.apply_to(node.style(), ctx.viewport_width);
    if matches!(style.display, DisplayKind::Inline) {
        node.style().props.layout.flex_direction = fuju::taffy::FlexDirection::Row;
    }
    node = node.children(children);

    let Some(url) = href else {
        return node.widget();
    };
    let shown = url.clone();
    let document = ctx
        .text
        .selecting
        .as_ref()
        .map(|selecting| selecting.membership.document.clone());
    node.id(("html-link", node_id))
        .pointer()
        .on_activate(move |_, _, cx| {
            if document
                .as_ref()
                .is_some_and(|document| document.read(cx).has_selection())
            {
                return;
            }
            cx.stop_propagation();
            cx.open_url(&url);
        })
        .with_text_tooltip(shown)
        .widget()
}

fn safe_href(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn render_progress(
    node_id: NodeId,
    el: &ElementData,
    style: &ComputedStyle,
    ctx: &RenderCtx<'_>,
) -> Widget {
    let number = |name: &str| el.attr(name).and_then(super::css::number);
    let max = number("max").filter(|n| *n > 0.0).unwrap_or(1.0);
    let ratio = number("value").unwrap_or(0.0) / max;
    render_bar(node_id, ratio, style, (ctx.theme.primary, None), ctx)
}

fn render_meter(
    node_id: NodeId,
    el: &ElementData,
    style: &ComputedStyle,
    ctx: &RenderCtx<'_>,
) -> Widget {
    let number = |name: &str| el.attr(name).and_then(super::css::number);
    let min = number("min").unwrap_or(0.0);
    let max = number("max").filter(|n| *n > min).unwrap_or(min + 1.0);
    let value = number("value").unwrap_or(min);
    let theme = ctx.theme;
    let (fill, track) = if number("low").is_some_and(|low| value < low) {
        (theme.warning, theme.warning_subtle)
    } else if number("high").is_some_and(|high| value > high) {
        (theme.danger, theme.danger_subtle)
    } else {
        (theme.success, theme.success_subtle)
    };
    render_bar(
        node_id,
        (value - min) / (max - min),
        style,
        (fill, Some(track)),
        ctx,
    )
}

fn render_bar(
    node_id: NodeId,
    ratio: f32,
    style: &ComputedStyle,
    (default_fill, default_track): (Color, Option<Color>),
    ctx: &RenderCtx<'_>,
) -> Widget {
    let (fill, track) = if style.color == ctx.theme.foreground {
        (default_fill, default_track)
    } else {
        (style.color, None)
    };
    let mut frame = block().width(120.0);
    style.apply_to(frame.style(), ctx.viewport_width);
    frame
        .child(
            Progress::new(("html-progress", node_id))
                .value(ratio.clamp(0.0, 1.0) * 100.0)
                .color(fill)
                .when_some(track, Progress::track),
        )
        .widget()
}

fn render_static_input(
    node_id: NodeId,
    el: &ElementData,
    style: &ComputedStyle,
    ctx: &RenderCtx<'_>,
) -> Widget {
    let kind = el.attr("type").unwrap_or("text").to_ascii_lowercase();
    let checked = el.attr("checked").is_some();
    let number = |name: &str| el.attr(name).and_then(super::css::number);
    match kind.as_str() {
        "checkbox" => Checkbox::new(("html-checkbox", node_id))
            .checked(checked)
            .disabled(true)
            .widget(),
        // Gap: `widgets::radio` draws a list of titled option rows and
        // gpui-base's `Radio` draws no indicator of its own, so a lone
        // `<input type="radio">` has no widget; this is the indicator alone.
        "radio" => block()
            .size(16.0)
            .fixed()
            .pill()
            .border(1.)
            .border_color(if checked {
                ctx.theme.primary
            } else {
                ctx.theme.input
            })
            .background(ctx.theme.background)
            .opacity(0.5)
            .center()
            .children(checked.then(|| block().size(8.0).pill().background(ctx.theme.primary)))
            .widget(),
        // Gap: `widgets::slider` is a stepped control over a `SliderState`
        // entity, with a dot for every step and a thumb that snaps to one; a
        // continuous range of a hundred steps has no form there. This is its
        // track, filled to the value.
        "range" => {
            let min = number("min").unwrap_or(0.0);
            let max = number("max").filter(|n| *n > min).unwrap_or(min + 100.0);
            let value = number("value").unwrap_or((min + max) * 0.5);
            let mut track = block()
                .width(120.0)
                .height(8.0)
                .pill()
                .background(ctx.theme.muted)
                .clip();
            style.apply_to(track.style(), ctx.viewport_width);
            track
                .child(
                    block()
                        .fill_height()
                        .width(fraction(((value - min) / (max - min)).clamp(0.0, 1.0)))
                        .pill()
                        .background(ctx.theme.primary),
                )
                .widget()
        }
        _ => {
            let value = el
                .attr("value")
                .or_else(|| el.attr("placeholder"))
                .unwrap_or("")
                .to_string();
            let mut field = block()
                .pad_x(8.0)
                .pad_y(4.0)
                .round(4.0)
                .border(1.)
                .border_color(ctx.theme.border)
                .background(ctx.theme.input)
                .ink(if el.attr("value").is_some() {
                    ctx.theme.foreground
                } else {
                    ctx.theme.muted_foreground
                });
            style.apply_to(field.style(), ctx.viewport_width);
            field.child(value).widget()
        }
    }
}

fn column_placement(range: &Range<GridPlacement>, count: usize) -> (Option<usize>, usize) {
    let line = |value: &GridPlacement| match value {
        GridPlacement::Line(n) if n.as_i16() > 0 => Some((n.as_i16() as usize - 1).min(count)),
        GridPlacement::Line(n) if n.as_i16() < 0 => {
            Some((count + 1).saturating_sub(n.as_i16().unsigned_abs() as usize))
        }
        _ => None,
    };
    let start = line(&range.start);
    let end = line(&range.end);
    let span = match (&range.start, &range.end) {
        (GridPlacement::Span(n), _) | (_, GridPlacement::Span(n)) => *n as usize,
        _ => match (start, end) {
            (Some(a), Some(b)) => a.abs_diff(b),
            _ => 1,
        },
    }
    .clamp(1, count);
    let start = match (start, end) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (None, Some(b)) => Some(b.saturating_sub(span)),
        (a, _) => a,
    };
    (start.map(|s| s.min(count - span)), span)
}

fn track_items(
    doc: &Document,
    computed: &Computed,
    node_id: NodeId,
    col_count: usize,
) -> Vec<(NodeId, usize, usize)> {
    let mut items = Vec::new();
    let mut cursor = 0usize;
    for &cid in &doc.nodes[node_id].children {
        let placement = match &doc.nodes[cid].kind {
            NodeKind::Text(text) if text.trim().is_empty() => continue,
            NodeKind::Text(_) => None,
            NodeKind::Element(_) => {
                let Some(style) = computed.shown(cid) else {
                    continue;
                };
                if style.position == Position::Absolute {
                    continue;
                }
                style.grid_location.as_ref()
            }
        };
        let (start, span) =
            placement.map_or((None, 1), |loc| column_placement(&loc.column, col_count));
        let start = start.unwrap_or(if cursor + span > col_count { 0 } else { cursor });
        items.push((cid, start, span));
        cursor = start + span;
    }
    items
}

fn render_track_grid(
    node_id: NodeId,
    style: &ComputedStyle,
    tracks: &[GridTrack],
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Widget {
    let col_count = tracks.len().max(1);
    let measured = ctx.computed.measured(node_id);
    let gap = match style.col_gap {
        Some(Length::Points(pixels)) => pixels,
        _ => 0.0,
    };
    let room = TrackRoom {
        tracks,
        measured: measured
            .as_deref()
            .map(|widths| &widths[..widths.len() / 2]),
        shares: tracks.iter().any(|track| matches!(track, GridTrack::Fr(_))),
        gap,
    };

    let mut outer = vstack().full_min();
    style.apply_to(outer.style(), ctx.viewport_width);
    outer.style().props.layout.display = fuju::taffy::Display::Flex;
    outer.style().props.layout.flex_direction = fuju::taffy::FlexDirection::Column;
    outer.style().props.layout.align_items = AlignItems::STRETCH;
    outer.style().props.layout.justify_content = Default::default();
    if std::mem::take(&mut ctx.stretch) {
        outer.style().props.layout.flex_grow = 1.0;
    }
    outer = outer.children(decorations(style));

    let computed = ctx.computed;
    let items = track_items(ctx.doc, computed, node_id, col_count);
    for cells in items.chunk_by(|a, b| a.1 + a.2 <= b.1) {
        let baseline = |id| {
            let child = computed.shown(id).unwrap_or(style);
            let align = child.align_self.or(style.align_items);
            (align == Some(AlignItems::BASELINE)).then(|| {
                child.chrome().1 - child.chrome_below() + line_height(child)
                    - baseline_from_bottom(child)
            })
        };
        let first_line = cells
            .iter()
            .filter_map(|&(cid, _, _)| baseline(cid))
            .fold(0.0, f32::max);
        let mut row = make_track_row(style);
        let mut filled = 0usize;
        for &(cid, start, span) in cells {
            row = room.pad(row, filled..start);
            let mut cell = block().vertical();
            let narrows = match &ctx.doc.nodes[cid].kind {
                NodeKind::Text(text) => can_wrap(text),
                NodeKind::Element(_) => ctx
                    .computed
                    .shown(cid)
                    .is_some_and(|child| narrows(ctx.doc, ctx.computed, cid, child)),
            };
            if narrows {
                cell = cell.min_width(0.0);
            }
            room.apply(cell.style(), start, span);
            let mut down = style.align_items.unwrap_or(AlignItems::STRETCH);
            let rendered = match &ctx.doc.nodes[cid].kind {
                NodeKind::Text(text) => {
                    let normalized = normalize_text(text, style.white_space);
                    let transformed = apply_text_transform(normalized.trim(), style.text_transform);
                    Some(
                        text_box(&transformed, style.font_size)
                            .child(ctx.text.run(transformed, Vec::new()))
                            .widget(),
                    )
                }
                NodeKind::Element(el) => ctx.computed.shown(cid).and_then(|child| {
                    down = child.align_self.unwrap_or(down);
                    ctx.stretch = down == AlignItems::STRETCH;
                    let rendered = render_element(cid, el, child, None, ctx, cx);
                    ctx.stretch = false;
                    rendered
                }),
            };
            cell = match down {
                AlignItems::CENTER => cell.justify_center(),
                AlignItems::FLEX_END => cell.justify_end(),
                AlignItems::BASELINE => {
                    cell.pad_top(first_line - baseline(cid).unwrap_or(first_line))
                }
                _ => cell,
            };
            let across = ctx
                .computed
                .shown(cid)
                .and_then(|child| child.justify_self)
                .or(style.justify_items);
            cell = match across {
                Some(AlignItems::CENTER) => cell.items_center(),
                Some(AlignItems::FLEX_END) => cell.items_end(),
                Some(AlignItems::FLEX_START | AlignItems::BASELINE) => cell.items_start(),
                _ => cell,
            };
            row = row.child(cell.children(rendered));
            filled = start + span;
        }
        outer = outer.child(room.pad(row, filled..col_count));
    }
    for &cid in &ctx.doc.nodes[node_id].children {
        if let NodeKind::Element(el) = &ctx.doc.nodes[cid].kind
            && let Some(child) = ctx.computed.shown(cid)
            && child.position == Position::Absolute
        {
            outer = outer.children(render_element(cid, el, child, None, ctx, cx));
        }
    }
    outer.widget()
}

fn make_track_row(style: &ComputedStyle) -> crate::scene::Block {
    let mut row = hstack().full_min().items_stretch().flex_grow(1.0);
    if let Some(gap) = style.col_gap {
        row.style().props.layout.gap.width = gap.space();
    }
    row
}

struct TrackRoom<'a> {
    tracks: &'a [GridTrack],
    measured: Option<&'a [f32]>,
    shares: bool,
    gap: f32,
}

impl TrackRoom<'_> {
    fn apply(&self, cell: &mut crate::scene::Skin, start: usize, span: usize) {
        let end = (start + span).min(self.tracks.len());
        let slice = &self.tracks[start.min(end)..end];
        let mut share = 0.0f32;
        let mut pixels = self.gap * slice.len().saturating_sub(1) as f32;
        let mut percent = 0.0f32;
        let mut fits_content = false;
        let mut gives = false;
        for (index, track) in slice.iter().enumerate() {
            match track {
                GridTrack::Fr(fr) => share += *fr,
                GridTrack::Px(px) => pixels += *px,
                GridTrack::Percent(pct) => percent += *pct,
                GridTrack::Auto => {
                    gives = true;
                    match self.measured.and_then(|widths| widths.get(start + index)) {
                        Some(width) => pixels += *width,
                        None => fits_content = true,
                    }
                    if !self.shares {
                        share += 1.0;
                    }
                }
            }
        }
        if percent > 0.0 && share == 0.0 {
            cell.props.layout.size.width = taffy::prelude::percent(percent.clamp(0.0, 1.0));
            cell.props.layout.flex_shrink = 0.0;
        } else if fits_content {
            cell.props.layout.flex_grow = share;
            cell.props.layout.flex_shrink = 1.0;
        } else {
            cell.props.layout.flex_basis = length(pixels);
            cell.props.layout.flex_grow = share;
            cell.props.layout.flex_shrink = if share > 0.0 || gives { 1.0 } else { 0.0 };
        }
    }

    fn pad(&self, mut row: crate::scene::Block, columns: Range<usize>) -> crate::scene::Block {
        if !columns.is_empty()
            && !self.tracks[columns.clone()]
                .iter()
                .any(|track| matches!(track, GridTrack::Percent(_)))
        {
            let mut cell = block().min_width(0.0);
            self.apply(cell.style(), columns.start, columns.len());
            return row.child(cell);
        }
        for start in columns {
            let mut cell = block().min_width(0.0);
            self.apply(cell.style(), start, 1);
            row = row.child(cell);
        }
        row
    }
}

struct TableRows<'a> {
    caption: Option<NodeId>,
    rows: Vec<TableRow<'a>>,
    columns: usize,
}

struct TableRow<'a> {
    style: &'a ComputedStyle,
    head: bool,
    cells: Vec<(NodeId, &'a ComputedStyle, usize, usize)>,
}

fn table_rows<'a>(doc: &Document, computed: &'a Computed, node_id: NodeId) -> TableRows<'a> {
    let mut table = TableRows {
        caption: None,
        rows: Vec::new(),
        columns: 0,
    };
    for &cid in &doc.nodes[node_id].children {
        let (Some(el), Some(_)) = (doc.element(cid), computed.shown(cid)) else {
            continue;
        };
        match el.tag.as_str() {
            "caption" => table.caption = Some(cid),
            "thead" | "tbody" | "tfoot" => {
                for &rid in &doc.nodes[cid].children {
                    if doc.element(rid).is_some_and(|row| row.tag == "tr")
                        && let Some(style) = computed.shown(rid)
                    {
                        let mut cells = Vec::new();
                        let mut column = 0usize;
                        for &cell_id in &doc.nodes[rid].children {
                            if let Some(cell) = doc.element(cell_id)
                                && matches!(cell.tag.as_str(), "td" | "th")
                                && let Some(cell_style) = computed.shown(cell_id)
                                && column < MAX_COLUMNS
                            {
                                let span = cell
                                    .attr("colspan")
                                    .and_then(|s| s.parse::<usize>().ok())
                                    .unwrap_or(1)
                                    .clamp(1, MAX_COLSPAN)
                                    .min(MAX_COLUMNS - column);
                                cells.push((cell_id, cell_style, column, span));
                                column += span;
                            }
                        }
                        table.columns = table.columns.max(column);
                        table.rows.push(TableRow {
                            style,
                            head: el.tag == "thead",
                            cells,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    table
}

#[derive(Clone, Copy)]
enum ColumnRoom {
    Pixels(f32),
    Share(f32),
    Content(f32),
    Even,
}

fn table_cell(
    cell_id: NodeId,
    cell_style: &ComputedStyle,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> crate::scene::Block {
    let mut cell_div = vstack().min_width(0.0);
    cell_style.apply_to(cell_div.style(), ctx.viewport_width);
    cell_div.style().props.layout.size.width = auto();
    cell_div = match cell_style.vertical_align {
        VerticalAlign::Top => cell_div.justify_start(),
        VerticalAlign::Bottom => cell_div.justify_end(),
        _ => cell_div.justify_center(),
    };
    let outer_cell = ctx.text.enter_cell();
    let children = render_children(&ctx.doc.nodes[cell_id].children, cell_style, None, ctx, cx);
    ctx.text.leave(outer_cell);
    kids!(cell_div, ..decorations(cell_style), ..children)
}

fn render_table(
    node_id: NodeId,
    table_style: &ComputedStyle,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Widget {
    let computed = ctx.computed;
    let parts = table_rows(ctx.doc, computed, node_id);
    let caption_el = parts.caption.and_then(|cid| {
        render_element(
            cid,
            ctx.doc.element(cid)?,
            computed.shown(cid)?,
            None,
            ctx,
            cx,
        )
    });

    let measured = computed.measured(node_id);
    let fills = table_style.width.is_some();
    let mut columns: Vec<Option<ColumnRoom>> = vec![None; parts.columns];
    for row in &parts.rows {
        for &(_, cell_style, column, span) in &row.cells {
            if span != 1 || columns[column].is_some() {
                continue;
            }
            columns[column] = match cell_style.width {
                Some(Length::Points(w)) => {
                    let chrome = if cell_style.border_box {
                        0.0
                    } else {
                        cell_style.chrome().0
                    };
                    Some(ColumnRoom::Pixels(w + chrome))
                }
                Some(Length::Fraction(share)) => Some(ColumnRoom::Share(share)),
                _ => None,
            };
        }
    }
    let columns: Vec<ColumnRoom> = columns
        .into_iter()
        .enumerate()
        .map(|(index, named)| {
            named.unwrap_or_else(|| {
                match measured.as_deref().and_then(|widths| widths.get(index)) {
                    Some(width) if !table_style.table_fixed => ColumnRoom::Content(*width),
                    _ => ColumnRoom::Even,
                }
            })
        })
        .collect();
    let table_width = ctx.viewport_width;
    let room = |cell: &mut crate::scene::Skin, column: usize, span: usize| {
        let slice = &columns[column..(column + span).min(columns.len())];
        if let [ColumnRoom::Share(share)] = slice {
            cell.props.layout.size.width = taffy::prelude::percent(share.clamp(0.0, 1.0));
            cell.props.layout.flex_shrink = 0.0;
            return;
        }
        if slice.len() == columns.len() && slice.len() > 1 {
            cell.props.layout.size.width = taffy::prelude::percent(1.0);
            return;
        }
        let mut pixels = 0.0f32;
        let mut grows = 0.0f32;
        let mut gives = false;
        let rigid: f32 = (column..(column + span).min(columns.len()))
            .filter_map(|index| measured.as_deref()?.get(columns.len() + index))
            .sum();
        if rigid > 0.0 {
            cell.props.layout.min_size.width = length(rigid);
        }
        for column in slice {
            match *column {
                ColumnRoom::Pixels(width) => pixels += width,
                ColumnRoom::Share(share) => pixels += share * table_width,
                ColumnRoom::Content(width) => {
                    pixels += width;
                    gives = true;
                    if fills {
                        grows += width.max(1.0);
                    }
                }
                ColumnRoom::Even => {
                    gives = true;
                    grows += 1.0;
                }
            }
        }
        cell.props.layout.flex_basis = length(pixels);
        cell.props.layout.flex_grow = grows;
        cell.props.layout.flex_shrink = if gives { 1.0 } else { 0.0 };
    };

    let mut table = vstack().min_width(0.0);
    table_style.apply_to(table.style(), ctx.viewport_width);
    table.style().props.layout.display = fuju::taffy::Display::Flex;
    table.style().props.layout.flex_direction = fuju::taffy::FlexDirection::Column;

    let row_count = parts.rows.len();
    for (row_idx, row) in parts.rows.into_iter().enumerate() {
        let outer_row = ctx.text.enter_row();
        let mut row_div = hstack().full_min().items_stretch();
        row.style.apply_to(row_div.style(), ctx.viewport_width);
        row_div.style().props.layout.display = fuju::taffy::Display::Flex;
        row_div.style().props.layout.flex_direction = fuju::taffy::FlexDirection::Row;

        if row.style.border_w[2].is_none() && (row.head || row_idx + 1 < row_count) {
            row_div = row_div
                .border_bottom(1.)
                .border_color(ctx.theme.border.opacity(if row.head { 0.9 } else { 0.5 }));
        }
        if row.head && row.style.background.is_none() && row.style.linear.is_none() {
            row_div = row_div.background(ctx.theme.muted.opacity(0.6));
        }

        for (cell_id, cell_style, column, span) in row.cells {
            let mut cell_div = table_cell(cell_id, cell_style, ctx, cx);
            room(cell_div.style(), column, span);
            row_div = row_div.child(cell_div);
        }
        ctx.text.leave(outer_row);
        table = table.child(row_div);
    }

    kids!(
        vstack().full_min().items_start(),
        ..caption_el,
        block()
            .id(("html-table", node_id))
            .max_width(crate::scene::fraction(1.))
            .min_width(0.0)
            .when(fills, |this| this.fill_width())
            .overflow_x_scroll_area()
            .child(table)
    )
    .widget()
}

fn min_cell_width(doc: &Document, computed: &Computed, node: NodeId, window: &Surface) -> f32 {
    let Some(style) = computed.shown(node) else {
        return 0.0;
    };
    let width = doc.nodes[node]
        .children
        .iter()
        .map(|&child| match &doc.nodes[child].kind {
            NodeKind::Element(_) => min_cell_width(doc, computed, child, window),
            NodeKind::Text(text) => {
                let Some(word) = words(text)
                    .into_iter()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .max_by_key(|s| s.chars().count())
                else {
                    return 0.0;
                };
                window
                    .fonts
                    .measure(
                        word,
                        &fuju::Font {
                            family: style.font_family.as_str().into(),
                            size: style.font_size,
                            weight: style.font_weight,
                            italic: style.italic,
                            ..Default::default()
                        },
                    )
                    .width
            }
        })
        .fold(0.0, f32::max);
    width + style.chrome().0
}

pub(crate) fn measure(
    doc: &Document,
    computed: &Computed,
    viewport_width: f32,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let media = MediaSlots::default();
    let mut left = MAX_MEASURED;
    for node_id in (0..doc.nodes.len()).rev() {
        let (Some(el), Some(style)) = (doc.element(node_id), computed.shown(node_id)) else {
            continue;
        };
        let (count, items): (usize, Vec<(NodeId, usize, bool)>) = if el.tag == "table" {
            let parts = table_rows(doc, computed, node_id);
            let cells = parts
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .filter(|cell| cell.3 == 1)
                .map(|cell| (cell.0, cell.2, true))
                .collect();
            (parts.columns, cells)
        } else if matches!(style.display, DisplayKind::Grid | DisplayKind::InlineGrid)
            && let Some(GridColumns::Tracks(tracks)) = &style.grid_columns
            && tracks.contains(&GridTrack::Auto)
        {
            let items = track_items(doc, computed, node_id, tracks.len())
                .into_iter()
                .filter(|&(cid, start, span)| {
                    span == 1 && tracks[start] == GridTrack::Auto && doc.element(cid).is_some()
                })
                .map(|(cid, start, _)| (cid, start, false))
                .collect();
            (tracks.len(), items)
        } else {
            continue;
        };
        if items.is_empty() || items.len() > left {
            continue;
        }
        left -= items.len();
        let mut widths = vec![0.0f32; count * 2];
        for (item, column, is_cell) in items {
            let built = {
                let mut ctx = RenderCtx {
                    doc,
                    computed,
                    media: &media,
                    theme: cx.theme(),
                    viewport_width,
                    frame: Frame::default(),
                    text: TextSink::default(),
                    stretch: false,
                    capped: false,
                    words: 0,
                };
                let (Some(el), Some(style)) = (doc.element(item), computed.shown(item)) else {
                    continue;
                };
                if is_cell {
                    Some(table_cell(item, style, &mut ctx, cx).widget())
                } else {
                    render_element(item, el, style, None, &mut ctx, cx)
                }
            };
            let Some(built) = built else {
                continue;
            };
            let root = &computed.root;
            let mut alone = block()
                .vertical()
                .items_start()
                .font_family(root.font_family.clone())
                .text_size(root.font_size)
                .child(built)
                .widget();
            alone.resolve(window, cx);
            let natural =
                alone.intrinsic_width(window.fonts.as_ref()).ceil() + if is_cell { 1. } else { 0. };
            widths[column] = widths[column].max(natural);
            let minimum = if computed
                .shown(item)
                .is_some_and(|style| style.white_space == WhiteSpaceMode::NoWrap)
            {
                natural
            } else if is_cell && !style.table_fixed {
                min_cell_width(doc, computed, item, window)
                    .ceil()
                    .min(natural)
            } else {
                0.0
            };
            widths[count + column] = widths[count + column].max(minimum);
        }
        computed.set_measured(node_id, widths);
    }
}

fn render_inline_run(
    nodes: &[NodeId],
    parent_style: &ComputedStyle,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Option<Widget> {
    if can_flatten_inline(nodes, parent_style, ctx) {
        let mut text = String::new();
        let mut highlights: Vec<(Range<usize>, RunStyle)> = Vec::new();
        let run = InlineRun {
            base: parent_style,
            ctx,
        };
        run.collect(nodes, parent_style, None, &mut text, &mut highlights);
        if matches!(
            parent_style.white_space,
            WhiteSpaceMode::Normal | WhiteSpaceMode::NoWrap
        ) {
            let trimmed_start = text.len() - text.trim_start().len();
            let trimmed_end = text.trim_end().len();
            if trimmed_start >= trimmed_end {
                return None;
            }
            if trimmed_start > 0 || trimmed_end < text.len() {
                text = text[trimmed_start..trimmed_end].to_string();
                highlights = highlights
                    .into_iter()
                    .filter_map(|(r, h)| {
                        let s = r.start.saturating_sub(trimmed_start);
                        let e = r.end.min(trimmed_end).saturating_sub(trimmed_start);
                        (s < e).then_some((s..e, h))
                    })
                    .collect();
            }
        } else if text.is_empty() {
            return None;
        }
        let styled = text_box(&text, parent_style.font_size).fill_width();
        return Some(styled.child(ctx.text.run(text, highlights)).widget());
    }

    let mut row = hstack().full_min().items_baseline();
    if parent_style.white_space != WhiteSpaceMode::NoWrap {
        row = row.flex_wrap();
    }
    match parent_style.text_align {
        Some(TextAlign::Center) => row = row.justify_center(),
        Some(TextAlign::Right) => row = row.justify_end(),
        _ => {}
    }
    let outer = ctx.text.enter_flow();
    let mut flow = InlineFlow {
        block: parent_style,
        lines: Vec::new(),
        items: Vec::new(),
        space: None,
        fresh: true,
    };
    flow.nodes(nodes, parent_style, None, ctx, cx);
    ctx.text.leave(outer);
    if parent_style.white_space == WhiteSpaceMode::Pre {
        if !flow.items.is_empty() {
            flow.end_line();
        }
        return (!flow.lines.is_empty())
            .then(|| vstack().items_start().children(flow.lines).widget());
    }
    (!flow.items.is_empty()).then(|| row.children(flow.items).widget())
}

struct InlineFlow<'a> {
    block: &'a ComputedStyle,
    lines: Vec<Widget>,
    items: Vec<Widget>,
    space: Option<(&'a ComputedStyle, Option<Color>)>,
    fresh: bool,
}

impl<'a> InlineFlow<'a> {
    fn nodes<'c: 'a>(
        &mut self,
        nodes: &[NodeId],
        style: &'a ComputedStyle,
        background: Option<Color>,
        ctx: &mut RenderCtx<'c>,
        cx: &ClientUi,
    ) {
        for &nid in nodes {
            match &ctx.doc.nodes[nid].kind {
                NodeKind::Text(text) => self.text(text, style, background, ctx),
                NodeKind::Element(el) => {
                    if el.tag == "br" {
                        self.line_break(ctx);
                        continue;
                    }
                    let Some(child) = ctx.computed.shown(nid) else {
                        continue;
                    };
                    if flows_as_text(nid, el, child, ctx) {
                        let background = child.background.or(background);
                        self.nodes(&ctx.doc.nodes[nid].children, child, background, ctx, cx);
                        continue;
                    }
                    self.spaced(ctx);
                    if let Some(rendered) = render_element(nid, el, child, None, ctx, cx) {
                        self.items.push(self.on_line(rendered, nid, child, ctx));
                        self.fresh = false;
                    }
                }
            }
        }
    }

    fn text(
        &mut self,
        text: &str,
        style: &'a ComputedStyle,
        background: Option<Color>,
        ctx: &mut RenderCtx<'_>,
    ) {
        let normalized = normalize_text(text, style.white_space);
        let kept = matches!(
            style.white_space,
            WhiteSpaceMode::Pre | WhiteSpaceMode::PreWrap | WhiteSpaceMode::PreLine
        );
        for (index, line) in normalized.split('\n').enumerate() {
            if index > 0 {
                if kept {
                    self.line_break(ctx);
                } else {
                    self.space = Some((style, background));
                }
            }
            match style.white_space {
                WhiteSpaceMode::Pre | WhiteSpaceMode::NoWrap => {
                    if !line.trim().is_empty() || (kept && !line.is_empty()) {
                        let line = if kept {
                            line
                        } else {
                            self.inner(line, style, background)
                        };
                        if !line.is_empty() {
                            self.spaced(ctx);
                            self.piece(line, style, background, ctx);
                        }
                    } else if !line.is_empty() && !self.fresh {
                        self.space = Some((style, background));
                    }
                }
                _ if ctx.words >= MAX_WORDS => {
                    if !line.trim().is_empty() {
                        self.spaced(ctx);
                        let text = apply_text_transform(line.trim(), style.text_transform);
                        let mut piece = text_box(&text, style.font_size);
                        style.apply_text_to(piece.style());
                        self.items
                            .push(piece.child(ctx.text.run(text, Vec::new())).widget());
                        self.fresh = false;
                    }
                }
                _ => {
                    for word in words(line) {
                        ctx.words += 1;
                        if word.trim().is_empty() {
                            if !self.fresh {
                                self.space = Some((style, background));
                            }
                        } else {
                            self.spaced(ctx);
                            self.piece(word, style, background, ctx);
                        }
                    }
                }
            }
        }
    }

    fn inner<'t>(
        &mut self,
        line: &'t str,
        style: &'a ComputedStyle,
        background: Option<Color>,
    ) -> &'t str {
        if line.starts_with(char::is_whitespace) && !self.fresh {
            self.space = Some((style, background));
        }
        line.trim_start()
    }

    fn spaced(&mut self, ctx: &mut RenderCtx<'_>) {
        if let Some((style, background)) = self.space.take()
            && !self.fresh
        {
            self.piece(" ", style, background, ctx);
        }
    }

    fn piece(
        &mut self,
        text: &str,
        style: &ComputedStyle,
        background: Option<Color>,
        ctx: &mut RenderCtx<'_>,
    ) {
        let text = apply_text_transform(text, style.text_transform);
        let mut piece = block().fixed().single_line();
        style.apply_text_to(piece.style());
        if line_height(style) < line_height(self.block) {
            piece = piece.line_height(line_height(self.block));
        }
        if let Some(background) = background {
            piece = piece.background(background);
        }
        if cfg!(target_vendor = "apple") {
            let half = style.font_size / 2.0;
            if text.ends_with([
                '，', '。', '、', '；', '：', '！', '？', '）', '」', '』', '】', '》',
            ]) {
                piece = piece.pad_right(half);
            }
            if text.starts_with(['（', '「', '『', '【', '《']) {
                piece = piece.pad_left(half);
            }
        }
        let glued = !self.fresh && self.space.is_none() && text.starts_with(closes_phrase);
        let piece = piece.child(ctx.text.run(text, Vec::new())).widget();
        match self.items.pop() {
            Some(before) if glued => self
                .items
                .push(kids!(hstack().fixed().items_baseline(), before, piece).widget()),
            before => {
                self.items.extend(before);
                self.items.push(piece);
            }
        }
        self.fresh = false;
    }

    fn end_line(&mut self) {
        let line = hstack()
            .fixed()
            .items_baseline()
            .min_height(line_height(self.block))
            .children(std::mem::take(&mut self.items));
        self.lines.push(line.widget());
    }

    fn line_break(&mut self, ctx: &mut RenderCtx<'_>) {
        let height = if self.fresh {
            line_height(self.block)
        } else {
            0.0
        };
        if self.block.white_space == WhiteSpaceMode::Pre {
            self.end_line();
        } else {
            self.items
                .push(block().width(fraction(1.0)).height(height).widget());
        }
        ctx.text.line_break();
        self.space = None;
        self.fresh = true;
    }

    fn on_line(
        &self,
        rendered: Widget,
        node: NodeId,
        style: &ComputedStyle,
        ctx: &RenderCtx<'_>,
    ) -> Widget {
        if matches!(style.width, Some(Length::Fraction(_))) {
            return rendered;
        }
        let line = baseline_from_bottom(self.block);
        let stands = if has_text(ctx.doc, node) {
            (line - baseline_from_bottom(style) - style.chrome_below()).max(0.0)
        } else {
            line
        };
        let lift = match style.vertical_align {
            VerticalAlign::Middle => {
                return block().fixed().self_center().child(rendered).widget();
            }
            VerticalAlign::Top => {
                return block().fixed().self_start().child(rendered).widget();
            }
            VerticalAlign::Bottom => return rendered,
            VerticalAlign::Baseline => stands,
            VerticalAlign::Raised(by) => stands + by,
        };
        if lift.abs() < 0.5 {
            return rendered;
        }
        block().fixed().top(-lift).child(rendered).widget()
    }
}

fn line_height(style: &ComputedStyle) -> f32 {
    match style.line_height {
        Some(Length::Fraction(share)) => share * style.font_size,
        Some(Length::Points(pixels)) => pixels,
        _ => 1.5 * style.font_size,
    }
}

fn flows_as_text(
    nid: NodeId,
    el: &ElementData,
    style: &ComputedStyle,
    ctx: &RenderCtx<'_>,
) -> bool {
    style.display.is_pure_inline()
        && !style.has_inline_box()
        && !matches!(
            el.tag.as_str(),
            "a" | "svg" | "img" | "progress" | "meter" | "input" | "button"
        )
        && ctx.computed.before(nid).is_none()
        && ctx.computed.after(nid).is_none()
}

fn closes_phrase(c: char) -> bool {
    matches!(
        c,
        ',' | '.'
            | ';'
            | ':'
            | '!'
            | '?'
            | ')'
            | ']'
            | '}'
            | '%'
            | '，'
            | '。'
            | '、'
            | '；'
            | '：'
            | '！'
            | '？'
            | '）'
            | '」'
            | '』'
            | '】'
            | '》'
            | '〉'
            | '”'
            | '’'
            | '…'
            | '·'
    )
}

fn is_cjk(c: char) -> bool {
    matches!(
        c,
        '\u{2e80}'..='\u{30ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7af}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff00}'..='\u{ffef}'
            | '\u{20000}'..='\u{2fa1f}'
    )
}

fn words(text: &str) -> Vec<&str> {
    let closes = closes_phrase;
    let opens = |c: char| {
        matches!(
            c,
            '(' | '[' | '{' | '（' | '「' | '『' | '【' | '《' | '〈' | '“' | '‘'
        )
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut before: Option<char> = None;
    for (at, c) in text.char_indices() {
        if let Some(before) = before {
            let breaks = if before.is_whitespace() {
                !c.is_whitespace()
            } else {
                !c.is_whitespace() && !closes(c) && !opens(before) && (is_cjk(before) || is_cjk(c))
            };
            if breaks {
                out.push(&text[start..at]);
                start = at;
            }
        }
        before = Some(c);
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn can_flatten_inline(nodes: &[NodeId], parent_style: &ComputedStyle, ctx: &RenderCtx<'_>) -> bool {
    for &nid in nodes {
        match &ctx.doc.nodes[nid].kind {
            NodeKind::Text(_) => {}
            NodeKind::Element(el) => {
                if el.tag == "br" {
                    continue;
                }
                if matches!(
                    el.tag.as_str(),
                    "a" | "svg" | "img" | "progress" | "meter" | "input" | "button"
                ) {
                    return false;
                }
                let Some(style) = ctx.computed.style(nid) else {
                    return false;
                };
                if style.display == DisplayKind::None {
                    continue;
                }
                if !style.display.is_pure_inline() || style.has_inline_box() {
                    return false;
                }
                if (style.background.is_some() || style.linear.is_some())
                    && style.radius[0].is_some()
                {
                    return false;
                }
                if (style.font_size - parent_style.font_size).abs() > 0.5
                    || style.font_family != parent_style.font_family
                {
                    return false;
                }
                if ctx.computed.before(nid).is_some() || ctx.computed.after(nid).is_some() {
                    return false;
                }
                if !can_flatten_inline(&ctx.doc.nodes[nid].children, style, ctx) {
                    return false;
                }
            }
        }
    }
    true
}

struct InlineRun<'a, 'c> {
    base: &'a ComputedStyle,
    ctx: &'a RenderCtx<'c>,
}

impl InlineRun<'_, '_> {
    fn collect(
        &self,
        nodes: &[NodeId],
        style: &ComputedStyle,
        background: Option<Color>,
        out: &mut String,
        highlights: &mut Vec<(Range<usize>, RunStyle)>,
    ) {
        for &nid in nodes {
            match &self.ctx.doc.nodes[nid].kind {
                NodeKind::Text(t) => {
                    let norm = normalize_text(t, style.white_space);
                    let transformed = apply_text_transform(&norm, style.text_transform);
                    let start = out.len();
                    if matches!(
                        style.white_space,
                        WhiteSpaceMode::Normal | WhiteSpaceMode::NoWrap
                    ) && out.ends_with(' ')
                        && transformed.starts_with(' ')
                    {
                        out.push_str(&transformed[1..]);
                    } else {
                        out.push_str(&transformed);
                    }
                    if out.len() > start
                        && let Some(highlight) = self.highlight(style, background)
                    {
                        highlights.push((start..out.len(), highlight));
                    }
                }
                NodeKind::Element(el) => {
                    if el.tag == "br" {
                        out.push('\n');
                        continue;
                    }
                    let Some(child) = self.ctx.computed.shown(nid) else {
                        continue;
                    };
                    self.collect(
                        &self.ctx.doc.nodes[nid].children,
                        child,
                        child.background.or(background),
                        out,
                        highlights,
                    );
                }
            }
        }
    }

    fn highlight(&self, style: &ComputedStyle, background: Option<Color>) -> Option<RunStyle> {
        if std::ptr::eq(style, self.base) {
            return None;
        }
        let base = self.base;
        let highlight = RunStyle {
            color: (style.color != base.color).then_some(style.color),
            weight: (style.font_weight != base.font_weight).then_some(style.font_weight),
            italic: (style.italic != base.italic).then_some(style.italic),
            background,
            underline: style.underline,
            strike: style.line_through,
            ..Default::default()
        };
        (highlight != RunStyle::default()).then_some(highlight)
    }
}

fn render_svg_element(
    node_id: NodeId,
    el: &ElementData,
    style: &ComputedStyle,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Option<Widget> {
    let (content, natural) = match ctx.computed.picture(node_id)? {
        PictureOf::Svg {
            content, natural, ..
        } => (*content, *natural),
        PictureOf::SvgTooLong => {
            return Some(picture_failed(&tr!("html.svg_too_long"), cx));
        }
        PictureOf::DataImage { .. } => return None,
    };
    let (w, h) = fitted_media_size(natural, style, ctx.viewport_width);
    let shown = (w / natural.width).min(h / natural.height);
    let (key, scale) = RasterKey::svg(content, natural, shown);
    let found = ctx.media.find(key);
    ctx.frame.used.insert(key);
    if !ctx.media.holds(key) {
        ctx.frame.wanted.push(Wanted::Svg {
            node: node_id,
            key,
            scale,
        });
    }
    Some(match found {
        Some((held, RasterState::Ready(pic))) => {
            ctx.frame.used.insert(held);
            let label = match el.attr("aria-label") {
                Some(label) => label.to_owned(),
                None => tr_s!("html.drawing"),
            };
            render_raster_box(node_id, &pic, style, label, ctx)
        }
        Some((_, RasterState::Failed(error))) => picture_failed(&error, cx),
        None => {
            let mut placeholder = block().round(6.0);
            style.apply_to(placeholder.style(), ctx.viewport_width);
            fit_media_box(placeholder.style(), style, w, h);
            maybe_center_media(placeholder.widget(), style)
        }
    })
}

fn picture_failed(reason: &str, cx: &ClientUi) -> Widget {
    block()
        .pad(8.0)
        .round(crate::material::radius_card(cx))
        .border(1.)
        .border_color(cx.theme().border)
        .text_secondary(false, cx)
        .child(reason.to_owned())
        .widget()
}

fn render_img_element(
    node_id: NodeId,
    el: &ElementData,
    style: &ComputedStyle,
    ctx: &mut RenderCtx<'_>,
    cx: &ClientUi,
) -> Option<Widget> {
    let alt = el.attr("alt").filter(|alt| !alt.is_empty());
    let Some(PictureOf::DataImage { content }) = ctx.computed.picture(node_id) else {
        return alt.map(|alt| {
            block()
                .pad_x(8.0)
                .pad_y(4.0)
                .round(4.0)
                .border(1.)
                .border_color(ctx.theme.border)
                .text_secondary(false, cx)
                .child(alt.to_string())
                .widget()
        });
    };
    let key = RasterKey::image(*content);
    let found = ctx.media.find(key);
    ctx.frame.used.insert(key);
    if !ctx.media.holds(key) {
        ctx.frame
            .wanted
            .push(Wanted::DataImage { node: node_id, key });
    }
    Some(match found {
        Some((_, RasterState::Ready(pic))) => {
            let label = match alt {
                Some(alt) => alt.to_owned(),
                None => tr_s!("html.image"),
            };
            render_raster_box(node_id, &pic, style, label, ctx)
        }
        Some((_, RasterState::Failed(error))) => picture_failed(&error, cx),
        None => block().width(120.0).height(80.0).widget(),
    })
}

fn render_raster_box(
    node_id: NodeId,
    pic: &super::raster::Picture,
    style: &ComputedStyle,
    label: String,
    ctx: &mut RenderCtx<'_>,
) -> Widget {
    let natural = fuju::Size::new(f32::from(pic.size().width), f32::from(pic.size().height));
    let (w, h) = fitted_media_size(natural, style, ctx.viewport_width);
    let source = pic.source();
    let viewer_source = source.clone();
    let clickable = w >= 64.0 || h >= 64.0;

    let fit = if matches!(style.height, Some(Length::Fraction(_)))
        && ctx
            .doc
            .element(node_id)
            .is_some_and(|el| el.tag == "svg" && el.attr("viewbox").is_none())
    {
        ImageFit::Fill
    } else {
        ImageFit::Contain
    };
    let mut image = crate::scene::picture(source).fill().object_fit(fit);
    if let Some(radius) = style.radius[0] {
        style.apply_radii(&mut image.style().props.corners, Some(radius));
    }

    let mut wrapper = block();
    style.apply_to(wrapper.style(), ctx.viewport_width);
    fit_media_box(wrapper.style(), style, w, h);

    let element = if clickable {
        wrapper
            .id(("html-picture", node_id))
            .pointer()
            .on_activate(move |_, window, cx| {
                cx.stop_propagation();
                crate::image_viewer::open(viewer_source.clone(), label.clone(), window, cx);
            })
            .child(image)
            .widget()
    } else {
        wrapper.child(image).widget()
    };
    maybe_center_media(element, style)
}

fn fit_media_box(target: &mut crate::scene::Skin, style: &ComputedStyle, w: f32, h: f32) {
    let layout = &mut target.props.layout;
    layout.size.width = match style.width {
        Some(Length::Fraction(share)) => percent(share),
        _ => length(w),
    };
    if !matches!(style.height, Some(Length::Fraction(_))) {
        layout.size.height = auto();
    }
    if let Some(Length::Points(max)) = style.max_width
        && style.max_height.is_none()
        && matches!(style.height, None | Some(Length::Auto))
    {
        layout.max_size.height = length(max * (h / w));
    }
    if layout.max_size.width.is_auto() {
        layout.max_size.width = percent(1.);
    }
    layout.aspect_ratio = Some(w / h);
    layout.flex_shrink = 1.;
}

fn maybe_center_media(element: Widget, style: &ComputedStyle) -> Widget {
    if style.margin_auto_x || matches!(style.text_align, Some(TextAlign::Center)) {
        hstack()
            .fill_width()
            .justify_center()
            .child(element)
            .widget()
    } else {
        element
    }
}

fn fitted_media_size(
    natural: fuju::Size,
    style: &ComputedStyle,
    viewport_width: f32,
) -> (f32, f32) {
    let nat_w = natural.width.max(1.0);
    let nat_h = natural.height.max(1.0);
    let aspect = nat_w / nat_h;
    let max_w = (viewport_width - 8.0).max(120.0);

    let explicit_w = super::style::resolve_length(style.width, max_w);
    let explicit_h = super::style::resolve_length(style.height, 480.0);

    let (mut w, mut h) = match (explicit_w, explicit_h) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w / aspect),
        (None, Some(h)) => (h * aspect, h),
        (None, None) => (nat_w, nat_h),
    };

    if w > max_w {
        let scale = max_w / w;
        w = max_w;
        h *= scale;
    }
    (w.max(1.0), h.max(1.0))
}

fn text_box(text: &str, font_size: f32) -> crate::scene::Block {
    if !can_wrap(text) {
        return block().single_line();
    }
    let mut longest = 0.0f32;
    let mut word = 0.0f32;
    for c in text.chars() {
        if c.is_whitespace() {
            word = 0.0;
        } else if is_cjk(c) {
            word = 0.0;
            longest = longest.max(1.0);
        } else {
            word += 0.6;
            longest = longest.max(word);
        }
    }
    block().min_width(longest * font_size)
}

fn can_wrap(text: &str) -> bool {
    text.trim().chars().any(|c| c.is_whitespace() || is_cjk(c))
}

fn normalize_text(text: &str, mode: WhiteSpaceMode) -> String {
    if matches!(mode, WhiteSpaceMode::Pre | WhiteSpaceMode::PreWrap) {
        return text.to_string();
    }
    let preserve_newlines = matches!(mode, WhiteSpaceMode::PreLine);
    let mut out = String::with_capacity(text.len());
    let mut prev_space = false;
    for ch in text.chars() {
        if preserve_newlines && ch == '\n' {
            out.push('\n');
            prev_space = false;
        } else if ch.is_whitespace() && ch != '\u{00a0}' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn apply_text_transform(text: &str, transform: TextTransform) -> String {
    match transform {
        TextTransform::None => text.to_string(),
        TextTransform::Uppercase => text.to_uppercase(),
        TextTransform::Lowercase => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut cap_next = true;
            for ch in text.chars() {
                if ch.is_whitespace() {
                    cap_next = true;
                    out.push(ch);
                } else if cap_next {
                    for uc in ch.to_uppercase() {
                        out.push(uc);
                    }
                    cap_next = false;
                } else {
                    out.push(ch);
                }
            }
            out
        }
    }
}
