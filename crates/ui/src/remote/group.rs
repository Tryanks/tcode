use crate::ui_prelude::*;
use std::rc::Rc;

use gpui::{Global, Task};
use gpui_base::StyledExt as _;
use tcode_protocol::{
    DeviceAccess, GroupAccess, GroupAction, GroupChoice, GroupInfo, GroupMachineInfo, HostedDevice,
    HostingAction, HostingState, MachineRoles,
};

use super::access::{self, SetRoles};
use super::spaces::{Resolve, Spaces, SpacesObserver};
use super::updates::{MachineUpdates, Offer, offer, reason_line};
use super::{ClientAttachment, HostRequest, Submit, open_input_dialog, report, submit_actions};
use crate::material::{
    flat_labels, flat_note, flat_row, flat_section, group_chip, quiet_action, section_gap, tag,
};
use crate::overlay::Notification;
use crate::store::WorkspaceStore;
use crate::widgets::checkbox::Checkbox;
use crate::widgets::input::{Input, InputState};
use crate::widgets::menu::DropdownMenu as _;
use crate::widgets::switch::Switch;

crate::tr_scope!("group.");

crate::actions!(tcode_group =>
    struct SetMachineLabel(String);
    struct SetMachineIcon(String);
    struct UpdateMachine { machine: String, version: String, now: bool }
    struct RemoveMachine(String);
);

const BLOCK_WIDTH: f32 = 460.;
const MENU_WIDTH: f32 = 28.;
const CHOICE_WIDTH: f32 = 280.;

#[derive(Default)]
struct Chosen(Option<String>);

impl Global for Chosen {}

pub(crate) fn choose(group: String, cx: &mut App) {
    cx.set_global(Chosen(Some(group)));
}

pub(crate) struct GroupSection {
    store: Entity<WorkspaceStore>,
    resolve: Resolve,
    observer: SpacesObserver,
    updates: Entity<MachineUpdates>,
    ticker: Option<Task<()>>,
    editing: bool,
    motion: crate::motion::owned::Owned,
    _subscriptions: [gpui::Subscription; 2],
}

#[derive(Clone)]
struct Page {
    spaces: Entity<Spaces>,
    group: GroupInfo,
    roles: Option<MachineRoles>,
    speaks_groups: bool,
    own: bool,
}

impl Page {
    fn access(&self) -> GroupAccess {
        self.group.access.unwrap_or_default()
    }

    fn act(&self, action: GroupAction, window: &mut Window, cx: &mut App) {
        act_in(&self.spaces, &self.group.id, action, window, cx);
    }
}

#[derive(Clone, PartialEq)]
struct MachineRow {
    machine: GroupMachineInfo,
    marked_this: bool,
    shown_here: Option<bool>,
    line: Option<SharedString>,
    update: Option<(String, bool)>,
}

