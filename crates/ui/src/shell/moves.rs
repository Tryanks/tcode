use super::*;
use crate::panes::MovedAway;
use crate::store::{HostKey, ThreadKey};
use crate::toast::{ToastAction, ToastKind};
use tcode_protocol::{EndedProjectMove, MoveOutcome, ProtocolError};

pub(super) struct PendingMoved {
    thread: ThreadKey,
    position: Option<u64>,
    pane: Option<WeakEntity<ThreadPanel>>,
    moved: bool,
    asked: bool,
    fallbacks: Option<Vec<String>>,
}

pub(super) struct PendingDraft {
    host: HostKey,
    project_id: String,
}

pub(crate) struct MachineThread {
    pub machine: String,
    pub thread_id: String,
    pub position: Option<u64>,
    pub moved: bool,
    pub fallbacks: Option<Vec<String>>,
}

impl AppShell {
    fn machine_host(&self, machine: &str, cx: &mut Context<Self>) -> Option<HostKey> {
        if let Some(host) = crate::machines::machine(machine, cx)
            .store
            .map(|store| store.read(cx).host_key())
            .filter(|host| self.link_of(host).is_some())
        {
            return Some(host);
        }
        let stores: Vec<_> = self
            .links
            .iter()
            .map(|link| (link.key(), link.store.clone()))
            .collect();
        stores.into_iter().find_map(|(host, store)| {
            let found = match &host {
                HostKey::Remote(id) => id == machine,
                HostKey::Local => crate::machines::group_machines(&store, cx)
                    .iter()
                    .any(|known| known.this_machine && known.id == machine),
            };
            found.then_some(host)
        })
    }

