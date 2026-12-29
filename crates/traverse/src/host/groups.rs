use super::*;
use crate::group::{DevicesClaim, MachineAccepts};

const GROUP_SYNC_INTERVAL: Duration = Duration::from_secs(5 * 60);
pub(super) const GROUP_DIAL_BUDGET: Duration = Duration::from_secs(20);

#[derive(Clone, Default)]
pub(super) struct Hints {
    pub(super) relay: Option<String>,
    pub(super) addrs: Vec<String>,
}

pub(super) fn connection_hints(connection: &Connection) -> Hints {
    let mut hints = Hints::default();
    for path in connection.paths().iter() {
        match path.remote_addr() {
            TransportAddr::Ip(addr) if path.is_selected() => hints.addrs.push(addr.to_string()),
            TransportAddr::Relay(url) => hints.relay = Some(url.to_string()),
            _ => {}
        }
    }
    hints
}

struct Peer {
    machine: GroupMachine,
    groups: Vec<String>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub(super) fn not_in_group() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "this machine is not in that group")
}

fn already_in_group() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "this machine is already in that group",
    )
}

fn machine_label(label: Option<String>) -> io::Result<Option<String>> {
    match label.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(text) if crate::group::valid_name(text) => Ok(Some(text.to_owned())),
        Some(_) => Err(invalid("invalid machine label")),
    }
}

fn machine_icon(icon: Option<String>) -> io::Result<Option<String>> {
    match icon.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(icon) if crate::group::valid_icon(icon) => Ok(Some(icon.to_owned())),
        Some(_) => Err(invalid("a machine icon is one or two characters")),
    }
}

fn group_name(name: &str) -> io::Result<String> {
    if !crate::group::valid_name(name) {
        return Err(invalid("invalid group name"));
    }
    Ok(name.trim().into())
}

