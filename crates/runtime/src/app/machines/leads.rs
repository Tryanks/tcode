use tcode_core::control::{Owed, OwedItem, RemoteChildState, RemoteParent, RemoteWatch, TurnRef};
use tcode_core::settlement::AgentReport;
use tcode_protocol::MachineRequest;

use super::owed::{Heard, heard};
use crate::app::*;

pub(super) fn report_key(child_id: &str, report: &str) -> String {
    format!("report:{child_id}:{report}")
}

impl AppState {
    pub(super) fn latest_turn(&self, thread: &str) -> Option<TurnRef> {
        let turns = &self.resident(thread)?.timeline.turns;
        let index = turns.len().checked_sub(1)?;
        Some(TurnRef {
            index: index as u64,
            started_at: turns[index].start_ts,
        })
    }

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
        self.call_machine(
            &parent.machine,
            None,
            Some(key.clone()),
            request,
            false,
            cx,
            move |state, answer, cx| match heard(&answer) {
                Heard::Taken | Heard::Lapsed(_) => {
                    state.machine_work.queued_there.insert(key);
                    state.report_queued_there(&child_id, &report);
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
        let machines = link.machines(false, None);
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
            None,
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

    pub(in crate::app) fn tell_lead_turn_started(&mut self, child: &str, cx: &mut HostCx) {
        let Some(meta) = self.current_meta(child) else {
            return;
        };
        let Some(parent) = meta.remote_parent.clone() else {
            return;
        };
        let turn = self.latest_turn(child);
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
            turn: turn.clone(),
        };
        let child = child.to_owned();
        self.call_machine(
            &parent.machine,
            None,
            Some(format!("turn:{child}")),
            request,
            false,
            cx,
            move |state, answer, cx| {
                match heard(&answer) {
                    Heard::Moved(machine) => state.thread_moved(&parent.thread_id, &machine, cx),
                    Heard::Ended | Heard::Removed => return,
                    _ => {}
                }
                if state.latest_turn(&child) != turn {
                    state.tell_lead_turn_started(&child, cx);
                }
            },
        );
    }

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
                request_id: child.started_by.as_ref().map(|by| by.request_id.clone()),
            },
            reach: None,
        };
        self.owe(owed, cx, None);
    }

    pub(super) fn report_queued_there(&mut self, child: &str, report: &str) {
        let sent = self
            .machine_work
            .reports_sent
            .entry(child.to_owned())
            .or_default();
        if !sent.iter().any(|held| held == report) {
            sent.push(report.to_owned());
        }
    }

    pub(super) fn report_sent_first(&self, child: &str) -> Option<String> {
        self.machine_work.reports_sent.get(child)?.first().cloned()
    }

    pub(super) fn report_acknowledged(
        &mut self,
        child: &str,
        report: Option<String>,
    ) -> Option<String> {
        let sent = self.machine_work.reports_sent.get_mut(child);
        let taken = match (report, sent) {
            (Some(report), Some(sent)) => {
                sent.retain(|held| *held != report);
                Some(report)
            }
            (Some(report), None) => Some(report),
            (None, Some(sent)) if !sent.is_empty() => Some(sent.remove(0)),
            (None, _) => None,
        };
        if self
            .machine_work
            .reports_sent
            .get(child)
            .is_some_and(Vec::is_empty)
        {
            self.machine_work.reports_sent.remove(child);
        }
        taken
    }

    pub(in crate::app) fn owe_report_held_by(
        &mut self,
        child_id: &str,
        displaced: bool,
        cx: &mut HostCx,
    ) {
        let Some(meta) = self.find_meta(child_id) else {
            return;
        };
        let (Some(parent), Some(expectation)) =
            (meta.remote_parent.clone(), meta.expectation.as_ref())
        else {
            return;
        };
        let (Some(text), Some(report)) = (
            expectation.undelivered.clone(),
            expectation.undelivered_id.clone(),
        ) else {
            return;
        };
        let state = (!displaced).then_some(match expectation.state {
            AgentReport::Failed => RemoteChildState::Failed,
            _ => RemoteChildState::Reported,
        });
        let owed = Owed {
            id: report_key(child_id, &report),
            machine: parent.machine,
            to_thread: parent.thread_id,
            from_thread: child_id.to_owned(),
            item: OwedItem::Report {
                text,
                report,
                title: meta.title.clone(),
                state,
                turn: self.latest_turn(child_id),
                request_id: meta.started_by.as_ref().map(|by| by.request_id.clone()),
            },
            reach: None,
        };
        self.owe(owed, cx, None);
    }

    pub(in crate::app) fn remote_threads_deleted(&mut self, ids: &[String], cx: &mut HostCx) {
        for id in ids {
            if self.moves.moved_threads.contains_key(id) {
                continue;
            }
            self.owe_report_held_by(id, false, cx);
            let Some(meta) = self.find_meta(id) else {
                continue;
            };
            for watch in &meta.remote_watches {
                let text = watch.fired.clone().unwrap_or_default();
                self.owe_watch_firing(&meta, watch, text, cx);
            }
        }
    }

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
                    request_id: child.started_by.as_ref().map(|by| by.request_id.clone()),
                },
                reach: None,
            };
            self.owe(owed, cx, None);
        }
    }

    pub(in crate::app) fn owe_watch_firing(
        &mut self,
        target: &SessionMeta,
        watch: &RemoteWatch,
        text: String,
        cx: &mut HostCx,
    ) {
        let title = if text.is_empty() {
            String::new()
        } else {
            target.title.clone()
        };
        let owed = Owed {
            id: format!(
                "watch:{}:{}:{}:{}",
                target.id, watch.machine, watch.thread_id, watch.id
            ),
            machine: watch.machine.clone(),
            to_thread: watch.thread_id.clone(),
            from_thread: target.id.clone(),
            item: OwedItem::Watch {
                watch: watch.id.clone(),
                title,
                text,
            },
            reach: None,
        };
        self.owe(owed, cx, None);
    }

    pub(crate) fn end_remote_watches(
        &mut self,
        keep: impl Fn(&SessionMeta, &RemoteWatch) -> bool,
        cx: &mut HostCx,
    ) {
        let ended: Vec<(SessionMeta, Vec<RemoteWatch>)> = self
            .sessions
            .iter()
            .filter_map(|meta| {
                let ending: Vec<RemoteWatch> = meta
                    .remote_watches
                    .iter()
                    .filter(|watch| !keep(meta, watch))
                    .cloned()
                    .collect();
                (!ending.is_empty()).then(|| (meta.clone(), ending))
            })
            .collect();
        for (meta, ending) in ended {
            self.change_meta(&meta.id, cx, |meta| {
                meta.remote_watches.retain(|watch| !ending.contains(watch));
            });
            for watch in &ending {
                let text = watch.fired.clone().unwrap_or_default();
                self.owe_watch_firing(&meta, watch, text, cx);
            }
        }
    }
}
