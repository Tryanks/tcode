use std::cell::RefCell;

use gpui::{TestAppContext, VisualTestContext};
use tcode_protocol::{
    ClientPayload, Command, GroupDeviceAccess, GroupInfo, GroupMachineInfo, HostingState,
    MoveBlocker, ProjectMovePreview, Query, QueryResponse, ServerEvent, Topic,
};

use super::*;
use crate::store::WorkspaceAttachment;
use crate::test_client::{ScriptedHost, open_empty_root, project_at};
use crate::test_frames::{click, draw_settled};

struct Holder {
    host: ScriptedHost,
    unanswered: RefCell<Vec<tcode_protocol::ClientMessage>>,
}

impl Holder {
    fn sync(&self, cx: &mut VisualTestContext) {
        self.host.poll();
        cx.run_until_parked();
        draw_settled(cx);
    }

    fn take(&self, mut wanted: impl FnMut(&ClientPayload) -> bool) -> Vec<(u64, ClientPayload)> {
        let mut unanswered = self.unanswered.borrow_mut();
        unanswered.extend(self.host.drain_outgoing());
        let (taken, kept) = unanswered
            .drain(..)
            .partition::<Vec<_>, _>(|message| wanted(&message.payload));
        *unanswered = kept;
        taken.into_iter().map(|m| (m.id, m.payload)).collect()
    }

    fn previews(&self) -> Vec<(u64, String)> {
        self.take(|p| matches!(p, ClientPayload::Query(Query::ProjectMovePreview { .. })))
            .into_iter()
            .map(|(id, p)| match p {
                ClientPayload::Query(Query::ProjectMovePreview {
                    project_id,
                    machine,
                }) => {
                    assert_eq!(project_id, "app");
                    (id, machine)
                }
                _ => unreachable!(),
            })
            .collect()
    }

    fn commands(&self) -> Vec<Command> {
        self.take(|p| matches!(p, ClientPayload::Command(_)))
            .into_iter()
            .map(|(_, p)| match p {
                ClientPayload::Command(command) => command,
                _ => unreachable!(),
            })
            .collect()
    }

    fn answer_preview(&self, id: u64, preview: ProjectMovePreview, cx: &mut VisualTestContext) {
        self.host
            .reply_query(id, Ok(QueryResponse::ProjectMovePreview(preview)));
        self.sync(cx);
    }
}

fn machine(id: &str, this_machine: bool, accepts_projects: Option<bool>) -> GroupMachineInfo {
    GroupMachineInfo {
        id: id.into(),
        name: id.into(),
        this_machine,
        label: None,
        accepts_threads: None,
        accepts_projects,
        accepts_updates: None,
        version: None,
        inbound: None,
        hidden: None,
        device_access: None,
        icon: None,
    }
}

fn preview(blockers: Vec<MoveBlocker>) -> ProjectMovePreview {
    ProjectMovePreview {
        default_root: "/home/me/app".into(),
        git: true,
        branches: 2,
        bytes: 4 << 20,
        dirty_checkouts: 0,
        threads: 3,
        archived_threads: 0,
        ignored_files: vec![".env".into()],
        blockers,
        relayed: false,
    }
}

fn holder_window(
    cx: &mut TestAppContext,
) -> (Entity<WorkspaceStore>, Holder, &mut VisualTestContext) {
    let host = ScriptedHost::manual(
        WorkspaceAttachment::Remote {
            host_id: "home".into(),
            host_name: "Home".into(),
        },
        cx,
    );
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    cx.update(|cx| {
        crate::shortcut::init(cx);
        cx.set_reduce_motion(true);
    });
    let store = host.store.clone();
    let holder = Holder {
        host,
        unanswered: RefCell::default(),
    };
    let (_, cx) = open_empty_root(cx);
    holder.host.push(
        Topic::Index,
        ServerEvent::IndexUpsertProject(project_at("app", std::path::Path::new("/home/me/app"))),
    );
    holder.sync(cx);
    (store, holder, cx)
}

