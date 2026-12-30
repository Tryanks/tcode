use crate::ui_prelude::*;

crate::tr_scope!("edit_menu.");
#[path = "input_configuration.rs"]
mod input_configuration;

use crate::{
    material,
    touch_selection::EditMenuItem,
    touch_selection::TouchSelectionOverlay,
    widgets::{caret_blink::CaretBlink, menu::ContextMenuExt as _},
};
use gpui::{
    Action, Bounds, DefiniteLength, Edges, Focusable as _, HitboxBehavior, LongPressEvent,
    MouseButton, MouseUpEvent, RenderOnce, StyleRefinement, TextAlign, TouchPhase,
};
use gpui_base::InputBase;
use gpui_base::StyledExt as _;

crate::actions!(tcode_input @copy => enum InputMenu { Cut, Copy, Paste, SelectAll });

#[derive(Action, Clone, PartialEq)]
#[action(namespace = tcode_input, no_json)]
pub(crate) struct BrowserPaste(pub(crate) gpui::ClipboardItem);

pub use gpui_base::input::{Copy, InputEvent, InputState, Paste, SelectAll, TextareaState};

pub(crate) fn commit_marked_text<M: gpui_base::input::InputModeKind>(
    state: &mut gpui_base::input::InputBaseState<M>,
    window: &mut Window,
    cx: &mut gpui::Context<gpui_base::input::InputBaseState<M>>,
) {
    use gpui::EntityInputHandler as _;
    if state.marked_text_range(window, cx).is_some() {
        state.unmark_text(window, cx);
    }
}

pub(crate) fn marked_range<M: gpui_base::input::InputModeKind>(
    state: &mut gpui_base::input::InputBaseState<M>,
    window: &mut Window,
    cx: &mut gpui::Context<gpui_base::input::InputBaseState<M>>,
) -> Option<std::ops::Range<usize>> {
    use gpui::EntityInputHandler as _;
    use gpui_base::input::RopeExt as _;
    let marked = state.marked_text_range(window, cx)?;
    let text = state.text();
    Some(text.offset_utf16_to_offset(marked.start)..text.offset_utf16_to_offset(marked.end))
}

// upstream: #1258
const IMPERCEPTIBLE: f32 = f32::EPSILON;

pub(crate) const MULTI_LINE_PADDING_X: f32 = 10.;
pub(crate) const MULTI_LINE_PADDING_Y: f32 = 8.;

fn preedit_caret<M: gpui_base::input::InputModeKind>(
    state: &gpui_base::input::InputBaseState<M>,
) -> Option<usize> {
    let selection = state.selected_range();
    (state.is_composing()
        && !state.presentation().is_masked()
        && selection.is_empty()
        && selection.start != state.cursor())
    .then_some(selection.start)
}

fn paint_preedit_caret<M: gpui_base::input::InputModeKind>(
    state: &gpui_base::input::InputBaseState<M>,
    offset: usize,
    color: gpui::Hsla,
    window: &mut Window,
) {
    let Some((position, (caret, line_height))) = state
        .range_to_bounds(&(offset..offset))
        .zip(state.cursor_layout())
    else {
        return;
    };
    let origin = position.origin + gpui::point(px(0.), (line_height - caret.size.height) / 2.);
    let bounds = state.input_bounds();
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        window.paint_quad(gpui::fill(Bounds::new(origin, caret.size), color));
    });
}

#[derive(Clone)]
enum State {
    Input(Entity<InputState>),
    Textarea(Entity<TextareaState>),
}

macro_rules! dispatch_state {
    ($state:expr, |$concrete:ident| $body:expr) => {
        match $state {
            State::Input($concrete) => $body,
            State::Textarea($concrete) => $body,
        }
    };
}

type TokenRender =
    std::rc::Rc<dyn Fn(&gpui_base::input::InlineTokenContext, &mut Window, &mut App) -> AnyElement>;
type TokenClick =
    std::rc::Rc<dyn Fn(&gpui_base::input::InlineTokenClickEvent, &mut Window, &mut App)>;
