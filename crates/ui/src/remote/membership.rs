use tcode_protocol::{GroupAccess, GroupAction, GroupChoice, HostingAction};

use super::spaces::Spaces;
use super::*;

crate::tr_scope!("hosts.");

impl RemotePanel {
    pub(super) fn complete_memberships(&mut self, cx: &mut ModelCx<Self>) {
        let Ok(own) = self.client(cx).local_machine_groups() else {
            return;
        };
        self.considered
            .extend(own.into_iter().map(|group| group.id));
        let half_joined: Vec<(Model<Spaces>, String)> = self
            .followed
            .values()
            .flat_map(|(spaces, _)| {
                spaces
                    .read(cx)
                    .groups()
                    .iter()
                    .filter(|group| !group.direct && spaces.read(cx).admits_group(&group.id))
                    .map(|group| (spaces.clone(), group.id.clone()))
            })
            .collect();
        for (member, group) in half_joined {
            if self.considered.insert(group.clone()) {
                self.complete_membership(member, group, cx);
            }
        }
    }

    fn joined(&self, group: &str, cx: &ClientUi) -> bool {
        self.client(cx)
            .local_machine_groups()
            .is_ok_and(|own| own.iter().any(|known| known.id == group))
    }

    fn complete_membership(&self, member: Model<Spaces>, group: String, cx: &mut ModelCx<Self>) {
        let Some(own) = self.own_spaces(cx) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let joined = async {
                let minted = member
                    .update(cx, |member, cx| {
                        member.act_hosting(
                            HostingAction::InGroup {
                                group: group.clone(),
                                action: GroupAction::NewInvitation,
                            },
                            cx,
                        )
                    })
                    .await?;
                let link = minted
                    .groups
                    .into_iter()
                    .find(|known| known.id == group)
                    .and_then(|known| known.invitation)
                    .ok_or_else(|| tr_s!("spaces.missing"))?
                    .url;
                own.update(cx, |own, cx| {
                    own.act_group(
                        GroupAction::Join {
                            link,
                            address: None,
                            access: Some(GroupAccess {
                                choice: GroupChoice::Closed,
                                custom: None,
                            }),
                        },
                        cx,
                    )
                })
                .await
            }
            .await;
            let _ = this.update_in(cx, |panel, window, cx| match joined {
                Ok(state) => {
                    let name = state
                        .groups
                        .into_iter()
                        .find(|known| known.id == group)
                        .map(|known| known.name)
                        .unwrap_or_default();
                    let window_state = panel.window_state.clone();
                    window.push_notification(
                        Notification::info(t!("completed", name = name))
                            .autohide(false)
                            .action(move |_, _, _| {
                                let window_state = window_state.clone();
                                let group = group.clone();
                                Button::new("hosts-completed-group")
                                    .label(t!("manage"))
                                    .on_activate(move |_, _, cx| {
                                        open_group_page(
                                            &window_state,
                                            HostKey::Local,
                                            group.clone(),
                                            cx,
                                        )
                                    })
                            }),
                        cx,
                    );
                }
                Err(_) if panel.joined(&group, cx) => {}
                Err(error) => window.notify_error(tr_s!("group.failed", error = error), cx),
            });
        })
        .detach();
    }
}
