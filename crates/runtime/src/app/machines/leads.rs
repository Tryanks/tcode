use tcode_core::control::{Owed, OwedItem, RemoteChildState, RemoteParent, RemoteWatch, TurnRef};
use tcode_core::settlement::AgentReport;
use tcode_protocol::MachineRequest;

use super::owed::{Heard, heard};
use crate::app::*;

pub(super) fn report_key(child_id: &str, report: &str) -> String {
    format!("report:{child_id}:{report}")
}

impl AppState {
    /// The thread's latest turn, as its lead binds a late operation to it.
    pub(super) fn latest_turn(&self, thread: &str) -> Option<TurnRef> {
        let turns = &self.resident(thread)?.timeline.turns;
        let index = turns.len().checked_sub(1)?;
        Some(TurnRef {
            index: index as u64,
            started_at: turns[index].start_ts,
        })
    }

    /// The thread's lead on another machine said it no longer waits on this thread: it is an
    /// ordinary thread here from now on.
    pub(super) fn lead_relation_ended(&mut self, child: &str, cx: &mut HostCx) {
        self.change_meta(child, cx, |meta| {
            meta.remote_parent = None;
            meta.expectation = None;
        });
    }

    pub(in crate::app) fn send_report_to_lead(&mut self, child_id: &str, cx: &mut HostCx) {
        let Some(meta) = self.find_meta(child_id) else {
            return;
        };
        let Some(parent) = meta.remote_parent.clone() else {
            return;
        };
        let Some(expectation) = meta.expectation.as_ref() else {
            return;
        };
        let (Some(text), Some(report)) = (
            expectation.undelivered.clone(),
            expectation.undelivered_id.clone(),
        ) else {
            return;
        };
        let state = match expectation.state {
            AgentReport::Failed => RemoteChildState::Failed,
            _ => RemoteChildState::Reported,
        };
        let key = report_key(child_id, &report);
        let request = MachineRequest::Callback {
            thread_id: parent.thread_id.clone(),
            from_thread_id: child_id.to_owned(),
            from_title: meta.title.clone(),
            text,
            report: Some(report.clone()),
            state: Some(state),
            watch: None,
            id: Some(report.clone()),
            request_id: meta.started_by.as_ref().map(|by| by.request_id.clone()),
            asks: None,
            turn: self.latest_turn(child_id),
        };
        let child_id = child_id.to_owned();
        self.machine_work
            .reports_sent
            .insert(child_id.clone(), report.clone());
        self.call_machine(
            &parent.machine,
            Some(key.clone()),
            request,
            false,
            cx,
            move |state, answer, cx| match heard(&answer) {
                Heard::Taken | Heard::Lapsed(_) => {
                    state.machine_work.queued_there.insert(key);
                }
                Heard::Ended => state.lead_relation_ended(&child_id, cx),
                Heard::Moved(machine) => state.thread_moved(&parent.thread_id, &machine, cx),
                Heard::Removed | Heard::Older | Heard::Kept(_) => {}
            },
        );
    }

