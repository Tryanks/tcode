use crate::theme::ActiveTheme as _;
use gpui::{
    App, Div, Hsla, IntoElement, ParentElement as _, Pixels, SharedString, Styled, Window, div,
};
use gpui_base::TextStyleToken;

pub trait TextRole: Styled + Sized {
    fn text_token(self, token: &TextStyleToken) -> Self {
        self.text_size(token.size)
            .line_height(token.line_height)
            .font_weight(token.weight)
    }

    fn text_body(self, compact: bool, cx: &App) -> Self {
        let typography = &cx.theme().tokens.typography;
        self.text_token(if compact {
            &typography.md
        } else {
            &typography.sm
        })
    }

    fn text_chip(self, cx: &App) -> Self {
        self.text_token(&cx.theme().tokens.typography.sm)
    }

    fn text_title(self, cx: &App) -> Self {
        self.text_token(&cx.theme().tokens.typography.md)
            .font_weight(gpui::FontWeight::MEDIUM)
    }

    fn text_caption(self, cx: &App) -> Self {
        let theme = cx.theme();
        self.text_token(&theme.tokens.typography.xs)
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
    }

    fn text_secondary(self, compact: bool, cx: &App) -> Self {
        let theme = cx.theme();
        let typography = &theme.tokens.typography;
        self.text_token(if compact {
            &typography.sm
        } else {
            &typography.xs
        })
        .text_color(theme.muted_foreground)
    }

    fn text_meta_mono(self, compact: bool, cx: &App) -> Self {
        let mono = cx.theme().tokens.typography.mono.clone();
        self.text_secondary(compact, cx).font_family(mono)
    }

    fn text_code(self, cx: &App) -> Self {
        let typography = &cx.theme().tokens.typography;
        self.text_token(&typography.mono_md)
            .font_family(typography.mono.clone())
    }
}

impl<T: Styled> TextRole for T {}

pub(crate) fn body(text: impl IntoElement, compact: bool, cx: &App) -> Div {
    div().text_body(compact, cx).child(text)
}

pub(crate) fn title(text: impl IntoElement, cx: &App) -> Div {
    div().text_title(cx).child(text)
}

pub(crate) fn caption(text: impl IntoElement, cx: &App) -> Div {
    div().text_caption(cx).child(text)
}

pub(crate) fn secondary(text: impl IntoElement, compact: bool, cx: &App) -> Div {
    div().text_secondary(compact, cx).child(text)
}

pub(crate) fn meta_mono(text: impl IntoElement, compact: bool, cx: &App) -> Div {
    div().text_meta_mono(compact, cx).child(text)
}

pub(crate) fn code(text: impl IntoElement, cx: &App) -> Div {
    div().text_code(cx).child(text)
}

pub(crate) fn chat_prose(cx: &App) -> TextStyleToken {
    let mut prose = cx.theme().tokens.typography.md;
    prose.line_height = gpui::px(26.);
    prose
}

pub(crate) fn baseline_below_centre(
    text: SharedString,
    family: SharedString,
    size: Pixels,
    window: &Window,
) -> Pixels {
    let run = gpui::TextRun {
        len: text.len(),
        font: gpui::Font {
            family,
            fallbacks: crate::i18n::cjk_font_fallbacks(),
            ..Default::default()
        },
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(text, size, &[run], None);
    line_below_centre(&line, window)
}

pub(crate) fn line_below_centre(line: &gpui::ShapedLine, window: &Window) -> Pixels {
    let scale = window.scale_factor();
    ((line.ascent - line.descent) / 2. * scale).round() / scale
}
