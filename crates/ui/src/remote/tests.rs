use super::*;
use crate::scene::Component;
use crate::test_client::{ScratchDir, ScriptedHost, TestHost, paired_host};
use crate::test_frames::Driver;
use crate::test_frames::{click, draw, draw_settled};
use tcode_protocol::{
    ClientPayload, GroupAccess, GroupAction, GroupChoice, GroupDeviceAccess, GroupInfo,
    GroupInvitation, GroupMachineInfo, HostingAction, HostingState, Inbound, MachineRoles, Query,
    ServerEvent, Topic,
};

type Requests = Rc<std::cell::RefCell<Vec<HostRequest>>>;

use crate::store::WorkspaceAttachment;

pub(super) struct PageHost(pub(super) ScriptedHost);

impl PageHost {
    pub(super) fn of_another_machine(cx: &mut Driver) -> Self {
        let scripted = ScriptedHost::manual(
            WorkspaceAttachment::Remote {
                host_id: "home".into(),
                host_name: "Home".into(),
            },
            cx,
        );
        cx.set_reduce_motion(true);
        Self(scripted)
    }

    pub(super) fn own_page(cx: &mut Driver) -> Self {
        let page = ScriptedHost::own_page(cx);
        cx.set_reduce_motion(true);
        cx.with_client(|cx| {
            crate::test_client::attach(Rc::new(TestHost::named("Safari", "browser")), true, cx)
        });
        Self(page)
    }

    pub(super) fn mount<'a, V: Component + 'static>(
        &self,
        section: impl FnOnce(Model<crate::store::WorkspaceStore>, &mut ClientUi) -> Model<V> + 'static,
        state: HostingState,
        cx: &'a mut Driver,
    ) -> &'a mut crate::test_frames::Driver {
        let store = self.0.store.clone();
        let (_, cx) = crate::test_client::add_root_view(cx, move |_, cx| {
            let section = section(store, cx);
            cx.model(|_| PageProbe(section))
        });
        crate::test_frames::resize(cx, 900., 1400.);
        self.say(state, cx);
        cx
    }

    pub(super) fn say(&self, state: HostingState, cx: &mut crate::test_frames::Driver) {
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

struct PageProbe<V: 'static>(Model<V>);

impl<V: Component + 'static> Component for PageProbe<V> {
    fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
        vstack().fill().child(self.0.clone())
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

struct HostsProbe(Model<RemotePanel>);
impl Component for HostsProbe {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        vstack().fill().child(self.0.update(cx, |panel, cx| {
            match panel.window_state.read(cx).destination() {
                Destination::Pair => panel.render_pair(window, cx),
                _ => vstack()
                    .fill()
                    .children(panel.header_actions(cx))
                    .child(panel.render_hosts(window, cx))
                    .widget(),
            }
        }))
    }
}

fn mount_hosts(
    host: Rc<dyn ClientHost>,
    local: bool,
    width: f32,
    cx: &mut Driver,
) -> (
    Model<RemotePanel>,
    Requests,
    &mut crate::test_frames::Driver,
) {
    cx.with_client(crate::test_client::init);
    let requests = Requests::default();
    let seen = requests.clone();
    cx.set_reduce_motion(true);
    cx.with_client(|cx| {
        cx.set_global(ClientAttachment::new(host, local, move |request, _, _| {
            seen.borrow_mut().push(request)
        }))
    });
    let (probe, cx) = crate::test_client::add_root_view(cx, |window, cx| {
        let state = cx.model(|_| WindowState::default());
        let panel = cx.model(|cx| RemotePanel::new(state, window, cx));
        cx.model(|_| HostsProbe(panel))
    });
    cx.resize(fuju::Size::new(width, 852.));
    let panel = probe.read_with(cx, |probe, _| probe.0.clone());
    (panel, requests, cx)
}

fn saved_member(id: &str, hidden: Option<tcode_protocol::Hidden>) -> PairedHost {
    PairedHost {
        groups: vec![tcode_client::pairing::HostGroup {
            hidden: hidden.map(|hidden| tcode_client::pairing::HiddenClaim {
                hidden,
                revision: 4,
            }),
            ..crate::test_client::host_group("home")
        }],
        paired: false,
        ..paired_host(id, id)
    }
}

