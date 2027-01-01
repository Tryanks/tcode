//! Journal committed UTF-8 replacements. The cursor divides the applied
//! prefix from the redo tail. Preedit never enters the journal.
use super::{Snapshot, TextSelection};
use std::{collections::VecDeque, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

const MAX_STEPS: usize = 500;
const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Kind {
    Type,
    Backspace,
    Delete,
    #[default]
    Single,
}

#[derive(Default)]
pub(super) struct History {
    steps: VecDeque<Step>,
    cursor: usize,
    bytes: usize,
    group: Kind,
}

struct Step {
    start: usize,
    removed: String,
    inserted: String,
    before: TextSelection,
    after: TextSelection,
}

impl Step {
    fn bytes(&self) -> usize {
        self.removed.capacity() + self.inserted.capacity()
    }

    fn extend(&mut self, kind: Kind, at: usize, removed: &str, inserted: &str) -> bool {
        match kind {
            Kind::Type if at == self.start + self.inserted.len() && removed.is_empty() => {
                // Keep a space with the word before it, so undoing the next
                // word leaves the caret ready to type its replacement.
                if self.inserted.ends_with(char::is_whitespace)
                    && !inserted.starts_with(char::is_whitespace)
                {
                    return false;
                }
                self.inserted.push_str(inserted);
            }
            Kind::Backspace if at + removed.len() == self.start && inserted.is_empty() => {
                self.removed.insert_str(0, removed);
                self.start = at;
            }
            Kind::Delete if at == self.start && inserted.is_empty() => {
                self.removed.push_str(removed);
            }
            _ => return false,
        }
        true
    }
}

impl History {
    pub fn end_group(&mut self) {
        self.group = Kind::Single;
    }

    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_redo(&self) -> bool {
        self.cursor < self.steps.len()
    }

    pub fn undo(&mut self, doc: &mut Snapshot) -> bool {
        self.end_group();
        if !self.can_undo() {
            return false;
        }
        self.cursor -= 1;
        let step = &self.steps[self.cursor];
        doc.text
            .replace_range(step.start..step.start + step.inserted.len(), &step.removed);
        doc.anchor = step.before.anchor;
        doc.cursor = step.before.cursor;
        true
    }

    pub fn redo(&mut self, doc: &mut Snapshot) -> bool {
        self.end_group();
        if !self.can_redo() {
            return false;
        }
        let step = &self.steps[self.cursor];
        doc.text
            .replace_range(step.start..step.start + step.removed.len(), &step.inserted);
        doc.anchor = step.after.anchor;
        doc.cursor = step.after.cursor;
        self.cursor += 1;
        true
    }

    pub fn record(
        &mut self,
        old: &Snapshot,
        range: Range<usize>,
        inserted: &str,
        after: TextSelection,
        mut kind: Kind,
    ) {
        let removed = &old.text[range.clone()];
        if removed.len() + inserted.len() > MAX_BYTES {
            // Discard the chain too: its byte offsets predate this edit.
            *self = Self::default();
            return;
        }
        while self.can_redo() {
            self.bytes -= self.steps.pop_back().unwrap().bytes();
        }
        let before = TextSelection::new(old.anchor, old.cursor);
        if old.anchor != old.cursor
            || inserted.contains(['\n', '\r', '\u{2028}', '\u{2029}', '\u{fffc}'])
            || removed.contains('\u{fffc}')
        {
            kind = Kind::Single;
        }
        let at = range.start;
        let merged = kind != Kind::Single
            && self.group == kind
            && self.steps.back_mut().is_some_and(|last| {
                let bytes = last.bytes();
                if last.after != before || !last.extend(kind, at, removed, inserted) {
                    return false;
                }
                self.bytes += last.bytes() - bytes;
                last.after = after;
                true
            });
        if !merged {
            let step = Step {
                start: at,
                removed: removed.into(),
                inserted: inserted.into(),
                before,
                after,
            };
            self.bytes += step.bytes();
            self.steps.push_back(step);
        }
        self.group = kind;
        while self.steps.len() > MAX_STEPS || self.bytes > MAX_BYTES {
            self.bytes -= self.steps.pop_front().unwrap().bytes();
        }
        self.cursor = self.steps.len();
    }

    /// Whole-buffer hosts send caret coordinates too. Try that location first:
    /// the longest common prefix alone puts an insertion into "aaa" at the end.
    pub fn buffer(&mut self, old: &Snapshot, new: &str, after: TextSelection, composing: bool) {
        let text = &old.text;
        if !composing && old.anchor == old.cursor && after.anchor == after.cursor {
            let start = old.cursor.min(after.cursor);
            let end = start + text.len().saturating_sub(new.len());
            let next = start + new.len().saturating_sub(text.len());
            if after.cursor == next
                && (old.cursor == end || old.cursor == start)
                && text.get(..start) == new.get(..start)
                && text.get(end..) == new.get(next..)
            {
                let kind = if next > start {
                    Kind::Type
                } else if end == old.cursor {
                    Kind::Backspace
                } else {
                    Kind::Delete
                };
                let changed = if next > start {
                    &new[start..next]
                } else {
                    &text[start..end]
                };
                if changed.graphemes(true).nth(1).is_none() {
                    self.record(old, start..end, &new[start..next], after, kind);
                    return;
                }
            }
        }
        // A selection replacement, reconversion or arbitrary host rewrite.
        let same = |(a, b): &(u8, u8)| a == b;
        let prefix = text.bytes().zip(new.bytes()).take_while(same).count();
        let start = text.floor_char_boundary(prefix);
        let suffix = text[start..]
            .bytes()
            .rev()
            .zip(new[start..].bytes().rev())
            .take_while(same)
            .count();
        let end = text.ceil_char_boundary(text.len() - suffix);
        let next = new.len() - (text.len() - end);
        self.record(old, start..end, &new[start..next], after, Kind::Single);
    }
}
