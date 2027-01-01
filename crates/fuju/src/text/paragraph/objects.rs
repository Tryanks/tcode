use super::*;

/// U+FFFC represents an embedded item only when a matching span supplies
/// its geometry. An unstyled occurrence is ordinary text.
pub const OBJECT_REPLACEMENT: char = '\u{fffc}';

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineAlign {
    /// Match the object's first baseline to the surrounding text.
    #[default]
    Baseline,
    /// Center on the letters of the surrounding font.
    Center,
    Top,
    Bottom,
}

/// A measured object inside the text. Its width replaces the glyph
/// advance. Its height can enlarge a line even with a fixed line height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlineObject {
    pub size: Size,
    pub align: InlineAlign,
    /// Distance from the top of the box. Defaults to its bottom edge.
    pub baseline: Option<f32>,
}

impl InlineObject {
    pub const fn new(size: Size) -> Self {
        Self {
            size,
            align: InlineAlign::Baseline,
            baseline: None,
        }
    }

    fn top(self, line: &TextLine, run: &TextRun) -> f32 {
        if self.size.height == line.height {
            return line.top;
        }
        match self.align {
            InlineAlign::Top => line.top,
            InlineAlign::Bottom => line.top + line.height - self.size.height,
            InlineAlign::Baseline | InlineAlign::Center => {
                line.baseline - run.metrics.ascent - run.style.rise.unwrap_or_default()
            }
        }
    }

    pub(super) fn metrics(self, font: &Font, bytes: usize) -> TextMetrics {
        let width = self.size.width.max(0.);
        let height = self.size.height.max(0.);
        let (ascent, descent) = match self.align {
            InlineAlign::Top | InlineAlign::Bottom => (0., 0.),
            align => {
                let baseline = if align == InlineAlign::Center {
                    height / 2. + font.size * 0.3
                } else {
                    self.baseline.unwrap_or(height)
                };
                let ascent = baseline.clamp(0., height);
                (ascent, height - ascent)
            }
        };
        TextMetrics {
            width,
            ascent,
            descent,
            carets: vec![(0, 0.), (bytes, width)],
        }
    }
}

impl TextSpan {
    /// Reserve a box at a UTF-8 offset containing [OBJECT_REPLACEMENT].
    /// Retrieve its position with [TextLayout::object_rect].
    pub fn object(offset: usize, object: InlineObject) -> Self {
        Self::replacement(
            offset..offset.saturating_add(OBJECT_REPLACEMENT.len_utf8()),
            object,
        )
    }

    /// Show one object in place of a range of source text, such as a
    /// mention or attachment. Use UTF-8 boundaries within one paragraph.
    /// The object has two caret stops, one at either end of the range.
    pub fn replacement(range: Range<usize>, object: InlineObject) -> Self {
        Self {
            range,
            style: TextStyle {
                object: Some(object),
                ..Default::default()
            },
        }
    }
}

impl TextLayout {
    /// A box in paragraph coordinates. Missing, unmarked and elided items
    /// have no box. The same range participates in caret and selection geometry.
    pub fn object_rect(&self, offset: usize) -> Option<Rect> {
        let line = self.line_at(offset)?;
        let run = line
            .runs
            .iter()
            .find(|r| r.range.start == offset && r.style.object.is_some())?;
        let object = run.style.object?;
        Some(Rect::new(
            run.left,
            object.top(line, run),
            run.metrics.width,
            object.size.height.max(0.),
        ))
    }
}

// Present each replacement to bidi, line breaking and shaping as U+FFFC.
// All public offsets (including run-local caret offsets) refer to the
// source, so copying and undo keep the exact spelling of a token.
struct Replacement {
    source: Range<usize>,
    displayed: usize,
}

pub(super) struct Replacements {
    map: Vec<Replacement>,
    pub text: String,
    pub spans: Vec<TextSpan>,
}

impl Replacements {
    pub fn needed(text: &str, spans: &[TextSpan]) -> bool {
        spans
            .iter()
            .any(|s| s.style.object.is_some() && text.get(s.range.clone()) != Some("\u{fffc}"))
    }

    pub fn new(source: &str, spans: &[TextSpan]) -> Self {
        let mut objects: Vec<_> = spans
            .iter()
            .rev()
            .filter(|s| {
                s.style.object.is_some()
                    && !s.range.is_empty()
                    && source
                        .get(s.range.clone())
                        .is_some_and(|s| paragraph_breaks(s).next().is_none())
            })
            .collect();
        objects.sort_by_key(|s| s.range.start);
        let mut text = String::with_capacity(source.len());
        let mut map = Vec::with_capacity(objects.len());
        let mut from = 0;
        for span in objects {
            if span.range.start < from {
                continue;
            }
            text.push_str(&source[from..span.range.start]);
            map.push(Replacement {
                source: span.range.clone(),
                displayed: text.len(),
            });
            text.push(OBJECT_REPLACEMENT);
            from = span.range.end;
        }
        text.push_str(&source[from..]);

        // A style starting within an indivisible range takes effect after it.
        let project = |at| {
            let n = map.partition_point(|item| item.source.start < at);
            if n == 0 {
                return at;
            }
            let item = &map[n - 1];
            (item.displayed + OBJECT_REPLACEMENT.len_utf8())
                .saturating_add(at.saturating_sub(item.source.end))
        };
        let mut spans = spans.to_vec();
        for span in &mut spans {
            if span.style.object.is_some()
                && !map
                    .binary_search_by_key(&span.range.start, |m| m.source.start)
                    .ok()
                    .is_some_and(|i| map[i].source == span.range)
            {
                span.style.object = None;
            }
            span.range = project(span.range.start)..project(span.range.end);
        }
        Self { map, text, spans }
    }

    fn original(&self, at: usize) -> usize {
        let n = self.map.partition_point(|item| item.displayed < at);
        if n == 0 {
            return at;
        }
        let item = &self.map[n - 1];
        item.source.end + at.saturating_sub(item.displayed + OBJECT_REPLACEMENT.len_utf8())
    }

    pub fn restore(&self, layout: &mut TextLayout, source: &str) {
        for line in &mut layout.lines {
            let start = line.range.start;
            line.range = self.original(start)..self.original(line.range.end);
            let i = self.map.partition_point(|item| item.displayed < start);
            if self
                .map
                .get(i)
                .is_some_and(|m| m.source.start < line.range.end)
            {
                line.text = source[line.range.clone()].into();
                for (byte, _) in &mut line.metrics.carets {
                    *byte = self.original(start + *byte) - line.range.start;
                }
            }
            for run in &mut line.runs {
                run.range = self.original(run.range.start)..self.original(run.range.end);
                if run.style.object.is_some() {
                    run.text = source[run.range.clone()].into();
                    if let Some(last) = run.metrics.carets.last_mut() {
                        last.0 = run.range.len();
                    }
                }
            }
        }
    }
}
