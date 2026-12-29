use crate::ui_prelude::*;
use std::rc::Rc;

use tcode_protocol::{
    DeviceAccess, GroupAction, GroupInfo, GroupMachineInfo, Hidden, HostedDevice, HostingAction,
    HostingState, Inbound, MachineRoles, OwnInterfaces,
};

use super::spaces::{Resolve, Spaces, SpacesObserver};
use super::updates::{MachineUpdates, Offer, offer, reason_line};
use super::{Submit, open_input_dialog, report, submit_actions};
use crate::material::{empty_row, group_row, notice, section_gap};
use crate::overlay::Notification;
use crate::settings_rows::{ToggleRow, footnote, row_frame, settings_group};
use crate::store::WorkspaceStore;
use crate::widgets::checkbox::Checkbox;
use crate::widgets::input::{Input, InputState};
use crate::widgets::radio::{RadioList, RadioOption};

crate::tr_scope!("group.");
pub(crate) struct GroupSection {
    store: Entity<WorkspaceStore>,
    resolve: Resolve,
    observer: SpacesObserver,
    updates: Entity<MachineUpdates>,
    _updates: gpui::Subscription,
}

fn inbound_key(inbound: Inbound) -> &'static str {
    match inbound {
        Inbound::Off => "inbound.off",
        Inbound::ReadOnly => "inbound.read_only",
        Inbound::Dispatch => "inbound.dispatch",
        Inbound::All => "inbound.all",
    }
}

fn standing_lines(machine: &GroupMachineInfo) -> Vec<SharedString> {
    let mut lines: Vec<SharedString> = Vec::new();
    match machine.inbound {
        Some(inbound) => {
            lines.push(
                t!(
                    "members.inbound",
                    level = tr!(&format!("group.{}.title", inbound_key(inbound)))
                )
                .into_owned()
                .into(),
            );
        }
        None => lines.push(
            match machine.accepts_threads {
                Some(true) => t!("members.legacy_threads"),
                Some(false) => t!("members.legacy_no_threads"),
                None => t!("members.unsaid"),
            }
            .into_owned()
            .into(),
        ),
    }
    if let Some(projects) = machine.accepts_projects {
        lines.push(
            if projects {
                t!("members.projects")
            } else {
                t!("members.no_projects")
            }
            .into_owned()
            .into(),
        );
    }
    match machine.hidden {
        Some(Hidden::FromGroup) => lines.push(t!("invisible.title").into_owned().into()),
        Some(Hidden::FromDevices) => lines.push(t!("members.unlisted").into_owned().into()),
        _ => {}
    }
    lines
}

fn recovery(machine: &str, own: OwnInterfaces) -> String {
    match (own.window, own.browser) {
        (true, true) => ts!("recovery.both", machine = machine),
        (false, true) => ts!("recovery.browser", machine = machine),
        _ => ts!("recovery.window", machine = machine),
    }
}

impl GroupSection {
    pub(crate) fn new(
        store: Entity<WorkspaceStore>,
        resolve: Resolve,
        cx: &mut Context<Self>,
    ) -> Self {
        let updates = MachineUpdates::shared(cx);
        Self {
            _updates: cx.observe(&updates, |_, _, cx| cx.notify()),
            store,
            resolve,
            observer: SpacesObserver::default(),
            updates,
        }
    }

    fn offer(&self, machine: &GroupMachineInfo, latest: Option<&str>, cx: &App) -> Option<Offer> {
        if machine.this_machine && !self.store.read(cx).is_remote() {
            return None;
        }
        let accepts = machine.accepts_updates != Some(false);
        offer(machine.version.as_ref()?, accepts, latest?)
    }

    fn update_machine(
        &mut self,
        machine: &GroupMachineInfo,
        version: String,
        now: bool,
        cx: &mut Context<Self>,
    ) {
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
        self.updates.update(cx, |updates, cx| {
            updates.start(machine.id.clone(), version, now, ask, cx);
        });
    }