fn rejection_error(reason: GroupRejection) -> io::Error {
    let message = match reason {
        GroupRejection::Invalid => "the invitation is wrong, expired or already used",
        GroupRejection::Disabled => "that machine is not accepting new devices",
        GroupRejection::Busy => "that machine could not record the change; try again",
        GroupRejection::NotMember => "that machine is not in this group",
    };
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

fn rejected(reason: GroupRejection) -> GroupLine {
    GroupLine::Rejected { reason }
}

fn joining_row(remote: &str, machine: &JoiningMachine, hints: Hints) -> GroupMachine {
    let mut addrs = machine.addrs.clone();
    for addr in hints.addrs {
        if !addrs.contains(&addr) {
            addrs.insert(0, addr);
        }
    }
    addrs.truncate(MAX_ADDRS);
    GroupMachine::new(
        remote.to_owned(),
        machine.name.trim().to_owned(),
        machine.traverse.clone(),
        machine.relay.clone().or(hints.relay),
        addrs,
    )
}

fn paired_devices(identity: &HostIdentity) -> impl Iterator<Item = &DeviceRecord> {
    identity
        .devices
        .iter()
        .filter(|device| device.paired && device.access == DeviceGrant::Full)
}

fn bring_device(group: &mut GroupState, device: JoiningDevice, from: &str, by: &str) -> bool {
    if group.device(&device.id).is_some() {
        return false;
    }
    group.admit_device(
        &device.id,
        device.name.trim(),
        device.platform.as_deref(),
        by,
        Some((from, device.window)),
    );
    true
}

fn window_device((id, claim): &(EndpointId, DeviceClaim)) -> JoiningDevice {
    let (name, platform) = claim.normalized();
    JoiningDevice {
        id: id.to_string(),
        name,
        platform,
        window: true,
    }
}

fn paired_device(device: &DeviceRecord) -> JoiningDevice {
    JoiningDevice {
        id: device.id.clone(),
        name: device.name.clone(),
        platform: device.platform.clone(),
        window: false,
    }
}

fn leave_record(identity: &mut HostIdentity, group: &GroupState, id: &str) {
    identity.groups.retain(|known| known.state.id != group.id);
    identity.left.retain(|left| left.id != group.id);
    identity.left.extend(LeftGroup::new(group, id));
}

impl Shared {
    fn this_machine(
        &self,
        identity: &HostIdentity,
        group: Option<&GroupRecord>,
        roles: MachineRoles,
        addr: &EndpointAddrSnapshot,
    ) -> GroupMachine {
        let known = group.and_then(|group| group.state.machine(&self.id));
        let hidden = roles.hidden();
        GroupMachine {
            accepts: Some(MachineAccepts {
                threads: roles.takes_threads(),
                projects: roles.takes_projects(),
            }),
            inbound: Some(roles.effective_inbound()),
            hidden: (known.is_some_and(|known| known.hidden.is_some()) || hidden != Hidden::No)
                .then_some(hidden),
            devices: Some(DevicesClaim {
                access: roles.device_access(),
                revision: 0,
            }),
            ..GroupMachine::new(
                self.id.clone(),
                identity.host_name.clone(),
                self.invite_traverse(),
                match self.network() {
                    Some(_) => addr.relay.clone(),
                    None => known.and_then(|known| known.relay.clone()),
                },
                Vec::new(),
            )
        }
    }

    pub(super) fn refresh_rows(
        &self,
        identity: &mut HostIdentity,
        window: Option<&(EndpointId, DeviceClaim)>,
    ) -> bool {
        let addr = self.snapshot();
        let version = self.version();
        let mut changed = false;
        for index in 0..identity.groups.len() {
            let record = &identity.groups[index];
            if !record.state.is_member_machine(&self.id) {
                continue;
            }
            let roles = identity.roles_towards(record);
            let this = self.this_machine(identity, Some(record), roles, &addr);
            let group = &mut identity.groups[index].state;
            changed |= group.set_build(&self.id, version.clone(), roles.remote_updates());
            changed |= group.update_own(&this);
            if let Some(window) = window {
                changed |= bring_device(group, window_device(window), &self.id, &self.id);
            }
        }
        changed
    }

    pub(super) fn refresh_this_machine(&self) {
        let window = match local_device(&self.data_dir) {
            Ok(window) => window,
            Err(error) => {
                log::warn!("could not read this window's device identity: {error}");
                return;
            }
        };
        let mut state = self.state.lock().unwrap();
        let previous = state.identity.clone();
        if self.refresh_rows(&mut state.identity, window.as_ref())
            && let Err(error) = self.commit(&mut state, previous)
        {
            log::warn!("could not record this machine's group entry: {error}");
        }
    }

    pub(super) fn group_info(
        &self,
        state: &State,
        group: &GroupRecord,
        addr: &EndpointAddrSnapshot,
    ) -> GroupInfo {
        let roles = state.identity.roles_towards(group);
        GroupInfo {
            id: group.state.id.clone(),
            name: group.state.display_name(),
            machines: group
                .state
                .member_machines()
                .map(|machine| GroupMachineInfo {
                    id: machine.id.clone(),
                    name: machine.name.clone(),
                    this_machine: machine.id == self.id,
                    label: machine.label_text(),
                    accepts_threads: machine.accepts.map(|accepts| accepts.threads),
                    accepts_projects: machine.accepts.map(|accepts| accepts.projects),
                    accepts_updates: machine.build.as_ref().map(|build| build.updates),
                    version: machine.build.as_ref().map(|build| build.version.clone()),
                    inbound: machine.inbound,
                    hidden: machine.hidden,
                    device_access: machine.devices.map(|devices| devices.access),
                    icon: machine.icon_text(),
                })
                .collect(),
            devices: group
                .state
                .devices
                .iter()
                .filter(|device| device.is_member())
                .map(|device| GroupDeviceInfo {
                    id: device.id.clone(),
                    name: device.name.clone(),
                    platform: device.platform.clone(),
                    brought_by: device.brought_by.clone(),
                    window: device.window,
                })
                .collect(),
            declined: group
                .declined
                .iter()
                .filter_map(|declined| group.state.device(&declined.id))
                .map(|device| HostedDevice {
                    access: DeviceAccess::Full,
                    id: device.id.clone(),
                    name: device.name.clone(),
                    created_unix: device.entry.changed_unix,
                    platform: device.platform.clone(),
                    path: None,
                    app_version: device
                        .version
                        .as_ref()
                        .and_then(|version| version.app_version.clone()),
                    protocol_version: device
                        .version
                        .as_ref()
                        .map(|version| version.protocol_version),
                })
                .collect(),
            accept_threads: roles.takes_threads(),
            accept_projects: roles.takes_projects(),
            accept_updates: roles.accept_updates,
            device_access: roles.device_access(),
            direct: group.state.is_direct(),
            access: Some(group.access),
            invitation: state.group_invitation(&group.state.id, addr),
        }
    }

    pub(super) fn create_group(&self, name: &str) -> io::Result<()> {
        let name = group_name(name)?;
        let mut state = self.state.lock().unwrap();
        let previous = state.identity.clone();
        let mut group = GroupState::new(new_secret(), name);
        let roles = state.identity.roles;
        let this = self.this_machine(&state.identity, None, roles, &self.snapshot());
        group.admit_machine(this, &self.id);
        for device in paired_devices(&state.identity) {
            bring_device(&mut group, paired_device(device), &self.id, &self.id);
        }
        state
            .identity
            .groups
            .push(GroupRecord::new(group, Default::default()));
        self.commit(&mut state, previous)
    }

    pub(super) fn change_group(
        self: &Arc<Self>,
        id: &str,
        action: GroupAction,
        origin: Origin,
    ) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        let direct = {
            let group = state.identity.group(id).ok_or_else(not_in_group)?;
            group.state.is_direct()
        };
        let group_only = || {
            if direct {
                Err(invalid("two directly linked machines are not a group"))
            } else {
                Ok(())
            }
        };
        let mut removed = None;
        let by = self.id.as_str();
        let previous = state.identity.clone();
        let paired: Vec<JoiningDevice> = paired_devices(&previous).map(paired_device).collect();
        let group = state.identity.group_mut(id).ok_or_else(not_in_group)?;
        match action {
            GroupAction::Leave => {
                drop(state);
                return self.leave_group(id);
            }
            GroupAction::RemoveMachine(machine) if direct && machine != by => {
                if origin != Origin::ThisMachine {
                    return Err(only_here(&previous.host_name));
                }
                drop(state);
                return self.leave_group(id);
            }
            GroupAction::NewInvitation => {
                group_only()?;
                drop(state);
                self.mint(Some(id));
                return Ok(());
            }
            GroupAction::RevokeInvitation => {
                drop(state);
                return self.revoke_invitation(Some(id));
            }
            GroupAction::RemoveMachine(machine) => {
                removed = Some(remove_machine(&mut group.state, &machine, &[], by)?);
            }
            GroupAction::RemoveMachineAndDevices { machine, devices } => {
                group_only()?;
                removed = Some(remove_machine(&mut group.state, &machine, &devices, by)?);
            }
            GroupAction::RemoveDevice(device) => {
                group_only()?;
                if !remove_device(&mut group.state, &device, by) {
                    return Err(missing("group device"));
                }
            }
            GroupAction::Admit(device) => {
                if !group
                    .state
                    .device(&device)
                    .is_some_and(|row| row.is_member())
                {
                    return Err(missing("group device"));
                }
                group.declined.retain(|declined| declined.id != device);
            }
            GroupAction::SetLabel { machine, label } => {
                if !group.state.set_label(&machine, machine_label(label)?, by) {
                    return Err(missing("machine"));
                }
            }
            GroupAction::SetIcon { machine, icon } => {
                if !group.state.set_icon(&machine, machine_icon(icon)?, by) {
                    return Err(missing("machine"));
                }
            }
            GroupAction::Rename { name } => {
                group_only()?;
                group.state.set_title(group_name(&name)?, by);
            }
            GroupAction::Promote { name } => {
                if !direct {
                    return Err(invalid("this is a group already"));
                }
                group.state.set_title(group_name(&name)?, by);
                group.state.promoted = true;
                for device in paired {
                    bring_device(&mut group.state, device, by, by);
                }
            }
            GroupAction::SetAccess(access) => {
                group.access = tcode_protocol::GroupAccess {
                    choice: access.choice,
                    custom: access.custom.map(listed).or(group.access.custom),
                };
            }
            GroupAction::Create { .. }
            | GroupAction::Join { .. }
            | GroupAction::SetAcceptThreads(_)
            | GroupAction::SetAcceptProjects(_)
            | GroupAction::SetAcceptUpdates(_)
            | GroupAction::SetDeviceAccess(_)
            | GroupAction::SetInbound(_)
            | GroupAction::SetListed(_)
            | GroupAction::SetViewOnly(_)
            | GroupAction::SetInvisible(_) => {
                return Err(invalid("that action does not address one group"));
            }
        }
        self.commit(&mut state, previous)?;
        drop(state);
        if let Some(machine) = removed
            && let Some(network) = self.network()
        {
            let told = self
                .clone()
                .push_removal(network.clone(), id.to_owned(), machine);
            network.tasks.spawn(told);
        }
        Ok(())
    }

    fn joining(
        &self,
        identity: &HostIdentity,
        roles: MachineRoles,
        direct: bool,
    ) -> io::Result<JoiningMachine> {
        let this = self.this_machine(identity, None, roles, &self.snapshot());
        let window = local_device(&self.data_dir)?;
        Ok(JoiningMachine {
            name: this.name,
            traverse: this.traverse,
            relay: this.relay,
            addrs: this.addrs,
            devices: paired_devices(identity)
                .filter(|_| !direct)
                .map(paired_device)
                .chain(window.as_ref().map(window_device))
                .collect(),
            hidden: Some(roles.hidden()),
        })
    }

    fn invitation_of(
        &self,
        link: &str,
        address: Option<&str>,
    ) -> io::Result<(PairInvite, Vec<String>)> {
        let invite = parse_pair_url(link)
            .filter(|invite| invite.space.is_none())
            .ok_or_else(|| invalid("not the invitation of a machine"))?;
        if invite.host_id == self.id {
            return Err(invalid("that is this machine's own invitation"));
        }
        let typed = address
            .map(|address| {
                let ip = address
                    .trim()
                    .parse()
                    .map_err(|_| invalid("invalid address"))?;
                Ok::<_, io::Error>(std::net::SocketAddr::new(ip, invite.port).to_string())
            })
            .transpose()?;
        Ok((invite, typed.into_iter().collect()))
    }

    fn redeem_there(
        &self,
        network: &Network,
        invite: &PairInvite,
        typed: &[String],
        line: GroupLine,
    ) -> io::Result<(GroupState, Hints)> {
        let (replies, hints) = run_blocking(network.dial_group(
            &invite.host_id,
            invite.relay.as_deref(),
            typed,
            &[line],
        ))
        .map_err(|error| match error.kind() {
            io::ErrorKind::AddrNotAvailable => io::Error::new(
                io::ErrorKind::HostUnreachable,
                "could not find that machine from its invitation; enter its IP address",
            ),
            _ => error,
        })?;
        match replies.into_iter().next() {
            Some(GroupLine::Joined { state }) => Ok((state, hints)),
            Some(GroupLine::Rejected { reason }) => Err(rejection_error(reason)),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected group reply {other:?}"),
            )),
        }
    }

    pub(super) fn join_group(
        &self,
        network: &Network,
        link: &str,
        address: Option<&str>,
        access: tcode_protocol::GroupAccess,
    ) -> io::Result<()> {
        let (invite, typed) = self.invitation_of(link, address)?;
        let id = invite
            .group
            .clone()
            .ok_or_else(|| invalid("not the invitation of a group"))?;
        let machine = {
            let state = self.state.lock().unwrap();
            if state.identity.group(&id).is_some() {
                return Err(already_in_group());
            }
            self.joining(&state.identity, state.identity.roles.towards(access), false)?
        };
        let sent: Vec<String> = machine
            .devices
            .iter()
            .filter(|device| !device.window)
            .map(|device| device.id.clone())
            .collect();
        let line = GroupLine::Join {
            group: id.clone(),
            secret: invite.secret.clone(),
            machine,
        };
        let (joined, hints) = self.redeem_there(network, &invite, &typed, line)?;
        if joined.id != id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "that machine answered for another group",
            ));
        }
        let window = local_device(&self.data_dir)?;
        let mut state = self.state.lock().unwrap();
        if state.identity.group(&id).is_some() {
            return Err(already_in_group());
        }
        let previous = state.identity.clone();
        let mut joined = GroupState::adopt(joined, &self.id, &invite.host_id);
        joined.learn_hints(&invite.host_id, hints.relay, hints.addrs);
        for device in &sent {
            if !paired_devices(&state.identity).any(|paired| paired.id == *device) {
                remove_device(&mut joined, device, &self.id);
            }
        }
        for device in paired_devices(&state.identity) {
            bring_device(&mut joined, paired_device(device), &self.id, &self.id);
        }
        if let Some(index) = state.identity.left.iter().position(|left| left.id == id) {
            joined.rejoin(state.identity.left.remove(index), &self.id);
        }
        if let Some((id, claim)) = &window {
            let row = joined.device(&id.to_string());
            if !row.is_some_and(|row| row.is_member() && row.window) {
                let (name, platform) = claim.normalized();
                let from = Some((self.id.as_str(), true));
                joined.admit_device(&id.to_string(), &name, platform.as_deref(), &self.id, from);
            }
        }
        state.identity.groups.push(GroupRecord::new(joined, access));
        self.commit(&mut state, previous)
    }

    pub(super) fn link_machine(
        &self,
        network: &Network,
        link: &str,
        address: Option<&str>,
    ) -> io::Result<()> {
        let (invite, typed) = self.invitation_of(link, address)?;
        if invite.group.is_some() || !invite.peer {
            return Err(invalid("that invitation does not link two machines"));
        }
        let linked = |identity: &HostIdentity| {
            identity
                .groups_with(&invite.host_id)
                .any(|group| group.state.is_direct())
        };
        let machine = {
            let state = self.state.lock().unwrap();
            if linked(&state.identity) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "these machines are already linked",
                ));
            }
            self.joining(&state.identity, state.identity.roles, true)?
        };
        let line = GroupLine::Link {
            secret: invite.secret.clone(),
            machine,
        };
        let (joined, hints) = self.redeem_there(network, &invite, &typed, line)?;
        let mut joined = GroupState::adopt(joined, &self.id, &invite.host_id);
        let mut machines: Vec<&str> = joined
            .member_machines()
            .map(|machine| machine.id.as_str())
            .collect();
        machines.sort_unstable();
        let mut both = [self.id.as_str(), invite.host_id.as_str()];
        both.sort_unstable();
        let mut state = self.state.lock().unwrap();
        if !joined.is_direct() || machines != both || state.identity.group(&joined.id).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "that machine did not answer with a link of the two machines",
            ));
        }
        joined.learn_hints(&invite.host_id, hints.relay, hints.addrs);
        let previous = state.identity.clone();
        state
            .identity
            .groups
            .push(GroupRecord::new(joined, Default::default()));
        self.commit(&mut state, previous)
    }

    fn leave_group(self: &Arc<Self>, id: &str) -> io::Result<()> {
        let _exchange = self.exchange();
        let window = local_device(&self.data_dir)?;
        let (leaving, peers) = {
            let mut state = self.state.lock().unwrap();
            let group = state.identity.group(id).ok_or_else(not_in_group)?;
            let peers: Vec<GroupMachine> = group
                .state
                .member_machines()
                .filter(|machine| machine.id != self.id)
                .cloned()
                .collect();
            let mut leaving = group.state.clone();
            leaving.remove_machine(&self.id, &self.id);
            if let Some((window, _)) = &window {
                remove_device(&mut leaving, &window.to_string(), &self.id);
            }
            let previous = state.identity.clone();
            leave_record(&mut state.identity, &leaving, &self.id);
            self.commit(&mut state, previous)?;
            (leaving, peers)
        };
        let Some(network) = self.network() else {
            return Ok(());
        };
        run_blocking(async {
            let line = GroupLine::Sync {
                state: leaving,
                invitation: None,
            };
            let mut tells = tokio::task::JoinSet::new();
            for peer in peers {
                let (network, line) = (network.clone(), line.clone());
                tells.spawn(async move {
                    let told = network
                        .dial_group(&peer.id, peer.relay.as_deref(), &peer.addrs, &[line])
                        .await;
                    if let Err(error) = told {
                        log::debug!("could not tell {} this machine left: {error}", peer.id);
                    }
                });
            }
            tells.join_all().await;
        });
        Ok(())
    }

    fn peers(&self) -> Vec<Peer> {
        let state = self.state.lock().unwrap();
        let mut peers: Vec<Peer> = Vec::new();
        for group in &state.identity.groups {
            for machine in group.state.member_machines() {
                if machine.id == self.id {
                    continue;
                }
                match peers.iter_mut().find(|peer| peer.machine.id == machine.id) {
                    Some(peer) => {
                        peer.groups.push(group.state.id.clone());
                        let known = &mut peer.machine;
                        known.relay = known.relay.take().or_else(|| machine.relay.clone());
                        for addr in &machine.addrs {
                            if !known.addrs.contains(addr) {
                                known.addrs.push(addr.clone());
                            }
                        }
                    }
                    None => peers.push(Peer {
                        machine: machine.clone(),
                        groups: vec![group.state.id.clone()],
                    }),
                }
            }
        }
        peers
    }

    fn sync_line(&self, state: &State, group: &str) -> Option<GroupLine> {
        Some(GroupLine::Sync {
            state: state.identity.group(group)?.state.clone(),
            invitation: state.shared_invitation(group, &self.snapshot()),
        })
    }

    async fn sync_with(self: Arc<Self>, network: Arc<Network>, peer: Peer) {
        let lines: Vec<GroupLine> = {
            let state = self.state.lock().unwrap();
            peer.groups
                .iter()
                .filter_map(|group| self.sync_line(&state, group))
                .collect()
        };
        if lines.is_empty() {
            return;
        }
        let machine = &peer.machine;
        let answered = network
            .dial_group(
                &machine.id,
                machine.relay.as_deref(),
                &machine.addrs,
                &lines,
            )
            .await;
        let (replies, hints) = match answered {
            Ok(answered) => answered,
            Err(error) => {
                log::debug!("could not reach group member {}: {error}", machine.id);
                return;
            }
        };
        for reply in replies {
            let GroupLine::Sync { state, invitation } = reply else {
                log::debug!("group member {} answered {reply:?}", machine.id);
                continue;
            };
            let id = state.id.clone();
            let mut guard = self.state.lock().unwrap();
            match self.absorb(&mut guard, &machine.id, state, hints.clone()) {
                Ok(()) => self.hear_from(&mut guard, &machine.id, &id, invitation),
                Err(error) => log::warn!(
                    "could not record the group state from {}: {error}",
                    machine.id
                ),
            }
        }
    }

    fn hear_from(
        &self,
        state: &mut State,
        peer: &str,
        group: &str,
        invitation: Option<crate::group::SharedInvitation>,
    ) {
        let member = |group: &GroupRecord| group.state.is_member_machine(peer);
        if state.identity.group(group).is_some_and(member) {
            self.hear_invitation(state, peer, group, invitation);
        }
    }

    async fn push_removal(
        self: Arc<Self>,
        network: Arc<Network>,
        group: String,
        peer: GroupMachine,
    ) {
        let told = {
            let state = self.state.lock().unwrap();
            state.identity.group(&group).and_then(|group| {
                let unknown = GroupState::new(group.state.id.clone(), group.state.name.clone());
                group.state.told_to_removed(&peer.id, &unknown)
            })
        };
        let Some(told) = told else {
            return;
        };
        let devices = GroupState {
            machines: Vec::new(),
            ..told.clone()
        };
        let lines = (!devices.devices.is_empty())
            .then_some(devices)
            .into_iter()
            .chain([told]);
        for state in lines {
            let line = GroupLine::Sync {
                state,
                invitation: None,
            };
            if let Err(error) = network
                .dial_group(&peer.id, peer.relay.as_deref(), &peer.addrs, &[line])
                .await
            {
                log::debug!("could not tell {} it was removed: {error}", peer.id);
                return;
            }
        }
    }

    fn absorb(
        &self,
        state: &mut State,
        peer: &str,
        theirs: GroupState,
        hints: Hints,
    ) -> io::Result<()> {
        let id = theirs.id.clone();
        let previous = state.identity.clone();
        let paired: Vec<JoiningDevice> = paired_devices(&previous).map(paired_device).collect();
        let Some(record) = state.identity.group_mut(&id) else {
            return Ok(());
        };
        let group = &mut record.state;
        let was_direct = group.is_direct();
        let changed = group.merge(theirs, &self.id);
        let hinted = group.learn_hints(peer, hints.relay, hints.addrs);
        let alone = group.is_direct() && group.member_machines().all(|m| m.id == self.id);
        if alone || !group.is_member_machine(&self.id) {
            let gone = group.clone();
            leave_record(&mut state.identity, &gone, &self.id);
            return self.commit(state, previous);
        }
        if was_direct && !group.is_direct() {
            for device in paired {
                bring_device(group, device, &self.id, &self.id);
            }
        }
        if changed {
            self.commit(state, previous)
        } else if hinted {
            state
                .identity
                .save()
                .inspect_err(|_| state.identity = previous)
        } else {
            Ok(())
        }
    }

    fn admit_joining(
        &self,
        group: &mut GroupState,
        remote: &str,
        machine: &JoiningMachine,
        hints: Hints,
    ) {
        group.admit_machine(joining_row(remote, machine, hints), &self.id);
        group.declare_hidden(remote, machine.hidden);
        for device in &machine.devices {
            if device.window || !group.is_direct() {
                bring_device(group, device.clone(), remote, &self.id);
            }
        }
    }

    pub(super) fn accept_join(
        &self,
        remote: &str,
        group: &str,
        secret: &str,
        machine: JoiningMachine,
        hints: Hints,
    ) -> GroupLine {
        let mut state = self.state.lock().unwrap();
        if state.identity.group(group).is_none() || remote == self.id || !machine.is_valid() {
            return rejected(GroupRejection::NotMember);
        }
        if self
            .redeem(&mut state, secret, Redeems::Group(group))
            .is_none()
        {
            return rejected(GroupRejection::Invalid);
        }
        let previous = state.identity.clone();
        if let Some(record) = state.identity.group_mut(group) {
            self.admit_joining(&mut record.state, remote, &machine, hints);
        }
        self.joined(&mut state, previous, group)
    }

    fn joined(&self, state: &mut State, previous: HostIdentity, group: &str) -> GroupLine {
        if let Err(error) = self.commit(state, previous) {
            log::error!("could not record the joining machine: {error}");
            return rejected(GroupRejection::Busy);
        }
        state
            .identity
            .group(group)
            .map_or(rejected(GroupRejection::Busy), |group| GroupLine::Joined {
                state: group.state.clone(),
            })
    }

    pub(super) fn accept_link(
        &self,
        remote: &str,
        secret: &str,
        machine: JoiningMachine,
        hints: Hints,
    ) -> GroupLine {
        let mut state = self.state.lock().unwrap();
        if remote == self.id || !machine.is_valid() {
            return rejected(GroupRejection::NotMember);
        }
        if self
            .redeem(&mut state, secret, Redeems::MachineOnly)
            .is_none()
        {
            return rejected(GroupRejection::Invalid);
        }
        let previous = state.identity.clone();
        let ended = state
            .identity
            .groups_with(remote)
            .find(|group| group.state.is_direct())
            .map(|group| group.state.clone());
        if let Some(mut ended) = ended {
            ended.remove_machine(remote, remote);
            leave_record(&mut state.identity, &ended, &self.id);
        }
        let name = format!("{} – {}", state.identity.host_name, machine.name.trim());
        let mut group = GroupState::new(new_secret(), name);
        group.direct = true;
        let roles = state.identity.roles;
        let this = self.this_machine(&state.identity, None, roles, &self.snapshot());
        group.admit_machine(this, &self.id);
        self.admit_joining(&mut group, remote, &machine, hints);
        let id = group.id.clone();
        state
            .identity
            .groups
            .push(GroupRecord::new(group, Default::default()));
        self.joined(&mut state, previous, &id)
    }

    fn tell_removed(&self, state: &mut State, remote: &str, theirs: &GroupState) -> GroupLine {
        let previous = state.identity.clone();
        let Some(group) = state.identity.group_mut(&theirs.id) else {
            return rejected(GroupRejection::NotMember);
        };
        if group.state.reassert_removals(theirs, &self.id)
            && let Err(error) = self.commit(state, previous)
        {
            log::error!("could not record the removal told to {remote}: {error}");
        }
        state
            .identity
            .group(&theirs.id)
            .and_then(|group| group.state.told_to_removed(remote, theirs))
            .map_or(rejected(GroupRejection::NotMember), |state| {
                GroupLine::Sync {
                    state,
                    invitation: None,
                }
            })
    }

    pub(super) fn accept_sync(
        &self,
        remote: &str,
        theirs: GroupState,
        invitation: Option<crate::group::SharedInvitation>,
        hints: Hints,
    ) -> GroupLine {
        let mut state = self.state.lock().unwrap();
        let id = theirs.id.clone();
        let told = |state: &State| {
            let left = state.identity.left.iter().find(|left| left.id == id);
            left.map_or(rejected(GroupRejection::NotMember), |left| {
                GroupLine::Sync {
                    state: left.told(),
                    invitation: None,
                }
            })
        };
        let Some(group) = state.identity.group(&id) else {
            return told(&state);
        };
        if !group.state.is_member_machine(remote) {
            return self.tell_removed(&mut state, remote, &theirs);
        }
        if let Err(error) = self.absorb(&mut state, remote, theirs, hints) {
            log::error!("could not record the group state from {remote}: {error}");
            return rejected(GroupRejection::Busy);
        }
        self.hear_from(&mut state, remote, &id, invitation);
        self.sync_line(&state, &id)
            .unwrap_or(rejected(GroupRejection::NotMember))
    }
}

