use crate::ui_prelude::*;
use std::rc::Rc;

use gpui::ClipboardItem;
use tcode_protocol::{
    GroupAccess, GroupChoice, GroupDeviceAccess, GroupMachineInfo, Hidden, Inbound, MachineRoles,
};

use super::qr::beside_qr;
use crate::material::{
    MachineFace, flat_children, flat_labels, flat_row, outlined_action, quiet_action,
};
use crate::settings_rows::ToggleRow;
use crate::store::WorkspaceStore;
use crate::widgets::choice::{Choice, ChoiceGroup};

crate::tr_scope!("remote.access.");

pub(super) type SetRoles = Rc<dyn Fn(MachineRoles, &mut Window, &mut App)>;

const INBOUND: [Inbound; 4] = [
    Inbound::Off,
    Inbound::ReadOnly,
    Inbound::Dispatch,
    Inbound::All,
];

pub(super) fn own_interface(store: &Entity<WorkspaceStore>, cx: &App) -> bool {
    !store.read(cx).is_remote()
        || cx
            .try_global::<super::ClientAttachment>()
            .is_some_and(|attachment| attachment.host().fixed_machine())
}

#[expect(dead_code, reason = "the Add flow of rr/u3 calls it once merged")]
pub(super) fn joining_access(roles: Option<MachineRoles>, open: bool) -> GroupAccess {
    let closed = roles.filter(|roles| roles.invisible);
    match (open, closed) {
        (false, _) => GroupAccess {
            choice: GroupChoice::Closed,
            custom: None,
        },
        (true, Some(roles)) => GroupAccess {
            choice: GroupChoice::Custom,
            custom: Some(MachineRoles {
                invisible: false,
                ..roles
            }),
        },
        (true, None) => GroupAccess::default(),
    }
}

fn inbound_name(inbound: Inbound) -> &'static str {
    match inbound {
        Inbound::Off => "off",
        Inbound::ReadOnly => "read_only",
        Inbound::Dispatch => "dispatch",
        Inbound::All => "all",
    }
}

fn words(
    devices: Option<GroupDeviceAccess>,
    inbound: Option<Inbound>,
    projects: Option<bool>,
) -> Option<SharedString> {
    let mut words = Vec::new();
    match devices {
        Some(GroupDeviceAccess::Operate) => words.push(ts!("words.operate")),
        Some(GroupDeviceAccess::View) => words.push(ts!("words.view")),
        Some(GroupDeviceAccess::None) | None => {}
    }
    if let Some(inbound) = inbound {
        words.push(tr_s!(&format!(
            "remote.access.words.threads_{}",
            inbound_name(inbound)
        )));
    }
    if projects == Some(true) {
        words.push(ts!("words.projects"));
    }
    (!words.is_empty()).then(|| words.join(" · ").into())
}

pub(super) fn roles_words(roles: MachineRoles) -> SharedString {
    if roles.invisible {
        return ts!("closed").into();
    }
    words(
        Some(roles.device_access()),
        Some(roles.inbound),
        Some(roles.accept_projects),
    )
    .unwrap_or_default()
}

pub(super) fn closed_to_group(machine: &GroupMachineInfo) -> bool {
    machine.hidden == Some(Hidden::FromGroup)
}

pub(super) fn machine_words(machine: &GroupMachineInfo) -> Option<SharedString> {
    if closed_to_group(machine) {
        return None;
    }
    words(
        machine.device_access,
        machine.inbound,
        machine.accepts_projects,
    )
}

pub(super) fn machine_face(machine: &GroupMachineInfo, this: bool) -> MachineFace {
    if this && machine.icon.is_none() {
        MachineFace::Glyph(IconName::Laptop)
    } else {
        MachineFace::named(machine.title(), machine.icon.as_deref())
    }
}

pub(super) fn machine_square(face: &MachineFace, compact: bool, cx: &App) -> gpui::Div {
    crate::material::machine_square(face, px(if compact { 24. } else { 20. }), cx)
}