    fn update_all(
        &mut self,
        machines: Vec<GroupMachineInfo>,
        version: String,
        cx: &mut Context<Self>,
    ) {
        let (attached, others): (Vec<_>, Vec<_>) = machines
            .into_iter()
            .partition(|machine| machine.this_machine);
        for machine in &others {
            self.update_machine(machine, version.clone(), false, cx);
        }
        let Some(attached) = attached.into_iter().next() else {
            return;
        };
        let answered = self.updates.update(cx, |updates, cx| {
            updates.answered(others.into_iter().map(|machine| machine.id).collect(), cx)
        });
        cx.spawn(async move |this, cx| {
            answered.await;
            let _ = this.update(cx, |section, cx| {
                section.update_machine(&attached, version, false, cx);
            });
        })
        .detach();
    }

    fn spaces(&self, cx: &mut App) -> Option<Entity<Spaces>> {
        (self.resolve)(&self.store, cx)
    }

    fn remote_name(&self, cx: &App) -> Option<String> {
        let store = self.store.read(cx);
        store.is_remote().then(|| store.host_title().to_string())
    }

    fn marks_this(&self, machine: &GroupMachineInfo, cx: &App) -> bool {
        if self.store.read(cx).is_remote() {
            crate::machines::is_local(&machine.id, cx)
        } else {
            machine.this_machine
        }
    }

    fn unavailable_line(&self, cx: &App) -> SharedString {
        let store = self.store.read(cx);
        if store.is_remote() && store.view_only() {
            tr!("machines.access.composer", machine = store.host_title()).into()
        } else if store.is_remote() {
            super::connection_detail(store, cx).into()
        } else {
            tr!("remote.hosting_off").into()
        }
    }

    fn act(&mut self, action: GroupAction, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(spaces) = self.spaces(cx) {
            act(&spaces, action, window, cx);
        }
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(spaces) = self.spaces(cx) {
            open_create(spaces, window, cx);
        }
    }

