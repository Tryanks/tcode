use tcode_client::machines::{MACHINE_REMOVED, NOT_MEMBER, RELATION_ENDED};
use tcode_core::control::{Owed, OwedItem, OwedOp, RemoteChildOp, RemoteChildState, TurnRef};
use tcode_protocol::{MachineCaller, MachineRequest, MachineResponse};
use tcode_services::store::Mutation;

use super::MachinePeer;
use crate::app::store_write::StoreWrite;
use crate::app::*;

pub(super) const REFUSED: &str = "refused";

pub(super) enum Heard {
    Taken,
    Lapsed(Option<String>),
    Ended,
    Moved(String),
    Removed,
    Older,
    Kept(ProtocolError),
}

pub(super) fn heard(answer: &Result<MachineResponse, ProtocolError>) -> Heard {
    match answer {
        Ok(MachineResponse::Lapsed) => Heard::Lapsed(None),
        Ok(MachineResponse::Moved { machine }) => Heard::Moved(machine.clone()),
        Ok(MachineResponse::Control(value)) => match value["results"][0]["outcome"].as_str() {
            None | Some("applied") => Heard::Taken,
            Some(_) => Heard::Lapsed(value["results"][0]["reason"].as_str().map(str::to_owned)),
        },
        Ok(_) => Heard::Taken,
        Err(error) => match error.code.as_str() {
            MACHINE_REMOVED => Heard::Removed,
            RELATION_ENDED => Heard::Ended,
            "decode_error" => Heard::Older,
            _ => Heard::Kept(error.clone()),
        },
    }
}

pub(in crate::app) enum Delivery {
    Applied,
    Lapsed(Option<String>),
    Queued(ProtocolError),
    Refused(String),
}

pub(super) type Delivered = Box<dyn FnOnce(&mut AppState, Delivery, &mut HostCx) + Send>;

fn op_kind(op: &OwedOp) -> Option<RemoteChildOp> {
    match op {
        OwedOp::Interrupt { .. } => Some(RemoteChildOp::Interrupt),
        OwedOp::Cancel { .. } => Some(RemoteChildOp::Cancel),
        OwedOp::Settle { .. } => Some(RemoteChildOp::Settle),
        OwedOp::Answer { .. } => None,
    }
}

fn older_form(owed: &Owed, caller: MachineCaller) -> Option<MachineRequest> {
    let OwedItem::Op { op } = &owed.item else {
        return None;
    };
    let thread = &owed.to_thread;
    let (tool, args) = match op {
        OwedOp::Interrupt { .. } => return None,
        OwedOp::Cancel { .. } => (
            "control_thread",
            serde_json::json!({ "changes": [{ "thread_id": thread, "op": "cancel" }] }),
        ),
        OwedOp::Settle { .. } => (
            "update_threads",
            serde_json::json!({ "changes": [{ "thread_id": thread, "op": "settle" }] }),
        ),
        OwedOp::Answer { approval, args } => (
            if *approval {
                "respond_approval"
            } else {
                "respond_input"
            },
            args.clone(),
        ),
    };
    Some(MachineRequest::Control {
        caller,
        tool: tool.into(),
        args,
    })
}

impl AppState {
    pub(super) fn load_owed(&mut self, cx: &mut HostCx) {
        if self.machine_work.owed_loaded {
            return;
        }
        let bodies = match self.store.owed() {
            Ok(bodies) => bodies,
            Err(error) => {
                log::warn!("what this machine owes other machines is unreadable: {error}");
                return;
            }
        };
        self.machine_work.owed_loaded = true;
        for body in bodies {
            match serde_json::from_slice::<Owed>(&body) {
                Ok(owed) => {
                    self.machine_work
                        .owed
                        .entry(owed.id.clone())
                        .or_insert(owed);
                }
                Err(error) => log::warn!("an owed reply this build cannot read: {error}"),
            }
        }
        self.forget_unbound_ops(cx);
        self.end_remote_watches(|_, watch| watch.fired.is_none(), cx);
    }