fn remove_machine(
    group: &mut GroupState,
    machine: &str,
    devices: &[String],
    by: &str,
) -> io::Result<GroupMachine> {
    if machine == by {
        return Err(invalid("leave the group to remove this machine"));
    }
    let known = group
        .machine(machine)
        .filter(|known| known.is_member())
        .cloned()
        .ok_or_else(|| missing("machine"))?;
    group.remove_machine(machine, by);
    for device in devices {
        remove_device(group, device, by);
    }
    Ok(known)
}

pub(super) fn remove_device(group: &mut GroupState, device: &str, by: &str) -> bool {
    group.device(device).is_some_and(|row| row.is_member()) && group.remove_device(device, by)
}

impl Network {
    async fn dial_group(
        &self,
        id: &str,
        relay: Option<&str>,
        addrs: &[String],
        lines: &[GroupLine],
    ) -> io::Result<(Vec<GroupLine>, Hints)> {
        let addr = crate::client::dial_addr(id, relay, addrs)
            .ok_or_else(|| invalid("invalid machine id"))?;
        let exchange = async {
            let connection = self
                .endpoint
                .connect(addr, ALPN_GROUP)
                .await
                .map_err(|error| {
                    let kind = match error {
                        iroh::endpoint::ConnectError::Connect {
                            source: iroh::endpoint::ConnectWithOptsError::NoAddress { .. },
                            ..
                        } => io::ErrorKind::AddrNotAvailable,
                        _ => io::ErrorKind::HostUnreachable,
                    };
                    io::Error::new(kind, format!("{error:#}"))
                })?;
            let mut replies = Vec::with_capacity(lines.len());
            for line in lines {
                match exchange_line(&connection, line).await {
                    Ok(reply) => replies.push(reply),
                    Err(error) if replies.is_empty() => return Err(error),
                    Err(error) => {
                        log::debug!("group member {id} stopped answering: {error}");
                        break;
                    }
                }
            }
            let hints = connection_hints(&connection);
            connection.close(0_u32.into(), b"done");
            Ok((replies, hints))
        };
        tokio::time::timeout(GROUP_DIAL_BUDGET, exchange)
            .await
            .map_err(|_| timed_out("group exchange"))?
    }
}

async fn exchange_line(connection: &Connection, line: &GroupLine) -> io::Result<GroupLine> {
    let (mut send, recv) = connection.open_bi().await.map_err(io::Error::other)?;
    wire::finish_line(&mut send, line).await?;
    let mut reader = wire::reader(recv);
    wire::read_control_within::<GroupLine>(&mut reader, MAX_GROUP_LINE).await
}

pub(super) async fn group_sync_loop(
    shared: std::sync::Weak<Shared>,
    network: std::sync::Weak<Network>,
    wake: Arc<tokio::sync::Notify>,
) {
    loop {
        tokio::select! {
            () = wake.notified() => {}
            () = tokio::time::sleep(GROUP_SYNC_INTERVAL) => {}
        }
        let (Some(shared), Some(network)) = (shared.upgrade(), network.upgrade()) else {
            return;
        };
        shared.refresh_this_machine();
        let (done, rounds) = async_channel::bounded::<()>(1);
        for peer in shared.peers() {
            let (round, done) = (
                shared.clone().sync_with(network.clone(), peer),
                done.clone(),
            );
            network.tasks.spawn(async move {
                round.await;
                drop(done);
            });
        }
        drop((shared, network, done));
        let _ = rounds.recv().await;
    }
}