fn hosting_a_group(host_id: &str, closed: bool, link: Option<&str>) -> HostingState {
    let machine = |id: &str| tcode_protocol::GroupMachineInfo {
        id: id.into(),
        name: id.into(),
        this_machine: id == host_id,
        label: None,
        accepts_threads: None,
        accepts_projects: None,
        accepts_updates: None,
        version: None,
        inbound: None,
        hidden: None,
        icon: None,
        device_access: None,
    };
    HostingState {
        roles: Some(MachineRoles::fresh()),
        groups: vec![GroupInfo {
            id: "home".into(),
            name: "Home".into(),
            machines: vec![machine("studio"), machine("den")],
            declined: Vec::new(),
            accept_threads: true,
            accept_projects: true,
            accept_updates: true,
            device_access: Default::default(),
            devices: Vec::new(),
            direct: false,
            access: closed.then_some(GroupAccess {
                choice: GroupChoice::Closed,
                custom: None,
            }),
            invitation: link.map(|url| GroupInvitation {
                url: url.into(),
                expires_in_secs: 300,
                by: "den".into(),
            }),
        }],
        ..crate::test_client::hosting_state(host_id, None, Vec::new())
    }
}

fn linked(id: &str, cx: &mut Driver) -> ScriptedHost {
    ScriptedHost::manual(
        crate::store::WorkspaceAttachment::Remote {
            host_id: id.into(),
            host_name: id.into(),
        },
        cx,
    )
}

fn say(host: &ScriptedHost, state: HostingState) {
    host.push(
        Topic::Hosting,
        ServerEvent::HostingReplaced(Box::new(state)),
    );
    host.poll();
}

fn invitations_asked(host: &ScriptedHost) -> usize {
    host.drain_outgoing()
        .into_iter()
        .filter(|message| {
            matches!(
                &message.payload,
                ClientPayload::Query(Query::Hosting {
                    action: HostingAction::InGroup {
                        group,
                        action: GroupAction::NewInvitation,
                    },
                }) if group == "home"
            )
        })
        .count()
}

fn device_invite() -> tcode_client::pairing::PairInvite {
    tcode_client::pairing::PairInvite {
        host_id: "ab".repeat(32),
        secret: "AAECAwQFBgcICQoLDA0ODw".into(),
        space: None,
        group: None,
        traverse: Vec::new(),
        relay: None,
        port: 47420,
        peer: false,
    }
}

struct Camera {
    device: TestHost,
    sees: String,
}

impl ClientHost for Camera {
    fn device_name(&self) -> String {
        self.device.device_name()
    }
    fn device_id(&self) -> Result<String, tcode_client::host::FileFailure> {
        self.device.device_id()
    }
    fn device_platform(&self) -> Option<String> {
        self.device.device_platform()
    }
    fn load_hosts(&self) -> Result<Vec<PairedHost>, tcode_client::host::FileFailure> {
        self.device.load_hosts()
    }
    fn change_hosts(
        &self,
        change: tcode_client::pairing::HostsChange,
    ) -> Result<(), tcode_client::host::FileFailure> {
        self.device.change_hosts(change)
    }
    fn last_host_id(&self) -> Option<String> {
        self.device.last_host_id()
    }
    fn set_last_host_id(&self, host_id: Option<&str>) {
        self.device.set_last_host_id(host_id)
    }
    fn connect(&self, host: &PairedHost) -> tcode_client::host::Transport {
        self.device.connect(host)
    }
    fn pair(
        &self,
        invite: tcode_client::pairing::PairInvite,
        address: Option<std::net::IpAddr>,
    ) -> tcode_client::host::HostFuture<'_, Result<PairedHost, tcode_client::pairing::PairError>>
    {
        self.device.pair(invite, address)
    }
    fn supports_qr(&self) -> bool {
        true
    }
    fn scan_qr(
        &self,
    ) -> tcode_client::host::HostFuture<'_, Result<Option<String>, tcode_client::host::DeviceFailure>>
    {
        Box::pin(async { Ok(Some(self.sees.clone())) })
    }
}

