use crate::ui_prelude::*;
use std::{
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex},
};

use crate::widgets::tooltip::Tooltip;
use gpui::{
    Bounds, CursorStyle, Element, GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior,
    InspectorElementId, InteractiveText, LayoutId, LongPressEvent, MouseButton, MouseDownEvent,
    MouseUpEvent, Point, StyledText, TextLayout, TextRun, TextStyle, TouchPhase, point,
};

use super::{
    nodes::LinkMark,
    selection::{
        AnnotationHighlight, PaintedRun, RunOrigin, annotation_run_range, paint_annotation_badge,
        paint_highlight_range,
    },
    state::{MarkdownState, PendingContextTarget, PendingLinkMenu},
};

#[derive(Debug, Default, PartialEq)]
pub(super) struct InlineState {
    pub(super) text: SharedString,
}

impl InlineState {
    pub(super) fn shared(text: SharedString) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self { text }))
    }

    pub(super) fn set_text(&mut self, text: SharedString) {
        self.text = text;
    }
}

pub(super) struct Inline {
    id: ElementId,
    math_glyph: Option<(gpui::GlyphId, Pixels)>,
    view: Entity<MarkdownState>,
    text: SharedString,
    links: Rc<Vec<(Range<usize>, LinkMark)>>,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    font_overrides: Vec<(Range<usize>, SharedString)>,
    interactive_text: InteractiveText,
    text_layout: TextLayout,
    origin: Option<RunOrigin>,
    selected: Option<Range<usize>>,
    annotation_ranges: Vec<(Range<usize>, usize, AnnotationHighlight, bool)>,
    link_rows: Rc<Vec<LinkRow>>,
}

struct LinkRow {
    link: usize,
    hitbox: Hitbox,
    placement: Bounds<Pixels>,
}

impl Inline {
    pub(super) fn new(
        id: impl Into<ElementId>,
        view: Entity<MarkdownState>,
        state: Arc<Mutex<InlineState>>,
        links: Vec<(Range<usize>, LinkMark)>,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        font_overrides: Vec<(Range<usize>, SharedString)>,
    ) -> Self {
        let id = id.into();
        let text = state.lock().unwrap().text.clone();
        let styled_text = StyledText::new(text.clone());
        let text_layout = styled_text.layout().clone();
        Self {
            id: id.clone(),
            math_glyph: None,
            view,
            text: text.clone(),
            links: Rc::new(links),
            highlights,
            font_overrides,
            interactive_text: InteractiveText::new(id, styled_text),
            text_layout,
            origin: None,
            selected: None,
            annotation_ranges: Vec::new(),
            link_rows: Rc::default(),
        }
    }

    pub(super) fn origin(mut self, origin: Option<RunOrigin>) -> Self {
        self.origin = origin;
        self
    }

    pub(super) fn math_glyph(mut self, glyph: gpui::GlyphId, baseline: Pixels) -> Self {
        self.math_glyph = Some((glyph, baseline));
        self
    }

    fn link_for_position(
        layout: &TextLayout,
        links: &[(Range<usize>, LinkMark)],
        position: Point<Pixels>,
    ) -> Option<LinkMark> {
        Self::link_and_range_for_position(layout, links, position).map(|(_, link)| link)
    }

    fn record_link(
        view: &Entity<MarkdownState>,
        layout: &TextLayout,
        links: &[(Range<usize>, LinkMark)],
        text: &SharedString,
        position: Point<Pixels>,
        cx: &mut App,
    ) {
        let Some((range, link)) = Self::link_and_range_for_position(layout, links, position) else {
            return;
        };
        let pending = PendingContextTarget::Link(PendingLinkMenu {
            target: view.read(cx).resolve_link(&link.url, cx),
            text: text.get(range).map(SharedString::from).unwrap_or_default(),
            raw_url: link.url,
        });
        view.update(cx, |state, cx| state.set_pending_context(Some(pending), cx));
    }

