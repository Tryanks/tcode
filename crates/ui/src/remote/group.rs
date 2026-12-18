use crate::ui_prelude::*;
use std::rc::Rc;

use std::collections::HashMap;
use std::time::Duration;

use tcode_protocol::{
    DeviceAccess, GroupAction, GroupDeviceAccess, GroupInfo, GroupMachineInfo, HostingState,
    UpdateMode, UpdateProgress, UpdateReply,
};

use super::spaces::{Resolve, Spaces, SpacesObserver};
use super::{Submit, open_input_dialog, report, submit_actions};
use crate::material::{empty_row, group_row, notice, section_gap};
use crate::overlay::Notification;
use crate::settings_rows::{SelectRowOption, ToggleRow, footnote, row_frame, settings_group};
use crate::store::WorkspaceStore;
use crate::widgets::input::{Input, InputState};

crate::tr_scope!("group.");
pub(crate) struct GroupSection {
    store: Entity<WorkspaceStore>,
    resolve: Resolve,
    observer: SpacesObserver,
    motion: crate::motion::owned::Owned,
    updates: HashMap<String, MachineUpdate>,
}

struct MachineUpdate {
    version: String,
    shown: UpdateShown,
    _poll: gpui::Task<()>,
}

enum UpdateShown {
    Asking,
    Reply(Box<UpdateReply>),
    Restarting,
    Unreachable(String),
}

impl MachineUpdate {
    fn underway(&self) -> bool {
        match &self.shown {
            UpdateShown::Asking | UpdateShown::Restarting => true,
            UpdateShown::Reply(reply) => pending(reply),
            UpdateShown::Unreachable(_) => false,
        }
    }
}

const UPDATE_POLL: Duration = Duration::from_secs(3);
const UNANSWERED_POLLS_WHILE_RESTARTING: u32 = 40;

enum Offer {
    Update(String),
    LeftOut(&'static str),
}

fn offer(machine: &GroupMachineInfo, latest: Option<&str>) -> Option<Offer> {
    let latest = latest?;
    let version = machine.version.as_ref()?;
    if machine.this_machine || !tcode_protocol::is_newer(latest, &version.app_version) {
        return None;
    }
    let mode = version.update.mode();
    Some(
        if version.protocol_version < tcode_protocol::MIN_PROTOCOL_VERSION {
            Offer::LeftOut("too_old")
        } else if machine.accepts_updates == Some(false) {
            Offer::LeftOut(UpdateReply::OFF)
        } else if mode != UpdateMode::InPlace {
            Offer::LeftOut(mode.name())
        } else {
            Offer::Update(latest.to_owned())
        },
    )
}

fn updatable_to(machine: &GroupMachineInfo, latest: Option<&str>) -> Option<String> {
    match offer(machine, latest)? {
        Offer::Update(version) => Some(version),
        Offer::LeftOut(_) => None,
    }
}

fn unreached(reply: &UpdateReply) -> bool {
    reply.result == UpdateReply::REFUSED
        && reply.status.is_none()
        && matches!(
            reply.reason.as_deref(),
            Some(UpdateReply::FAILED | UpdateReply::UNAVAILABLE | "too_old")
        )
}

fn pending(reply: &UpdateReply) -> bool {
    (reply.result == UpdateReply::STARTED || reply.result == UpdateReply::WAITING)
        && !reply
            .status
            .as_ref()
            .is_some_and(|status| status.is(UpdateProgress::FAILED))
}

fn update_line(version: &str, shown: &UpdateShown) -> SharedString {
    let reply = match shown {
        UpdateShown::Asking => return t!("machines.update.asking").into_owned().into(),
        UpdateShown::Restarting => {
            return t!("machines.update.installing", version = version)
                .into_owned()
                .into();
        }
        UpdateShown::Unreachable(error) => {
            return t!("machines.update.failed", error = error)
                .into_owned()
                .into();
        }
        UpdateShown::Reply(reply) => reply,
    };
    let status = reply.status.clone().unwrap_or_default();
    let failed = || {
        t!(
            "machines.update.failed",
            error = status.error.clone().unwrap_or_default()
        )
    };
    let line = match reply.result.as_str() {
        UpdateReply::CURRENT => t!("machines.update.current"),
        _ if status.is(UpdateProgress::FAILED) => failed(),
        UpdateReply::REFUSED => match reply.reason.as_deref().unwrap_or_default() {
            UpdateReply::OFF => t!("machines.update.refused.off"),
            UpdateReply::NOT_ALLOWED => t!("machines.update.refused.not_allowed"),
            "too_old" => t!("machines.update.refused.too_old"),
            "busy" => t!("machines.update.refused.busy"),
            reason if reason == UpdateMode::DownloadOnly.name() => {
                t!("machines.update.refused.download_only")
            }
            reason if reason == UpdateMode::NeedsElevation.name() => {
                t!("machines.update.refused.needs_elevation")
            }
            reason if reason == UpdateMode::Managed.name() => t!("machines.update.refused.managed"),
            reason if reason == UpdateMode::Image.name() => t!("machines.update.refused.image"),
            reason if reason == UpdateMode::NotifyOnly.name() => {
                t!("machines.update.refused.notify_only")
            }
            reason => t!("machines.update.refused.other", reason = reason),
        },
        _ if status.is(UpdateProgress::DOWNLOADING) => {
            let percent = status
                .total
                .filter(|total| *total > 0)
                .map_or(0, |total| status.done.unwrap_or(0).min(total) * 100 / total);
            t!(
                "machines.update.downloading",
                version = version,
                percent = percent
            )
        }
        _ if status.is(UpdateProgress::WAITING) => {
            t!("machines.update.waiting", version = version)
        }
        _ => t!("machines.update.installing", version = version),
    };
    line.into_owned().into()
}

fn reach(access: GroupDeviceAccess) -> u8 {
    match access {
        GroupDeviceAccess::Operate => 2,
        GroupDeviceAccess::View => 1,
        GroupDeviceAccess::None => 0,
    }
}

fn access_key(access: GroupDeviceAccess) -> &'static str {
    match access {
        GroupDeviceAccess::Operate => "machines.access.operate",
        GroupDeviceAccess::View => "machines.access.view",
        GroupDeviceAccess::None => "machines.access.none",
    }
}