#[test]
fn a_browser_page_is_the_window_of_the_machine_that_serves_it() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_client::pairing::{PairInvite, pair_url};
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let machine = ScriptedHost::own_page(cx);
    let device = device_invite();
    let paired = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = paired.clone();
    let browser = TestHost {
        machine: std::cell::RefCell::new((
            Some("studio".into()),
            vec![tcode_client::host::LocalGroup {
                id: "home".into(),
                name: "Home".into(),
                direct: false,
            }],
        )),
        ..TestHost::named("Safari", "browser")
    }
    .with_hosts(vec![saved_member("den", None)])
    .with_pair_fn(move |invite, _| {
        seen.borrow_mut().push(invite.clone());
        Ok(invite.paired("Laptop".into()))
    });
    let (panel, requests, cx) = mount_hosts(Rc::new(browser), true, 1024., cx);
    panel.update(cx, |panel, cx| {
        panel.set_stores(vec![machine.store.clone()], cx)
    });
    draw_settled(cx);
    say(&machine, hosting_a_group("studio", false, None));
    draw_settled(cx);
    crate::test_frames::assert_shown(
        cx,
        &[
            "hosts-local",
            "hosts-invite",
            "hosts-create-group",
            "host-group-home",
            "host-group-local-home",
            "host-den-in-home",
        ],
    );

    click(cx, "hosts-pair");
    let fill = |invite: &PairInvite, cx: &mut crate::test_frames::Driver| {
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.form.fill_invite(&pair_url(invite), window, cx));
            });
        });
        draw_settled(cx);
    };
    let group = PairInvite {
        group: Some("AAECAwQFBgcICQoLDA0ODw".into()),
        ..device.clone()
    };
    fill(&group, cx);
    machine.drain_outgoing();
    click(cx, "hosts-pair-submit");
    assert!(
        machine.drain_outgoing().iter().any(|message| matches!(
            &message.payload,
            ClientPayload::Query(Query::Hosting {
                action: HostingAction::Group(GroupAction::Join { link, .. }),
            }) if *link == pair_url(&group)
        )),
        "the machine that serves the page is asked to join"
    );

    panel.update(cx, |panel, _| panel.form.restart());
    fill(&device, cx);
    click(cx, "hosts-pair-submit");
    draw_settled(cx);
    assert_eq!(*paired.borrow(), [device]);
    assert!(matches!(
        &requests.borrow()[..],
        [.., HostRequest::Paired(_)]
    ));
}

#[test]
fn unreadable_saved_machines_say_so_on_the_hosts_page() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let dir = ScratchDir::new("hosts-page-unreadable");
    std::fs::create_dir_all(dir.as_path()).unwrap();
    std::fs::write(dir.as_path().join("hosts.json"), br#"[{"host_id": 7}]"#).unwrap();
    let client = Rc::new(tcode_traverse::NativeClientHost::new(
        dir.as_path().to_path_buf(),
        "phone",
    ));
    let (_, _, cx) = mount_hosts(client, false, 1024., cx);
    draw_settled(cx);
    assert!(cx.bounds("hosts-unreadable").is_some());
}

#[test]
fn a_pasted_link_says_what_it_does_and_waits_for_the_button() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let invite = device_invite();
    let sent = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = sent.clone();
    let phone = TestHost::named("phone", "phone")
        .with_hosts(vec![paired_host(&invite.host_id, "Studio")])
        .with_pair_fn(move |invite, address| {
            seen.borrow_mut().push((invite.clone(), address));
            Ok(invite.paired("Studio".into()))
        });
    let (panel, requests, cx) = mount_hosts(Rc::new(phone), false, 393., cx);
    panel.update(cx, |panel, cx| panel.add(cx));
    draw_settled(cx);
    cx.set_clipboard(tcode_client::pairing::pair_url(&invite));
    cx.dispatch_action(crate::widgets::input::Paste);
    draw_settled(cx);
    assert!(sent.borrow().is_empty(), "a pasted link sends nothing");
    assert!(
        cx.bounds("hosts-pair-offer-Connect to Studio").is_some(),
        "the button names the outcome"
    );
    click(cx, "hosts-pair-submit");
    assert_eq!(*sent.borrow(), [(invite, None)]);
    assert!(matches!(
        requests.borrow().as_slice(),
        [HostRequest::Paired(_)]
    ));
}

