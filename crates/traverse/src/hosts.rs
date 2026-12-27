use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

use tcode_client::pairing::{HiddenClaim, MAX_ADDRS, PairedHost, valid_host_id};

pub fn load_hosts(data_dir: &Path) -> io::Result<Vec<PairedHost>> {
    let hosts: Vec<PairedHost> =
        crate::identity::read_json_if_present(&data_dir.join("hosts.json"))?.unwrap_or_default();
    Ok(hosts
        .into_iter()
        .filter(|host| {
            let valid = valid_host_id(&host.host_id);
            if !valid {
                warn_once(&host.host_id, &host.name);
            }
            valid
        })
        .collect())
}

fn warn_once(host_id: &str, name: &str) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static REPORTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let mut reported = REPORTED.get_or_init(Default::default).lock().unwrap();
    if reported.insert(host_id.to_owned()) {
        log::warn!("ignoring saved machine {name:?} ({host_id}): not a Traverse machine id");
    }
}

pub fn save_hosts(data_dir: &Path, hosts: &[PairedHost]) -> io::Result<()> {
    let _lock = hosts_lock(data_dir)?;
    write_hosts(data_dir, hosts)
}

pub fn update_hosts(data_dir: &Path, update: impl FnOnce(&mut Vec<PairedHost>)) -> io::Result<()> {
    let _lock = hosts_lock(data_dir)?;
    let mut hosts = load_hosts(data_dir)?;
    let before = hosts.clone();
    update(&mut hosts);
    if hosts != before {
        write_hosts(data_dir, &hosts)?;
    }
    Ok(())
}

pub fn apply_roster(
    hosts: &mut Vec<PairedHost>,
    from: &str,
    roster: Option<&crate::group::Roster>,
    local: Option<&str>,
) {
    let Some(roster) = roster else {
        if let Some(host) = hosts.iter_mut().find(|host| host.host_id == from) {
            host.group_id = None;
            host.group_name = None;
            host.label = None;
        }
        return;
    };
    for machine in &roster.machines {
        if Some(machine.id.as_str()) == local {
            continue;
        }
        let claim = hidden_claim(machine);
        match hosts.iter_mut().find(|host| host.host_id == machine.id) {
            Some(host) if machine.member => {
                host.hear_hidden(Some(&roster.id), claim);
                host.group_id = Some(roster.id.clone());
                host.group_name = Some(roster.name.clone());
                host.name.clone_from(&machine.name);
                host.label.clone_from(&machine.label);
                if machine.version.is_some() {
                    host.version.clone_from(&machine.version);
                }
                if host.traverse.is_empty() {
                    host.traverse.clone_from(&machine.traverse);
                }
                if host.relay.is_none() {
                    host.relay.clone_from(&machine.relay);
                }
                for addr in &machine.addrs {
                    if host.addrs.len() < MAX_ADDRS && !host.addrs.contains(addr) {
                        host.addrs.push(addr.clone());
                    }
                }
            }
            Some(host) => {
                if host.group_id.as_deref() == Some(roster.id.as_str()) {
                    host.group_id = None;
                    host.group_name = None;
                    host.label = None;
                }
            }
            None if machine.member => {
                hosts.push(PairedHost {
                    host_id: machine.id.clone(),
                    name: machine.name.clone(),
                    space_id: None,
                    space_name: None,
                    traverse: machine.traverse.clone(),
                    relay: machine.relay.clone(),
                    addrs: machine.addrs.iter().take(MAX_ADDRS).cloned().collect(),
                    last_connected_unix: None,
                    group_id: Some(roster.id.clone()),
                    group_name: Some(roster.name.clone()),
                    label: machine.label.clone(),
                    version: machine.version.clone(),
                    hidden: claim,
                })
            }
            None => {}
        }
    }
}

pub(crate) fn hidden_claim(machine: &crate::group::RosterMachine) -> Option<HiddenClaim> {
    machine
        .hidden
        .zip(machine.revision)
        .map(|(hidden, revision)| HiddenClaim { hidden, revision })
}

fn hosts_lock(data_dir: &Path) -> io::Result<fs::File> {
    fs::create_dir_all(data_dir)?;
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(data_dir.join("hosts.lock"))?;
    lock_exclusive(&file)?;
    Ok(file)
}

#[cfg(all(target_os = "android", feature = "native"))]
fn lock_exclusive(file: &fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;
    // SAFETY: `file` is an open descriptor for the lock file; `flock` only
    // reads it and blocks until the exclusive lock is held.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(all(target_os = "android", feature = "native")))]
fn lock_exclusive(file: &fs::File) -> io::Result<()> {
    file.lock()
}

fn write_hosts(data_dir: &Path, hosts: &[PairedHost]) -> io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let bytes = serde_json::to_vec_pretty(hosts).map_err(io::Error::other)?;
    crate::identity::write_private(&data_dir.join("hosts.json"), &bytes)?;
    changed(data_dir);
    Ok(())
}

