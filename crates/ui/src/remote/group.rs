use crate::ui_prelude::*;
use std::rc::Rc;

use crate::scene::Decorate as _;
use crate::session::Task;
use tcode_protocol::{
    DeviceAccess, GroupAccess, GroupAction, GroupChoice, GroupInfo, GroupMachineInfo, HostedDevice,
    HostingAction, HostingState, MachineRoles,
};

use super::access::{self, SetRoles};
use super::spaces::{Resolve, Spaces, SpacesObserver};
use super::updates::{MachineUpdates, Offer, offer, reason_line};
use super::{ClientAttachment, HostRequest, Submit, open_input_dialog, report, submit_actions};
use crate::material::{
    MachineFace, flat_labels, flat_note, flat_row, flat_section, group_chip, outlined_action,
    quiet_action, section_gap, tag,
};
use crate::store::WorkspaceStore;
use crate::widgets::checkbox::Checkbox;
use crate::widgets::input::InputState;
use crate::widgets::menu::DropdownMenu as _;
use crate::widgets::switch::Switch;

crate::tr_scope!("group.");

crate::actions!(tcode_group =>
    struct SetMachineLabel(String);
    struct SetMachineIcon(String);
    struct RemoveMachine(String);
);

const BLOCK_WIDTH: f32 = 460.;
const MENU_WIDTH: f32 = 28.;
const CHOICE_WIDTH: f32 = 280.;

#[derive(Default)]
struct Chosen(Option<String>);

pub(crate) fn choose(group: String, cx: &mut ClientUi) {
    cx.set_global(Chosen(Some(group)));
}

pub(crate) struct GroupSection {
    store: Model<WorkspaceStore>,
    resolve: Resolve,
    observer: SpacesObserver,
    updates: Model<MachineUpdates>,
    ticker: Option<Task<()>>,
    editing: bool,
    motion: crate::motion::owned::Owned,
    _subscriptions: [crate::session::Subscription; 2],
}

#[derive(Clone)]
struct Page {
    spaces: Model<Spaces>,
    group: GroupInfo,
    roles: Option<MachineRoles>,
    speaks_groups: bool,
    own: bool,
}

impl Page {
    fn access(&self) -> GroupAccess {
        self.group.access.unwrap_or_default()
    }

    fn act(&self, action: GroupAction, window: &mut Surface, cx: &mut ClientUi) {
        act_in(&self.spaces, &self.group.id, action, window, cx);
    }
}

#[derive(Clone, PartialEq)]
struct MachineRow {
    machine: GroupMachineInfo,
    marked_this: bool,
    shown_here: Option<bool>,
    line: Option<SmolStr>,
    update: Option<(String, bool)>,
}

#[derive(Clone, PartialEq)]
struct DeviceRow {
    id: String,
    label: SmolStr,
    brought_by: Option<SmolStr>,
    declined: bool,
}

fn device_rows(group: &GroupInfo) -> Vec<DeviceRow> {
    let declined = |id: &str| group.declined.iter().any(|device| device.id == id);
    let title = |id: &String| {
        group
            .machines
            .iter()
            .find(|machine| machine.id == *id)
            .map(|machine| machine.title().to_owned().into())
    };
    let mut rows: Vec<DeviceRow> = group
        .devices
        .iter()
        .filter(|device| !device.window)
        .map(|device| DeviceRow {
            id: device.id.clone(),
            label: super::device_label(&device.name, device.platform.as_deref()).into(),
            brought_by: device.brought_by.as_ref().and_then(title),
            declined: declined(&device.id),
        })
        .collect();
    rows.extend(
        group
            .declined
            .iter()
            .filter(|device| !group.devices.iter().any(|listed| listed.id == device.id))
            .map(|device: &HostedDevice| DeviceRow {
                id: device.id.clone(),
                label: super::device_label(&device.name, device.platform.as_deref()).into(),
                brought_by: None,
                declined: true,
            }),
    );
    rows
}

impl GroupSection {
    pub(crate) fn new(
        store: Model<WorkspaceStore>,
        resolve: Resolve,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let updates = MachineUpdates::shared(cx);
        cx.default_global::<Chosen>();
        Self {
            _subscriptions: [
                cx.observe(&updates, |_, _, cx| cx.changed()),
                cx.observe_global::<Chosen>(|_, cx| cx.changed()),
            ],
            store,
            resolve,
            observer: SpacesObserver::default(),
            updates,
            ticker: None,
            editing: false,
            motion: Default::default(),
        }
    }

    fn page(&self, cx: &mut ClientUi) -> Option<Page> {
        let spaces = (self.resolve)(&self.store, cx)?;
        let model = spaces.read(cx);
        let chosen = cx.global::<Chosen>().0.as_deref();
        let mut groups = model.groups().iter().filter(|group| !group.direct);
        let group = groups
            .clone()
            .find(|group| Some(group.id.as_str()) == chosen)
            .or_else(|| groups.next())?
            .clone();
        Some(Page {
            group,
            roles: model.roles(),
            speaks_groups: model.speaks_groups(),
            own: access::own_interface(&self.store, cx),
            spaces,
        })
    }

