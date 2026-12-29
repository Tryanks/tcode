use super::*;
use crate::app::machines::MachinePeer;
use crate::app::orchestrate::approval_request_summary;
use control_mcp::{BatchResult, CancelNotifyParams, NotifyWhenParams, Outcome};
use tcode_core::control::{ControlWatch, WatchEvent, action};
use tcode_core::notice::{CONTROL_CALLBACK_PREFIX, control_header};

#[derive(Serialize)]
struct WatchAnswer<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread_ids: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    events: Option<&'a BTreeSet<WatchEvent>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    skipped: Vec<BatchResult>,
}

#[derive(Serialize)]
struct CancelNotifyAnswer {
    removed: Vec<String>,
    unknown: Vec<String>,
}

fn wire_name(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|name| name.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unwatch(watches: &mut Vec<ControlWatch>, ends: impl Fn(&ControlWatch, &str) -> bool) {
    for watch in watches.iter_mut() {
        let kept = watch
            .thread_ids
            .iter()
            .filter(|id| !ends(watch, id))
            .cloned()
            .collect();
        watch.thread_ids = kept;
    }
    watches.retain(|watch| !watch.thread_ids.is_empty());
}

fn last_turn_detail(timeline: &Timeline, event: WatchEvent) -> Option<String> {
    let turn = timeline.turns.len().checked_sub(1)?;
    let status = (event == WatchEvent::TurnCompleted)
        .then_some(timeline.last_turn_status)
        .flatten()
        .map(|status| format!("{}, ", wire_name(status)));
    let opening = timeline
        .entries
        .iter()
        .filter(|entry| entry.turn == turn)
        .find_map(|entry| match &entry.content {
            EntryContent::Item(ItemContent::UserMessage { text, .. }) => {
                let (text, _) = tcode_services::thread_index::redact(text);
                Some(format!(" from {}", quoted(&one_line(&text))))
            }
            _ => None,
        });
    Some(format!(
        "{}turn {turn}{}",
        status.unwrap_or_default(),
        opening.unwrap_or_default()
    ))
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

impl AppState {
    fn prepare_watch_targets(
        &self,
        caller: &Caller,
        mut thread_ids: Vec<String>,
    ) -> (Vec<(String, SessionMeta)>, Vec<BatchResult>) {
        thread_ids.sort();
        thread_ids.dedup();
        let mut skipped = Vec::new();
        let mut ready = Vec::new();
        for target in thread_ids {
            match self.batch_target(caller, &target) {
                Ok(meta) => ready.push((target, meta)),
                Err(reason) => skipped.push(BatchResult {
                    target,
                    outcome: Outcome::Skipped,
                    reason: Some(reason),
                    side_effects: None,
                }),
            }
        }
        (ready, skipped)
    }

    pub(super) fn op_notify_when(
        &mut self,
        caller: &Caller,
        params: NotifyWhenParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        if params.thread_ids.is_empty() {
            return Err("notify_when needs at least one thread id".into());
        }
        if params.events.is_empty() {
            return Err("notify_when needs at least one event".into());
        }
        if let Some(remote) = &caller.machine {
            return Ok(self.watch_for_machine(caller, &remote.peer, params, cx));
        }
        let mut meta = self.find_meta(&caller.thread_id).ok_or("unknown thread")?;
        if let Some(watch) = params.request_id.as_deref().and_then(|request_id| {
            meta.control_watches
                .iter()
                .find(|watch| watch.id == request_id)
        }) {
            return Ok(serde_json::json!({ "id": watch.id }));
        }
        let (targets, skipped) = self.prepare_watch_targets(caller, params.thread_ids);
        let thread_ids: Vec<String> = targets.into_iter().map(|(id, _)| id).collect();
        if thread_ids.is_empty() {
            return Ok(serde_json::json!({ "skipped": skipped }));
        }
        let watch = ControlWatch {
            id: params
                .request_id
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            thread_ids,
            events: params.events.into_iter().collect(),
            space: cx.space.clone(),
            reach: cx.reach.clone(),
            machine: None,
        };
        let answer = serde_json::json!(WatchAnswer {
            id: &watch.id,
            thread_ids: None,
            events: None,
            skipped,
        });
        let detail = watch.id.clone();
        let watched = watch.thread_ids.clone();
        meta.control_watches.push(watch);
        self.store_meta(meta, cx);
        for target in &watched {
            self.audit(
                caller,
                target,
                action::NOTIFY_WHEN,
                Some(detail.clone()),
                cx,
            );
        }
        Ok(answer)
    }

    fn watch_for_machine(
        &mut self,
        caller: &Caller,
        peer: &MachinePeer,
        params: NotifyWhenParams,
        cx: &mut HostCx,
    ) -> serde_json::Value {
        let id = params
            .request_id
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let events: BTreeSet<WatchEvent> = params.events.into_iter().collect();
        let (targets, skipped) = self.prepare_watch_targets(caller, params.thread_ids);
        let mut watched = Vec::new();
        for (target, mut meta) in targets {
            let held = meta.remote_watches.iter().any(|watch| {
                watch.id == id && watch.machine == peer.id && watch.thread_id == caller.thread_id
            });
            if !held {
                meta.remote_watches.push(tcode_core::control::RemoteWatch {
                    id: id.clone(),
                    machine: peer.id.clone(),
                    thread_id: caller.thread_id.clone(),
                    events: events.clone(),
                    fired: None,
                    group: peer.group.clone(),
                });
                self.store_meta(meta, cx);
                self.audit(caller, &target, action::NOTIFY_WHEN, Some(id.clone()), cx);
            }
            watched.push(target);
        }
        if watched.is_empty() {
            return serde_json::json!({ "skipped": skipped });
        }
        serde_json::json!(WatchAnswer {
            id: &id,
            thread_ids: Some(&watched),
            events: Some(&events),
            skipped,
        })
    }

    fn unwatch_for_machine(
        &mut self,
        caller: &Caller,
        machine: &str,
        ids: Vec<String>,
        cx: &mut HostCx,
    ) -> serde_json::Value {
        let ours = |watch: &tcode_core::control::RemoteWatch| {
            watch.machine == machine && watch.thread_id == caller.thread_id
        };
        let held: Vec<SessionMeta> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.remote_watches
                    .iter()
                    .any(|watch| ours(watch) && ids.contains(&watch.id))
            })
            .cloned()
            .collect();
        let mut removed = BTreeSet::new();
        for mut meta in held {
            let mut here = Vec::new();
            meta.remote_watches.retain(|watch| {
                let gone = ours(watch) && ids.contains(&watch.id);
                if gone {
                    here.push(watch.id.clone());
                }
                !gone
            });
            let target = meta.id.clone();
            self.store_meta(meta, cx);
            self.audit(
                caller,
                &target,
                action::CANCEL_NOTIFY,
                Some(here.join(", ")),
                cx,
            );
            removed.extend(here);
        }
        let (removed, unknown): (Vec<String>, Vec<String>) =
            ids.into_iter().partition(|id| removed.contains(id));
        serde_json::json!(CancelNotifyAnswer { removed, unknown })
    }

    pub(super) fn op_cancel_notify(
        &mut self,
        caller: &Caller,
        params: CancelNotifyParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        if let Some(remote) = &caller.machine {
            return Ok(self.unwatch_for_machine(caller, &remote.peer.id.clone(), params.ids, cx));
        }
        let mut meta = self.find_meta(&caller.thread_id).ok_or("unknown thread")?;
        if let Some(watch) = meta.control_watches.iter().find(|watch| {
            watch.machine.as_ref().is_some_and(|machine| {
                caller.space.is_some() || !self.reaches_machine(&caller.reach, machine)
            }) && params.ids.contains(&watch.id)
        }) {
            return Err(format!(
                "refused: watch {} is on another machine, which this turn does not reach",
                watch.id
            ));
        }
        let (removed, unknown): (Vec<String>, Vec<String>) = params
            .ids
            .into_iter()
            .partition(|id| meta.control_watches.iter().any(|watch| &watch.id == id));
        if !removed.is_empty() {
            let elsewhere: Vec<ControlWatch> = meta
                .control_watches
                .iter()
                .filter(|watch| watch.machine.is_some() && removed.contains(&watch.id))
                .cloned()
                .collect();
            meta.control_watches
                .retain(|watch| !removed.contains(&watch.id));
            self.store_meta(meta, cx);
            for watch in elsewhere {
                self.unwatch_on_machine(caller, watch, cx);
            }
            let detail = removed.join(", ");
            self.audit(
                caller,
                &caller.thread_id,
                action::CANCEL_NOTIFY,
                Some(detail),
                cx,
            );
        }
        Ok(serde_json::json!(CancelNotifyAnswer { removed, unknown }))
    }

    pub(in crate::app) fn fire_control_watches(
        &mut self,
        target_id: &str,
        event: WatchEvent,
        cx: &mut HostCx,
    ) {
        if self.suspending() || (event == WatchEvent::Idle && self.turn_running_for(target_id)) {
            return;
        }
        let enabled = self.settings.control.enabled;
        let fires = |watch: &ControlWatch| {
            enabled
                && watch.machine.is_none()
                && watch.events.contains(&event)
                && watch.thread_ids.iter().any(|id| id == target_id)
        };
        let watchers: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| meta.control_watches.iter().any(fires))
            .map(|meta| meta.id.clone())
            .collect();
        let Some(mut target) = self.find_meta(target_id) else {
            return;
        };
        let (fired, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut target.remote_watches)
            .into_iter()
            .partition(|watch| watch.fired.is_none() && watch.events.contains(&event));
        target.remote_watches = waiting;
        if watchers.is_empty() && fired.is_empty() {
            return;
        }
        let text = format!(
            "{CONTROL_CALLBACK_PREFIX}{} {}{}",
            control_header(target_id, None, &target.title),
            wire_name(event),
            self.watch_event_detail(&target, event)
        );
        if !fired.is_empty() {
            self.store_meta(target.clone(), cx);
            for watch in &fired {
                self.owe_watch_firing(&target, watch, text.clone(), cx);
            }
        }
        for watcher in watchers {
            let Some(mut meta) = self.find_meta(&watcher) else {
                continue;
            };
            let caller = self.caller_of(&meta);
            if !self.open_to(&caller, &target) {
                continue;
            }
            let firing = || meta.control_watches.iter().filter(|watch| fires(watch));
            let space = firing().find_map(|watch| watch.space.clone());
            let reach = firing().find_map(|watch| watch.reach.clone());
            unwatch(&mut meta.control_watches, |watch, id| {
                id == target_id && watch.events.contains(&event)
            });
            self.store_meta(meta, cx);
            let mut watch_cx = cx.clone();
            watch_cx.space = space;
            watch_cx.reach = reach;
            self.deliver_orchestrate_callback_to_parent(&watcher, text.clone(), &mut watch_cx);
        }
    }

    pub(in crate::app) fn end_control_watches_on(&mut self, ids: &HashSet<&str>, cx: &mut HostCx) {
        let changed: Vec<SessionMeta> = self
            .sessions
            .iter()
            .filter_map(|held| {
                let mut meta = held.clone();
                unwatch(&mut meta.control_watches, |_, id| ids.contains(id));
                (meta.control_watches != held.control_watches).then_some(meta)
            })
            .collect();
        for meta in changed {
            self.store_meta(meta, cx);
        }
    }

    pub fn stop_watching_threads(
        &mut self,
        session_id: &str,
        thread_ids: &[String],
        cx: &mut HostCx,
    ) {
        self.change_meta(session_id, cx, |meta| {
            unwatch(&mut meta.control_watches, |_, id| {
                thread_ids.iter().any(|stopped| stopped == id)
            });
        });
    }

    fn watch_event_detail(&self, target: &SessionMeta, event: WatchEvent) -> String {
        let resident = self.resident(&target.id);
        let detail = match event {
            WatchEvent::Idle | WatchEvent::TurnCompleted => {
                resident.and_then(|session| last_turn_detail(&session.timeline, event))
            }
            WatchEvent::NeedsInput => resident
                .and_then(|session| session.timeline.pending_user_input.as_ref())
                .map(|pending| {
                    let question = pending
                        .questions
                        .first()
                        .map(|question| one_line(&question.question))
                        .unwrap_or_default();
                    format!("{} (request_id: {})", quoted(&question), pending.request_id)
                }),
            WatchEvent::NeedsApproval => self
                .approval_requests(&target.id)
                .last()
                .map(|request| one_line(&approval_request_summary(request))),
            WatchEvent::Settled => target.settled_at.map(|at| format!("at {}", unix_ms(at))),
            WatchEvent::PrChanged => {
                let states: Vec<String> = tcode_core::pull_request::watched(&target.pull_requests)
                    .map(|link| {
                        let state = link
                            .snapshot
                            .as_ref()
                            .map_or_else(|| "unread".into(), |snapshot| wire_name(snapshot.state));
                        format!("#{} {state}", link.key.number)
                    })
                    .collect();
                (!states.is_empty()).then(|| states.join(", "))
            }
        };
        detail.map_or_else(String::new, |detail| format!(": {detail}"))
    }
}