#[test]
fn a_scanned_code_is_sent_without_the_button() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let invite = device_invite();
    let phone = Camera {
        device: TestHost::named("phone", "phone")
            .with_pair_fn(|invite, _| Ok(invite.paired("Studio".into()))),
        sees: tcode_client::pairing::pair_url(&invite),
    };
    let (panel, requests, cx) = mount_hosts(Rc::new(phone), false, 393., cx);
    panel.update(cx, |panel, cx| panel.add(cx));
    draw_settled(cx);
    panel.update(cx, |panel, cx| panel.scan(cx));
    draw_settled(cx);
    assert!(matches!(
        requests.borrow().as_slice(),
        [HostRequest::Paired(host)] if host.host_id == invite.host_id
    ));
}

#[test]
fn a_link_that_found_no_path_asks_for_the_address_and_retries_with_it() {
    let cx = &mut crate::test_frames::Driver::new();
    use std::net::IpAddr;
    use tcode_client::pairing::PairInvite;
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let attempts = Rc::new(std::cell::RefCell::new(
        Vec::<(PairInvite, Option<IpAddr>)>::new(),
    ));
    let seen = attempts.clone();
    let (network, reply) = async_channel::bounded(1);
    let mut host = TestHost::named("phone", "phone");
    host.pair_fn = Some(Box::new(move |invite, address| {
        seen.borrow_mut().push((invite.clone(), address));
        let reply = reply.clone();
        Box::pin(async move {
            if address.is_none() {
                reply.recv().await.unwrap();
            }
            if address == Some("192.168.1.20".parse().unwrap()) {
                Ok(invite.paired("Studio".into()))
            } else {
                Err(tcode_client::pairing::PairError::Unreachable(
                    "No addressing information available".into(),
                ))
            }
        })
    }));
    host.supports_qr = true;
    let phone = Rc::new(host);
    let (panel, _, cx) = mount_hosts(phone.clone(), false, 393., cx);
    let invite = device_invite();
    let link = tcode_client::pairing::pair_url(&invite);
    panel.update(cx, |panel, cx| panel.add(cx));
    draw_settled(cx);
    cx.set_clipboard(link);
    cx.dispatch_action(crate::widgets::input::Paste);
    draw_settled(cx);
    let submit = cx.bounds("hosts-pair-submit").unwrap().center();
    crate::test_frames::tap(cx, 1, submit);
    assert_eq!(*attempts.borrow(), [(invite.clone(), None)]);
    assert!(cx.bounds("hosts-pair-address").is_none());
    network.try_send(()).unwrap();
    cx.frame();
    assert!(
        cx.bounds("hosts-pair-address").is_some(),
        "no path: the page asks for the address"
    );
    assert!(
        cx.bounds("hosts-pair-error").is_none() && cx.bounds("hosts-pair-address-error").is_none(),
        "the prompt stands in for the transport's cause"
    );
    let retry = |address: &'static str, cx: &mut crate::test_frames::Driver| {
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
        cx.bounds("hosts-pair-address-error").is_some(),
        "a typed address that found no path says so in the prompt"
    );
    assert!(cx.bounds("hosts-pair-error").is_none());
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
    assert!(cx.bounds("hosts-pair-address").is_none());
}
#[cfg(feature = "remote-hosting")]
#[test]
fn superseded_pairing_does_not_overwrite_the_saved_machine() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let dir = ScratchDir::new("stale-pairing");
    let client = Rc::new(tcode_traverse::NativeClientHost::new(
        dir.as_path().to_path_buf(),
        "phone",
    ));
    let (panel, _, cx) = mount_hosts(client.clone(), false, 1024., cx);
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

