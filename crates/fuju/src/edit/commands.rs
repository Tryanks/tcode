use super::*;

/// The window's text editing conventions. A custom host can translate
/// platform selectors directly to TextCommand instead of consulting this table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EditingConvention {
    #[default]
    Standard,
    Apple,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Movement {
    Left,
    Right,
    Backward,
    Forward,
    WordStart,
    NextWord,
    WordEnd,
    Up,
    Down,
    LineStart,
    LineEnd,
    ParagraphStart,
    ParagraphEnd,
    PageUp,
    PageDown,
    DocumentStart,
    DocumentEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCommand {
    Move { by: Movement, extend: bool },
    Delete(Movement),
    SelectAll,
    SelectWord,
    SelectParagraph,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    InsertLineBreak,
    Transpose,
}

impl EditingConvention {
    /// Translate a press. A combination left free by the editor is available
    /// for an application shortcut. Printable input arrives as text.
    pub fn command(self, key: &str, m: Modifiers) -> Option<TextCommand> {
        use Movement::*;
        use TextCommand::*;
        let apple = self == Self::Apple;
        let key = match key {
            "A" => "a",
            "B" => "b",
            "C" => "c",
            "D" => "d",
            "E" => "e",
            "F" => "f",
            "H" => "h",
            "K" => "k",
            "N" => "n",
            "P" => "p",
            "T" => "t",
            "V" => "v",
            "X" => "x",
            "Y" => "y",
            "Z" => "z",
            other => other,
        };
        let primary = if apple {
            m.meta && !m.ctrl && !m.alt
        } else {
            m.ctrl && !m.alt && !m.meta
        };
        let word = if apple {
            m.alt && !m.ctrl && !m.meta
        } else {
            primary
        };
        let plain = !m.meta && !m.ctrl && !m.alt;
        let control = m.ctrl && !m.meta && !m.alt;
        let movement = |by| Move {
            by,
            extend: m.shift,
        };
        Some(match key {
            "a" if primary && !m.shift => SelectAll,
            "x" if primary && !m.shift => Cut,
            "c" if primary && !m.shift => Copy,
            "v" if primary && !m.shift => Paste,
            "z" if primary && m.shift => Redo,
            "z" if primary => Undo,
            "y" if !apple && primary && !m.shift => Redo,
            "Insert" if !apple && control && !m.shift => Copy,
            "Insert" if !apple && plain && m.shift => Paste,
            "Delete" if !apple && plain && m.shift => Cut,
            "Backspace" if !apple && m.alt && !m.ctrl && !m.meta && !m.shift => Undo,
            "Enter" if plain || (apple && word && !m.shift) => InsertLineBreak,
            "Backspace" if plain => Delete(Backward),
            "Delete" if plain && !m.shift => Delete(Forward),
            "Backspace" if word && !m.shift => Delete(WordStart),
            "Delete" if word && !m.shift => Delete(if apple { WordEnd } else { NextWord }),
            "Backspace" if apple && primary && !m.shift => Delete(LineStart),
            "ArrowLeft" if plain => movement(Left),
            "ArrowRight" if plain => movement(Right),
            "ArrowUp" if plain => movement(Up),
            "ArrowDown" if plain => movement(Down),
            "ArrowLeft" if word => movement(WordStart),
            "ArrowRight" if word => movement(if apple { WordEnd } else { NextWord }),
            "ArrowUp" if word => movement(ParagraphStart),
            "ArrowDown" if word => movement(ParagraphEnd),
            "ArrowLeft" if apple && primary => movement(LineStart),
            "ArrowRight" if apple && primary => movement(LineEnd),
            "ArrowUp" if apple && primary => movement(DocumentStart),
            "ArrowDown" if apple && primary => movement(DocumentEnd),
            "Home" if plain || (!apple && primary) => movement(if apple || primary {
                DocumentStart
            } else {
                LineStart
            }),
            "End" if plain || (!apple && primary) => movement(if apple || primary {
                DocumentEnd
            } else {
                LineEnd
            }),
            "PageUp" if plain => movement(PageUp),
            "PageDown" if plain => movement(PageDown),
            "a" if apple && control => movement(ParagraphStart),
            "e" if apple && control => movement(ParagraphEnd),
            "b" if apple && control => movement(Left),
            "f" if apple && control => movement(Right),
            "p" if apple && control => movement(Up),
            "n" if apple && control => movement(Down),
            "h" if apple && control && !m.shift => Delete(Backward),
            "d" if apple && control && !m.shift => Delete(Forward),
            "k" if apple && control && !m.shift => Delete(ParagraphEnd),
            "t" if apple && control && !m.shift => Transpose,
            _ => return None,
        })
    }
}

/// Common word and grapheme boundaries for editing and selectable elements.
pub struct TextBoundaries<'a>(pub &'a str);
impl TextBoundaries<'_> {
    pub fn word(&self, at: usize) -> Range<usize> {
        let at = at.min(self.0.len());
        self.0
            .split_word_bound_indices()
            .find(|(i, s)| *i + s.len() > at || *i + s.len() == self.0.len())
            .map_or(0..0, |(i, s)| i..i + s.len())
    }
    pub fn paragraph(&self, at: usize) -> Range<usize> {
        let text = self.0;
        let at = floor(text, at);
        let separator = ['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'];
        let a = text[..at]
            .rmatch_indices(separator)
            .next()
            .map_or(0, |(i, s)| i + s.len());
        let b = text[at..].find(separator).map_or(text.len(), |i| at + i);
        a..b
    }
    pub fn previous(&self, at: usize) -> usize {
        self.0[..floor(self.0, at)]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }
    pub fn next(&self, at: usize) -> usize {
        let at = floor(self.0, at);
        self.0[at..]
            .graphemes(true)
            .next()
            .map_or(at, |s| at + s.len())
    }
    // The editor may already contain a newer value than the laid-out text.
    pub(super) fn object(&self, layout: &TextLayout, byte: usize) -> Option<Range<usize>> {
        let run = layout
            .line_at(byte)?
            .runs
            .iter()
            .find(|run| run.style.object.is_some() && run.range.contains(&byte))?;
        (self.0.get(run.range.clone()) == Some(&*run.text)).then(|| run.range.clone())
    }
    // An object is an independent editing unit, even when followed by a
    // combining mark or spelled as several words in the source.
    fn step(&self, layout: &TextLayout, at: usize, backward: bool) -> usize {
        let other = if backward {
            self.previous(at)
        } else {
            self.next(at)
        };
        self.adjust(layout, at, other)
    }
    fn adjust(&self, layout: &TextLayout, at: usize, to: usize) -> usize {
        if to < at {
            if let Some(span) = self.object(layout, at - 1) {
                return span.start;
            }
            if let Some(span) = self.object(layout, to) {
                return span.end;
            }
        } else if to > at {
            if let Some(span) = self.object(layout, at) {
                return span.end;
            }
            if let Some(span) = self.object(layout, to - 1) {
                return span.start;
            }
        }
        to
    }
    pub fn previous_word(&self, at: usize) -> usize {
        self.0[..floor(self.0, at)]
            .split_word_bound_indices()
            .rev()
            .find(|(_, s)| s.contains(['\r', '\n']) || !s.trim().is_empty())
            .map_or(0, |(i, _)| i)
    }
    pub fn next_word(&self, at: usize) -> usize {
        let at = floor(self.0, at);
        self.0[at..]
            .split_word_bound_indices()
            .skip(1)
            .find(|(_, s)| s.contains(['\r', '\n']) || !s.trim().is_empty())
            .map_or(self.0.len(), |(i, _)| at + i)
    }
    pub fn word_end(&self, at: usize) -> usize {
        let at = floor(self.0, at);
        self.0[at..]
            .split_word_bound_indices()
            .find(|(_, s)| s.contains(['\r', '\n']) || !s.trim().is_empty())
            .map_or(self.0.len(), |(i, s)| at + i + s.len())
    }
}

