use super::*;
use tcode_core::control::action;
use tcode_core::notice::HostNotice;
use tcode_core::session::{Author, MessageDelivery, MessageOrigin, ThreadRef};

pub(super) const HISTORY_WINDOW_SCREENS: f32 = 6.;
pub(super) const HISTORY_TRIM_DELAY: std::time::Duration = std::time::Duration::from_secs(30);

pub(super) struct HeldHistory {
    pub(super) from: u64,
    pub(super) end: u64,
    pub(super) records: Vec<StoredEvent>,
    pub(super) attribution: Attribution,
    owner: String,
    pages: Vec<HeldPage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Sent {
    Thread(ThreadRef),
    Tcode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Receipt {
    Delivered {
        how: Option<tcode_core::session::DeliveryHow>,
        at: Option<u64>,
    },
    Dropped {
        at: Option<u64>,
    },
}

#[derive(Default)]
pub(super) struct Attribution {
    pub(super) authors: HashMap<String, Option<Author>>,
    pub(super) distinct_authors: HashSet<Option<String>>,
    pub(super) origins: HashMap<String, MessageOrigin>,
    pub(super) senders: HashMap<String, Sent>,
    pub(super) deliveries: HashMap<String, MessageDelivery>,
    pub(super) arrivals: HashMap<String, String>,
    pub(super) receipts: HashMap<String, Receipt>,
    pub(super) first_message: Option<String>,
    unpaired: Vec<ThreadRef>,
}

impl Attribution {
    fn index(&mut self, owner: &str, record: &StoredEvent) {
        let entry_id = match &record.event {
            agent::AgentEvent::ControlAction(control) => {
                self.index_action(owner, record.ts, control);
                return;
            }
            agent::AgentEvent::ItemStarted(item)
            | agent::AgentEvent::ItemUpdated(item)
            | agent::AgentEvent::ItemCompleted(item)
                if matches!(item.content, agent::ItemContent::UserMessage { .. }) =>
            {
                &item.id
            }
            agent::AgentEvent::SteerRequested { request_id, .. } => request_id,
            _ => return,
        };
        if matches!(record.origin, None | Some(MessageOrigin::Human)) {
            self.distinct_authors.insert(
                record
                    .author
                    .as_ref()
                    .map(|author| author.device_id.clone()),
            );
        }
        self.authors
            .entry(entry_id.clone())
            .or_insert_with(|| record.author.clone());
        if let Some(origin) = record.origin {
            self.origins.entry(entry_id.clone()).or_insert(origin);
        }
        let text = match &record.event {
            agent::AgentEvent::ItemCompleted(agent::ThreadItem {
                content: agent::ItemContent::UserMessage { text, .. },
                ..
            })
            | agent::AgentEvent::SteerRequested { text, .. } => text,
            _ => return,
        };
        if self.first_message.is_none() {
            self.first_message = Some(entry_id.clone());
        }
        if let Some(delivery) = &record.delivery {
            if let Some(message_id) = &delivery.message_id {
                self.arrivals.insert(message_id.clone(), entry_id.clone());
            }
            self.deliveries.insert(entry_id.clone(), delivery.clone());
        }
        if record.origin != Some(MessageOrigin::Agent) || self.senders.contains_key(entry_id) {
            return;
        }
        let sent = match (&record.sender, tcode_core::notice::host_notice(text)) {
            (Some(sender), _) => Some(Sent::Thread(sender.clone())),
            (None, Some(notice)) => Self::notice_sender(&notice),
            (None, None) => self.unpaired.pop().map(Sent::Thread),
        };
        if let Some(sent) = sent {
            self.senders.insert(entry_id.clone(), sent);
        }
    }

    fn index_action(&mut self, owner: &str, at: Option<u64>, control: &agent::ControlAction) {
        let receipt = match control.action.as_str() {
            action::MESSAGE_DELIVERED => Receipt::Delivered {
                how: control.delivery,
                at,
            },
            action::MESSAGE_DROPPED => Receipt::Dropped { at },
            action::SEND_QUEUED | action::SEND_STEERED | action::SEND_SCHEDULED
                if control.actor_thread_id != owner && control.message_id.is_none() =>
            {
                self.unpaired.push(ThreadRef {
                    thread_id: control.actor_thread_id.clone(),
                    title: control.actor_title.clone(),
                    machine: control.actor_machine.clone(),
                });
                return;
            }
            _ => return,
        };
        if let Some(message_id) = &control.message_id {
            self.receipts.insert(message_id.clone(), receipt);
        }
    }

    fn notice_sender(notice: &HostNotice) -> Option<Sent> {
        match notice {
            HostNotice::Orchestrate(callbacks) => callbacks.first().map(|callback| {
                Sent::Thread(ThreadRef {
                    thread_id: callback.child_id.clone(),
                    title: callback.title.clone(),
                    machine: callback.machine.clone(),
                })
            }),
            HostNotice::Control(messages) => {
                let message = messages.first()?;
                if tcode_core::notice::terminal_notice(message).is_some() {
                    return Some(Sent::Tcode);
                }
                let thread = tcode_core::notice::control_thread(message)?;
                Some(Sent::Thread(ThreadRef {
                    thread_id: thread.thread_id.to_owned(),
                    title: thread.title,
                    machine: thread.machine.map(str::to_owned),
                }))
            }
            HostNotice::PullRequest { .. }
            | HostNotice::ReportReminder
            | HostNotice::HandOver { .. } => Some(Sent::Tcode),
        }
    }
}

struct HeldPage {
    records: usize,
    end: u64,
    tail: bool,
}

impl HeldHistory {
    pub(super) fn new(owner: &str, from: u64, end: u64, records: Vec<StoredEvent>) -> Self {
        let mut held = Self {
            from,
            end,
            records,
            pages: Vec::new(),
            attribution: Attribution::default(),
            owner: owner.to_owned(),
        };
        held.rebuild_attribution();
        held
    }

    pub(super) fn extend(&mut self, records: Vec<StoredEvent>, end: u64) {
        for record in &records {
            self.attribution.index(&self.owner, record);
        }
        self.records.extend(records);
        self.end = end;
    }

    fn prepend(&mut self, records: Vec<StoredEvent>, from: u64, tail: bool) {
        self.pages.push(HeldPage {
            records: records.len(),
            end: self.from,
            tail,
        });
        self.records.splice(0..0, records);
        self.from = from;
        self.rebuild_attribution();
    }

    fn restore_withheld(&mut self, row: u64, record: StoredEvent) -> bool {
        let Some(held) = self.records.iter_mut().find(|held| {
            matches!(
                held.event,
                agent::AgentEvent::RecordWithheld { row: Some(at), .. } if at == row
            )
        }) else {
            return false;
        };
        *held = record;
        self.rebuild_attribution();
        true
    }

    fn rebuild_attribution(&mut self) {
        self.attribution = Attribution::default();
        for record in &self.records {
            self.attribution.index(&self.owner, record);
        }
    }

    fn holds_pages_above_tail(&self) -> bool {
        self.pages.last().is_some_and(|page| !page.tail)
    }

    pub(super) fn drop_pages_above_tail(&mut self) -> bool {
        let mut dropped = 0;
        while let Some(page) = self.pages.pop_if(|page| !page.tail) {
            dropped += page.records;
            self.from = page.end;
        }
        if dropped > 0 {
            self.records.drain(..dropped);
            self.rebuild_attribution();
        }
        dropped > 0
    }
}

impl WorkspaceStore {
    pub(crate) fn read_withheld_record(
        &self,
        session_id: String,
        row: u64,
        cx: &mut App,
    ) -> Task<Result<StoredEvent, String>> {
        let host = self.host.clone();
        cx.spawn(async move |cx| {
            let mut transfer =
                host.read_original(tcode_protocol::OriginalTarget::Record { session_id, row });
            let mut json = Vec::new();
            while let Some(block) = transfer.read().await.map_err(|error| error.message)? {
                json.try_reserve(block.len())
                    .map_err(|error| error.to_string())?;
                json.extend_from_slice(&block);
            }
            cx.background_executor()
                .spawn(async move {
                    serde_json::from_slice::<StoredEvent>(&json).map_err(|error| error.to_string())
                })
                .await
        })
    }

    pub(crate) fn restore_withheld_record(
        &mut self,
        session_id: &str,
        row: u64,
        record: StoredEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.threads.get_mut(session_id) else {
            return;
        };
        if !thread
            .history
            .as_mut()
            .is_some_and(|held| held.restore_withheld(row, record))
        {
            return;
        }
        let mut timeline = thread.fold_held_records();
        thread.settle_running_turn(&mut timeline);
        thread.adopt_fold(timeline);
        cx.notify();
    }

    pub(crate) fn history_available_for(&self, session_id: Option<&str>) -> bool {
        self.thread(session_id)
            .and_then(|thread| thread.history.as_ref())
            .is_some_and(|held| held.from > 0)
    }

    pub(crate) fn history_loading_for(&self, session_id: Option<&str>) -> bool {
        self.thread(session_id)
            .is_some_and(|thread| thread.history_task.is_some() && thread.history_error.is_none())
    }

    pub(crate) fn history_error_for(&self, session_id: Option<&str>) -> Option<&str> {
        self.thread(session_id)?.history_error.as_deref()
    }

    pub(crate) fn load_earlier_history(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.load_history_pages(session_id, false, cx);
    }

    pub(super) fn load_pending_chat_history(&mut self, cx: &mut Context<Self>) {
        let Some((session_id, turn)) = self.pending_chat_turn.clone() else {
            return;
        };
        let wanted = self.threads.get(&session_id).is_some_and(|thread| {
            thread.open && thread.history_error.is_none() && turn < thread.turn_offset
        });
        if wanted {
            self.load_history_pages(&session_id, false, cx);
        }
    }

    pub(crate) fn history_window_changes_for(
        &self,
        session_id: Option<&str>,
        screens: f32,
        following_tail: bool,
    ) -> bool {
        let Some(session_id) = session_id else {
            return false;
        };
        if self.session_loading_for(session_id) || !screens.is_finite() {
            return false;
        }
        let Some(thread) = self.threads.get(session_id) else {
            return false;
        };
        let records = thread.history.as_ref().map_or(0, |held| held.records.len());
        thread.history_logged_records != Some(records)
            || self.wants_history_page(session_id, screens)
            || Self::history_trim_changes(thread, following_tail)
    }

    pub(crate) fn wants_history_page(&self, session_id: &str, screens: f32) -> bool {
        screens < HISTORY_WINDOW_SCREENS
            && self
                .threads
                .get(session_id)
                .is_some_and(|thread| thread.history_error.is_none())
            && self.history_page_loadable(session_id)
    }

    fn history_trim_changes(thread: &ThreadReplica, following_tail: bool) -> bool {
        if following_tail {
            thread.history_trim.is_none()
                && thread
                    .history
                    .as_ref()
                    .is_some_and(HeldHistory::holds_pages_above_tail)
        } else {
            thread.history_trim.is_some()
        }
    }

    pub(crate) fn update_history_window_for(
        &mut self,
        session_id: Option<&str>,
        screens: f32,
        following_tail: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = session_id else {
            return;
        };
        if self.session_loading_for(session_id) || !screens.is_finite() {
            return;
        }
        let session_id = session_id.to_owned();
        let wants_page = self.wants_history_page(&session_id, screens);
        let Some(thread) = self.threads.get_mut(&session_id) else {
            return;
        };
        let records = thread.history.as_ref().map_or(0, |held| held.records.len());
        if thread.history_logged_records != Some(records) {
            log::debug!(
                "history-window session={session_id:?} records_loaded={} screens_covered={:.2} pages_fetched={}",
                records,
                screens.max(0.),
                thread.history_pages_fetched
            );
            thread.history_logged_records = Some(records);
        }
        if wants_page {
            self.load_history_pages(&session_id, following_tail, cx);
        }
        let Some(thread) = self.threads.get_mut(&session_id) else {
            return;
        };
        if !Self::history_trim_changes(thread, following_tail) {
            return;
        }
        if !following_tail {
            thread.history_trim = None;
        } else {
            let generation = thread.generation;
            thread.history_trim = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HISTORY_TRIM_DELAY).await;
                let _ = this.update(cx, |store, cx| {
                    let open = store
                        .threads
                        .get_mut(&session_id)
                        .filter(|thread| thread.generation == generation);
                    if let Some(thread) = open {
                        thread.history_trim = None;
                        store.drop_pages_above_tail(&session_id);
                        cx.notify();
                    }
                });
            }));
        }
    }

    fn drop_pages_above_tail(&mut self, session_id: &str) {
        let Some(thread) = self.threads.get_mut(session_id) else {
            return;
        };
        if thread.history_task.is_some() || thread.catching_up {
            return;
        }
        let Some(held) = thread.history.as_mut() else {
            return;
        };
        if !held.drop_pages_above_tail() {
            return;
        }
        let previous_turns = thread
            .timeline
            .as_ref()
            .map_or(0, |timeline| timeline.turns.len());
        let mut timeline = thread.fold_held_records();
        thread.turn_offset += previous_turns.saturating_sub(timeline.turns.len());
        thread.settle_running_turn(&mut timeline);
        thread.adopt_fold(timeline);
    }

    fn history_page_loadable(&self, session_id: &str) -> bool {
        self.threads.get(session_id).is_some_and(|thread| {
            thread.history_task.is_none()
                && thread.history.as_ref().is_some_and(|held| held.from > 0)
                && thread.timeline.is_some()
                && thread.status.is_some()
        }) && self.baseline_topics.contains(&Topic::SessionEvents {
            session_id: session_id.to_owned(),
        })
    }

    fn load_history_pages(&mut self, session_id: &str, tail: bool, cx: &mut Context<Self>) {
        if !self.history_page_loadable(session_id) {
            return;
        }
        let host = self.host.clone();
        let thread = self.threads.get_mut(session_id).expect("loadable thread");
        let before = thread.history.as_ref().expect("loadable history").from;
        let generation = thread.generation;
        thread.history_error = None;
        let session_id = session_id.to_owned();
        thread.history_task = Some(cx.spawn(async move |this, cx| {
            let result = host
                .query(Query::SessionHistoryPage {
                    session_id: session_id.clone(),
                    before,
                    limit: tcode_protocol::SESSION_HISTORY_RECORDS as u32,
                })
                .await;
            let failed = this.update(cx, |store, cx| {
                let Some(thread) = store
                    .threads
                    .get_mut(&session_id)
                    .filter(|thread| thread.generation == generation)
                else {
                    return false;
                };
                match result {
                    Ok(QueryResponse::SessionHistoryPage { end, .. })
                        if end != before
                            || thread.history.as_ref().map(|held| held.from) != Some(before) => {}
                    Ok(QueryResponse::SessionHistoryPage { records, from, .. }) => {
                        thread.history_pages_fetched += 1;
                        let previous_turns = thread
                            .timeline
                            .as_ref()
                            .map_or(0, |timeline| timeline.turns.len());
                        thread
                            .history
                            .as_mut()
                            .expect("held window checked above")
                            .prepend(records, from, tail);
                        let mut timeline = thread.fold_held_records();
                        thread.turn_offset = thread
                            .turn_offset
                            .saturating_sub(timeline.turns.len().saturating_sub(previous_turns));
                        thread.settle_running_turn(&mut timeline);
                        thread.adopt_fold(timeline);
                    }
                    Err(error) => {
                        log::warn!("Earlier history page failed for {session_id} before {before}: {error:?}");
                        thread.history_error = Some(error.message);
                    }
                    Ok(other) => {
                        thread.history_error =
                            Some(format!("unexpected history page response: {other:?}"));
                    }
                }
                let failed = thread.history_error.is_some();
                if !failed {
                    thread.history_task = None;
                    store.load_pending_chat_history(cx);
                }
                cx.notify();
                failed
            }).unwrap_or(false);
            if !failed {
                return;
            }
            cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
            let _ = this.update(cx, |store, cx| {
                let Some(thread) = store
                    .threads
                    .get_mut(&session_id)
                    .filter(|thread| thread.generation == generation)
                else {
                    return;
                };
                thread.history_task = None;
                thread.history_error = None;
                store.load_pending_chat_history(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }
}