static WATCHERS: Mutex<Vec<(PathBuf, async_channel::Sender<()>)>> = Mutex::new(Vec::new());

pub fn watch(data_dir: &Path) -> async_channel::Receiver<()> {
    let (sender, receiver) = async_channel::bounded(1);
    WATCHERS
        .lock()
        .unwrap()
        .push((data_dir.to_path_buf(), sender));
    receiver
}

pub(crate) fn notify(data_dir: &Path) {
    changed(data_dir);
}

fn changed(data_dir: &Path) {
    WATCHERS.lock().unwrap().retain(|(watched, sender)| {
        if watched == data_dir {
            let _ = sender.try_send(());
        }
        !sender.is_closed()
    });
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "tcode-traverse-hosts-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    const MACHINE_ID: &str = "09e5c592f3234ef329634a0baa6bfe06193be6b64801121d84242af1d27dbecf";

    fn machine(id: &str) -> PairedHost {
        PairedHost {
            space_id: None,
            space_name: None,
            host_id: id.into(),
            name: "Desk".into(),
            traverse: Vec::new(),
            relay: None,
            addrs: vec!["192.168.1.5:47420".into()],
            last_connected_unix: None,
            group_id: None,
            group_name: None,
            label: None,
            version: None,
            hidden: None,
        }
    }

    #[test]
    fn a_previous_transport_record_is_not_a_saved_machine() {
        let dir = temp_dir("legacy");
        fs::write(
            dir.join("hosts.json"),
            r#"[{"host_id":"0000beef-0000-4000-8000-000000000001","name":"Desk",
                "origin":"http://192.168.1.5:47420","candidates":[],"token":"t",
                "last_connected_unix":1}]"#,
        )
        .unwrap();
        assert!(load_hosts(&dir).unwrap().is_empty());

        update_hosts(&dir, |hosts| hosts.push(machine(MACHINE_ID))).unwrap();
        let saved = load_hosts(&dir).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].host_id, MACHINE_ID);
        let written = fs::read_to_string(dir.join("hosts.json")).unwrap();
        assert!(!written.contains("0000beef"), "{written}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_device_keeps_each_group_s_last_hidden_claim_and_the_route_to_a_hidden_machine() {
        const OTHER: &str = "19e5c592f3234ef329634a0baa6bfe06193be6b64801121d84242af1d27dbecf";
        let roster = |group: &str, machines: serde_json::Value| -> crate::group::Roster {
            serde_json::from_value(serde_json::json!({
                "id": group, "name": "Home", "machines": machines
            }))
            .unwrap()
        };
        let home = |machines| roster("AAAAAAAAAAAAAAAAAAAAAA", machines);
        let mut hosts = vec![machine(MACHINE_ID)];
        apply_roster(
            &mut hosts,
            MACHINE_ID,
            Some(&home(serde_json::json!([
                {"id": MACHINE_ID, "name": "Desk", "member": true, "hidden": "from_devices", "revision": 4},
                {"id": OTHER, "name": "NAS", "member": true, "hidden": "from_group", "revision": 2}
            ]))),
            None,
        );
        let claim = |hosts: &[PairedHost], id: &str| {
            let host = hosts.iter().find(|host| host.host_id == id).unwrap();
            host.hidden.map(|c| (c.hidden, c.revision))
        };
        assert_eq!(
            claim(&hosts, OTHER),
            Some((tcode_protocol::Hidden::FromGroup, 2)),
            "a hidden member is kept, with its claim"
        );
        assert_eq!(
            claim(&hosts, MACHINE_ID),
            Some((tcode_protocol::Hidden::FromDevices, 4))
        );

        for older in [
            serde_json::json!([{"id": MACHINE_ID, "name": "Desk", "member": true}]),
            serde_json::json!([{"id": MACHINE_ID, "name": "Desk", "member": true, "hidden": "no", "revision": 3}]),
        ] {
            apply_roster(&mut hosts, MACHINE_ID, Some(&home(older)), None);
            assert_eq!(
                claim(&hosts, MACHINE_ID),
                Some((tcode_protocol::Hidden::FromDevices, 4))
            );
        }
        apply_roster(
            &mut hosts,
            MACHINE_ID,
            Some(&roster(
                "BBBBBBBBBBBBBBBBBBBBBB",
                serde_json::json!([
                    {"id": MACHINE_ID, "name": "Desk", "member": true, "hidden": "no", "revision": 1}
                ]),
            )),
            None,
        );
        assert_eq!(
            claim(&hosts, MACHINE_ID),
            Some((tcode_protocol::Hidden::No, 1)),
            "a claim made in one group does not hold in another"
        );

        let mut paired = machine(MACHINE_ID);
        paired.group_id = Some("BBBBBBBBBBBBBBBBBBBBBB".into());
        tcode_client::pairing::remember_host(&mut hosts, paired);
        assert_eq!(
            claim(&hosts, MACHINE_ID),
            Some((tcode_protocol::Hidden::No, 1)),
            "pairing again directly keeps the claim"
        );
    }
}