    fn join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(spaces) = self.spaces(cx) {
            open_join(spaces, window, cx);
        }
    }

    fn remove_machine(
        &mut self,
        machine: &GroupMachineInfo,
        group: &GroupInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spaces) = self.spaces(cx) else {
            return;
        };
        let modern = spaces.read(cx).roles().is_some();
        open_remove_machine(spaces, machine, group, modern, window, cx);
    }

    fn rename(&mut self, machine: &GroupMachineInfo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(spaces) = self.spaces(cx) {
            open_label(
                spaces,
                &machine.id,
                &machine.name,
                machine.label.as_deref(),
                window,
                cx,
            );
        }
    }

    fn own_interface(&self, cx: &App) -> bool {
        !self.store.read(cx).is_remote()
            || cx
                .try_global::<super::ClientAttachment>()
                .is_some_and(|attachment| attachment.host().fixed_machine())
    }

    fn set_closing(
        &mut self,
        action: GroupAction,
        keys: (&'static str, &'static str),
        own: OwnInterfaces,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spaces) = self.spaces(cx) else {
            return;
        };
        if self.own_interface(cx) {
            act(&spaces, action, window, cx);
            return;
        }
        let machine = spaces.read(cx).machine_name(cx);
        let (title, description) = keys;
        super::confirm_destructive(
            tr_s!(title, machine = machine.as_str()),
            format!(
                "{} {}",
                tr!(description, machine = machine.as_str()),
                recovery(&machine, own)
            ),
            ts!("roles.confirm"),
            move |window, cx| act(&spaces, action.clone(), window, cx),
            window,
            cx,
        );
    }

    fn inbound_group(
        &self,
        roles: MachineRoles,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = roles.effective_inbound();
        let options = [
            Inbound::Off,
            Inbound::ReadOnly,
            Inbound::Dispatch,
            Inbound::All,
        ]
        .into_iter()
        .map(|inbound| {
            let key = inbound_key(inbound);
            let section = cx.entity().downgrade();
            RadioOption::new(
                SharedString::from(format!("group-{}", key.replace(['.', '_'], "-"))),
                tr!(&format!("group.{key}.title")),
            )
            .description(tr!(&format!("group.{key}.description")))
            .selected(inbound == current)
            .on_select(move |window, cx| {
                let _ = section.update(cx, |section, cx| {
                    if inbound != current {
                        section.act(GroupAction::SetInbound(inbound), window, cx);
                    }
                });
            })
        })
        .collect::<Vec<_>>();
        kids!(
            v_flex().dbg("group-inbound"),
            crate::material::group_caption(t!("inbound.section"), cx),
            kids!(
                crate::material::group(cx),
                row_frame(compact, cx).child(crate::settings_rows::row_labels(
                    t!("inbound.title"),
                    roles
                        .invisible
                        .then(|| SharedString::from(ts!("invisible.locked"))),
                    None,
                    compact,
                    cx,
                )),
                RadioList::new("group-inbound-options")
                    .compact(compact)
                    .disabled(roles.invisible)
                    .options(options)
            ),
            footnote(t!("inbound.footnote"), compact, cx)
        )
        .into_any_element()
    }

    fn role_rows(
        &self,
        in_group: bool,
        pairing: bool,
        (roles, own): (MachineRoles, OwnInterfaces),
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let own_interface = self.own_interface(cx);
        let locked = roles.invisible;
        let lock_note = || locked.then(|| SharedString::from(ts!("invisible.locked")));
        let toggle = |id: &'static str,
                      key: &'static str,
                      checked: bool,
                      action: fn(bool) -> GroupAction| {
            ToggleRow::new(
                id,
                tr!(&format!("group.{key}.title")),
                checked && !locked,
                compact,
                cx.listener(move |section, checked: &bool, window, cx| {
                    section.act(action(*checked), window, cx);
                }),
            )
            .description(tr!(&format!("group.{key}.description")))
            .note(lock_note())
            .disabled(locked)
            .into_any_element()
        };
        let mut rows = Vec::new();
        if in_group {
            rows.push(toggle(
                "group-listed",
                "listed",
                roles.listed,
                GroupAction::SetListed,
            ));
            rows.push(toggle(
                "group-accept-projects",
                "accept_projects",
                roles.accept_projects,
                GroupAction::SetAcceptProjects,
            ));
            rows.push(
                ToggleRow::new(
                    "group-invitations",
                    t!("invitations.title"),
                    pairing,
                    compact,
                    cx.listener(|section, checked: &bool, window, cx| {
                        if let Some(spaces) = section.spaces(cx) {
                            let task = spaces.update(cx, |spaces, cx| {
                                spaces.act_hosting(HostingAction::SetEnabled(*checked), cx)
                            });
                            report("group.failed", task, window, cx);
                        }
                    }),
                )
                .description(t!("invitations.description"))
                .into_any_element(),
            );
        }
        let closes = |on: bool| on && !own_interface;
        let unrecoverable = !own_interface && !own.any();
        let view_only_note = if roles.view_only && !own_interface {
            Some(SharedString::from(ts!("roles.only_there")))
        } else if unrecoverable && !roles.view_only {
            Some(SharedString::from(ts!("roles.no_interface")))
        } else {
            None
        };
        rows.push(
            ToggleRow::new(
                "group-view-only",
                t!("view_only.title"),
                roles.view_only,
                compact,
                cx.listener(move |section, checked: &bool, window, cx| {
                    if *checked {
                        section.set_closing(
                            GroupAction::SetViewOnly(true),
                            ("group.view_only.confirm_title", "group.view_only.confirm"),
                            own,
                            window,
                            cx,
                        );
                    } else {
                        section.act(GroupAction::SetViewOnly(false), window, cx);
                    }
                }),
            )
            .description(t!("view_only.description"))
            .note(view_only_note)
            .disabled(closes(roles.view_only) || unrecoverable)
            .into_any_element(),
        );
        rows.push(
            ToggleRow::new(
                "group-accept-updates",
                t!("accept_updates.title"),
                roles.accept_updates && !locked,
                compact,
                cx.listener(|section, checked: &bool, window, cx| {
                    section.act(GroupAction::SetAcceptUpdates(*checked), window, cx);
                }),
            )
            .description(t!("accept_updates.description"))
            .note(lock_note())
            .disabled(locked)
            .into_any_element(),
        );
        let invisible_note = if roles.invisible && !own_interface {
            Some(SharedString::from(ts!("roles.only_there")))
        } else if unrecoverable && !roles.invisible {
            Some(SharedString::from(ts!("roles.no_interface")))
        } else {
            None
        };
        rows.push(
            ToggleRow::new(
                "group-invisible",
                t!("invisible.title"),
                roles.invisible,
                compact,
                cx.listener(move |section, checked: &bool, window, cx| {
                    if *checked {
                        section.set_closing(
                            GroupAction::SetInvisible(true),
                            ("group.invisible.confirm_title", "group.invisible.confirm"),
                            own,
                            window,
                            cx,
                        );
                    } else {
                        section.act(GroupAction::SetInvisible(false), window, cx);
                    }
                }),
            )
            .description(t!("invisible.description"))
            .note(invisible_note)
            .disabled(closes(roles.invisible) || unrecoverable)
            .into_any_element(),
        );
        rows
    }

    fn roles_group(
        &self,
        in_group: bool,
        pairing: bool,
        roles: Option<(MachineRoles, OwnInterfaces)>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = match roles {
            Some(roles) => self.role_rows(in_group, pairing, roles, compact, cx),
            None => vec![empty_row(t!("roles.too_old"), cx).into_any_element()],
        };
        let caption = match self.remote_name(cx) {
            Some(machine) => t!("roles.section_of", machine = machine),
            None => t!("roles.section"),
        };
        settings_group(caption, rows, cx)
            .dbg("group-roles")
            .into_any_element()
    }

    fn leave(&mut self, group: &GroupInfo, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spaces) = self.spaces(cx) else {
            return;
        };
        let (title, description, confirm) = match self.remote_name(cx) {
            Some(machine) => (
                ts!(
                    "leave_title_of",
                    machine = machine.as_str(),
                    name = group.name.clone()
                ),
                ts!("leave_description_of", machine = machine.as_str()),
                ts!("leave_of", machine = machine.as_str()),
            ),
            None => (
                ts!("leave_title", name = group.name.clone()),
                ts!("leave_description"),
                ts!("leave"),
            ),
        };
        super::confirm_destructive(
            title,
            description,
            confirm,
            move |window, cx| act(&spaces, GroupAction::Leave, window, cx),
            window,
            cx,
        );
    }

    fn intro(&self, compact: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let risk = kids!(
            notice(crate::material::StatusTone::Warning, cx)
                .text_body(compact, cx)
                .dbg("group-risk"),
            Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning_foreground),
            div().grow_min().child(t!("risk"))
        )
        .into_any_element();
        let actions = kids!(
            group_row(cx).flex_wrap().gap_2(),
            Button::new_dbg("group-create")
                .ghost_outline_compact()
                .icon(IconName::Plus)
                .label(t!("create.action"))
                .on_click(cx.listener(|section, _, window, cx| section.create(window, cx))),
            Button::new_dbg("group-join")
                .ghost_outline_compact()
                .label(t!("join.action"))
                .on_click(cx.listener(|section, _, window, cx| section.join(window, cx)))
        )
        .into_any_element();
        vec![
            risk,
            settings_group(t!("section"), vec![actions], cx)
                .child(super::footnote_with_docs(
                    t!("intro"),
                    "machine-groups",
                    compact,
                    cx,
                ))
                .into_any_element(),
        ]
    }

    fn machines_group(
        &self,
        group: &GroupInfo,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let latest = self.store.read(cx).tcode_update_status().latest;
        let standing: std::collections::HashMap<
            String,
            (Option<SharedString>, bool, Option<String>),
        > = group
            .machines
            .iter()
            .map(|machine| {
                let updates = self.updates.read(cx);
                let offer = self.offer(machine, latest.as_deref(), cx);
                let line = updates.line(&machine.id).or(match &offer {
                    Some(Offer::LeftOut(reason)) => Some(reason_line(reason)),
                    _ => None,
                });
                let offered = match offer {
                    Some(Offer::Update(version)) if !updates.underway(&machine.id) => Some(version),
                    _ => None,
                };
                let waiting = updates.waiting(&machine.id);
                (machine.id.clone(), (line, waiting, offered))
            })
            .collect();
        let standing = &standing;
        let offered: Vec<GroupMachineInfo> = group
            .machines
            .iter()
            .filter(|machine| standing[&machine.id].2.is_some())
            .cloned()
            .collect();
        let marked: std::collections::HashSet<String> = group
            .machines
            .iter()
            .filter(|machine| self.marks_this(machine, cx))
            .map(|machine| machine.id.clone())
            .collect();
        let machines = group
            .machines
            .iter()
            .map(|machine| (SharedString::from(machine.id.clone()), machine.clone()));
        let rows = crate::motion::keyed(
            "group-machines",
            machines,
            window,
            cx,
            |_, machine, _, cx| {
                let remove = machine.clone();
                let rename = machine.clone();
                let group = group.clone();
                let secondary =
                    |text: SharedString| div().min_w_0().text_secondary(compact, cx).child(text);
                let id = machine.id.clone();
                let (line, waiting, update_to) =
                    standing.get(&machine.id).cloned().unwrap_or_default();
                let restart = waiting.then(|| latest.clone()).flatten();
                kids!(group_row(cx)
                    .dbg(format!("group-machine-{id}")), kids!(v_flex()
                            .grow_min()
                            .gap_xxs(cx), div()
                                    .text_body(compact, cx)
                                    .overflow_hidden()
                                    .child(fade_text(machine.title().to_owned())), if machine.label.is_some() => secondary(
                                    tr_s!(
                                        "machines.label.machine_name",
                                        name = machine.name.clone()
                                    )
                                    .into(),
                                ), ..standing_lines(machine).into_iter().filter(|_| !machine.this_machine).map(secondary), ..machine.version.as_ref().map(|version| secondary(
                                    super::version_label(
                                        &version.app_version,
                                        version.protocol_version,
                                    )
                                    .into(),
                                )), if let Some(line) = line => secondary(line)), if marked.contains(&machine.id) => div()
                                .dbg(format!("group-machine-this-{id}"))
                                .flex_none()
                                .text_secondary(compact, cx)
                                .child(fade_text(t!("machines.this"))), if let Some(version) = update_to => Button::new(ss!("group-machine-update-{}", machine.id))
                                .ghost_compact()
                                .label(t!("machines.update.action", version = version.clone()))
                                .on_click(cx.listener({
                                    let machine = machine.clone();
                                    move |section, _, _, cx| {
                                        section.update_machine(&machine, version.clone(), false, cx);
                                    }
                                })), if let Some(version) = restart => Button::new(ss!("group-machine-restart-{}", machine.id))
                                .ghost_compact()
                                .label(t!("machines.update.now"))
                                .on_click(cx.listener({
                                    let machine = machine.clone();
                                    move |section, _, _, cx| {
                                        section.update_machine(&machine, version.clone(), true, cx);
                                    }
                                })), Button::new_dbg(ss!("group-machine-rename-{}", machine.id))
                            .ghost_compact()
                            .label(tr!("machines.label.rename"))
                            .on_click(cx.listener(move |section, _, window, cx| {
                                section.rename(&rename, window, cx);
                            })), if !machine.this_machine => Button::new_dbg(ss!("group-machine-remove-{}", machine.id))
                                .ghost_compact()
                                .danger()
                                .label(t!("machines.remove"))
                                .on_click(cx.listener(move |section, _, window, cx| {
                                    section.remove_machine(&remove, &group, window, cx);
                                })))
                    .into_any_element()
            },
        );
        let mut children = vec![rows.render(v_flex().w_full())];
        if let (Some(version), true) = (latest, offered.len() > 1) {
            children.push(
                group_row(cx)
                    .child(
                        Button::new("group-machines-update-all")
                            .ghost_outline_compact()
                            .label(t!("machines.update.all", version = version.clone()))
                            .on_click(cx.listener(move |section, _, _, cx| {
                                section.update_all(offered.clone(), version.clone(), cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        settings_group(t!("machines.section"), children, cx).into_any_element()
    }

    fn remove_declined(
        &mut self,
        device: &HostedDevice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spaces) = self.spaces(cx) else {
            return;
        };
        let group = spaces
            .read(cx)
            .group()
            .map(|group| group.name.clone())
            .unwrap_or_default();
        let id = device.id.clone();
        confirm_group_removal(
            super::device_label(&device.name, device.platform.as_deref()),
            group,
            move |window, cx| {
                let task = spaces.update(cx, |spaces, cx| {
                    spaces.act_hosting(HostingAction::RevokeDevice(id.clone()), cx)
                });
                report("group.failed", task, window, cx);
            },
            window,
            cx,
        );
    }

    fn declined_group(
        &self,
        group: &GroupInfo,
        compact: bool,
        gap: gpui::Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shown = crate::motion::shown(
            "group-declined",
            (!group.declined.is_empty()).then(|| group.declined.clone()),
            window,
            cx,
        )?;
        let devices = shown
            .value
            .iter()
            .map(|device| (SharedString::from(device.id.clone()), device.clone()));
        let rows = crate::motion::keyed(
            "group-declined-rows",
            devices,
            window,
            cx,
            |_, device, _, cx| {
                let id = device.id.clone();
                let removed = device.clone();
                kids!(
                    row_frame(compact, cx).gap_2(),
                    div()
                        .grow_min()
                        .text_body(compact, cx)
                        .overflow_hidden()
                        .child(fade_text(super::device_label(
                            &device.name,
                            device.platform.as_deref(),
                        ))),
                    Button::new(ss!("group-admit-{id}"))
                        .ghost_outline_compact()
                        .label(t!("declined.admit"))
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |section, _, window, cx| {
                                section.act(GroupAction::Admit(id.clone()), window, cx);
                            }
                        })),
                    Button::new(ss!("group-declined-remove-{id}"))
                        .ghost_compact()
                        .danger()
                        .label(t!("declined.remove"))
                        .on_click(cx.listener(move |section, _, window, cx| {
                            section.remove_declined(&removed, window, cx);
                        }))
                )
                .into_any_element()
            },
        );
        Some(
            shown.fold(
                div().pt(gap).child(
                    settings_group(
                        t!("declined.section"),
                        vec![rows.render(v_flex().w_full())],
                        cx,
                    )
                    .child(footnote(t!("declined.description"), compact, cx)),
                ),
            ),
        )
    }

    fn detail(
        &self,
        group: &GroupInfo,
        roles: Option<(MachineRoles, OwnInterfaces)>,
        pairing: bool,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = if group.machines.len() == 1 {
            t!("summary.machine_one")
        } else {
            t!("summary.machines", count = group.machines.len())
        };
        let name = kids!(
            row_frame(compact, cx).dbg("group-detail"),
            div()
                .grow_min()
                .text_body(compact, cx)
                .overflow_hidden()
                .child(fade_text(group.name.clone())),
            div()
                .flex_none()
                .text_secondary(compact, cx)
                .child(fade_text(count))
        )
        .into_any_element();
        let leave = group.clone();
        let remote = self.remote_name(cx);
        let leave_label: SharedString = match &remote {
            Some(machine) => t!("leave_of", machine = machine.clone()).into(),
            None => t!("leave").into(),
        };
        let note: SharedString = match &remote {
            Some(machine) => t!("detail_note_of", machine = machine.clone()).into(),
            None => t!("detail_note").into(),
        };
        let (fill, on_hover) = crate::motion::hover_fill(
            crate::motion::Clock::Element,
            "group-leave",
            cx.theme().list_hover.opacity(0.),
            cx.theme().list_hover,
            &crate::material::HOVER.into(),
            window,
            cx,
        );
        let leave_row = crate::material::accessible_clickable(
            group_row(cx),
            "group-leave",
            gpui::Role::Button,
            leave_label.clone(),
            cx,
        )
        .dbg("group-leave")
        .cursor_pointer()
        .bg(fill)
        .on_hover(on_hover)
        .text_body(compact, cx)
        .text_color(cx.theme().danger_foreground)
        .child(fade_text(leave_label))
        .on_click(cx.listener(move |section, _, window, cx| {
            section.leave(&leave, window, cx);
        }))
        .into_any_element();
        let gap = section_gap(cx);
        kids!(
            v_flex().w_full(),
            settings_group(t!("section"), vec![name], cx).child(super::footnote_with_docs(
                note,
                "machine-groups",
                compact,
                cx,
            )),
            ..roles.map(|roles| div()
                .pt(gap)
                .child(self.inbound_group(roles.0, compact, cx))),
            div()
                .pt(gap)
                .child(self.roles_group(true, pairing, roles, compact, cx)),
            div()
                .pt(gap)
                .child(self.machines_group(group, compact, window, cx)),
            ..self.declined_group(group, compact, gap, window, cx),
            div()
                .pt(gap)
                .child(crate::material::group(cx).child(leave_row))
        )
        .into_any_element()
    }
}

impl gpui::Render for GroupSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let spaces = self.spaces(cx);
        self.observer.watch(spaces.as_ref(), cx);
        let state = spaces.map(|spaces| {
            let spaces = spaces.read(cx);
            spaces.loaded().then(|| spaces.group().cloned())
        });
        let (roles, pairing) = self
            .spaces(cx)
            .map(|spaces| {
                let spaces = spaces.read(cx);
                (spaces.roles(), spaces.accepting())
            })
            .unwrap_or_default();
        let off_line = self.unavailable_line(cx);
        let off = crate::motion::shown_if("group-off", state.is_none(), window, cx).map(|shown| {
            shown.fold(settings_group(
                t!("section"),
                vec![empty_row(off_line, cx).into_any_element()],
                cx,
            ))
        });
        let detail = crate::motion::shown(
            "group-detail",
            state.clone().flatten().flatten(),
            window,
            cx,
        )
        .map(|shown| shown.fold(self.detail(&shown.value, roles, pairing, compact, window, cx)));
        let intro =
            crate::motion::shown_if("group-intro", matches!(state, Some(Some(None))), window, cx)
                .map(|shown| {
                    shown.fold(
                        v_flex()
                            .w_full()
                            .gap(section_gap(cx))
                            .children(self.intro(compact, cx))
                            .child(self.roles_group(false, pairing, roles, compact, cx)),
                    )
                });
        kids!(
            v_flex().w_full().dbg("group-section"),
            ..off,
            ..detail,
            ..intro
        )
    }
}

