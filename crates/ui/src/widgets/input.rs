use crate::ui_prelude::*;

crate::tr_scope!("edit_menu.");

mod state;
#[cfg(test)]
mod tests;
mod tokens;

use crate::{
    material,
    scene::{Control, Skin},
    touch_selection::{EditMenuItem, TouchSelectionOverlay},
    widgets::menu::ContextMenuExt as _,
};
use fuju::{Event, InputPurpose, TextEdit};
pub use state::{FieldState, InputEvent, InputState, Replacement, TextareaState};
use tokens::TokenPresentation;
pub use tokens::{InlineToken, TokenRange};

crate::actions!(tcode_input @copy =>
    pub struct Cut;
    pub struct Copy;
    pub struct Paste;
    pub struct SelectAll;
    pub struct Undo;
    pub struct Redo;
    pub struct Enter{pub shift:bool,pub secondary:bool}
);

pub(crate) const MULTI_LINE_PADDING_X: f32 = 10.;
pub(crate) const MULTI_LINE_PADDING_Y: f32 = 8.;

pub type Input = Field<false>;
pub type Textarea = Field<true>;

pub struct Field<const M: bool> {
    state: Model<FieldState<M>>,
    style: Skin,
    appearance: bool,
    disabled: bool,
    aria_label: Option<SmolStr>,
    placeholder: Option<SmolStr>,
    tokens: TokenPresentation,
}

impl<const M: bool> Field<M> {
    pub fn new(state: &Model<FieldState<M>>) -> Self {
        Self {
            state: state.clone(),
            style: Skin::default(),
            appearance: true,
            disabled: false,
            aria_label: None,
            placeholder: None,
            tokens: TokenPresentation::default(),
        }
    }
    crate::builders!(val => pub appearance(bool), pub disabled(bool));
    crate::builders!(into into => pub aria_label(impl Into<SmolStr>), pub placeholder(impl Into<SmolStr>));