fn access_description_key(access: GroupDeviceAccess) -> &'static str {
    match access {
        GroupDeviceAccess::Operate => "machines.access.operate_description",
        GroupDeviceAccess::View => "machines.access.view_description",
        GroupDeviceAccess::None => "machines.access.none_description",
    }
}

fn accepts_line(machine: &GroupMachineInfo) -> SharedString {
    match (machine.accepts_threads, machine.accepts_projects) {
        (Some(true), Some(true)) => t!("machines.accepts.both"),
        (Some(true), Some(false)) => t!("machines.accepts.threads"),
        (Some(false), Some(true)) => t!("machines.accepts.projects"),
        (Some(false), Some(false)) => t!("machines.accepts.neither"),
        _ => t!("machines.accepts.unknown"),
    }
    .into_owned()
    .into()
}

impl GroupSection {
    pub(crate) fn new(store: Entity<WorkspaceStore>, resolve: Resolve) -> Self {
        Self {
            store,
            resolve,
            observer: SpacesObserver::default(),
            motion: Default::default(),
            updates: HashMap::new(),
        }
    }

    fn update_machine(&mut self, machine: String, version: String, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let key = machine.clone();
        let wanted = version.clone();
        let poll = cx.spawn(async move |this, cx| {
            let mut unanswered = 0;
            let mut underway = false;
            loop {
                let asked =
                    store.update(cx, |store, cx| store.update_machine(&machine, &version, cx));
                let (shown, again) = match asked.await {
                    Ok(reply) if pending(&reply) => {
                        unanswered = 0;
                        underway = true;
                        (UpdateShown::Reply(Box::new(reply)), true)
                    }
                    Ok(reply) if reply.result == UpdateReply::CURRENT => {
                        (UpdateShown::Reply(Box::new(reply)), false)
                    }
                    Err(_) if underway && unanswered + 1 < UNANSWERED_POLLS_WHILE_RESTARTING => {
                        unanswered += 1;
                        (UpdateShown::Restarting, true)
                    }
                    Ok(reply)
                        if underway
                            && unreached(&reply)
                            && unanswered + 1 < UNANSWERED_POLLS_WHILE_RESTARTING =>
                    {
                        unanswered += 1;
                        (UpdateShown::Restarting, true)
                    }
                    Ok(reply) => (UpdateShown::Reply(Box::new(reply)), false),
                    Err(error) => (UpdateShown::Unreachable(error), false),
                };
                let updated = this.update(cx, |section, cx| {
                    if let Some(update) = section.updates.get_mut(&machine) {
                        update.shown = shown;
                    }
                    cx.notify();
                });
                if updated.is_err() || !again {
                    return;
                }
                cx.background_executor().timer(UPDATE_POLL).await;
            }
        });
        self.updates.insert(
            key,
            MachineUpdate {
                version: wanted,
                shown: UpdateShown::Asking,
                _poll: poll,
            },
        );
        cx.notify();
    }