    fn rows(layout: &TextLayout, range: &Range<usize>) -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
        let text = layout.bounds();
        let line_height = layout.line_height();
        let (Some(start), Some(end)) = (
            layout.position_for_index(range.start),
            layout.position_for_index(range.end),
        ) else {
            return Vec::new();
        };
        let last = ((end.y - start.y) / line_height).round().max(0.) as usize;
        (0..=last)
            .filter_map(|row| {
                let top = start.y + line_height * row as f32;
                let left = if row == 0 { start.x } else { text.left() };
                let (right, edge) = if row == last {
                    (end.x, end.x)
                } else {
                    let ends_at = layout
                        .index_for_position(point(Pixels::MAX, top + line_height / 2.))
                        .unwrap_or_else(|ix| ix);
                    let right = layout
                        .position_for_index(ends_at)
                        .map_or(text.right(), |position| position.x);
                    (right, text.right())
                };
                let rect =
                    |right| Bounds::from_corners(point(left, top), point(right, top + line_height));
                (right > left).then(|| (rect(right), rect(edge.max(left))))
            })
            .collect()
    }

    fn link_and_range_for_position(
        layout: &TextLayout,
        links: &[(Range<usize>, LinkMark)],
        position: Point<Pixels>,
    ) -> Option<(Range<usize>, LinkMark)> {
        let offset = layout.index_for_position(position).ok()?;
        links
            .iter()
            .find(|(range, _)| range.contains(&offset))
            .map(|(range, link)| (range.clone(), link.clone()))
    }

    fn annotation_for_position(
        layout: &TextLayout,
        annotations: &[(Range<usize>, usize, AnnotationHighlight, bool)],
        position: Point<Pixels>,
    ) -> Option<(usize, Range<usize>)> {
        let offset = layout.index_for_position(position).ok()?;
        annotations.iter().find_map(|(range, number, kind, _)| {
            (*kind == AnnotationHighlight::Pending && *number > 0 && range.contains(&offset))
                .then(|| (*number - 1, range.clone()))
        })
    }

    fn annotation_anchor_bounds(
        layout: &TextLayout,
        range: &Range<usize>,
        fallback: Point<Pixels>,
    ) -> Bounds<Pixels> {
        let height = layout.line_height();
        let Some(start) = layout.position_for_index(range.start) else {
            return Bounds::new(fallback, gpui::size(px(1.), height));
        };
        let end = layout.position_for_index(range.end);
        let right = match end {
            Some(end) if end.y == start.y => end.x.max(start.x + px(1.)),
            _ => layout.bounds().right().max(start.x + px(1.)),
        };
        Bounds::from_corners(start, point(right, start.y + height))
    }
}