#[derive(Clone, Default)]
struct TokenPresentation {
    render: Option<TokenRender>,
    click: Option<TokenClick>,
}

trait EditorElement {
    fn editor_element(&self, presentation: TokenPresentation) -> AnyElement;
}

impl EditorElement for Entity<InputState> {
    fn editor_element(&self, _: TokenPresentation) -> AnyElement {
        self.clone().into_any_element()
    }
}

impl EditorElement for Entity<TextareaState> {
    fn editor_element(&self, presentation: TokenPresentation) -> AnyElement {
        let mut area = gpui_base::input::Textarea::new(self);
        if let Some(render) = presentation.render {
            area = area.token(move |token, window, cx| render(token, window, cx));
        }
        if let Some(click) = presentation.click {
            area = area.on_token_click(move |event, window, cx| click(event, window, cx));
        }
        area.into_any_element()
    }
}

#[derive(IntoElement)]
pub struct Input {
    state: State,
    style: StyleRefinement,
    height: Option<DefiniteLength>,
    appearance: bool,
    disabled: bool,
    aria_label: Option<SharedString>,
    placeholder: Option<SharedString>,
    tokens: TokenPresentation,
}

impl Input {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self::with_state(State::Input(state.clone()))
    }
    fn from_textarea(state: &Entity<TextareaState>) -> Self {
        Self::with_state(State::Textarea(state.clone()))
    }
    fn with_state(state: State) -> Self {
        Self {
            state,
            style: StyleRefinement::default(),
            height: None,
            appearance: true,
            disabled: false,
            aria_label: None,
            placeholder: None,
            tokens: TokenPresentation::default(),
        }
    }
    crate::builders!(val => pub appearance(bool), pub disabled(bool));
    crate::builders!(into into => pub aria_label(impl Into<SharedString>), pub placeholder(impl Into<SharedString>));
}

fn render_touch_selection(state: &State, window: &Window, cx: &App) -> Vec<AnyElement> {
    if dispatch_state!(state, |base| base.read(cx).touch_selection()).is_none() {
        return Vec::new();
    }
    let entity_id = dispatch_state!(state, |base| base.entity_id());
    let (capabilities, selectable, focus_handle) = dispatch_state!(state, |base| {
        let base = base.read(cx);
        (
            base.context_menu_capabilities(),
            base.text().len() > 0 && base.selected_range() != (0..base.text().len()),
            base.presentation().focus_handle().clone(),
        )
    });
    let editable = capabilities.is_editable();
    let copyable = capabilities.is_copyable();
    let pasteable = editable && !cfg!(target_family = "wasm");

    let dispatch = move |action: &dyn Action, window: &mut Window, cx: &mut App| {
        focus_handle.dispatch_action(action, window, cx);
    };
    let mut items = Vec::with_capacity(4);
    if editable && copyable {
        let dispatch = dispatch.clone();
        items.push(EditMenuItem::new("cut", ts!("cut"), move |window, cx| {
            dispatch(&gpui_base::input::Cut, window, cx)
        }));
    }
    if copyable {
        let dispatch = dispatch.clone();
        let state = state.clone();
        items.push(EditMenuItem::new("copy", ts!("copy"), move |window, cx| {
            dispatch(&Copy, window, cx);
            dispatch_state!(&state, |base| base
                .update(cx, |base, cx| base.close_edit_menu(cx)));
        }));
    }
    if pasteable {
        let dispatch = dispatch.clone();
        items.push(
            EditMenuItem::new("paste", ts!("paste"), move |window, cx| {
                dispatch(&Paste, window, cx)
            })
            .native_paste(),
        );
    }
    if selectable {
        let state = state.clone();
        items.push(EditMenuItem::new(
            "select-all",
            ts!("select_all"),
            move |window, cx| {
                dispatch_state!(&state, |base| base
                    .update(cx, |base, cx| base.select_all_from_edit_menu(window, cx)))
            },
        ));
    }

    let drag_state = state.clone();
    let source_state = state.clone();
    TouchSelectionOverlay::new(("input-touch-selection", entity_id), move |_, cx| {
        dispatch_state!(&source_state, |base| base.read(cx).touch_selection()).map(Into::into)
    })
    .handles(move |edge, phase, position, _, cx| {
        dispatch_state!(&drag_state, |base| base.update(
            cx,
            |base, cx| match phase {
                TouchPhase::Started => base.begin_edge_drag(edge, position, cx),
                TouchPhase::Moved => base.update_edge_drag(position, cx),
                TouchPhase::Ended | TouchPhase::Cancelled => base.end_edge_drag(cx),
            }
        ))
    })
    .items(items)
    .into_elements(window, cx)
}
crate::impl_styled!(Input => style);

