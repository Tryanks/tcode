use super::*;
use crate::ContextSpawnExt as _;
use crate::settings_rows::{footnote, reset_action, row_labels, select_menu, settings_group};
use tcode_protocol::{Command, ProtocolError, TerminalShells};

crate::tr_scope!("settings.terminal.");

pub(super) struct TerminalSection {
    pub(super) input: SettingsInput,
    pub(super) shells: Option<Result<TerminalShells, String>>,
    loading: bool,
    saving: bool,
    error: Option<ProtocolError>,
    _subscription: Subscription,
}

impl TerminalSection {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsPage>) -> Self {
        let state = cx.new(|cx| InputState::new(window, cx));
        let subscription =
            cx.subscribe_in(&state, window, |page, _, event, window, cx| match event {
                InputEvent::Change => {
                    page.terminal.error = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => page.apply_shell(window, cx),
                _ => {}
            });
        Self {
            input: SettingsInput::new(state),
            shells: None,
            loading: false,
            saving: false,
            error: None,
            _subscription: subscription,
        }
    }

    pub(super) fn hydrate(&mut self, saved: String, window: &mut Window, cx: &mut App) {
        let value = self.input.state.read(cx).value();
        if value == saved {
            self.input.pushed = saved;
        } else if value == self.input.pushed {
            self.input.push(saved, window, cx);
        }
    }
}

impl SettingsPage {
    fn apply_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let value = self.terminal.input.state.read(cx).value().trim().to_owned();
        let shell = (!value.is_empty()).then(|| value.clone());
        if self.terminal.saving
            || !store.can_manage_host()
            || !store.settings_hydrated()
            || !store.host_takes(tcode_protocol::BuildVersion::takes_terminal_shell)
            || store.settings_ref().terminal_shell == shell
        {
            return;
        }
        let save = self.store.update(cx, |store, cx| {
            store.command(
                Command::PatchSettings {
                    patch: SettingsPatch::TerminalShell(shell),
                },
                cx,
            )
        });
        self.terminal.saving = true;
        self.terminal.error = None;
        cx.spawn_in_then(window, save, move |page, result, window, cx| {
            page.terminal.saving = false;
            match result {
                Ok(_) => page.terminal.input.push(value, window, cx),
                Err(error) => page.terminal.error = Some(error),
            }
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn render_terminal(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let ready =
            self.store.read(cx).can_manage_host() && self.store.read(cx).settings_hydrated();
        if ready && self.terminal.shells.is_none() && !self.terminal.loading {
            let query = self.store.update(cx, |store, cx| store.terminal_shells(cx));
            self.terminal.loading = true;
            cx.spawn_then(query, |page, result, cx| {
                page.terminal.shells = Some(result);
                page.terminal.loading = false;
                cx.notify();
            });
        }
        let compact = self.window_state.read(cx).compact;
        let saved = self
            .store
            .read(cx)
            .settings_ref()
            .terminal_shell
            .as_deref()
            .unwrap_or_default();
        let state = &self.terminal.input.state;
        let draft = state.read(cx).value();
        let disabled = !ready || self.terminal.saving;
        let reset = reset_action(
            "reset-terminal-shell",
            !disabled && (!saved.is_empty() || !draft.is_empty()),
            cx.listener(|page, _, window, cx| {
                page.terminal
                    .input
                    .state
                    .update(cx, |input, cx| input.set_value("", window, cx));
                page.apply_shell(window, cx);
            }),
        );
        let detected = self
            .terminal
            .shells
            .as_ref()
            .and_then(|result| result.as_ref().ok());
        let placeholder = match detected {
            Some(shells) if !compact => t!("detected", shell = shells.automatic.clone()),
            _ => t!("automatic"),
        };
        let mut controls = h_flex().w_full().gap_2().child(
            div().grow_min().child(
                Input::new(state)
                    .aria_label(t!("path"))
                    .placeholder(placeholder)
                    .disabled(disabled),
            ),
        );
        if let Some(shells) = detected {
            let mut options = vec![SelectRowOption {
                value: String::new(),
                id: "terminal-shell-auto".into(),
                label: t!("automatic").into(),
                description: Some(shells.automatic.clone().into()),
                selected: draft.trim().is_empty(),
            }];
            options.extend(shells.choices.iter().enumerate().map(|(index, line)| {
                SelectRowOption {
                    value: line.clone(),
                    id: ss!("terminal-shell-{index}"),
                    label: line.clone().into(),
                    description: None,
                    selected: draft.trim() == line,
                }
            }));
            let state = state.clone();
            let picker = select_menu(
                Button::new_dbg("terminal-shell-picker")
                    .outline()
                    .square()
                    .touch(compact)
                    .icon_aria_tip(IconName::ChevronDown, t!("choose"))
                    .disabled(disabled),
                "terminal-shell-popover",
                "terminal-shell-options",
                220.,
                t!("choose").into(),
                options,
                compact,
                move |value, window, cx| {
                    state.update(cx, |input, cx| input.set_value(value, window, cx));
                },
                cx,
            );
            controls = controls.child(picker.bottom_sheet_if(compact, t!("choose")));
        }
        controls = controls.child(
            Button::new_dbg("apply-terminal-shell")
                .primary()
                .touch(compact)
                .label(t!("apply"))
                .loading(self.terminal.saving)
                .disabled(disabled || draft.trim() == saved)
                .on_click(cx.listener(|page, _, window, cx| page.apply_shell(window, cx))),
        );
        let mut row = crate::material::group_row_stacked(cx)
            .dbg("settings-terminal-shell-row")
            .child(row_labels(
                t!("path"),
                Some(t!("description").into()),
                reset,
                compact,
                cx,
            ))
            .child(controls);
        if let Some(error) = &self.terminal.error {
            let message = match error.code.as_str() {
                "invalid_shell" => t!("invalid"),
                _ => t!("failure", error = error.message.clone()),
            };
            row = row.child(
                div()
                    .text_secondary(compact, cx)
                    .text_color(cx.theme().danger_foreground)
                    .child(message),
            );
        } else if compact
            && draft.trim().is_empty()
            && let Some(shells) = detected
        {
            row = row.child(crate::typography::secondary(
                shells.automatic.clone(),
                compact,
                cx,
            ));
        } else if let Some(Err(error)) = &self.terminal.shells {
            row = row.child(crate::typography::secondary(
                t!("unavailable", error = error.clone()),
                compact,
                cx,
            ));
        }
        v_flex()
            .child(settings_group(
                t!("section"),
                vec![row.into_any_element()],
                cx,
            ))
            .child(footnote(t!("scope"), compact, cx))
    }
}
