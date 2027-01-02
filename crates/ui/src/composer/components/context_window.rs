use super::super::*;
use crate::overlay::DialogActions;
use crate::store::ComposerState;

use agent::context_window;

pub(in super::super) struct ContextWindowDialog {
    store: Model<WorkspaceStore>,
    session_id: Option<String>,
    custom: Model<InputState>,
    invalid: bool,
    _custom_events: Subscription,
}

impl ContextWindowDialog {
    fn new(
        store: Model<WorkspaceStore>,
        session_id: Option<String>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let (min, max) = custom_range(&store, session_id.as_deref(), cx);
        let placeholder = range_text(false, min, max);
        let custom = cx.model(|cx| InputState::new(window, cx).placeholder(placeholder));
        let custom_events =
            cx.subscribe_in(&custom, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.apply_custom(window, cx),
                InputEvent::Change => {
                    this.invalid = false;
                    cx.changed();
                }
                _ => {}
            });
        Self {
            store,
            session_id,
            custom,
            invalid: false,
            _custom_events: custom_events,
        }
    }

    fn apply_custom(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let value = self.custom.read(cx).value().to_string();
        let (min, max) = custom_range(&self.store, self.session_id.as_deref(), cx);
        let id = self
            .store
            .read(cx)
            .composer_state_for(self.session_id.as_deref(), cx);
        let Some((id, ..)) = context_window_descriptor(&id) else {
            return;
        };
        match context_window::parse_tokens(&serde_json::Value::String(value)).filter(|tokens| {
            min.is_none_or(|min| *tokens >= min) && max.is_none_or(|max| *tokens <= max)
        }) {
            Some(tokens) => {
                let session_id = self.session_id.clone().unwrap_or_default();
                self.store.update(cx, |store, _cx| {
                    store.set_active_option_for(session_id, id, Some(serde_json::json!(tokens)));
                });
                window.close_dialog(cx);
            }
            None => {
                self.invalid = true;
                cx.changed();
            }
        }
    }
}

impl Component for ContextWindowDialog {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let composer = self
            .store
            .read(cx)
            .composer_state_for(self.session_id.as_deref(), cx);
        let Some((id, options, default_value)) = context_window_descriptor(&composer) else {
            return crate::empty();
        };
        let states = OptionStates::of(&composer);
        let running = states.running(&id);
        let requested = states.pending(&id);
        let selected = running.and_then(context_window::parse_tokens);
        let pending = requested.and_then(context_window::parse_tokens);
        let note = states.unconfirmed_note(&id);
        let tokens_of = |value: &str| context_window::parse_tokens(&serde_json::json!(value));
        let names = |value: Option<&serde_json::Value>, option: &str| {
            value.is_some_and(|value| {
                value.as_str() == Some(option)
                    || tokens_of(option)
                        .is_some_and(|tokens| context_window::parse_tokens(value) == Some(tokens))
            })
        };
        let is_custom = |tokens: Option<u64>| {
            tokens.is_some_and(|tokens| {
                !options
                    .iter()
                    .any(|option| tokens_of(&option.value) == Some(tokens))
            })
        };
        let custom_selected = is_custom(selected);
        let pending_suffix = format!(" · {}", tr!("permission.pending"));
        let compact = crate::window_seam::window_is_compact(window, cx);
        let invalid = crate::motion::shown_if("context-window-invalid", self.invalid, window, cx);
        let primary = cx.theme().primary;
        let default_suffix = tr_s!("composer.option_default");

        let row = |id: smol_str::SmolStr, label: String, checked: bool, cx: &ClientUi| {
            kids!(crate::material::menu_item_frame(compact, crate::material::ItemFill::Hover, cx)
                .id(id)
                .fill_width()
                .items_center()
                .pointer()
                .text_body(compact, cx), fade_flex(label), if checked => Icon::new(IconName::Check).ink(primary))
        };

