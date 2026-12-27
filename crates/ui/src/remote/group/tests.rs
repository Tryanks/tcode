use gpui::{AppContext as _, Render, TestAppContext, VisualTestContext};
use tcode_protocol::{
    ClientPayload, GroupAction, GroupDeviceAccess, GroupDeviceInfo, GroupInfo, GroupMachineInfo,
    HostingAction, HostingState, MachineRoles, OwnInterfaces, Query, ServerEvent, Topic,
};

use super::*;
use crate::remote::RemoteController;
use crate::store::WorkspaceAttachment;
use crate::test_client::{ScratchDir, ScriptedHost};
use crate::test_frames::{click, draw_settled};

struct Probe(Entity<GroupSection>);

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(self.0.clone())
    }
}

fn mount(store: Entity<WorkspaceStore>, cx: &mut TestAppContext) -> &mut VisualTestContext {
    let (_, cx) = crate::test_client::add_root_view(cx, move |_, cx| {
        cx.new(|cx| {
            Probe(cx.new(|cx| GroupSection::new(store, super::super::spaces::for_store, cx)))
        })
    });
    cx
}

#[gpui::test]
fn an_invisible_machine_outside_any_group_turns_invisibility_off_in_its_own_window(
    cx: &mut TestAppContext,
) {
    use gpui::BorrowAppContext as _;
    let _locale = crate::settings::TestLocaleGuard::acquire();
    cx.executor().allow_parking();
    let dir = ScratchDir::new("group-invisible-alone");
    let (controller, _mux, _link, _rx, _tx) =
        crate::test_client::remote_controller(dir.as_path(), Some("Studio"));
    cx.update(crate::test_client::init);
    cx.update(|cx| cx.set_global(controller));
    let roles = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            cx.global::<RemoteController>()
                .hosting(HostingAction::State)
                .unwrap()
        })
    };
    cx.update(|cx| {
        cx.update_global::<RemoteController, _>(|controller, _| {
            controller
                .hosting(HostingAction::Group(GroupAction::SetInvisible(true)))
                .unwrap();
        })
    });
    let host = ScriptedHost::manual(WorkspaceAttachment::Local, cx);
    let cx = mount(host.store.clone(), cx);
    let state = roles(cx);
    assert!(state.group.is_none());
    assert!(state.roles.is_some_and(|roles| roles.invisible));
    draw_settled(cx);

    click(cx, "group-invisible");
    assert!(
        roles(cx).roles.is_some_and(|roles| !roles.invisible),
        "the machine's own window turns invisibility off without a group"
    );
    cx.update(|_, cx| cx.update_global::<RemoteController, _>(|c, _| c.stop_hosting()));
}

fn machine(id: &str, this_machine: bool) -> GroupMachineInfo {
    GroupMachineInfo {
        id: id.into(),
        name: id.into(),
        this_machine,
        label: None,
        accepts_threads: Some(true),
        accepts_projects: Some(true),
        accepts_updates: Some(true),
        version: None,
        inbound: Some(tcode_protocol::Inbound::All),
        hidden: None,
    }
}

fn device(id: &str, brought_by: Option<&str>, window: bool) -> GroupDeviceInfo {
    GroupDeviceInfo {
        id: id.into(),
        name: id.into(),
        platform: None,
        brought_by: brought_by.map(str::to_owned),
        window,
    }
}

