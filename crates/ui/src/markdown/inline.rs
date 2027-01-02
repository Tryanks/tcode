use crate::ui_prelude::*;
use std::{ops::Range, rc::Rc, sync::Arc};

use super::{
    nodes::{InlineNode, LinkMark},
    selection::{PaintedRun, RunOrigin},
    state::{MarkdownState, PendingContextTarget, PendingLinkMenu},
};
use crate::scene::{Control, Key, RunStyle, Typography};
use crate::widgets::tooltip::Tooltip;
use fuju::{Button, Cursor, Event, TextSpan, TextStyle};

struct Segment {
    origin: RunOrigin,
    text: SmolStr,
    at: usize,
}

pub(super) struct Inline {
    id: ViewKey,
    view: Model<MarkdownState>,
    text: String,
    links: Vec<(Range<usize>, LinkMark)>,
    highlights: Vec<(Range<usize>, RunStyle)>,
    font_overrides: Vec<(Range<usize>, SmolStr)>,
    segments: Vec<Segment>,
    objects: Vec<(Range<usize>, Widget)>,
}

fn shifted(range: &Range<usize>, by: usize) -> Range<usize> {
    range.start + by..range.end + by
}

impl Inline {
    pub(super) fn new(id: impl Into<ViewKey>, view: Model<MarkdownState>, text: String) -> Self {
        Self {
            id: id.into(),
            view,
            text,
            links: vec![],
            highlights: vec![],
            font_overrides: vec![],
            segments: vec![],
            objects: vec![],
        }
    }

    pub(super) fn highlighted(mut self, runs: Vec<(Range<usize>, RunStyle)>) -> Self {
        self.highlights = runs;
        self
    }

    pub(super) fn origin(mut self, origin: Option<RunOrigin>) -> Self {
        if let Some(origin) = origin {
            self.segments.push(Segment {
                origin,
                text: self.text.as_str().into(),
                at: 0,
            });
        }
        self
    }

    pub(super) fn push_text(
        &mut self,
        node: &InlineNode,
        origin: Option<RunOrigin>,
        cx: &ClientUi,
    ) {
        let at = self.text.len();
        self.text.push_str(&node.text);
        if let Some(origin) = origin {
            self.segments.push(Segment {
                origin,
                text: node.text.clone(),
                at,
            });
        }
        for (range, mark) in &node.marks {
            if range.is_empty() {
                continue;
            }
            let range = shifted(range, at);
            let mut style = RunStyle {
                weight: mark.bold.then_some(700),
                italic: mark.italic.then_some(true),
                strike: mark.strikethrough,
                ..Default::default()
            };
            if mark.code {
                style.background = Some(cx.theme().muted);
                self.font_overrides
                    .push((range.clone(), cx.theme().mono_font_family.clone()));
            }
            if let Some(link) = &mark.link {
                if let Some((last, previous)) = self.links.last_mut()
                    && last.end == range.start
                    && previous == link
                {
                    last.end = range.end;
                } else {
                    self.links.push((range.clone(), link.clone()));
                }
                style.color = Some(cx.theme().link);
                style.underline = true;
            }
            if style == RunStyle::default() {
                continue;
            }
            if let Some((last, previous)) = self.highlights.last_mut()
                && last.end == range.start
                && *previous == style
            {
                last.end = range.end;
            } else {
                self.highlights.push((range, style));
            }
        }
    }

    pub(super) fn embed(&mut self, item: Widget) {
        let start = self.text.len();
        self.text.push('\u{fffc}');
        self.objects.push((start..self.text.len(), item));
    }
}

fn spans(
    text: &str,
    style: &Typography,
    highlights: Vec<(Range<usize>, RunStyle)>,
    fonts: Vec<(Range<usize>, SmolStr)>,
) -> Vec<TextSpan> {
    let mut spans = Vec::with_capacity(highlights.len() + fonts.len());
    for (range, run) in highlights {
        let start = text.floor_char_boundary(range.start.min(text.len()));
        let end = text.ceil_char_boundary(range.end.min(text.len()));
        if start < end {
            spans.push(run.span(start..end, style));
        }
    }
    for (range, family) in fonts {
        let start = text.floor_char_boundary(range.start.min(text.len()));
        let end = text.ceil_char_boundary(range.end.min(text.len()));
        if start >= end {
            continue;
        }
        let font = spans
            .iter()
            .rev()
            .find_map(|span| {
                span.range
                    .contains(&start)
                    .then_some(span.style.font.as_ref())
                    .flatten()
            })
            .unwrap_or(&style.font);
        spans.push(TextSpan {
            range: start..end,
            style: TextStyle {
                font: Some(fuju::Font {
                    family: family.as_str().into(),
                    ..font.clone()
                }),
                ..Default::default()
            },
        });
    }
    spans
}

