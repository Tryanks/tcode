use super::*;
use crate::settings_rows::{footnote, reset_action, row_labels, settings_group};
use tcode_core::settings::proxy_endpoint;

crate::tr_scope!("settings.network.");

impl SettingsPage {
    pub(super) fn apply_proxy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.network_proxy_input.state.read(cx).value();
        if let Ok(proxy) = proxy_endpoint(Some(&value))
            && proxy.as_deref() != self.store.read(cx).settings_ref().network_proxy()
        {
            self.network_proxy_input
                .push(proxy.clone().unwrap_or_default(), window, cx);
            self.patch(SettingsPatch::NetworkProxy(proxy), cx);
        }
    }

    pub(super) fn render_network(&self, cx: &mut Context<Self>) -> gpui::Div {
        let compact = self.window_state.read(cx).compact;
        let current = self.store.read(cx).settings_ref().network_proxy();
        let input = &self.network_proxy_input.state;
        let value = input.read(cx).value();
        let draft = proxy_endpoint(Some(&value));
        let saved = draft
            .as_ref()
            .is_ok_and(|proxy| proxy.as_deref() == current);
        let status = self.store.read(cx).tcode_update_status();
        let message = if !saved {
            t!("apply_first")
        } else if status.checking {
            tr!("settings.about.checking")
        } else if !self.proxy_check_requested {
            t!("test")
        } else if let Some(error) = status.check_error {
            tr!("settings.about.check_failed", error = error)
        } else if status.update_available {
            tr!("settings.about.outdated")
        } else if status.checked_at.is_some() {
            tr!("settings.about.current")
        } else {
            tr!("settings.about.unchecked")
        };
        let check = self.labeled_row(
            "network-check",
            (t!("updates"), message),
            None,
            None,
            |row, _| {
                Button::new_dbg("network-check-updates")
                    .outline_sm()
                    .touch_in_row(row.compact())
                    .disabled(!saved || status.checking)
                    .loading(status.checking)
                    .label(tr!("settings.about.check"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.proxy_check_requested = true;
                        this.store.update(cx, |store, _| store.check_tcode_update());
                    }))
                    .into_any_element()
            },
            cx,
        );
        let reset = reset_action(
            "reset-network-proxy",
            current.is_some() || !value.is_empty(),
            cx.listener(|this, _, window, cx| {
                this.network_proxy_input.push(String::new(), window, cx);
                this.apply_proxy(window, cx);
            }),
        );
        let row = crate::material::group_row_stacked(cx)
            .debug_selector(|| "settings-network-proxy-row".into())
            .child(row_labels(
                t!("address"),
                Some(t!("description").into()),
                reset,
                compact,
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .grow_min()
                            .child(Input::new(input).placeholder("http://127.0.0.1:7890")),
                    )
                    .child(
                        Button::new("apply-network-proxy")
                            .primary()
                            .label(t!("apply"))
                            .disabled(saved || draft.is_err())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.apply_proxy(window, cx)),
                            ),
                    ),
            )
            .when(draft.is_err(), |row| {
                row.child(
                    div()
                        .text_secondary(compact, cx)
                        .text_color(cx.theme().danger_foreground)
                        .child(t!("invalid")),
                )
            });
        v_flex()
            .child(settings_group(
                t!("proxy"),
                vec![row.into_any_element(), check],
                cx,
            ))
            .child(footnote(t!("scope"), compact, cx))
    }
}
