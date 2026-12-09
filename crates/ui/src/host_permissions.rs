use crate::ui_prelude::*;
use gpui::{Subscription, Task};
use tcode_core::permissions::ComputerUsePermissions;

use crate::store::WorkspaceStore;

pub(crate) struct HostPermissions {
    store: Entity<WorkspaceStore>,
    result: Option<Result<ComputerUsePermissions, String>>,
    request: Option<Task<()>>,
    connected: bool,
    motion: crate::motion::owned::Owned,
    _connection: Subscription,
}

impl HostPermissions {
    pub(crate) fn new(store: Entity<WorkspaceStore>, cx: &mut Context<Self>) -> Self {
        let connected = store.read(cx).connection_state().is_connected();
        let connection = cx.observe(&store, |this, store, cx| {
            let connected = store.read(cx).connection_state().is_connected();
            if this.connected != connected {
                this.connected = connected;
                this.request = None;
                this.result = None;
                if connected {
                    this.refresh(cx);
                }
                cx.notify();
            }
        });
        let mut panel = Self {
            store,
            result: None,
            request: None,
            connected,
            motion: Default::default(),
            _connection: connection,
        };
        panel.refresh(cx);
        panel
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.connected || self.request.is_some() {
            return;
        }
        self.result = None;
        let task = self
            .store
            .update(cx, |store, cx| store.computer_use_permissions(cx));
        self.request = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.result = Some(result);
                this.request = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for HostPermissions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let status = crate::motion::cross_fade(
            "host-permissions-status",
            (self.result.clone(), self.connected),
            window,
            cx,
            |(result, connected), _, cx| {
                let mut body = v_flex().w_full().gap_sm(cx).items_start();
                match result {
                    Some(Ok(ComputerUsePermissions::MacOs(status))) => {
                        for (name, granted) in [
                            ("permissions.accessibility.name", status.accessibility),
                            ("permissions.screen_recording.name", status.screen_recording),
                        ] {
                            let (label, bg, fg) = if granted {
                                (
                                    "permissions.granted",
                                    cx.theme().success,
                                    cx.theme().success_foreground,
                                )
                            } else {
                                (
                                    "permissions.missing",
                                    cx.theme().warning,
                                    cx.theme().warning_foreground,
                                )
                            };
                            body = body.child(kids!(
                                h_flex().w_full().gap_3().items_center(),
                                div().grow_min().child(fade_text(tr!(name))),
                                crate::material::semantic_chip(
                                    tr!(label),
                                    bg.opacity(0.12),
                                    fg,
                                    cx,
                                )
                            ));
                        }
                        if let Some(host) = self.store.read(cx).remote_host_name() {
                            body = body.child(crate::typography::secondary(
                                tr!("permissions.manage_on_host", host = host),
                                compact,
                                cx,
                            ));
                        }
                        body = body.child(crate::typography::secondary(
                            tr!("permissions.restart_on_host"),
                            compact,
                            cx,
                        ));
                    }
                    Some(Ok(ComputerUsePermissions::NotRequired)) => {
                        body = body.child(tr!("permissions.not_required"));
                    }
                    Some(Ok(ComputerUsePermissions::Unsupported)) => {
                        body = body.child(tr!("permissions.host_unsupported"));
                    }
                    Some(Err(error)) => {
                        body = kids!(
                            body,
                            div()
                                .text_color(cx.theme().danger_foreground)
                                .child(tr!("permissions.check_failed")),
                            crate::typography::secondary(error.clone(), compact, cx)
                        );
                    }
                    None => {
                        body = body.child(tr!(if *connected {
                            "permissions.checking"
                        } else {
                            "permissions.disconnected"
                        }));
                    }
                }
                body.into_any_element()
            },
        );
        let button = Button::new("host-permissions-recheck")
            .outline_sm()
            .label(tr!("permissions.recheck"))
            .disabled(!self.connected || self.request.is_some())
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
            .w_full();
        let flip = crate::settings_rows::flip_row(&self.motion, "host-permissions", compact);
        let row = kids!(
            crate::material::group_row_stacked(cx).text_body(compact, cx),
            status,
            flip.stretch(button, cx)
        );
        crate::material::group(cx).child(flip.render(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_client::ScriptedHost;
    use gpui::TestAppContext;
    use tcode_client::ConnectionState;
    use tcode_protocol::{ClientPayload, ProtocolError, Query, QueryResponse, Subscription, Topic};

    #[gpui::test]
    fn host_grants_refresh_and_never_survive_disconnect_or_failed_recheck(cx: &mut TestAppContext) {
        let host = ScriptedHost::remote("permission-host", "Agent Mac", cx);
        let baseline = || {
            host.seed_index(vec![], vec![]);
            host.seed_settings(Default::default());
        };
        baseline();
        cx.run_until_parked();
        cx.run_until_parked();
        let panel = cx.new(|cx| HostPermissions::new(host.store.clone(), cx));
        cx.run_until_parked();
        let next_query = || {
            host.queries()
                .into_iter()
                .map(|(id, q)| {
                    assert_eq!(q, Query::ComputerUsePermissions);
                    id
                })
                .next()
                .expect("expected host permission query")
        };
        let reply = |id, result| host.reply_query(id, result);
        let id = next_query();
        reply(
            id,
            Ok(QueryResponse::ComputerUsePermissions(
                ComputerUsePermissions::MacOs(tcode_core::permissions::PermissionStatus {
                    accessibility: true,
                    screen_recording: false,
                }),
            )),
        );
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert_eq!(
                panel.result,
                Some(Ok(ComputerUsePermissions::MacOs(
                    tcode_core::permissions::PermissionStatus {
                        accessibility: true,
                        screen_recording: false,
                    }
                )))
            )
        });
        panel.update(cx, |panel, cx| panel.refresh(cx));
        cx.run_until_parked();
        let stale_id = next_query();
        host.link
            .set_connection_state(ConnectionState::Reconnecting {
                attempt: 1,
                reason: None,
            });
        cx.run_until_parked();
        reply(
            stale_id,
            Ok(QueryResponse::ComputerUsePermissions(
                ComputerUsePermissions::NotRequired,
            )),
        );
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert!(
                panel.result.is_none(),
                "late success must not overwrite disconnection"
            );
        });
        host.link
            .set_connection_state(ConnectionState::Connected { path: None });
        cx.run_until_parked();
        let scope_request = host.drain_outgoing().into_iter().find_map(|msg| {
            matches!(
                msg.payload,
                ClientPayload::Subscribe(Subscription {
                    topic: Topic::Scope,
                    ..
                })
            )
            .then_some(msg.id)
        });
        crate::store::tests::seed_full_scope_reply(
            &host.store,
            &host.incoming,
            scope_request.expect("reconnected Scope subscription"),
            Vec::new(),
            cx,
        );
        baseline();
        cx.run_until_parked();
        cx.run_until_parked();
        cx.run_until_parked();
        reply(
            next_query(),
            Ok(QueryResponse::ComputerUsePermissions(
                ComputerUsePermissions::NotRequired,
            )),
        );
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.result, Some(Ok(ComputerUsePermissions::NotRequired)))
        });
        panel.update(cx, |panel, cx| panel.refresh(cx));
        cx.run_until_parked();
        reply(
            next_query(),
            Err(ProtocolError::new("unsupported", "old host")),
        );
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.result, Some(Err("old host".into())))
        });
    }
}
