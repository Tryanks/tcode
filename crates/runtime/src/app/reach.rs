use super::*;

impl ActiveSession {
    pub(super) fn enter_reach(&mut self, reach: Option<Reach>) {
        if reach.is_some() {
            self.turn_reach = reach;
        }
    }
}

impl AppState {
    pub(super) fn turn_reach_of(&self, thread_id: &str) -> Reach {
        if let Some(reach) = self
            .resident(thread_id)
            .and_then(|session| session.turn_reach.clone())
        {
            return reach;
        }
        let Some(meta) = self.current_meta(thread_id) else {
            return Reach::Groups(Vec::new());
        };
        meta.turn_reach.clone().unwrap_or_else(|| {
            let starter = meta
                .started_by
                .as_ref()
                .and_then(|started| started.machine.as_ref())
                .or(meta.remote_parent.as_ref().map(|parent| &parent.machine));
            starter.map_or(Reach::Every, |machine| {
                Reach::Groups(self.groups_shared_with(machine))
            })
        })
    }

    pub(super) fn groups_shared_with(&self, machine: &str) -> Vec<String> {
        let Ok(link) = self.machine_link() else {
            return Vec::new();
        };
        link.standing()
            .groups
            .into_iter()
            .filter(|group| group.machines.iter().any(|member| member == machine))
            .map(|group| group.id)
            .collect()
    }

    pub(super) fn reach_of_peer(&self, peer: &machines::MachinePeer) -> Reach {
        Reach::Groups(match &peer.group {
            Some(group) => vec![group.clone()],
            None => self.groups_shared_with(&peer.id),
        })
    }

    pub(super) fn reaches_machine(&self, reach: &Reach, machine: &str) -> bool {
        match reach {
            Reach::Every => true,
            Reach::Groups(groups) => self
                .groups_shared_with(machine)
                .iter()
                .any(|shared| groups.contains(shared)),
        }
    }
}

pub(super) fn published(meta: &SessionMeta) -> SessionMeta {
    let mut meta = meta.clone();
    meta.each_reach(|reach| *reach = None);
    for watch in &mut meta.remote_watches {
        watch.group = None;
    }
    meta
}