    pub(super) fn send_reports_to_leads(&mut self, machine: Option<&str>, cx: &mut HostCx) {
        let due: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.remote_parent
                    .as_ref()
                    .is_some_and(|parent| machine.is_none_or(|machine| parent.machine == machine))
            })
            .filter(|meta| {
                meta.expectation.as_ref().is_some_and(|expectation| {
                    expectation.undelivered.is_some()
                        && expectation.undelivered_id.as_ref().is_some_and(|report| {
                            !self
                                .machine_work
                                .queued_there
                                .contains(&report_key(&meta.id, report))
                        })
                })
            })
            .map(|meta| meta.id.clone())
            .collect();
        for child in due {
            self.send_report_to_lead(&child, cx);
        }
    }

    pub(in crate::app) fn send_interruptions_to_leads(
        &mut self,
        machine: Option<&str>,
        cx: &mut HostCx,
    ) {
        let due: Vec<(SessionMeta, RemoteParent)> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.archived_at.is_none()
                    && meta
                        .expectation
                        .as_ref()
                        .is_some_and(|expectation| expectation.state.pending())
                    && meta.cut_off.is_some()
                        != self.machine_work.interrupted_there.contains(&meta.id)
            })
            .filter_map(|meta| Some((meta.clone(), meta.remote_parent.clone()?)))
            .filter(|(_, parent)| machine.is_none_or(|machine| parent.machine == machine))
            .collect();
        let (false, Ok(link)) = (due.is_empty(), self.machine_link()) else {
            return;
        };
        let machines = link.machines(false);
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let Ok(machines) = machines.await else {
                return;
            };
            let reads: HashSet<String> = machines
                .into_iter()
                .filter(|info| {
                    info.this_machine
                        || info
                            .version
                            .as_ref()
                            .is_some_and(tcode_protocol::BuildVersion::takes_cut_off_children)
                })
                .map(|info| info.id)
                .collect();
            host_cx.enqueue(move |state, cx| {
                for (child, parent) in due {
                    if reads.contains(&parent.machine) {
                        state.send_interruption_to_lead(child, parent, cx);
                    }
                }
            });
        });
    }

    fn send_interruption_to_lead(
        &mut self,
        child: SessionMeta,
        parent: RemoteParent,
        cx: &mut HostCx,
    ) {
        let interrupted = child.cut_off.is_some();
        let request = MachineRequest::Callback {
            thread_id: parent.thread_id.clone(),
            from_thread_id: child.id.clone(),
            from_title: child.title,
            text: String::new(),
            report: None,
            state: Some(if interrupted {
                RemoteChildState::Interrupted
            } else {
                RemoteChildState::Running
            }),
            watch: None,
            id: None,
            request_id: child.started_by.as_ref().map(|by| by.request_id.clone()),
            asks: None,
            turn: self.latest_turn(&child.id),
        };
        self.call_machine(
            &parent.machine,
            Some(format!("interrupted:{}", child.id)),
            request,
            false,
            cx,
            move |state, answer, cx| match heard(&answer) {
                Heard::Taken | Heard::Lapsed(_) => {
                    if interrupted {
                        state.machine_work.interrupted_there.insert(child.id);
                    } else {
                        state.machine_work.interrupted_there.remove(&child.id);
                    }
                }
                Heard::Ended => state.lead_relation_ended(&child.id, cx),
                Heard::Moved(machine) => state.thread_moved(&parent.thread_id, &machine, cx),
                Heard::Removed | Heard::Older | Heard::Kept(_) => {}
            },
        );
    }

    /// Tells a subagent's lead on another machine that it began a turn, so that what the lead
    /// asks of it later is bound to that turn.
    pub(in crate::app) fn tell_lead_turn_started(&mut self, child: &str, cx: &mut HostCx) {
        let Some(meta) = self.current_meta(child) else {
            return;
        };
        let Some(parent) = meta.remote_parent.clone() else {
            return;
        };
        let request = MachineRequest::Callback {
            thread_id: parent.thread_id.clone(),
            from_thread_id: child.to_owned(),
            from_title: meta.title.clone(),
            text: String::new(),
            report: None,
            state: None,
            watch: None,
            id: None,
            request_id: meta.started_by.as_ref().map(|by| by.request_id.clone()),
            asks: None,
            turn: self.latest_turn(child),
        };
        self.call_machine(
            &parent.machine,
            Some(format!("turn:{child}")),
            request,
            false,
            cx,
            move |state, answer, cx| {
                if let Heard::Moved(machine) = heard(&answer) {
                    state.thread_moved(&parent.thread_id, &machine, cx);
                }
            },
        );
    }

    /// A subagent's question or approval request, owed to its lead on another machine until
    /// that machine has it.
    pub(in crate::app) fn send_callback_to_lead(
        &mut self,
        child: &SessionMeta,
        parent: &RemoteParent,
        request: &str,
        text: String,
        cx: &mut HostCx,
    ) {
        let owed = Owed {
            id: format!("asks:{}:{request}", child.id),
            machine: parent.machine.clone(),
            to_thread: parent.thread_id.clone(),
            from_thread: child.id.clone(),
            item: OwedItem::Asks {
                text,
                request: request.to_owned(),
                turn: self.latest_turn(&child.id),
            },
        };
        self.owe(owed, cx, None);
    }

    /// Tells the leads on other machines of the threads deleted or archived here that they
    /// stopped. A thread that moved to another machine did not stop.
    pub(in crate::app) fn remote_children_gone<'a>(
        &mut self,
        ids: impl IntoIterator<Item = &'a str>,
        cx: &mut HostCx,
    ) {
        let gone: Vec<(SessionMeta, RemoteParent)> = ids
            .into_iter()
            .filter(|id| !self.moves.moved_threads.contains_key(*id))
            .filter_map(|id| self.find_meta(id))
            .filter(|meta| {
                meta.cancelled_at.is_none()
                    && meta
                        .expectation
                        .as_ref()
                        .is_some_and(|expectation| expectation.state.pending())
            })
            .filter_map(|meta| {
                let parent = meta.remote_parent.clone()?;
                Some((meta, parent))
            })
            .collect();
        for (child, parent) in gone {
            let owed = Owed {
                id: format!("gone:{}", child.id),
                machine: parent.machine.clone(),
                to_thread: parent.thread_id.clone(),
                from_thread: child.id.clone(),
                item: OwedItem::State {
                    state: RemoteChildState::Cancelled,
                    turn: self.latest_turn(&child.id),
                },
            };
            self.owe(owed, cx, None);
        }
    }

    pub(in crate::app) fn send_watch_firings(&mut self, thread: Option<&str>, cx: &mut HostCx) {
        self.send_watch_firings_where(thread, None, cx);
    }

    pub(super) fn send_watch_firings_to(&mut self, machine: Option<&str>, cx: &mut HostCx) {
        self.send_watch_firings_where(None, machine, cx);
    }

    /// Ends the watches other machines' threads hold on threads here that `keep` turns away,
    /// as when this machine lets the group's threads do less: a watch that has not fired yet
    /// ends with a firing that carries no message, so the watching thread stops waiting.
    #[expect(
        dead_code,
        reason = "called when this machine's inbound setting narrows or it becomes invisible"
    )]
    pub(crate) fn end_remote_watches(
        &mut self,
        keep: impl Fn(&SessionMeta, &RemoteWatch) -> bool,
        cx: &mut HostCx,
    ) {
        let ended: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.remote_watches
                    .iter()
                    .any(|watch| watch.fired.is_none() && !keep(meta, watch))
            })
            .map(|meta| meta.id.clone())
            .collect();
        for thread in &ended {
            let Some(meta) = self.find_meta(thread) else {
                continue;
            };
            let ending: Vec<String> = meta
                .remote_watches
                .iter()
                .filter(|watch| watch.fired.is_none() && !keep(&meta, watch))
                .map(|watch| watch.id.clone())
                .collect();
            self.change_meta(thread, cx, |meta| {
                for watch in &mut meta.remote_watches {
                    if ending.contains(&watch.id) && watch.fired.is_none() {
                        watch.fired = Some(String::new());
                    }
                }
            });
            self.send_watch_firings(Some(thread), cx);
        }
    }

    fn send_watch_firings_where(
        &mut self,
        thread: Option<&str>,
        machine: Option<&str>,
        cx: &mut HostCx,
    ) {
        let due: Vec<(String, String, RemoteWatch, String)> = self
            .sessions
            .iter()
            .filter(|meta| thread.is_none_or(|thread| meta.id == thread))
            .flat_map(|meta| {
                meta.remote_watches
                    .iter()
                    .filter(|watch| {
                        watch.fired.is_some()
                            && machine.is_none_or(|machine| watch.machine == machine)
                    })
                    .map(|watch| {
                        (
                            meta.id.clone(),
                            meta.title.clone(),
                            watch.clone(),
                            watch.fired.clone().unwrap_or_default(),
                        )
                    })
            })
            .collect();
        for (target, title, watch, text) in due {
            let key = format!(
                "watch:{target}:{}:{}:{}",
                watch.machine, watch.thread_id, watch.id
            );
            let request = MachineRequest::Callback {
                thread_id: watch.thread_id.clone(),
                from_thread_id: target.clone(),
                from_title: title,
                text,
                report: None,
                state: None,
                watch: Some(watch.id.clone()),
                id: None,
                request_id: None,
                asks: None,
                turn: None,
            };
            self.call_machine(
                &watch.machine.clone(),
                Some(key),
                request,
                false,
                cx,
                move |state, answer, cx| match heard(&answer) {
                    Heard::Taken | Heard::Lapsed(_) | Heard::Ended => {
                        state.change_meta(&target, cx, |meta| {
                            meta.remote_watches.retain(|kept| {
                                !(kept.id == watch.id
                                    && kept.thread_id == watch.thread_id
                                    && kept.fired.is_some())
                            });
                        });
                    }
                    Heard::Moved(machine) => state.thread_moved(&watch.thread_id, &machine, cx),
                    Heard::Removed | Heard::Older | Heard::Kept(_) => {}
                },
            );
        }
    }
}