    fn offer(
        &self,
        machine: &GroupMachineInfo,
        latest: Option<&str>,
        cx: &ClientUi,
    ) -> Option<Offer> {
        if machine.this_machine && self.store.read(cx).is_own() {
            return None;
        }
        let accepts = machine.accepts_updates != Some(false);
        offer(machine.version.as_ref()?, accepts, latest?)
    }

    fn row(&self, machine: &GroupMachineInfo, cx: &ClientUi) -> MachineRow {
        let marked_this = if self.store.read(cx).is_own() {
            machine.this_machine
        } else {
            crate::machines::is_local(&machine.id, cx)
        };
        let latest = self.store.read(cx).tcode_update_status().latest;
        let updates = self.updates.read(cx);
        let offer = self.offer(machine, latest.as_deref(), cx);
        let line = updates.line(&machine.id).or(match &offer {
            Some(Offer::LeftOut(reason)) => Some(reason_line(reason)),
            _ => None,
        });
        let waiting = updates.waiting(&machine.id);
        let update = if waiting {
            latest.map(|version| (version, true))
        } else {
            match offer {
                Some(Offer::Update(version)) if !updates.underway(&machine.id) => {
                    Some((version, false))
                }
                _ => None,
            }
        };
        let shown_here =
            (!marked_this && crate::machines::saved(&machine.id, cx).is_some()).then(|| {
                !crate::device::DevicePreferences::workspace(cx)
                    .is_some_and(|workspace| workspace.hidden.contains(&machine.id))
            });
        MachineRow {
            machine: machine.clone(),
            marked_this,
            shown_here,
            line,
            update,
        }
    }

    fn machine_of(&self, id: &str, cx: &mut ClientUi) -> Option<(Page, GroupMachineInfo)> {
        let page = self.page(cx)?;
        let machine = page
            .group
            .machines
            .iter()
            .find(|machine| machine.id == id)?
            .clone();
        Some((page, machine))
    }

    fn on_label(&mut self, action: &SetMachineLabel, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if let Some((page, machine)) = self.machine_of(&action.0, cx) {
            open_label(
                page.spaces,
                vec![page.group.id],
                &machine.id,
                &machine.name,
                machine.label.as_deref(),
                window,
                cx,
            );
        }
    }

    fn on_icon(&mut self, action: &SetMachineIcon, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if let Some((page, machine)) = self.machine_of(&action.0, cx) {
            open_icon(page.spaces, vec![page.group.id], &machine, window, cx);
        }
    }

    fn on_remove(&mut self, action: &RemoveMachine, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if let Some((page, machine)) = self.machine_of(&action.0, cx) {
            let modern = page.roles.is_some();
            open_remove_machine(page.spaces, &machine, &page.group, modern, window, cx);
        }
    }

    fn update_machine(
        &self,
        machine: &GroupMachineInfo,
        version: String,
        now: bool,
        cx: &mut ModelCx<Self>,
    ) {
        let store = self.store.downgrade();
        let id = (!machine.this_machine).then(|| machine.id.clone());
        let ask = Rc::new(
            move |request: tcode_protocol::UpdateRequest, cx: &mut crate::session::AsyncUi| {
                let asked = store.update(cx, |store, cx| {
                    store.update_machine(id.as_deref(), request, cx)
                });
                Box::pin(async move { asked.map_err(|error| error.to_string())?.await }) as _
            },
        );
        let machine = machine.id.clone();
        self.updates.update(cx, |updates, cx| {
            updates.start(machine, version, now, ask, cx);
        });
    }

    fn bar(
        &self,
        spaces: &Model<Spaces>,
        own: bool,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let selected = self.page(cx).map(|page| page.group.id);
        let chips: Vec<_> = spaces
            .read(cx)
            .groups()
            .iter()
            .filter(|group| !group.direct)
            .map(|group| {
                let id = group.id.clone();
                let chosen = selected.as_ref() == Some(&id);
                group_chip(ss!("group-chip-{id}"), group.name.clone().into(), chosen)
                    .on_activate(move |_, _, cx| choose(id.clone(), cx))
            })
            .collect();
        if chips.is_empty() && !own {
            return flat_note(t!("none"), false, cx).widget();
        }
        kids!(
            hstack().fill_width().flex_wrap().gap(8.0).items_center(),
            ..chips,
            block().grow(),
            if own => outlined_action(Button::new_dbg("group-create"), compact, cx)
                .label(t!("create.action"))
                .on_activate(clone_move!(spaces => move |_, window, cx| {
                    open_create(spaces.clone(), window, cx)
                })),
            if own => outlined_action(Button::new_dbg("group-join"), compact, cx)
                .label(t!("join.action"))
                .on_activate(|_, _, cx| crate::shell::open_add_machine(cx))
        )
        .widget()
    }

