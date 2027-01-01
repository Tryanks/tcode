use super::*;
use std::collections::BTreeSet;

/// A partial style applied to UTF-8 byte offsets. Later spans override
/// individual attributes, leaving other attributes in place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextSpan {
    pub range: Range<usize>,
    pub style: TextStyle,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextStyle {
    pub font: Option<Font>,
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    /// Positive values move the baseline up.
    pub rise: Option<f32>,
    /// Replace this nonempty, single-paragraph range with one measured
    /// object. Keep ranges disjoint. See [TextSpan::replacement].
    pub object: Option<InlineObject>,
}

impl TextStyle {
    fn apply(&mut self, next: &Self) {
        if let Some(font) = &next.font {
            self.font = Some(font.clone());
        }
        self.color = next.color.or(self.color);
        self.background = next.background.or(self.background);
        self.underline = next.underline.or(self.underline);
        self.strikethrough = next.strikethrough.or(self.strikethrough);
        self.rise = next.rise.or(self.rise);
    }
}

/// Visit the document's span boundaries once, in byte order. Keep the
/// indices in declaration order so a later span wins only the attributes
/// it sets, including when two spans start on different lines.
pub(super) struct SpanSweep<'a> {
    spans: &'a [TextSpan],
    text: &'a str,
    edges: Vec<(usize, usize, bool)>,
    active: BTreeSet<usize>,
    object_edges: Vec<usize>,
    next: usize,
    style: TextStyle,
}

impl<'a> SpanSweep<'a> {
    pub(super) fn new(spans: &'a [TextSpan], text: &'a str, range: Range<usize>) -> Self {
        let mut edges = Vec::new();
        let mut object_edges = Vec::new();
        for (index, span) in spans.iter().enumerate() {
            if !span.range.is_empty()
                && span.range.start < range.end
                && span.range.end > range.start
            {
                edges.push((span.range.start, index, true));
                edges.push((span.range.end, index, false));
                if span.style.object.is_some() && text.get(span.range.clone()) == Some("\u{fffc}") {
                    object_edges.extend([span.range.start, span.range.end]);
                }
            }
        }
        edges.sort_unstable();
        object_edges.sort_unstable_by(|a, b| b.cmp(a));
        Self {
            spans,
            text,
            edges,
            active: BTreeSet::new(),
            object_edges,
            next: 0,
            style: TextStyle::default(),
        }
    }

    // Run Unicode segmentation independently on either side of an object.
    // A prepended character before it and combining marks after it must not
    // become part of the object. Unstyled U+FFFC keeps its usual behavior.
    pub(super) fn segment_end(&mut self, start: usize, end: usize) -> usize {
        while let Some(&at) = self.object_edges.last() {
            if at > start {
                return at.min(end);
            }
            self.object_edges.pop();
        }
        end
    }

    pub(super) fn overlaps(&mut self, range: Range<usize>) -> bool {
        self.at(range.start);
        !self.active.is_empty() || self.edges.get(self.next).is_some_and(|e| e.0 < range.end)
    }

    /// Only query at grapheme boundaries, in nondecreasing order. Edges
    /// inside a grapheme take effect at the next stop.
    pub(super) fn at(&mut self, pos: usize) -> &TextStyle {
        let before = self.next;
        while let Some(&(at, index, add)) = self.edges.get(self.next) {
            if at > pos {
                break;
            }
            if add {
                self.active.insert(index);
            } else {
                self.active.remove(&index);
            }
            self.next += 1;
        }
        if self.next != before {
            self.style = TextStyle::default();
            for &index in &self.active {
                let span = &self.spans[index];
                self.style.apply(&span.style);
                if span.style.object.is_some()
                    && self.text.get(span.range.clone()) == Some("\u{fffc}")
                {
                    self.style.object = span.style.object;
                }
            }
        }
        &self.style
    }
}
