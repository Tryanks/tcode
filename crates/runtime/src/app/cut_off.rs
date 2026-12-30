use super::active_session::Envelope;
use super::*;
use tcode_core::project::{CutOff, CutOffCause, CutOffWaiting};
use tcode_core::session::{QueuedMessageKind, StoredQueuedMessage, cut_off_prompt};

const FIRST_SWEEP_REACH_MS: u64 = 24 * 60 * 60 * 1000;

pub(super) struct Suspension {
    cause: CutOffCause,
    stopping: HashMap<String, CutOff>,
    waiting: Vec<smol::channel::Sender<()>>,
}

fn continues_natively(meta: &SessionMeta) -> bool {
    meta.provider.caps().continues_cut_off_turn
        && meta.resume_cursor.is_some()
        && meta.pending_relay.is_none()
        && meta.pending_fork.is_none()
        && meta.moved_from.is_none()
        && meta.session_transfer_from.is_none()
}

fn runs_without_a_person(meta: &SessionMeta) -> bool {
    meta.archived_at.is_none() && meta.turn_space.is_none()
}

fn promised(meta: &SessionMeta) -> bool {
    meta.cut_off
        .as_ref()
        .is_some_and(|cut_off| cut_off.continues_on_restart)
}

impl AppState {
    pub(super) fn suspending(&self) -> bool {
        self.suspension.is_some()
    }

    pub(crate) fn leaves_to_the_next_run(&self, command: &tcode_protocol::Command) -> bool {
        self.suspending()
            && command.carries_message()
            && command
                .session_id()
                .is_some_and(|id| self.sessions.by_id(id).is_some())
    }

    fn cut_off_of(
        &self,
        id: &str,
        session: &ActiveSession,
        cause: CutOffCause,
        at: u64,
    ) -> Option<CutOff> {
        if session.draft
            || session.meta.native_subagent.is_some()
            || (matches!(session.runtime, Runtime::Idle) && session.meta.terminal_runs.is_empty())
            || (session.meta.cut_off.is_some() && !session.turn_in_flight)
        {
            return None;
        }
        let (approvals, input) = self.open_requests(id, session);
        let waiting = if !approvals.is_empty() {
            Some(CutOffWaiting::Approval)
        } else {
            input
                .filter(|input| input.delivery.is_blocking())
                .map(|_| CutOffWaiting::Question)
        };
        let turn = session.turn_in_flight || session.timeline.turn_running || waiting.is_some();
        let unsent = !turn && session.sending();
        let background = session.background_work() > 0 || self.has_running_native_subagents(id);
        (turn || unsent || background).then(|| CutOff {
            at,
            cause,
            waiting,
            background_only: !turn && !unsent,
            unsent,
            continues_natively: turn && continues_natively(&session.meta),
            continues_on_restart: false,
        })
    }

    fn working_threads(&self, cause: CutOffCause, at: u64) -> Vec<(String, CutOff)> {
        self.residents
            .values()
            .filter_map(|session| {
                let id = &session.meta.id;
                Some((id.clone(), self.cut_off_of(id, session, cause, at)?))
            })
            .collect()
    }

    pub(crate) fn suspend_threads(
        &mut self,
        cause: CutOffCause,
        cx: &mut HostCx,
    ) -> smol::channel::Receiver<()> {
        let (stopped, stops) = smol::channel::bounded(1);
        if let Some(suspension) = &mut self.suspension {
            if suspension.stopping.is_empty() {
                let _ = stopped.try_send(());
            } else {
                suspension.waiting.push(stopped);
            }
            return stops;
        }
        let working = self.working_threads(cause, cx.clock().unix_millis());
        self.suspension = Some(Suspension {
            cause,
            stopping: HashMap::new(),
            waiting: vec![stopped],
        });
        for (id, cut_off) in working {
            let asked = self.resident(&id).is_some_and(|session| {
                matches!(&session.runtime, Runtime::Live(commands)
                    if commands.try_send(SessionCommand::Suspend).is_ok())
            });
            if !asked {
                self.cut_off_thread(&id, cut_off, cx);
            } else if let Some(suspension) = &mut self.suspension {
                suspension.stopping.insert(id, cut_off);
            }
        }
        self.finish_suspension(cx);
        stops
    }