    fn heading(&self, page: &Page, compact: bool, cx: &ClientUi) -> Widget {
        let machines = crate::i18n::counted(
            "group.summary.machine_one",
            "group.summary.machines",
            page.group.machines.len(),
        );
        let devices = crate::i18n::counted(
            "group.summary.device_one",
            "group.summary.devices",
            device_rows(&page.group).len(),
        );
        let rename = page.clone();
        kids!(
            hstack()
                .fill_width()
                .gap(4.0)
                .items_center()
                .dbg("group-detail"),
            block()
                .min_width(0.0)
                .text_body(compact, cx)
                .font_semibold()
                .child(fade_text(page.group.name.clone())),
            block()
                .fixed()
                .text_body(compact, cx)
                .ink(cx.theme().muted_foreground)
                .child(format!("· {machines} · {devices}")),
            if page.speaks_groups => quiet_action(
                Button::new_dbg("group-rename").label(tr!("machines.label.rename")),
                compact, cx
            )
            .on_activate(move |_, window, cx| open_rename(&rename, window, cx))
        )
        .widget()
    }

    fn invitation(
        &mut self,
        page: &Page,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let id = page.group.id.clone();
        let live = page.spaces.read(cx).group_invitation(&id, cx);
        super::sync_countdown(&mut self.ticker, live.is_some(), cx);
        let none = live.is_none();
        let live =
            crate::motion::shown(ss!("group-invitation-{id}"), live, window, cx).map(|shown| {
                let (invitation, remaining) = &shown.value;
                let issuer = page
                    .group
                    .machines
                    .iter()
                    .find(|machine| machine.id == invitation.by);
                let title = issuer.map_or(invitation.by.as_str(), |issuer| issuer.title());
                let reached = issuer.and_then(|issuer| spaces_on(page, issuer, cx));
                let revoke = quiet_action(
                    Button::new_dbg("group-invitation-revoke").label(tr!("remote.invite.revoke")),
                    compact,
                    cx,
                );
                let revoke = match reached {
                    Some(spaces) => revoke.on_activate(clone_move!(id => move |_, window, cx| {
                        act_in(&spaces, &id, GroupAction::RevokeInvitation, window, cx)
                    })),
                    None => revoke.unavailable(ts!("invitation.issuer_away", name = title)),
                };
                shown.fold(access::invitation_card(
                    &invitation.url,
                    *remaining,
                    Some(title.to_owned().into()),
                    vec![revoke],
                    self.motion
                        .reflow_in("group-invitation-qr", u64::from(compact), window, cx),
                    compact,
                    window,
                    cx,
                ))
            });
        let none = crate::motion::fold_if(
            ss!("group-invitation-none-{id}"),
            none,
            window,
            cx,
            |_, cx| {
                let create =
                    outlined_action(Button::new_dbg("group-invitation-create"), compact, cx)
                        .label(t!("invitation.create"));
                let spaces = issuer(page, cx);
                let create = create.on_activate(move |_, window, cx| {
                    act_in(&spaces, &id, GroupAction::NewInvitation, window, cx)
                });
                access::no_invitation_row(create, compact, cx)
            },
        );
        flat_section(
            t!("invitation.section"),
            Vec::new(),
            live.into_iter().chain(none).collect(),
            cx,
        )
        .widget()
    }