impl TextLayout {
    /// Nearest legal caret on the requested visual side, across runs
    /// or across a soft line boundary.
    pub fn move_visually(&self, hit: TextHit, left: bool) -> TextHit {
        let Some(line) = self.line_at_caret(hit) else {
            return hit;
        };
        let x = line.x_with_affinity(hit.offset, hit.affinity);
        let mut best = None;
        let mut distance = f32::INFINITY;
        for r in &line.runs {
            for &(offset, at) in &r.metrics.carets {
                let d = (r.left + at - x) * if left { -1. } else { 1. };
                if d > 0.0001 && d < distance {
                    distance = d;
                    let i = r.range.start + offset.min(r.range.len());
                    best = Some(TextHit {
                        offset: i,
                        affinity: if i == r.range.end {
                            Affinity::Upstream
                        } else {
                            Affinity::Downstream
                        },
                    });
                }
            }
        }
        if let Some(target) = best {
            return target;
        }
        let previous = left != line.rtl;
        let index = self
            .lines
            .partition_point(|l| l.range.start < line.range.start);
        let Some(next) = index
            .checked_add_signed(if previous { -1 } else { 1 })
            .and_then(|i| self.lines.get(i))
        else {
            return hit;
        };
        if previous {
            TextHit {
                offset: next.range.end,
                affinity: Affinity::Upstream,
            }
        } else {
            TextHit {
                offset: next.range.start,
                affinity: Affinity::Downstream,
            }
        }
    }
}

