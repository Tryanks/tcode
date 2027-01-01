use crate::session::Subscription;
use crate::ui_prelude::*;
use computer_use_mcp::permissions::{
    self, PermissionGrant, PermissionGrantAction, PermissionGrantFlow, PermissionKind,
    PermissionStatus, open_settings_pane, relaunch_app, request,
};

use crate::shell::Quit;
use crate::store::WorkspaceStore;

const KINDS: [PermissionKind; 2] = [
    PermissionKind::Accessibility,
    PermissionKind::ScreenRecording,
];

pub(crate) struct LocalPermissions {
    store: Model<WorkspaceStore>,
    status: PermissionStatus,
    restart_hint: bool,
    marker_pending: bool,
    grant_flow: PermissionGrantFlow,
    _activation: Subscription,
}

impl LocalPermissions {
    pub(crate) fn new(
        store: Model<WorkspaceStore>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_active() {
                this.recheck(true, cx);
            }
        });
        Self {
            store,
            status: permissions::check(),
            restart_hint: false,
            marker_pending: false,
            grant_flow: PermissionGrantFlow::default(),
            _activation: activation,
        }
    }

    fn grant(&mut self, kind: PermissionKind, cx: &mut ModelCx<Self>) {
        match self.grant_flow.advance(kind) {
            PermissionGrantAction::Request => {
                if kind == PermissionKind::ScreenRecording {
                    let session_id = crate::shell::current_thread(cx)
                        .and_then(|thread| self.store.read(cx).session_of(thread));
                    self.store.update(cx, |store, _cx| {
                        store.write_relaunch_marker_for(session_id, "computer_use".into());
                    });
                    self.marker_pending = true;
                }
                let _ = request(kind);
                self.recheck(false, cx);
            }
            PermissionGrantAction::OpenSettings => {
                open_settings_pane(kind);
                cx.changed();
            }
        }
    }

    fn recheck(&mut self, clear_ungranted_marker: bool, cx: &mut ModelCx<Self>) {
        let fresh = permissions::check();
        if clear_ungranted_marker && self.marker_pending && !fresh.screen_recording {
            self.store.update(cx, |store, _cx| {
                store.clear_relaunch_marker();
            });
            self.marker_pending = false;
        }
        if fresh.screen_recording && !self.status.screen_recording {
            self.restart_hint = true;
        }
        self.status = fresh;
        cx.changed();
    }

    fn relaunch(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let session_id = crate::shell::current_thread(cx)
            .and_then(|thread| self.store.read(cx).session_of(thread));
        let written = self.store.update(cx, |store, cx| {
            store.command(
                tcode_protocol::Command::WriteRelaunchMarker {
                    session_id,
                    reopen_settings: "computer_use".into(),
                },
                cx,
            )
        });
        cx.spawn_in_then(
            window,
            written,
            move |this, written, window, cx| match written {
                Ok(_) => this.relaunch_now(window, cx),
                Err(error) => window.notify_error(
                    tr!("permissions.relaunch_failed", error = error.message),
                    cx,
                ),
            },
        );
    }

    fn relaunch_now(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if let Err(error) = relaunch_app() {
            if !self.marker_pending {
                self.store
                    .update(cx, |store, _cx| store.clear_relaunch_marker());
            }
            window.notify_error(tr!("permissions.relaunch_failed", error = error), cx);
            return;
        }
        window.dispatch_action(Box::new(Quit), cx);
    }

    fn permission_row(
        &self,
        kind: PermissionKind,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let grant = self.status.grant(kind);
        let protection_override =
            kind == PermissionKind::Accessibility && permissions::has_protection_override();
        let grant_label = match self.grant_flow.action(kind) {
            PermissionGrantAction::Request if !protection_override => tr!("permissions.grant"),
            _ => tr!("permissions.open_settings"),
        };
        let (name_key, why_key, grant_id, recheck_id) = match kind {
            PermissionKind::Accessibility => (
                if protection_override {
                    "permissions.protection_override.name"
                } else {
                    "permissions.accessibility.name"
                },
                "permissions.accessibility.why",
                "perm-grant-accessibility",
                "perm-recheck-accessibility",
            ),
            PermissionKind::ScreenRecording => (
                "permissions.screen_recording.name",
                "permissions.screen_recording.why",
                "perm-grant-screen-recording",
                "perm-recheck-screen-recording",
            ),
        };
        let chip = crate::motion::cross_fade(
            (crate::scene::ViewKey::from(grant_id), "chip"),
            grant,
            window,
            cx,
            |&grant, _, cx| crate::host_permissions::grant_chip(grant, cx).widget(),
        );
        let steps = match grant {
            _ if !protection_override => None,
            PermissionGrant::Full => None,
            PermissionGrant::Missing => Some(tr!("permissions.protection_override.steps")),
            PermissionGrant::SelectedApps => {
                Some(tr!("permissions.protection_override.steps_selected_apps"))
            }
        };
        let steps = crate::motion::shown(
            (crate::scene::ViewKey::from(grant_id), "steps"),
            steps,
            window,
            cx,
        );
        let asking = crate::motion::shown(
            (crate::scene::ViewKey::from(grant_id), "asking"),
            (grant != PermissionGrant::Full).then_some(grant_label),
            window,
            cx,
        );
        let mut controls = hstack().fixed().gap(8.0).items_center().child(chip);
        if let Some(asking) = asking {
            let grant_label = asking.value.clone();
            controls = controls.child(asking.fade(kids!(
                    hstack().gap(8.0).items_center(),
                    Button::new(grant_id)
                        .outline_sm()
                        .label(grant_label)
                        .on_activate(cx.handler(move |this, _, _, cx| this.grant(kind, cx))),
                    Button::new(recheck_id)
                        .ghost_sm()
                        .label(tr!("permissions.recheck"))
                        .on_activate(cx.handler(|this, _, _, cx| this.recheck(true, cx)))
                )));
        }
        kids!(
            crate::material::group_row_stacked(cx).gap(0.0),
            kids!(
                hstack()
                    .fill_width()
                    .gap(cx.theme().tokens.spacing.md)
                    .items_center(),
                kids!(
                    vstack().grow_min().gap(2.0),
                    crate::typography::body(tr!(name_key), compact, cx),
                    crate::typography::secondary(tr!(why_key), compact, cx)
                ),
                controls
            ),
            ..steps.map(|steps| {
                let text = steps.value.clone();
                steps.fold(
                    block()
                        .pad_top(8.0)
                        .child(crate::typography::secondary(text, compact, cx)),
                )
            })
        )
        .widget()
    }

    fn restart_banner(&self, compact: bool, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        kids!(
            crate::material::notice(crate::material::StatusTone::Warning, cx)
                .items_center()
                .text_body(compact, cx),
            Icon::new(IconName::Info).ink(cx.theme().warning_foreground),
            block().grow_min().child(tr!("permissions.restart_banner")),
            Button::new("perm-relaunch")
                .outline_sm()
                .label(tr!("permissions.relaunch"))
                .on_activate(cx.handler(|this, _, window, cx| this.relaunch(window, cx)))
        )
    }
}

impl Component for LocalPermissions {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let rows: Vec<Widget> = KINDS
            .iter()
            .map(|kind| self.permission_row(*kind, compact, window, cx))
            .collect();
        let banner = crate::motion::shown_if("perm-restart", self.restart_hint, window, cx);
        kids!(
            vstack().fill_width(),
            crate::material::grouped(rows, cx),
            ..banner.map(|banner| {
                banner.fold(
                    block()
                        .fill_width()
                        .pad_top(8.0)
                        .child(self.restart_banner(compact, cx)),
                )
            })
        )
    }
}