    fn spaces(&self, cx: &mut App) -> Option<Entity<Spaces>> {
        (self.resolve)(&self.store, cx)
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spaces) = self.spaces(cx) else {
            return;
        };
        let id = machine.id.clone();
        super::confirm_destructive(
            ts!("machines.remove_title", name = machine.title()),
            ts!("machines.remove_description"),
            ts!("machines.remove"),
            move |window, cx| act(&spaces, GroupAction::RemoveMachine(id.clone()), window, cx),
            window,
            cx,
        );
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

    fn set_access(
        &mut self,
        current: GroupDeviceAccess,
        next: GroupDeviceAccess,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if next == current {
            return;
        }
        if reach(next) > reach(current) {
            self.act(GroupAction::SetDeviceAccess(next), window, cx);
            return;
        }
        let Some(spaces) = self.spaces(cx) else {
            return;
        };
        let (title, description) = match next {
            GroupDeviceAccess::View => (
                "machines.access.confirm_view_title",
                "machines.access.confirm_view",
            ),
            _ => (
                "machines.access.confirm_none_title",
                "machines.access.confirm_none",
            ),
        };
        super::confirm_destructive(
            tr_s!(title),
            tr_s!(description),
            tr_s!(access_key(next)),
            move |window, cx| act(&spaces, GroupAction::SetDeviceAccess(next), window, cx),
            window,
            cx,
        );
    }

    fn switch_rows(
        &self,
        group: &GroupInfo,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let operate = group.device_access == GroupDeviceAccess::Operate;
        let accept = |id: &'static str,
                      title: &'static str,
                      description: &'static str,
                      checked: bool,
                      action: fn(bool) -> GroupAction| {
            ToggleRow::new(
                id,
                tr!(title),
                checked,
                compact,
                cx.listener(move |section, checked: &bool, window, cx| {
                    section.act(action(*checked), window, cx);
                }),
            )
            .description(if operate {
                tr!(description)
            } else {
                tr!("machines.access.follows")
            })
            .disabled(!operate)
            .into_any_element()
        };
        let threads = accept(
            "group-accept-threads",
            "group.accept_threads.title",
            "group.accept_threads.description",
            group.accept_threads,
            GroupAction::SetAcceptThreads,
        );
        let projects = accept(
            "group-accept-projects",
            "group.accept_projects.title",
            "group.accept_projects.description",
            group.accept_projects,
            GroupAction::SetAcceptProjects,
        );
        let current = group.device_access;
        let options = [
            GroupDeviceAccess::Operate,
            GroupDeviceAccess::View,
            GroupDeviceAccess::None,
        ]
        .into_iter()
        .map(|access| SelectRowOption {
            value: access,
            id: SharedString::from(match access {
                GroupDeviceAccess::Operate => "group-device-access-operate",
                GroupDeviceAccess::View => "group-device-access-view",
                GroupDeviceAccess::None => "group-device-access-none",
            }),
            label: tr!(access_key(access)).into(),
            description: None,
            selected: access == current,
        })
        .collect();
        let section = cx.entity().downgrade();
        let access = crate::settings_rows::SelectRow::new(
            "group-device-access",
            tr!("machines.access.title"),
            tr!(access_key(current)),
            options,
            move |next, window, cx| {
                let _ = section.update(cx, |section, cx| {
                    section.set_access(current, next, window, cx);
                });
            },
        )
        .menu_width(200.)
        .description(tr_s!(access_description_key(current)))
        .render_with(
            crate::settings_rows::flip_row(&self.motion, "group-device-access", compact),
            cx,
        );
        let updates = ToggleRow::new(
            "group-accept-updates",
            tr!("group.accept_updates.title"),
            group.accept_updates,
            compact,
            cx.listener(|section, checked: &bool, window, cx| {
                section.act(GroupAction::SetAcceptUpdates(*checked), window, cx);
            }),
        )
        .description(tr!("group.accept_updates.description"))
        .into_any_element();
        vec![threads, projects, updates, access]
    }

