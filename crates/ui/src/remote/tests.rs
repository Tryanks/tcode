use super::*;
use crate::test_client::{ScratchDir, TestHost, paired_host};
use crate::test_frames::{draw, draw_settled};
use gpui::{AppContext as _, Render, TestAppContext};
use tcode_protocol::{
    ClientPayload, GroupDeviceAccess, GroupInfo, GroupMachineInfo, HostingAction, HostingState,
    Inbound, MachineRoles, Query, ServerEvent, Topic,
};

use crate::store::WorkspaceAttachment;
use crate::test_client::ScriptedHost;

pub(super) struct PageHost(pub(super) ScriptedHost);

impl PageHost {
    pub(super) fn of_another_machine(cx: &mut TestAppContext) -> Self {
        let scripted = ScriptedHost::manual(
            WorkspaceAttachment::Remote {
                host_id: "home".into(),
                host_name: "Home".into(),
            },
            cx,
        );
        cx.update(|cx| cx.set_reduce_motion(true));
        Self(scripted)
    }

    pub(super) fn own_page(cx: &mut TestAppContext) -> Self {
        let host = Self::of_another_machine(cx);
        let mut browser = TestHost::named("Safari", "browser");
        browser.fixed_machine = true;
        cx.update(|cx| crate::test_client::attach(Rc::new(browser), false, cx));
        host
    }

    pub(super) fn mount<'a, V: Render + 'static>(
        &self,
        section: impl FnOnce(Entity<crate::store::WorkspaceStore>, &mut App) -> Entity<V> + 'static,
        state: HostingState,
        cx: &'a mut TestAppContext,
    ) -> &'a mut gpui::VisualTestContext {
        let store = self.0.store.clone();
        let (_, cx) = crate::test_client::add_root_view(cx, move |_, cx| {
            let section = section(store, cx);
            cx.new(|_| PageProbe(section))
        });
        crate::test_frames::resize(cx, 900., 1400.);
        self.say(state, cx);
        cx
    }

    pub(super) fn say(&self, state: HostingState, cx: &mut gpui::VisualTestContext) {
        self.0.push(
            Topic::Hosting,
            ServerEvent::HostingReplaced(Box::new(state)),
        );
        self.0.poll();
        draw_settled(cx);
        self.0.drain_outgoing();
    }

    pub(super) fn asked(&self) -> Vec<HostingAction> {
        self.0.poll();
        self.0
            .drain_outgoing()
            .into_iter()
            .filter_map(|message| match message.payload {
                ClientPayload::Query(Query::Hosting { action }) => Some(action),
                _ => None,
            })
            .collect()
    }
}

struct PageProbe<V>(Entity<V>);

impl<V: Render + 'static> Render for PageProbe<V> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(self.0.clone())
    }
}

pub(super) fn home() -> HostingState {
    HostingState {
        roles: Some(MachineRoles::fresh()),
        ..crate::test_client::hosting_state("home", None, Vec::new())
    }
}

pub(super) fn member(id: &str) -> GroupMachineInfo {
    GroupMachineInfo {
        id: id.into(),
        name: id.into(),
        this_machine: id == "home",
        label: None,
        accepts_threads: Some(true),
        accepts_projects: Some(true),
        accepts_updates: Some(true),
        version: None,
        inbound: Some(Inbound::All),
        hidden: None,
        icon: None,
        device_access: Some(GroupDeviceAccess::Operate),
    }
}

pub(super) fn group_of(id: &str, machines: &[&str]) -> GroupInfo {
    GroupInfo {
        id: id.into(),
        name: id.into(),
        machines: machines.iter().map(|id| member(id)).collect(),
        declined: Vec::new(),
        accept_threads: true,
        accept_projects: true,
        accept_updates: true,
        device_access: GroupDeviceAccess::Operate,
        devices: Vec::new(),
        direct: false,
        access: None,
        invitation: None,
    }
}

struct HostsProbe(Entity<RemotePanel>);
impl Render for HostsProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(
            self.0
                .update(cx, |panel, cx| panel.render_hosts(window, cx)),
        )
    }
}

