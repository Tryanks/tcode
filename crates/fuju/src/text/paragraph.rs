//! Paragraph geometry belongs to the core. Each platform measures and draws
//! the same single-line runs, using its own shaping and fallback fonts.
use super::{TextMetrics, TextSystem};
use crate::{Canvas, Color, Font, Paint, Point, Rect, Size};
use std::{ops::Range, sync::Arc};
use unicode_bidi::{Level, ParagraphBidiInfo};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextDirection {
    #[default]
    Auto,
    LeftToRight,
    RightToLeft,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextOptions {
    pub direction: TextDirection,
    pub align: TextAlign,
    pub wrap: bool,
    /// Exact logical pixels between baselines for equal fonts.
    pub line_height: Option<f32>,
    pub max_lines: usize,
    /// Fit an ellipsis on the last visible line or on an overflowing unwrapped line.
    pub ellipsis: bool,
    pub fade: f32,
}
impl Default for TextOptions {
    fn default() -> Self {
        Self {
            direction: TextDirection::Auto,
            align: TextAlign::Start,
            wrap: false,
            line_height: None,
            max_lines: usize::MAX,
            ellipsis: false,
            fade: 0.,
        }
    }
}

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
    pub object_width: Option<f32>,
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
        self.object_width = next.object_width.or(self.object_width);
    }
}

/// One byte offset can have two visual positions at a soft wrap or a
/// direction change. Downstream follows the next character.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Affinity {
    Upstream,
    #[default]
    Downstream,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextHit {
    pub offset: usize,
    pub affinity: Affinity,
}