#[gpui::test]
fn removing_a_machine_removes_the_devices_checked_with_it(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = ScriptedHost::manual(
        WorkspaceAttachment::Remote {
            host_id: "home".into(),
            host_name: "Home".into(),
        },
        cx,
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    let cx = mount(host.store.clone(), cx);
    host.push(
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
            roles: Some(MachineRoles::fresh()),
            own_interfaces: Some(OwnInterfaces {
                window: true,
                browser: false,
            }),
            group: Some(GroupInfo {
                id: "group".into(),
                name: "Desk".into(),
                machines: vec![machine("home", true), machine("studio", false)],
                declined: Vec::new(),
                accept_threads: true,
                accept_projects: true,
                accept_updates: true,
                device_access: GroupDeviceAccess::Operate,
                devices: vec![
                    device("phone", Some("studio"), false),
                    device("studio-window", Some("studio"), true),
                    device("laptop", Some("home"), false),
                    device("tablet", None, false),
                ],
            }),
        })),
    );
    host.poll();
    draw_settled(cx);
    let _ = host.drain_outgoing();

    click(cx, "group-machine-remove-studio");
    click(cx, "group-remove-device-studio-window");
    click(cx, "group-remove-device-tablet");
    click(cx, "group-remove-machine-ok");
    host.poll();
    let asked: Vec<HostingAction> = host
        .drain_outgoing()
        .into_iter()
        .filter_map(|message| match message.payload {
            ClientPayload::Query(Query::Hosting { action }) => Some(action),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        [HostingAction::Group(GroupAction::RemoveMachineAndDevices {
            machine: "studio".into(),
            devices: vec!["phone".into(), "tablet".into()],
        })],
        "the devices it brought start checked, and the list sent is what is checked when confirmed"
    );
}

fn roles_only(host_id: &str) -> HostingState {
    HostingState {
        created_space_id: None,
        enabled: true,
        expires_in_secs: 0,
        host_id: host_id.into(),
        host_name: host_id.into(),
        invite: None,
        devices: Vec::new(),
        spaces: Vec::new(),
        traverse: Vec::new(),
        roles: Some(MachineRoles::fresh()),
        own_interfaces: Some(OwnInterfaces {
            window: true,
            browser: false,
        }),
        group: None,
    }
}

#[gpui::test]
fn turning_a_machine_invisible_from_a_device_reports_no_failure_when_the_machine_drops_it(
    cx: &mut TestAppContext,
) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = ScriptedHost::manual(
        WorkspaceAttachment::Remote {
            host_id: "home".into(),
            host_name: "Home".into(),
        },
        cx,
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    let cx = mount(host.store.clone(), cx);
    host.push(
        Topic::Hosting,
        ServerEvent::HostingReplaced(Box::new(roles_only("home"))),
    );
    host.poll();
    draw_settled(cx);
    let _ = host.drain_outgoing();

    click(cx, "group-invisible");
    draw_settled(cx);
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(gpui_base::actions::Confirm { secondary: false }),
            cx,
        );
    });
    cx.run_until_parked();
    host.poll();
    assert!(
        host.queries().iter().any(|(_, query)| matches!(
            query,
            Query::Hosting {
                action: HostingAction::Group(GroupAction::SetInvisible(true))
            }
        )),
        "the device asks the machine to turn invisible"
    );
    host.link
        .set_connection_state(tcode_client::ConnectionState::Offline {
            reason: tcode_client::ConnectionFailure::AccessClosed,
        });
    cx.run_until_parked();
    assert!(
        !cx.update(|window, cx| {
            window.has_notification::<crate::overlay::AnonymousNotification>(cx)
        }),
        "the machine closing the connection is what turning it invisible does"
    );
}

#[gpui::test]
fn the_group_page_of_a_machine_this_device_lost_says_why_rather_than_hosting_off(
    cx: &mut TestAppContext,
) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = ScriptedHost::manual(
        WorkspaceAttachment::Remote {
            host_id: "home".into(),
            host_name: "Home".into(),
        },
        cx,
    );
    host.link
        .set_connection_state(tcode_client::ConnectionState::Offline {
            reason: tcode_client::ConnectionFailure::AccessClosed,
        });
    host.poll();
    cx.run_until_parked();
    let section =
        cx.new(|cx| GroupSection::new(host.store.clone(), super::super::spaces::for_store, cx));
    let (shown, connection) = cx.update(|cx| {
        (
            section.read(cx).unavailable_line(cx),
            crate::remote::connection_detail(host.store.read(cx), cx),
        )
    });
    assert_eq!(shown.as_ref(), connection);
    assert_eq!(connection, tr!("remote.failure.closed_hint"));
}
