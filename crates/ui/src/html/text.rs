use crate::ui_prelude::*;
use std::ops::Range;
use std::rc::Rc;

use crate::markdown::nodes::TextPosition;
use crate::markdown::selection::{EntryText, Membership, PaintedRun, PaintedRuns, RunOrigin};
use crate::scene::{Control, RunStyle};
use fuju::Cursor;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Lead {
    #[default]
    Nothing,
    Break,
}

struct Segment {
    text: SmolStr,
    row: Option<u32>,
    cell: Option<u32>,
    flow: Option<u32>,
    lead: Lead,
}

#[derive(Default)]
pub(crate) struct PageText {
    segments: Vec<Segment>,
}

fn position(segment: usize, offset: usize) -> TextPosition {
    TextPosition {
        path: vec![segment as u32],
        line: 0,
        offset,
    }
}

impl EntryText for PageText {
    fn text_between(&self, start: &TextPosition, end: &TextPosition) -> String {
        let mut text = String::new();
        let mut before: Option<&Segment> = None;
        for (ix, segment) in self.segments.iter().enumerate() {
            let (first, last) = (position(ix, 0), position(ix, segment.text.len()));
            if *end <= first || *start >= last {
                continue;
            }
            let at = |position: &TextPosition, default: usize| {
                if position.path == first.path {
                    segment
                        .text
                        .floor_char_boundary(position.offset.min(segment.text.len()))
                } else {
                    default
                }
            };
            let (from, to) = (at(start, 0), at(end, segment.text.len()));
            let Some(piece) = segment.text.get(from..to).filter(|piece| !piece.is_empty()) else {
                continue;
            };
            if let Some(before) = before {
                let same = |a: Option<u32>, b: Option<u32>| a.is_some() && a == b;
                text.push_str(if same(before.flow, segment.flow) {
                    match segment.lead {
                        Lead::Nothing => "",
                        Lead::Break => "\n",
                    }
                } else if same(before.row, segment.row) && before.cell != segment.cell {
                    "\t"
                } else {
                    "\n"
                });
            }
            text.push_str(piece);
            before = Some(segment);
        }
        text
    }

    fn extent(&self) -> Option<(TextPosition, TextPosition)> {
        let last = self.segments.len().checked_sub(1)?;
        Some((
            position(0, 0),
            position(last, self.segments[last].text.len()),
        ))
    }

    fn segment_text(&self, path: &[u32], line: u32) -> Option<String> {
        let [segment] = path else {
            return None;
        };
        (line == 0)
            .then(|| self.segments.get(*segment as usize))
            .flatten()
            .map(|segment| segment.text.to_string())
    }
}

#[derive(Clone)]
pub(super) struct Selecting {
    pub(super) membership: Membership,
    pub(super) runs: PaintedRuns,
}

#[derive(Default)]
pub(super) struct TextSink {
    pub(super) text: PageText,
    pub(super) selecting: Option<Selecting>,
    row: Option<u32>,
    cell: Option<u32>,
    flow: Option<u32>,
    lead: Lead,
    link: bool,
    scopes: u32,
}

pub(super) struct Scope {
    row: Option<u32>,
    cell: Option<u32>,
    flow: Option<u32>,
    link: bool,
}

impl TextSink {
    pub(super) fn selecting(selecting: Option<Selecting>) -> Self {
        Self {
            selecting,
            ..Self::default()
        }
    }

    fn scope(&mut self) -> (Scope, u32) {
        self.scopes += 1;
        (
            Scope {
                row: self.row,
                cell: self.cell,
                flow: self.flow,
                link: self.link,
            },
            self.scopes,
        )
    }

    pub(super) fn enter_row(&mut self) -> Scope {
        let (outer, id) = self.scope();
        (self.row, self.cell, self.flow) = (Some(id), None, None);
        outer
    }

    pub(super) fn enter_cell(&mut self) -> Scope {
        let (outer, id) = self.scope();
        (self.cell, self.flow) = (Some(id), None);
        outer
    }

    pub(super) fn enter_flow(&mut self) -> Scope {
        let (outer, id) = self.scope();
        if self.flow.is_none() {
            self.flow = Some(id);
            self.lead = Lead::Nothing;
        }
        outer
    }

    pub(super) fn enter_link(&mut self) -> Scope {
        let (outer, _) = self.scope();
        self.link = true;
        outer
    }

    pub(super) fn leave(&mut self, outer: Scope) {
        (self.row, self.cell, self.flow, self.link) =
            (outer.row, outer.cell, outer.flow, outer.link);
    }

    pub(super) fn line_break(&mut self) {
        self.lead = Lead::Break;
    }

    pub(super) fn run(&mut self, text: String, highlights: Vec<(Range<usize>, RunStyle)>) -> Run {
        let text = SmolStr::from(text);
        let segment = self.text.segments.len() as u32;
        self.text.segments.push(Segment {
            text: text.clone(),
            row: self.row,
            cell: self.cell,
            flow: self.flow,
            lead: std::mem::take(&mut self.lead),
        });
        Run {
            highlights,
            text,
            selecting: self
                .selecting
                .clone()
                .map(|selecting| (selecting, RunOrigin::new(Rc::from([segment])))),
            ibeam: !self.link,
        }
    }
}

pub(super) struct Run {
    text: SmolStr,
    highlights: Vec<(Range<usize>, RunStyle)>,
    selecting: Option<(Selecting, RunOrigin)>,
    ibeam: bool,
}

impl Control for Run {
    fn compose(self, _: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let selected = self
            .selecting
            .as_ref()
            .and_then(|(s, o)| s.membership.selected_range(o, self.text.len(), cx))
            .map(|r| (r, cx.theme().selection));
        Widget::retained(None, move |branch, key, _, style| {
            let mut p = style.label(self.text.as_str().into());
            if self.ibeam && self.selecting.is_some() {
                p.cursor = Some(Cursor::Text);
            }
            p.spans
                .extend(self.highlights.into_iter().map(|(r, h)| h.span(r, style)));
            p.text_marks.extend(selected);
            branch.node(
                key,
                p,
                |v, _| {
                    if let Some((selecting, origin)) = self.selecting {
                        selecting.runs.push(PaintedRun {
                            origin,
                            text: self.text,
                            at: 0,
                            layout: v.layout_ref(),
                        });
                    }
                },
                |_| {},
            );
        })
    }
}