fn mount_hosts(
    host: Rc<dyn ClientHost>,
    local: bool,
    width: f32,
    cx: &mut TestAppContext,
) -> (Entity<RemotePanel>, &mut gpui::VisualTestContext) {
    cx.update(crate::test_client::init);
    cx.update(|cx| cx.set_global(ClientAttachment::new(host, local, |_, _, _| {})));
    let window = cx.open_window(gpui::size(px(width), px(852.)), |window, cx| {
        let state = cx.new(|_| WindowState::default());
        HostsProbe(cx.new(|cx| RemotePanel::new(state, window, cx)))
    });
    let panel = window.update(cx, |probe, _, _| probe.0.clone()).unwrap();
    let cx = gpui::VisualTestContext::from_window(window.into(), cx).into_mut();
    (panel, cx)
}

#[gpui::test]
fn a_fixed_machine_client_has_no_way_to_add_one(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let mut browser = TestHost::named("Safari", "browser")
        .with_hosts(vec![paired_host("served-by", "Build server")])
        .with_last_host_id("served-by");
    browser.fixed_machine = true;
    let (_, cx) = mount_hosts(Rc::new(browser), false, 393., cx);
    draw(cx);
    assert!(
        cx.debug_bounds("host-served-by").is_some(),
        "the serving machine is listed"
    );
    assert!(
        cx.debug_bounds("hosts-add-machine").is_none(),
        "a browser has no way to add a machine"
    );
}

#[gpui::test]
fn unreadable_saved_machines_say_so_on_the_hosts_page(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let dir = ScratchDir::new("hosts-page-unreadable");
    std::fs::create_dir_all(dir.as_path()).unwrap();
    std::fs::write(dir.as_path().join("hosts.json"), br#"[{"host_id": 7}]"#).unwrap();
    let client = Rc::new(tcode_traverse::NativeClientHost::new(
        dir.as_path().to_path_buf(),
        "phone",
    ));
    let (_, cx) = mount_hosts(client, false, 1024., cx);
    draw_settled(cx);
    assert!(cx.debug_bounds("hosts-unreadable").is_some());
}

#[gpui::test]
fn a_link_that_found_no_path_asks_for_the_address_and_retries_with_it(cx: &mut TestAppContext) {
    use std::net::IpAddr;
    use tcode_client::pairing::PairInvite;
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let attempts = Rc::new(std::cell::RefCell::new(
        Vec::<(PairInvite, Option<IpAddr>)>::new(),
    ));
    let seen = attempts.clone();
    let mut host = TestHost::named("phone", "phone").with_pair_fn(move |invite, address| {
        seen.borrow_mut().push((invite.clone(), address));
        let reached: Option<IpAddr> = "192.168.1.20".parse().ok();
        if address == reached {
            Ok(invite.paired("Studio".into()))
        } else {
            Err(tcode_client::pairing::PairError::Unreachable(
                "No addressing information available".into(),
            ))
        }
    });
    host.supports_qr = true;
    let phone = Rc::new(host);
    let (panel, cx) = mount_hosts(phone.clone(), false, 393., cx);
    let invite = PairInvite {
        host_id: "ab".repeat(32),
        secret: "AAECAwQFBgcICQoLDA0ODw".into(),
        space: None,
        group: None,
        traverse: Vec::new(),
        relay: None,
        port: 47420,
        peer: false,
    };
    let link = tcode_client::pairing::pair_url(&invite);
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            assert!(panel.form.fill_invite(&link, window, cx));
            panel.submit(window, cx);
        });
    });
    draw(cx);
    assert_eq!(*attempts.borrow(), [(invite.clone(), None)]);
    assert!(
        cx.debug_bounds("hosts-pair-address").is_some(),
        "no path: the page asks for the address"
    );
    assert!(
        cx.debug_bounds("hosts-pair-error").is_none()
            && cx.debug_bounds("hosts-pair-address-error").is_none(),
        "the prompt stands in for the transport's cause"
    );
    let retry = |address: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .form
                    .address
                    .update(cx, |state, cx| state.set_value(address, window, cx));
                panel.submit(window, cx);
            });
        });
        draw(cx);
    };
    retry("192.168.1.99", cx);
    assert!(
        cx.debug_bounds("hosts-pair-address-error").is_some(),
        "a typed address that found no path says so in the prompt"
    );
    assert!(cx.debug_bounds("hosts-pair-error").is_none());
    retry("192.168.1.20", cx);
    assert_eq!(
        attempts.borrow()[2],
        (invite.clone(), Some("192.168.1.20".parse().unwrap())),
        "the same invitation, with the typed address"
    );
    assert_eq!(
        phone.load_hosts().unwrap(),
        [invite.paired("Studio".into())]
    );
    assert!(cx.debug_bounds("hosts-pair-address").is_none());
}

