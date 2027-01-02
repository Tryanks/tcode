use crate::ui_prelude::*;
use std::rc::Rc;

use crate::session::Task;
use tcode_protocol::{GroupAction, GroupInfo, HostedDevice, HostingAction, MachineRoles};

use super::access::{self, NewInvitation, SetRoles};
use super::spaces::{Resolve, Spaces, SpacesObserver};
use super::{open_input_dialog, report};
use crate::material::{
    MachineFace, flat_labels, flat_note, flat_row, flat_section, outlined_action, quiet_action,
    section_gap,
};
use crate::overlay::ConfirmSpec;
use crate::store::WorkspaceStore;
#[cfg(feature = "remote-hosting")]
use crate::widgets::input::{Input, InputEvent, InputState};

pub(crate) struct ConnectionSection {
    store: Model<WorkspaceStore>,
    resolve: Resolve,
    observer: SpacesObserver,
    ticker: Option<Task<()>>,
    motion: crate::motion::owned::Owned,
    #[cfg(feature = "remote-hosting")]
    name: Option<NameField>,
}

#[cfg(feature = "remote-hosting")]
struct NameField {
    input: Model<InputState>,
    _subscriptions: [crate::session::Subscription; 2],
}

#[cfg(feature = "remote-hosting")]
impl NameField {
    fn new(window: &mut Surface, cx: &mut ModelCx<ConnectionSection>) -> Self {
        let input = cx.model(|cx| {
            InputState::new(window, cx)
                .placeholder(super::machine_name())
                .default_value(Self::saved(cx).unwrap_or_default())
        });
        let edited = cx.subscribe_in(
            &input,
            window,
            |section, _, event: &InputEvent, window, cx| match event {
                InputEvent::Blur | InputEvent::PressEnter { .. } => section.apply_name(window, cx),
                InputEvent::Change | InputEvent::Focus => {}
            },
        );
        let follow =
            cx.observe_global_in::<super::RemoteController>(window, |section, window, cx| {
                let saved = Self::saved(cx).unwrap_or_default();
                if let Some(name) = &section.name {
                    crate::settings_rows::follow_input(&name.input, &saved, window, cx);
                }
                cx.changed();
            });
        Self {
            input,
            _subscriptions: [edited, follow],
        }
    }

    fn saved(cx: &ClientUi) -> Option<String> {
        cx.global::<super::RemoteController>()
            .local_settings()
            .remote_host_name
            .clone()
    }
}

#[derive(Clone, PartialEq)]
enum Peer {
    Machine(Box<GroupInfo>),
    Device(Box<HostedDevice>),
}

impl ConnectionSection {
    pub(crate) fn new(store: Model<WorkspaceStore>, resolve: Resolve) -> Self {
        Self {
            store,
            resolve,
            observer: SpacesObserver::default(),
            ticker: None,
            motion: Default::default(),
            #[cfg(feature = "remote-hosting")]
            name: None,
        }
    }

    #[cfg(feature = "remote-hosting")]
    fn has_window_here(&self, cx: &ClientUi) -> bool {
        !self.store.read(cx).is_remote() && cx.has_global::<super::RemoteController>()
    }

    #[cfg(feature = "remote-hosting")]
    fn apply_name(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(field) = &self.name else {
            return;
        };
        let typed = field.input.read(cx).value().trim().to_owned();
        let name = (!typed.is_empty()).then_some(typed);
        let settings = cx.global::<super::RemoteController>().local_settings();
        if name == settings.remote_host_name {
            return;
        }
        let traverse = settings.traverse.clone();
        if let Err(error) = super::hosting::apply_hosting_settings(traverse, name, cx) {
            window.notify_error(error, cx);
        }
    }

    fn start_failure(&self, cx: &ClientUi) -> Option<SmolStr> {
        #[cfg(feature = "remote-hosting")]
        if self.has_window_here(cx) {
            return cx
                .global::<super::RemoteController>()
                .start_failure()
                .map(SmolStr::from);
        }
        let _ = cx;
        None
    }

    fn block(
        &self,
        spaces: &Model<Spaces>,
        own: bool,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let Some(roles) = spaces.read(cx).roles() else {
            return flat_note(tr!("remote.needs_update"), compact, cx).widget();
        };
        let set: Option<SetRoles> = own.then(|| {
            Rc::new(
                clone_move!(spaces => move |roles, window: &mut Surface, cx: &mut ClientUi| {
                    let task = spaces.update(cx, |spaces, cx| {
                        spaces.act_hosting(HostingAction::SetAccess(roles), cx)
                    });
                    report("remote.failed", task, window, cx);
                }),
            ) as SetRoles
        });
        let error = self.start_failure(cx);
        let block = access::default_block(roles, set.as_ref(), error, compact, window, cx);
        flat_section(
            tr!("remote.access.section"),
            Vec::new(),
            vec![block.widget()],
            cx,
        )
        .dbg("remote-access")
        .widget()
    }