/// One styled and directed part of a line. Coordinates are relative to the
/// paragraph. The run's caret offsets start at zero.
#[derive(Debug, Clone)]
pub struct TextRun {
    pub range: Range<usize>,
    pub text: Arc<str>,
    pub font: Font,
    pub style: TextStyle,
    pub rtl: bool,
    pub left: f32,
    pub metrics: TextMetrics,
}
impl TextRun {
    fn x(&self, offset: usize) -> f32 {
        self.left
            + self
                .metrics
                .x(offset.clamp(self.range.start, self.range.end) - self.range.start)
    }
    pub fn right(&self) -> f32 {
        self.left + self.metrics.width
    }
    fn hit(&self, x: f32) -> TextHit {
        let i = self
            .metrics
            .carets
            .iter()
            .min_by(|a, b| {
                (a.1 - x + self.left)
                    .abs()
                    .total_cmp(&(b.1 - x + self.left).abs())
            })
            .map_or(0, |c| c.0);
        let offset = self.range.start + i.min(self.range.len());
        TextHit {
            offset,
            affinity: if offset == self.range.end {
                Affinity::Upstream
            } else {
                Affinity::Downstream
            },
        }
    }
}
impl TextMetrics {
    /// Nearest legal stop by byte offset. Carets must be in logical order.
    pub fn x(&self, offset: usize) -> f32 {
        let i = self.carets.partition_point(|v| v.0 < offset);
        let after = self.carets.get(i);
        let before = i.checked_sub(1).and_then(|j| self.carets.get(j));
        match (before, after) {
            (Some(a), Some(b)) if offset - a.0 <= b.0 - offset => a.1,
            (_, Some(b)) => b.1,
            (Some(a), _) => a.1,
            _ => 0.,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextLine {
    pub range: Range<usize>,
    pub text: Arc<str>,
    pub metrics: TextMetrics,
    pub baseline: f32,
    pub top: f32,
    pub height: f32,
    pub left: f32,
    /// Left to right in visual order. Logical offsets may decrease.
    pub runs: Vec<TextRun>,
    pub rtl: bool,
    pub elided: bool,
}
impl TextLine {
    pub fn x(&self, offset: usize) -> f32 {
        self.x_with_affinity(offset, Affinity::Downstream)
    }
    pub fn x_with_affinity(&self, offset: usize, affinity: Affinity) -> f32 {
        let i = offset.clamp(self.range.start, self.range.end);
        let preceding =
            i != self.range.start && (affinity == Affinity::Upstream || i == self.range.end);
        self.runs
            .iter()
            .find(|run| {
                if preceding {
                    run.range.start < i && i <= run.range.end
                } else {
                    run.range.contains(&i)
                }
            })
            .map_or(self.left, |run| run.x(i))
    }
    pub fn hit(&self, x: f32) -> usize {
        self.hit_caret(x).offset
    }
    pub fn hit_caret(&self, x: f32) -> TextHit {
        let i = self.runs.partition_point(|r| r.right() < x);
        self.runs.get(i).or_else(|| self.runs.last()).map_or(
            TextHit {
                offset: self.range.start,
                affinity: Affinity::Downstream,
            },
            |run| run.hit(x),
        )
    }
    fn selected(&self, range: &Range<usize>) -> Vec<Rect> {
        let mut rects: Vec<Rect> = Vec::new();
        if range.start >= self.range.end || range.end <= self.range.start {
            return rects;
        }
        for run in &self.runs {
            let a = range.start.max(run.range.start);
            let b = range.end.min(run.range.end);
            if b <= a {
                continue;
            }
            let (x, y) = (run.x(a), run.x(b));
            let r = Rect::new(x.min(y), self.top, (x - y).abs(), self.height);
            if let Some(last) = rects.last_mut()
                && (last.right() - r.x).abs() < 0.0001
            {
                *last = last.union(r);
            } else if !r.is_empty() {
                rects.push(r);
            }
        }
        rects
    }
}

#[derive(Debug, Clone, Default)]
pub struct TextLayout {
    pub size: Size,
    pub lines: Vec<TextLine>,
    pub truncated: bool,
}

impl TextLayout {
    pub fn new(system: &dyn TextSystem, text: &str, font: &Font, wrap: f32) -> Self {
        Self::styled(
            system,
            text,
            font,
            wrap,
            TextOptions {
                wrap: wrap.is_finite(),
                ..Default::default()
            },
            &[],
        )
    }
    pub fn styled(
        system: &dyn TextSystem,
        text: &str,
        font: &Font,
        width: f32,
        options: TextOptions,
        spans: &[TextSpan],
    ) -> Self {
        if spans.iter().any(|s| s.style.object_width.is_some()) {
            return Self::embedded(system, text, font, width, options, spans);
        }
        Self::shape(system, text, font, width, options, spans)
    }
    fn embedded(
        system: &dyn TextSystem,
        text: &str,
        font: &Font,
        width: f32,
        options: TextOptions,
        spans: &[TextSpan],
    ) -> Self {
        let mut objects = spans
            .iter()
            .filter(|s| s.style.object_width.is_some())
            .collect::<Vec<_>>();
        objects.sort_by_key(|s| s.range.start);
        let mut compact = String::new();
        let mut projected = Vec::with_capacity(spans.len());
        let mut edges = Vec::with_capacity(objects.len() + 1);
        edges.push((0, 0));
        let mut source = 0;
        for object in objects {
            if object.range.is_empty()
                || object.range.start < source
                || text.get(object.range.clone()).is_none()
            {
                continue;
            }
            compact.push_str(&text[source..object.range.start]);
            let start = compact.len();
            compact.push('\u{fffc}');
            let mut style = object.style.clone();
            style.object_width = style.object_width.map(|w| w.max(0.).min(width.max(0.)));
            projected.push(TextSpan {
                range: start..compact.len(),
                style,
            });
            source = object.range.end;
            edges.push((source, compact.len()));
        }
        compact.push_str(&text[source..]);
        let project = |p: usize| {
            let at = edges.partition_point(|&(original, _)| original <= p);
            let (a, b) = edges[at - 1];
            let offset = b.saturating_add(p - a);
            edges
                .get(at)
                .map_or(offset, |&(_, end)| offset.min(end - '\u{fffc}'.len_utf8()))
        };
        for span in spans.iter().filter(|s| s.style.object_width.is_none()) {
            let mut span = span.clone();
            span.range = project(span.range.start)..project(span.range.end);
            projected.push(span);
        }
        let mut layout = Self::shape(system, &compact, font, width, options, &projected);
        layout.map_offsets(|i| {
            let (a, b) = edges[edges.partition_point(|&(_, display)| display <= i) - 1];
            a + i - b
        });
        layout
    }
    fn shape(
        system: &dyn TextSystem,
        text: &str,
        font: &Font,
        width: f32,
        options: TextOptions,
        spans: &[TextSpan],
    ) -> Self {
        let width = if width.is_finite() {
            width.max(0.)
        } else {
            f32::INFINITY
        };
        let mut result = Self::default();
        let mut start = 0;
        for (end, skip) in paragraph_breaks(text).chain(std::iter::once((text.len(), 0))) {
            if result.lines.len() >= options.max_lines {
                result.truncated = true;
                break;
            }
            let p = Paragraph::new(system, &text[start..end], start, font, options, spans);
            p.layout(&mut result, width, skip > 0);
            start = end + skip;
        }
        result
    }
    pub fn hit(&self, p: Point) -> usize {
        self.hit_caret(p).offset
    }
    pub fn hit_caret(&self, p: Point) -> TextHit {
        let i = self.lines.partition_point(|l| l.top + l.height <= p.y);
        self.lines
            .get(i)
            .or_else(|| self.lines.last())
            .map_or_else(TextHit::default, |line| line.hit_caret(p.x))
    }
    pub fn line_at(&self, offset: usize) -> Option<&TextLine> {
        self.line_at_caret(TextHit {
            offset,
            affinity: Affinity::Downstream,
        })
    }
    pub fn line_at_caret(&self, hit: TextHit) -> Option<&TextLine> {
        let mut index = self
            .lines
            .partition_point(|l| l.range.start <= hit.offset)
            .checked_sub(1)?;
        if hit.affinity == Affinity::Upstream
            && index > 0
            && self.lines[index - 1].range.end == hit.offset
        {
            index -= 1;
        }
        self.lines.get(index)
    }
    pub fn caret(&self, offset: usize) -> Rect {
        self.caret_rect(TextHit {
            offset,
            affinity: Affinity::Downstream,
        })
    }
    pub fn caret_rect(&self, hit: TextHit) -> Rect {
        self.line_at_caret(hit).map_or(Rect::default(), |l| {
            Rect::new(
                l.x_with_affinity(hit.offset, hit.affinity),
                l.top,
                1.,
                l.height,
            )
        })
    }
    pub fn selection(&self, range: Range<usize>) -> impl Iterator<Item = Rect> + '_ {
        let first = self.lines.partition_point(|l| l.range.end <= range.start);
        self.lines[first..]
            .iter()
            .take_while(move |l| l.range.start < range.end)
            .flat_map(move |l| l.selected(&range))
    }

    /// Paint the measured runs, with their decorations and backgrounds.
    pub fn paint(&self, canvas: &mut Canvas<'_>, origin: Point, color: Color) {
        self.paint_background(canvas, origin);
        self.paint_text(canvas, origin, color);
    }
    pub(crate) fn paint_faded(
        &self,
        canvas: &mut Canvas,
        origin: Point,
        color: Color,
        width: f32,
        fade: f32,
    ) {
        let Some(line) = self.lines.first() else {
            return;
        };
        if line.metrics.width <= width || fade <= 0. {
            self.paint(canvas, origin, color);
            return;
        }
        let fade = fade.min(width);
        let start = width - fade;
        let slice = |canvas: &mut Canvas, left: f32, w: f32, alpha: f32| {
            let rect = Rect::new(
                if line.rtl { width - left - w } else { left },
                0.,
                w,
                line.height,
            )
            .offset(origin);
            canvas.with_clip(rect, |canvas| {
                canvas.with_opacity(alpha, |canvas| self.paint(canvas, origin, color))
            });
        };
        if start > 0. {
            slice(canvas, 0., start, 1.);
        }
        let steps = (fade / 2.).ceil().clamp(1., 16.);
        let width = fade / steps;
        for index in 0..steps as usize {
            slice(
                canvas,
                start + index as f32 * width,
                width,
                1. - (index as f32 + 0.5) / steps,
            );
        }
    }

    pub(crate) fn paint_background(&self, canvas: &mut Canvas<'_>, origin: Point) {
        for line in &self.lines {
            for run in &line.runs {
                if let Some(bg) = run.style.background {
                    canvas.fill(
                        Rect::new(run.left, line.top, run.metrics.width, line.height)
                            .offset(origin),
                        bg,
                        0.,
                    );
                }
            }
        }
    }
    pub(crate) fn paint_text(&self, canvas: &mut Canvas<'_>, origin: Point, color: Color) {
        for line in &self.lines {
            for run in &line.runs {
                if run.text.is_empty() || run.style.object_width.is_some() {
                    continue;
                }
                let color = run.style.color.unwrap_or(color);
                let baseline = line.baseline - run.style.rise.unwrap_or(0.);
                canvas.draw(Paint::Text {
                    origin: origin + Point::new(run.left, baseline),
                    text: run.text.clone(),
                    font: run.font.clone(),
                    color,
                    width: run.metrics.width,
                });
                let weight = (run.font.size / 15.).max(0.75);
                if run.style.underline == Some(true) {
                    canvas.fill(
                        Rect::new(run.left, baseline + weight, run.metrics.width, weight)
                            .offset(origin),
                        color,
                        0.,
                    );
                }
                if run.style.strikethrough == Some(true) {
                    canvas.fill(
                        Rect::new(
                            run.left,
                            baseline - run.font.size * 0.29,
                            run.metrics.width,
                            weight,
                        )
                        .offset(origin),
                        color,
                        0.,
                    );
                }
            }
        }
    }
}

fn paragraph_breaks(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut chars = text.char_indices().peekable();
    std::iter::from_fn(move || {
        for (i, c) in chars.by_ref() {
            if matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}' | '\u{85}') {
                let crlf = c == '\r' && chars.next_if(|(_, c)| *c == '\n').is_some();
                return Some((i, if crlf { 2 } else { c.len_utf8() }));
            }
        }
        None
    })
}

