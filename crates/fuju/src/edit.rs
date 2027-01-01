//! Text editing works in UTF-8 offsets. Preedit is never committed to the model.
use crate::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
mod buffer;
pub use buffer::EditBuffer;
pub(crate) use buffer::SharedEditor;
mod history;
use history::{History, Kind};
mod commands;
pub use commands::*;
mod input;
pub use input::*;
type Filter = std::rc::Rc<dyn Fn(&str) -> bool>;

#[derive(Default)]
struct Snapshot {
    text: String,
    anchor: usize,
    cursor: usize,
}

#[derive(Default)]
pub struct Editor {
    current: Snapshot,
    history: History,
    checked_single_line: bool,
    pub multiline: bool,
    pub convention: EditingConvention,
    pub viewport: Size,
    composition: Option<input::Composition>,
    pub options: FieldOptions,
    filter: Option<Filter>,
    goal: Option<f32>,
    affinity: Affinity,
    pub(crate) follow: bool,
    pub(crate) revision: u64,
    drag: Option<(u8, Range<usize>)>,
    pub(crate) offset: Point,
    pub(crate) placement: Option<LayoutRef>,
}

#[derive(Copy, Clone)]
pub(crate) enum Transfer {
    Copy,
    Cut,
}
fn floor(text: &str, n: usize) -> usize {
    text.floor_char_boundary(n.min(text.len()))
}
impl Editor {
    pub fn new(text: String) -> Self {
        Self {
            current: Snapshot {
                text,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    /// Last completed placement of the displayed text, including IME marked
    /// text, field scrolling and parent transforms. Hidden or detached fields
    /// have no geometry. This lookup does not subscribe to changes.
    pub fn geometry(&self) -> Option<TextGeometry> {
        self.placement.as_ref()?.text()
    }
    pub fn text(&self) -> &str {
        &self.current.text
    }
    pub fn cursor(&self) -> usize {
        self.current.cursor
    }
    pub fn selection(&self) -> Range<usize> {
        let a = self.current.anchor;
        let b = self.cursor();
        a.min(b)..a.max(b)
    }
    pub fn select(&mut self, anchor: usize, cursor: usize) {
        self.history.end_group();
        self.set_selection(anchor, cursor);
    }
    fn set_selection(&mut self, anchor: usize, cursor: usize) {
        self.goal = None;
        self.follow = true;
        self.affinity = Affinity::Downstream;
        self.current.anchor = floor(self.text(), anchor);
        self.current.cursor = floor(self.text(), cursor);
    }
    /// Replace the document from an external model, discarding local history if it differs.
    pub fn sync(&mut self, text: &str) {
        if self.text() == text {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        self.current.text = text.to_owned();
        self.select(self.current.anchor, self.cursor());
        self.composition = None;
        self.history = History::default();
        self.checked_single_line = false;
    }
    pub fn replace(&mut self, s: &str) {
        self.replace_range(None, s, None);
    }
    fn restored(&mut self) {
        self.checked_single_line = false;
        self.revision = self.revision.wrapping_add(1);
        self.composition = None;
        self.follow = true;
        self.affinity = Affinity::Downstream;
        self.goal = None;
    }
    pub fn undo(&mut self) {
        if !self.options.read_only && self.history.undo(&mut self.current) {
            self.restored();
        }
    }
    pub fn redo(&mut self) {
        if !self.options.read_only && self.history.redo(&mut self.current) {
            self.restored();
        }
    }
    pub fn selected(&self) -> &str {
        &self.text()[self.selection()]
    }
    pub fn presented(&self) -> std::borrow::Cow<'_, str> {
        self.composition
            .as_ref()
            .map_or(self.text(), |c| c.text.as_str())
            .into()
    }
    pub fn presented_caret(&self) -> usize {
        self.presented_selection().cursor
    }
    pub fn caret_hit(&self) -> TextHit {
        TextHit {
            offset: self.presented_caret(),
            affinity: self.affinity,
        }
    }
    fn displayed_word(
        &self,
        layout: &TextLayout,
        offset: usize,
        point: Option<Point>,
    ) -> Range<usize> {
        let at = point
            .and_then(|p| layout.character_at(p + self.offset))
            .unwrap_or(offset);
        TextBoundaries(self.text())
            .object(layout, at)
            .unwrap_or_else(|| self.word(offset))
    }
    fn go_hit(&mut self, hit: TextHit, extend: bool) {
        if let Some(c) = &self.composition {
            // Hit offsets address the displayed buffer, including marked text.
            let anchor = if extend {
                c.selection.anchor
            } else {
                hit.offset
            };
            if self.apply(&TextEdit::Select(TextSelection::new(anchor, hit.offset))) {
                self.goal = None;
                self.affinity = hit.affinity;
                return;
            }
            // A filter rejected the commit when crossing the mark's edge.
            self.cancel_mark();
        }
        self.go(hit.offset, extend);
        self.affinity = hit.affinity;
    }
    fn go(&mut self, p: usize, extend: bool) {
        self.select(if extend { self.current.anchor } else { p }, p)
    }
    pub(crate) fn reveal(&mut self, layout: &TextLayout, area: Size) {
        let caret = layout.caret_rect(self.caret_hit());
        self.follow = false;
        self.offset.x = self
            .offset
            .x
            .max(caret.right() - area.width)
            .min(caret.x)
            .max(0.);
        self.offset.y = self
            .offset
            .y
            .max(caret.bottom() - area.height)
            .min(caret.y)
            .max(0.);
    }
    /// Input consumed by the editor never bubbles as an application shortcut.
    pub fn handle(
        &mut self,
        event: &Event,
        layout: &TextLayout,
        clipboard: &mut Option<String>,
    ) -> bool {
        let mut transfer = None;
        let handled = self.handle_deferred(event, layout, &mut transfer, 1);
        if let Some(op) = transfer {
            *clipboard = Some(self.selected().to_owned());
            if matches!(op, Transfer::Cut) {
                self.replace("");
            }
        }
        handled
    }
    // A host may need to leave the editor borrow to write to the system
    // clipboard. The caller owns the deletion once the write succeeds.
    pub(crate) fn handle_deferred(
        &mut self,
        event: &Event,
        layout: &TextLayout,
        transfer: &mut Option<Transfer>,
        clicks: u8,
    ) -> bool {
        match event {
            Event::Edit(edit) => return self.apply(edit),
            Event::Preedit { text, selection } => {
                if text.is_empty() {
                    self.cancel_mark();
                } else {
                    let selection = selection
                        .as_ref()
                        .map_or(TextSelection::caret(text.len()), |s| {
                            TextSelection::new(floor(text, s.start), floor(text, s.end))
                        });
                    self.replace_range(None, text, Some(selection));
                }
            }
            Event::Focus(false) => {
                self.history.end_group();
                self.cancel_mark();
                self.drag = None;
                return false;
            }
            Event::Text(s) | Event::Paste(s) => {
                if !s.is_empty() {
                    let s = if self.multiline {
                        s.replace("\r\n", "\n").replace('\r', "\n")
                    } else {
                        s.replace(['\n', '\r', '\u{2028}', '\u{2029}'], "")
                    };
                    let kind =
                        if matches!(event, Event::Text(_)) && s.graphemes(true).nth(1).is_none() {
                            Kind::Type
                        } else {
                            Kind::Single
                        };
                    if !s.is_empty() && !self.splice(None, &s, None, kind) {
                        self.cancel_mark();
                    }
                }
            }
            Event::Cut | Event::Copy => {
                if self.options.purpose == InputPurpose::Password || self.is_composing() {
                    return true;
                }
                if self.selection().is_empty() {
                    return false;
                }
                *transfer = Some(if matches!(event, Event::Cut) && !self.options.read_only {
                    Transfer::Cut
                } else {
                    Transfer::Copy
                });
            }
            Event::PointerDown {
                position,
                button: Button::Primary,
                modifiers,
            } => {
                let hit = layout.hit_caret(*position + self.offset);
                if clicks >= 2 && !self.apply(&TextEdit::Unmark) {
                    self.cancel_mark();
                }
                if clicks >= 3 {
                    self.apply(&TextEdit::SelectLine(hit.offset));
                } else if clicks == 2 {
                    let word = self.displayed_word(layout, hit.offset, Some(*position));
                    self.select(word.start, word.end);
                } else {
                    self.go_hit(hit, modifiers.shift);
                }
                self.drag = Some((clicks, self.presented_selection().range()));
            }
            Event::PointerMove(p) => {
                let Some((clicks, base)) = self.drag.clone() else {
                    return false;
                };
                let hit = layout.hit_caret(*p + self.offset);
                if clicks < 2 {
                    self.go_hit(hit, true);
                } else {
                    let r = if clicks >= 3 {
                        self.line(hit.offset)
                    } else {
                        self.displayed_word(layout, hit.offset, Some(*p))
                    };
                    if r.start < base.start {
                        self.select(base.end, r.start);
                    } else {
                        self.select(base.start, r.end.max(base.end));
                    }
                }
            }
            Event::PointerUp { .. } | Event::PointerCancel => {
                self.drag = None;
                return false;
            }
            Event::Key {
                key,
                down: true,
                modifiers: m,
                ..
            } => {
                if self.composition.is_some() {
                    if key == "Escape" {
                        self.cancel_mark()
                    }
                    return true;
                }
                let Some(cmd) = self.convention.command(key, *m) else {
                    return false;
                };
                return self.execute(cmd, layout, transfer);
            }
            Event::TextCommand(cmd) => return self.execute(*cmd, layout, transfer),
            _ => return false,
        }
        true
    }
}