impl RenderOnce for Input {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let multi_line = matches!(self.state, State::Textarea(_));
        let compact = crate::window_seam::window_is_compact(window, cx);
        dispatch_state!(&self.state, |state| state
            .update(cx, |state, cx| state.prepare(window, cx)));
        if let Some(placeholder) = self.placeholder {
            dispatch_state!(&self.state, |base| {
                if base.read(cx).presentation().placeholder() != &placeholder {
                    base.update(cx, |state, cx| {
                        state.set_placeholder(placeholder, window, cx)
                    });
                }
            });
        }
        let focused = dispatch_state!(&self.state, |base| base
            .read(cx)
            .focus_handle(cx)
            .is_focused(window))
            && !self.disabled;
        #[cfg(target_os = "ios")]
        if focused {
            gpui_ios::set_paste_input(dispatch_state!(&self.state, |base| base
                .entity_id()
                .as_u64()));
            gpui_ios::set_paste_control(None);
        }
        if !focused {
            dispatch_state!(&self.state, |base| base
                .update(cx, |state, cx| commit_marked_text(state, window, cx)));
        }
        let theme = cx.theme().clone();
        let motion_id = dispatch_state!(&self.state, |base| gpui::ElementId::from((
            "input-motion",
            base.entity_id()
        )));
        let border = crate::motion::step(
            (motion_id.clone(), "border"),
            material::field_border(focused, cx),
            window,
            cx,
        );
        let lift = crate::motion::step(
            (motion_id.clone(), "lift"),
            if focused { 1f32 } else { 0. },
            window,
            cx,
        );
        let preedit_caret =
            dispatch_state!(&self.state, |base| preedit_caret(base.read(cx))).filter(|_| focused);
        let preedit_caret_shown = preedit_caret.filter(|offset| {
            window
                .use_keyed_state(
                    (motion_id.clone(), format!("preedit-caret-{offset}")),
                    cx,
                    |_, _| CaretBlink::new(),
                )
                .update(cx, |blink, cx| blink.draw(cx))
        });
        let ink = crate::motion::step(
            (motion_id, "ink"),
            if self.disabled { 0.5 } else { 1. },
            window,
            cx,
        );
        let ink = |color: gpui::Hsla| gpui::Hsla {
            a: color.a * if self.disabled { ink / 0.5 } else { ink },
            ..color
        };
        let foreground = ink(self.style.text.color.unwrap_or(theme.foreground));
        let muted_foreground = ink(theme.muted_foreground);
        dispatch_state!(&self.state, |base| base.update(cx, |state, cx| {
            state.set_editor_style(gpui_base::input::InputEditorStyle {
                foreground,
                muted_foreground,
                background: theme.background,
                border: theme.border,
                selection: theme.selection,
                caret: if preedit_caret.is_some() {
                    theme.foreground.alpha(IMPERCEPTIBLE)
                } else {
                    theme.foreground
                },
                highlight_styles: theme.highlight_theme.clone(),
                ..Default::default()
            });
            state.set_editor_paddings(if multi_line {
                Edges {
                    left: px(MULTI_LINE_PADDING_X),
                    right: px(MULTI_LINE_PADDING_X),
                    top: px(MULTI_LINE_PADDING_Y),
                    bottom: px(MULTI_LINE_PADDING_Y),
                }
            } else {
                Edges::default()
            });
            state.set_disabled(self.disabled, cx);
            state.set_text_align(self.style.text.text_align.unwrap_or(TextAlign::Left), cx);
        }));
        let placeholder = dispatch_state!(&self.state, |base| base
            .read(cx)
            .presentation()
            .placeholder()
            .clone());
        let aria_label = self
            .aria_label
            .or_else(|| (!placeholder.is_empty()).then_some(placeholder));
        let touch_selection = if focused {
            render_touch_selection(&self.state, window, cx)
        } else {
            Vec::new()
        };
        dispatch_state!(&self.state, |base| {
            let editor = if multi_line {
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .min_w_0()
                    .child(
                        div()
                            .relative()
                            .grow_min()
                            .child(base.editor_element(self.tokens.clone())),
                    )
                    .into_any_element()
            } else {
                base.editor_element(self.tokens.clone())
            };
            let input_entity = base.clone();
            let focus = base.read(cx).focus_handle(cx);
            let menu_focus = focus.clone();
            let menu_state = base.clone();
            let paste_state = base.clone();
            let disabled = self.disabled;
            kids!(
                InputBase::new(("input", base.entity_id()))
                    .on_action(move |paste: &BrowserPaste, window, cx| {
                        paste_state.update(cx, |state, cx| {
                            gpui::EntityInputHandler::paste(state, paste.0.clone(), window, cx)
                        })
                    })
                    .on_action(move |action: &InputMenu, window, cx| match action {
                        InputMenu::Cut => {
                            menu_focus.dispatch_action(&gpui_base::input::Cut, window, cx)
                        }
                        InputMenu::Copy => menu_focus.dispatch_action(&Copy, window, cx),
                        InputMenu::Paste => menu_focus.dispatch_action(&Paste, window, cx),
                        InputMenu::SelectAll => menu_focus.dispatch_action(&SelectAll, window, cx),
                    })
                    .focused(focused)
                    .disabled(self.disabled)
                    .when(disabled, |this| {
                        this.capture_any_mouse_down(|_, window, _| window.prevent_default())
                    })
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .when_some(aria_label.clone(), |this, label| {
                        this.accessibility_label(label)
                    })
                    .map(|field| material::raised(field).see_through())
                    .relative()
                    .flex()
                    .size_full()
                    .items_center()
                    .text_token(&theme.tokens.typography.sm)
                    .rounded(material::radius_input(cx))
                    .when(!multi_line, |this| {
                        this.h(px(material::input_height(compact))).px(px(10.))
                    })
                    .when(multi_line, |this| {
                        this.h_auto()
                            .when_some(self.height, |this, height| this.h(height))
                    })
                    .when(self.appearance, |this| {
                        this.bg(theme.background)
                            .border_1()
                            .border_color(border)
                            .when(lift > 0., |this| {
                                this.shadow(vec![material::field_lift(lift, cx)])
                            })
                    })
                    .refine_style(&self.style)
                    .text_color(foreground),
                editor,
                gpui::canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal).id,
                    move |bounds, hitbox, window, cx| {
                        let scrolled = input_entity.clone();
                        crate::scroll::watch(
                            hitbox,
                            move |cx| scrolled.read(cx).scroll_offset(),
                            window,
                        );
                        if cfg!(target_family = "wasm") && !disabled {
                            let focus = focus.clone();
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
                                if phase.bubble()
                                    && hitbox.is_hovered(window)
                                    && focus.is_focused(window)
                                {
                                    window.request_virtual_keyboard();
                                }
                            });
                        }
                        window.on_mouse_event(move |event: &LongPressEvent, phase, window, _| {
                            if phase.bubble()
                                && event.phase == TouchPhase::Started
                                && !window.default_prevented()
                                && hitbox.is_hovered(window)
                                && !disabled
                            {
                                crate::haptics::long_press();
                            }
                        });
                        if let Some(offset) = preedit_caret_shown
                            && window.is_window_active()
                        {
                            paint_preedit_caret(
                                input_entity.read(cx),
                                offset,
                                theme.foreground,
                                window,
                            );
                        }
                        let bounds = input_entity.read(cx).text_bounds().unwrap_or(bounds);
                        window.handle_input(
                            &focus,
                            input_configuration::ConfiguredInput::new(bounds, input_entity.clone()),
                            cx,
                        );
                    },
                )
                .absolute()
                .size_full(),
                ..touch_selection
            )
            .context_menu(move |menu, _, cx| {
                if disabled {
                    return menu;
                }
                let (capabilities, has_text) = {
                    let base = menu_state.read(cx);
                    (base.context_menu_capabilities(), base.text().len() > 0)
                };
                let editable = capabilities.is_editable();
                let copyable = capabilities.is_copyable();
                let has_selection = capabilities.has_selection();
                menu.menu_with_enable(
                    ts!("cut"),
                    InputMenu::Cut,
                    editable && copyable && has_selection,
                )
                .menu_with_enable(ts!("copy"), InputMenu::Copy, copyable && has_selection)
                .when(!cfg!(target_family = "wasm"), |menu| {
                    menu.menu_with_enable(ts!("paste"), InputMenu::Paste, editable)
                })
                .separator()
                .menu_with_enable(
                    ts!("select_all"),
                    InputMenu::SelectAll,
                    has_text,
                )
            })
            .into_any_element()
        })
    }
}