#[cfg(feature = "remote-hosting")]
#[gpui::test]
fn the_hosts_page_offers_this_machines_invitation(cx: &mut TestAppContext) {
    use gpui::BorrowAppContext as _;
    use tcode_core::settings::TraverseSetting;
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    cx.executor().allow_parking();
    let dir = ScratchDir::new("hosts-invitation");
    let root = dir.as_path().to_path_buf();
    let (controller, _mux, _link, _rx, _tx) = crate::test_client::remote_controller(&root, None);
    cx.update(crate::test_client::init);
    cx.update(|cx| cx.set_global(controller));
    let client = Rc::new(tcode_traverse::NativeClientHost::new(root, "desk"));
    let (_panel, cx) = mount_hosts(client, true, 1024., cx);
    let draw_tick = |cx: &mut gpui::VisualTestContext| {
        for _ in 0..2 {
            draw(cx);
            cx.executor().advance_clock(crate::edge_back::SETTLE);
        }
    };
    draw_tick(cx);
    assert!(
        cx.debug_bounds("hosts-remote-settings").is_some(),
        "with hosting off, the page leads to the setting"
    );
    assert!(cx.debug_bounds("remote-invitation").is_none());

    cx.update(|_, cx| {
        cx.update_global::<RemoteController, _>(|c, _| {
            c.start_hosting(
                &TraverseSetting {
                    sources: Vec::new(),
                },
                "Studio".into(),
            )
            .unwrap()
        });
    });
    draw_tick(cx);
    assert!(
        cx.debug_bounds("remote-invitation").is_some(),
        "hosting and accepting devices, the invitation is on the page"
    );
    assert!(cx.debug_bounds("hosts-remote-settings").is_none());

    cx.update(|_, cx| {
        cx.update_global::<RemoteController, _>(|c, _| {
            c.hosting(tcode_protocol::HostingAction::SetEnabled(false))
                .unwrap();
        });
    });
    draw_tick(cx);
    assert!(cx.debug_bounds("remote-invitation").is_none());
    assert!(
        cx.debug_bounds("hosts-remote-settings").is_some(),
        "with pairing off, the page leads to the setting"
    );

    cx.update(|_, cx| cx.update_global::<RemoteController, _>(|c, _| c.stop_hosting()));
}

#[cfg(feature = "remote-hosting")]
#[gpui::test]
fn superseded_pairing_does_not_overwrite_the_saved_machine(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let dir = ScratchDir::new("stale-pairing");
    let client = Rc::new(tcode_traverse::NativeClientHost::new(
        dir.as_path().to_path_buf(),
        "phone",
    ));
    let (panel, cx) = mount_hosts(client.clone(), false, 1024., cx);
    let host = |name: &str| {
        let mut h = paired_host(
            "09e5c592f3234ef329634a0baa6bfe06193be6b64801121d84242af1d27dbecf",
            name,
        );
        h.addrs = vec!["192.168.1.10:47420".into()];
        h
    };
    panel.update_in(cx, |panel, window, cx| {
        let old = panel.form.restart();
        let current = panel.form.restart();
        panel.finish_pair(
            old,
            Err(tcode_client::pairing::PairError::Invalid),
            window,
            cx,
        );
        assert!(panel.form.error.is_none());
        assert!(client.load_hosts().unwrap().is_empty());
        panel.finish_pair(
            current,
            Err(tcode_client::pairing::PairError::Invalid),
            window,
            cx,
        );
        assert_eq!(
            panel.form.error.as_deref(),
            Some(crate::tr!("hosts.pair.rejected").as_ref())
        );
        assert!(client.load_hosts().unwrap().is_empty());
        let current = panel.form.restart();
        panel.finish_pair(current, Ok(host("current pairing")), window, cx);
        panel.finish_pair(old, Ok(host("superseded pairing")), window, cx);
    });
    assert_eq!(client.load_hosts().unwrap(), vec![host("current pairing")]);
}