struct Brought {
    window: bool,
    devices: Vec<String>,
}

fn brought(spaces: &Entity<Spaces>, cx: &App) -> Rc<Brought> {
    let spaces = spaces.read(cx);
    let window = spaces.roles().is_some_and(|(_, own)| own.window);
    let devices = spaces
        .devices()
        .iter()
        .filter(|device| {
            device.access == DeviceAccess::Full && tcode_client::pairing::valid_host_id(&device.id)
        })
        .map(|device| super::device_label(&device.name, device.platform.as_deref()))
        .collect();
    Rc::new(Brought { window, devices })
}

fn brought_warning(brought: &Brought, compact: bool, cx: &App) -> impl IntoElement {
    kids!(
        notice(crate::material::StatusTone::Warning, cx)
            .flex_col()
            .items_start()
            .text_body(compact, cx)
            .dbg("group-brought"),
        div()
            .text_caption(cx)
            .text_color(cx.theme().warning_foreground)
            .child(match (brought.window, brought.devices.is_empty()) {
                (false, true) => t!("brought.none"),
                (false, false) => t!("brought.title"),
                (true, true) => t!("brought.window_none"),
                (true, false) => t!("brought.window_title"),
            }),
        ..brought
            .devices
            .iter()
            .map(|label| div().child(format!("• {label}")))
    )
}

