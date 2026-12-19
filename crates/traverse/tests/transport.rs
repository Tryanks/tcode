mod common;
#[path = "common/original.rs"]
mod original_fixture;
#[path = "common/host.rs"]
mod real_host;

use std::time::Instant;

use common::{
    TestDir, create_space, device, is_direct, next, offline_device, pair_local as pair,
    silent_host, space_act, space_link_url, spaces, wait_reconnecting, wait_rejected, wait_state,
};
use serde_json::{Value, json};
use tcode_client::host::{StreamTarget, Transport};
use tcode_client::pairing::{PairInvite, PairedHost};
use tcode_client::recovery::Wake;
use tcode_client::{ConnectionFailure, ConnectionState};
use tcode_protocol::{HostingAction, OriginalTarget, Principal, Query, QueryResponse, SpaceAction};
use tcode_traverse::manifest::ManifestSource;
use tcode_traverse::{DeviceIdentity, HostConfig, HostMux, PairError, TraverseHost};

fn dir(tag: &str) -> TestDir {
    TestDir::new("tcode-traverse", tag)
}

fn start_host(mux: HostMux, dir: &TestDir, bind_port: Option<u16>) -> TraverseHost {
    common::start_host(mux, dir, "Test Host", bind_port)
}

fn running_host(dir: &TestDir) -> (tcode_runtime::pipe::SpawnedHost, HostMux) {
    real_host::spawn(&dir.0, Default::default(), |_| {})
}

fn recv_type(transport: &Transport, kind: &str, id: Option<u64>) -> Value {
    while let Some(line) = next(&transport.from_host) {
        let v: Value = serde_json::from_str(line.trim_end()).unwrap();
        if v["type"] == kind && id.is_none_or(|id| v["content"]["id"].as_u64() == Some(id)) {
            return v;
        }
    }
    panic!("did not receive {kind}");
}

fn subscribe(id: u64, topic: Value) -> String {
    json!({"id": id, "payload": {"type": "subscribe", "content": {"topic": topic, "after": null}}})
        .to_string()
}

fn connect_sync(paired: &PairedHost, dev: &DeviceIdentity) -> Transport {
    let client = tcode_traverse::connect(paired, dev);
    wait_state(&client, |s| is_direct(s, false));
    client
}

fn while_blocked(host_dir: &TestDir, f: impl FnOnce()) {
    let blocker = host_dir.0.join("traverse.tmp");
    std::fs::create_dir(&blocker).unwrap();
    f();
    std::fs::remove_dir(blocker).unwrap();
}

#[test]
fn invitations_are_single_use_five_wrong_secrets_invalidate_and_unpaired_devices_are_rejected() {
    let (host_dir, phone_dir, other_dir) = (dir("pair-host"), dir("pair-phone"), dir("pair-other"));
    let silent = silent_host();
    let host = start_host(silent.mux.clone(), &host_dir, None);
    let (phone, other) = (device(&phone_dir, "phone"), device(&other_dir, "other"));

    let minted = host.new_invitation();
    let invite = &minted.invite;
    assert_eq!(invite.host_id, host.endpoint_id());
    assert!(tcode_client::pairing::valid_invitation_secret(
        &invite.secret
    ));
    assert_eq!(
        &tcode_client::pairing::parse_pair_url(&minted.url()).unwrap(),
        invite
    );
    let wrong = PairInvite {
        secret: "AAAAAAAAAAAAAAAAAAAAAA".into(),
        ..invite.clone()
    };
    for _ in 0..5 {
        assert_eq!(pair(&wrong, &phone), Err(PairError::Invalid));
    }
    assert_eq!(
        pair(invite, &phone),
        Err(PairError::Invalid),
        "five wrong secrets burn invitation"
    );
    assert!(host.devices().is_empty() && host.invitation().is_none());

    let old = host.new_invitation();
    let minted = host.new_invitation();
    assert_ne!(old.invite.secret, minted.invite.secret);
    assert_eq!(
        pair(&old.invite, &phone),
        Err(PairError::Invalid),
        "new invitation replaces old"
    );
    assert_eq!(
        host.invitation().map(|(a, _)| a.invite),
        Some(minted.invite.clone())
    );
    let paired = pair(&minted.invite, &phone).unwrap();
    assert_eq!(
        (&paired.host_id, paired.name.as_str()),
        (&host.endpoint_id(), "Test Host")
    );
    assert_eq!(
        pair(&minted.invite, &other),
        Err(PairError::Invalid),
        "invitation is single use"
    );
    assert!(host.invitation().is_none());
    let devices = host.devices();
    assert_eq!(
        (
            devices.len(),
            devices[0].id.as_str(),
            devices[0].name.as_str()
        ),
        (1, phone.endpoint_id().to_string().as_str(), "phone")
    );
    let stored: Value =
        serde_json::from_slice(&std::fs::read(host_dir.0.join("traverse.json")).unwrap()).unwrap();
    assert_eq!(stored["devices"][0]["id"], phone.endpoint_id().to_string());

    let stranger = tcode_traverse::connect(&paired, &other);
    wait_rejected(&stranger, ConnectionFailure::AuthenticationRejected);
    stranger.to_host.close();

    while_blocked(&host_dir, || {
        assert!(
            matches!(host.hosting(HostingAction::SetEnabled(false)), Err(tcode_protocol::ProtocolError { code, .. }) if code == "pairing_update_failed")
        );
        assert!(host.pairing_enabled());
    });

    host.hosting(HostingAction::SetEnabled(false)).unwrap();
    let minted = host.new_invitation();
    assert_eq!(pair(&minted.invite, &other), Err(PairError::Disabled));
    host.shutdown();
}