    fn invitation(
        &mut self,
        spaces: &Model<Spaces>,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let model = spaces.read(cx);
        let invitation = model.invitation(cx);
        let closed = model.roles().filter(|roles| roles.invisible);
        let mint: NewInvitation = Rc::new(clone_move!(spaces => move |window, cx| {
            mint(&spaces, closed, window, cx);
        }));
        super::sync_countdown(&mut self.ticker, invitation.is_some(), cx);
        let none = invitation.is_none();
        let live =
            crate::motion::shown("remote-invitation-live", invitation, window, cx).map(|shown| {
                let (link, remaining) = &shown.value;
                let revoke =
                    Button::new_dbg("remote-revoke-invitation").label(tr!("remote.invite.revoke"));
                let revoke = quiet_action(revoke, compact, cx).on_activate(
                    clone_move!(spaces => move |_, window, cx| {
                        let task = spaces.update(cx, |spaces, cx| {
                            spaces.act_hosting(HostingAction::RevokeInvitation, cx)
                        });
                        report("remote.failed", task, window, cx);
                    }),
                );
                shown.fold(access::invitation_card(
                    link,
                    *remaining,
                    None,
                    vec![
                        access::new_invitation_button(mint.clone(), compact, cx),
                        revoke,
                    ],
                    self.motion
                        .reflow_in("remote-invitation-qr", u64::from(compact), window, cx),
                    compact,
                    window,
                    cx,
                ))
            });
        let none = crate::motion::fold_if("remote-invitation-none", none, window, cx, |_, cx| {
            access::no_invitation_row(
                access::new_invitation_button(mint.clone(), compact, cx),
                compact,
                cx,
            )
        });
        flat_section(
            tr!("remote.invite.title"),
            Vec::new(),
            live.into_iter().chain(none).collect(),
            cx,
        )
    }

    fn peers(
        &self,
        spaces: &Model<Spaces>,
        own: bool,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let model = spaces.read(cx);
        let mut peers: Vec<(SmolStr, Peer)> = model
            .groups()
            .iter()
            .filter(|group| group.direct)
            .map(|group| {
                (
                    ss!("direct-{}", group.id),
                    Peer::Machine(Box::new(group.clone())),
                )
            })
            .collect();
        peers.extend(model.direct_devices().map(|device| {
            (
                ss!("device-{}", device.id),
                Peer::Device(Box::new(device.clone())),
            )
        }));
        let peers = crate::motion::shown(
            "remote-direct",
            (!peers.is_empty()).then_some(peers),
            window,
            cx,
        )?;
        let rows = crate::motion::keyed(
            "remote-direct-rows",
            peers.value.clone(),
            window,
            cx,
            |_, peer, _, cx| match peer {
                Peer::Machine(group) => machine_row(group, spaces, own, compact, cx),
                Peer::Device(device) => device_row(device, spaces, own, compact, cx),
            },
        )
        .render(vstack().fill_width());
        Some(
            peers.fold(
                flat_section(tr!("remote.direct.section"), Vec::new(), vec![rows], cx)
                    .pad_top(section_gap(cx))
                    .dbg("remote-direct"),
            ),
        )
    }