    fn leave(&mut self, group: &GroupInfo, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spaces) = self.spaces(cx) else {
            return;
        };
        super::confirm_destructive(
            ts!("leave_title", name = group.name.clone()),
            ts!("leave_description"),
            ts!("leave"),
            move |window, cx| act(&spaces, GroupAction::Leave, window, cx),
            window,
            cx,
        );
    }

    fn intro(&self, compact: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let risk = kids!(
            notice(cx.theme().warning, cx)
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
        let updates = &self.updates;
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
                let secondary = |text: SharedString| {
                    div()
                        .text_secondary(compact, cx)
                        .overflow_hidden()
                        .child(fade_text(text))
                };
                let id = machine.id.clone();
                let update_to = updatable_to(machine, latest.as_deref()).filter(|_| {
                    !updates
                        .get(&machine.id)
                        .is_some_and(MachineUpdate::underway)
                });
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
                                ), if !machine.this_machine => secondary(accepts_line(machine)), ..machine.version.as_ref().map(|version| secondary(
                                    super::version_label(
                                        &version.app_version,
                                        version.protocol_version,
                                    )
                                    .into(),
                                )), if let Some(line) = updates
                                    .get(&machine.id)
                                    .map(|update| update_line(&update.version, &update.shown))
                                    .or_else(|| match offer(machine, latest.as_deref()) {
                                        Some(Offer::LeftOut(reason)) => {
                                            Some(update_line("", &UpdateShown::Reply(Box::new(UpdateReply::refused(reason)))))
                                        }
                                        _ => None,
                                    }) => secondary(line)), if machine.this_machine => div()
                                .flex_none()
                                .text_secondary(compact, cx)
                                .child(fade_text(t!("machines.this"))), if let Some(version) = update_to => Button::new(ss!("group-machine-update-{}", machine.id))
                                .ghost_compact()
                                .label(t!("machines.update.action", version = version.clone()))
                                .on_click(cx.listener({
                                    let id = machine.id.clone();
                                    move |section, _, _, cx| {
                                        section.update_machine(id.clone(), version.clone(), cx);
                                    }
                                })), Button::new_dbg(ss!("group-machine-rename-{}", machine.id))
                            .ghost_compact()
                            .label(tr!("machines.label.rename"))
                            .on_click(cx.listener(move |section, _, window, cx| {
                                section.rename(&rename, window, cx);
                            })), if !machine.this_machine => Button::new(ss!("group-machine-remove-{}", machine.id))
                                .ghost_compact()
                                .danger()
                                .label(t!("machines.remove"))
                                .on_click(cx.listener(move |section, _, window, cx| {
                                    section.remove_machine(&remove, window, cx);
                                })))
                    .into_any_element()
            },
        );
        let offered: Vec<String> = group
            .machines
            .iter()
            .filter(|machine| {
                updatable_to(machine, latest.as_deref()).is_some()
                    && !self
                        .updates
                        .get(&machine.id)
                        .is_some_and(MachineUpdate::underway)
            })
            .map(|machine| machine.id.clone())
            .collect();
        let mut children = vec![rows.render(v_flex().w_full())];
        if let (Some(version), true) = (latest, offered.len() > 1) {
            children.push(
                group_row(cx)
                    .child(
                        Button::new("group-machines-update-all")
                            .ghost_outline_compact()
                            .label(t!("machines.update.all", version = version.clone()))
                            .on_click(cx.listener(move |section, _, _, cx| {
                                for machine in &offered {
                                    section.update_machine(machine.clone(), version.clone(), cx);
                                }
                            })),
                    )
                    .into_any_element(),
            );
        }
        settings_group(t!("machines.section"), children, cx).into_any_element()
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
                kids!(
                    row_frame(compact, cx),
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
                        .on_click(cx.listener(move |section, _, window, cx| {
                            section.act(GroupAction::Admit(id.clone()), window, cx);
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
            t!("leave"),
            cx,
        )
        .dbg("group-leave")
        .cursor_pointer()
        .bg(fill)
        .on_hover(on_hover)
        .text_body(compact, cx)
        .text_color(cx.theme().danger_foreground)
        .child(fade_text(t!("leave")))
        .on_click(cx.listener(move |section, _, window, cx| {
            section.leave(&leave, window, cx);
        }))
        .into_any_element();
        let gap = section_gap(cx);
        kids!(
            v_flex().w_full(),
            settings_group(
                t!("section"),
                std::iter::once(name)
                    .chain(self.switch_rows(group, compact, cx))
                    .collect(),
                cx,
            )
            .child(super::footnote_with_docs(
                t!("detail_note"),
                "machine-groups",
                compact,
                cx,
            )),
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
        let off = crate::motion::shown_if("group-off", state.is_none(), window, cx).map(|shown| {
            shown.fold(settings_group(
                t!("section"),
                vec![empty_row(tr!("remote.hosting_off"), cx).into_any_element()],
                cx,
            ))
        });
        let detail = crate::motion::shown(
            "group-detail",
            state.clone().flatten().flatten(),
            window,
            cx,
        )
        .map(|shown| shown.fold(self.detail(&shown.value, compact, window, cx)));
        let intro =
            crate::motion::shown_if("group-intro", matches!(state, Some(Some(None))), window, cx)
                .map(|shown| {
                    shown.fold(
                        v_flex()
                            .w_full()
                            .gap(section_gap(cx))
                            .children(self.intro(compact, cx)),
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

fn brought(spaces: &Entity<Spaces>, cx: &App) -> Vec<String> {
    spaces
        .read(cx)
        .devices()
        .iter()
        .filter(|device| {
            device.access == DeviceAccess::Full && tcode_client::pairing::valid_host_id(&device.id)
        })
        .map(|device| super::device_label(&device.name, device.platform.as_deref()))
        .collect()
}

fn brought_warning(devices: &[String], compact: bool, cx: &App) -> impl IntoElement {
    kids!(
        notice(cx.theme().warning, cx)
            .flex_col()
            .items_start()
            .text_body(compact, cx)
            .dbg("group-brought"),
        div()
            .text_caption(cx)
            .text_color(cx.theme().warning_foreground)
            .child(if devices.is_empty() {
                t!("brought.none")
            } else {
                t!("brought.title")
            }),
        ..devices
            .iter()
            .map(|label| div().child(format!("• {label}")))
    )
}

fn open_create(spaces: Entity<Spaces>, window: &mut Window, cx: &mut App) {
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

pub(crate) fn invitation_note(group: &str, compact: bool, cx: &App) -> impl IntoElement {
    div()
        .text_secondary(compact, cx)
        .dbg("group-invitation-note")
        .child(t!("invitation_note", name = group.to_owned()))
}

#[cfg(any(feature = "remote-hosting", target_family = "wasm"))]
fn act(spaces: &Entity<Spaces>, action: GroupAction, window: &mut Window, cx: &mut App) {
    let task = spaces.update(cx, |spaces, cx| spaces.act_group(action, cx));
    report("group.failed", task, window, cx);
}

#[cfg(all(test, feature = "remote-hosting"))]
mod tests {
    use super::*;
    use gpui::{BorrowAppContext as _, Render, TestAppContext, VisualTestContext, px};
    use tcode_protocol::HostingAction;

    struct Probe(Entity<GroupSection>);

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            v_flex().size_full().child(self.0.clone())
        }
    }

    fn draw(cx: &mut VisualTestContext) {
        crate::test_frames::draw_ticks(cx, 2);
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        crate::test_frames::click_draw(cx, selector);
        draw(cx);
    }

    fn group(cx: &mut VisualTestContext) -> GroupInfo {
        cx.read(|cx| {
            cx.global::<super::super::RemoteController>()
                .hosting(HostingAction::State)
                .unwrap()
                .group
                .unwrap()
        })
    }

    fn choose_access(option: &'static str, cx: &mut VisualTestContext) {
        click("group-device-access", cx);
        click(option, cx);
        if option != "group-device-access-operate" {
            cx.simulate_keystrokes("enter");
            draw(cx);
        }
    }

    #[gpui::test]
    fn the_accept_switches_follow_what_other_devices_may_do(cx: &mut TestAppContext) {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        cx.update(crate::test_client::init);
        cx.executor().allow_parking();
        let root = crate::store::tests::scratch_root("group-accept");
        let (controller, _mux, link, _rx, _tx) =
            crate::test_client::remote_controller(&root, Some("Studio"));
        controller
            .hosting(HostingAction::Group(GroupAction::Create {
                name: "Home".into(),
            }))
            .unwrap();
        cx.update(|cx| cx.set_global(controller));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let store = cx.new(|cx| {
                WorkspaceStore::new_attached(
                    link,
                    crate::store::WorkspaceAttachment::Local,
                    None,
                    None,
                    cx,
                )
            });
            let section = cx.new(|_| GroupSection::new(store, super::super::spaces::this_machine));
            let probe = cx.new(|_| Probe(section));
            gpui_base::Root::new(probe, window, cx)
        });
        cx.simulate_resize(gpui::size(px(900.), px(1400.)));
        draw(cx);

        choose_access("group-device-access-view", cx);
        assert_eq!(group(cx).device_access, GroupDeviceAccess::View);
        click("group-accept-projects", cx);
        assert!(
            !group(cx).accept_projects,
            "a switch that follows the devices' access sends nothing"
        );

        choose_access("group-device-access-operate", cx);
        click("group-accept-projects", cx);
        assert!(group(cx).accept_projects, "the switch works again");

        cx.update(|_, cx| {
            cx.update_global::<super::super::RemoteController, _>(|controller, _| {
                controller.stop_hosting()
            });
        });
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod offer_tests {
    use super::*;
    use tcode_protocol::{BuildVersion, UpdateWay};

    fn machine(version: &str, protocol: u32, mode: UpdateMode) -> GroupMachineInfo {
        GroupMachineInfo {
            id: "m".into(),
            name: "m".into(),
            this_machine: false,
            label: None,
            accepts_threads: None,
            accepts_projects: None,
            accepts_updates: None,
            version: Some(BuildVersion {
                app_version: version.into(),
                protocol_version: protocol,
                min_protocol_version: protocol,
                update: UpdateWay::new(mode),
            }),
        }
    }

    fn shown(offer: Option<Offer>) -> Option<Result<String, String>> {
        offer.map(|offer| match offer {
            Offer::Update(version) => Ok(version),
            Offer::LeftOut(reason) => Err(reason.to_owned()),
        })
    }

    #[test]
    fn a_machine_is_offered_an_update_only_when_it_can_install_one_itself() {
        let now = tcode_protocol::PROTOCOL_VERSION;
        let latest = Some("0.6.1");
        let refused = |reason: &str| Some(Err(reason.to_owned()));
        let cases = [
            (
                machine("0.6.0", now, UpdateMode::InPlace),
                Some(Ok("0.6.1".to_owned())),
            ),
            (machine("0.6.1", now, UpdateMode::InPlace), None),
            (machine("0.6.2", now, UpdateMode::InPlace), None),
            (
                machine("0.6.0", now, UpdateMode::DownloadOnly),
                refused(UpdateMode::DownloadOnly.name()),
            ),
            (
                machine("0.6.0", now, UpdateMode::Managed),
                refused(UpdateMode::Managed.name()),
            ),
            (
                machine("0.5.9", 39, UpdateMode::NotifyOnly),
                refused("too_old"),
            ),
            (
                GroupMachineInfo {
                    accepts_updates: Some(false),
                    ..machine("0.6.0", now, UpdateMode::InPlace)
                },
                refused(UpdateReply::OFF),
            ),
            (
                GroupMachineInfo {
                    this_machine: true,
                    ..machine("0.6.0", now, UpdateMode::InPlace)
                },
                None,
            ),
        ];
        for (machine, expected) in cases {
            assert_eq!(shown(offer(&machine, latest)), expected, "{machine:?}");
        }
    }
}