    fn choice(&self, page: &Page, machine: &str, compact: bool, cx: &mut ModelCx<Self>) -> Widget {
        let access = page.access();
        let default = page.roles.unwrap_or_default();
        let label = match access.choice {
            GroupChoice::Follow => ts!("choice.follow"),
            GroupChoice::Closed => ts!("choice.closed"),
            GroupChoice::Custom => ts!("choice.custom"),
        };
        let editing = self.editing;
        let section = cx.owner().downgrade();
        let opened = section.clone();
        let title = SmolStr::from(ts!(
            "choice.title",
            machine = machine,
            group = page.group.name.clone()
        ));
        let page = page.clone();
        crate::material::overlay_popover("group-choice-popover", cx)
            .anchor(crate::scene::Anchor::TopRight)
            .bottom_sheet_if(compact, title.clone())
            .trigger(
                outlined_action(Button::new_dbg("group-choice"), compact, cx)
                    .aria_label(format!("{title}: {label}"))
                    .child(fade_text(label))
                    .child(muted_icon(IconName::ChevronDown, cx)),
            )
            .on_open_change(move |open, _, cx| {
                if *open {
                    let _ = opened.update(cx, |section, cx| {
                        section.editing = false;
                        cx.changed();
                    });
                }
            })
            .content(move |_, window, cx| {
                let popover = cx.owner().downgrade();
                if editing {
                    let set: SetRoles = Rc::new(move |roles, window, cx| {
                        page.act(
                            GroupAction::SetAccess(GroupAccess {
                                choice: GroupChoice::Custom,
                                custom: Some(roles),
                            }),
                            window,
                            cx,
                        );
                    });
                    let roles = default.towards(GroupAccess {
                        choice: GroupChoice::Custom,
                        ..access
                    });
                    let rows =
                        access::access_rows("group-access", roles, Some(&set), compact, window, cx);
                    return kids!(
                        vstack()
                            .dbg("group-custom-block")
                            .pad(cx.theme().tokens.spacing.md)
                            .when(!compact, |block| block.width(BLOCK_WIDTH)),
                        if !compact => block()
                            .pad_bottom(4.0)
                            .text_body(false, cx)
                            .font_semibold()
                            .child(fade_text(title.clone())),
                        rows
                    )
                    .widget();
                }
                let item = |choice: GroupChoice,
                            id: &'static str,
                            label: SmolStr,
                            values: Option<SmolStr>,
                            cx: &ClientUi| {
                    let (page, popover, section) = (page.clone(), popover.clone(), section.clone());
                    kids!(
                        crate::material::accessible_clickable(
                            crate::material::menu_item_frame(
                                compact,
                                crate::material::ItemFill::Hover,
                                cx,
                            ),
                            id,
                            fuju::Role::MenuItem,
                            label.clone(),
                            cx,
                        )
                        .dbg(id)
                        .aria_selected(access.choice == choice)
                        .fill_width()
                        .items_center()
                        .pointer()
                        .on_activate(move |_, window, cx| {
                            if access.choice != choice {
                                let custom = match choice {
                                    GroupChoice::Custom => Some(default.towards(GroupAccess {
                                        choice,
                                        ..access
                                    })),
                                    _ => access.custom,
                                };
                                page.act(
                                    GroupAction::SetAccess(GroupAccess { choice, custom }),
                                    window,
                                    cx,
                                );
                            }
                            if choice == GroupChoice::Custom {
                                if let Some(popover) = popover.upgrade() {
                                    let focus = crate::scene::Focusable::focus_handle(popover.read(cx), cx);
                                    window.focus(&focus, cx);
                                }
                                let _ = section.update(cx, |section, cx| {
                                    section.editing = true;
                                    cx.changed();
                                });
                            } else {
                                let _ = popover.update(cx, |state, cx| state.dismiss(window, cx));
                            }
                        }),
                        block()
                            .fixed()
                            .width(16.)
                            .child_if(access.choice == choice, || Icon::new(IconName::Check)),
                        kids!(
                            vstack().grow_min().gap(2.0),
                            block().text_body(compact, cx).font_medium().child(label),
                            ..values
                                .map(|values| crate::typography::secondary(values, compact, cx))
                        ),
                        if choice == GroupChoice::Custom && access.custom.is_some() => block()
                            .fixed()
                            .text_secondary(compact, cx)
                            .child(t!("choice.edit"))
                    )
                };
                let custom = access.custom.map(|_| {
                    access::roles_words(default.towards(GroupAccess {
                        choice: GroupChoice::Custom,
                        ..access
                    }))
                });
                let custom_label = if custom.is_some() {
                    t!("choice.custom")
                } else {
                    t!("choice.customize")
                };
                kids!(
                    vstack()
                        .id("group-choices")
                        .role(fuju::Role::Menu)
                        .pad(4.0)
                        .gap(2.0)
                        .when(!compact, |menu| menu.min_width(CHOICE_WIDTH)),
                    item(
                        GroupChoice::Follow,
                        "group-choice-follow",
                        t!("choice.follow").into(),
                        Some(access::roles_words(default)),
                        cx,
                    ),
                    item(
                        GroupChoice::Closed,
                        "group-choice-closed",
                        t!("choice.closed").into(),
                        None,
                        cx,
                    ),
                    block().height(1.).margin_y(4.0).background(cx.theme().border),
                    item(
                        GroupChoice::Custom,
                        "group-choice-custom",
                        custom_label.into(),
                        custom,
                        cx,
                    )
                )
                .widget()
            })
            .widget()
    }

    fn machine_row(
        &self,
        page: &Page,
        row: &MachineRow,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let machine = &row.machine;
        let id = machine.id.as_str();
        let chooses = page.own && page.speaks_groups && machine.this_machine;
        let effective = page
            .roles
            .filter(|_| machine.this_machine)
            .map(|roles| roles.towards(page.access()));
        let closed =
            effective.map_or_else(|| access::closed_to_group(machine), |roles| roles.invisible);
        let values = match effective {
            Some(roles) => (!closed).then(|| access::roles_words(roles)),
            None => access::machine_words(machine),
        };
        let tag = |name: &str, label: SmolStr, cx: &ClientUi| {
            tag(label, cx).dbg(format!("group-machine-{name}-{id}"))
        };
        let face = access::machine_face(machine, row.marked_this);
        let version = machine.version.as_ref().map(|version| {
            super::version_label(&version.app_version, version.protocol_version).into()
        });
        let lines = values
            .into_iter()
            .chain(version)
            .chain(row.line.clone())
            .map(|line| crate::typography::secondary(line, compact, cx));
        let identity = kids!(
            hstack().fill_width().grow_min().gap(10.).items_center(),
            access::machine_square(&face, compact, cx),
            kids!(
                vstack().grow_min(),
                kids!(
                    hstack().fill_width().gap(4.0).flex_wrap().items_center(),
                    block()
                        .min_width(0.0)
                        .text_body(compact, cx)
                        .font_medium()
                        .child(fade_text(machine.title().to_owned())),
                    if row.marked_this => tag("this", t!("machines.this").into(), cx),
                    if closed => tag("closed", tr!("remote.access.closed").into(), cx),
                    if row.shown_here == Some(false) => tag("hidden", t!("machines.hidden").into(), cx)
                ),
                ..lines
            )
        );
        let update = row.update.clone().map(|(version, now)| {
            let label = if now {
                ts!("machines.update.now")
            } else {
                ts!("machines.update.action", version = version.clone())
            };
            let machine = machine.clone();
            outlined_action(
                Button::new_dbg(ss!("group-machine-update-{id}")),
                compact,
                cx,
            )
            .label(label)
            .on_activate(cx.handler(move |section, _, _, cx| {
                section.update_machine(&machine, version.clone(), now, cx)
            }))
        });
        let controls = if chooses {
            self.choice(page, machine.title(), compact, cx)
        } else {
            kids!(
                hstack().fixed().gap(10.).items_center(),
                ..row.shown_here.map(|shown| show_here(&machine.id, shown)),
                machine_menu(page, row, compact)
            )
            .widget()
        };
        kids!(
            flat_row(hstack().items_center(), compact, cx).dbg(format!("group-machine-{id}")),
            identity,
            ..update,
            controls
        )
        .widget()
    }

