use tcode_client::host::WorkspaceScope;
use tcode_client::pairing::{PairError, PairInvite, PairedHost};
use tcode_protocol::{GroupAction, HostingAction};

use super::*;
use crate::material::flat::flat_row;
use crate::material::outlined_action;
use crate::pairing::Offer;

crate::tr_scope!("hosts.pair.");

#[derive(Clone, PartialEq)]
struct Offered {
    title: SmolStr,
    action: SmolStr,
    joins: bool,
}

impl RemotePanel {
    pub(super) fn scan(&mut self, cx: &mut ModelCx<Self>) {
        let host = self.client(cx);
        self.form.error = None;
        cx.changed();
        cx.spawn(async move |this, cx| {
            let scanned = host.scan_qr().await;
            let _ = this.update_in(cx, |panel, window, cx| {
                match scanned {
                    Ok(Some(value)) => {
                        if panel.form.fill_invite(&value, window, cx) {
                            panel.submit(window, cx);
                        } else {
                            panel.form.error = Some(ts!("bad_invite"));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => panel.form.error = Some(crate::i18n::device_failure(&error)),
                }
                cx.changed();
            });
        })
        .detach();
    }

    pub(super) fn submit(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some((invite, address, generation)) = self.form.begin_pair(cx) else {
            return;
        };
        cx.changed();
        let link = tcode_client::pairing::pair_url(&invite);
        let typed = address.map(|address| address.to_string());
        match Offer::of(&invite, own_machine(cx)) {
            Offer::Pair | Offer::Window => {
                let pairing = self.client(cx);
                cx.spawn(async move |this, cx| {
                    let result = pairing.pair(invite, address).await;
                    let _ = this.update_in(cx, |panel, window, cx| {
                        panel.finish_pair(generation, result, window, cx);
                    });
                })
                .detach();
            }
            Offer::Join => {
                let default = self
                    .own_spaces(cx)
                    .and_then(|spaces| spaces.read(cx).roles());
                let action = HostingAction::Group(GroupAction::Join {
                    link,
                    address: typed,
                    access: Some(access::joining_access(default, self.form.let_in)),
                });
                self.connect_machine(invite, action, generation, window, cx);
            }
            Offer::Link => {
                let action = HostingAction::Link {
                    link,
                    address: typed,
                };
                self.connect_machine(invite, action, generation, window, cx);
            }
        }
    }

    fn connect_machine(
        &mut self,
        invite: PairInvite,
        action: HostingAction,
        generation: u64,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        use crate::ContextSpawnExt as _;
        let task = match self.own_spaces(cx) {
            Some(spaces) => spaces.update(cx, |spaces, cx| spaces.act_hosting(action, cx)),
            None => crate::session::completed(Err(self.own_unavailable(cx))),
        };
        cx.spawn_in_then(window, task, move |panel, result, window, cx| {
            if let Some(state) = panel.form.finish_machine(generation, result) {
                let joined = invite.group.as_ref().map(|id| {
                    let name = state
                        .groups
                        .iter()
                        .chain(&state.group)
                        .find(|group| group.id == *id)
                        .map(|group| group.name.clone())
                        .unwrap_or_default();
                    (id.clone(), name)
                });
                let (message, scope) = match joined {
                    Some((group_id, name)) => (
                        ts!("joined", name = name),
                        WorkspaceScope::Group { group_id },
                    ),
                    None => (
                        ts!("linked"),
                        WorkspaceScope::Host {
                            host_id: invite.host_id,
                        },
                    ),
                };
                window.push_notification(Notification::success(message), cx);
                panel.select(scope, None, window, cx);
            }
            cx.changed();
        });
    }

    pub(super) fn finish_pair(
        &mut self,
        generation: u64,
        result: Result<PairedHost, PairError>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some(host) = self.form.finish_pair(generation, result) {
            if let Some(message) = crate::pairing::joined_message(&host) {
                window.push_notification(Notification::success(message), cx);
            }
            let attachment = cx.global::<ClientAttachment>();
            if let Err(error) = attachment.save_host(host.clone()) {
                window.notify_error(t!("unsaved", name = host.title(), error = error), cx);
            }
            let request = cx.global::<ClientAttachment>().requester();
            request(HostRequest::Paired(Box::new(host)), window, cx);
        }
        cx.changed();
    }

    fn offered(&self, cx: &ClientUi) -> Option<Offered> {
        let invite = self.form.request(cx)?;
        let client = self.client(cx);
        let hosts = client.load_hosts().unwrap_or_default();
        let machine = hosts
            .iter()
            .find(|host| host.host_id == invite.host_id)
            .map(|host| host.title().to_owned());
        let offered = |title: String, action: String, joins| Offered {
            title: title.into(),
            action: action.into(),
            joins,
        };
        Some(match Offer::of(&invite, own_machine(cx)) {
            Offer::Join => {
                let name = invite.group.as_deref().and_then(|id| {
                    let local = client.local_machine_groups().unwrap_or_default();
                    crate::scope::group_name(id, &hosts, &local)
                });
                offered(
                    ts!("group_title"),
                    match name {
                        Some(name) => ts!("join", name = name),
                        None => ts!("join_unnamed"),
                    },
                    true,
                )
            }
            Offer::Link => offered(
                ts!("machine_title"),
                match machine {
                    Some(name) => ts!("link", name = name),
                    None => ts!("link_unnamed"),
                },
                false,
            ),
            Offer::Pair | Offer::Window => offered(
                if invite.group.is_some() {
                    ts!("group_title")
                } else {
                    ts!("machine_title")
                },
                match machine {
                    Some(name) => ts!("window", name = name),
                    None => ts!("window_unnamed"),
                },
                false,
            ),
        })
    }

    fn attempt_status(
        &self,
        compact: bool,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Vec<Widget> {
        let busy =
            crate::motion::shown_if("hosts-pairing", self.form.busy, window, cx).map(|shown| {
                shown.fold(flat_row(compact, cx).child(kids!(
                    hstack()
                        .fill_width()
                        .gap(8.0)
                        .items_center()
                        .text_secondary(compact, cx)
                        .dbg("hosts-pairing"),
                    crate::widgets::spinner::Spinner::new(),
                    block().min_width(0.0).child(fade_text(t!("connecting")))
                )))
            });
        let error = (!self.form.busy)
            .then(|| {
                self.form
                    .error
                    .clone()
                    .or_else(|| self.form.invalid(cx).then(|| ts!("bad_invite")))
            })
            .flatten();
        let error = crate::motion::shown("hosts-pair-error", error, window, cx).map(|shown| {
            shown.fold(
                flat_row(compact, cx).child(
                    block()
                        .fill_width()
                        .text_secondary(compact, cx)
                        .min_width(0.0)
                        .ink(cx.theme().danger_foreground)
                        .dbg("hosts-pair-error")
                        .child(shown.value.clone()),
                ),
            )
        });
        busy.into_iter().chain(error).collect()
    }

    fn address_prompt(
        &self,
        compact: bool,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Option<Widget> {
        let shown = crate::motion::shown_if(
            "hosts-pair-address",
            self.form.needs_address(cx),
            window,
            cx,
        )?;
        let error = if self.form.typed_address(cx).is_err() {
            Some(ts!("bad_address"))
        } else {
            self.form.address_error(cx).map(str::to_owned)
        };
        let error =
            crate::motion::shown("hosts-pair-address-error", error, window, cx).map(|shown| {
                shown.fold(
                    block()
                        .text_secondary(compact, cx)
                        .min_width(0.0)
                        .ink(cx.theme().danger_foreground)
                        .dbg("hosts-pair-address-error")
                        .child(shown.value.clone()),
                )
            });
        let unexplained = self.form.error.is_none();
        Some(shown.fold(kids!(
            vstack()
                .fill_width()
                .pad_y(8.0)
                .gap(8.0)
                .border_top(1.)
                .border_color(cx.theme().border)
                .dbg("hosts-pair-address"),
            crate::typography::body(t!("address"), compact, cx),
            if unexplained => block()
                .text_secondary(compact, cx)
                .min_width(0.0)
                .child(t!("address_description")),
            Input::new(&self.form.address).placeholder(t!("address_placeholder")),
            ..error
        )))
    }

    pub(crate) fn render_pair(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let compact = self.window_state.read(cx).compact;
        if std::mem::take(&mut self.focus_invitation) {
            self.form
                .invitation
                .update(cx, |input, cx| input.focus(window, cx));
        }
        let busy = self.form.busy;
        let scan = self.client(cx).supports_qr().then(|| {
            outlined_action(Button::new("hosts-scan"), compact, cx)
                .disabled(busy)
                .label(t!("scan"))
                .on_activate(cx.handler(|panel, _, _, cx| panel.scan(cx)))
        });
        let link = kids!(
            hstack().fill_width().pad_bottom(8.0).gap(8.0),
            block().grow_min().child(
                Input::new(&self.form.invitation)
                    .aria_label(t!("invitation"))
                    .placeholder(t!("invitation_placeholder"))
            ),
            ..scan
        );
        let ready = !busy && self.form.typed_address(cx).is_ok();
        let let_in = self.form.let_in;
        let offered = self.offered(cx);
        let (title, action) = match crate::motion::shown("hosts-pair-offer", offered, window, cx) {
            Some(shown) => {
                let Offered {
                    title,
                    action,
                    joins,
                } = shown.value.clone();
                let access = joins.then(|| {
                    crate::settings_rows::ToggleRow::new(
                        "hosts-pair-access",
                        t!("access"),
                        let_in,
                        compact,
                        cx.handler(|panel, on: &bool, _, cx| {
                            panel.form.let_in = *on;
                            cx.changed();
                        }),
                    )
                    .flat()
                });
                let title = block()
                    .pad_y(8.0)
                    .text_body(compact, cx)
                    .font_semibold()
                    .child(title);
                let outcome = format!("hosts-pair-offer-{action}");
                let button = Button::new_dbg("hosts-pair-submit")
                    .primary()
                    .compact()
                    .when(!compact, |button| button.small().text_body(false, cx))
                    .loading(busy)
                    .disabled(!ready)
                    .when(compact, |button| button.fill_width())
                    .label(action)
                    .on_activate(cx.handler(|panel, _, window, cx| panel.submit(window, cx)));
                (
                    Some(shown.fold(kids!(vstack().fill_width(), title, ..access))),
                    Some(
                        shown.fold_part(
                            "submit",
                            hstack()
                                .fill_width()
                                .pad_top(8.0)
                                .justify_end()
                                .dbg(outcome)
                                .child(button),
                        ),
                    ),
                )
            }
            None => (None, None),
        };
        let card = kids!(
            vstack().fill_width().dbg("hosts-pair-form"),
            link,
            ..title,
            ..self.attempt_status(compact, window, cx),
            ..self.address_prompt(compact, window, cx),
            ..action
        );
        self.page(vstack().child(card), &self.pair_scroll, window, cx)
    }
}
