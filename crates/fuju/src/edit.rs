//! Text editing works in UTF-8 offsets. Preedit is never committed to the model.
use crate::*;
use std::{
    cell::{Ref, RefCell, RefMut},
    ops::Range,
    rc::Rc,
};

#[derive(Default, Clone)]
pub struct EditBuffer(Rc<RefCell<Editor>>);

impl EditBuffer {
    pub fn new(editor: Editor) -> Self {
        Self(Rc::new(RefCell::new(editor)))
    }
    pub fn read(&self) -> Ref<'_, Editor> {
        self.0.borrow()
    }
    pub fn edit(&self) -> RefMut<'_, Editor> {
        self.0.borrow_mut()
    }
    pub(crate) fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl std::fmt::Debug for EditBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditBuffer").finish_non_exhaustive()
    }
}

use unicode_segmentation::UnicodeSegmentation;
mod commands;
pub use commands::*;
mod input;
pub use input::*;
type Filter = Box<dyn Fn(&str) -> bool>;

#[derive(Clone, Default)]
struct Snapshot {
    text: String,
    anchor: usize,
    cursor: usize,
}

#[derive(Default)]
pub struct Editor {
    current: Snapshot,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    pub multiline: bool,
    pub convention: EditingConvention,
    pub viewport: Size,
    pub(crate) geometry: Option<TextGeometry>,
    composition: Option<input::Composition>,
    pub options: FieldOptions,
    filter: Option<Filter>,
    goal: Option<f32>,
    affinity: Affinity,
    pub(crate) follow: bool,
    pub(crate) revision: u64,
    drag: Option<(u8, Range<usize>)>,
    pub(crate) offset: Point,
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
    pub fn geometry(&self) -> Option<&TextGeometry> {
        self.geometry.as_ref()
    }
    pub fn scroll(&self) -> Point {
        self.offset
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
        self.goal = None;
        self.follow = true;
        self.affinity = Affinity::Downstream;
        self.current.anchor = floor(self.text(), anchor);
        self.current.cursor = floor(self.text(), cursor);
    }
    pub fn sync(&mut self, text: &str) {
        if self.text() == text {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        self.current.text = text.to_owned();
        self.select(self.current.anchor, self.cursor());
        self.composition = None;
        self.undo.clear();
        self.redo.clear();
    }
    fn before_edit(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        if self.undo.len() >= 100 {
            self.undo.remove(0);
        }
        self.undo.push(self.current.clone());
        self.redo.clear();
        self.composition = None;
    }
    pub fn replace(&mut self, s: &str) {
        self.replace_range(None, s, None);
    }
    fn restored(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.composition = None;
        self.follow = true;
        self.affinity = Affinity::Downstream;
        self.goal = None;
    }
    pub fn undo(&mut self) {
        if !self.options.read_only
            && let Some(v) = self.undo.pop()
        {
            self.redo.push(std::mem::replace(&mut self.current, v));
            self.restored();
        }
    }
    pub fn redo(&mut self) {
        if !self.options.read_only
            && let Some(v) = self.redo.pop()
        {
            self.undo.push(std::mem::replace(&mut self.current, v));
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
    fn go_hit(&mut self, hit: TextHit, extend: bool) {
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
                    if !s.is_empty() && !self.replace_range(None, &s, None) {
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
                if clicks == 1
                    && !modifiers.shift
                    && self
                        .marked_range()
                        .is_some_and(|r| (r.start..=r.end).contains(&hit.offset))
                {
                    return self.apply(&TextEdit::Select(TextSelection::caret(hit.offset)));
                }
                if !self.apply(&TextEdit::Unmark) {
                    self.cancel_mark();
                }
                if clicks >= 3 {
                    self.apply(&TextEdit::SelectLine(hit.offset));
                } else if clicks == 2 {
                    self.apply(&TextEdit::SelectWord(hit.offset));
                } else {
                    self.go_hit(hit, modifiers.shift);
                }
                self.drag = Some((clicks, self.selection()));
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
                        self.word(hit.offset)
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