#[test]
fn update_all_asks_every_machine_that_can_act_on_it_and_no_other() {
    let cx = &mut crate::test_frames::Driver::new();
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
    let (_, _, cx) = mount_hosts(phone.clone(), false, 393., cx);
    draw_settled(cx);
    let button = cx.bounds("hosts-update-all").unwrap().center();
    cx.click_at(button, fuju::Modifiers::default());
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

#[test]
fn with_nothing_to_update_to_the_page_offers_to_look_for_a_release() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_protocol::{BuildVersion, Command, UpdateMode, UpdateWay};
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let own = ScriptedHost::local(cx);
    let server = PairedHost {
        version: Some(BuildVersion {
            app_version: "0.6.0".into(),
            ..BuildVersion::this_build(UpdateWay::new(UpdateMode::InPlace))
        }),
        ..paired_host("server", "server")
    };
    let desktop = TestHost::named("Desktop", "desktop").with_hosts(vec![server]);
    let (panel, _, cx) = mount_hosts(Rc::new(desktop), true, 1024., cx);
    panel.update(cx, |panel, cx| {
        panel.set_stores(vec![own.store.clone()], cx)
    });
    draw_settled(cx);
    own.drain_outgoing();
    click(cx, "hosts-check-updates");
    let asked: Vec<_> = own.commands().into_iter().map(|(_, sent)| sent).collect();
    assert_eq!(asked, [Command::CheckTcodeUpdate]);

    own.push(
        Topic::Providers,
        ServerEvent::ProvidersReplaced(Box::new(tcode_protocol::ProvidersStatus {
            tcode_update: tcode_protocol::TcodeUpdateStatus {
                latest: Some("0.6.1".into()),
                ..Default::default()
            },
            ..Default::default()
        })),
    );
    draw_settled(cx);
    assert!(cx.bounds("hosts-update-all").is_some());
    assert!(cx.bounds("hosts-check-updates").is_none());
}

#[test]
fn a_machine_closed_to_devices_reads_as_closed_while_the_device_retries() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let host = crate::test_client::ScriptedHost::remote("nas", "NAS", cx);
    host.link
        .set_connection_state(tcode_client::ConnectionState::Reconnecting {
            attempt: 1,
            reason: Some(tcode_client::ConnectionFailure::AccessClosed),
        });
    cx.flush();
    let line = cx.with_client(|cx| connection_label(host.store.read(cx), cx));
    assert_eq!(line, "Accepts nothing");
}

#[test]
fn clicking_selects_a_scope_and_a_machine_that_takes_nothing_stays_listed() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let mut shut = saved_member("shut", Some(tcode_protocol::Hidden::FromGroup));
    shut.groups[0].id = "shut".into();
    let phone = TestHost::named("Phone", "phone").with_hosts(vec![
        saved_member("studio", None),
        saved_member("attic", Some(tcode_protocol::Hidden::FromDevices)),
        saved_member("vault", Some(tcode_protocol::Hidden::FromGroup)),
        shut,
        paired_host("solo", "solo"),
    ]);
    let (_, requests, cx) = mount_hosts(Rc::new(phone), true, 1024., cx);
    draw_settled(cx);
    let group = HostRequest::Scope(WorkspaceScope::Group {
        group_id: "home".into(),
    });
    let machine = |id: &str| HostRequest::Machine(Some(HostKey::Remote(id.into())));
    for (row, asked) in [
        (
            "hosts-local",
            vec![HostRequest::Scope(WorkspaceScope::Local)],
        ),
        ("host-group-home", vec![group.clone()]),
        ("host-group-shut", vec![]),
        (
            "host-studio-in-home",
            vec![group.clone(), machine("studio")],
        ),
        ("host-attic-in-home", vec![group, machine("attic")]),
        ("host-vault-in-home", vec![]),
        (
            "host-solo",
            vec![
                HostRequest::Scope(WorkspaceScope::Host {
                    host_id: "solo".into(),
                }),
                machine("solo"),
            ],
        ),
    ] {
        click(cx, row);
        assert_eq!(requests.take(), asked, "{row}");
    }
}

#[test]
fn a_group_member_not_open_here_can_be_renamed_through_one_that_is() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let den = linked("den", cx);
    let phone = TestHost::named("Phone", "phone").with_hosts(vec![
        saved_member("studio", None),
        saved_member("den", None),
    ]);
    let (panel, _, cx) = mount_hosts(Rc::new(phone), false, 1024., cx);
    panel.update(cx, |panel, cx| {
        panel.set_stores(vec![den.store.clone()], cx)
    });
    say(&den, hosting_a_group("den", false, None));
    draw_settled(cx);
    panel.update_in(cx, |panel, window, cx| {
        let label = SetHostLabel {
            host_id: "studio".into(),
            group: "home".into(),
        };
        panel.on_set_label(&label, window, cx)
    });
    draw_settled(cx);
    assert!(cx.bounds("group-label-ok").is_some());
}

