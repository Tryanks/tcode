use super::*;
use crate::group::SharedInvitation;

pub(super) struct IssuedInvitation {
    pub(super) invitation: Invitation,
    failures: u8,
    number: u64,
}

impl IssuedInvitation {
    fn group(&self) -> Option<&str> {
        self.invitation.invite.group.as_deref()
    }
}

pub(super) struct HeardInvitation {
    url: String,
    by: String,
    number: u64,
    expires_at: Instant,
}

fn remaining(expires_at: Instant) -> Duration {
    expires_at.saturating_duration_since(Instant::now())
}

#[derive(Clone, Copy)]
pub(super) enum Redeems<'a> {
    Any,
    MachineOnly,
    Group(&'a str),
}

impl Redeems<'_> {
    fn covers(self, group: Option<&str>) -> bool {
        match self {
            Self::Any => true,
            Self::MachineOnly => group.is_none(),
            Self::Group(id) => group == Some(id),
        }
    }
}

impl State {
    fn issued(&self, group: Option<&str>) -> Option<&IssuedInvitation> {
        self.issued
            .iter()
            .find(|issued| issued.group() == group && !issued.invitation.remaining().is_zero())
    }

    pub(super) fn issues_for_a_group(&self) -> bool {
        self.issued.iter().any(|issued| issued.group().is_some())
    }

    pub(super) fn needs_endpoint(&self) -> bool {
        !self.identity.roles.invisible
            || !self.identity.groups.is_empty()
            || self.issued(None).is_some()
    }

    pub(super) fn expects_visitors(&self) -> bool {
        !self.identity.roles.invisible
            || !self.issued.is_empty()
            || self
                .identity
                .groups
                .iter()
                .any(|group| !self.identity.roles_towards(group).invisible)
    }

    pub(super) fn invitation(
        &self,
        group: Option<&str>,
        addr: &EndpointAddrSnapshot,
    ) -> Option<Invitation> {
        let issued = &self.issued(group)?.invitation;
        Some(Invitation {
            invite: PairInvite {
                relay: addr.relay.clone(),
                port: addr.port,
                ..issued.invite.clone()
            },
            expires_at: issued.expires_at,
        })
    }

    pub(super) fn group_invitation(
        &self,
        group: &str,
        addr: &EndpointAddrSnapshot,
    ) -> Option<GroupInvitation> {
        if let Some(invitation) = self.invitation(Some(group), addr) {
            return Some(GroupInvitation {
                url: invitation.url(),
                expires_in_secs: invitation.remaining().as_secs(),
                by: addr.id.clone(),
            });
        }
        let heard = self.heard.get(group)?;
        let left = remaining(heard.expires_at);
        (!left.is_zero()).then(|| GroupInvitation {
            url: heard.url.clone(),
            expires_in_secs: left.as_secs(),
            by: heard.by.clone(),
        })
    }

    pub(super) fn shared_invitation(
        &self,
        group: &str,
        addr: &EndpointAddrSnapshot,
    ) -> Option<SharedInvitation> {
        let number = self.issued(Some(group))?.number;
        let invitation = self.invitation(Some(group), addr)?;
        Some(SharedInvitation {
            url: invitation.url(),
            expires_in_secs: invitation.remaining().as_secs(),
            by: addr.id.clone(),
            number,
        })
    }

    fn drop_issued(&mut self, gone: impl Fn(&IssuedInvitation) -> bool) -> Vec<Option<String>> {
        let mut dropped = Vec::new();
        self.issued.retain(|issued| {
            let gone = gone(issued);
            if gone {
                dropped.push(issued.group().map(str::to_owned));
            }
            !gone
        });
        dropped
    }
}

impl Shared {
    pub(super) fn mint(&self, group: Option<&str>) -> Invitation {
        let mut random = [0_u8; tcode_client::pairing::SECRET_BYTES];
        getrandom::fill(&mut random).expect("the OS random source is available");
        let addr = self.snapshot();
        let invitation = Invitation {
            invite: PairInvite {
                host_id: addr.id,
                secret: encode_secret(&random),
                space: None,
                group: group.map(str::to_owned),
                peer: group.is_none(),
                traverse: self.invite_traverse(),
                relay: addr.relay,
                port: addr.port,
            },
            expires_at: Instant::now() + INVITATION_LIFETIME,
        };
        let mut state = self.state.lock().unwrap();
        state.drop_issued(|issued| issued.group() == group);
        if let Some(group) = group {
            state.heard.remove(group);
        }
        let number = group.map_or(0, |group| {
            let number = state.numbers.entry(group.to_owned()).or_default();
            *number += 1;
            *number
        });
        state.issued.push(IssuedInvitation {
            invitation: invitation.clone(),
            failures: 0,
            number,
        });
        self.expire_at(invitation.expires_at);
        self.invitations_changed(&state, [group.map(str::to_owned)]);
        invitation
    }