#[test]
fn an_invitation_that_finds_no_path_pairs_at_a_typed_address() {
    let (host_dir, phone_dir) = (dir("typed-host"), dir("typed-phone"));
    let silent = silent_host();
    let host = start_host(silent.mux.clone(), &host_dir, None);
    let phone = offline_device(&phone_dir, "phone");
    let link = tcode_client::pairing::parse_pair_url(&host.new_invitation().url()).unwrap();

    let started = Instant::now();
    let failure = tcode_traverse::pair_blocking(&link, None, &phone).unwrap_err();
    assert!(
        matches!(failure, PairError::Unreachable(_)),
        "{failure:?} after {:?}",
        started.elapsed()
    );
    assert!(host.invitation().is_some(), "secret was never sent");

    let typed = std::net::Ipv4Addr::LOCALHOST.into();
    let paired = tcode_traverse::pair_blocking(&link, Some(typed), &phone).unwrap();
    let worked = std::net::SocketAddr::new(typed, link.port).to_string();
    assert_eq!(
        (paired.name.as_str(), paired.addrs.first()),
        ("Test Host", Some(&worked))
    );
    assert!(host.invitation().is_none());

    tcode_traverse::hosts::save_hosts(&phone_dir.0, std::slice::from_ref(&paired)).unwrap();
    drop(phone);
    let phone = offline_device(&phone_dir, "phone");
    let saved = tcode_traverse::hosts::load_hosts(&phone_dir.0).unwrap();
    let client = connect_sync(&saved[0], &phone);
    client.to_host.close();
    host.shutdown();
}

#[test]
fn invitation_changes_are_reported_in_order() {
    let (host_dir, phone_dir) = (dir("events-host"), dir("events-phone"));
    let silent = silent_host();
    let host = start_host(silent.mux.clone(), &host_dir, None);
    let phone = device(&phone_dir, "phone");
    let events = host.invitation_events();

    let first = host.new_invitation();
    assert_eq!(events.recv_blocking().unwrap(), Some(first));
    let second = host.new_invitation();
    assert_eq!(events.recv_blocking().unwrap(), Some(second.clone()));
    let wrong = PairInvite {
        secret: "AAAAAAAAAAAAAAAAAAAAAA".into(),
        ..second.invite
    };
    for attempt in 0..5 {
        assert_eq!(pair(&wrong, &phone), Err(PairError::Invalid));
        if attempt < 4 {
            assert!(events.try_recv().is_err(), "wrong secret changes nothing");
        }
    }
    assert_eq!(
        events.recv_blocking().unwrap(),
        None,
        "five wrong secrets burn it"
    );
    let third = host.new_invitation();
    assert_eq!(events.recv_blocking().unwrap(), Some(third.clone()));
    pair(&third.invite, &phone).unwrap();
    assert_eq!(events.recv_blocking().unwrap(), None, "used");
    host.hosting(HostingAction::SetEnabled(false)).unwrap();
    assert!(events.try_recv().is_err(), "nothing to withdraw");
    let late = host.invitation_events();
    host.hosting(HostingAction::SetEnabled(true)).unwrap();
    let fourth = events.recv_blocking().unwrap();
    assert!(fourth.is_some());
    assert_eq!(late.recv_blocking().unwrap(), fourth);
    host.hosting(HostingAction::SetEnabled(false)).unwrap();
    assert_eq!(
        (
            events.recv_blocking().unwrap(),
            late.recv_blocking().unwrap()
        ),
        (None, None)
    );
    assert!(events.try_recv().is_err());
    host.shutdown();
}

fn cache_manifest(path: &std::path::Path, name: &str) {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let doc = json!({
        "fetchedAtMs": now_ms,
        "manifest": {
            "version": 1, "updatedAt": "2999-01-01T00:00:00Z",
            "relays": [{"url": format!("https://{name}.relay.test/")}],
            "pkarr": [format!("https://{name}.lookup.test/pkarr")]
        }
    });
    std::fs::write(path, doc.to_string()).unwrap();
}

fn wait_relays(device: &DeviceIdentity, wanted: &[&str]) {
    let mut relays = device.relay_changes();
    tcode_traverse::block_on(relays.wait_for(|seen| seen == wanted)).unwrap();
}

#[test]
fn device_relays_follow_the_traverse_instances_of_its_machines() {
    let silent = silent_host();
    let (off_dir, official_dir, custom_dir, dev_dir) = (
        dir("relays-off-host"),
        dir("relays-official-host"),
        dir("relays-custom-host"),
        dir("relays-phone"),
    );
    let off_host = start_host(silent.mux.clone(), &off_dir, None);
    let official_host = start_host(silent.mux.clone(), &official_dir, None);
    let custom_host = start_host(silent.mux.clone(), &custom_dir, None);
    cache_manifest(
        &dev_dir.0.join("traverse-manifest-official.json"),
        "official",
    );
    let custom_base: url::Url = "https://custom.traverse.test/".parse().unwrap();
    cache_manifest(
        &ManifestSource::Custom(custom_base.clone()).cache_path(&dev_dir.0),
        "custom",
    );
    let phone = device(&dev_dir, "phone");
    let save_wait = |hosts: &[PairedHost], want: &[&str]| {
        tcode_traverse::hosts::save_hosts(&dev_dir.0, hosts).unwrap();
        phone.hosts_changed();
        wait_relays(&phone, want);
    };

    let minted = off_host.new_invitation();
    assert_eq!(
        minted.invite.traverse,
        [tcode_client::pairing::TRAVERSE_OFF]
    );
    let off = pair(&minted.invite, &phone).unwrap();
    tcode_traverse::hosts::save_hosts(&dev_dir.0, std::slice::from_ref(&off)).unwrap();
    wait_relays(&phone, &[]);

    let invite = PairInvite {
        traverse: Vec::new(),
        ..official_host.new_invitation().invite
    };
    let official = pair(&invite, &phone).unwrap();
    assert!(official.traverse.is_empty());
    wait_relays(&phone, &["https://official.relay.test/"]);
    let mut custom = pair(&custom_host.new_invitation().invite, &phone).unwrap();
    custom.traverse = vec![custom_base.to_string()];
    save_wait(
        &[off.clone(), official, custom],
        &["https://custom.relay.test/", "https://official.relay.test/"],
    );
    save_wait(std::slice::from_ref(&off), &[]);

    let invite = PairInvite {
        traverse: vec![
            tcode_client::pairing::TRAVERSE_OFFICIAL.into(),
            custom_base.to_string(),
        ],
        ..official_host.new_invitation().invite
    };
    let both = pair(&invite, &phone).unwrap();
    save_wait(
        &[off.clone(), both],
        &["https://custom.relay.test/", "https://official.relay.test/"],
    );
    save_wait(std::slice::from_ref(&off), &[]);

    let wrong = PairInvite {
        traverse: Vec::new(),
        secret: "AAAAAAAAAAAAAAAAAAAAAA".into(),
        ..official_host.new_invitation().invite
    };
    assert_eq!(pair(&wrong, &phone), Err(PairError::Invalid));
    wait_relays(&phone, &[]);
    for h in [off_host, official_host, custom_host] {
        h.shutdown();
    }
}

