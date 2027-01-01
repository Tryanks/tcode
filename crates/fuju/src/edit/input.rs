//! Positions in Rust use UTF-8. A host which counts UTF-16 code units can
//! use these adapters without splitting a surrogate pair.
use super::*;
use std::sync::Arc;

pub fn utf16_to_byte(text: &str, mut unit: usize) -> Option<usize> {
    for (i, c) in text.char_indices() {
        if unit == 0 {
            return Some(i);
        }
        unit = unit.checked_sub(c.len_utf16())?;
    }
    (unit == 0).then_some(text.len())
}

pub fn byte_to_utf16(text: &str, offset: usize) -> Option<usize> {
    Some(text.get(..offset)?.encode_utf16().count())
}

/// Retains which end of the selection moves when extending it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextSelection {
    pub anchor: usize,
    pub cursor: usize,
}
impl TextSelection {
    pub const fn new(anchor: usize, cursor: usize) -> Self {
        Self { anchor, cursor }
    }
    pub const fn caret(at: usize) -> Self {
        Self::new(at, at)
    }
    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    pub fn from_utf16(text: &str, anchor: usize, cursor: usize) -> Option<Self> {
        Some(Self::new(
            utf16_to_byte(text, anchor)?,
            utf16_to_byte(text, cursor)?,
        ))
    }
    pub fn to_utf16(self, text: &str) -> Option<(usize, usize)> {
        Some((
            byte_to_utf16(text, self.anchor)?,
            byte_to_utf16(text, self.cursor)?,
        ))
    }
    pub(crate) fn valid(self, text: &str) -> bool {
        text.is_char_boundary(self.anchor) && text.is_char_boundary(self.cursor)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InputPurpose {
    #[default]
    Text,
    Terminal,
    Password,
    Decimal,
    Telephone,
    Email,
    Url,
    Search,
}

/// The action offered on the software keyboard. A hardware Return key
/// keeps its regular shortcut and editing behavior.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ReturnKey {
    /// Newline for multiline fields, Search for a single-line search
    /// field, Done for other single-line fields.
    #[default]
    Automatic = 0,
    // Values shared with Android EditorInfo, UIKit's adapter and the browser.
    Newline = 1,
    Go = 2,
    Search = 3,
    Send = 4,
    Next = 5,
    Done = 6,
    Previous = 7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldOptions {
    pub purpose: InputPurpose,
    pub return_key: ReturnKey,
    /// Request spelling suggestions. Ignored for passwords and terminals.
    pub autocorrect: bool,
    pub read_only: bool,
    /// Maximum number of UTF-16 units accepted from the user.
    /// Zero means unlimited. Programmatic model updates remain authoritative.
    pub max_length: u32,
    pub selection_color: Color,
    pub caret_color: Option<Color>,
}
impl Default for FieldOptions {
    fn default() -> Self {
        Self {
            purpose: InputPurpose::Text,
            return_key: ReturnKey::Automatic,
            autocorrect: false,
            read_only: false,
            max_length: 0,
            selection_color: Color::rgba(56, 132, 245, 95),
            caret_color: None,
        }
    }
}

impl FieldOptions {
    /// A single-line editor cannot accept an explicit Newline.
    pub fn effective_return_key(self, multiline: bool) -> ReturnKey {
        match self.return_key {
            ReturnKey::Automatic | ReturnKey::Newline => {
                if multiline {
                    ReturnKey::Newline
                } else if self.purpose == InputPurpose::Search {
                    ReturnKey::Search
                } else {
                    ReturnKey::Done
                }
            }
            key => key,
        }
    }

    pub fn allows_autocorrect(self) -> bool {
        self.autocorrect
            && !matches!(
                self.purpose,
                InputPurpose::Password | InputPurpose::Terminal
            )
    }
}

/// A snapshot of the displayed buffer for an input method. All offsets
/// refer to this text, including the temporary marked range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextInputState {
    pub text: Arc<str>,
    pub selection: TextSelection,
    pub marked: Option<Range<usize>>,
    pub multiline: bool,
    pub options: FieldOptions,
}
impl TextInputState {
    pub fn text_in(&self, range: Range<usize>) -> Option<&str> {
        self.text.get(range)
    }
    pub fn utf16_range(&self, range: Range<usize>) -> Option<Range<usize>> {
        self.text.get(range.clone())?;
        Some(byte_to_utf16(&self.text, range.start)?..byte_to_utf16(&self.text, range.end)?)
    }
    pub fn byte_range(&self, units: Range<usize>) -> Option<Range<usize>> {
        if units.start > units.end {
            return None;
        }
        Some(utf16_to_byte(&self.text, units.start)?..utf16_to_byte(&self.text, units.end)?)
    }
}

/// A precise edit from a platform input method or application command.
/// Explicit ranges refer to the displayed buffer, including preedit.
/// An omitted replacement range means the marked range or the selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextEdit {
    /// One completed native editing batch. All offsets refer to `text`,
    /// including a selection that extends outside the marked range.
    Buffer {
        text: String,
        selection: TextSelection,
        marked: Option<Range<usize>>,
    },
    Select(TextSelection),
    SelectAll,
    SelectWord(usize),
    SelectLine(usize),
    Replace {
        range: Option<Range<usize>>,
        text: String,
    },
    /// The selection is relative to the newly inserted text.
    Mark {
        range: Option<Range<usize>>,
        text: String,
        selection: Option<TextSelection>,
    },
    /// Accept the marked text and its selection.
    Unmark,
    /// Restore the committed buffer and the selection from before marking.
    Cancel,
    Undo,
    Redo,
}

