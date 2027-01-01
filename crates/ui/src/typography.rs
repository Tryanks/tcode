use crate::scene::{Block, Container as _, Decorate, IntoWidget, block};
use crate::session::{ClientUi, Surface};
use crate::theme::ActiveTheme as _;
use crate::theme::TypeScale;
use smol_str::SmolStr;

pub trait TextRole: Decorate + Sized {
    fn text_token(self, token: &TypeScale) -> Self {
        self.text_size(token.size)
            .line_height(token.line_height)
            .font_weight(token.weight)
    }

    fn text_body(self, compact: bool, cx: &ClientUi) -> Self {
        let typography = &cx.theme().tokens.typography;
        self.text_token(if compact {
            &typography.md
        } else {
            &typography.sm
        })
    }

    fn text_chip(self, cx: &ClientUi) -> Self {
        self.text_token(&cx.theme().tokens.typography.sm)
    }

    fn text_title(self, cx: &ClientUi) -> Self {
        self.text_token(&cx.theme().tokens.typography.md)
            .font_weight(500)
    }

    fn text_caption(self, cx: &ClientUi) -> Self {
        let theme = cx.theme();
        self.text_token(&theme.tokens.typography.xs)
            .font_weight(500)
            .ink(theme.muted_foreground)
    }

    fn text_secondary(self, compact: bool, cx: &ClientUi) -> Self {
        let theme = cx.theme();
        let typography = &theme.tokens.typography;
        self.text_token(if compact {
            &typography.sm
        } else {
            &typography.xs
        })
        .ink(theme.muted_foreground)
    }

    fn text_meta_mono(self, compact: bool, cx: &ClientUi) -> Self {
        let mono = cx.theme().tokens.typography.mono.clone();
        self.text_secondary(compact, cx).font_family(mono)
    }

    fn text_code(self, cx: &ClientUi) -> Self {
        let typography = &cx.theme().tokens.typography;
        self.text_token(&typography.mono_md)
            .font_family(typography.mono.clone())
    }
}

impl<T: Decorate> TextRole for T {}

pub(crate) fn body(text: impl IntoWidget, compact: bool, cx: &ClientUi) -> Block {
    block().text_body(compact, cx).child(text)
}

pub(crate) fn title(text: impl IntoWidget, cx: &ClientUi) -> Block {
    block().text_title(cx).child(text)
}

pub(crate) fn caption(text: impl IntoWidget, cx: &ClientUi) -> Block {
    block().text_caption(cx).child(text)
}

pub(crate) fn secondary(text: impl IntoWidget, compact: bool, cx: &ClientUi) -> Block {
    block().text_secondary(compact, cx).child(text)
}

pub(crate) fn meta_mono(text: impl IntoWidget, compact: bool, cx: &ClientUi) -> Block {
    block().text_meta_mono(compact, cx).child(text)
}

pub(crate) fn code(text: impl IntoWidget, cx: &ClientUi) -> Block {
    block().text_code(cx).child(text)
}

pub(crate) fn chat_prose(cx: &ClientUi) -> TypeScale {
    let mut prose = cx.theme().tokens.typography.md;
    prose.line_height = 26.;
    prose
}

pub(crate) fn baseline_below_centre(
    text: SmolStr,
    family: SmolStr,
    size: f32,
    window: &Surface,
) -> f32 {
    use fuju::TextSystem;
    let font = fuju::Font {
        family: family.as_str().into(),
        fallbacks: crate::i18n::cjk_font_fallbacks(),
        size,
        ..Default::default()
    };
    let line = window.fonts.measure(&text, &font);
    let scale = window.scale_factor();
    ((line.ascent - line.descent) * 0.5 * scale).round() / scale
}