#[derive(IntoElement)]
pub struct Textarea {
    input: Input,
}
impl Textarea {
    pub fn new(state: &Entity<TextareaState>) -> Self {
        Self {
            input: Input::from_textarea(state),
        }
    }
    crate::builders!(delegate input => pub appearance(value: bool), pub disabled(value: bool),
        pub aria_label(label: impl Into<SharedString>), pub placeholder(placeholder: impl Into<SharedString>));
    pub fn h(mut self, value: impl Into<DefiniteLength>) -> Self {
        self.input.height = Some(value.into());
        self
    }

    pub fn token<R: IntoElement>(
        mut self,
        render: impl Fn(&gpui_base::input::InlineTokenContext, &mut Window, &mut App) -> R + 'static,
    ) -> Self {
        self.input.tokens.render = Some(std::rc::Rc::new(move |token, window, cx| {
            render(token, window, cx).into_any_element()
        }));
        self
    }

    pub fn on_token_click(
        mut self,
        listener: impl Fn(&gpui_base::input::InlineTokenClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.input.tokens.click = Some(std::rc::Rc::new(listener));
        self
    }
}
impl Styled for Textarea {
    fn style(&mut self) -> &mut StyleRefinement {
        self.input.style()
    }
}
impl RenderOnce for Textarea {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.input
    }
}

