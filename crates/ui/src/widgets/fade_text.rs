use crate::ui_prelude::*;
use std::ops::Range;

use crate::scene::RunStyle;
use std::sync::Arc;

const MAX_CHARS: usize = 1000;

pub struct FadeText {
    text: SmolStr,
    highlights: Vec<(Range<usize>, RunStyle)>,
}

pub fn fade_text(text: impl Into<SmolStr>) -> FadeText {
    FadeText {
        text: text.into(),
        highlights: Vec::new(),
    }
}

pub fn fade_box(text: impl Into<SmolStr>) -> Block {
    block().clip_min().child(fade_text(text))
}

pub fn fade_flex(text: impl Into<SmolStr>) -> Block {
    fade_box(text).grow()
}

impl FadeText {
    pub fn with_highlights(
        mut self,
        highlights: impl IntoIterator<Item = (Range<usize>, RunStyle)>,
    ) -> Self {
        self.highlights = highlights.into_iter().collect();
        self
    }
}

impl IntoWidget for FadeText {
    fn widget(self) -> Widget {
        let shown = self
            .text
            .char_indices()
            .nth(MAX_CHARS)
            .map_or(self.text.as_str(), |(end, _)| &self.text[..end]);
        let text: Arc<str> = if shown.contains(['\n', '\r']) {
            shown.replace(['\n', '\r'], " ").into()
        } else {
            shown.into()
        };
        Widget::retained(None, move |branch, key, _, parent| {
            let mut props = parent.label(text.clone());
            props.clip = true;
            props.text_options.wrap = false;
            props.text_options.ellipsis = false;
            props.text_options.max_lines = 1;
            props.text_options.fade = parent.font.size * 2.;
            props.spans.extend(
                self.highlights
                    .into_iter()
                    .filter_map(|(mut range, style)| {
                        range.end = range.end.min(text.len());
                        (range.start < range.end).then(|| style.span(range, parent))
                    }),
            );
            branch.node(key, props, |_, _| {}, |_| {});
        })
    }
}
