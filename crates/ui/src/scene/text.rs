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