    fn more(
        &mut self,
        spaces: &Model<Spaces>,
        own: bool,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let mut rows: Vec<Widget> = Vec::new();
        #[cfg(feature = "remote-hosting")]
        if self.has_window_here(cx) {
            if self.name.is_none() {
                self.name = Some(NameField::new(window, cx));
            }
            if let Some(field) = &self.name {
                let input = field.input.clone();
                rows.push(super::hosting::reflowing_field_row(
                    "remote-host-name",
                    super::hosting::field_labels(
                        tr!("remote.host_name.title").into(),
                        None,
                        compact,
                        cx,
                    ),
                    |row, cx| {
                        row.field(Input::new(&input), cx)
                            .min_width(0.0)
                            .flex_shrink(1.)
                            .widget()
                    },
                    compact,
                    &self.motion,
                    window,
                    cx,
                ));
            }
        }
        if let Some(shown) = spaces.read(cx).shown_as() {
            let machine = shown.machine;
            let label = machine.label.clone();
            rows.push(open_row(
                "remote-label",
                tr_s!("machines.label.row"),
                fade_secondary(label.unwrap_or_default(), compact, cx).widget(),
                compact,
                clone_move!(spaces, machine, groups = shown.groups => move |window, cx| {
                    super::group::open_label(
                        spaces.clone(),
                        groups.clone(),
                        &machine.id,
                        &machine.name,
                        machine.label.as_deref(),
                        window,
                        cx,
                    );
                }),
                cx,
            ));
            if shown.takes_icon {
                rows.push(open_row(
                    "remote-icon",
                    tr_s!("machines.icon.row"),
                    access::machine_square(&access::machine_face(&machine, own), compact, cx)
                        .widget(),
                    compact,
                    clone_move!(spaces, machine, groups = shown.groups => move |window, cx| {
                        super::group::open_icon(
                            spaces.clone(),
                            groups.clone(),
                            &machine,
                            window,
                            cx,
                        );
                    }),
                    cx,
                ));
            }
        }
        #[cfg(feature = "remote-hosting")]
        if self.has_window_here(cx) {
            rows.push(open_row(
                "remote-traverse",
                tr_s!("remote.traverse.title"),
                fade_secondary(super::traverse::summary(cx), compact, cx).widget(),
                compact,
                |window, cx| {
                    let panel = cx.model(|cx| super::TraversePanel::new(window, cx));
                    window.open_entity_dialog(cx, panel, |dialog, _, _, _| {
                        dialog.title(tr_s!("remote.traverse.title")).wide().sheet()
                    });
                },
                cx,
            ));
        }
        #[cfg(not(feature = "remote-hosting"))]
        let _ = window;
        (!rows.is_empty()).then(|| {
            block()
                .pad_top(section_gap(cx))
                .child(flat_section(tr!("remote.more"), Vec::new(), rows, cx))
                .widget()
        })
    }
}

impl Component for ConnectionSection {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let spaces = (self.resolve)(&self.store, cx);
        self.observer.watch(spaces.as_ref(), cx);
        let column = vstack().fill_width().dbg("connection-section");
        let Some(spaces) = spaces else {
            return column.child(super::spaces::unavailable(&self.store, cx));
        };
        if !spaces.read(cx).loaded() {
            super::sync_countdown(&mut self.ticker, false, cx);
            return column;
        }
        let own = access::own_interface(&self.store, cx);
        let gap = section_gap(cx);
        let block = self.block(&spaces, own, compact, window, cx);
        let invitation = own.then(|| {
            self.invitation(&spaces, compact, window, cx)
                .pad_top(gap)
                .widget()
        });
        let peers = self.peers(&spaces, own, compact, window, cx);
        let more = self.more(&spaces, own, compact, window, cx);
        kids!(column, block, ..invitation, ..peers, ..more)
    }
}

fn mint(
    spaces: &Model<Spaces>,
    closed: Option<MachineRoles>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let run = |spaces: &Model<Spaces>, actions, window: &mut Surface, cx: &mut ClientUi| {
        let task = spaces.update(cx, |spaces, cx| spaces.run(actions, cx));
        report("remote.failed", task, window, cx);
    };
    let Some(roles) = closed else {
        return run(spaces, vec![HostingAction::NewInvitation], window, cx);
    };
    let spaces = spaces.clone();
    let opened = MachineRoles {
        invisible: false,
        listed: true,
        ..roles
    };
    window.confirm_dialog(
        cx,
        ConfirmSpec::new(
            tr_s!("remote.invite.open_title"),
            access::roles_words(opened),
            tr_s!("remote.invite.open"),
            move |window, cx| {
                run(
                    &spaces,
                    vec![
                        HostingAction::SetAccess(opened),
                        HostingAction::NewInvitation,
                    ],
                    window,
                    cx,
                );
                true
            },
        )
        .cancel_text(tr_s!("spaces.cancel")),
    );
}