struct Part {
    bytes: Range<usize>,
    level: Level,
    style: TextStyle,
}

struct Paragraph<'a> {
    system: &'a dyn TextSystem,
    text: &'a str,
    start: usize,
    font: &'a Font,
    options: TextOptions,
    base: Level,
    parts: Vec<Part>,
}

impl<'a> Paragraph<'a> {
    fn new(
        system: &'a dyn TextSystem,
        text: &'a str,
        start: usize,
        font: &'a Font,
        options: TextOptions,
        spans: &[TextSpan],
    ) -> Self {
        let direction = match options.direction {
            TextDirection::Auto => None,
            TextDirection::LeftToRight => Some(Level::ltr()),
            TextDirection::RightToLeft => Some(Level::rtl()),
        };
        let bidi = (!text.is_ascii() || direction == Some(Level::rtl()))
            .then(|| ParagraphBidiInfo::new(text, direction));
        let base = bidi.as_ref().map_or(Level::ltr(), |b| b.paragraph_level);
        let mut parts: Vec<Part> = Vec::new();
        if spans.is_empty() && bidi.as_ref().is_none_or(|b| b.is_pure_ltr) {
            parts.push(Part {
                bytes: 0..text.len(),
                level: base,
                style: TextStyle::default(),
            });
        } else {
            // Resolve an overlapping set only at a span boundary. An attribute
            // change inside a grapheme takes effect at the following stop.
            let mut edges = Vec::new();
            for (index, span) in spans.iter().enumerate() {
                if span.range.start >= start + text.len()
                    || span.range.end <= start
                    || span.range.is_empty()
                {
                    continue;
                }
                edges.push((span.range.start, index, true));
                edges.push((span.range.end, index, false));
            }
            edges.sort_unstable();
            let mut active = std::collections::BTreeSet::new();
            let mut next = 0;
            let mut style = TextStyle::default();
            for (i, g) in text.grapheme_indices(true) {
                let level = bidi.as_ref().map_or(base, |b| b.levels[i]);
                if next < edges.len() && edges[next].0 <= start + i {
                    while next < edges.len() && edges[next].0 <= start + i {
                        let (_, index, add) = edges[next];
                        if add {
                            active.insert(index);
                        } else {
                            active.remove(&index);
                        }
                        next += 1;
                    }
                    style = TextStyle::default();
                    for &index in &active {
                        style.apply(&spans[index].style);
                    }
                }
                if let Some(prev) = parts.last_mut()
                    && prev.level == level
                    && prev.style == style
                    && style.object_width.is_none()
                {
                    prev.bytes.end += g.len();
                } else {
                    parts.push(Part {
                        bytes: i..i + g.len(),
                        level,
                        style: style.clone(),
                    });
                }
            }
        }
        Self {
            system,
            text,
            start,
            font,
            options,
            base,
            parts,
        }
    }
    fn run(&self, bytes: Range<usize>, style: &TextStyle, rtl: bool, text: &str) -> TextRun {
        let font = style.font.as_ref().unwrap_or(self.font);
        let mut metrics = self.system.measure(text, font);
        if let Some(width) = style.object_width {
            metrics.width = width;
            metrics.carets = vec![(0, 0.), (text.len(), width)];
        }
        // Some engines use the paragraph edge for the last position in
        // an isolated RTL run. The run's own endpoints are unambiguous.
        if !text.is_empty() {
            let (start, end) = if rtl {
                (metrics.width, 0.)
            } else {
                (0., metrics.width)
            };
            if rtl
                && metrics
                    .carets
                    .first()
                    .is_some_and(|v| v.1 < metrics.width * 0.5)
                && metrics
                    .carets
                    .last()
                    .is_some_and(|v| v.1 > metrics.width * 0.5)
            {
                for (_, x) in &mut metrics.carets {
                    *x = metrics.width - *x;
                }
            }
            if metrics.carets.first().is_none_or(|v| v.0 != 0) {
                metrics.carets.insert(0, (0, start));
            } else {
                metrics.carets[0].1 = start;
            }
            if let Some(last) = metrics.carets.last_mut()
                && last.0 == text.len()
            {
                last.1 = end;
            } else {
                metrics.carets.push((text.len(), end));
            }
        }
        TextRun {
            range: self.start + bytes.start..self.start + bytes.end,
            text: text.into(),
            font: font.clone(),
            style: style.clone(),
            rtl,
            left: 0.,
            metrics,
        }
    }

