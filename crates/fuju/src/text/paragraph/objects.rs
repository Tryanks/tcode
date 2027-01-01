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
        Self {
            range: offset..offset.saturating_add(OBJECT_REPLACEMENT.len_utf8()),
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