#[gpui::test]
fn update_all_asks_every_machine_that_can_act_on_it_and_no_other(cx: &mut TestAppContext) {
    use tcode_protocol::{BuildVersion, UpdateMode, UpdateReply, UpdateRequest, UpdateWay};
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let machine = |id: &str, version: &str, mode| PairedHost {
        version: Some(BuildVersion {
            app_version: version.into(),
            ..BuildVersion::this_build(UpdateWay::new(mode))
        }),
        ..paired_host(id, id)
    };
    let shared = PairedHost {
        space_id: Some("space".into()),
        ..machine("shared", "0.6.0", UpdateMode::InPlace)
    };
    let mut phone = TestHost::named("phone", "phone").with_hosts(vec![
        machine("server", "0.6.0", UpdateMode::InPlace),
        machine("mac", "0.6.0", UpdateMode::DownloadOnly),
        machine("current", "0.6.1", UpdateMode::InPlace),
        machine("packaged", "0.6.0", UpdateMode::Managed),
        paired_host("never-connected", "never-connected"),
        shared,
    ]);
    phone.latest_tcode = Some("0.6.1");
    phone.update_reply = UpdateReply {
        result: UpdateReply::CURRENT.into(),
        ..Default::default()
    };
    let phone = Rc::new(phone);
    let (_, cx) = mount_hosts(phone.clone(), false, 393., cx);
    draw_settled(cx);
    let button = cx.debug_bounds("hosts-update-all").unwrap().center();
    cx.simulate_click(button, gpui::Modifiers::default());
    draw_settled(cx);
    let asked: Vec<_> = phone
        .update_requests
        .borrow()
        .iter()
        .map(|(machine, request)| {
            (
                machine.clone(),
                request.version.clone(),
                request.when.clone(),
            )
        })
        .collect();
    assert_eq!(
        asked,
        ["server", "mac", "never-connected"].map(|machine| (
            machine.to_owned(),
            "0.6.1".to_owned(),
            UpdateRequest::IDLE.to_owned()
        ))
    );
}

#[gpui::test]
fn a_member_not_listed_on_devices_is_left_off_the_machines_page(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let member = |id: &str, hidden: Option<tcode_protocol::Hidden>| PairedHost {
        groups: vec![tcode_client::pairing::HostGroup {
            hidden: hidden.map(|hidden| tcode_client::pairing::HiddenClaim {
                hidden,
                revision: 4,
            }),
            ..crate::test_client::host_group("home")
        }],
        ..paired_host(id, id)
    };
    let phone = TestHost::named("Phone", "phone").with_hosts(vec![
        member("studio", None),
        member("attic", Some(tcode_protocol::Hidden::FromDevices)),
        member("vault", Some(tcode_protocol::Hidden::FromGroup)),
        member("den", Some(tcode_protocol::Hidden::No)),
    ]);
    let (_, cx) = mount_hosts(Rc::new(phone), false, 1024., cx);
    draw(cx);
    for listed in ["host-studio", "host-den"] {
        assert!(cx.debug_bounds(listed).is_some(), "{listed} is listed");
    }
    for unlisted in ["host-attic", "host-vault"] {
        assert!(
            cx.debug_bounds(unlisted).is_none(),
            "{unlisted} turned off being listed on other devices"
        );
    }
}

#[gpui::test]
fn a_machine_closed_to_devices_reads_as_closed_while_the_device_retries(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let host = crate::test_client::ScriptedHost::remote("nas", "NAS", cx);
    host.link
        .set_connection_state(tcode_client::ConnectionState::Reconnecting {
            attempt: 1,
            reason: Some(tcode_client::ConnectionFailure::AccessClosed),
        });
    cx.run_until_parked();
    let line = cx.update(|cx| connection_label(host.store.read(cx), cx));
    assert_eq!(line, "Invisible to the group");
}

#[gpui::test]
fn a_group_member_not_open_here_can_be_renamed_through_one_that_is(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let member = |id: &str| PairedHost {
        groups: vec![crate::test_client::host_group("home")],
        ..paired_host(id, id)
    };
    let den = crate::test_client::ScriptedHost::remote("den", "den", cx);
    let phone = TestHost::named("Phone", "phone").with_hosts(vec![member("studio"), member("den")]);
    let (panel, cx) = mount_hosts(Rc::new(phone), false, 1024., cx);
    panel.update(cx, |panel, cx| {
        panel.set_stores(vec![den.store.clone()], cx)
    });
    draw(cx);
    assert!(cx.debug_bounds("host-menu-den").is_some());
    assert!(
        cx.debug_bounds("host-menu-studio").is_some(),
        "studio's name can be set through den, which this window has open"
    );
}