    fn shape(&self, bytes: Range<usize>) -> Vec<TextRun> {
        let first = self.parts.partition_point(|p| p.bytes.end <= bytes.start);
        let mut runs = Vec::new();
        let mut levels = Vec::new();
        let trailing = bytes.start + self.text[bytes.clone()].trim_end().len();
        for part in &self.parts[first..] {
            if part.bytes.start >= bytes.end {
                break;
            }
            let mut start = part.bytes.start.max(bytes.start);
            let end = part.bytes.end.min(bytes.end);
            while start < end {
                let (level, stop) = if start >= trailing {
                    (self.base, end)
                } else {
                    (
                        part.level,
                        if part.level != self.base {
                            end.min(trailing)
                        } else {
                            end
                        },
                    )
                };
                runs.push(self.run(
                    start..stop,
                    &part.style,
                    level.is_rtl(),
                    &self.text[start..stop],
                ));
                levels.push(level);
                start = stop;
            }
        }
        if runs.len() > 1 && levels.iter().any(Level::is_rtl) {
            let mut buf: Vec<_> = runs.into_iter().map(Some).collect();
            runs = ParagraphBidiInfo::reorder_visual(&levels)
                .into_iter()
                .map(|i| buf[i].take().unwrap())
                .collect();
        }
        runs
    }