impl Control for Inline {
    fn compose(mut self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let state = self.view.read(cx);
        let runs = state.runs.clone();
        let selectable = state.is_selectable() && !self.segments.is_empty();
        let mut marks = Vec::new();
        let mut fades = Vec::new();
        for segment in &self.segments {
            let Segment { origin, text, at } = segment;
            if let Some(range) = state.highlighted_range(origin, text.len()) {
                marks.push((shifted(&range, *at), cx.theme().warning.opacity(0.35)));
            }
            if let Some(range) = state.selected_range(origin, text.len(), cx) {
                marks.push((shifted(&range, *at), cx.theme().selection));
            }
            fades.extend(
                super::stream_fade::on_chars(text, state.fades(origin, text.len()))
                    .into_iter()
                    .map(|(r, v)| (shifted(&r, *at), v)),
            );
        }
        if !fades.is_empty() {
            self.highlights = super::stream_fade::fade_highlights(&self.highlights, &fades);
        }
        let owner = (!self.links.is_empty()).then(|| {
            window.with_id(self.id.clone(), |w| {
                w.local("inline-tooltip", cx, |_, _| {
                    crate::overlay::TooltipOwner::default()
                })
            })
        });
        window.with_id(self.id.clone(), |w| {
            for (i, (_, child)) in self.objects.iter_mut().enumerate() {
                w.with_id(i, |w| child.resolve(w, cx));
            }
        });
        let text: Arc<str> = self.text.into();
        Widget::retained(
            Some(Key::Named(self.id)),
            move |branch, key, page, style| {
                let mut props = style.label(text.clone());
                props.text_marks = marks;
                props.links = self.links.iter().map(|(r, _)| r.clone()).collect();
                if selectable {
                    props.cursor = Some(Cursor::Text);
                }
                props
                    .spans
                    .extend(spans(&text, style, self.highlights, self.font_overrides));
                props.inline_offsets = self.objects.iter().map(|(r, _)| r.start).collect();
                branch.node(
                    key,
                    props,
                    |v, _| {
                        let layout = v.layout_ref();
                        for Segment { origin, text, at } in self.segments {
                            runs.push(PaintedRun {
                                origin,
                                text,
                                at,
                                layout: layout.clone(),
                            });
                        }
                        if let Some(owner) = owner {
                            let view = self.view;
                            let page = page.clone();
                            let links = self.links;
                            let hide = owner.clone();
                            let leave = page.clone();
                            v.on_event(move |cx, event| {
                                if matches!(event, Event::Hover(false)) {
                                    leave.event(cx, |window, cx| {
                                        crate::widgets::tooltip::track_part(&hide, None, window, cx)
                                    });
                                }
                                false
                            })
                            .on_capture(move |cx, event| {
                                if !matches!(
                                    event,
                                    Event::PointerDown { .. }
                                        | Event::PointerUp { .. }
                                        | Event::LongPress { .. }
                                        | Event::PointerMove(_)
                                        | Event::PointerCancel
                                ) {
                                    return false;
                                }
                                let Some(info) = cx.event_info() else {
                                    return false;
                                };
                                let position = info.position;
                                let geometry = layout.text();
                                let link = geometry
                                    .as_ref()
                                    .and_then(|g| g.character_at(position))
                                    .and_then(|byte| {
                                        links
                                            .iter()
                                            .enumerate()
                                            .find(|(_, (r, _))| r.contains(&byte))
                                    });
                                page.route(cx, false, |window, cx| match event {
                                    Event::PointerMove(_) => {
                                        let part = link.and_then(|(index, (range, mark))| {
                                            if cx.has_active_drag() || window.last_input_was_touch()
                                            {
                                                return None;
                                            }
                                            let row = geometry
                                                .as_ref()?
                                                .selection(range.clone())
                                                .find(|r| r.contains(position))?;
                                            let view = view.clone();
                                            let url = mark.url.clone();
                                            let tooltip: crate::overlay::TooltipBuilder =
                                                Rc::new(move |_, cx| {
                                                    Tooltip::new(
                                                        view.read(cx)
                                                            .resolve_link(&url, cx)
                                                            .tooltip_text(),
                                                    )
                                                });
                                            Some((index, row, tooltip))
                                        });
                                        crate::widgets::tooltip::track_part(
                                            &owner, part, window, cx,
                                        );
                                    }
                                    Event::PointerDown {
                                        button: Button::Secondary,
                                        ..
                                    }
                                    | Event::LongPress { .. } => {
                                        if let Some((_, (range, mark))) = link {
                                            let pending =
                                                PendingContextTarget::Link(PendingLinkMenu {
                                                    target: view
                                                        .read(cx)
                                                        .resolve_link(&mark.url, cx),
                                                    text: text
                                                        .get(range.clone())
                                                        .unwrap_or_default()
                                                        .into(),
                                                    raw_url: mark.url.clone(),
                                                });
                                            view.update(cx, |state, cx| {
                                                state.set_pending_context(Some(pending), cx)
                                            });
                                        }
                                    }
                                    Event::PointerDown {
                                        button: Button::Primary,
                                        ..
                                    } => {
                                        view.update(cx, |s, _| {
                                            s.link_press_origin = link.map(|_| position)
                                        });
                                    }
                                    Event::PointerCancel => {
                                        view.update(cx, |s, _| s.link_press_origin = None);
                                    }
                                    Event::PointerUp {
                                        button: Button::Primary,
                                        ..
                                    } => {
                                        if let Some(origin) =
                                            view.update(cx, |s, _| s.link_press_origin.take())
                                            && let Some((_, (range, mark))) = link
                                            && info.clicks == 1
                                            && (position.x - origin.x).abs() <= 3.
                                            && (position.y - origin.y).abs() <= 3.
                                            && geometry
                                                .as_ref()
                                                .and_then(|g| g.character_at(origin))
                                                .is_some_and(|i| range.contains(&i))
                                        {
                                            cx.stop_propagation();
                                            MarkdownState::open_link(&view, &mark.url, window, cx);
                                        }
                                    }
                                    _ => {}
                                })
                            });
                        }
                    },
                    |branch| {
                        for (index, (_, child)) in self.objects.into_iter().enumerate() {
                            child.place(index, branch, style, page);
                        }
                    },
                );
            },
        )
    }
}