impl Element for Inline {
    crate::element_head!((), Hitbox, this => Some(this.id.clone()));

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let text_style = window.text_style();
        let fades = self
            .origin
            .as_ref()
            .map(|origin| {
                let fades = self.view.read(cx).fades(origin, self.text.len());
                super::stream_fade::on_chars(&self.text, fades)
            })
            .unwrap_or_default();
        let faded;
        let highlights = if fades.is_empty() {
            &self.highlights
        } else {
            faded = super::stream_fade::fade_highlights(&self.highlights, &fades);
            &faded
        };
        let runs = text_runs(&self.text, &text_style, highlights);
        let len = self.text.len();
        let font_overrides = self
            .font_overrides
            .iter()
            .filter_map(|(range, family)| {
                let start = self.text.floor_char_boundary(range.start.min(len));
                let end = self.text.ceil_char_boundary(range.end.min(len));
                (start < end).then(|| (start..end, family.clone()))
            })
            .collect::<Vec<_>>();
        let styled_text = StyledText::new(self.text.clone())
            .with_runs(runs)
            .with_font_family_overrides(font_overrides);
        self.text_layout = styled_text.layout().clone();
        let interactive_text = InteractiveText::new(self.id.clone(), styled_text);
        self.interactive_text = if self.links.is_empty() {
            interactive_text
        } else {
            let ranges = self.links.iter().map(|(range, _)| range.clone()).collect();
            interactive_text.on_click(ranges, |_, _, _| {})
        };
        let (layout, _) = self
            .interactive_text
            .request_layout(global_id, inspector_id, window, cx);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = self
            .interactive_text
            .prepaint(id, inspector_id, bounds, &mut (), window, cx);
        self.link_rows = Rc::new(
            self.links
                .iter()
                .enumerate()
                .flat_map(|(link, (range, _))| {
                    Self::rows(&self.text_layout, range)
                        .into_iter()
                        .map(move |row| (link, row))
                })
                .map(|(link, (row, placement))| LinkRow {
                    link,
                    hitbox: window.insert_hitbox(row, HitboxBehavior::Normal),
                    placement,
                })
                .collect(),
        );
        let view = self.view.read(cx);
        if let Some(origin) = &self.origin {
            self.annotation_ranges = view
                .resolved_annotations
                .iter()
                .filter_map(|mark| {
                    let (range, is_end) = annotation_run_range(mark, origin, self.text.len())?;
                    Some((range, mark.number, mark.kind, is_end))
                })
                .collect();
        }
        if let (Some(origin), Some(_)) = (&self.origin, &view.selection) {
            self.selected = view.selected_range(origin, self.text.len(), cx);
            view.register_run(PaintedRun {
                origin: origin.clone(),
                text: self.text.clone(),
                layout: self.text_layout.clone(),
                bounds,
                visible: window.content_mask().bounds,
            });
        }
        hitbox
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let text_layout = self.text_layout.clone();
        if self.origin.is_some() && self.view.read(cx).is_selectable() {
            window.set_cursor_style(CursorStyle::IBeam, hitbox);
        }
        if let Some((glyph, baseline)) = self.math_glyph {
            let style = window.text_style();
            let font_id = window.text_system().resolve_font(&style.font());
            let _ = window.paint_glyph(
                bounds.origin + point(px(0.), baseline),
                font_id,
                glyph,
                style.font_size.to_pixels(window.rem_size()),
                style.color,
            );
        } else {
            self.interactive_text
                .paint(global_id, None, bounds, &mut (), hitbox, window, cx);
        }

        for (range, _, kind, _) in &self.annotation_ranges {
            let color = match kind {
                AnnotationHighlight::Pending | AnnotationHighlight::Draft => {
                    cx.theme().primary.alpha(0.22)
                }
                AnnotationHighlight::Flash => cx.theme().primary.alpha(0.45),
            };
            paint_highlight_range(range, color, &text_layout, bounds, window);
        }

        if let Some(selected) = &self.selected {
            super::selection::paint_selected(selected, &text_layout, bounds, window, cx);
        }

        for (range, number, kind, is_end) in &self.annotation_ranges {
            if *is_end && *number > 0 {
                paint_annotation_badge(
                    *number,
                    range.end,
                    *kind == AnnotationHighlight::Draft,
                    &text_layout,
                    window,
                    cx,
                );
            }
        }

        let owner = window.use_keyed_state("tcode-tooltip-trigger", cx, |_, _| {
            crate::overlay::TooltipOwner::default()
        });
        crate::widgets::tooltip::track_parts(
            owner,
            clone_move!(rows = self.link_rows, links = self.links, view = self.view => move |window, cx| {
                if cx.has_active_drag() {
                    return None;
                }
                let row = rows.iter().find(|row| row.hitbox.is_hovered(window))?;
                let (view, url) = (view.clone(), links.get(row.link)?.1.url.clone());
                let build: crate::overlay::TooltipBuilder = Rc::new(move |_, cx| {
                    Tooltip::new(view.read(cx).resolve_link(&url, cx).tooltip_text())
                });
                Some((row.link, row.placement, build))
            }),
            window,
            cx,
        );