    fn finish_suspension(&mut self, cx: &mut HostCx) {
        if self
            .suspension
            .as_ref()
            .is_some_and(|suspension| suspension.stopping.is_empty())
        {
            self.shutdown_all(cx);
        }
    }

    pub(super) fn suspended_thread_closed(&mut self, id: &str, cx: &mut HostCx) -> bool {
        let Some(cut_off) = self
            .suspension
            .as_mut()
            .and_then(|suspension| suspension.stopping.remove(id))
        else {
            return false;
        };
        self.cut_off_thread(id, cut_off, cx);
        self.finish_suspension(cx);
        true
    }

    pub(super) fn cut_off_working_threads(&mut self, cx: &mut HostCx) {
        let suspension = self.suspension.get_or_insert_with(|| Suspension {
            cause: CutOffCause::Quit,
            stopping: HashMap::new(),
            waiting: Vec::new(),
        });
        let cause = suspension.cause;
        let mut due = std::mem::take(&mut suspension.stopping);
        for (id, cut_off) in self.working_threads(cause, cx.clock().unix_millis()) {
            due.entry(id).or_insert(cut_off);
        }
        for (id, cut_off) in due {
            self.cut_off_thread(&id, cut_off, cx);
        }
        let promised: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| meta.continued_on_restart && promised(meta))
            .map(|meta| meta.id.clone())
            .collect();
        for id in promised {
            self.taken_over(&id, cx);
        }
    }

    pub(super) fn threads_stopped(&mut self) {
        if let Some(suspension) = &mut self.suspension {
            for waiting in suspension.waiting.drain(..) {
                let _ = waiting.try_send(());
            }
        }
    }

    fn cut_off_thread(&mut self, id: &str, mut cut_off: CutOff, cx: &mut HostCx) {
        let Some(session) = self.resident(id) else {
            return;
        };
        let open_turn = session
            .timeline
            .turns
            .last()
            .filter(|turn| turn.status.is_none() && turn.end_ts.is_none())
            .map(|turn| turn.provider_turn_id.clone().unwrap_or_default());
        let turn_finished = !cut_off.background_only
            && !cut_off.unsent
            && open_turn.is_none()
            && !session.turn_in_flight
            && session.timeline.last_turn_status == Some(TurnStatus::Completed);
        let finished = turn_finished && session.background_work() == 0;
        if turn_finished {
            cut_off.background_only = true;
            cut_off.waiting = None;
            cut_off.continues_natively = false;
        }
        cut_off.continues_on_restart =
            self.settings.continue_on_restart && runs_without_a_person(&session.meta);
        self.requeue_unconfirmed_steers(id, cx);
        self.clear_approvals(id);
        self.interrupt_native_subagent_work(id, cx);
        if let Some(turn_id) = open_turn {
            self.record_interruption(id, turn_id, cut_off.at, cx);
        }
        self.interrupt_process_work(id, cx);
        if !finished {
            self.set_cut_off(id, Some(cut_off), cx);
        }
        if let Some(session) = self.resident_mut(id) {
            session.shutdown_to_idle();
        }
    }

    fn record_interruption(&mut self, id: &str, turn_id: String, at: u64, cx: &mut HostCx) {
        self.record_event_at(
            id,
            at,
            &AgentEvent::TurnCompleted {
                turn_id,
                status: TurnStatus::Interrupted,
                usage: None,
            },
            Vec::new(),
            cx,
        );
    }

    fn set_cut_off(&mut self, id: &str, cut_off: Option<CutOff>, cx: &mut HostCx) {
        self.mutate_meta(id, false, false, cx, |meta| {
            if meta.cut_off == cut_off {
                return false;
            }
            meta.cut_off = cut_off;
            true
        });
    }

    pub(super) fn cut_off_turn_continues(&mut self, id: &str, cx: &mut HostCx) {
        self.set_cut_off(id, None, cx);
        self.send_interruptions_to_leads(None, cx);
    }

    pub fn sweep_cut_off_threads(&mut self, cx: &mut HostCx) {
        let newest = self
            .thread_activity
            .values()
            .filter_map(|activity| activity.last_activity_at())
            .max()
            .unwrap_or_default();
        let reach = if self.store.last_run_kept_queues() {
            0
        } else {
            newest.saturating_sub(FIRST_SWEEP_REACH_MS)
        };
        let open: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| {
                self.thread_activity.get(&meta.id).is_some_and(|activity| {
                    activity.last_run_started_at.is_some()
                        && activity.last_run_started_at >= activity.last_run_completed_at
                        && activity.last_activity_at() >= Some(reach)
                })
            })
            .map(|meta| meta.id.clone())
            .collect();
        for id in open {
            let tail = match self.store.thread_tail(&id) {
                Ok(tail) if tail.open => tail,
                Ok(_) => continue,
                Err(error) => {
                    log::error!("could not read how thread {id} ended: {error}");
                    continue;
                }
            };
            let at = tail
                .last_ts
                .or_else(|| self.thread_activity.get(&id)?.last_run_started_at)
                .unwrap_or_default();
            self.record_interruption(&id, tail.last_turn_id.unwrap_or_default(), at, cx);
            self.sweep_cut_off(&id, at, tail.waiting, false, false, cx);
        }
        let unsent: Vec<String> = self
            .stored_queues
            .iter()
            .filter(|(_, queue)| {
                queue
                    .iter()
                    .any(|message| message.unconfirmed || message.kind.hands_over())
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in unsent {
            let at = self.last_active(&id, cx);
            self.sweep_cut_off(&id, at, None, true, false, cx);
        }
        for id in self.threads_owing_runs() {
            let at = self.last_active(&id, cx);
            self.sweep_cut_off(&id, at, None, false, true, cx);
            self.forget_terminal_runs(&id, cx);
        }
    }

    fn last_active(&self, id: &str, cx: &HostCx) -> u64 {
        self.thread_activity
            .get(id)
            .and_then(|activity| activity.last_activity_at())
            .unwrap_or_else(|| cx.clock().unix_millis())
    }

    fn sweep_cut_off(
        &mut self,
        id: &str,
        at: u64,
        waiting: Option<CutOffWaiting>,
        unsent: bool,
        background_only: bool,
        cx: &mut HostCx,
    ) {
        let Some(meta) = self.find_meta(id).filter(|meta| {
            meta.cut_off.is_none()
                && meta.archived_at.is_none()
                && meta.cancelled_at.is_none()
                && meta.native_subagent.is_none()
        }) else {
            return;
        };
        let cut_off = CutOff {
            at,
            cause: CutOffCause::Unclean,
            waiting,
            background_only,
            unsent,
            continues_natively: !unsent && !background_only && continues_natively(&meta),
            continues_on_restart: self.settings.continue_on_restart && runs_without_a_person(&meta),
        };
        self.set_cut_off(id, Some(cut_off), cx);
    }

    pub fn continue_on_restart(&mut self, cx: &mut HostCx) {
        let promised: Vec<SessionMeta> = self
            .sessions
            .iter()
            .filter(|meta| promised(meta))
            .cloned()
            .collect();
        let due: Vec<String> = promised
            .iter()
            .filter(|meta| !meta.continued_on_restart)
            .map(|meta| meta.id.clone())
            .collect();
        let mut host = cx.clone();
        host.origin = Some(MessageOrigin::Server);
        let continued = self.continue_threads(&due, &mut host);
        for meta in promised {
            let continues = continued.contains(&meta.id);
            self.mutate_meta(&meta.id, false, false, cx, |meta| {
                if let Some(cut_off) = &mut meta.cut_off {
                    cut_off.continues_on_restart = continues;
                }
                meta.continued_on_restart |= continues;
                true
            });
        }
    }

    pub fn resume_scheduled_queues(&mut self, cx: &mut HostCx) {
        let scheduled: Vec<SessionMeta> = self
            .stored_queues
            .iter()
            .filter(|(_, queue)| queue.iter().any(|message| message.not_before.is_some()))
            .filter_map(|(id, _)| self.find_meta(id))
            .filter(|meta| meta.archived_at.is_none())
            .collect();
        for meta in scheduled {
            if self.resident(&meta.id).is_none() {
                self.load_background_session(meta, cx);
            }
        }
        self.reschedule_scheduled_wake(cx);
    }

    pub fn resume_scheduled_wakes(&mut self, cx: &mut HostCx) {
        let waiting: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| meta.awaits_wake(false))
            .map(|meta| meta.id.clone())
            .collect();
        for id in waiting {
            self.keep_wakes(&id, cx);
        }
    }

    pub(super) fn keep_wakes(&mut self, id: &str, cx: &mut HostCx) {
        if self
            .resident(id)
            .is_some_and(|session| !matches!(session.runtime, Runtime::Idle))
        {
            return;
        }
        let now = cx.clock().unix_millis();
        self.mutate_meta(id, true, false, cx, |meta| meta.drop_lapsed_wakes(now));
        let Some(meta) = self.find_meta(id).filter(|meta| {
            meta.awaits_wake(false)
                && meta
                    .scheduled_wakes
                    .iter()
                    .any(|wake| !wake.ends_with_process)
                && meta.pending_relay.is_none()
        }) else {
            return;
        };
        if self.resident(id).is_none() {
            self.load_background_session(meta, cx);
        }
        self.ensure_session_started(id, cx);
    }

    fn taken_over(&mut self, id: &str, cx: &mut HostCx) {
        self.mutate_meta(id, false, false, cx, |meta| {
            std::mem::take(&mut meta.continued_on_restart)
        });
    }

    pub fn dismiss_cut_off(&mut self, ids: &[String], cx: &mut HostCx) {
        for id in ids {
            self.taken_over(id, cx);
            self.set_cut_off(id, None, cx);
            if let Some(session) = self.resident_mut(id) {
                session.drop_held_hand_over();
            } else if let Some(stored) = self.stored_queues.get(id) {
                let mut kept = stored.clone();
                kept.retain(|message| !message.kind.hands_over());
                self.store_queue(id, kept, cx);
            }
        }
    }

    pub fn restore_cut_off(&mut self, ids: &[String], cx: &mut HostCx) {
        for id in ids {
            self.taken_over(id, cx);
        }
        let _ = self.continue_threads(ids, cx);
    }

    fn continue_threads(&mut self, ids: &[String], cx: &mut HostCx) -> Vec<String> {
        let mut due: Vec<(usize, SessionMeta)> = ids
            .iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|id| self.find_meta(id))
            .filter(|meta| meta.cut_off.is_some() && meta.archived_at.is_none())
            .map(|meta| (self.depth_of(&meta), meta))
            .collect();
        due.sort_by_key(|(depth, _)| std::cmp::Reverse(*depth));
        due.into_iter()
            .filter_map(|(_, meta)| {
                let id = meta.id.clone();
                self.continue_cut_off(meta, cx).then_some(id)
            })
            .collect()
    }

    fn depth_of(&self, meta: &SessionMeta) -> usize {
        let mut seen = HashSet::from([meta.id.clone()]);
        let mut parent = meta.parent_session_id.clone();
        while let Some(id) = parent.filter(|id| seen.insert(id.clone())) {
            parent = self.find_meta(&id).and_then(|meta| meta.parent_session_id);
        }
        seen.len()
    }

    fn continue_cut_off(&mut self, meta: SessionMeta, cx: &mut HostCx) -> bool {
        let id = meta.id.clone();
        let Some(cut_off) = meta.cut_off.clone() else {
            return false;
        };
        if self.suspending()
            || self.thread_moving(&id)
            || self
                .resident(&id)
                .is_some_and(ActiveSession::has_in_flight_work)
        {
            return false;
        }
        if let Err(error) = super::provider_execution::resolve_selection(
            &self.settings,
            meta.provider,
            meta.profile_id.as_deref(),
            meta.acp_agent_id.as_deref(),
        ) {
            self.report_error(RuntimeError::External(error.message), cx);
            return false;
        }
        let native = cut_off.continues_natively && continues_natively(&meta);
        self.reactivate_session(&id, cx);
        self.resume_pull_request_watches(&id, cx);
        if self.resident(&id).is_none()
            && let Some(meta) = self.find_meta(&id)
        {
            self.load_background_session(meta, cx);
        }
        let Some(session) = self.resident_mut(&id) else {
            return false;
        };
        session.queue_held = false;
        session
            .queue
            .retain(|message| message.kind != QueuedMessageKind::Continuation);
        if native && matches!(session.runtime, Runtime::Idle) {
            session.continuing = true;
            session.enter_reach(cx.reach.clone());
            self.enter_turn_space(&id, cx.space.clone());
            self.ensure_session_started(&id, cx);
            return true;
        }
        if !cut_off.unsent || session.queue.is_empty() {
            session.push_continuation(cut_off_prompt(&cut_off), cx);
        }
        self.resume_provider_queue(&id, cx);
        true
    }

    pub(super) fn continuation_declined(&mut self, id: &str, cx: &mut HostCx) {
        let Some(session) = self.resident_mut(id) else {
            return;
        };
        if !std::mem::take(&mut session.continuing) {
            return;
        }
        if let Some(cut_off) = session.meta.cut_off.clone() {
            session.push_continuation(cut_off_prompt(&cut_off), cx);
        }
        if self.dispatch_next_queued(id, cx).is_err() {
            self.report_error(RuntimeError::ProcessGone, cx);
        }
    }

    pub(super) fn adopt_stored_queue(&self, session: &mut ActiveSession, cx: &HostCx) {
        if let Some(stored) = self.stored_queues.get(&session.meta.id) {
            session.adopt_queue(stored, cx.clock().wall());
        }
    }

    pub(super) fn forget_stored_queue(&mut self, id: &str, cx: &mut HostCx) {
        if self.stored_queues.remove(id).is_some() {
            self.enqueue_store_write(
                StoreWrite::ReplaceQueue {
                    id: id.to_owned(),
                    messages: Vec::new(),
                },
                cx,
            );
        }
    }

    pub(crate) fn store_changed_queues(&mut self, cx: &mut HostCx) {
        let changed: Vec<String> = self
            .residents
            .values()
            .filter(|session| !session.draft && session.queue_changed())
            .map(|session| session.meta.id.clone())
            .collect();
        for id in changed {
            let Some(messages) = self.resident_mut(&id).map(ActiveSession::queue_to_store) else {
                continue;
            };
            self.store_queue(&id, messages, cx);
        }
    }

    fn store_queue(&mut self, id: &str, messages: Vec<StoredQueuedMessage>, cx: &mut HostCx) {
        if messages.is_empty() {
            self.forget_stored_queue(id, cx);
            return;
        }
        if self.stored_queues.get(id) == Some(&messages) {
            return;
        }
        self.stored_queues.insert(id.to_owned(), messages.clone());
        let id = id.to_owned();
        self.enqueue_store_write(StoreWrite::ReplaceQueue { id, messages }, cx);
    }

    pub(super) fn held_messages(&self, id: &str, resident: Option<&ActiveSession>) -> u32 {
        match resident {
            Some(session) if !session.queue_held => 0,
            Some(session) => session
                .queue
                .iter()
                .filter(|message| !message.kind.hands_over())
                .count() as u32,
            None => self
                .stored_queues
                .get(id)
                .into_iter()
                .flatten()
                .filter(|message| !message.kind.hands_over())
                .count() as u32,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct QueueMark {
    queue: Vec<QueuedMessage>,
    steers: Vec<PendingSteer>,
    delivery: Option<u64>,
}

impl ActiveSession {
    fn sending(&self) -> bool {
        self.delivery_in_flight.is_some()
            || (!self.queue_held && self.hand_over_waits())
            || (matches!(self.runtime, Runtime::Starting { .. })
                && !self.queue_held
                && self
                    .queue
                    .iter()
                    .any(|message| message.not_before.is_none()))
    }

    pub(super) fn push_continuation(&mut self, text: String, cx: &HostCx) {
        let mut message = self.host_message(
            MessageOrigin::Server,
            text,
            QueuedMessageKind::Continuation,
            cx,
        );
        message.options.continues_cut_off = true;
        message.envelope.steer_when_running = false;
        self.queue.insert(0, message);
    }

    fn queue_changed(&self) -> bool {
        self.queue_mark.queue != self.queue
            || self.queue_mark.steers != self.pending_steers
            || self.queue_mark.delivery != self.delivery_in_flight
    }

    fn queue_to_store(&mut self) -> Vec<StoredQueuedMessage> {
        self.queue_mark = QueueMark {
            queue: self.queue.clone(),
            steers: self.pending_steers.clone(),
            delivery: self.delivery_in_flight,
        };
        let steers = self
            .pending_steers
            .iter()
            .filter(|steer| steer.reports.is_empty() && !kept_elsewhere(&steer.kind))
            .map(|steer| StoredQueuedMessage {
                effort: None,
                relay_transcript: None,
                not_before: None,
                unconfirmed: false,
                delivery_key: steer.delivery_key.clone(),
                ..stored_message(
                    steer.origin.unwrap_or(MessageOrigin::Human),
                    &steer.text,
                    &steer.author,
                    &steer.space,
                    &steer.reach,
                    &steer.attachments,
                    &steer.kind,
                    &steer.envelope,
                )
            });
        let queued = self
            .queue
            .iter()
            .filter(|message| message.reports.is_empty() && !kept_elsewhere(&message.kind))
            .map(|message| StoredQueuedMessage {
                effort: message.options.effort.clone(),
                relay_transcript: message.relay_transcript.clone(),
                not_before: message.not_before.and_then(unix_millis),
                unconfirmed: self.delivery_in_flight == Some(message.id),
                delivery_key: message.delivery_key.clone(),
                ..stored_message(
                    message.origin,
                    &message.text,
                    &message.author,
                    &message.space,
                    &message.reach,
                    &message.attachments,
                    &message.kind,
                    &message.envelope,
                )
            });
        steers.chain(queued).collect()
    }

    fn adopt_queue(&mut self, stored: &[StoredQueuedMessage], now: SystemTime) {
        let hand_over_waits = self.meta.cut_off.is_some();
        for stored in stored
            .iter()
            .filter(|stored| hand_over_waits || !stored.kind.hands_over())
        {
            let mut message = self.new_message(
                stored.origin,
                stored.text.clone(),
                stored.attachments.clone(),
                stored.kind.clone(),
            );
            let not_before = stored
                .not_before
                .map(|at| UNIX_EPOCH + Duration::from_millis(at));
            let overdue = not_before.filter(|at| *at <= now);
            message.author = stored.author.clone();
            message.space = stored.space.clone();
            message.reach = stored.reach.clone();
            message.delivery_key = stored.delivery_key.clone();
            message.relay_transcript = stored.relay_transcript.clone();
            message.not_before = not_before.filter(|at| *at > now);
            message.options.effort = stored.effort.clone();
            message.envelope = Envelope {
                sender: stored.sender.clone(),
                sent_at: stored.sent_at,
                message_id: stored.message_id.clone(),
                due: overdue
                    .and_then(super::active_session::unix_secs)
                    .or(stored.due),
                steer_when_running: stored.steer_when_running,
            };
            self.queue.push(message);
        }
        self.queue_held = !self.queue.is_empty()
            && (self.meta.cut_off.is_some()
                || self
                    .queue
                    .iter()
                    .any(|message| message.not_before.is_none()));
    }
}

fn kept_elsewhere(kind: &QueuedMessageKind) -> bool {
    matches!(
        kind,
        QueuedMessageKind::Continuation | QueuedMessageKind::PullRequestWake { .. }
    )
}

fn unix_millis(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|since| since.as_millis() as u64)
}

#[allow(clippy::too_many_arguments)]
fn stored_message(
    origin: MessageOrigin,
    text: &str,
    author: &Option<Author>,
    space: &Option<String>,
    reach: &Option<Reach>,
    attachments: &[Attachment],
    kind: &QueuedMessageKind,
    envelope: &Envelope,
) -> StoredQueuedMessage {
    StoredQueuedMessage {
        origin,
        author: author.clone(),
        space: space.clone(),
        reach: reach.clone(),
        text: text.to_owned(),
        relay_transcript: None,
        attachments: attachments.to_vec(),
        not_before: None,
        effort: None,
        sender: envelope.sender.clone(),
        sent_at: envelope.sent_at,
        message_id: envelope.message_id.clone(),
        due: envelope.due,
        steer_when_running: envelope.steer_when_running,
        kind: kind.clone(),
        unconfirmed: false,
        delivery_key: None,
    }
}