    fn machines(
        &self,
        page: &Page,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let rows: Vec<_> = page
            .group
            .machines
            .iter()
            .map(|machine| (SmolStr::from(machine.id.clone()), self.row(machine, cx)))
            .collect();
        let offered: Vec<_> = rows
            .iter()
            .filter_map(|(_, row)| match &row.update {
                Some((version, false)) => Some((row.machine.clone(), version.clone())),
                _ => None,
            })
            .collect();
        let offered = crate::motion::shown(
            ss!("group-updates-{}", page.group.id),
            (offered.len() > 1).then_some(offered),
            window,
            cx,
        )
        .map(|shown| shown.fold(self.update_all_row(shown.value.clone(), compact, cx)));
        let switched = rows.iter().any(|(_, row)| row.shown_here.is_some());
        let rows = crate::motion::keyed(
            ss!("group-machines-{}", page.group.id),
            rows,
            window,
            cx,
            |_, row, _, cx| self.machine_row(page, row, compact, cx),
        )
        .render(vstack().fill_width());
        let actions = if switched {
            vec![
                block()
                    .fixed()
                    .pad_right(MENU_WIDTH + 10.)
                    .child(t!("machines.show_here"))
                    .widget(),
            ]
        } else {
            Vec::new()
        };
        let rows = offered.into_iter().chain([rows]).collect();
        flat_section(t!("machines.section"), actions, rows, cx).widget()
    }

    fn update_all_row(
        &self,
        offered: Vec<(GroupMachineInfo, String)>,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let title = offered
            .first()
            .map(|(_, version)| super::updates::title(offered.len(), version));
        kids!(
            flat_row(hstack().items_center(), compact, cx).dbg("group-updates"),
            block().grow_min().text_body(compact, cx).children(title),
            outlined_action(Button::new_dbg("group-update-all"), compact, cx)
                .label(tr!("hosts.updates.all"))
                .on_activate(cx.handler(move |section, _, _, cx| {
                    for (machine, version) in &offered {
                        section.update_machine(machine, version.clone(), false, cx);
                    }
                }))
        )
    }

    fn devices(
        &self,
        page: &Page,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let devices = device_rows(&page.group);
        let shown = crate::motion::shown(
            ss!("group-devices-{}", page.group.id),
            (!devices.is_empty()).then_some(devices),
            window,
            cx,
        )?;
        let rows = shown
            .value
            .iter()
            .map(|device| (SmolStr::from(device.id.clone()), device.clone()));
        let rows = crate::motion::keyed(
            ss!("group-device-rows-{}", page.group.id),
            rows,
            window,
            cx,
            |_, device, _, cx| {
                let id = device.id.clone();
                let brought = device
                    .brought_by
                    .clone()
                    .map(|by| ts!("devices.brought", machine = by).into());
                let (admit, remove, removed) = (page.clone(), page.clone(), device.clone());
                kids!(
                    flat_row(hstack().items_center(), compact, cx)
                        .dbg(format!("group-device-{id}")),
                    flat_labels(device.label.clone(), brought, compact, cx),
                    kids!(
                        hstack().fixed().gap(8.0).items_center(),
                        if device.declined => outlined_action(Button::new_dbg(ss!("group-admit-{id}")), compact, cx)
                            .label(t!("devices.admit"))
                            .on_activate(clone_move!(id => move |_, window, cx| {
                                admit.act(GroupAction::Admit(id.clone()), window, cx);
                            })),
                        quiet_action(
                            Button::new_dbg(ss!("group-device-remove-{id}"))
                                .label(t!("remove_device.action")),
                            compact, cx
                        )
                            .on_activate(move |_, window, cx| {
                                confirm_device_removal(&remove, &removed, window, cx)
                            })
                    )
                )
            },
        )
        .render(vstack().fill_width());
        Some(
            shown.fold(
                flat_section(t!("devices.section"), Vec::new(), vec![rows], cx)
                    .pad_top(section_gap(cx)),
            ),
        )
    }

