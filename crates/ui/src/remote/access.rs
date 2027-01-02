use crate::ui_prelude::*;
use std::rc::Rc;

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

pub(super) type SetRoles = Rc<dyn Fn(MachineRoles, &mut Surface, &mut ClientUi)>;

const INBOUND: [Inbound; 4] = [
    Inbound::Off,
    Inbound::ReadOnly,
    Inbound::Dispatch,
    Inbound::All,
];

pub(super) fn own_interface(store: &Model<WorkspaceStore>, cx: &ClientUi) -> bool {
    store.read(cx).is_own()
}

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
) -> Option<SmolStr> {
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

pub(super) fn roles_words(roles: MachineRoles) -> SmolStr {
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

pub(super) fn machine_words(machine: &GroupMachineInfo) -> Option<SmolStr> {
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

pub(super) fn machine_square(
    face: &MachineFace,
    compact: bool,
    cx: &ClientUi,
) -> crate::scene::Block {
    crate::material::machine_square(face, if compact { 24. } else { 20. }, cx)
}

fn value_row(title: SmolStr, value: impl Into<SmolStr>, compact: bool, cx: &ClientUi) -> Widget {
    kids!(
        flat_row(hstack().items_center(), compact, cx),
        flat_labels(title, None, compact, cx),
        block()
            .fixed()
            .text_secondary(compact, cx)
            .child(value.into())
    )
    .widget()
}

pub(super) fn stacking_row(compact: bool, cx: &ClientUi) -> crate::scene::Block {
    let row = if compact {
        vstack().items_start()
    } else {
        hstack().items_center()
    };
    flat_row(row, compact, cx)
}

fn choice_row(
    id: SmolStr,
    title: SmolStr,
    options: Vec<(SmolStr, SmolStr, bool, MachineRoles)>,
    set: &SetRoles,
    compact: bool,
    cx: &ClientUi,
) -> Widget {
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
            .fixed()
            .aria_label(title)
            .choices(choices)
            .when(compact, |group| group.fill_width())
    )
    .widget()
}

fn toggle_row(
    id: SmolStr,
    title: SmolStr,
    on: bool,
    with: impl Fn(bool) -> MachineRoles + 'static,
    set: Option<&SetRoles>,
    compact: bool,
    cx: &ClientUi,
) -> Widget {
    match set.cloned() {
        Some(set) => ToggleRow::new(id, title, on, compact, move |on: &bool, window, cx| {
            set(with(*on), window, cx)
        })
        .flat()
        .widget(),
        None => value_row(title, t_if!(on, "on", "off"), compact, cx),
    }
}

pub(super) fn access_rows(
    id: &'static str,
    roles: MachineRoles,
    set: Option<&SetRoles>,
    compact: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let roles = MachineRoles {
        listed: true,
        ..roles
    };
    let people_title = SmolStr::from(ts!("people.title"));
    let threads_title = SmolStr::from(ts!("threads.title"));
    let threads_label = |inbound| {
        SmolStr::from(tr_s!(&format!(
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
    kids!(vstack().fill_width(), people, ..updates, threads, projects).widget()
}

pub(super) fn default_block(
    roles: MachineRoles,
    set: Option<&SetRoles>,
    error: Option<SmolStr>,
    compact: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> crate::scene::Block {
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
        .widget(),
        None => value_row(title.into(), t_if!(open, "on", "off"), compact, cx),
    };
    let children = crate::motion::fold_if("access-block", open, window, cx, |window, cx| {
        let rows = access_rows("access", roles, set, compact, window, cx);
        flat_children(rows, cx)
    });
    kids!(vstack().fill_width(), top, ..children)
}

pub(super) type NewInvitation = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

pub(super) fn new_invitation_button(on_new: NewInvitation, compact: bool, cx: &ClientUi) -> Button {
    outlined_action(Button::new_dbg("remote-new-invitation"), compact, cx)
        .label(tr!("remote.invite.new"))
        .on_activate(move |_, window, cx| on_new(window, cx))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn invitation_card(
    link: &str,
    remaining: u64,
    by: Option<SmolStr>,
    actions: Vec<Button>,
    reflow: crate::motion::reflow::Reflow,
    compact: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> crate::scene::Block {
    let copied = link.to_owned();
    let expires = tr_s!(
        "remote.invite.expires",
        time = crate::time::format_countdown(remaining)
    );
    let standing = match by {
        Some(by) => format!("{expires} · {}", tr!("remote.invite.by", name = by)),
        None => expires,
    };
    let qr_open = window.local("remote-invitation-qr-open", cx, |_, _| false);
    let shows_qr = !compact || *qr_open.read(cx);
    let toggle_qr = compact.then(|| {
        let label = if shows_qr {
            tr!("remote.hide_qr")
        } else {
            tr!("remote.show_qr")
        };
        quiet_action(
            Button::new_dbg("remote-invitation-show-qr").label(label),
            compact,
            cx,
        )
        .on_activate(move |_, _, cx| {
            qr_open.update(cx, |open, cx| {
                *open = !*open;
                cx.changed();
            })
        })
    });
    let buttons = kids!(
        hstack()
            .fixed()
            .max_width(crate::scene::fraction(1.))
            .gap(8.0)
            .flex_wrap()
            .items_center(),
        outlined_action(Button::new_dbg("remote-copy-invitation"), compact, cx)
            .label(tr!("remote.invite.copy"))
            .on_activate(move |_, window, cx| {
                cx.copy_text(copied.clone());
                window.notify_info(tr!("remote.invite.copied"), cx);
            }),
        ..actions,
        ..toggle_qr
    );
    let text = kids!(
        hstack().fill_width().flex_wrap().gap(8.0).items_center(),
        kids!(
            vstack().grow().min_width(200.),
            fade_mono(link.to_owned(), compact, cx),
            crate::typography::secondary(standing, compact, cx)
        ),
        buttons
    );
    flat_row(vstack(), compact, cx)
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

pub(super) fn no_invitation_row(
    create: Button,
    compact: bool,
    cx: &ClientUi,
) -> crate::scene::Block {
    flat_row(hstack().items_center(), compact, cx)
        .dbg("remote-invitation-none")
        .child(create)
}