pub(super) fn open_create(spaces: Entity<Spaces>, window: &mut Window, cx: &mut App) {
    let name = cx.new(|cx| InputState::new(window, cx).placeholder(t!("create.placeholder")));
    let brought = brought(&spaces, cx);
    open_input_dialog(
        (
            "group-create",
            ts!("create.title"),
            t!("create.confirm").into(),
        ),
        name,
        Some((
            Some("group-create-dialog"),
            Rc::new(move |compact, cx| brought_warning(&brought, compact, cx).into_any_element()),
        )),
        move |typed, window, cx| {
            if typed.is_empty() {
                return false;
            }
            act(&spaces, GroupAction::Create { name: typed }, window, cx);
            true
        },
        window,
        cx,
    );
}

fn open_join(spaces: Entity<Spaces>, window: &mut Window, cx: &mut App) {
    let link = cx.new(|cx| InputState::new(window, cx).placeholder(t!("join.placeholder")));
    let address =
        cx.new(|cx| InputState::new(window, cx).placeholder(t!("join.address_placeholder")));
    let brought = brought(&spaces, cx);
    let submit: Submit = Rc::new(clone_move!(link, address => move |window, cx| {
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
            let action = GroupAction::Join {
                link: typed,
                address: (!address.is_empty()).then_some(address),
    access: None,
    };
            use crate::WindowSpawnExt as _;
            let task = spaces.update(cx, |spaces, cx| spaces.act_group(action, cx));
            window.spawn_then(
                cx,
                task,
                |result: Result<HostingState, String>, window, cx| {
                    let notification = match result {
                        Ok(state) => Notification::info(t!(
                            "join.joined",
                            name = state.group.map(|group| group.name).unwrap_or_default()
                        )),
                        Err(error) => Notification::error(t!("failed", error = error)),
                    };
                    window.push_notification(notification, cx);
                },
            );
            true
        }));
    let (link_field, address_field) = (link.clone(), address.clone());
    window.open_dialog(cx, move |dialog, _, _| {
        let link_field = link_field.clone();
        let address_field = address_field.clone();
        let brought = brought.clone();
        submit_actions(
            dialog
                .title(ts!("join.title"))
                .content(move |content, window, cx| {
                    let compact = crate::window_seam::window_is_compact(window, cx);
                    content.child(kids!(
                        v_flex().gap_3().dbg("group-join-dialog"),
                        crate::typography::secondary(t!("join.description"), compact, cx,),
                        Input::new(&link_field),
                        crate::typography::caption(fade_text(t!("join.address")), cx,),
                        Input::new(&address_field),
                        brought_warning(&brought, compact, cx)
                    ))
                }),
            "group-join",
            t!("join.confirm").into(),
            submit.clone(),
        )
    });
    link.update(cx, |link, cx| link.focus(window, cx));
}