impl TextEdit {
    /// Convert native offsets atomically. Reject an edit that splits a
    /// surrogate pair, leaves the text or supplies a reversed marked range.
    pub fn buffer_from_utf16(
        text: String,
        anchor: usize,
        cursor: usize,
        marked: Option<Range<usize>>,
    ) -> Option<Self> {
        let selection = TextSelection::from_utf16(&text, anchor, cursor)?;
        let marked = match marked {
            Some(r) if r.start <= r.end => {
                let from = utf16_to_byte(&text, r.start)?;
                let to = utf16_to_byte(&text, r.end)?;
                (from != to).then_some(from..to)
            }
            Some(_) => return None,
            None => None,
        };
        Some(Self::Buffer {
            text,
            selection,
            marked,
        })
    }
}

pub(super) struct Composition {
    pub text: String,
    pub selection: TextSelection,
    pub range: Range<usize>,
}

impl Editor {
    pub fn input_state(&self) -> TextInputState {
        TextInputState {
            text: self.presented().as_ref().into(),
            selection: self.presented_selection(),
            marked: self.marked_range(),
            multiline: self.multiline,
            options: self.options,
        }
    }
    pub fn presented_selection(&self) -> TextSelection {
        self.composition.as_ref().map_or_else(
            || TextSelection::new(self.current.anchor, self.current.cursor),
            |c| c.selection,
        )
    }
    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.composition.as_ref().map(|c| c.range.clone())
    }
    pub fn is_composing(&self) -> bool {
        self.composition.is_some()
    }
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn set_filter(&mut self, accept: impl Fn(&str) -> bool + 'static) {
        self.filter = Some(std::rc::Rc::new(accept));
    }
    fn allowed(&self, text: &str) -> bool {
        !self.options.read_only
            && (self.multiline || !text.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
            && (self.options.max_length == 0
                || text.encode_utf16().count() <= self.options.max_length as usize)
            && self.filter.as_ref().is_none_or(|f| f(text))
    }
    pub(crate) fn submit(&mut self, text: String, selection: TextSelection) -> bool {
        if !selection.valid(&text) || (text != self.current.text && !self.allowed(&text)) {
            return false;
        }
        if text != self.current.text {
            self.history
                .buffer(&self.current, &text, selection, self.is_composing());
            self.revision = self.revision.wrapping_add(1);
            self.composition = None;
            self.current.text = text;
            self.checked_single_line = !self.multiline;
        } else if selection != self.presented_selection() {
            self.history.end_group();
        }
        self.cancel_mark();
        self.set_selection(selection.anchor, selection.cursor);
        true
    }
    pub(super) fn cancel_mark(&mut self) {
        if self.composition.take().is_some() {
            self.revision = self.revision.wrapping_add(1);
            self.follow = true;
        }
    }
    fn unmark(&mut self) -> bool {
        let Some(c) = self.composition.as_ref() else {
            return true;
        };
        let text = c.text.clone();
        let selection = c.selection;
        self.submit(text, selection)
    }
    pub(super) fn replace_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        mark: Option<TextSelection>,
    ) -> bool {
        self.splice(range, text, mark, Kind::Single)
    }
    pub(super) fn splice(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        mark: Option<TextSelection>,
        kind: Kind,
    ) -> bool {
        if self.options.read_only {
            return false;
        }
        let range = range
            .or_else(|| self.marked_range())
            .unwrap_or_else(|| self.selection());
        let current = self.presented();
        if current.get(range.clone()).is_none() {
            return false;
        }
        let start = range.start;
        let end = start + text.len();
        if mark.is_none() && !self.is_composing() {
            return self.commit_range(range, text, kind);
        }
        let mut next = current.into_owned();
        next.replace_range(range, text);
        if let Some(selection) = mark {
            if !selection.valid(text) {
                return false;
            }
            self.mark(
                next,
                TextSelection::new(start + selection.anchor, start + selection.cursor),
                start..end,
            );
            return true;
        }
        self.submit(next, TextSelection::caret(end))
    }
    fn commit_range(&mut self, range: Range<usize>, text: &str, kind: Kind) -> bool {
        let end = range.start + text.len();
        if self.text()[range.clone()] == *text {
            self.select(end, end);
            return true;
        }
        // A filter or a length limit must see a valid candidate before
        // the document and journal change. Ordinary typing edits in place.
        let candidate = if self.filter.is_some() || self.options.max_length != 0 {
            let mut next = self.text().to_owned();
            next.replace_range(range.clone(), text);
            if !self.allowed(&next) {
                return false;
            }
            Some(next)
        } else {
            // Imported text and undo can bring in line breaks. Once checked,
            // only the inserted slice needs inspection on the next keystroke.
            let breaks = ['\n', '\r', '\u{2028}', '\u{2029}'];
            if !self.multiline
                && (text.contains(breaks)
                    || !self.checked_single_line
                        && (self.text()[..range.start].contains(breaks)
                            || self.text()[range.end..].contains(breaks)))
            {
                return false;
            }
            None
        };
        self.history.record(
            &self.current,
            range.clone(),
            text,
            TextSelection::caret(end),
            kind,
        );
        if let Some(next) = candidate {
            self.current.text = next;
        } else {
            self.current.text.replace_range(range, text);
        }
        self.checked_single_line = !self.multiline;
        self.revision = self.revision.wrapping_add(1);
        self.set_selection(end, end);
        true
    }
    fn mark(&mut self, text: String, selection: TextSelection, range: Range<usize>) {
        self.revision = self.revision.wrapping_add(1);
        self.follow = true;
        self.history.end_group();
        self.composition = Some(Composition {
            text,
            selection,
            range,
        });
    }
    pub fn apply(&mut self, edit: &TextEdit) -> bool {
        match edit {
            TextEdit::Buffer {
                text,
                selection,
                marked,
            } => {
                let Some(range) = marked else {
                    return self.submit(text.clone(), *selection);
                };
                if self.options.read_only
                    || !selection.valid(text)
                    || range.is_empty()
                    || text.get(range.clone()).is_none()
                {
                    return false;
                }
                self.mark(text.clone(), *selection, range.clone());
                true
            }
            TextEdit::Replace { range, text } => self.replace_range(range.clone(), text, None),
            TextEdit::Mark {
                range,
                text,
                selection,
            } => {
                if text.is_empty() {
                    self.cancel_mark();
                    return true;
                }
                self.replace_range(
                    range.clone(),
                    text,
                    Some(selection.unwrap_or(TextSelection::caret(text.len()))),
                )
            }
            TextEdit::Cancel => {
                self.cancel_mark();
                true
            }
            TextEdit::Unmark => self.unmark(),
            TextEdit::Select(selection) => {
                if !selection.valid(&self.presented()) {
                    return false;
                }
                if let Some(c) = self.composition.as_mut()
                    && selection.range().start >= c.range.start
                    && selection.range().end <= c.range.end
                {
                    self.follow = true;
                    c.selection = *selection;
                    return true;
                }
                if !self.unmark() {
                    return false;
                }
                self.select(selection.anchor, selection.cursor);
                true
            }
            TextEdit::SelectAll => {
                if !self.unmark() {
                    return false;
                }
                self.select(0, self.text().len());
                true
            }
            TextEdit::SelectWord(at) | TextEdit::SelectLine(at) => {
                if !self.presented().is_char_boundary(*at) || !self.unmark() {
                    return false;
                }
                let r = if matches!(edit, TextEdit::SelectLine(_)) {
                    self.line(*at)
                } else {
                    self.word(*at)
                };
                self.select(r.start, r.end);
                true
            }
            TextEdit::Undo if self.can_undo() && !self.options.read_only => {
                self.undo();
                true
            }
            TextEdit::Redo if self.can_redo() && !self.options.read_only => {
                self.redo();
                true
            }
            _ => false,
        }
    }
    pub(super) fn line(&self, at: usize) -> Range<usize> {
        let b = TextBoundaries(self.text());
        let r = b.paragraph(at);
        r.start..b.next(r.end)
    }
    pub(super) fn word(&self, at: usize) -> Range<usize> {
        TextBoundaries(self.text()).word(at)
    }
}
