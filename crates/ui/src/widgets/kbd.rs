use crate::scene::Action;
use crate::scene::Decorate as _;
use crate::scene::{Control, Skin, fraction};
use crate::ui_prelude::*;
use fuju::EditingConvention;

#[derive(Clone)]
pub struct Kbd {
    style: Skin,
    stroke: fuju::KeyInput,
    appearance: bool,
    outline: bool,
}

impl From<fuju::KeyInput> for Kbd {
    fn from(stroke: fuju::KeyInput) -> Self {
        Self::new(stroke)
    }
}

impl Kbd {
    pub fn new(stroke: fuju::KeyInput) -> Self {
        Self {
            style: Skin::default(),
            stroke,
            appearance: true,
            outline: false,
        }
    }

    pub fn appearance(mut self, appearance: bool) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn outline(mut self) -> Self {
        self.outline = true;
        self
    }

    pub fn binding_for_action(
        action: &dyn Action,
        context: Option<&str>,
        cx: &ClientUi,
    ) -> Option<Self> {
        cx.key_for(action, context).map(Self::new)
    }

    pub fn format(key: &fuju::KeyInput, convention: EditingConvention) -> String {
        let mac = convention == EditingConvention::Apple;
        let mut parts = Vec::new();
        if key.modifiers.ctrl {
            parts.push(if mac { "⌃" } else { "Ctrl" });
        }
        if key.modifiers.alt {
            parts.push(if mac { "⌥" } else { "Alt" });
        }
        if key.modifiers.shift {
            parts.push(if mac { "⇧" } else { "Shift" });
        }
        if key.modifiers.meta {
            parts.push(if mac { "⌘" } else { "Win" });
        }

        let key_name = match key.key.as_str() {
            " " => "Space".to_string(),
            "Backspace" | "Delete" if mac => "⌫".to_string(),
            "Backspace" => "Backspace".to_string(),
            "Delete" => "Delete".to_string(),
            "Escape" if mac => "⎋".to_string(),
            "Escape" => "Esc".to_string(),
            "Enter" if mac => "⏎".to_string(),
            "Enter" => "Enter".to_string(),
            "PageDown" => "Page Down".to_string(),
            "PageUp" => "Page Up".to_string(),
            "ArrowLeft" if mac => "←".to_string(),
            "ArrowRight" if mac => "→".to_string(),
            "ArrowUp" if mac => "↑".to_string(),
            "ArrowDown" if mac => "↓".to_string(),
            key if key.len() == 1 => key.to_uppercase(),
            key => {
                let mut chars = key.chars();
                chars.next().map_or_else(String::new, |first| {
                    format!("{}{}", first.to_uppercase(), chars.collect::<String>())
                })
            }
        };
        parts.push(&key_name);
        parts.join(if mac { "" } else { "+" })
    }
}

crate::impl_styled!(Kbd => style);

impl Control for Kbd {
    fn compose(
        self,
        _: &mut crate::session::Surface,
        cx: &mut crate::session::ClientUi,
    ) -> impl IntoWidget {
        if !self.appearance {
            return Self::format(&self.stroke, cx.convention).widget();
        }
        block()
            .muted_fg(cx)
            .background(cx.theme().muted)
            .when(self.outline, |this| {
                this.border(1.)
                    .border_color(cx.theme().border)
                    .background(cx.theme().background)
            })
            .pad_y(2.0)
            .pad_x(4.0)
            .min_width(20.0)
            .text_center()
            .round(crate::material::radius_chip(cx))
            .text_xs_tok(cx)
            .line_height(fraction(1.))
            .whitespace_normal()
            .flex_shrink(0.)
            .refine_style(&self.style)
            .child(Self::format(&self.stroke, cx.convention))
            .widget()
    }
}