pub(super) fn open_remove_machine(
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
        act(&spaces, action, window, cx);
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
                        crate::typography::secondary(
                            t!("machines.remove_description"),
                            compact,
                            cx
                        ),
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
    id: &str,
    name: &str,
    label: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) {
    let field = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(name.to_owned())
            .default_value(label.unwrap_or_default().to_owned())
    });
    let id = id.to_owned();
    let title = tr_s!("machines.label.title", name = label.unwrap_or(name));
    open_input_dialog(
        ("group-label", title, tr!("machines.label.save").into()),
        field,
        Some((
            Some("group-label-dialog"),
            Rc::new(|compact, cx| {
                crate::typography::secondary(tr!("machines.label.note"), compact, cx)
                    .into_any_element()
            }),
        )),
        move |typed, window, cx| {
            act(
                &spaces,
                GroupAction::SetLabel {
                    machine: id.clone(),
                    label: (!typed.is_empty()).then_some(typed),
                },
                window,
                cx,
            );
            true
        },
        window,
        cx,
    );
}

pub(crate) fn confirm_group_removal(
    device_name: String,
    group_name: String,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    super::confirm_destructive(
        ts!("remove_device.title", name = device_name),
        ts!("remove_device.description", group = group_name),
        ts!("remove_device.action"),
        on_ok,
        window,
        cx,
    );
}

#[cfg(any(feature = "remote-hosting", target_family = "wasm"))]
pub(crate) fn invitation_note(group: &str, compact: bool, cx: &App) -> impl IntoElement {
    div()
        .text_secondary(compact, cx)
        .dbg("group-invitation-note")
        .child(t!("invitation_note", name = group.to_owned()))
}

fn act(spaces: &Entity<Spaces>, action: GroupAction, window: &mut Window, cx: &mut App) {
    let task = spaces.update(cx, |spaces, cx| spaces.act_group(action, cx));
    report("group.failed", task, window, cx);
}

#[cfg(test)]
mod tests;