#[derive(IntoElement)]
pub struct NumberInput {
    state: Entity<InputState>,
    accessibility_label: Option<SharedString>,
}

impl NumberInput {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            accessibility_label: None,
        }
    }
    crate::builders!(into into => pub accessibility_label(impl Into<SharedString>));
}

impl RenderOnce for NumberInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        let border = crate::motion::step(
            gpui::ElementId::from(("number-input-border", self.state.entity_id())),
            material::field_border(focused, cx),
            window,
            cx,
        );
        let lift = crate::motion::step(
            gpui::ElementId::from(("number-input-lift", self.state.entity_id())),
            if focused { 1f32 } else { 0. },
            window,
            cx,
        );
        let field = gpui_base::NumberInput::new(&self.state)
            .when_some(self.accessibility_label, |this, label| {
                this.accessibility_label(label)
            })
            .controls_right()
            .w(px(material::NUMBER_INPUT_WIDTH))
            .h(px(material::input_height(compact)))
            .rounded(material::radius_input(cx))
            .bg(cx.theme().background)
            .border_1()
            .border_color(border)
            .when(lift > 0., |this| {
                this.shadow(vec![material::field_lift(lift, cx)])
            })
            .input(Input::new(&self.state).appearance(false).h_full())
            .increment_button(|button| {
                button
                    .w_4()
                    .items_center()
                    .justify_center()
                    .child(crate::icon::Icon::new(crate::icon::IconName::ChevronUp).size_3())
            })
            .decrement_button(|button| {
                button
                    .w_4()
                    .items_center()
                    .justify_center()
                    .child(crate::icon::Icon::new(crate::icon::IconName::ChevronDown).size_3())
            });
        material::raised(field).see_through()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, Context, EntityInputHandler as _, Render, TestAppContext};
    use std::{cell::Cell, rc::Rc};

    struct Field(Entity<TextareaState>, bool);
    impl Render for Field {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Textarea::new(&self.0).disabled(self.1)
        }
    }

    #[gpui::test]
    fn blur_or_disable_commits_preedit_before_the_native_handler_is_removed(
        cx: &mut TestAppContext,
    ) {
        cx.update(crate::test_client::init);
        for disable in [false, true] {
            let (field, cx) = cx.add_window_view(|window, cx| {
                Field(cx.new(|cx| TextareaState::new(window, cx)), false)
            });
            let input = field.read_with(cx, |field, _| field.0.clone());
            let committed = Rc::new(Cell::new(false));
            let observed = committed.clone();
            let _subscription = cx.update(|_, cx| {
                cx.subscribe(&input, move |_, event, _| {
                    if matches!(event, InputEvent::Change) {
                        observed.set(true);
                    }
                })
            });
            cx.update(|window, cx| {
                input.update(cx, |state, cx| {
                    state.focus(window, cx);
                    state.replace_and_mark_text_in_range(None, "你好", Some(0..0), window, cx);
                });
                window.draw(cx).clear(cx);
                if disable {
                    field.update(cx, |field, cx| {
                        field.1 = true;
                        cx.notify();
                    });
                } else {
                    window.blur(cx);
                }
                window.draw(cx).clear(cx);
            });
            assert!(
                committed.get(),
                "leaving the editable field must publish the completed draft (disable={disable})"
            );
            cx.update(|window, cx| {
                field.update(cx, |field, cx| {
                    field.1 = false;
                    cx.notify();
                });
                window.draw(cx).clear(cx);
                input.update(cx, |state, cx| {
                    assert_eq!(state.marked_text_range(window, cx), None);
                    assert_eq!(state.selected_range(), 0..0);
                    state.focus(window, cx);
                });
                window.draw(cx).clear(cx);
            });
            cx.simulate_input("!");
            assert_eq!(input.read_with(cx, |state, _| state.value()), "!你好");
        }
    }

    #[gpui::test]
    fn tapping_inside_preedit_draws_the_caret_where_the_tap_put_it(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let (field, cx) = cx.add_window_view(|window, cx| {
            Field(cx.new(|cx| TextareaState::new(window, cx)), false)
        });
        let input = field.read_with(cx, |field, _| field.0.clone());
        cx.update(|window, cx| {
            window.activate_window();
            input.update(cx, |state, cx| {
                state.focus(window, cx);
                state.replace_and_mark_text_in_range(None, "nihao", Some(5..5), window, cx);
            });
            window.draw(cx).clear(cx);
        });
        let at = |cx: &mut gpui::VisualTestContext, offset: usize| {
            input.read_with(cx, |state, _| {
                state.range_to_bounds(&(offset..offset)).unwrap().center()
            })
        };
        let assert_caret_at = |cx: &mut gpui::VisualTestContext, expected: gpui::Point<Pixels>| {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let color = cx.theme().foreground.into();
                let carets = window
                    .painted_quads()
                    .into_iter()
                    .filter(|quad| quad.background == color)
                    .map(|quad| quad.bounds)
                    .collect::<Vec<_>>();
                let [caret] = carets[..] else {
                    panic!("one caret is drawn: {carets:?}");
                };
                let off = (caret.center().x - expected.scale(window.scale_factor()).x).as_f32();
                assert!(
                    off.abs() <= caret.size.width.as_f32(),
                    "{caret:?} is not at {expected:?}"
                );
            });
        };
        let tapped = at(cx, 2);
        cx.simulate_click(tapped, gpui::Modifiers::default());
        assert_caret_at(cx, tapped);
        let end = at(cx, 5);
        cx.simulate_click(end, gpui::Modifiers::default());
        assert_caret_at(cx, end);
    }
}