fn machine_row(
    group: &GroupInfo,
    spaces: &Model<Spaces>,
    own: bool,
    compact: bool,
    cx: &ClientUi,
) -> Widget {
    let machine = group.machines.iter().find(|machine| !machine.this_machine);
    let title = machine.map_or(group.name.as_str(), |machine| machine.title());
    let line = machine.and_then(|machine| {
        if access::closed_to_group(machine) {
            Some(tr_s!("remote.access.closed").into())
        } else {
            access::machine_words(machine)
        }
    });
    let face = machine.map_or_else(
        || MachineFace::named(title, None),
        |machine| access::machine_face(machine, false),
    );
    let promote = clone_move!(spaces, group, title = title.to_owned() => move |_: &crate::scene::Activation, window: &mut Surface, cx: &mut ClientUi| {
        open_promote(&spaces, &group, &title, window, cx);
    });
    let remove = clone_move!(spaces, group, title = title.to_owned() => move |_: &crate::scene::Activation, window: &mut Surface, cx: &mut ClientUi| {
        let (spaces, group) = (spaces.clone(), group.id.clone());
        super::confirm_destructive(
            tr_s!("remote.direct.remove_title", name = title.as_str()),
            tr_s!("remote.direct.remove_description"),
            tr_s!("remote.devices.revoke"),
            move |window, cx| {
                super::group::act_in(&spaces, &group, GroupAction::Leave, window, cx)
            },
            window,
            cx,
        );
    });
    kids!(
        access::stacking_row(compact, cx).dbg(format!("direct-{}", group.id)),
        kids!(
            hstack().fill_width().grow_min().gap(10.).items_center(),
            access::machine_square(&face, compact, cx),
            flat_labels(fade_text(title.to_owned()), line, compact, cx)
        ),
        if own => kids!(
            hstack().fixed().gap(8.0).items_center(),
            outlined_action(Button::new_dbg(ss!("direct-promote-{}", group.id)), compact, cx)
                .label(tr!("remote.direct.promote"))
                .on_activate(promote),
            quiet_action(
                Button::new_dbg(ss!("direct-remove-{}", group.id))
                    .label(tr!("remote.devices.revoke")),
                compact, cx
            )
            .on_activate(remove)
        )
    )
    .widget()
}

fn device_row(
    device: &HostedDevice,
    spaces: &Model<Spaces>,
    own: bool,
    compact: bool,
    cx: &ClientUi,
) -> Widget {
    let mut line = super::path_label(device.path.as_ref());
    if let Some(protocol) = device.protocol_version {
        let version =
            super::version_label(device.app_version.as_deref().unwrap_or_default(), protocol);
        line = format!("{line} · {version}");
    }
    let revoke = clone_move!(spaces, id = device.id, name = device.name => move |_: &crate::scene::Activation, window: &mut Surface, cx: &mut ClientUi| {
        let (spaces, id) = (spaces.clone(), id.clone());
        super::confirm_destructive(
            tr_s!("remote.devices.revoke_title", name = name.as_str()),
            tr_s!("remote.devices.revoke_description"),
            tr_s!("remote.devices.revoke"),
            move |window, cx| {
                let task = spaces.update(cx, |spaces, cx| {
                    spaces.act_hosting(HostingAction::RevokeDevice(id.clone()), cx)
                });
                report("remote.devices.revoke_failed", task, window, cx);
            },
            window,
            cx,
        );
    });
    kids!(
        flat_row(hstack().items_center(), compact, cx).dbg(format!("device-{}", device.id)),
        flat_labels(
            super::device_label(&device.name, device.platform.as_deref()),
            Some(line.into()),
            compact,
            cx,
        ),
        if own => quiet_action(
            Button::new_dbg(ss!("revoke-{}", device.id)).label(tr!("remote.devices.revoke")),
            compact, cx
        )
        .on_activate(revoke)
    )
    .widget()
}

fn open_promote(
    spaces: &Model<Spaces>,
    group: &GroupInfo,
    title: &str,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let name = cx.model(|cx| {
        crate::widgets::input::InputState::new(window, cx)
            .placeholder(tr!("group.create.placeholder"))
    });
    let (spaces, group) = (spaces.clone(), group.id.clone());
    open_input_dialog(
        (
            "direct-promote",
            tr_s!("remote.direct.promote_title", name = title),
            tr!("group.create.confirm").into(),
        ),
        name,
        None,
        move |typed, window, cx| {
            if typed.is_empty() {
                return false;
            }
            super::group::choose(group.clone(), cx);
            super::group::act_in(
                &spaces,
                &group,
                GroupAction::Promote { name: typed },
                window,
                cx,
            );
            true
        },
        window,
        cx,
    );
}

fn open_row(
    id: &'static str,
    title: String,
    value: Widget,
    compact: bool,
    open: impl Fn(&mut Surface, &mut ClientUi) + 'static,
    cx: &ClientUi,
) -> Widget {
    kids!(
        crate::material::accessible_clickable(
            flat_row(hstack().items_center(), compact, cx),
            id,
            fuju::Role::Button,
            SmolStr::from(title.clone()),
            cx,
        )
        .dbg(id)
        .pointer()
        .on_activate(move |_, window, cx| open(window, cx)),
        flat_labels(title, None, compact, cx),
        block()
            .fixed()
            .max_width(crate::scene::fraction(0.6))
            .child(value),
        muted_icon(IconName::ChevronRight, cx)
    )
    .widget()
}

#[cfg(test)]
mod tests;