#[gpui::test]
fn a_move_is_sent_to_the_holder_with_the_place_typed_and_the_box_as_left(cx: &mut TestAppContext) {
    let (store, holder, cx) = holder_window(cx);
    cx.update(|window, cx| open(store.clone(), "app".into(), window, cx));
    draw_settled(cx);
    holder.host.push(
        Topic::Hosting,
        ServerEvent::HostingReplaced(Box::new(HostingState {
            created_space_id: None,
            enabled: true,
            expires_in_secs: 0,
            host_id: "home".into(),
            host_name: "Home".into(),
            invite: None,
            devices: Vec::new(),
            spaces: Vec::new(),
            traverse: Vec::new(),
            roles: None,
            own_interfaces: None,
            group: Some(GroupInfo {
                id: "group".into(),
                name: "Desk".into(),
                machines: vec![
                    machine("home", true, Some(true)),
                    machine("studio", false, Some(true)),
                    machine("lab", false, Some(true)),
                    machine("laptop", false, Some(false)),
                    machine("newcomer", false, None),
                    GroupMachineInfo {
                        hidden: Some(tcode_protocol::Hidden::FromGroup),
                        ..machine("attic", false, Some(true))
                    },
                ],
                declined: Vec::new(),
                accept_threads: true,
                accept_projects: true,
                accept_updates: true,
                device_access: GroupDeviceAccess::Operate,
                devices: Vec::new(),
                access: None,
                direct: false,
                invitation: None,
            }),
            groups: Vec::new(),
        })),
    );
    holder.sync(cx);
    assert!(
        cx.debug_bounds("move-project-machine-home").is_none(),
        "the machine that holds the project is not a destination"
    );
    for (chosen, listed) in [
        (
            "move-project-machine-laptop",
            "move-project-machine-refused-laptop",
        ),
        (
            "move-project-machine-attic",
            "move-project-machine-refused-attic",
        ),
    ] {
        assert!(
            cx.debug_bounds(chosen).is_none() && cx.debug_bounds(listed).is_some(),
            "a machine that takes no projects, or is invisible to the group, is listed with the setting that keeps it out and cannot be chosen: {listed}"
        );
    }
    assert!(
        cx.debug_bounds("move-project-machine-refused-newcomer")
            .is_none()
            && cx.debug_bounds("move-project-machine-newcomer").is_none(),
        "a machine whose settings have not arrived yet is not listed"
    );

    click(cx, "move-project-machine-studio");
    let [(_, machine)] = holder.previews().try_into().expect("one preview asked");
    assert_eq!(machine, "studio");
    click(cx, "move-project-machine-lab");
    let [(id, machine)] = holder.previews().try_into().expect("one preview asked");
    assert_eq!(machine, "lab");
    holder.answer_preview(id, preview(Vec::new()), cx);
    click(cx, "move-project-root");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    cx.simulate_input("/srv/app");
    click(cx, "move-project-ignored");
    click(cx, "move-project-apply");
    assert_eq!(
        holder.commands(),
        [Command::MoveProject {
            project_id: "app".into(),
            machine: "lab".into(),
            root: "/srv/app".into(),
            include_ignored: false,
        }]
    );
}

#[gpui::test]
fn a_move_is_cancelled_only_by_confirming_the_question_in_its_view(cx: &mut TestAppContext) {
    let (store, holder, cx) = holder_window(cx);
    holder.host.push(
        Topic::ProjectMoves,
        ServerEvent::ProjectMovesReplaced(tcode_protocol::ProjectMovesState {
            moving: vec![tcode_protocol::ProjectMoveStatus {
                move_id: "move".into(),
                project_id: "app".into(),
                machine: "lab".into(),
                phase: tcode_protocol::MovePhase::SendingCode,
                done: 1 << 20,
                total: 4 << 20,
                commit_unknown: false,
                paused: None,
            }],
            ended: Vec::new(),
        }),
    );
    holder.sync(cx);
    cx.update(|window, cx| open(store.clone(), "app".into(), window, cx));
    draw_settled(cx);
    holder.commands();

    click(cx, "move-progress-cancel");
    assert!(
        cx.debug_bounds("move-progress-cancel").is_none(),
        "the view asks in place of its progress"
    );
    click(cx, "move-progress-keep");
    assert_eq!(holder.commands(), []);

    click(cx, "move-progress-cancel");
    click(cx, "move-progress-confirm");
    assert_eq!(
        holder.commands(),
        [Command::CancelProjectMove {
            project_id: "app".into(),
            force: false,
        }]
    );
}

#[gpui::test]
fn the_move_is_offered_when_the_only_other_machine_refuses_moves(cx: &mut TestAppContext) {
    let (store, holder, cx) = holder_window(cx);
    let group = |other: GroupMachineInfo| {
        ServerEvent::HostingReplaced(Box::new(HostingState {
            created_space_id: None,
            enabled: true,
            expires_in_secs: 0,
            host_id: "home".into(),
            host_name: "Home".into(),
            invite: None,
            devices: Vec::new(),
            spaces: Vec::new(),
            traverse: Vec::new(),
            roles: None,
            own_interfaces: None,
            group: Some(GroupInfo {
                id: "group".into(),
                name: "Desk".into(),
                machines: vec![machine("home", true, Some(true)), other],
                declined: Vec::new(),
                accept_threads: true,
                accept_projects: true,
                accept_updates: true,
                device_access: GroupDeviceAccess::Operate,
                devices: Vec::new(),
                access: None,
                direct: false,
                invitation: None,
            }),
            groups: Vec::new(),
        }))
    };
    assert!(!cx.update(|_, cx| offers_move(&store, cx)));
    holder
        .host
        .push(Topic::Hosting, group(machine("laptop", false, Some(false))));
    holder.sync(cx);
    assert!(cx.update(|_, cx| offers_move(&store, cx)));
    holder
        .host
        .push(Topic::Hosting, group(machine("newcomer", false, None)));
    holder.sync(cx);
    assert!(!cx.update(|_, cx| offers_move(&store, cx)));
}