    fn layout(&self, out: &mut TextLayout, width: f32, more: bool) {
        let full = self.shape(0..self.text.len());
        let measured: f32 = full.iter().map(|r| r.metrics.width).sum();
        if self.text.is_empty() || measured <= width || !self.options.wrap {
            let clip = measured > width || (more && out.lines.len() + 1 == self.options.max_lines);
            self.push(out, 0..self.text.len(), full, width, clip);
            return;
        }

        // Wrap in logical order using the advances of complete clusters.
        // Never use the visual gap across a bidi boundary as a word width.
        let mut advances = Vec::new();
        for run in &full {
            for (i, g) in run.text.grapheme_indices(true) {
                let next = i + g.len();
                advances.push((
                    run.range.start - self.start + next,
                    (run.metrics.x(next) - run.metrics.x(i)).abs(),
                ));
            }
        }
        advances.sort_unstable_by_key(|v| v.0);
        let mut breaks = unicode_linebreak::linebreaks(self.text)
            .map(|(i, _)| i)
            .peekable();
        let mut start = 0;
        let mut index = 0;
        while index < advances.len() {
            let mut at = index;
            let mut legal = index;
            let mut length = 0.;
            while let Some(&(end, advance)) = advances.get(at) {
                if at > index && length + advance > width + 0.000_976_562_5 + width * 0.000_001 {
                    break;
                }
                length += advance;
                at += 1;
                while let Some(pos) = breaks.next_if(|&pos| pos <= end) {
                    if pos == end {
                        legal = at;
                    }
                }
            }
            if at < advances.len() && legal > index {
                at = legal;
            }
            let end = advances[at - 1].0;
            let last = out.lines.len() + 1 == self.options.max_lines;
            let clip = last && (more || end < self.text.len());
            self.push(out, start..end, self.shape(start..end), width, clip);
            if last {
                break;
            }
            start = end;
            index = at;
        }
    }