    fn forget_unbound_ops(&mut self, cx: &mut HostCx) {
        let owed: HashSet<(String, String)> = self
            .machine_work
            .owed
            .values()
            .filter(|owed| matches!(owed.item, OwedItem::Op { .. }))
            .map(|owed| (owed.machine.clone(), owed.to_thread.clone()))
            .collect();
        let leads: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.remote_children.iter().any(|child| {
                    child.pending.is_some()
                        && !owed.contains(&(child.machine.clone(), child.thread_id.clone()))
                })
            })
            .map(|meta| meta.id.clone())
            .collect();
        for lead in leads {
            self.change_meta(&lead, cx, |meta| {
                for child in &mut meta.remote_children {
                    if !owed.contains(&(child.machine.clone(), child.thread_id.clone())) {
                        child.pending = None;
                    }
                }
            });
        }
    }

    fn persist_owed(&mut self, owed: &Owed, cx: &mut HostCx) {
        let body = serde_json::to_vec(owed).expect("an owed reply serializes");
        self.enqueue_store_write(
            StoreWrite::Owed(vec![Mutation::put_owed(&owed.id, body)]),
            cx,
        );
    }

    pub(super) fn forget_owed(&mut self, id: &str, cx: &mut HostCx) {
        let Some(owed) = self.machine_work.owed.remove(id) else {
            return;
        };
        self.enqueue_store_write(StoreWrite::Owed(vec![Mutation::remove_owed(id)]), cx);
        if matches!(owed.item, OwedItem::Op { .. }) {
            self.mirror_pending(&owed.from_thread, &owed.machine, &owed.to_thread, cx);
        }
    }

    pub(super) fn owe(&mut self, owed: Owed, cx: &mut HostCx, delivered: Option<Delivered>) {
        self.load_owed(cx);
        if self.machine_work.owed.contains_key(&owed.id) {
            if let Some(delivered) = delivered {
                delivered(
                    self,
                    Delivery::Queued(ProtocolError::new("queued", "already on its way")),
                    cx,
                );
            }
            return;
        }
        self.persist_owed(&owed, cx);
        let id = owed.id.clone();
        let op = matches!(owed.item, OwedItem::Op { .. });
        let (lead, machine, thread) = (
            owed.from_thread.clone(),
            owed.machine.clone(),
            owed.to_thread.clone(),
        );
        self.machine_work.owed.insert(id.clone(), owed);
        self.machine_work.unwritten.insert(id.clone());
        if op {
            self.mirror_pending(&lead, &machine, &thread, cx);
        }
        let written = self.store_write_barrier(cx);
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let stored = written
                .recv()
                .await
                .unwrap_or_else(|_| Err("the session store writer stopped".into()));
            host_cx.enqueue(move |state, cx| {
                state.machine_work.unwritten.remove(&id);
                match stored {
                    Ok(()) => state.send_owed(&id, cx, delivered),
                    Err(error) => {
                        if let Some(delivered) = delivered {
                            delivered(
                                state,
                                Delivery::Queued(ProtocolError::new("store", error)),
                                cx,
                            );
                        }
                    }
                }
            });
        });
    }

    pub(super) fn send_owed_to(&mut self, machine: Option<&str>, cx: &mut HostCx) {
        let due: Vec<String> = self
            .machine_work
            .owed
            .values()
            .filter(|owed| machine.is_none_or(|machine| owed.machine == machine))
            .filter(|owed| !self.machine_work.queued_there.contains(&owed.id))
            .filter(|owed| !self.machine_work.unwritten.contains(&owed.id))
            .map(|owed| owed.id.clone())
            .collect();
        for id in due {
            self.send_owed(&id, cx, None);
        }
    }

    fn send_owed(&mut self, id: &str, cx: &mut HostCx, delivered: Option<Delivered>) {
        let Some(owed) = self.machine_work.owed.get(id).cloned() else {
            return;
        };
        if matches!(owed.item, OwedItem::Moved { .. })
            && self.current_meta(&owed.from_thread).is_none()
        {
            self.forget_owed(id, cx);
            return;
        }
        let older = self.machine_work.older.contains(&owed.machine);
        if older
            && matches!(
                owed.item,
                OwedItem::Op {
                    op: OwedOp::Interrupt { .. }
                }
            )
        {
            self.forget_owed(id, cx);
            if let Some(delivered) = delivered {
                delivered(
                    self,
                    Delivery::Refused(format!(
                        "machine {} runs an older Tcode, which cannot hold an interrupt to the \
                         turn it was issued for; update Tcode there to interrupt it from here",
                        owed.machine
                    )),
                    cx,
                );
            }
            return;
        }
        let request = match older {
            true => older_form(&owed, self.machine_caller(&owed.from_thread, None)),
            false => None,
        }
        .unwrap_or_else(|| self.owed_request(&owed));
        let key = Some(format!("owed:{id}"));
        let id = id.to_owned();
        self.call_machine(
            &owed.machine.clone(),
            owed.reach.as_ref().and_then(Reach::limit),
            key,
            request,
            false,
            cx,
            move |state, answer, cx| {
                let heard = heard(&answer);
                if matches!(heard, Heard::Older) && !older {
                    state.machine_work.older.insert(owed.machine.clone());
                    if matches!(owed.item, OwedItem::Op { .. }) {
                        return state.send_owed(&id, cx, delivered);
                    }
                }
                let delivery = state.owed_heard(&owed, heard, cx);
                if let Some(delivered) = delivered {
                    delivered(state, delivery, cx);
                }
            },
        );
    }

    fn owed_request(&self, owed: &Owed) -> MachineRequest {
        let from = self.current_meta(&owed.from_thread);
        let callback = |text: String,
                        state,
                        asks: Option<String>,
                        turn: Option<TurnRef>,
                        request_id: &Option<String>| {
            MachineRequest::Callback {
                thread_id: owed.to_thread.clone(),
                from_thread_id: owed.from_thread.clone(),
                from_title: from.map(|meta| meta.title.clone()).unwrap_or_default(),
                text,
                report: None,
                state,
                watch: None,
                id: Some(owed.id.clone()),
                request_id: request_id.clone().or_else(|| {
                    from.and_then(|meta| meta.started_by.as_ref())
                        .map(|by| by.request_id.clone())
                }),
                asks,
                turn,
            }
        };
        match &owed.item {
            OwedItem::Asks {
                text,
                request,
                turn,
                request_id,
            } => callback(
                text.clone(),
                None,
                Some(request.clone()),
                turn.clone(),
                request_id,
            ),
            OwedItem::State {
                state,
                turn,
                request_id,
            } => callback(String::new(), Some(*state), None, turn.clone(), request_id),
            OwedItem::Report {
                text,
                report,
                title,
                state,
                turn,
                request_id,
            } => {
                let mut request = callback(text.clone(), *state, None, turn.clone(), request_id);
                if let MachineRequest::Callback {
                    from_title,
                    report: sent,
                    id,
                    ..
                } = &mut request
                {
                    *from_title = title.clone();
                    *sent = Some(report.clone());
                    *id = Some(report.clone());
                }
                request
            }
            OwedItem::Watch { watch, title, text } => MachineRequest::Callback {
                thread_id: owed.to_thread.clone(),
                from_thread_id: owed.from_thread.clone(),
                from_title: title.clone(),
                text: text.clone(),
                report: None,
                state: None,
                watch: Some(watch.clone()),
                id: None,
                request_id: None,
                asks: None,
                turn: None,
            },
            OwedItem::Moved { to } => MachineRequest::Moved {
                thread_id: owed.from_thread.clone(),
                machine: to.clone(),
            },
            OwedItem::Op { op } => MachineRequest::ChildOp {
                id: owed.id.clone(),
                thread_id: owed.to_thread.clone(),
                lead_thread_id: owed.from_thread.clone(),
                op: op.clone(),
            },
        }
    }

    fn owed_heard(&mut self, owed: &Owed, heard: Heard, cx: &mut HostCx) -> Delivery {
        let to_lead = matches!(
            owed.item,
            OwedItem::Asks { .. } | OwedItem::State { .. } | OwedItem::Report { .. }
        );
        match heard {
            Heard::Ended if to_lead => {
                if self.find_meta(&owed.from_thread).is_some_and(|meta| {
                    meta.remote_parent.as_ref().is_some_and(|parent| {
                        parent.machine == owed.machine && parent.thread_id == owed.to_thread
                    })
                }) {
                    self.lead_relation_ended(&owed.from_thread, cx);
                }
                self.forget_owed(&owed.id, cx);
                Delivery::Refused("the lead there is gone".into())
            }
            Heard::Taken | Heard::Lapsed(_) if matches!(owed.item, OwedItem::Report { .. }) => {
                if let OwedItem::Report { report, .. } = &owed.item {
                    self.machine_work.queued_there.insert(owed.id.clone());
                    self.report_queued_there(&owed.from_thread, report);
                }
                Delivery::Applied
            }
            Heard::Taken | Heard::Lapsed(_) | Heard::Ended => {
                let delivery = match heard {
                    Heard::Lapsed(reason) => Delivery::Lapsed(reason),
                    Heard::Ended => Delivery::Refused(
                        "that thread is no longer a subagent of this one there".into(),
                    ),
                    _ => Delivery::Applied,
                };
                self.owed_done(owed, &delivery, cx);
                self.forget_owed(&owed.id, cx);
                delivery
            }
            Heard::Moved(machine) => {
                self.thread_moved(&owed.to_thread, &machine, cx);
                self.send_owed(&owed.id, cx, None);
                Delivery::Queued(ProtocolError::new(
                    "moved",
                    format!("that thread moved to machine {machine}; it is sent there"),
                ))
            }
            Heard::Removed => {
                Delivery::Refused("that machine is in no group with this one any more".into())
            }
            Heard::Older => Delivery::Queued(ProtocolError::new(
                "machine_version",
                "that machine runs an older Tcode; it is sent when it is updated",
            )),
            Heard::Kept(error)
                if (error.code == REFUSED
                    || error.code == NOT_MEMBER
                        && matches!(owed.reach, Some(Reach::Groups(_))))
                    && matches!(owed.item, OwedItem::Op { .. }) =>
            {
                self.forget_owed(&owed.id, cx);
                Delivery::Refused(error.message)
            }
            Heard::Kept(error) => Delivery::Queued(error),
        }
    }

    fn owed_done(&mut self, owed: &Owed, delivery: &Delivery, cx: &mut HostCx) {
        let OwedItem::Op { op } = &owed.item else {
            return;
        };
        let state = match (op, delivery) {
            (OwedOp::Cancel { .. }, Delivery::Applied) => Some(RemoteChildState::Cancelled),
            (OwedOp::Settle { .. }, Delivery::Applied) => Some(RemoteChildState::Settled),
            (
                OwedOp::Interrupt { .. } | OwedOp::Cancel { .. } | OwedOp::Settle { .. },
                Delivery::Refused(_),
            ) => Some(RemoteChildState::Cancelled),
            _ => None,
        };
        let Some(state) = state else {
            return;
        };
        let now = cx.clock().unix_secs();
        let (machine, thread) = (owed.machine.clone(), owed.to_thread.clone());
        self.change_meta(&owed.from_thread, cx, |meta| {
            for child in &mut meta.remote_children {
                if child.machine == machine
                    && child.thread_id == thread
                    && child.state != RemoteChildState::MachineLeft
                {
                    child.state = state;
                    child.updated_at = now;
                }
            }
        });
        self.subagent_changed(&owed.from_thread, cx);
    }

    fn mirror_pending(&mut self, lead: &str, machine: &str, thread: &str, cx: &mut HostCx) {
        let pending = self
            .machine_work
            .owed
            .values()
            .filter(|owed| {
                owed.from_thread == lead && owed.machine == machine && owed.to_thread == thread
            })
            .filter_map(|owed| match &owed.item {
                OwedItem::Op { op } => op_kind(op),
                _ => None,
            })
            .max_by_key(|op| match op {
                RemoteChildOp::Cancel => 2,
                RemoteChildOp::Settle => 1,
                RemoteChildOp::Interrupt => 0,
            });
        self.change_meta(lead, cx, |meta| {
            for child in &mut meta.remote_children {
                if child.machine == machine && child.thread_id == thread {
                    child.pending = pending;
                }
            }
        });
    }

    pub(super) fn owed_ops_to(&self, lead: &str, machine: &str, thread: &str) -> Vec<Owed> {
        self.machine_work
            .owed
            .values()
            .filter(|owed| {
                owed.from_thread == lead
                    && owed.machine == machine
                    && owed.to_thread == thread
                    && matches!(owed.item, OwedItem::Op { .. })
            })
            .cloned()
            .collect()
    }

    pub(super) fn thread_moved(&mut self, thread: &str, machine: &str, cx: &mut HostCx) {
        let holders: Vec<String> =
            self.sessions
                .iter()
                .filter(|meta| {
                    meta.remote_parent.as_ref().is_some_and(|parent| {
                        parent.thread_id == thread && parent.machine != machine
                    }) || meta
                        .remote_children
                        .iter()
                        .any(|child| child.thread_id == thread && child.machine != machine)
                        || meta
                            .remote_watches
                            .iter()
                            .any(|watch| watch.thread_id == thread && watch.machine != machine)
                        || meta.control_watches.iter().any(|watch| {
                            watch.machine.as_deref().is_some_and(|held| held != machine)
                                && watch.thread_ids.iter().any(|id| id == thread)
                        })
                })
                .map(|meta| meta.id.clone())
                .collect();
        for holder in holders {
            self.change_meta(&holder, cx, |meta| {
                if let Some(parent) = meta
                    .remote_parent
                    .as_mut()
                    .filter(|parent| parent.thread_id == thread)
                {
                    parent.machine = machine.to_owned();
                }
                for child in &mut meta.remote_children {
                    if child.thread_id == thread && child.state != RemoteChildState::MachineLeft {
                        child.machine = machine.to_owned();
                    }
                }
                for watch in &mut meta.remote_watches {
                    if watch.thread_id == thread {
                        watch.machine = machine.to_owned();
                    }
                }
                let mut moved = Vec::new();
                for watch in &mut meta.control_watches {
                    if watch.machine.as_deref().is_some_and(|held| held != machine)
                        && let Some(at) = watch.thread_ids.iter().position(|id| id == thread)
                    {
                        watch.thread_ids.remove(at);
                        let mut there = watch.clone();
                        there.thread_ids = vec![thread.to_owned()];
                        there.machine = Some(machine.to_owned());
                        moved.push(there);
                    }
                }
                meta.control_watches
                    .retain(|watch| !watch.thread_ids.is_empty());
                meta.control_watches.extend(moved);
            });
        }
        let retargeted: Vec<Owed> = self
            .machine_work
            .owed
            .values()
            .filter(|owed| owed.to_thread == thread && owed.machine != machine)
            .cloned()
            .collect();
        for mut owed in retargeted {
            owed.machine = machine.to_owned();
            self.persist_owed(&owed, cx);
            self.machine_work.owed.insert(owed.id.clone(), owed);
        }
        self.send_machine_work(Some(machine), false, cx);
    }

    pub(super) fn this_machine_is(&self, peer: &MachinePeer) -> bool {
        self.machine_work.this_machine.as_deref() == Some(peer.id.as_str())
    }
}