fn value_row(
    title: SharedString,
    value: impl Into<SharedString>,
    compact: bool,
    cx: &App,
) -> AnyElement {
    kids!(
        flat_row(h_flex().items_center(), compact, cx),
        flat_labels(title, None, compact, cx),
        div()
            .flex_none()
            .text_secondary(compact, cx)
            .child(value.into())
    )
    .into_any_element()
}

pub(super) fn stacking_row(compact: bool, cx: &App) -> gpui::Div {
    let row = if compact {
        v_flex().items_start()
    } else {
        h_flex().items_center()
    };
    flat_row(row, compact, cx)
}

fn choice_row(
    id: SharedString,
    title: SharedString,
    options: Vec<(SharedString, SharedString, bool, MachineRoles)>,
    set: &SetRoles,
    compact: bool,
    cx: &App,
) -> AnyElement {
    let choices = options.into_iter().map(|(id, label, selected, roles)| {
        let set = set.clone();
        Choice::new(id, label)
            .selected(selected)
            .on_select(move |window, cx| set(roles, window, cx))
    });
    kids!(
        stacking_row(compact, cx),
        flat_labels(title.clone(), None, compact, cx),
        ChoiceGroup::new(id)
            .outlined()
            .compact(compact)
            .flex_none()
            .aria_label(title)
            .choices(choices)
            .when(compact, |group| group.w_full())
    )
    .into_any_element()
}

fn toggle_row(
    id: SharedString,
    title: SharedString,
    on: bool,
    with: impl Fn(bool) -> MachineRoles + 'static,
    set: Option<&SetRoles>,
    compact: bool,
    cx: &App,
) -> AnyElement {
    match set.cloned() {
        Some(set) => ToggleRow::new(id, title, on, compact, move |on: &bool, window, cx| {
            set(with(*on), window, cx)
        })
        .flat()
        .into_any_element(),
        None => value_row(title, t_if!(on, "on", "off"), compact, cx),
    }
}

pub(super) fn access_rows(
    id: &'static str,
    roles: MachineRoles,
    set: Option<&SetRoles>,
    compact: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let roles = MachineRoles {
        listed: true,
        ..roles
    };
    let people_title = SharedString::from(ts!("people.title"));
    let threads_title = SharedString::from(ts!("threads.title"));
    let threads_label = |inbound| {
        SharedString::from(tr_s!(&format!(
            "remote.access.threads.{}",
            inbound_name(inbound)
        )))
    };
    let (people, threads) = match set {
        Some(set) => (
            choice_row(
                ss!("{id}-people"),
                people_title,
                [
                    ("view", ts!("people.view"), true),
                    ("operate", ts!("people.operate"), false),
                ]
                .into_iter()
                .map(|(name, label, view_only)| {
                    (
                        ss!("{id}-{name}"),
                        label.into(),
                        roles.view_only == view_only,
                        MachineRoles { view_only, ..roles },
                    )
                })
                .collect(),
                set,
                compact,
                cx,
            ),
            choice_row(
                ss!("{id}-threads"),
                threads_title,
                INBOUND
                    .into_iter()
                    .map(|inbound| {
                        (
                            ss!("{id}-threads-{}", inbound_name(inbound).replace('_', "-")),
                            threads_label(inbound),
                            roles.inbound == inbound,
                            MachineRoles { inbound, ..roles },
                        )
                    })
                    .collect(),
                set,
                compact,
                cx,
            ),
        ),
        None => (
            value_row(
                people_title,
                t_if!(roles.view_only, "people.view", "people.operate"),
                compact,
                cx,
            ),
            value_row(threads_title, threads_label(roles.inbound), compact, cx),
        ),
    };
    let updates = crate::motion::fold_if(
        ss!("{id}-updates-shown"),
        !roles.view_only,
        window,
        cx,
        |_, cx| {
            flat_children(
                toggle_row(
                    ss!("{id}-updates"),
                    ts!("updates").into(),
                    roles.accept_updates,
                    move |accept_updates| MachineRoles {
                        accept_updates,
                        ..roles
                    },
                    set,
                    compact,
                    cx,
                ),
                cx,
            )
        },
    );
    let projects = toggle_row(
        ss!("{id}-projects"),
        ts!("projects").into(),
        roles.accept_projects,
        move |accept_projects| MachineRoles {
            accept_projects,
            ..roles
        },
        set,
        compact,
        cx,
    );
    kids!(v_flex().w_full(), people, ..updates, threads, projects).into_any_element()
}

