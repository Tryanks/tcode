use super::{Contents, IntoWidget, Typography, Widget};
use fuju::{Color, TextSpan, TextStyle};
use smol_str::SmolStr;
use std::{ops::Range, sync::Arc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RunStyle {
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub weight: Option<u16>,
    pub italic: Option<bool>,
    pub underline: bool,
    pub strike: bool,
    pub alpha: Option<u8>,
}

impl RunStyle {
    pub fn over(self, other: Self) -> Self {
        Self {
            color: self.color.or(other.color),
            background: self.background.or(other.background),
            weight: self.weight.or(other.weight),
            italic: self.italic.or(other.italic),
            underline: self.underline || other.underline,
            strike: self.strike || other.strike,
            alpha: self.alpha.or(other.alpha),
        }
    }

    pub(crate) fn span(self, range: Range<usize>, text: &Typography) -> TextSpan {
        let font = if self.weight.is_some() || self.italic.is_some() {
            Some(fuju::Font {
                weight: self.weight.unwrap_or(text.font.weight),
                italic: self.italic.unwrap_or(text.font.italic),
                ..text.font.clone()
            })
        } else {
            None
        };
        let factor = self.alpha.unwrap_or(255) as f32 / 255.;
        let color = match self.alpha {
            Some(_) => Some(self.color.unwrap_or(text.color).opacity(factor)),
            None => self.color,
        };
        TextSpan {
            range,
            style: TextStyle {
                font,
                color,
                background: self.background.map(|c| c.opacity(factor)),
                underline: self.underline.then_some(true),
                strikethrough: self.strike.then_some(true),
                rise: None,
                ..Default::default()
            },
        }
    }
}

pub type Run = (Range<usize>, RunStyle);

pub fn overlay_runs(
    base: impl IntoIterator<Item = Run>,
    marks: impl IntoIterator<Item = Run>,
) -> std::vec::IntoIter<Run> {
    let mut edges = Vec::new();
    for (i, (span, style)) in base.into_iter().chain(marks).enumerate() {
        if !span.is_empty() {
            edges.push((span.start, i, Some(style)));
            edges.push((span.end, i, None));
        }
    }
    edges.sort_unstable_by_key(|(index, ..)| *index);
    let mut active = std::collections::BTreeMap::new();
    let mut output: Vec<Run> = Vec::new();
    let mut start = 0;
    for (position, index, value) in edges {
        if position > start && !active.is_empty() {
            let style = active
                .values()
                .copied()
                .fold(RunStyle::default(), |under, over: RunStyle| {
                    over.over(under)
                });
            if let Some((range, previous)) = output.last_mut()
                && *previous == style
                && range.end == start
            {
                range.end = position;
            } else {
                output.push((start..position, style));
            }
        }
        if let Some(value) = value {
            active.insert(index, value);
        } else {
            active.remove(&index);
        }
        start = position;
    }
    output.into_iter()
}

pub struct RichText {
    pub(super) text: Arc<str>,
    pub(super) marks: Vec<Run>,
}

impl RichText {
    pub fn new(text: impl Into<SmolStr>) -> Self {
        Self {
            text: text.into().as_str().into(),
            marks: Vec::new(),
        }
    }
    pub fn with_highlights(mut self, marks: impl IntoIterator<Item = Run>) -> Self {
        self.marks.extend(marks);
        self
    }
}

impl IntoWidget for RichText {
    fn widget(self) -> Widget {
        Widget(Contents::Rich(self))
    }
}