    fn push(
        &self,
        out: &mut TextLayout,
        mut bytes: Range<usize>,
        mut runs: Vec<TextRun>,
        width: f32,
        clip: bool,
    ) {
        out.truncated |= clip;
        let elided = clip && self.options.ellipsis;
        if elided {
            let mut style = runs.last().map(|r| r.style.clone()).unwrap_or_default();
            style.object_width = None;
            let mut end = bytes.end;
            let mut ellipsis = self.run(end..end, &style, self.base.is_rtl(), "…");
            if runs.iter().map(|r| r.metrics.width).sum::<f32>() + ellipsis.metrics.width > width {
                let stops: Vec<_> = self.text[bytes.clone()]
                    .grapheme_indices(true)
                    .map(|(i, _)| i + bytes.start)
                    .collect();
                let fit = stops.partition_point(|&pos| {
                    let shaped = self.shape(bytes.start..pos);
                    shaped.iter().map(|r| r.metrics.width).sum::<f32>() + ellipsis.metrics.width
                        <= width
                });
                end = stops
                    .get(fit.saturating_sub(1))
                    .copied()
                    .unwrap_or(bytes.start);
                runs = self.shape(bytes.start..end);
                bytes.end = end;
            }
            ellipsis.range = self.start + end..self.start + end;
            if ellipsis.metrics.width <= width {
                if self.base.is_rtl() {
                    runs.insert(0, ellipsis);
                } else {
                    runs.push(ellipsis);
                }
            }
        }
        let top = out.size.height;
        let mut metrics = TextMetrics::default();
        if runs.is_empty() {
            metrics = self.system.measure("", self.font);
        }
        let mut minimum = self.font.size * 1.2;
        let mut carets = Vec::new();
        for run in &runs {
            let rise = run.style.rise.unwrap_or_default();
            metrics.ascent = metrics.ascent.max(run.metrics.ascent + rise);
            metrics.descent = metrics.descent.max(run.metrics.descent - rise);
            minimum = minimum.max(run.font.size * 1.2);
            if !run.range.is_empty() {
                carets.extend(run.metrics.carets.iter().map(|&(i, x)| {
                    (
                        run.range.start - self.start - bytes.start + i,
                        x + metrics.width,
                    )
                }));
            }
            metrics.width += run.metrics.width;
        }
        if !carets.is_empty() {
            carets.sort_by_key(|a| a.0);
            carets.dedup_by_key(|a| a.0);
            metrics.carets = carets;
        }
        let height = self
            .options
            .line_height
            .filter(|h| h.is_finite() && *h > 0.)
            .unwrap_or((metrics.ascent + metrics.descent).max(minimum));
        let baseline = top + (height + metrics.ascent - metrics.descent) / 2.;
        let spare = if width.is_finite() {
            (width - metrics.width).max(0.)
        } else {
            0.
        };
        let rtl = self.base.is_rtl();
        let left = match self.options.align {
            TextAlign::Center => spare / 2.,
            TextAlign::Right => spare,
            TextAlign::End if !rtl => spare,
            TextAlign::Start if rtl => spare,
            _ => 0.,
        };
        let mut x = left;
        for run in &mut runs {
            run.left = x;
            x += run.metrics.width;
        }
        let text = if runs.len() == 1 && !elided {
            runs[0].text.clone()
        } else {
            self.text[bytes.clone()].into()
        };
        out.size.width = out.size.width.max(metrics.width);
        out.size.height += height;
        out.lines.push(TextLine {
            range: self.start + bytes.start..self.start + bytes.end,
            text,
            metrics,
            baseline,
            top,
            height,
            left,
            runs,
            rtl,
            elided,
        });
    }
}

impl TextLayout {
    // Keep the grapheme-to-byte mapping, without retaining the source text
    // in a paint command or asking the platform to shape it.
    pub(crate) fn masked(
        system: &dyn TextSystem,
        text: &str,
        font: &Font,
        width: f32,
        mut options: TextOptions,
    ) -> Self {
        const MASK: &str = "•";
        let offsets: Vec<_> = text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .collect();
        options.wrap = false;
        let mut layout = Self::styled(
            system,
            &MASK.repeat(offsets.len() - 1),
            font,
            width,
            options,
            &[],
        );
        layout.map_offsets(|offset| offsets[offset / MASK.len()]);
        layout
    }
    fn map_offsets(&mut self, source: impl Fn(usize) -> usize) {
        let remap = |range: &mut Range<usize>, metrics: &mut TextMetrics| {
            let start = source(range.start);
            for (i, _) in &mut metrics.carets {
                *i = source(range.start + *i) - start;
            }
            *range = start..source(range.end);
        };
        for line in &mut self.lines {
            remap(&mut line.range, &mut line.metrics);
            for run in &mut line.runs {
                remap(&mut run.range, &mut run.metrics);
            }
        }
    }
}
