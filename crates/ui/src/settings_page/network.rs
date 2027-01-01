use super::*;
use crate::settings_rows::{footnote, reset_action, row_labels, settings_group};
use tcode_core::settings::proxy_endpoint;

crate::tr_scope!("settings.network.");

pub(super) enum ConnectionTest {
    Idle,
    Running { _task: crate::session::Task<()> },
    Finished(Result<(), String>),
}

impl SettingsPage {
    fn test_update_connection(&mut self, cx: &mut ModelCx<Self>) {
        let query = self
            .store
            .update(cx, |store, cx| store.test_update_connection(cx));
        self.proxy_test = ConnectionTest::Running {
            _task: cx.spawn(async move |this, cx| {
                let result = query.await;
                let _ = this.update(cx, |this, cx| {
                    this.proxy_test = ConnectionTest::Finished(result);
                    cx.changed();
                });
            }),
        };
        cx.changed();
    }

    pub(super) fn apply_proxy(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let value = self.network_proxy_input.state.read(cx).value();
        if let Ok(proxy) = proxy_endpoint(Some(&value))
            && proxy.as_deref() != self.store.read(cx).settings_ref().network_proxy()
        {
            self.network_proxy_input
                .push(proxy.clone().unwrap_or_default(), window, cx);
            self.patch(SettingsPatch::NetworkProxy(proxy), cx);
        }
    }

    pub(super) fn render_network(&self, cx: &mut ModelCx<Self>) -> crate::scene::Block {
        let compact = self.window_state.read(cx).compact;
        let current = self.store.read(cx).settings_ref().network_proxy();
        let input = &self.network_proxy_input.state;
        let value = input.read(cx).value();
        let draft = proxy_endpoint(Some(&value));
        let saved = draft
            .as_ref()
            .is_ok_and(|proxy| proxy.as_deref() == current);
        let running = matches!(self.proxy_test, ConnectionTest::Running { .. });
        let message = if saved {
            match &self.proxy_test {
                ConnectionTest::Idle => t!("description_test"),
                ConnectionTest::Running { .. } => t!("testing"),
                ConnectionTest::Finished(Ok(())) => t!("success"),
                ConnectionTest::Finished(Err(error)) => t!("failure", error = error.clone()),
            }
        } else {
            t!("apply_first")
        };
        let check = self.labeled_row(
            "network-check",
            (t!("updates"), message),
            None,
            None,
            |row, _| {
                Button::new_dbg("network-test-connection")
                    .outline_sm()
                    .touch_in_row(row.compact())
                    .disabled(!saved || running)
                    .loading(running)
                    .label(t!("test"))
                    .on_activate(cx.handler(|this, _, _, cx| {
                        this.test_update_connection(cx);
                    }))
                    .widget()
            },
            cx,
        );
        let reset = reset_action(
            "reset-network-proxy",
            current.is_some() || !value.is_empty(),
            cx.handler(|this, _, window, cx| {
                this.network_proxy_input.push(String::new(), window, cx);
                this.apply_proxy(window, cx);
            }),
        );
        let row = crate::material::group_row_stacked(cx)
            .test_id(|| "settings-network-proxy-row".into())
            .child(row_labels(
                t!("address"),
                Some(t!("description").into()),
                reset,
                compact,
                cx,
            ))
            .child(
                hstack()
                    .fill_width()
                    .gap(8.0)
                    .child(
                        block()
                            .grow_min()
                            .child(Input::new(input).placeholder("http://127.0.0.1:7890")),
                    )
                    .child(
                        Button::new("apply-network-proxy")
                            .primary()
                            .label(t!("apply"))
                            .disabled(saved || draft.is_err())
                            .on_activate(
                                cx.handler(|this, _, window, cx| this.apply_proxy(window, cx)),
                            ),
                    ),
            )
            .when(draft.is_err(), |row| {
                row.child(
                    block()
                        .text_secondary(compact, cx)
                        .ink(cx.theme().danger_foreground)
                        .child(t!("invalid")),
                )
            });
        vstack()
            .child(settings_group(t!("proxy"), vec![row.widget(), check], cx))
            .child(footnote(t!("scope"), compact, cx))
    }
}