    fn controls(&self, editor: Block) -> Block {
        let watch = self.state.clone();
        let keys = watch.clone();
        let touch = watch.clone();
        let mut editor = editor
            .shortcuts("Input")
            .on_input(false, move |event, info, window, cx| match event {
                Event::Focus(focused) => watch.update(cx, |state, cx| {
                    if !focused {
                        state.commit(cx);
                        state.touch = false;
                        state.menu = false;
                    }
                    cx.emit(if *focused {
                        InputEvent::Focus
                    } else {
                        InputEvent::Blur
                    });
                    cx.changed();
                }),
                Event::LongPress { .. } => watch.update(cx, |state, cx| {
                    if let Some(hit) = info.text_hit {
                        state.focus(window, cx);
                        state.apply(TextEdit::SelectWord(hit.offset), cx);
                        state.touch = true;
                        state.menu = true;
                        cx.changed();
                        cx.stop_propagation();
                        cx.haptic(crate::session::Haptic::LongPress);
                    }
                }),
                Event::PointerDown { .. } if watch.read(cx).touch => {
                    watch.update(cx, |state, cx| {
                        state.touch = false;
                        state.menu = false;
                        cx.changed();
                    })
                }
                _ => {}
            })
            .on_key(move |key, window, cx| {
                let primary = cx.primary_modifier();
                match key.key.as_str() {
                    "Enter" => {
                        let secondary = key.modifiers == primary;
                        let shift = key.modifiers.shift;
                        if (!M
                            || secondary
                            || (keys.read(cx).submit && key.modifiers == Default::default()))
                            && key.ime_action != Some(fuju::ReturnKey::Newline)
                        {
                            keys.update(cx, |_, cx| {
                                cx.emit(InputEvent::PressEnter { shift, secondary })
                            });
                            if M {
                                cx.stop_propagation();
                            }
                        }
                    }
                    "ArrowUp" | "ArrowDown" if keys.read(cx).number.is_some() => {
                        let delta = if key.key == "ArrowUp" { 1. } else { -1. };
                        keys.update(cx, |state, cx| state.step_by(delta, window, cx));
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            })
            .on_action(move |key: &Enter, _, cx| {
                touch.update(cx, |_, cx| {
                    cx.emit(InputEvent::PressEnter {
                        shift: key.shift,
                        secondary: key.secondary,
                    })
                })
            });
        macro_rules! action {
            ($cmd:ty,$handler:expr) => {
                let owner = self.state.clone();
                editor = editor.on_action(move |_: &$cmd, _, cx| owner.update(cx, $handler));
            };
        }
        action!(Cut, |state, cx| state.copy(true, cx));
        action!(Copy, |state, cx| state.copy(false, cx));
        action!(Paste, |state, cx| state.paste(cx));
        action!(SelectAll, |state, cx| state.apply(TextEdit::SelectAll, cx));
        action!(Undo, |state, cx| state.apply(TextEdit::Undo, cx));
        action!(Redo, |state, cx| state.apply(TextEdit::Redo, cx));
        let owner = self.state.clone();
        editor.input.handlers.push(Box::new(move |page, view| {
            let page = page.clone();
            view.on_edit(move |cx| {
                page.event(cx, |_, cx| {
                    owner.update(cx, |state, cx| state.refresh(None, cx));
                })
            })
        }));
        editor
    }

    fn touch_menu(&self, window: &Surface, cx: &ClientUi) -> Vec<Widget> {
        let state = self.state.read(cx);
        let Some(selection) = state.touch_selection() else {
            return Vec::new();
        };
        let mut items = Vec::new();
        let focus = state.focus.clone();
        if !selection.is_empty() && state.buffer.borrow().options.purpose != InputPurpose::Password
        {
            let cut = focus.clone();
            let copy = focus.clone();
            items.push(EditMenuItem::new("cut", ts!("cut"), move |w, cx| {
                cut.dispatch_action(&Cut, w, cx)
            }));
            items.push(EditMenuItem::new("copy", ts!("copy"), move |w, cx| {
                copy.dispatch_action(&Copy, w, cx)
            }));
        }
        let paste = focus.clone();
        items.push(EditMenuItem::new("paste", ts!("paste"), move |w, cx| {
            paste.dispatch_action(&Paste, w, cx)
        }));
        if state.selected_range().len() < state.presented_len() {
            items.push(EditMenuItem::new(
                "select-all",
                ts!("select_all"),
                move |w, cx| focus.dispatch_action(&SelectAll, w, cx),
            ));
        }
        let owner = self.state.clone();
        let drag = owner.clone();
        TouchSelectionOverlay::new(("text-selection", self.state.id()), move |_, cx| {
            owner.read(cx).touch_selection()
        })
        .handles(move |edge, phase, p, _, cx| {
            drag.update(cx, |state, cx| state.drag_handle(edge, phase, p, cx))
        })
        .items(items)
        .into_elements(window, cx)
    }
}

impl<const M: bool> Decorate for Field<M> {
    fn style(&mut self) -> &mut Skin {
        &mut self.style
    }
}

impl<const M: bool> Control for Field<M> {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        if let Some(placeholder) = &self.placeholder
            && self.state.read(cx).hint() != placeholder.as_str()
        {
            self.state.update(cx, |state, cx| {
                state.set_placeholder(placeholder.clone(), window, cx)
            });
        }
        if self.state.read(cx).disabled != self.disabled {
            self.state.update(cx, |state, cx| {
                if self.disabled {
                    state.commit(cx);
                }
                state.disabled = self.disabled;
            });
        }
        let state = self.state.read(cx);
        let focus = state.focus.clone();
        let focused = focus.is_focused(window) && !self.disabled;
        let buffer = state.buffer.clone();
        let lines = state.lines;
        let placeholder = state.placeholder.clone();
        let label = self
            .aria_label
            .clone()
            .unwrap_or_else(|| placeholder.clone());
        let compact = crate::window_seam::window_is_compact(window, cx);
        let theme = cx.theme().clone();
        let motion = ViewKey::from(("input-motion", self.state.id()));
        let border = crate::motion::step(
            (motion.clone(), "border"),
            material::field_border(focused, cx),
            window,
            cx,
        );
        let lift = crate::motion::step(
            (motion.clone(), "lift"),
            if focused { 1f32 } else { 0. },
            window,
            cx,
        );
        let ink = crate::motion::step(
            (motion, "ink"),
            if self.disabled { 0.5f32 } else { 1. },
            window,
            cx,
        );
        let token = &theme.tokens.typography.sm;
        let size = self.style.text.size.unwrap_or(token.size);
        let line = self
            .style
            .text
            .line_height
            .map_or(token.line_height, |v| v.resolve(size));
        {
            let mut e = buffer.borrow_mut();
            e.options.selection_color = theme.selection;
            e.options.caret_color = Some(theme.foreground);
        }
        let mut editor = block()
            .id(("input", self.state.id()))
            .focus_target(&focus)
            .aria_label(label)
            .disabled(self.disabled)
            .fill_width()
            .min_width(0.)
            .when(M, |editor| {
                editor
                    .pad_x(MULTI_LINE_PADDING_X)
                    .pad_y(MULTI_LINE_PADDING_Y)
                    .min_height(line * lines.0 as f32 + 2. * MULTI_LINE_PADDING_Y)
                    .when(lines.1 != usize::MAX, |editor| {
                        editor.max_height(line * lines.1 as f32 + 2. * MULTI_LINE_PADDING_Y)
                    })
            })
            .when(!M, |editor| editor.height(line));
        editor.skin.props.editor = Some(buffer);
        editor.skin.props.placeholder = placeholder.to_string();
        let chips = self
            .tokens
            .layout(&mut editor, &self.state, line, window, cx);
        let editor = self.controls(editor);
        let gestures = if focused {
            self.touch_menu(window, cx)
        } else {
            Vec::new()
        };
        let state = self.state;
        let disabled = self.disabled;
        vstack()
            .id(("field", state.id()))
            .fill_width()
            .min_width(0.)
            .text_token(token)
            .round(material::radius_input(cx))
            .when(!M, |this| {
                this.height(material::input_height(compact))
                    .pad_x(10.)
                    .justify_center()
            })
            .when(self.appearance, |this| {
                this.background(theme.background)
                    .border(1.)
                    .border_color(border)
                    .when(lift > 0., |this| {
                        this.shadow(vec![material::field_lift(lift, cx)])
                    })
            })
            .ink(theme.foreground)
            .refine_style(&self.style)
            .opacity(ink)
            .on_press(fuju::Button::Primary, move |_, w, cx| {
                if !disabled && !focus.is_focused(w) {
                    focus.focus(w, cx)
                }
            })
            .child(editor)
            .children(chips)
            .children(gestures)
            .context_menu(move |menu, _, cx| {
                if disabled {
                    return menu;
                }
                let state = state.read(cx);
                let copyable = state.buffer.borrow().options.purpose != InputPurpose::Password
                    && !state.selected_range().is_empty();
                menu.menu_with_enable(ts!("cut"), Cut, copyable)
                    .menu_with_enable(ts!("copy"), Copy, copyable)
                    .menu_with_enable(ts!("paste"), Paste, true)
                    .separator()
                    .menu_with_enable(ts!("select_all"), SelectAll, state.presented_len() > 0)
            })
    }
}

pub struct NumberInput {
    state: Model<InputState>,
    accessibility_label: Option<SmolStr>,
}

impl NumberInput {
    pub fn new(state: &Model<InputState>) -> Self {
        Self {
            state: state.clone(),
            accessibility_label: None,
        }
    }
    crate::builders!(into into => pub accessibility_label(impl Into<SmolStr>));
}
impl Control for NumberInput {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let focus = self.state.read(cx).focus.clone();
        let border = crate::motion::step(
            ViewKey::from(("number-input-border", self.state.id())),
            material::field_border(focus.is_focused(window), cx),
            window,
            cx,
        );
        let height = material::input_height(compact);
        let step = |delta, icon| {
            let owner = self.state.clone();
            let hover = cx.theme().accent;
            hstack()
                .width(18.)
                .height((height - 2.) * 0.5)
                .justify_center()
                .pointer()
                .hover(move |s| s.background(hover))
                .on_activate(move |_, w, cx| owner.update(cx, |s, cx| s.step_by(delta, w, cx)))
                .child(Icon::new(icon).size(12.))
        };
        hstack()
            .width(material::NUMBER_INPUT_WIDTH)
            .height(height)
            .round(material::radius_input(cx))
            .background(cx.theme().background)
            .border(1.)
            .border_color(border)
            .clip()
            .child(
                Input::new(&self.state)
                    .appearance(false)
                    .grow_min()
                    .when_some(self.accessibility_label, |this, label| {
                        this.aria_label(label)
                    }),
            )
            .child(
                vstack()
                    .child(step(1., IconName::ChevronUp))
                    .child(step(-1., IconName::ChevronDown)),
            )
    }
}