    fn leave(&self, page: &Page, compact: bool, cx: &ClientUi) -> Widget {
        let label = SmolStr::from(ts!("leave", name = page.group.name.clone()));
        let page = page.clone();
        let leave = outlined_action(Button::new_dbg("group-leave"), compact, cx)
            .ink(cx.theme().danger_foreground)
            .label(label)
            .on_activate(move |_, window, cx| {
                let leaving = page.clone();
                super::confirm_destructive(
                    ts!("leave_title", name = page.group.name.clone()),
                    ts!("leave_description"),
                    ts!("leave_action"),
                    move |window, cx| leaving.act(GroupAction::Leave, window, cx),
                    window,
                    cx,
                );
            });
        flat_row(hstack().items_center().justify_end(), compact, cx)
            .child(leave)
            .widget()
    }

    fn detail(
        &mut self,
        page: &Page,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let gap = section_gap(cx);
        let heading = self.heading(page, compact, cx);
        let invitation = if page.speaks_groups {
            Some(
                block()
                    .pad_top(gap)
                    .child(self.invitation(page, compact, window, cx)),
            )
        } else {
            super::sync_countdown(&mut self.ticker, false, cx);
            None
        };
        let machines = self.machines(page, compact, window, cx);
        let devices = self.devices(page, compact, window, cx);
        kids!(
            vstack().fill_width().pad_top(gap),
            heading,
            ..invitation,
            block().pad_top(gap).child(machines),
            ..devices,
            if page.own => block().pad_top(gap).child(self.leave(page, compact, cx))
        )
    }
}

impl crate::scene::Component for GroupSection {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let compact = crate::window_seam::window_is_compact(window, cx);
        if let Some(group) = crate::shell::take_requested_group(cx) {
            choose(group, cx);
        }
        let spaces = (self.resolve)(&self.store, cx);
        self.observer.watch(spaces.as_ref(), cx);
        let section = on_actions!(
            vstack().fill_width().dbg("group-section"),
            cx => Self::on_label, Self::on_icon, Self::on_remove
        );
        let Some(spaces) = spaces else {
            super::sync_countdown(&mut self.ticker, false, cx);
            return section.child(super::spaces::unavailable(&self.store, cx));
        };
        if !spaces.read(cx).loaded() {
            super::sync_countdown(&mut self.ticker, false, cx);
            return section;
        }
        let own = access::own_interface(&self.store, cx);
        let bar = self.bar(&spaces, own, compact, cx);
        let page = self.page(cx);
        if page.is_none() {
            super::sync_countdown(&mut self.ticker, false, cx);
        }
        let detail = page.map(|page| self.detail(&page, compact, window, cx));
        kids!(section, bar, ..detail)
    }
}

fn spaces_on(page: &Page, machine: &GroupMachineInfo, cx: &mut ClientUi) -> Option<Model<Spaces>> {
    if machine.this_machine {
        return Some(page.spaces.clone());
    }
    let machine = crate::machines::machine(&machine.id, cx);
    let store = machine.store.filter(|_| machine.connected)?;
    super::spaces::for_store(&store, cx)
}

fn issuer(page: &Page, cx: &mut ClientUi) -> Model<Spaces> {
    let accepts = page
        .roles
        .is_some_and(|roles| !roles.towards(page.access()).invisible);
    if accepts {
        return page.spaces.clone();
    }
    page.group
        .machines
        .iter()
        .filter(|machine| {
            !machine.this_machine
                && !access::closed_to_group(machine)
                && machine.device_access.is_some()
        })
        .find_map(|machine| spaces_on(page, machine, cx))
        .unwrap_or_else(|| page.spaces.clone())
}

fn show_here(id: &str, shown: bool) -> Widget {
    let host_id = id.to_owned();
    Switch::new(ss!("group-machine-show-{id}"))
        .small()
        .aria_label(t!("machines.show_here"))
        .checked(shown)
        .on_activate(move |shown: &bool, window, cx| {
            let request = cx.global::<ClientAttachment>().requester();
            request(
                HostRequest::Hide {
                    host_id: host_id.clone(),
                    hidden: !*shown,
                },
                window,
                cx,
            );
            window.refresh();
        })
        .widget()
}

fn machine_menu(page: &Page, row: &MachineRow, compact: bool) -> impl IntoWidget {
    let id = row.machine.id.clone();
    let takes_icon = page.speaks_groups;
    let removable = !row.machine.this_machine;
    Button::new_dbg(ss!("group-machine-menu-{id}"))
        .ghost_compact()
        .width(MENU_WIDTH)
        .icon(IconName::Ellipsis)
        .aria_label(tr_s!("hosts.actions", name = row.machine.title()))
        .dropdown_menu(move |menu, _, _| {
            let menu = menu
                .menu(tr_s!("machines.label.set"), SetMachineLabel(id.clone()))
                .when(takes_icon, |menu| {
                    menu.menu(tr_s!("machines.icon.set"), SetMachineIcon(id.clone()))
                });
            menu.when(removable, |menu| {
                menu.separator()
                    .menu(ts!("machines.remove_from"), RemoveMachine(id.clone()))
            })
        })
        .touch(compact)
}