#[test]
fn an_unreachable_self_hosted_instance_still_lets_the_lan_pair_and_connect() {
    let (host_dir, dev_dir) = (dir("dead-traverse-host"), dir("dead-traverse-phone"));
    let (runtime, mux) = running_host(&host_dir);
    let dead = url::Url::from_file_path(host_dir.0.join("missing/relays.json")).unwrap();
    let host = TraverseHost::start(
        mux.clone(),
        HostConfig {
            host_name: "Test Host".into(),
            data_dir: host_dir.0.clone(),
            traverse: vec![ManifestSource::Custom(dead.clone())],
            pairing_enabled: true,
            bind_port: None,
        },
    )
    .expect("hosting starts without the manifest");
    assert_eq!(host.endpoint_id().len(), 64);
    assert!(host.addr().relay.is_none());
    let phone = device(&dev_dir, "phone");
    let minted = host.new_invitation();
    assert_eq!(minted.invite.traverse, [dead.to_string()]);
    let paired = pair(&minted.invite, &phone).unwrap();
    assert_eq!(paired.traverse, [dead.to_string()]);
    let client = connect_sync(&paired, &phone);
    client
        .to_host
        .send_blocking(subscribe(1, json!({"type": "index"})))
        .unwrap();
    recv_type(&client, "ack", Some(1));
    wait_state(&client, |s| is_direct(s, true));
    assert!(phone.relay_changes().borrow().is_empty());
    client.to_host.close();
    host.shutdown();
    real_host::stop(runtime, &mux);
}

#[test]
fn a_parked_link_closes_the_endpoint_and_the_return_delivers_what_was_written_meanwhile() {
    let (host_dir, dev_dir) = (dir("park-host"), dir("park-device"));
    let (runtime, mux) = running_host(&host_dir);
    let host = start_host(mux.clone(), &host_dir, None);
    cache_manifest(
        &dev_dir.0.join("traverse-manifest-official.json"),
        "official",
    );
    let phone = device(&dev_dir, "phone");
    let paired = PairedHost {
        traverse: Vec::new(),
        ..pair(&host.new_invitation().invite, &phone).unwrap()
    };
    tcode_traverse::hosts::save_hosts(&dev_dir.0, std::slice::from_ref(&paired)).unwrap();
    phone.hosts_changed();
    wait_relays(&phone, &["https://official.relay.test/"]);
    let client = connect_sync(&paired, &phone);
    client
        .to_host
        .send_blocking(subscribe(1, json!({"type": "index"})))
        .unwrap();
    recv_type(&client, "ack", Some(1));
    wait_state(&client, |s| is_direct(s, true));

    let hosting = host.hosting_events();
    client.to_host.wake(Wake::Park);
    wait_reconnecting(&client);
    wait_relays(&phone, &[]);
    while host.devices()[0].live.is_some() {
        assert!(next(&hosting).is_some(), "machine saw device leave");
    }
    let open = json!({"id": 2, "payload": {"type": "command", "content": {"type": "open_latest_session"}}});
    client.to_host.send_blocking(open.to_string()).unwrap();
    client.to_host.wake(Wake::Reconnect);
    wait_state(&client, |s| is_direct(s, false));
    recv_type(&client, "ack", Some(2));
    assert_eq!(
        *phone.relay_changes().borrow(),
        ["https://official.relay.test/"]
    );
    host.shutdown();
    real_host::stop(runtime, &mux);
}