impl Editor {
    fn destination(&self, layout: &TextLayout, by: Movement) -> TextHit {
        use Movement::*;
        let hit = self.caret_hit();
        let p = hit.offset;
        let line = layout.line_at_caret(hit);
        let boundaries = TextBoundaries(self.text());
        let mut affinity = Affinity::Downstream;
        let offset = match by {
            Left | Right => return layout.move_visually(hit, by == Left),
            Backward | Forward => boundaries.step(layout, p, by == Backward),
            WordStart => boundaries.adjust(layout, p, boundaries.previous_word(p)),
            WordEnd => boundaries.adjust(layout, p, boundaries.word_end(p)),
            NextWord => boundaries.adjust(layout, p, boundaries.next_word(p)),
            DocumentStart => 0,
            DocumentEnd => self.text().len(),
            LineStart => line.map_or(0, |l| l.range.start),
            LineEnd => {
                affinity = Affinity::Upstream;
                line.map_or(self.text().len(), |l| l.range.end)
            }
            ParagraphStart => {
                let start = boundaries.paragraph(p).start;
                if p == start {
                    boundaries.paragraph(boundaries.previous(start)).start
                } else {
                    start
                }
            }
            ParagraphEnd => {
                let end = boundaries.paragraph(p).end;
                if p == end { boundaries.next(p) } else { end }
            }
            Up | Down | PageUp | PageDown => {
                let up = matches!(by, Up | PageUp);
                let page = matches!(by, PageUp | PageDown);
                let c = layout.caret_rect(hit);
                let x = self.goal.unwrap_or(c.x);
                let y = match by {
                    PageUp => c.y - self.viewport.height.max(c.height),
                    PageDown => c.y + self.viewport.height.max(c.height),
                    Up => c.y - 0.01,
                    _ => c.bottom() + 0.01,
                };
                if y < 0. || y >= layout.size.height {
                    if page || self.convention == EditingConvention::Apple {
                        if up { 0 } else { self.text().len() }
                    } else {
                        return hit;
                    }
                } else {
                    return layout.hit_caret(Point::new(x, y));
                }
            }
        };
        TextHit { offset, affinity }
    }
    pub(super) fn execute(
        &mut self,
        cmd: TextCommand,
        layout: &TextLayout,
        transfer: &mut Option<Transfer>,
    ) -> bool {
        use Movement::*;
        use TextCommand::*;
        if self.is_composing() {
            return true;
        }
        match cmd {
            Move { by, extend } => {
                let vertical = matches!(by, Up | Down | PageUp | PageDown);
                if vertical && !self.multiline {
                    return false;
                }
                let selection = self.selection();
                if !extend
                    && !selection.is_empty()
                    && matches!(by, Left | Right | Backward | Forward)
                {
                    let start = matches!(by, Left | Backward);
                    let rtl = layout.line_at(self.cursor()).is_some_and(|l| l.rtl);
                    let start = start ^ (rtl && matches!(by, Left | Right));
                    self.go(
                        if start {
                            selection.start
                        } else {
                            selection.end
                        },
                        false,
                    );
                } else {
                    let x = vertical.then(|| {
                        self.goal
                            .unwrap_or_else(|| layout.caret_rect(self.caret_hit()).x)
                    });
                    let dest = self.destination(layout, by);
                    self.go_hit(dest, extend);
                    self.goal = x;
                }
            }
            Delete(by) => {
                if self.options.read_only {
                    return true;
                }
                let mut range = self.selection();
                if range.is_empty() {
                    let p = self.destination(layout, by).offset;
                    range = p.min(self.cursor())..p.max(self.cursor());
                }
                if !range.is_empty() {
                    let kind = match by {
                        Backward => Kind::Backspace,
                        Forward => Kind::Delete,
                        _ => Kind::Single,
                    };
                    self.splice(Some(range), "", None, kind);
                }
            }
            SelectAll => {
                self.apply(&TextEdit::SelectAll);
            }
            SelectWord => {
                let word = self.displayed_word(layout, self.cursor(), None);
                self.select(word.start, word.end);
            }
            SelectParagraph => {
                self.apply(&TextEdit::SelectLine(self.cursor()));
            }
            Copy | Cut => {
                return self.handle_deferred(
                    if cmd == Cut {
                        &Event::Cut
                    } else {
                        &Event::Copy
                    },
                    layout,
                    transfer,
                    1,
                );
            }
            Paste => return false,
            Undo => self.undo(),
            Redo => self.redo(),
            InsertLineBreak if self.multiline => self.replace("\n"),
            InsertLineBreak => return false,
            Transpose => {
                if self.options.read_only || !self.selection().is_empty() {
                    return false;
                }
                let b = TextBoundaries(self.text());
                let end = if self.cursor() < self.text().len() {
                    b.step(layout, self.cursor(), false)
                } else {
                    self.cursor()
                };
                let middle = b.step(layout, end, true);
                let start = b.step(layout, middle, true);
                if start == middle || self.text()[start..end].contains(['\n', '\r']) {
                    return false;
                }
                let text = format!(
                    "{}{}",
                    &self.text()[middle..end],
                    &self.text()[start..middle]
                );
                self.replace_range(Some(start..end), &text, None);
            }
        }
        true
    }
}