pub(super) fn default_block(
    roles: MachineRoles,
    set: Option<&SetRoles>,
    error: Option<SharedString>,
    compact: bool,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let title = ts!("title");
    let open = !roles.invisible;
    let top = match set.cloned() {
        Some(set) => ToggleRow::new(
            "access-open",
            title,
            open,
            compact,
            move |open, window, cx| {
                set(
                    MachineRoles {
                        invisible: !*open,
                        listed: true,
                        ..roles
                    },
                    window,
                    cx,
                )
            },
        )
        .flat()
        .error(error)
        .into_any_element(),
        None => value_row(title.into(), t_if!(open, "on", "off"), compact, cx),
    };
    let children = crate::motion::fold_if("access-block", open, window, cx, |window, cx| {
        let rows = access_rows("access", roles, set, compact, window, cx);
        flat_children(rows, cx)
    });
    kids!(v_flex().w_full(), top, ..children)
}

pub(super) type NewInvitation = Rc<dyn Fn(&mut Window, &mut App)>;

pub(super) fn new_invitation_button(on_new: NewInvitation, compact: bool, cx: &App) -> Button {
    outlined_action(Button::new_dbg("remote-new-invitation"), compact, cx)
        .label(tr!("remote.invite.new"))
        .on_click(move |_, window, cx| on_new(window, cx))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn invitation_card(
    link: &str,
    remaining: u64,
    by: Option<SharedString>,
    actions: Vec<Button>,
    reflow: crate::motion::reflow::Reflow,
    compact: bool,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let copied = link.to_owned();
    let expires = tr_s!(
        "remote.invite.expires",
        time = crate::time::format_countdown(remaining)
    );
    let standing = match by {
        Some(by) => format!("{expires} · {}", tr!("remote.invite.by", name = by)),
        None => expires,
    };
    let qr_open = window.use_keyed_state("remote-invitation-qr-open", cx, |_, _| false);
    let shows_qr = !compact || *qr_open.read(cx);
    let toggle_qr = compact.then(|| {
        let label = if shows_qr {
            tr!("spaces.machines.hide_qr")
        } else {
            tr!("spaces.machines.show_qr")
        };
        quiet_action(
            Button::new_dbg("remote-invitation-show-qr").label(label),
            compact,
            cx,
        )
        .on_click(move |_, _, cx| {
            qr_open.update(cx, |open, cx| {
                *open = !*open;
                cx.notify();
            })
        })
    });
    let buttons = kids!(
        h_flex()
            .flex_none()
            .max_w_full()
            .gap_2()
            .flex_wrap()
            .items_center(),
        outlined_action(Button::new_dbg("remote-copy-invitation"), compact, cx)
            .label(tr!("remote.invite.copy"))
            .on_click(move |_, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                window.notify_info(tr!("remote.invite.copied"), cx);
            }),
        ..actions,
        ..toggle_qr
    );
    let text = kids!(
        h_flex().w_full().flex_wrap().gap_2().items_center(),
        kids!(
            v_flex().flex_1().min_w(px(200.)),
            fade_mono(link.to_owned(), compact, cx),
            crate::typography::secondary(standing, compact, cx)
        ),
        buttons
    );
    flat_row(v_flex(), compact, cx)
        .child(beside_qr(
            "remote-invitation-qr",
            reflow,
            text,
            shows_qr.then_some(link),
            compact,
            window,
            cx,
        ))
        .dbg("remote-invitation")
}

pub(super) fn no_invitation_row(create: Button, compact: bool, cx: &App) -> gpui::Div {
    flat_row(h_flex().items_center(), compact, cx)
        .dbg("remote-invitation-none")
        .child(create)
}