#[derive(Clone, PartialEq)]
struct DeviceRow {
    id: String,
    label: SharedString,
    brought_by: Option<SharedString>,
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
        store: Entity<WorkspaceStore>,
        resolve: Resolve,
        cx: &mut Context<Self>,
    ) -> Self {
        let updates = MachineUpdates::shared(cx);
        cx.default_global::<Chosen>();
        Self {
            _subscriptions: [
                cx.observe(&updates, |_, _, cx| cx.notify()),
                cx.observe_global::<Chosen>(|_, cx| cx.notify()),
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

    fn page(&self, cx: &mut App) -> Option<Page> {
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

    fn offer(&self, machine: &GroupMachineInfo, latest: Option<&str>, cx: &App) -> Option<Offer> {
        if machine.this_machine && !self.store.read(cx).is_remote() {
            return None;
        }
        let accepts = machine.accepts_updates != Some(false);
        offer(machine.version.as_ref()?, accepts, latest?)
    }

    fn row(&self, machine: &GroupMachineInfo, cx: &App) -> MachineRow {
        let marked_this = if self.store.read(cx).is_remote() {
            crate::machines::is_local(&machine.id, cx)
        } else {
            machine.this_machine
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

    fn machine_of(&self, id: &str, cx: &mut App) -> Option<(Page, GroupMachineInfo)> {
        let page = self.page(cx)?;
        let machine = page
            .group
            .machines
            .iter()
            .find(|machine| machine.id == id)?
            .clone();
        Some((page, machine))
    }

    fn on_label(&mut self, action: &SetMachineLabel, window: &mut Window, cx: &mut Context<Self>) {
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

    fn on_icon(&mut self, action: &SetMachineIcon, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((page, machine)) = self.machine_of(&action.0, cx) {
            open_icon(page.spaces, vec![page.group.id], &machine, window, cx);
        }
    }

    fn on_remove(&mut self, action: &RemoveMachine, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((page, machine)) = self.machine_of(&action.0, cx) {
            let modern = page.roles.is_some();
            open_remove_machine(page.spaces, &machine, &page.group, modern, window, cx);
        }
    }

    fn on_update(&mut self, action: &UpdateMachine, _: &mut Window, cx: &mut Context<Self>) {
        let Some((_, machine)) = self.machine_of(&action.machine, cx) else {
            return;
        };
        let store = self.store.downgrade();
        let id = (!machine.this_machine).then(|| machine.id.clone());
        let ask = Rc::new(
            move |request: tcode_protocol::UpdateRequest, cx: &mut gpui::AsyncApp| {
                let asked = store.update(cx, |store, cx| {
                    store.update_machine(id.as_deref(), request, cx)
                });
                Box::pin(async move { asked.map_err(|error| error.to_string())?.await }) as _
            },
        );
        let (version, now) = (action.version.clone(), action.now);
        self.updates.update(cx, |updates, cx| {
            updates.start(machine.id, version, now, ask, cx);
        });
    }

    fn bar(&self, spaces: &Entity<Spaces>, own: bool, cx: &mut Context<Self>) -> AnyElement {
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
                    .on_click(move |_, _, cx| choose(id.clone(), cx))
            })
            .collect();
        if chips.is_empty() && !own {
            return flat_note(t!("none"), false, cx).into_any_element();
        }
        kids!(
            h_flex().w_full().flex_wrap().gap_2().items_center(),
            ..chips,
            div().flex_1(),
            if own => Button::new_dbg("group-create")
                .ghost_outline_compact()
                .label(t!("create.action"))
                .on_click(clone_move!(spaces => move |_, window, cx| {
                    open_create(spaces.clone(), window, cx)
                })),
            if own => Button::new_dbg("group-join")
                .ghost_outline_compact()
                .label(t!("join.action"))
                .on_click(clone_move!(spaces => move |_, window, cx| {
                    open_join(spaces.clone(), window, cx)
                }))
        )
        .into_any_element()
    }

    fn heading(&self, page: &Page, compact: bool, cx: &App) -> AnyElement {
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
            h_flex()
                .w_full()
                .gap_1()
                .items_center()
                .dbg("group-detail"),
            div()
                .min_w_0()
                .text_body(compact, cx)
                .font_semibold()
                .child(fade_text(page.group.name.clone())),
            div()
                .flex_none()
                .text_body(compact, cx)
                .text_color(cx.theme().muted_foreground)
                .child(format!("· {machines} · {devices}")),
            if page.speaks_groups => quiet_action(
                Button::new_dbg("group-rename").label(tr!("machines.label.rename")),
                cx
            )
            .on_click(move |_, window, cx| open_rename(&rename, window, cx))
        )
        .into_any_element()
    }

    fn invitation(
        &mut self,
        page: &Page,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
                    cx,
                );
                let revoke = match reached {
                    Some(spaces) => revoke.on_click(clone_move!(id => move |_, window, cx| {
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
                let create = Button::new_dbg("group-invitation-create")
                    .ghost_outline_compact()
                    .label(t!("invitation.create"));
                let create = match issuer(page, cx) {
                    Some(spaces) => create.on_click(move |_, window, cx| {
                        act_in(&spaces, &id, GroupAction::NewInvitation, window, cx)
                    }),
                    None => create.unavailable(ts!("invitation.no_issuer")),
                };
                access::no_invitation_row(create, compact, cx)
            },
        );
        flat_section(
            t!("invitation.section"),
            Vec::new(),
            live.into_iter().chain(none).collect(),
            cx,
        )
        .into_any_element()
    }

    fn choice(
        &self,
        page: &Page,
        machine: &str,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let access = page.access();
        let default = page.roles.unwrap_or_default();
        let label = match access.choice {
            GroupChoice::Follow => ts!("choice.follow"),
            GroupChoice::Closed => ts!("choice.closed"),
            GroupChoice::Custom => ts!("choice.custom"),
        };
        let editing = self.editing;
        let section = cx.entity().downgrade();
        let opened = section.clone();
        let title = SharedString::from(ts!(
            "choice.title",
            machine = machine,
            group = page.group.name.clone()
        ));
        let page = page.clone();
        crate::material::overlay_popover("group-choice-popover", cx)
            .anchor(gpui::Anchor::TopRight)
            .bottom_sheet_if(compact, title.clone())
            .trigger(
                Button::new_dbg("group-choice")
                    .ghost_outline_compact()
                    .child(fade_text(label))
                    .child(muted_icon(IconName::ChevronDown, cx)),
            )
            .on_open_change(move |_, _, cx| {
                let _ = opened.update(cx, |section, cx| {
                    section.editing = false;
                    cx.notify();
                });
            })
            .content(move |_, window, cx| {
                let popover = cx.entity().downgrade();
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
                        v_flex()
                            .dbg("group-custom-block")
                            .p(cx.theme().tokens.spacing.md)
                            .when(!compact, |block| block.w(px(BLOCK_WIDTH))),
                        if !compact => div()
                            .pb_1()
                            .text_body(false, cx)
                            .font_semibold()
                            .child(fade_text(title.clone())),
                        rows
                    )
                    .into_any_element();
                }
                let item = |choice: GroupChoice,
                            id: &'static str,
                            label: SharedString,
                            values: Option<SharedString>,
                            cx: &App| {
                    let (page, popover, section) = (page.clone(), popover.clone(), section.clone());
                    kids!(
                        crate::material::accessible_clickable(
                            crate::material::menu_item_frame(
                                compact,
                                crate::material::ItemFill::Hover,
                                cx,
                            ),
                            id,
                            gpui::Role::MenuItem,
                            label.clone(),
                            cx,
                        )
                        .dbg(id)
                        .aria_selected(access.choice == choice)
                        .w_full()
                        .items_center()
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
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
                                let _ = section.update(cx, |section, cx| {
                                    section.editing = true;
                                    cx.notify();
                                });
                            } else {
                                let _ = popover.update(cx, |state, cx| state.dismiss(window, cx));
                            }
                        }),
                        div()
                            .flex_none()
                            .w(px(16.))
                            .child_if(access.choice == choice, || Icon::new(IconName::Check)),
                        kids!(
                            v_flex().grow_min().gap_0p5(),
                            div().text_body(compact, cx).font_medium().child(label),
                            ..values
                                .map(|values| crate::typography::secondary(values, compact, cx))
                        ),
                        if choice == GroupChoice::Custom && access.custom.is_some() => div()
                            .flex_none()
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
                    v_flex()
                        .id("group-choices")
                        .role(gpui::Role::Menu)
                        .p_1()
                        .gap_0p5()
                        .when(!compact, |menu| menu.min_w(px(CHOICE_WIDTH))),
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
                    div().h(px(1.)).my_1().bg(cx.theme().border),
                    item(
                        GroupChoice::Custom,
                        "group-choice-custom",
                        custom_label.into(),
                        custom,
                        cx,
                    )
                )
                .into_any_element()
            })
            .into_any_element()
    }

    fn machine_row(
        &self,
        page: &Page,
        row: &MachineRow,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
        let outdated = machine.device_access.is_none() && !(machine.this_machine && page.own);
        let tag = |name: &str, label: SharedString, cx: &App| {
            tag(label, cx).dbg(format!("group-machine-{name}-{id}"))
        };
        let face = access::machine_face(machine, row.marked_this);
        let lines = values
            .into_iter()
            .chain(row.line.clone())
            .map(|line| crate::typography::secondary(line, compact, cx));
        let identity = kids!(
            h_flex().w_full().grow_min().gap(px(10.)).items_center(),
            access::machine_square(&face, compact, cx),
            kids!(
                v_flex().grow_min(),
                kids!(
                    h_flex().w_full().gap_1().flex_wrap().items_center(),
                    div()
                        .min_w_0()
                        .text_body(compact, cx)
                        .font_medium()
                        .child(fade_text(machine.title().to_owned())),
                    if row.marked_this => tag("this", t!("machines.this").into(), cx),
                    if closed => tag("closed", tr!("remote.access.closed").into(), cx),
                    if row.shown_here == Some(false) => tag("hidden", t!("machines.hidden").into(), cx),
                    if outdated => tag("outdated", tr!("remote.needs_update").into(), cx)
                ),
                ..lines
            )
        );
        let controls = if chooses {
            self.choice(page, machine.title(), compact, cx)
        } else {
            kids!(
                h_flex().flex_none().gap(px(10.)).items_center(),
                ..row.shown_here.map(|shown| show_here(&machine.id, shown)),
                machine_menu(page, row, compact)
            )
            .into_any_element()
        };
        kids!(
            flat_row(h_flex().items_center(), compact, cx).dbg(format!("group-machine-{id}")),
            identity,
            controls
        )
        .into_any_element()
    }

    fn machines(
        &self,
        page: &Page,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows: Vec<_> = page
            .group
            .machines
            .iter()
            .map(|machine| {
                (
                    SharedString::from(machine.id.clone()),
                    self.row(machine, cx),
                )
            })
            .collect();
        let switched = rows.iter().any(|(_, row)| row.shown_here.is_some());
        let rows = crate::motion::keyed(
            ss!("group-machines-{}", page.group.id),
            rows,
            window,
            cx,
            |_, row, _, cx| self.machine_row(page, row, compact, cx),
        )
        .render(v_flex().w_full());
        let actions = if switched {
            vec![
                div()
                    .flex_none()
                    .pr(px(MENU_WIDTH + 10.))
                    .child(t!("machines.show_here"))
                    .into_any_element(),
            ]
        } else {
            Vec::new()
        };
        flat_section(t!("machines.section"), actions, vec![rows], cx).into_any_element()
    }

    fn devices(
        &self,
        page: &Page,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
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
            .map(|device| (SharedString::from(device.id.clone()), device.clone()));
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
                    flat_row(h_flex().items_center(), compact, cx)
                        .dbg(format!("group-device-{id}")),
                    flat_labels(device.label.clone(), brought, compact, cx),
                    kids!(
                        h_flex().flex_none().gap_2().items_center(),
                        if device.declined => Button::new_dbg(ss!("group-admit-{id}"))
                            .ghost_outline_compact()
                            .label(t!("devices.admit"))
                            .on_click(clone_move!(id => move |_, window, cx| {
                                admit.act(GroupAction::Admit(id.clone()), window, cx);
                            })),
                        quiet_action(
                            Button::new_dbg(ss!("group-device-remove-{id}"))
                                .label(t!("remove_device.action")),
                            cx
                        )
                            .on_click(move |_, window, cx| {
                                confirm_device_removal(&remove, &removed, window, cx)
                            })
                    )
                )
            },
        )
        .render(v_flex().w_full());
        Some(shown.fold(
            flat_section(t!("devices.section"), Vec::new(), vec![rows], cx).pt(section_gap(cx)),
        ))
    }

    fn leave(&self, page: &Page, compact: bool, cx: &App) -> AnyElement {
        let label = SharedString::from(ts!("leave", name = page.group.name.clone()));
        let page = page.clone();
        let leave = Button::new_dbg("group-leave")
            .ghost_outline_compact()
            .text_color(cx.theme().danger_foreground)
            .label(label)
            .on_click(move |_, window, cx| {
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
        flat_row(h_flex().items_center().justify_end(), compact, cx)
            .child(leave)
            .into_any_element()
    }

    fn detail(
        &mut self,
        page: &Page,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let gap = section_gap(cx);
        let heading = self.heading(page, compact, cx);
        let invitation = if page.speaks_groups {
            Some(
                div()
                    .pt(gap)
                    .child(self.invitation(page, compact, window, cx)),
            )
        } else {
            super::sync_countdown(&mut self.ticker, false, cx);
            None
        };
        let machines = self.machines(page, compact, window, cx);
        let devices = self.devices(page, compact, window, cx);
        kids!(
            v_flex().w_full().pt(gap),
            heading,
            ..invitation,
            div().pt(gap).child(machines),
            ..devices,
            if page.own => div().pt(gap).child(self.leave(page, compact, cx))
        )
    }
}

impl gpui::Render for GroupSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let spaces = (self.resolve)(&self.store, cx);
        self.observer.watch(spaces.as_ref(), cx);
        let section = on_actions!(
            v_flex().w_full().dbg("group-section"),
            cx => Self::on_label, Self::on_icon, Self::on_remove, Self::on_update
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
        let bar = self.bar(&spaces, own, cx);
        let page = self.page(cx);
        if page.is_none() {
            super::sync_countdown(&mut self.ticker, false, cx);
        }
        let detail = page.map(|page| self.detail(&page, compact, window, cx));
        kids!(section, bar, ..detail)
    }
}