    pub(super) fn present_project_move_ended(
        &mut self,
        store: &Entity<WorkspaceStore>,
        ended: &EndedProjectMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if store.read(cx).project_move_watched(&ended.project_id) {
            return;
        }
        let machine =
            crate::machines::machine_in_groups(std::slice::from_ref(store), &ended.machine, cx)
                .name;
        let id = self.take_toast_id();
        if matches!(ended.outcome, MoveOutcome::Cancelled { .. }) {
            self.show_toast(
                id,
                ToastKind::Info,
                (
                    tr_s!(
                        "machines.move.cancelled",
                        project = ended.project_name.clone()
                    ),
                    None,
                    None,
                ),
                None,
                window,
                cx,
            );
            return;
        }
        let action = self.machine_host(&ended.machine, cx).map(|host| {
            let shell = cx.entity().downgrade();
            let threads = ended.thread_ids.clone();
            ToastAction {
                label: tr!("machines.move.open").into(),
                handler: Rc::new(move |_, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.open_moved_project(&host, &threads, cx)
                    });
                }),
            }
        });
        self.show_toast(
            id,
            ToastKind::Success,
            (
                tr_s!(
                    "machines.move.moved",
                    project = ended.project_name.clone(),
                    machine = machine
                ),
                None,
                None,
            ),
            action,
            window,
            cx,
        );
    }

    fn open_moved_project(&mut self, host: &HostKey, threads: &[String], cx: &mut Context<Self>) {
        self.show_host_section(host, cx);
        let Some(store) = self.link_of(host).map(|link| link.store.clone()) else {
            return;
        };
        let latest = store
            .read(cx)
            .sidebar_sessions()
            .iter()
            .find(|meta| threads.contains(&meta.id))
            .map(|meta| meta.id.clone());
        if let Some(latest) = latest {
            store.update(cx, |store, cx| store.show_thread(latest, cx));
        }
    }

    pub(super) fn pane_thread_moved(
        &mut self,
        pane: &Entity<ThreadPanel>,
        session_id: &str,
        machine: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_machine_thread(
            MachineThread {
                machine,
                thread_id: session_id.to_owned(),
                position: None,
                moved: true,
                fallbacks: None,
            },
            Some(pane.clone()),
            window,
            cx,
        );
    }

    pub(super) fn pane_draft_moved(
        &mut self,
        pane: &Entity<ThreadPanel>,
        machine: String,
        project: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stores: Vec<_> = self.links.iter().map(|link| link.store.clone()).collect();
        let name = crate::machines::machine_in_groups(&stores, &machine, cx).name;
        let label = tr_s!("machines.move.open_machine", machine = name.clone());
        let shell = cx.entity().downgrade();
        let opens =
            self.machine_host(&machine, cx).is_some() || self.saved_machine(&machine).is_some();
        let open = opens.then(|| {
            let open: crate::panes::OpenMachine = Rc::new(move |window, cx| {
                let (machine, project) = (machine.clone(), project.clone());
                let _ = shell.update(cx, |shell, cx| {
                    shell.open_project_moved_to(machine, project, window, cx)
                });
            });
            (label, open)
        });
        pane.update(cx, |pane, cx| {
            pane.show_moved_away(
                MovedAway {
                    machine: name,
                    open,
                    project: true,
                },
                cx,
            )
        });
    }

    fn saved_machine(&self, machine: &str) -> Option<tcode_client::pairing::PairedHost> {
        self.client
            .load_hosts()
            .unwrap_or_default()
            .into_iter()
            .find(|saved| saved.host_id == machine && saved.space_id.is_none())
    }

    fn machine_opener(
        &mut self,
        machine: &str,
        cx: &mut Context<Self>,
    ) -> (String, Option<(String, crate::panes::OpenMachine)>) {
        let stores: Vec<_> = self.links.iter().map(|link| link.store.clone()).collect();
        let name = crate::machines::machine_in_groups(&stores, machine, cx).name;
        let label = tr_s!("machines.move.open_machine", machine = name.clone());
        let shell = cx.entity().downgrade();
        if let Some(host) = self.machine_host(machine, cx) {
            let open: crate::panes::OpenMachine = Rc::new(move |_, cx| {
                let _ = shell.update(cx, |shell, cx| shell.show_host_section(&host, cx));
            });
            return (name, Some((label, open)));
        }
        let open = self.saved_machine(machine).map(|saved| {
            let open: crate::panes::OpenMachine = Rc::new(move |window, cx| {
                let saved = saved.clone();
                let _ = shell.update(cx, |shell, cx| shell.open_paired(saved, window, cx));
            });
            (label, open)
        });
        (name, open)
    }

    pub(super) fn find_moved_thread(
        &mut self,
        store: &Entity<WorkspaceStore>,
        thread_id: String,
        position: Option<u64>,
        unplaced: impl FnOnce(&mut Self, Option<ProtocolError>, &mut Window, &mut Context<Self>)
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = store.update(cx, |store, cx| store.moved_thread(thread_id.clone(), cx));
        cx.spawn_in_then(
            window,
            answer,
            move |shell, answer, window, cx| match answer {
                Ok(Some(machine)) => shell.follow_machine_thread(
                    MachineThread {
                        machine,
                        thread_id,
                        position,
                        moved: true,
                        fallbacks: None,
                    },
                    None,
                    window,
                    cx,
                ),
                Ok(None) => unplaced(shell, None, window, cx),
                Err(error) => unplaced(shell, Some(error), window, cx),
            },
        );
    }

    pub(super) fn follow_machine_thread(
        &mut self,
        target: MachineThread,
        pane: Option<Entity<ThreadPanel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::machines::invisible(&target.machine, cx) {
            let stores: Vec<_> = self.links.iter().map(|link| link.store.clone()).collect();
            let name = crate::machines::machine_in_groups(&stores, &target.machine, cx).name;
            window.push_notification(
                Notification::info(crate::machines::invisible_note(&name))
                    .id::<crate::machines::InvisibleMachine>(),
                cx,
            );
            return;
        }
        let opened = match self.machine_host(&target.machine, cx) {
            Some(host) => Some(host),
            None if !target.moved => self.saved_machine(&target.machine).map(|saved| {
                let host = HostKey::Remote(saved.host_id.clone());
                self.open_paired(saved, window, cx);
                host
            }),
            None => None,
        };
        if let Some(host) = opened {
            let mut pending = PendingMoved {
                thread: ThreadKey {
                    host,
                    session_id: target.thread_id,
                },
                position: target.position,
                pane: pane.map(|pane| pane.downgrade()),
                moved: target.moved,
                asked: false,
                fallbacks: target.fallbacks,
            };
            let waiting = self
                .pending_moved
                .iter()
                .any(|waiting| waiting.thread == pending.thread);
            if !waiting && !self.show_pending_moved(&mut pending, window, cx) {
                self.pending_moved.push(pending);
            }
            return;
        }
        let (machine, open) = self.machine_opener(&target.machine, cx);
        let pane = pane.or_else(|| {
            let current = self.column.as_ref()?.current_pane.clone();
            let live = current.read(cx).session_id().is_some_and(|session_id| {
                current.read(cx).store().read(cx).is_thread_open(session_id)
            });
            (!live).then_some(current)
        });
        match pane {
            Some(pane) => pane.update(cx, |pane, cx| {
                pane.show_moved_away(
                    MovedAway {
                        machine,
                        open,
                        project: false,
                    },
                    cx,
                )
            }),
            None => {
                let text = tr_s!("machines.move.thread_moved", machine = machine);
                let mut note = Notification::info(text);
                if let Some((label, open)) = open {
                    note = note.action(move |_, _, _| {
                        let open = open.clone();
                        crate::widgets::button::Button::new("moved-away-notice-open")
                            .label(label.clone())
                            .on_click(move |_, window, cx| open(window, cx))
                    });
                }
                window.push_notification(note, cx);
            }
        }
    }

    fn show_pending_moved(
        &mut self,
        pending: &mut PendingMoved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(store) = self
            .link_of(&pending.thread.host)
            .map(|link| link.store.clone())
        else {
            return true;
        };
        if store
            .read(cx)
            .thread_meta(&pending.thread.session_id)
            .is_none()
        {
            if !pending.asked && store.read(cx).index_hydrated() {
                pending.asked = true;
                self.ask_for_pending_moved(&store, pending.thread.clone(), window, cx);
            }
            return false;
        }
        let pane = pending.pane.as_ref().and_then(WeakEntity::upgrade);
        match (pane, pending.position) {
            (Some(pane), None) => self.show_in_pane(&pane, &pending.thread, false, window, cx),
            (_, position) => {
                let id = pending.thread.session_id.clone();
                store.update(cx, |store, cx| match position {
                    Some(position) => store.show_thread_at_position(id, position, cx),
                    None => store.show_thread(id, cx),
                });
            }
        }
        true
    }

    pub(super) fn reconcile_pending_moved(
        &mut self,
        host: &HostKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .pending_moved
            .iter()
            .any(|pending| pending.thread.host == *host)
        {
            return;
        }
        let pending = std::mem::take(&mut self.pending_moved);
        for mut waiting in pending {
            if waiting.thread.host != *host || !self.show_pending_moved(&mut waiting, window, cx) {
                self.pending_moved.push(waiting);
            }
        }
    }

    fn ask_for_pending_moved(
        &mut self,
        store: &Entity<WorkspaceStore>,
        thread: ThreadKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = store.update(cx, |store, cx| {
            store.find_thread(thread.session_id.clone(), cx)
        });
        let store = store.clone();
        cx.spawn_in_then(window, found, move |shell, found, window, cx| {
            let error = match found {
                Ok(true) => return shell.reconcile_pending_moved(&thread.host, window, cx),
                Ok(false) => None,
                Err(error) => Some(error),
            };
            let Some(at) = shell
                .pending_moved
                .iter()
                .position(|pending| pending.thread == thread)
            else {
                return;
            };
            if shell.pending_moved[at].moved && error.is_none() {
                return;
            }
            let pending = shell.pending_moved.remove(at);
            if error.is_some() {
                return anchor_missing(error, window, cx);
            }
            let fallbacks = pending.fallbacks.unwrap_or_else(|| {
                let here = crate::address::machine_of(&store, cx);
                let mut machines = store.read(cx).machines_lived_on();
                machines.retain(|machine| Some(machine) != here.as_ref());
                machines
            });
            let position = pending.position;
            shell.find_moved_thread(
                &store,
                thread.session_id.clone(),
                position,
                move |shell, error, window, cx| {
                    let mut fallbacks = fallbacks.into_iter();
                    match (error, fallbacks.next()) {
                        (None, Some(machine)) => shell.follow_machine_thread(
                            MachineThread {
                                machine,
                                thread_id: thread.session_id,
                                position,
                                moved: false,
                                fallbacks: Some(fallbacks.collect()),
                            },
                            None,
                            window,
                            cx,
                        ),
                        (error, _) => anchor_missing(error, window, cx),
                    }
                },
                window,
                cx,
            );
        });
    }

    fn open_project_moved_to(
        &mut self,
        machine: String,
        project_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.machine_host(&machine, cx) else {
            self.open_machine_project(machine, project_id, window, cx);
            return;
        };
        self.pending_drafts.retain(|pending| pending.host != host);
        self.pending_drafts.push(PendingDraft {
            host: host.clone(),
            project_id,
        });
        self.show_host_section(&host, cx);
        self.reconcile_pending_drafts(&host, window, cx);
    }

    pub(super) fn open_machine_project(
        &mut self,
        machine: String,
        project_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::machines::invisible(&machine, cx) {
            let stores: Vec<_> = self.links.iter().map(|link| link.store.clone()).collect();
            let name = crate::machines::machine_in_groups(&stores, &machine, cx).name;
            window.push_notification(
                Notification::info(crate::machines::invisible_note(&name))
                    .id::<crate::machines::InvisibleMachine>(),
                cx,
            );
            return;
        }
        let host = HostKey::Remote(machine.clone());
        let Some(saved) = self.saved_machine(&machine) else {
            return;
        };
        self.pending_drafts.retain(|pending| pending.host != host);
        self.pending_drafts.push(PendingDraft { host, project_id });
        self.open_paired(saved, window, cx);
    }

    pub(super) fn reconcile_pending_drafts(
        &mut self,
        host: &HostKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.link_of(host).map(|link| link.store.clone()) else {
            return;
        };
        if !store.read(cx).index_hydrated() {
            return;
        }
        let Some(at) = self
            .pending_drafts
            .iter()
            .position(|pending| pending.host == *host)
        else {
            return;
        };
        let pending = self.pending_drafts.remove(at);
        let project = store
            .read(cx)
            .mentioned_project(&pending.project_id)
            .map(|project| project.id.clone());
        match project {
            Some(project) => {
                store.update(cx, |store, cx| store.start_draft_in(Some(project), cx));
            }
            None => window
                .push_notification(Notification::warning(tr_s!("mention.project_missing")), cx),
        }
    }

    pub(super) fn on_open_machine_thread_anchor(
        &mut self,
        anchor: &crate::markdown::OpenMachineThreadAnchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_machine_thread(
            MachineThread {
                machine: anchor.machine.clone(),
                thread_id: anchor.thread_id.clone(),
                position: anchor.position,
                moved: false,
                fallbacks: None,
            },
            None,
            window,
            cx,
        );
    }
}

pub(super) fn anchor_missing(
    error: Option<ProtocolError>,
    window: &mut Window,
    cx: &mut Context<AppShell>,
) {
    let text = match error {
        Some(error) => error.message,
        None => tr_s!("control.anchor_missing"),
    };
    window.push_notification(Notification::warning(text), cx);
}