    fn expire_at(&self, expires_at: Instant) {
        let shared = self.this.clone();
        self.tasks.spawn(async move {
            tokio::time::sleep_until((expires_at + Duration::from_millis(10)).into()).await;
            if let Some(shared) = shared.upgrade() {
                shared.expire();
            }
        });
    }

    fn expire(&self) {
        let mut state = self.state.lock().unwrap();
        let dropped = state.drop_issued(|issued| issued.invitation.remaining().is_zero());
        let heard = state.heard.len();
        state
            .heard
            .retain(|_, heard| !remaining(heard.expires_at).is_zero());
        if state.heard.len() != heard {
            self.hosting_changed.notify_one();
        }
        self.invitations_changed(&state, dropped);
    }

    fn invitations_changed(
        &self,
        state: &State,
        changed: impl IntoIterator<Item = Option<String>>,
    ) {
        for group in changed {
            if group.is_none() {
                self.listeners
                    .send(&state.invitation(None, &self.snapshot()));
            } else {
                self.group_wake.notify_one();
            }
            self.hosting_changed.notify_one();
            self.settle_wake.notify_one();
        }
    }

    pub(super) fn revoke_invitation(&self, group: Option<&str>) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        let dropped = state.drop_issued(|issued| issued.group() == group);
        if dropped.is_empty()
            && let Some(group) = group
            && let Some(heard) = state.heard.get(group)
        {
            let issuer = state
                .identity
                .group(group)
                .and_then(|group| group.state.machine(&heard.by))
                .map_or_else(
                    || heard.by.clone(),
                    |machine| machine.label_text().unwrap_or_else(|| machine.name.clone()),
                );
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("this invitation was made on «{issuer}»; revoke it there"),
            ));
        }
        self.invitations_changed(&state, dropped);
        Ok(())
    }

    pub(super) fn redeem(
        &self,
        state: &mut State,
        secret: &str,
        redeems: Redeems,
    ) -> Option<Option<String>> {
        let found = state.issued.iter().position(|issued| {
            redeems.covers(issued.group())
                && !issued.invitation.remaining().is_zero()
                && constant_time_eq(
                    issued.invitation.invite.secret.as_bytes(),
                    secret.as_bytes(),
                )
        });
        if let Some(index) = found {
            let group = state.issued.remove(index).invitation.invite.group;
            self.invitations_changed(state, [group.clone()]);
            return Some(group);
        }
        for issued in &mut state.issued {
            if redeems.covers(issued.invitation.invite.group.as_deref()) {
                issued.failures += 1;
            }
        }
        let dropped = state.drop_issued(|issued| issued.failures >= MAX_PAIRING_FAILURES);
        self.invitations_changed(state, dropped);
        None
    }

    pub(super) fn hear_invitation(
        &self,
        state: &mut State,
        peer: &str,
        group: &str,
        invitation: Option<SharedInvitation>,
    ) {
        let heard = state.heard.get(group);
        let Some(theirs) = invitation.filter(|invitation| {
            invitation.by == peer
                && invitation.expires_in_secs > 0
                && parse_pair_url(&invitation.url).is_some_and(|invite| {
                    invite.host_id == peer && invite.group.as_deref() == Some(group)
                })
        }) else {
            if heard.is_some_and(|heard| heard.by == peer) {
                state.heard.remove(group);
                self.hosting_changed.notify_one();
            }
            return;
        };
        let known = state
            .issued(Some(group))
            .map(|issued| (issued.number, self.id.as_str()))
            .into_iter()
            .chain(
                heard
                    .filter(|heard| heard.by != peer)
                    .map(|heard| (heard.number, heard.by.as_str())),
            )
            .max();
        if known.is_some_and(|known| known > (theirs.number, peer)) {
            return;
        }
        let lifetime = Duration::from_secs(theirs.expires_in_secs).min(INVITATION_LIFETIME);
        let expires_at = Instant::now() + lifetime;
        let changed = heard.is_none_or(|heard| heard.url != theirs.url);
        let number = state.numbers.entry(group.to_owned()).or_default();
        *number = (*number).max(theirs.number);
        state.heard.insert(
            group.to_owned(),
            HeardInvitation {
                url: theirs.url,
                by: theirs.by,
                number: theirs.number,
                expires_at,
            },
        );
        if changed {
            self.expire_at(expires_at);
            self.hosting_changed.notify_one();
        }
        let dropped = state.drop_issued(|issued| issued.group() == Some(group));
        self.invitations_changed(state, dropped);
    }

    pub(super) fn forget_invitations(&self, state: &mut State) {
        let State {
            identity,
            issued,
            heard,
            numbers,
            ..
        } = state;
        let known = |group: &str| identity.group(group).is_some();
        issued.retain(|issued| issued.group().is_none_or(known));
        heard.retain(|group, heard| {
            identity
                .group(group)
                .is_some_and(|group| group.state.is_member_machine(&heard.by))
        });
        numbers.retain(|group, _| known(group));
    }
}