        window.on_mouse_event(clone_move!(hitbox, layout = text_layout, links = self.links, annotations = self.annotation_ranges, text = self.text, view = self.view => move |event: &MouseDownEvent, phase, window, cx| {
                if !phase.bubble() || !hitbox.is_hovered(window) {
                    return;
                }
                match event.button {
                    MouseButton::Left => {
                        let origin = Self::link_for_position(&layout, &links, event.position)
                            .is_some()
                            .then_some(event.position);
                        let annotation = if origin.is_none() {
                            Self::annotation_for_position(&layout, &annotations, event.position)
                                .map(|(index, _)| (event.position, index))
                        } else {
                            None
                        };
                        view.update(cx, |state, _| {
                            state.link_press_origin = origin;
                            state.annotation_press_origin = annotation;
                        });
                    }
                    MouseButton::Right => {
                        Self::record_link(&view, &layout, &links, &text, event.position, cx);
                    }
                    _ => {}
                }
            }));

        window.on_mouse_event(clone_move!(hitbox, layout = text_layout, links = self.links, text = self.text, view = self.view => move |event: &LongPressEvent, phase, window, cx| {
                if phase.capture()
                    && event.phase == TouchPhase::Started
                    && hitbox.is_hovered(window)
                {
                    Self::record_link(&view, &layout, &links, &text, event.position, cx);
                }
            }));

        window.on_mouse_event({
            let links = self.links.clone();
            let annotations = self.annotation_ranges.clone();
            let layout = text_layout;
            let hitbox = hitbox.clone();
            let view = self.view.clone();
            move |event: &MouseUpEvent, phase, window, cx| {
                if !phase.bubble()
                    || event.button != MouseButton::Left
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                let (link_origin, annotation_origin) = view.update(cx, |state, _| {
                    (
                        state.link_press_origin.take(),
                        state.annotation_press_origin.take(),
                    )
                });
                if let Some(origin) = link_origin {
                    let moved = event.position - origin;
                    if event.click_count == 1
                        && moved.x.abs() <= px(3.)
                        && moved.y.abs() <= px(3.)
                        && let Some(link) = Self::link_for_position(&layout, &links, event.position)
                    {
                        cx.stop_propagation();
                        MarkdownState::open_link(&view, &link.url, window, cx);
                    }
                    return;
                }
                if let Some((origin, pressed_index)) = annotation_origin {
                    let moved = event.position - origin;
                    if event.click_count == 1
                        && moved.x.abs() <= px(3.)
                        && moved.y.abs() <= px(3.)
                        && let Some((index, range)) =
                            Self::annotation_for_position(&layout, &annotations, event.position)
                        && index == pressed_index
                    {
                        let anchor =
                            Self::annotation_anchor_bounds(&layout, &range, event.position);
                        cx.stop_propagation();
                        window.dispatch_action(
                            Box::new(super::EditPendingAnnotation::new(index, anchor)),
                            cx,
                        );
                    }
                }
            }
        });
    }
}

pub(super) fn text_runs(
    text: &str,
    style: &TextStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> Vec<TextRun> {
    let len = text.len();
    if len == 0 {
        return Vec::new();
    }
    let mut prev_end = 0;
    let mut needs_normalize = false;
    let mut clamped = Vec::with_capacity(highlights.len());
    for (range, highlight) in highlights {
        let start = text.floor_char_boundary(range.start.min(len));
        let end = text.ceil_char_boundary(range.end.min(len));
        if start >= end {
            continue;
        }
        if start < prev_end {
            needs_normalize = true;
        }
        prev_end = end;
        clamped.push((start..end, *highlight));
    }
    let normalized = if needs_normalize {
        gpui::combine_highlights(std::iter::empty(), clamped).collect()
    } else {
        clamped
    };
    let mut runs = Vec::new();
    let mut ix = 0;
    for (range, highlight) in normalized {
        if ix < range.start {
            runs.push(style.clone().to_run(range.start - ix));
        }
        runs.push(style.clone().highlight(highlight).to_run(range.len()));
        ix = range.end;
    }
    if ix < len {
        runs.push(style.to_run(len - ix));
    }
    runs
}