fn confirm_device_removal(
    page: &Page,
    device: &DeviceRow,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let (page, id) = (page.clone(), device.id.clone());
    super::confirm_destructive(
        ts!("remove_device.title", name = device.label.clone()),
        ts!("remove_device.description", group = page.group.name.clone()),
        ts!("remove_device.action"),
        move |window, cx| {
            if page.speaks_groups {
                page.act(GroupAction::RemoveDevice(id.clone()), window, cx);
            } else {
                let task = page.spaces.update(cx, |spaces, cx| {
                    spaces.act_hosting(HostingAction::RevokeDevice(id.clone()), cx)
                });
                report("group.failed", task, window, cx);
            }
        },
        window,
        cx,
    );
}

fn brings_devices(spaces: &Model<Spaces>, cx: &ClientUi) -> bool {
    spaces.read(cx).devices().iter().any(|device| {
        device.access == DeviceAccess::Full && tcode_client::pairing::valid_host_id(&device.id)
    })
}

fn brought_line(compact: bool, cx: &ClientUi) -> Widget {
    crate::typography::secondary(t!("brought"), compact, cx)
        .dbg("group-brought")
        .widget()
}

fn create(spaces: &Model<Spaces>, name: String, window: &mut Surface, cx: &mut ClientUi) {
    use crate::WindowSpawnExt as _;
    let before: Vec<String> = spaces
        .read(cx)
        .groups()
        .iter()
        .map(|group| group.id.clone())
        .collect();
    let task = spaces.update(cx, |spaces, cx| {
        spaces.act_group(GroupAction::Create { name }, cx)
    });
    window.spawn_then(
        cx,
        task,
        move |result: Result<HostingState, String>, window, cx| match result {
            Ok(state) => {
                let made = state
                    .groups
                    .into_iter()
                    .chain(state.group)
                    .find(|group| !before.contains(&group.id));
                if let Some(group) = made {
                    choose(group.id, cx);
                }
            }
            Err(error) => window.notify_error(t!("failed", error = error), cx),
        },
    );
}

pub(super) fn open_create(spaces: Model<Spaces>, window: &mut Surface, cx: &mut ClientUi) {
    let name = cx.model(|cx| InputState::new(window, cx).placeholder(t!("create.placeholder")));
    let brings = brings_devices(&spaces, cx);
    open_input_dialog(
        (
            "group-create",
            ts!("create.title"),
            t!("create.confirm").into(),
        ),
        name,
        brings.then(|| {
            (
                Some("group-create-dialog"),
                Rc::new(brought_line) as Rc<dyn Fn(bool, &ClientUi) -> Widget>,
            )
        }),
        move |typed, window, cx| {
            if typed.is_empty() {
                return false;
            }
            create(&spaces, typed, window, cx);
            true
        },
        window,
        cx,
    );
}

fn open_rename(page: &Page, window: &mut Surface, cx: &mut ClientUi) {
    let name = cx.model(|cx| InputState::new(window, cx).default_value(page.group.name.clone()));
    let page = page.clone();
    open_input_dialog(
        (
            "group-rename",
            ts!("rename.title"),
            tr!("machines.label.save").into(),
        ),
        name,
        None,
        move |typed, window, cx| {
            if typed.is_empty() {
                return false;
            }
            page.act(GroupAction::Rename { name: typed }, window, cx);
            true
        },
        window,
        cx,
    );
}