#[test]
fn a_group_invitation_is_minted_on_a_member_that_accepts_connections() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (studio, den) = (linked("studio", cx), linked("den", cx));
    let phone = TestHost::named("Phone", "phone").with_hosts(vec![
        saved_member("studio", None),
        saved_member("den", None),
    ]);
    let (panel, _, cx) = mount_hosts(Rc::new(phone), false, 1024., cx);
    panel.update(cx, |panel, cx| {
        panel.set_stores(vec![studio.store.clone(), den.store.clone()], cx)
    });
    draw_settled(cx);
    say(&studio, hosting_a_group("studio", true, None));
    let _ = (studio.drain_outgoing(), den.drain_outgoing());

    click(cx, "host-group-invite-home");
    assert_eq!(
        invitations_asked(&den),
        0,
        "den has not said it is in the group"
    );
    say(&den, hosting_a_group("den", false, None));
    draw_settled(cx);
    assert_eq!(invitations_asked(&den), 1);
    assert_eq!(
        invitations_asked(&studio),
        0,
        "studio takes nothing from the group"
    );
    assert!(cx.bounds("remote-invitation").is_none());

    say(
        &den,
        hosting_a_group("den", false, Some("tcode://pair?v=3")),
    );
    draw_settled(cx);
    assert!(cx.bounds("remote-invitation").is_some());
    assert_eq!(invitations_asked(&den), 0);
}

#[test]
fn a_group_whose_members_all_accept_nothing_still_mints_its_invitation() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (studio, den) = (linked("studio", cx), linked("den", cx));
    let phone = TestHost::named("Phone", "phone").with_hosts(vec![
        saved_member("studio", None),
        saved_member("den", None),
    ]);
    let (panel, _, cx) = mount_hosts(Rc::new(phone), false, 1024., cx);
    panel.update(cx, |panel, cx| {
        panel.set_stores(vec![studio.store.clone(), den.store.clone()], cx)
    });
    draw_settled(cx);
    say(&studio, hosting_a_group("studio", true, None));
    let _ = (studio.drain_outgoing(), den.drain_outgoing());

    click(cx, "host-group-invite-home");
    assert_eq!(
        invitations_asked(&studio),
        0,
        "den may yet say it accepts connections"
    );
    say(&den, hosting_a_group("den", true, None));
    draw_settled(cx);
    assert_eq!(invitations_asked(&studio) + invitations_asked(&den), 1);
    assert!(cx.bounds("hosts-invite-no-issuer").is_none());
}

#[cfg(feature = "remote-hosting")]
#[test]
fn a_computer_whose_window_alone_is_in_a_group_asks_a_member_once_to_bring_it_in() {
    let cx = &mut crate::test_frames::Driver::new();

    let _locale_guard = crate::settings::TestLocaleGuard::acquire();

    let dir = ScratchDir::new("half-joined");
    let (controller, _mux, _link, _rx, _tx) =
        crate::test_client::remote_controller(dir.as_path(), Some("Desk"));
    let den = linked("den", cx);
    cx.with_client(|cx| cx.set_global(controller));
    let desk = TestHost::named("Desk", "desk").with_hosts(vec![saved_member("den", None)]);
    let (panel, _, cx) = mount_hosts(Rc::new(desk), true, 1024., cx);
    panel.update(cx, |panel, cx| {
        panel.set_stores(vec![den.store.clone()], cx)
    });
    say(&den, hosting_a_group("den", false, None));
    draw_settled(cx);
    assert_eq!(invitations_asked(&den), 1);
    say(
        &den,
        hosting_a_group("den", false, Some("tcode://pair?v=3")),
    );
    draw_settled(cx);
    assert_eq!(invitations_asked(&den), 0);
    cx.update(|_, cx| cx.update_global::<RemoteController, _>(|c, _| c.stop_hosting()));
}

#[test]
fn joining_lets_the_group_in_only_when_asked_and_leaves_the_default_block_alone() {
    let open = MachineRoles::fresh();
    let closed = MachineRoles {
        invisible: true,
        ..open
    };
    for default in [open, closed] {
        let towards = |let_in| default.towards(access::joining_access(Some(default), let_in));
        assert_eq!(towards(true), open);
        assert!(towards(false).invisible);
    }
}