#[test]
fn two_devices_route_acks_broadcast_events_and_scope_keys() {
    let (host_dir, dir_a, dir_b) = (dir("route-host"), dir("route-a"), dir("route-b"));
    let (runtime, mux) = running_host(&host_dir);
    let host = start_host(mux.clone(), &host_dir, None);
    let (dev_a, dev_b) = (device(&dir_a, "A"), device(&dir_b, "B"));
    let (host_a, host_b) = (
        pair(&host.new_invitation().invite, &dev_a).unwrap(),
        pair(&host.new_invitation().invite, &dev_b).unwrap(),
    );
    let (client_a, client_b) = (connect_sync(&host_a, &dev_a), connect_sync(&host_b, &dev_b));
    client_a
        .to_host
        .send_blocking(subscribe(10, json!({"type": "index"})))
        .unwrap();
    client_b
        .to_host
        .send_blocking(subscribe(20, json!({"type": "index"})))
        .unwrap();
    recv_type(&client_a, "event", None);
    recv_type(&client_b, "event", None);
    recv_type(&client_a, "ack", Some(10));
    recv_type(&client_b, "ack", Some(20));
    wait_state(&client_a, |s| is_direct(s, true));
    wait_state(&client_b, |s| is_direct(s, true));
    assert!(
        host.devices()
            .iter()
            .all(|d| d.live.as_ref().is_some_and(|l| l.direct))
    );

    let key = "3f2b8c6e-1d4a-4b9e-8c7d-2a1f0e9d8c7b";
    let create = |id: u64, root: &std::path::Path| {
        std::fs::create_dir_all(root).unwrap();
        json!({"id": id, "key": key, "payload": {"type": "command", "content": {"type": "create_project", "content": {"root": root}}}}).to_string()
    };
    let project = |ack: Value| ack["content"]["result"]["Ok"]["content"].clone();
    client_a
        .to_host
        .send_blocking(create(11, &host_dir.0.join("a")))
        .unwrap();
    let from_a = project(recv_type(&client_a, "ack", Some(11)));
    assert!(from_a.is_string(), "{from_a}");
    client_b
        .to_host
        .send_blocking(create(21, &host_dir.0.join("b")))
        .unwrap();
    let from_b = loop {
        let v: Value = serde_json::from_str(&next(&client_b.from_host).unwrap()).unwrap();
        assert_ne!(v["content"]["id"].as_u64(), Some(11), "A's ack leaked to B");
        if v["type"] == "event" {
            assert_eq!(v["content"]["request_id"], Value::Null);
        }
        if v["type"] == "ack" && v["content"]["id"] == 21 {
            break project(v);
        }
    };
    assert!(from_b.is_string() && from_a != from_b);
    client_a
        .to_host
        .send_blocking(create(13, &host_dir.0.join("b")))
        .unwrap();
    assert_eq!(project(recv_type(&client_a, "ack", Some(13))), from_a);
    let q = json!({"id": 12, "payload": {"type":"query","content":{"type":"hosting","content":{"action":{"type":"state"}}}}});
    client_a.to_host.send_blocking(q.to_string()).unwrap();
    let state = recv_type(&client_a, "query_result", Some(12));
    assert_eq!(
        state["content"]["result"]["Ok"]["content"]["devices"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    client_a.to_host.close();
    client_b.to_host.close();
    host.shutdown();
    real_host::stop(runtime, &mux);
}

#[test]
fn hosting_followers_hear_of_a_change_made_elsewhere() {
    let (host_dir, dev_dir) = (dir("follow-host"), dir("follow-phone"));
    let silent = silent_host();
    let host = start_host(silent.mux.clone(), &host_dir, None);
    let window = host.hosting_events();
    let design = create_space(&host, "Design");
    while !next(&window).unwrap().spaces.iter().any(|s| s.id == design) {}

    let phone = device(&dev_dir, "phone");
    let paired = pair(&host.new_invitation().invite, &phone).unwrap();
    let client = connect_sync(&paired, &phone);
    client
        .to_host
        .send_blocking(subscribe(1, json!({"type": "hosting"})))
        .unwrap();
    let reply = recv_type(&client, "event", None);
    assert_eq!(
        (
            &reply["content"]["request_id"],
            &reply["content"]["topic"],
            &reply["content"]["event"]["type"]
        ),
        (
            &json!(1),
            &json!({"type": "hosting"}),
            &json!("hosting_replaced")
        )
    );
    assert_eq!(
        reply["content"]["event"]["content"]["spaces"][0]["id"],
        design.as_str()
    );

    let review = create_space(&host, "Review");
    loop {
        let pushed = recv_type(&client, "event", None);
        assert_eq!(
            (
                &pushed["content"]["request_id"],
                &pushed["content"]["event"]["type"]
            ),
            (&Value::Null, &json!("hosting_replaced"))
        );
        if pushed["content"]["event"]["content"]["spaces"][1]["id"] == review.as_str() {
            break;
        }
    }
    client.to_host.close();
    host.shutdown();
}

#[test]
fn revocation_closes_the_live_connection_and_rejects_reconnects() {
    let (host_dir, dev_dir) = (dir("revoke-host"), dir("revoke-phone"));
    let (runtime, mux) = running_host(&host_dir);
    let host = start_host(mux.clone(), &host_dir, None);
    let phone = device(&dev_dir, "phone");
    let paired = pair(&host.new_invitation().invite, &phone).unwrap();
    let client = connect_sync(&paired, &phone);
    client
        .to_host
        .send_blocking(subscribe(1, json!({"type": "index"})))
        .unwrap();
    recv_type(&client, "ack", Some(1));
    assert!(host.devices()[0].live.is_some());

    while_blocked(&host_dir, || {
        let err = host.revoke(&phone.endpoint_id().to_string()).unwrap_err();
        assert!(matches!(
            host.hosting(HostingAction::RevokeDevice(phone.endpoint_id().to_string())),
            Err(tcode_protocol::ProtocolError { code, message }) if code == "revoke_failed" && message.contains(&err.to_string())
        ));
        assert!(host.devices().len() == 1 && host.devices()[0].live.is_some());
        client
            .to_host
            .send_blocking(subscribe(2, json!({"type": "index"})))
            .unwrap();
        recv_type(&client, "ack", Some(2));
        let again = connect_sync(&paired, &phone);
        again.to_host.close();
    });

    host.revoke(&phone.endpoint_id().to_string()).unwrap();
    wait_rejected(&client, ConnectionFailure::AuthenticationRejected);
    assert!(host.devices().is_empty());
    client.to_host.close();
    let again = tcode_traverse::connect(&paired, &phone);
    wait_rejected(&again, ConnectionFailure::AuthenticationRejected);
    again.to_host.close();
    host.shutdown();
    real_host::stop(runtime, &mux);
}

#[test]
fn a_restarted_machine_keeps_its_key_devices_and_pairing_switch_and_tells_its_new_version() {
    let (host_dir, dev_dir) = (dir("restart-host"), dir("restart-phone"));
    let silent = silent_host();
    let host = start_host(silent.mux.clone(), &host_dir, None);
    let phone = device(&dev_dir, "phone");
    phone.set_details("phone".into(), Some("Android 15".into()));
    let paired = pair(&host.new_invitation().invite, &phone).unwrap();
    let client = connect_sync(&paired, &phone);
    host.hosting(HostingAction::SetEnabled(false)).unwrap();
    host.shutdown();
    wait_state(&client, |s| {
        matches!(
            s,
            ConnectionState::Reconnecting {
                reason: Some(ConnectionFailure::HostClosed),
                ..
            }
        )
    });
    client.to_host.close();

    let restarted = TraverseHost::start(
        silent.mux.clone(),
        HostConfig {
            host_name: "Renamed".into(),
            data_dir: host_dir.0.clone(),
            traverse: Vec::new(),
            pairing_enabled: true,
            bind_port: None,
        },
    )
    .unwrap();
    let state = restarted.hosting(HostingAction::State).unwrap();
    assert_eq!(
        (
            state.host_id.as_str(),
            state.host_name.as_str(),
            state.enabled
        ),
        (paired.host_id.as_str(), "Renamed", false)
    );
    let devs: Vec<_> = state
        .devices
        .iter()
        .map(|d| (d.id.clone(), d.platform.clone()))
        .collect();
    assert_eq!(
        devs,
        [(phone.endpoint_id().to_string(), Some("Android 15".into()))]
    );
    let addr = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, restarted.addr().port))
        .to_string();
    let client = connect_sync(
        &PairedHost {
            addrs: vec![addr],
            version: Some(tcode_protocol::BuildVersion::only_protocol(40)),
            ..paired
        },
        &phone,
    );
    assert_eq!(
        client.current_host.as_ref().unwrap().snapshot().version,
        Some(restarted.version())
    );
    client.to_host.close();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(host_dir.0.join("traverse.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    restarted.shutdown();
}

fn space_invite(host: &TraverseHost, id: &str) -> PairInvite {
    tcode_client::pairing::parse_pair_url(&space_link_url(host, id).unwrap()).unwrap()
}

fn scoped_ping(
    client: &Transport,
    host_rx: &async_channel::Receiver<tcode_client::attachment::AttachmentMessage>,
    host_tx: &async_channel::Sender<String>,
    principal: &Principal,
    id: u64,
) {
    let key = format!("00000000-0000-4000-8000-{id:012x}");
    let Principal::Space { device_id, .. } = principal else {
        panic!("need space member")
    };
    let scoped_key = format!("{device_id}:{key}");
    let msg = tcode_protocol::ClientMessage {
        id,
        key: Some(key),
        principal: Some(Principal::Full),
        payload: tcode_protocol::ClientPayload::Query(Query::Ping),
    };
    client
        .to_host
        .send_blocking(tcode_protocol::encode_line(&msg).unwrap())
        .unwrap();
    tcode_traverse::block_on(async {
        loop {
            let req =
                tcode_protocol::decode_client_line(&host_rx.recv().await.unwrap().line).unwrap();
            assert_eq!(
                req.payload,
                tcode_protocol::ClientPayload::Query(Query::Ping)
            );
            if let Some(k) = &req.key {
                assert_eq!((k, req.principal.as_ref()), (&scoped_key, Some(principal)));
            }
            let ack = tcode_protocol::HostMessage::QueryResult {
                id: req.id,
                result: Ok(QueryResponse::Pong),
            };
            host_tx
                .send(tcode_protocol::encode_line(&ack).unwrap())
                .await
                .unwrap();
            if req.key.is_some() {
                break;
            }
        }
    });
    assert_eq!(
        recv_type(client, "query_result", Some(id))["content"]["result"]["Ok"]["type"],
        "pong"
    );
}

fn rejoin(client: &Transport) {
    wait_reconnecting(client);
    client.to_host.wake(Wake::Reconnect);
    wait_state(client, |s| is_direct(s, false));
}

fn assert_stayed_connected(client: &Transport) {
    while let Ok(state) = client.state.try_recv() {
        assert!(common::up(&state), "member connection changed: {state:?}");
    }
}

fn bump_principal(
    host_dir: &TestDir,
    principal: &mut Principal,
    space: Option<(&str, &str)>,
    projects: Option<Vec<&str>>,
) {
    let rev = tcode_traverse::identity::HostIdentity::load_or_create(&host_dir.0, "Test Host")
        .unwrap()
        .policy_revision;
    if let Principal::Space {
        policy_revision,
        space_id,
        space_name,
        project_ids,
        ..
    } = principal
    {
        *policy_revision = rev;
        if let Some((sid, sname)) = space {
            (*space_id, *space_name) = (sid.into(), sname.into());
        }
        if let Some(pids) = projects {
            *project_ids = pids.into_iter().map(str::to_owned).collect();
        }
    }
}

#[test]
fn space_links_scope_members_survive_link_changes_and_revoke_until_repaired() {
    use tcode_protocol::DeviceAccess;
    use tcode_traverse::identity::{DeviceGrant, HostIdentity};

    let (host_dir, member_dir, other_dir) = (
        dir("spaces-host"),
        dir("spaces-member"),
        dir("spaces-other"),
    );
    let silent = silent_host();
    let (host_rx, host_tx) = &silent.channels;
    let host = start_host(silent.mux.clone(), &host_dir, None);
    host.new_invitation();
    let created = space_act(
        &host,
        SpaceAction::Create {
            name: "Shared".into(),
        },
    )
    .unwrap();
    let id = created.created_space_id.unwrap();
    assert_eq!(created.spaces[0].id, id);
    assert!(
        host.hosting(HostingAction::State)
            .unwrap()
            .created_space_id
            .is_none()
    );
    space_act(
        &host,
        SpaceAction::SetProjects {
            id: id.clone(),
            project_ids: vec!["project-a".into(), "project-b".into()],
        },
    )
    .unwrap();
    let invite = space_invite(&host, &id);
    assert_eq!(invite.space.as_deref(), Some(id.as_str()));
    let (member, other) = (
        device(&member_dir, "Collaborator"),
        device(&other_dir, "Other"),
    );
    let paired = pair(&invite, &member).unwrap();
    assert!(host.invitation().is_some());
    assert_eq!(
        (paired.space_id.as_deref(), paired.space_name.as_deref()),
        (Some(id.as_str()), Some("Shared"))
    );
    let persisted = HostIdentity::load_or_create(&host_dir.0, "Test Host").unwrap();
    assert_eq!(
        persisted.devices[0].access,
        DeviceGrant::Spaces(vec![id.clone()])
    );
    let client = connect_sync(&paired, &member);
    let mut principal = Principal::Space {
        policy_revision: persisted.policy_revision,
        space_id: id.clone(),
        space_name: "Shared".into(),
        project_ids: vec!["project-a".into(), "project-b".into()],
        device_id: member.endpoint_id().to_string(),
        device_name: "Collaborator".into(),
        policy: tcode_protocol::SpacePolicy::new_space(),
    };
    scoped_ping(&client, host_rx, host_tx, &principal, 1);
    let state = host.hosting(HostingAction::State).unwrap();
    assert_eq!(
        state.devices[0].access,
        DeviceAccess::Space {
            space_id: id.clone()
        }
    );
    assert!(state.spaces[0].members[0].path.is_some());
    assert_eq!(pair(&invite, &member), Err(PairError::AlreadyMember));

    let forged = tcode_protocol::ClientMessage {
        id: 2,
        key: None,
        principal: Some(Principal::Full),
        payload: tcode_protocol::ClientPayload::Query(Query::Hosting {
            action: HostingAction::Spaces(SpaceAction::Create {
                name: "forged".into(),
            }),
        }),
    };
    client
        .to_host
        .send_blocking(tcode_protocol::encode_line(&forged).unwrap())
        .unwrap();
    assert_eq!(
        recv_type(&client, "query_result", Some(2))["content"]["result"]["Err"]["code"],
        "out_of_scope"
    );
    assert_eq!(spaces(&host).len(), 1);
    client
        .to_host
        .send_blocking(subscribe(30, json!({"type": "hosting"})))
        .unwrap();
    assert_eq!(
        recv_type(&client, "ack", Some(30))["content"]["result"]["Err"]["code"],
        "out_of_scope"
    );
    let opener = client.current_host.as_ref().unwrap().tunnels().unwrap();
    let refusal = tcode_traverse::block_on(opener.open(StreamTarget::Tcp {
        host: "127.0.0.1".into(),
        port: 1,
    }))
    .unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("this space does not allow Preview tunnels"),
        "{refusal}"
    );
    let refusal = tcode_traverse::block_on(opener.open(StreamTarget::Ssh)).unwrap_err();
    assert_eq!(refusal.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(
        refusal
            .to_string()
            .contains("this space does not allow opening its projects in an editor"),
        "{refusal}"
    );

    space_act(
        &host,
        SpaceAction::SetLinkEnabled {
            id: id.clone(),
            enabled: false,
        },
    )
    .unwrap();
    assert!(space_link_url(&host, &id).is_none());
    assert_eq!(pair(&invite, &other), Err(PairError::SpaceUnavailable));
    space_act(
        &host,
        SpaceAction::SetLinkEnabled {
            id: id.clone(),
            enabled: true,
        },
    )
    .unwrap();
    host.hosting(HostingAction::SetEnabled(false)).unwrap();
    assert_eq!(pair(&invite, &other), Err(PairError::Disabled));
    host.hosting(HostingAction::SetEnabled(true)).unwrap();
    let one_shot = host.new_invitation();
    let wrong = PairInvite {
        secret: "AAAAAAAAAAAAAAAAAAAAAA".into(),
        ..invite.clone()
    };
    while_blocked(&host_dir, || {
        assert_eq!(
            (pair(&wrong, &other), pair(&invite, &other)),
            (Err(PairError::Busy), Err(PairError::Busy))
        );
        assert_eq!(
            (
                host.devices().len(),
                HostIdentity::load_or_create(&host_dir.0, "Test Host")
                    .unwrap()
                    .spaces[0]
                    .link_failures
            ),
            (1, 0)
        );
    });
    for _ in 0..5 {
        assert_eq!(pair(&wrong, &other), Err(PairError::Invalid));
    }
    assert!(spaces(&host)[0].link_dead && space_link_url(&host, &id).is_none());
    assert_eq!(
        HostIdentity::load_or_create(&host_dir.0, "Test Host")
            .unwrap()
            .spaces[0]
            .link_failures,
        5
    );
    assert_eq!(pair(&invite, &other), Err(PairError::SpaceUnavailable));
    let full_dir = dir("spaces-full");
    let full = device(&full_dir, "Owner");
    assert!(pair(&one_shot.invite, &full).unwrap().space_id.is_none());
    scoped_ping(&client, host_rx, host_tx, &principal, 3);
    assert_stayed_connected(&client);

    space_act(&host, SpaceAction::RegenerateLink { id: id.clone() }).unwrap();
    let regenerated = space_invite(&host, &id);
    assert_eq!(pair(&regenerated, &full), Err(PairError::AlreadyMember));
    assert_ne!(regenerated.secret, invite.secret);
    assert_eq!(pair(&invite, &other), Err(PairError::Invalid));
    let other_client = connect_sync(&pair(&regenerated, &other).unwrap(), &other);
    let mut other_principal = principal.clone();
    if let Principal::Space {
        device_id,
        device_name,
        ..
    } = &mut other_principal
    {
        (*device_id, *device_name) = (other.endpoint_id().to_string(), "Other".into());
    }
    bump_principal(&host_dir, &mut other_principal, None, None);
    scoped_ping(&other_client, host_rx, host_tx, &other_principal, 10);
    scoped_ping(&client, host_rx, host_tx, &principal, 4);
    assert_stayed_connected(&client);

    space_act(
        &host,
        SpaceAction::RemoveMember {
            device_id: member.endpoint_id().to_string(),
            regenerate_link: false,
        },
    )
    .unwrap();
    wait_rejected(&client, ConnectionFailure::AuthenticationRejected);
    client.to_host.close();
    let rejected = tcode_traverse::connect(&paired, &member);
    wait_rejected(&rejected, ConnectionFailure::AuthenticationRejected);
    rejected.to_host.close();
    pair(&regenerated, &member).unwrap();
    while_blocked(&host_dir, || {
        assert!(
            space_act(
                &host,
                SpaceAction::RemoveMember {
                    device_id: member.endpoint_id().to_string(),
                    regenerate_link: true
                }
            )
            .is_err()
        );
        assert_eq!(space_invite(&host, &id).secret, regenerated.secret);
        assert!(
            host.devices()
                .iter()
                .any(|d| d.id == member.endpoint_id().to_string())
        );
    });
    space_act(
        &host,
        SpaceAction::RemoveMember {
            device_id: member.endpoint_id().to_string(),
            regenerate_link: true,
        },
    )
    .unwrap();
    assert_eq!(pair(&regenerated, &member), Err(PairError::Invalid));
    let repaired = pair(&space_invite(&host, &id), &member).unwrap();
    bump_principal(&host_dir, &mut principal, None, None);
    let client = connect_sync(&repaired, &member);
    scoped_ping(&client, host_rx, host_tx, &principal, 5);

    while_blocked(&host_dir, || {
        assert!(
            space_act(
                &host,
                SpaceAction::SetProjects {
                    id: id.clone(),
                    project_ids: vec!["unpersisted".into()]
                }
            )
            .is_err()
        );
        assert_eq!(spaces(&host)[0].project_ids, ["project-a", "project-b"]);
        scoped_ping(&client, host_rx, host_tx, &principal, 6);
    });
    space_act(
        &host,
        SpaceAction::SetProjects {
            id: id.clone(),
            project_ids: vec!["project-b".into()],
        },
    )
    .unwrap();
    rejoin(&client);
    bump_principal(&host_dir, &mut principal, None, Some(vec!["project-b"]));
    scoped_ping(&client, host_rx, host_tx, &principal, 7);
    rejoin(&other_client);
    bump_principal(
        &host_dir,
        &mut other_principal,
        None,
        Some(vec!["project-b"]),
    );
    scoped_ping(&other_client, host_rx, host_tx, &other_principal, 11);

    space_act(
        &host,
        SpaceAction::Rename {
            id: id.clone(),
            name: "Renamed".into(),
        },
    )
    .unwrap();
    rejoin(&client);
    bump_principal(&host_dir, &mut principal, Some((&id, "Renamed")), None);
    scoped_ping(&client, host_rx, host_tx, &principal, 8);
    let moved_space = create_space(&host, "Moved");
    assert_eq!(
        pair(&space_invite(&host, &moved_space), &member),
        Err(PairError::AlreadyMember)
    );
    space_act(
        &host,
        SpaceAction::MoveMember {
            device_id: member.endpoint_id().to_string(),
            space_id: moved_space.clone(),
        },
    )
    .unwrap();
    rejoin(&client);
    bump_principal(
        &host_dir,
        &mut principal,
        Some((&moved_space, "Moved")),
        Some(vec![]),
    );
    scoped_ping(&client, host_rx, host_tx, &principal, 9);

    space_act(&host, SpaceAction::Delete { id: id.clone() }).unwrap();
    wait_rejected(&other_client, ConnectionFailure::AuthenticationRejected);
    other_client.to_host.close();
    scoped_ping(&client, host_rx, host_tx, &principal, 12);
    assert_stayed_connected(&client);
    space_act(&host, SpaceAction::Delete { id: moved_space }).unwrap();

    wait_rejected(&client, ConnectionFailure::AuthenticationRejected);
    assert_eq!(
        (host.devices().len(), host.devices()[0].access.clone()),
        (1, DeviceAccess::Full)
    );
    assert_eq!(
        pair(&regenerated, &member),
        Err(PairError::SpaceUnavailable)
    );
    client.to_host.close();
    host.shutdown();
}

#[test]
fn legacy_devices_migrate_to_full_and_v3_missing_or_invalid_access_fails_closed() {
    use tcode_traverse::identity::{DeviceGrant, HOST_FILE, HostIdentity};
    let dir = dir("spaces-migration");
    let key = iroh::SecretKey::generate();
    let key_hex: String = key.to_bytes().iter().map(|b| format!("{b:02x}")).collect();
    let legacy = format!(
        r#"{{"v":2,"host_name":"Test Host","secret_key":"{key_hex}","devices":[{{"id":"{}","name":"Legacy","platform":"Android","created_unix":42}}],"pairing_enabled":false}}"#,
        iroh::SecretKey::generate().public()
    );
    std::fs::write(dir.0.join(HOST_FILE), legacy).unwrap();
    let id = HostIdentity::load_or_create(&dir.0, "Test Host").unwrap();
    assert_eq!(
        (
            id.endpoint_id(),
            id.devices[0].access.clone(),
            id.spaces.is_empty(),
            id.pairing_enabled,
            id.policy_revision
        ),
        (key.public(), DeviceGrant::Full, true, false, 0)
    );
    let mut persisted: Value =
        serde_json::from_slice(&std::fs::read(dir.0.join(HOST_FILE)).unwrap()).unwrap();
    persisted["v"] = 3.into();
    let mut older_v3 = persisted.clone();
    older_v3.as_object_mut().unwrap().remove("policy_revision");
    std::fs::write(
        dir.0.join(HOST_FILE),
        serde_json::to_vec(&older_v3).unwrap(),
    )
    .unwrap();
    let v3 = HostIdentity::load_or_create(&dir.0, "Test Host").unwrap();
    assert!(v3.policy_revision == 0 && v3.group.is_none());
    let mut spaced = persisted.clone();
    spaced["spaces"] = json!([{"id":"s","name":"Shared","created_unix":1,"project_ids":["p"],"secret":"AAAAAAAAAAAAAAAAAAAAAA","link_enabled":true,"link_failures":0}]);
    std::fs::write(dir.0.join(HOST_FILE), serde_json::to_vec(&spaced).unwrap()).unwrap();
    assert_eq!(
        HostIdentity::load_or_create(&dir.0, "Test Host")
            .unwrap()
            .spaces[0]
            .policy,
        tcode_protocol::SpacePolicy::unrestricted()
    );
    assert_eq!(persisted["devices"][0]["access"], json!({"type":"full"}));
    for access in [
        None,
        Some(json!({"type":"unknown"})),
        Some(json!({"type":"spaces","content":"wrong"})),
    ] {
        let mut invalid = persisted.clone();
        let rec = invalid["devices"][0].as_object_mut().unwrap();
        rec.remove("access");
        if let Some(a) = access {
            rec.insert("access".into(), a);
        }
        let bytes = serde_json::to_vec(&invalid).unwrap();
        std::fs::write(dir.0.join(HOST_FILE), &bytes).unwrap();
        assert!(HostIdentity::load_or_create(&dir.0, "Test Host").is_err());
        assert_eq!(std::fs::read(dir.0.join(HOST_FILE)).unwrap(), bytes);
    }
}

const ORIGINAL_BYTES: usize = 4 * 1024 * 1024;

#[test]
fn originals_preserve_control_progress_bytes_and_cancelled_admission() {
    use tcode_client::HostLink;
    let (host_dir, dev_dir) = (dir("originals"), dir("original-device"));
    let bytes: Vec<_> = (0..ORIGINAL_BYTES)
        .map(|i| ((i * 17 + i / 257) % 251) as u8)
        .collect();
    let path = host_dir.0.join("original.png");
    std::fs::write(&path, &bytes).unwrap();
    let (runtime, mux, session_id, _) = original_fixture::recorded_host(&host_dir.0, &bytes);
    let host = start_host(mux.clone(), &host_dir, None);
    let dev = device(&dev_dir, "Original phone");
    let client = connect_sync(&pair(&host.new_invitation().invite, &dev).unwrap(), &dev);
    let link = HostLink::new_remote(client.to_host, client.from_host, client.originals);
    tcode_traverse::block_on(async {
        let pump = tcode_traverse::runtime().spawn({
            let l = link.clone();
            async move { l.pump().await }
        });
        let target = OriginalTarget::File { path: path.clone() };
        for t in [
            target.clone(),
            OriginalTarget::Item {
                session_id,
                item_id: "recorded-image".into(),
                image_index: 0,
            },
        ] {
            let mut f = link.read_original(t);
            assert_eq!(f.metadata().await.unwrap().len, bytes.len() as u64);
            let mut got = f.read().await.unwrap().unwrap();
            assert_eq!(link.query(Query::Ping).await.unwrap(), QueryResponse::Pong);
            while let Some(b) = f.read().await.unwrap() {
                got.extend(b);
            }
            assert_eq!(got, bytes);
        }
        let mut first = link.read_original(target.clone());
        first.read().await.unwrap().unwrap();
        let mut second = link.read_original(target.clone());
        second.read().await.unwrap().unwrap();
        let waiting = async {
            let mut w = link.read_original(target.clone());
            let mut got = Vec::new();
            while let Some(b) = w.read().await.unwrap() {
                got.extend(b);
            }
            got
        };
        let release = async {
            let mut abandoned = link.read_original(target.clone());
            let _ = futures_lite::future::poll_once(abandoned.metadata()).await;
            drop(abandoned);
            assert_eq!(link.query(Query::Ping).await.unwrap(), QueryResponse::Pong);
            first.cancel();
            assert!(first.read().await.is_err());
        };
        assert_eq!(futures_lite::future::zip(waiting, release).await.0, bytes);
        drop(second);
        link.close();
        pump.await.unwrap();
    });
    host.shutdown();
    real_host::stop(runtime, &mux);
}

#[test]
fn revoked_project_original_never_completes() {
    use tcode_client::HostLink;
    let (host_dir, dev_dir) = (dir("original-revoke"), dir("original-member"));
    let bytes = vec![0x91; ORIGINAL_BYTES];
    let path = host_dir.0.join("original.png");
    std::fs::write(&path, &bytes).unwrap();
    let (runtime, mux, _, project_id) =
        original_fixture::recorded_host(&host_dir.0, b"recorded image");
    let host = start_host(mux.clone(), &host_dir, None);
    let space_id = create_space(&host, "Original space");
    space_act(
        &host,
        SpaceAction::SetProjects {
            id: space_id.clone(),
            project_ids: vec![project_id],
        },
    )
    .unwrap();
    let dev = device(&dev_dir, "Member phone");
    let paired = pair(&space_invite(&host, &space_id), &dev).unwrap();
    let transport = connect_sync(&paired, &dev);
    let link = HostLink::new_remote(transport.to_host, transport.from_host, transport.originals);
    tcode_traverse::block_on(async {
        let pump = tcode_traverse::runtime().spawn({
            let l = link.clone();
            async move { l.pump().await }
        });
        let target = OriginalTarget::File { path };
        let mut transfer = link.read_original(target.clone());
        assert!(!transfer.read().await.unwrap().unwrap().is_empty());
        space_act(
            &host,
            SpaceAction::SetProjects {
                id: space_id,
                project_ids: Vec::new(),
            },
        )
        .unwrap();
        while let Ok(Some(_)) = transfer.read().await {}
        drop(transfer);
        let mut reconnecting = false;
        loop {
            let state = transport.state.recv().await.unwrap();
            reconnecting |= matches!(state, ConnectionState::Reconnecting { .. });
            if reconnecting && matches!(state, ConnectionState::Syncing { .. }) {
                break;
            }
        }
        let mut denied = link.read_original(target);
        assert_eq!(denied.metadata().await.unwrap_err().code, "out_of_scope");
        link.close();
        pump.await.unwrap();
    });
    host.shutdown();
    real_host::stop(runtime, &mux);
}