pub(super) fn open_remove_machine(
    spaces: Model<Spaces>,
    machine: &GroupMachineInfo,
    group: &GroupInfo,
    modern: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let id = machine.id.clone();
    let title = machine.title().to_owned();
    let names: std::collections::HashMap<String, String> = group
        .machines
        .iter()
        .map(|machine| (machine.id.clone(), machine.title().to_owned()))
        .collect();
    let acting = group
        .machines
        .iter()
        .find(|machine| machine.this_machine)
        .map(|machine| machine.id.clone());
    let here = cx
        .try_global::<super::ClientAttachment>()
        .and_then(|attachment| attachment.host().device_id().ok());
    let devices: Vec<(String, String)> = if modern {
        group
            .devices
            .iter()
            .filter(|device| {
                !(device.window && device.brought_by.is_some() && device.brought_by == acting)
            })
            .map(|device| {
                let label = super::device_label(&device.name, device.platform.as_deref());
                let brought = device
                    .brought_by
                    .as_ref()
                    .map(|by| names.get(by).cloned().unwrap_or_else(|| by.clone()));
                let label = match (device.window, brought) {
                    _ if here.as_deref() == Some(device.id.as_str()) => {
                        ts!("remove_machine.this_device", device = label)
                    }
                    (true, Some(by)) => ts!("remove_machine.window", device = label, machine = by),
                    (false, Some(by)) => {
                        ts!("remove_machine.brought", device = label, machine = by)
                    }
                    (_, None) => label,
                };
                (device.id.clone(), label)
            })
            .collect()
    } else {
        Vec::new()
    };
    let paired: std::collections::HashMap<String, u64> = spaces
        .read(cx)
        .devices()
        .iter()
        .map(|device| (device.id.clone(), device.created_unix))
        .collect();
    let now = crate::time::now_local(cx);
    let devices: Vec<(String, String)> = devices
        .iter()
        .map(|(id, label)| {
            let shared = devices.iter().filter(|(_, other)| other == label).count() > 1;
            let label = match paired.get(id) {
                Some(at) if shared => ts!(
                    "remove_machine.paired",
                    device = label.as_str(),
                    when = crate::time::format_moment(*at, now)
                ),
                _ if shared => ts!(
                    "remove_machine.id",
                    device = label.as_str(),
                    id = id.chars().take(8).collect::<String>()
                ),
                _ => label.clone(),
            };
            (id.clone(), label)
        })
        .collect();
    let chosen: Rc<std::cell::RefCell<std::collections::BTreeSet<String>>> =
        Rc::new(std::cell::RefCell::new(
            group
                .devices
                .iter()
                .filter(|device| modern && device.brought_by.as_deref() == Some(id.as_str()))
                .map(|device| device.id.clone())
                .collect(),
        ));
    let group_id = group.id.clone();
    let submit: Submit = Rc::new(clone_move!(chosen, id => move |window, cx| {
        let action = if modern {
            let devices = chosen.borrow();
            GroupAction::RemoveMachineAndDevices {
                machine: id.clone(),
                devices: devices.iter().cloned().collect(),
            }
        } else {
            GroupAction::RemoveMachine(id.clone())
        };
        act_in(&spaces, &group_id, action, window, cx);
        true
    }));
    window.open_dialog(cx, move |dialog, _, _| {
        let chosen = chosen.clone();
        let devices = devices.clone();
        let title = title.clone();
        submit_actions(
            dialog
                .title(ts!("machines.remove_title", name = title.as_str()))
                .content(move |content, window, cx| {
                    let compact = crate::window_seam::window_is_compact(window, cx);
                    let rows = devices.iter().map(|(device, label)| {
                        let toggled = chosen.clone();
                        let device = device.clone();
                        Checkbox::new(ss!("group-remove-device-{device}"))
                            .dbg(format!("group-remove-device-{device}"))
                            .label(label.clone())
                            .checked(chosen.borrow().contains(&device))
                            .on_activate(move |checked: &bool, window, _| {
                                let mut chosen = toggled.borrow_mut();
                                if *checked {
                                    chosen.insert(device.clone());
                                } else {
                                    chosen.remove(&device);
                                }
                                window.refresh();
                            })
                    });
                    content.child(kids!(
                        vstack().gap(12.0).dbg("group-remove-machine"),
                        if !devices.is_empty() => crate::typography::secondary(
                            t!("remove_machine.devices"),
                            compact,
                            cx
                        ),
                        ..rows
                    ))
                }),
            "group-remove-machine",
            t!("machines.remove").into(),
            submit.clone(),
        )
    });
}

pub(crate) fn open_label(
    spaces: Model<Spaces>,
    groups: Vec<String>,
    id: &str,
    name: &str,
    label: Option<&str>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let id = id.to_owned();
    open_mark(
        spaces,
        groups,
        (
            "group-label",
            tr_s!("machines.label.title", name = label.unwrap_or(name)),
        ),
        name.to_owned(),
        label,
        move |label| GroupAction::SetLabel {
            machine: id.clone(),
            label,
        },
        window,
        cx,
    );
}

pub(crate) fn open_icon(
    spaces: Model<Spaces>,
    groups: Vec<String>,
    machine: &GroupMachineInfo,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let id = machine.id.clone();
    open_mark(
        spaces,
        groups,
        (
            "group-icon",
            tr_s!("machines.icon.title", name = machine.title()),
        ),
        match MachineFace::named(machine.title(), None) {
            MachineFace::Text(text) => text.into(),
            MachineFace::Glyph(_) => String::new(),
        },
        machine.icon.as_deref(),
        move |icon| GroupAction::SetIcon {
            machine: id.clone(),
            icon,
        },
        window,
        cx,
    );
}

#[allow(clippy::too_many_arguments)]
fn open_mark(
    spaces: Model<Spaces>,
    groups: Vec<String>,
    (dialog, title): (&'static str, String),
    unset: String,
    current: Option<&str>,
    action: impl Fn(Option<String>) -> GroupAction + 'static,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let field = cx.model(|cx| {
        InputState::new(window, cx)
            .placeholder(unset)
            .default_value(current.unwrap_or_default().to_owned())
    });
    open_input_dialog(
        (dialog, title, tr!("machines.label.save").into()),
        field,
        None,
        move |typed, window, cx| {
            let action = action((!typed.is_empty()).then_some(typed));
            let task = spaces.update(cx, |spaces, cx| spaces.act_in_groups(&groups, action, cx));
            report("group.failed", task, window, cx);
            true
        },
        window,
        cx,
    );
}

pub(super) fn act_in(
    spaces: &Model<Spaces>,
    group: &str,
    action: GroupAction,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let task = spaces.update(cx, |spaces, cx| {
        spaces.act_in_groups(&[group.to_owned()], action, cx)
    });
    report("group.failed", task, window, cx);
}

#[cfg(test)]
mod tests;