fn spaces_on(page: &Page, machine: &GroupMachineInfo, cx: &mut App) -> Option<Entity<Spaces>> {
    if machine.this_machine {
        return Some(page.spaces.clone());
    }
    let machine = crate::machines::machine(&machine.id, cx);
    let store = machine.store.filter(|_| machine.connected)?;
    super::spaces::for_store(&store, cx)
}

fn issuer(page: &Page, cx: &mut App) -> Option<Entity<Spaces>> {
    let accepts = page
        .roles
        .is_some_and(|roles| !roles.towards(page.access()).invisible);
    if accepts {
        return Some(page.spaces.clone());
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
}

fn show_here(id: &str, shown: bool) -> AnyElement {
    let host_id = id.to_owned();
    Switch::new(ss!("group-machine-show-{id}"))
        .small()
        .aria_label(t!("machines.show_here"))
        .checked(shown)
        .on_click(move |shown: &bool, window, cx| {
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
        .into_any_element()
}

fn machine_menu(page: &Page, row: &MachineRow, compact: bool) -> impl IntoElement {
    let id = row.machine.id.clone();
    let update = row.update.clone();
    let takes_icon = page.speaks_groups;
    let removable = !row.machine.this_machine;
    Button::new_dbg(ss!("group-machine-menu-{id}"))
        .ghost_compact()
        .w(px(MENU_WIDTH))
        .icon(IconName::Ellipsis)
        .aria_label(tr_s!("hosts.actions", name = row.machine.title()))
        .dropdown_menu(move |menu, _, _| {
            let menu = menu
                .when_some(update.clone(), |menu, (version, now)| {
                    let label = if now {
                        ts!("machines.update.now")
                    } else {
                        ts!("machines.update.action", version = version.clone())
                    };
                    menu.menu(
                        label,
                        UpdateMachine {
                            machine: id.clone(),
                            version,
                            now,
                        },
                    )
                })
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

fn confirm_device_removal(page: &Page, device: &DeviceRow, window: &mut Window, cx: &mut App) {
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

fn brings_devices(spaces: &Entity<Spaces>, cx: &App) -> bool {
    spaces.read(cx).devices().iter().any(|device| {
        device.access == DeviceAccess::Full && tcode_client::pairing::valid_host_id(&device.id)
    })
}

fn brought_line(compact: bool, cx: &App) -> AnyElement {
    crate::typography::secondary(t!("brought"), compact, cx)
        .dbg("group-brought")
        .into_any_element()
}

fn enter(
    spaces: &Entity<Spaces>,
    action: GroupAction,
    entered: fn(&str) -> Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    use crate::WindowSpawnExt as _;
    let before: Vec<String> = spaces
        .read(cx)
        .groups()
        .iter()
        .map(|group| group.id.clone())
        .collect();
    let task = spaces.update(cx, |spaces, cx| spaces.act_group(action, cx));
    window.spawn_then(
        cx,
        task,
        move |result: Result<HostingState, String>, window, cx| match result {
            Ok(state) => {
                let Some(group) = state
                    .groups
                    .into_iter()
                    .chain(state.group)
                    .find(|group| !before.contains(&group.id))
                else {
                    return;
                };
                choose(group.id, cx);
                if let Some(note) = entered(&group.name) {
                    window.push_notification(Notification::info(note), cx);
                }
            }
            Err(error) => window.notify_error(t!("failed", error = error), cx),
        },
    );
}

fn open_create(spaces: Entity<Spaces>, window: &mut Window, cx: &mut App) {
    let name = cx.new(|cx| InputState::new(window, cx).placeholder(t!("create.placeholder")));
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
                Rc::new(brought_line) as Rc<dyn Fn(bool, &App) -> AnyElement>,
            )
        }),
        move |typed, window, cx| {
            if typed.is_empty() {
                return false;
            }
            enter(
                &spaces,
                GroupAction::Create { name: typed },
                |_| None,
                window,
                cx,
            );
            true
        },
        window,
        cx,
    );
}

fn open_rename(page: &Page, window: &mut Window, cx: &mut App) {
    let name = cx.new(|cx| InputState::new(window, cx).default_value(page.group.name.clone()));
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

fn open_join(spaces: Entity<Spaces>, window: &mut Window, cx: &mut App) {
    let link = cx.new(|cx| InputState::new(window, cx).placeholder(t!("join.placeholder")));
    let address =
        cx.new(|cx| InputState::new(window, cx).placeholder(tr!("hosts.pair.address_placeholder")));
    let brings = brings_devices(&spaces, cx);
    let open = Rc::new(std::cell::Cell::new(true));
    let submit: Submit = Rc::new(clone_move!(link, address, open => move |window, cx| {
        let typed = link.read(cx).value().trim().to_owned();
        if typed.is_empty() {
            return false;
        }
        if !tcode_client::pairing::parse_pair_url(&typed)
            .is_some_and(|invite| invite.group.is_some())
        {
            window.notify_error(t!("join.not_a_group_link"), cx);
            return false;
        }
        let address = address.read(cx).value().trim().to_owned();
        let access = access::joining_access(spaces.read(cx).roles(), open.get());
        enter(
            &spaces,
            GroupAction::Join {
                link: typed,
                address: (!address.is_empty()).then_some(address),
                access: Some(access),
            },
            |name| Some(ts!("join.joined", name = name)),
            window,
            cx,
        );
        true
    }));
    let (link_field, address_field) = (link.clone(), address.clone());
    window.open_dialog(cx, move |dialog, _, _| {
        let (link_field, address_field) = (link_field.clone(), address_field.clone());
        let open = open.clone();
        submit_actions(
            dialog
                .title(ts!("join.title"))
                .content(move |content, window, cx| {
                    let compact = crate::window_seam::window_is_compact(window, cx);
                    let toggled = open.clone();
                    content.child(kids!(
                        v_flex().gap_3().dbg("group-join-dialog"),
                        Input::new(&link_field),
                        crate::typography::caption(fade_text(t!("join.address")), cx),
                        Input::new(&address_field),
                        crate::settings_rows::ToggleRow::new(
                            "group-join-open",
                            t!("join.open"),
                            open.get(),
                            compact,
                            move |on: &bool, window, _| {
                                toggled.set(*on);
                                window.refresh();
                            },
                        )
                        .flat(),
                        if brings => brought_line(compact, cx)
                    ))
                }),
            "group-join",
            t!("join.confirm").into(),
            submit.clone(),
        )
    });
    link.update(cx, |link, cx| link.focus(window, cx));
}

fn open_remove_machine(
    spaces: Entity<Spaces>,
    machine: &GroupMachineInfo,
    group: &GroupInfo,
    modern: bool,
    window: &mut Window,
    cx: &mut App,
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
                            .on_click(move |checked: &bool, window, _| {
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
                        v_flex().gap_3().dbg("group-remove-machine"),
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
    spaces: Entity<Spaces>,
    groups: Vec<String>,
    id: &str,
    name: &str,
    label: Option<&str>,
    window: &mut Window,
    cx: &mut App,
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
    spaces: Entity<Spaces>,
    groups: Vec<String>,
    machine: &GroupMachineInfo,
    window: &mut Window,
    cx: &mut App,
) {
    let id = machine.id.clone();
    open_mark(
        spaces,
        groups,
        (
            "group-icon",
            tr_s!("machines.icon.title", name = machine.title()),
        ),
        machine.name.trim().chars().take(1).collect(),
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
    spaces: Entity<Spaces>,
    groups: Vec<String>,
    (dialog, title): (&'static str, String),
    unset: String,
    current: Option<&str>,
    action: impl Fn(Option<String>) -> GroupAction + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let field = cx.new(|cx| {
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
    spaces: &Entity<Spaces>,
    group: &str,
    action: GroupAction,
    window: &mut Window,
    cx: &mut App,
) {
    let task = spaces.update(cx, |spaces, cx| {
        spaces.act_in_groups(&[group.to_owned()], action, cx)
    });
    report("group.failed", task, window, cx);
}

#[cfg(test)]
mod tests;