        let mut list = vstack().fill_width().gap(2.0);
        if let Some(note) = note {
            list = list.child(
                block()
                    .pad_x(8.0)
                    .pad_bottom(4.0)
                    .text_secondary(compact, cx)
                    .child(note),
            );
        }
        for (index, option) in options.iter().enumerate() {
            let mut label = option.label.clone();
            if default_value.as_deref() == Some(option.value.as_str()) {
                label.push_str(&default_suffix);
            }
            if names(requested, &option.value) {
                label.push_str(&pending_suffix);
            }
            let checked = names(running, &option.value);
            let store = self.store.clone();
            let session_id = self.session_id.clone().unwrap_or_default();
            let value = option.value.clone();
            let id = id.clone();
            list = list.child(
                row(format!("context-window-{index}").into(), label, checked, cx).on_activate(
                    move |_, window, cx| {
                        let value = value.clone();
                        store.update(cx, |store, _cx| {
                            store.set_active_option_for(
                                session_id.clone(),
                                id.clone(),
                                Some(serde_json::Value::String(value)),
                            );
                        });
                        window.close_dialog(cx);
                    },
                ),
            );
        }
        let mut custom_label = tr_s!("composer.context_window_custom");
        if let Some(selected) = selected.filter(|_| custom_selected) {
            custom_label.push_str(&format!(" ({})", context_window::format(selected)));
        }
        if let Some(pending) = pending.filter(|_| is_custom(pending)) {
            custom_label.push_str(&format!(
                " · {} {}",
                context_window::format(pending),
                tr!("permission.pending")
            ));
        }
        let custom = self.custom.clone();
        kids!(
            list,
            row(
                "context-window-custom".into(),
                custom_label,
                custom_selected,
                cx,
            )
            .on_activate(move |_, window, cx| {
                custom.update(cx, |state, cx| state.focus(window, cx));
            }),
            kids!(
                vstack().pad_x(8.0).pad_top(4.0),
                Input::new(&self.custom),
                ..invalid.map(|shown| {
                    shown.fold(
                        block()
                            .pad_top(4.0)
                            .text_secondary(compact, cx)
                            .ink(cx.theme().danger_foreground)
                            .child({
                                let (min, max) =
                                    custom_range(&self.store, self.session_id.as_deref(), cx);
                                range_text(true, min, max)
                            }),
                    )
                })
            )
        )
        .widget()
    }
}

pub(in super::super) fn context_window_descriptor(
    composer: &ComposerState,
) -> Option<(String, Vec<agent::SelectOption>, Option<String>)> {
    match context_window::descriptor(&composer.active_option_descriptors)? {
        OptionDescriptor::Select {
            id,
            options,
            default_value,
            ..
        } => Some((id.clone(), options.clone(), default_value.clone())),
        OptionDescriptor::Boolean { .. } => None,
    }
}

fn custom_range(
    store: &Model<WorkspaceStore>,
    session_id: Option<&str>,
    cx: &ClientUi,
) -> (Option<u64>, Option<u64>) {
    let composer = store.read(cx).composer_state_for(session_id, cx);
    let descriptors = &composer.active_option_descriptors;
    let min = match context_window::descriptor(descriptors) {
        Some(OptionDescriptor::Select { minimum, .. }) => *minimum,
        _ => None,
    };
    (min, context_window::largest(descriptors))
}

fn range_text(invalid: bool, min: Option<u64>, max: Option<u64>) -> String {
    let (min, max) = (
        min.map(context_window::format),
        max.map(context_window::format),
    );
    match (invalid, min, max) {
        (false, Some(min), Some(max)) => {
            tr!(
                "composer.context_window_custom_placeholder",
                min = min,
                max = max
            )
        }
        (false, Some(min), None) => {
            tr!("composer.context_window_custom_placeholder_open", min = min)
        }
        (false, None, Some(max)) => {
            tr!(
                "composer.context_window_custom_placeholder_up_to",
                max = max
            )
        }
        (false, None, None) => tr!("composer.context_window_custom_placeholder_any"),
        (true, Some(min), Some(max)) => {
            tr!("composer.context_window_invalid", min = min, max = max)
        }
        (true, Some(min), None) => tr!("composer.context_window_invalid_open", min = min),
        (true, None, Some(max)) => tr!("composer.context_window_invalid_up_to", max = max),
        (true, None, None) => tr!("composer.context_window_invalid_any"),
    }
    .into_owned()
}

pub(in super::super) fn open(
    store: Model<WorkspaceStore>,
    session_id: Option<String>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let dialog = cx.model(|cx| ContextWindowDialog::new(store, session_id, window, cx));
    window.open_dialog(cx, move |builder, _, _| {
        let content = dialog.clone();
        builder
            .sheet()
            .title(tr_s!("composer.context_window_title"))
            .content(move |content_el, _, _| content_el.child(content.clone()))
            .footer(
                kids!(DialogActions::new(), Button::new("context-window-cancel")
                            .label(tr!("composer.cancel"))
                            .on_activate(|_, window, cx| window.close_dialog(cx)), Button::new("context-window-apply")
                            .primary()
                            .label(tr!("composer.context_window_apply"))
                            .on_activate(update_win_cb!(dialog => |dialog, window, cx| dialog.apply_custom(window, cx)))),
            )
    });
}
