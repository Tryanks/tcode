use crate::session::{Subscription, Task};
use crate::ui_prelude::*;
use tcode_core::permissions::{ComputerUsePermissions, PermissionGrant, PermissionKind};

use crate::store::WorkspaceStore;

pub(crate) struct HostPermissions {
    store: Model<WorkspaceStore>,
    result: Option<Result<ComputerUsePermissions, String>>,
    request: Option<Task<()>>,
    connected: bool,
    motion: crate::motion::owned::Owned,
    _connection: Subscription,
}

pub(crate) fn grant_chip(grant: PermissionGrant, cx: &ClientUi) -> crate::scene::Block {
    use crate::material::StatusTone;
    let (tone, label) = match grant {
        PermissionGrant::Full => (StatusTone::Success, tr!("permissions.granted")),
        PermissionGrant::SelectedApps => (StatusTone::Warning, tr!("permissions.selected_apps")),
        PermissionGrant::Missing => (StatusTone::Warning, tr!("permissions.missing")),
    };
    crate::material::status_chip(tone, label, cx)
}

impl HostPermissions {
    pub(crate) fn new(store: Model<WorkspaceStore>, cx: &mut ModelCx<Self>) -> Self {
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
                cx.changed();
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

    fn refresh(&mut self, cx: &mut ModelCx<Self>) {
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
                cx.changed();
            });
        }));
        cx.changed();
    }
}

impl Component for HostPermissions {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let status = crate::motion::cross_fade(
            "host-permissions-status",
            (self.result.clone(), self.connected),
            window,
            cx,
            |(result, connected), _, cx| {
                let mut body = vstack().fill_width().gap_sm(cx).items_start();
                match result {
                    Some(Ok(ComputerUsePermissions::MacOs(status))) => {
                        for (name, kind) in [
                            (
                                "permissions.accessibility.name",
                                PermissionKind::Accessibility,
                            ),
                            (
                                "permissions.screen_recording.name",
                                PermissionKind::ScreenRecording,
                            ),
                        ] {
                            body = body.child(kids!(
                                hstack().fill_width().gap(12.0).items_center(),
                                block().grow_min().child(fade_text(tr!(name))),
                                grant_chip(status.grant(kind), cx)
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
                            block()
                                .ink(cx.theme().danger_foreground)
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
                body.widget()
            },
        );
        let button = Button::new("host-permissions-recheck")
            .outline_sm()
            .label(tr!("permissions.recheck"))
            .disabled(!self.connected || self.request.is_some())
            .on_activate(cx.handler(|this, _, _, cx| this.refresh(cx)))
            .fill_width();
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
    use crate::test_frames::TestPage;
    use tcode_client::ConnectionState;
    use tcode_protocol::{ClientPayload, ProtocolError, Query, QueryResponse, Subscription, Topic};

    #[test]
    fn host_grants_refresh_and_never_survive_disconnect_or_failed_recheck() {
        let cx = &mut crate::test_frames::TestPage::new();
        let host = ScriptedHost::remote("permission-host", "Agent Mac", cx);
        let baseline = || {
            host.seed_index(vec![], vec![]);
            host.seed_settings(Default::default());
        };
        baseline();
        cx.flush();
        let panel = cx.model(|cx| HostPermissions::new(host.store.clone(), cx));
        cx.flush();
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
                    accessibility_selected_apps: false,
                }),
            )),
        );
        cx.flush();
        panel.read_with(cx, |panel, _| {
            assert_eq!(
                panel.result,
                Some(Ok(ComputerUsePermissions::MacOs(
                    tcode_core::permissions::PermissionStatus {
                        accessibility: true,
                        screen_recording: false,
                        accessibility_selected_apps: false,
                    }
                )))
            )
        });
        panel.update(cx, |panel, cx| panel.refresh(cx));
        cx.flush();
        let stale_id = next_query();
        host.link
            .set_connection_state(ConnectionState::Reconnecting {
                attempt: 1,
                reason: None,
            });
        cx.flush();
        reply(
            stale_id,
            Ok(QueryResponse::ComputerUsePermissions(
                ComputerUsePermissions::NotRequired,
            )),
        );
        cx.flush();
        panel.read_with(cx, |panel, _| {
            assert!(
                panel.result.is_none(),
                "late success must not overwrite disconnection"
            );
        });
        host.link
            .set_connection_state(ConnectionState::Connected { path: None });
        cx.flush();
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
        cx.flush();
        reply(
            next_query(),
            Ok(QueryResponse::ComputerUsePermissions(
                ComputerUsePermissions::NotRequired,
            )),
        );
        cx.flush();
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.result, Some(Ok(ComputerUsePermissions::NotRequired)))
        });
        panel.update(cx, |panel, cx| panel.refresh(cx));
        cx.flush();
        reply(
            next_query(),
            Err(ProtocolError::new("unsupported", "old host")),
        );
        cx.flush();
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.result, Some(Err("old host".into())))
        });
    }
}
