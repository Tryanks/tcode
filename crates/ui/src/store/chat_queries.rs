use super::*;
use crate::material::StatusTone;
use history::Sent;
use tcode_core::control::{RemoteChild, RemoteChildState};
use tcode_core::session::{MessageDelivery, MessageOrigin, ThreadRef};
use tcode_core::settlement::{AgentExecution, AgentReport};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MessageSource {
    User(Option<String>),
    Thread(ThreadRef),
    Lead(ThreadRef),
    Tcode,
    UnknownThread,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Arrival {
    Stored(String),
    Queued,
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Attention {
    Approval,
    Answer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SubThreadState {
    Unreachable,
    MachineLeft,
    Starting,
    Cancelled,
    Settled,
    NeedsApproval,
    Asking,
    Working,
    Background,
    Queued,
    Waiting,
    Failed,
    Interrupted,
    Reported,
    Unreported,
    Stalled,
    Ended,
    Started,
    Completed,
    Declined,
}

struct Facts {
    starting: bool,
    cancelled: bool,
    settled: bool,
    attention: Option<Attention>,
    execution: Option<AgentExecution>,
    report: AgentReport,
    subagent: bool,
}

impl SubThreadState {
    pub(crate) const SUMMARY_ORDER: [Self; 12] = [
        Self::NeedsApproval,
        Self::Asking,
        Self::Working,
        Self::Background,
        Self::Starting,
        Self::Queued,
        Self::Waiting,
        Self::Reported,
        Self::Failed,
        Self::Interrupted,
        Self::Unreported,
        Self::Stalled,
    ];

    pub(crate) fn of(
        status: Option<&tcode_protocol::AgentStatus>,
        meta: Option<&SessionMeta>,
        attention: Option<Attention>,
        starting: bool,
        subagent: bool,
    ) -> Self {
        Self::decide(Facts {
            starting,
            cancelled: meta.is_some_and(|meta| meta.cancelled_at.is_some())
                || status.is_some_and(|status| status.execution == AgentExecution::Cancelled),
            settled: meta.is_some_and(SessionMeta::is_settled),
            attention,
            execution: status.map(|status| status.execution),
            report: status.map_or_else(
                || meta.map_or(AgentReport::None, SessionMeta::report),
                |status| status.report,
            ),
            subagent,
        })
    }

    pub(crate) fn of_remote(
        child: &RemoteChild,
        standing: crate::machines::Standing,
        status: Option<&tcode_protocol::AgentStatus>,
        meta: Option<&SessionMeta>,
        attention: Option<Attention>,
    ) -> Self {
        let execution = match standing {
            crate::machines::Standing::Unreachable => return Self::Unreachable,
            crate::machines::Standing::MachineLeft => return Self::MachineLeft,
            crate::machines::Standing::Execution(execution) => execution,
        };
        let report = match (status, meta) {
            (Some(status), _) => status.report,
            (None, Some(meta)) => meta.report(),
            (None, None) if child.report_taken.is_some() => AgentReport::Reported,
            (None, None) => match child.state {
                RemoteChildState::Reported => AgentReport::Reported,
                RemoteChildState::Failed => AgentReport::Failed,
                RemoteChildState::Running if child.subagent => AgentReport::Expected,
                _ => AgentReport::None,
            },
        };
        Self::decide(Facts {
            starting: false,
            cancelled: child.state == RemoteChildState::Cancelled
                || execution == AgentExecution::Cancelled
                || meta.is_some_and(|meta| meta.cancelled_at.is_some()),
            settled: child.state == RemoteChildState::Settled
                || meta.is_some_and(SessionMeta::is_settled),
            attention,
            execution: Some(execution),
            report,
            subagent: child.subagent,
        })
    }

    pub(crate) fn of_item(
        status: agent::ItemStatus,
        background: bool,
        attention: Option<Attention>,
    ) -> Self {
        match (attention, status) {
            (Some(Attention::Approval), agent::ItemStatus::InProgress) => Self::NeedsApproval,
            (Some(Attention::Answer), agent::ItemStatus::InProgress) => Self::Asking,
            (_, agent::ItemStatus::InProgress) if background => Self::Background,
            (_, agent::ItemStatus::InProgress) => Self::Working,
            (_, agent::ItemStatus::Completed) => Self::Completed,
            (_, agent::ItemStatus::Failed) => Self::Failed,
            (_, agent::ItemStatus::Interrupted) => Self::Interrupted,
            (_, agent::ItemStatus::Declined) => Self::Declined,
        }
    }

    fn decide(facts: Facts) -> Self {
        let report = facts.report;
        match facts.execution {
            _ if facts.starting => Self::Starting,
            _ if facts.cancelled => Self::Cancelled,
            _ if facts.settled => Self::Settled,
            _ if facts.attention == Some(Attention::Approval) => Self::NeedsApproval,
            _ if facts.attention == Some(Attention::Answer) => Self::Asking,
            Some(AgentExecution::Working) => Self::Working,
            Some(AgentExecution::Background) => Self::Background,
            Some(AgentExecution::Waiting) => Self::Waiting,
            Some(AgentExecution::Failed) => Self::Failed,
            _ if report == AgentReport::Failed => Self::Failed,
            Some(AgentExecution::Interrupted) => Self::Interrupted,
            _ => match report {
                AgentReport::Reported => Self::Reported,
                AgentReport::Unreported => Self::Unreported,
                AgentReport::Expected => Self::Stalled,
                AgentReport::None if facts.subagent => Self::Ended,
                AgentReport::None | AgentReport::Failed => Self::Started,
            },
        }
    }

    pub(crate) fn label(self) -> SmolStr {
        tr_s!(match self {
            Self::Unreachable => "machines.dispatch.unreachable",
            Self::MachineLeft => "machines.dispatch.machine_left",
            Self::Starting => "agents.state_starting",
            Self::Cancelled => "agents.state_cancelled",
            Self::Settled => "agents.state_settled",
            Self::NeedsApproval => "agents.state_needs_approval",
            Self::Asking => "agents.state_asking",
            Self::Working => "agents.state_working",
            Self::Background => "agents.state_background",
            Self::Queued => "agents.state_queued",
            Self::Waiting => "agents.state_waiting",
            Self::Failed => "agents.state_failed",
            Self::Interrupted => "agents.state_interrupted",
            Self::Reported => "agents.state_reported",
            Self::Unreported => "agents.state_unreported",
            Self::Stalled => "agents.state_stalled",
            Self::Ended => "agents.state_ended",
            Self::Started => "agents.state_started",
            Self::Completed => "agents.state_finished",
            Self::Declined => "tools.status.declined",
        })
        .into()
    }

    pub(crate) fn tone(self) -> Option<StatusTone> {
        match self {
            Self::Starting | Self::Working | Self::Background => Some(StatusTone::Info),
            Self::NeedsApproval
            | Self::Asking
            | Self::Interrupted
            | Self::Unreported
            | Self::Stalled => Some(StatusTone::Warning),
            Self::Failed => Some(StatusTone::Danger),
            Self::Reported | Self::Completed => Some(StatusTone::Success),
            Self::Unreachable
            | Self::MachineLeft
            | Self::Cancelled
            | Self::Settled
            | Self::Queued
            | Self::Waiting
            | Self::Ended
            | Self::Started
            | Self::Declined => None,
        }
    }

    pub(crate) fn running(self) -> bool {
        matches!(
            self,
            Self::Starting
                | Self::Working
                | Self::Background
                | Self::Waiting
                | Self::NeedsApproval
                | Self::Asking
        )
    }

    pub(crate) fn settles(self) -> bool {
        matches!(
            self,
            Self::Failed
                | Self::Interrupted
                | Self::Reported
                | Self::Unreported
                | Self::Stalled
                | Self::Ended
        )
    }

    pub(crate) fn dot(self, cx: &ClientUi) -> fuju::Color {
        self.tone()
            .map_or(cx.theme().muted_foreground, |tone| tone.mark(cx))
    }

    pub(crate) fn chip(self, cx: &ClientUi) -> crate::scene::Block {
        let label = self.label();
        let Some(tone) = self.tone() else {
            return crate::material::quiet_status_chip(label, cx);
        };
        let glyph = match self {
            Self::Starting | Self::Working => crate::widgets::Spinner::new()
                .color(tone.foreground(cx))
                .widget(),
            Self::Background => crate::widgets::BreathingDot::new(tone.mark(cx)).widget(),
            _ => crate::material::status_chip_dot(tone.mark(cx)).widget(),
        };
        crate::material::status_chip_surface(cx)
            .child(glyph)
            .child(fade_text(label))
    }
}

impl WorkspaceStore {
    pub(crate) fn message_source_for(
        &self,
        session_id: Option<&str>,
        entry_id: &str,
        cx: &ClientUi,
    ) -> Option<MessageSource> {
        let held = self
            .watched(session_id, Part::Timeline, cx)?
            .history
            .as_ref()?;
        let attribution = &held.attribution;
        let author = attribution.authors.get(entry_id)?;
        let meta = session_id.and_then(|id| self.thread_meta(id));
        let origin = attribution
            .origins
            .get(entry_id)
            .copied()
            .unwrap_or_else(|| {
                MessageOrigin::legacy(meta.is_some_and(|meta| meta.parent_session_id.is_some()))
            });
        match origin {
            MessageOrigin::Human => {
                return Some(MessageSource::User(self.byline(attribution, author)));
            }
            MessageOrigin::Server => return Some(MessageSource::Tcode),
            MessageOrigin::Agent => {}
        }
        let brief = held.from == 0 && attribution.first_message.as_deref() == Some(entry_id);
        let lead = meta.filter(|_| brief).and_then(|meta| self.lead_of(meta));
        Some(match (attribution.senders.get(entry_id), lead) {
            (Some(Sent::Thread(sender)), Some(lead)) if sender.thread_id == lead.thread_id => {
                MessageSource::Lead(ThreadRef {
                    title: Some(lead.title)
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| sender.title.clone()),
                    ..lead
                })
            }
            (Some(Sent::Thread(sender)), _) => MessageSource::Thread(sender.clone()),
            (Some(Sent::Tcode), _) => MessageSource::Tcode,
            (None, Some(lead)) => MessageSource::Lead(lead),
            (None, None) => MessageSource::UnknownThread,
        })
    }

    fn lead_of(&self, meta: &SessionMeta) -> Option<ThreadRef> {
        if let Some(parent) = &meta.parent_session_id {
            let title = self
                .thread_meta(parent)
                .or_else(|| {
                    self.archived_sessions()
                        .iter()
                        .find(|archived| &archived.id == parent)
                })
                .map(|parent| parent.title.clone())
                .unwrap_or_default();
            return Some(ThreadRef {
                thread_id: parent.clone(),
                title,
                machine: None,
            });
        }
        meta.remote_parent.as_ref().map(|parent| ThreadRef {
            thread_id: parent.thread_id.clone(),
            title: parent.title.clone(),
            machine: Some(parent.machine.clone()),
        })
    }

    fn byline(
        &self,
        attribution: &history::Attribution,
        author: &Option<tcode_core::session::Author>,
    ) -> Option<String> {
        let own_id = self
            .client_host
            .as_ref()
            .and_then(|host| host.device_id().ok());
        let other = author.as_ref().map_or(!self.scope.is_full(), |author| {
            own_id.as_deref() != Some(author.device_id.as_str())
        });
        (attribution.distinct_authors.len() > 1 || other).then(|| {
            author
                .as_ref()
                .map(|author| author.name.clone())
                .unwrap_or_else(|| tr_s!("member.owner"))
        })
    }

    pub(crate) fn message_delivery_for(
        &self,
        session_id: Option<&str>,
        entry_id: &str,
        cx: &ClientUi,
    ) -> Option<MessageDelivery> {
        self.watched(session_id, Part::Timeline, cx)?
            .history
            .as_ref()?
            .attribution
            .deliveries
            .get(entry_id)
            .cloned()
    }

    pub(crate) fn message_receipt_for(
        &self,
        session_id: Option<&str>,
        message_id: &str,
        cx: &ClientUi,
    ) -> Option<history::Receipt> {
        self.watched(session_id, Part::Timeline, cx)?
            .history
            .as_ref()?
            .attribution
            .receipts
            .get(message_id)
            .copied()
    }

    pub(crate) fn message_arrival_for(
        &self,
        session_id: Option<&str>,
        message_id: &str,
        cx: &ClientUi,
    ) -> Option<Arrival> {
        let held = self
            .watched(session_id, Part::Timeline, cx)?
            .history
            .as_ref()?;
        if let Some(entry_id) = held.attribution.arrivals.get(message_id) {
            return Some(Arrival::Stored(entry_id.clone()));
        }
        let queued = self
            .thread_status(session_id, cx)?
            .queued_messages
            .iter()
            .any(|queued| queued.message_id.as_deref() == Some(message_id));
        if queued {
            return Some(Arrival::Queued);
        }
        let withheld = held.records.iter().any(|record| {
            matches!(record.event, agent::AgentEvent::RecordWithheld { .. })
                && record
                    .delivery
                    .as_ref()
                    .and_then(|delivery| delivery.message_id.as_deref())
                    == Some(message_id)
        });
        (!withheld).then_some(Arrival::Lost)
    }

    pub fn with_timeline_for<R>(
        &self,
        session_id: Option<&str>,
        read: impl FnOnce(&Timeline) -> R,
        cx: &ClientUi,
    ) -> Option<R> {
        self.thread_timeline(session_id, cx).map(read)
    }

    pub fn with_entries_for<R>(
        &self,
        session_id: Option<&str>,
        read: impl FnOnce(&Timeline) -> R,
        cx: &ClientUi,
    ) -> Option<R> {
        self.watched(session_id, Part::Entries, cx)?
            .timeline
            .as_ref()
            .map(read)
    }

    pub(crate) fn entries_revision_for(
        &self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> Option<u64> {
        Some(self.thread(session_id)?.watch(Part::Entries, cx))
    }

    pub(crate) fn timeline_revision_for(
        &self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> Option<u64> {
        Some(self.thread(session_id)?.watch(Part::Timeline, cx))
    }

    pub(crate) fn timeline_folds_for(&self, session_id: Option<&str>) -> u64 {
        self.thread(session_id).map_or(0, |thread| thread.folds)
    }

    pub(crate) fn pending_chat_turn(&self, session_id: &str) -> Option<usize> {
        let turn_offset = self.threads.get(session_id)?.turn_offset;
        self.pending_chat_turn
            .as_ref()
            .filter(|(id, _)| id == session_id)
            .and_then(|(_, turn)| turn.checked_sub(turn_offset))
    }

    pub(crate) fn take_pending_chat_turn(&mut self, session_id: &str, turn: usize) {
        let turn_offset = self
            .threads
            .get(session_id)
            .map_or(0, |thread| thread.turn_offset);
        if self.pending_chat_turn.as_ref() == Some(&(session_id.to_string(), turn + turn_offset)) {
            self.pending_chat_turn = None;
        }
    }

    pub fn draft_text_for(&self, session_id: Option<&str>, cx: &ClientUi) -> Option<&str> {
        let status = self
            .thread_status(session_id, cx)
            .filter(|status| status.draft)?;
        Some(
            self.index_replica
                .0
                .iter()
                .find(|meta| meta.id == status.session_id)
                .and_then(|meta| meta.draft_text.as_deref())
                .unwrap_or_default(),
        )
    }

    pub(crate) fn native_subagent_readonly_for(
        &self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> bool {
        self.thread_status(session_id, cx)
            .is_some_and(|status| status.conversation_read_only)
    }

    pub fn composer_state_for(&self, session_id: Option<&str>, cx: &ClientUi) -> ComposerState {
        let mut state = snapshots::composer_state(
            self.thread_status(session_id, cx),
            &self.settings_replica,
            &self.providers_replica,
        );
        state.space_policy = self.space_policy.clone();
        state
    }

    pub fn append_to_composer(&mut self, session_id: String, text: String, cx: &mut ModelCx<Self>) {
        let pending = self.composer_appends.entry(session_id).or_default();
        if !pending.is_empty() {
            pending.push_str("\n\n");
        }
        pending.push_str(&text);
        cx.emit(StoreChange {
            topic: TopicKind::SessionStatus,
        });
        cx.changed();
    }

    pub fn composer_text_waiting_for(&self, session_id: Option<&str>, cx: &ClientUi) -> bool {
        self.thread_status(session_id, cx).is_some_and(|status| {
            self.composer_appends.contains_key(&status.session_id)
                || self.native_rewind_prefills.contains_key(&status.session_id)
        })
    }

    pub fn take_composer_append_for(
        &mut self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> Option<String> {
        let session_id = self.thread_status(session_id, cx)?.session_id.clone();
        self.composer_appends.remove(&session_id)
    }

    pub fn take_native_rewind_prefill_for(
        &mut self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> Option<RewindPrefill> {
        let session_id = self.thread_status(session_id, cx)?.session_id.clone();
        self.native_rewind_prefills.remove(&session_id)
    }

    pub fn with_terminal_workspace_for<R>(
        &self,
        session_id: Option<&str>,
        read: impl FnOnce(&TerminalWorkspace) -> R,
        cx: &ClientUi,
    ) -> Option<R> {
        let status = self.thread_status(session_id, cx)?;
        let workspace = TerminalWorkspace::from_replica(status, |id| self.client_terminal(id));
        Some(read(&workspace))
    }

    pub(crate) fn offers_terminal(
        &self,
        session_id: Option<&str>,
        terminal_id: u64,
        cx: &ClientUi,
    ) -> bool {
        self.space_allows(|policy| policy.terminals)
            && self.thread_status(session_id, cx).is_some_and(|status| {
                let mut listed = status.terminals.iter().chain(&status.command_terminals);
                listed.any(|tab| tab.id == terminal_id)
            })
    }

    pub(crate) fn runs_a_command(
        &self,
        session_id: Option<&str>,
        terminal_id: u64,
        cx: &ClientUi,
    ) -> bool {
        self.thread_status(session_id, cx).is_some_and(|status| {
            let mut commands = status.command_terminals.iter();
            commands.any(|tab| tab.id == terminal_id)
        })
    }

    pub(crate) fn timeline_settled_for(&self, session_id: &str) -> bool {
        self.threads.get(session_id).is_some_and(|thread| {
            thread.timeline.is_some() && thread.status.is_some() && !thread.catching_up
        })
    }

    pub(crate) fn session_loading_for(&self, session_id: &str) -> bool {
        self.threads
            .get(session_id)
            .is_none_or(|thread| thread.timeline.is_none() || thread.status.is_none())
    }

    pub fn chat_active_session_for(
        &self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> Option<(String, PathBuf, bool)> {
        self.thread_status(session_id, cx)
            .map(|status| (status.title.clone(), status.cwd.clone(), status.draft))
            .or_else(|| {
                let id = session_id?;
                self.index_replica
                    .0
                    .iter()
                    .find(|meta| meta.id == id)
                    .map(|meta| (meta.title.clone(), meta.cwd.clone(), false))
            })
            .or_else(|| {
                (!self.delivery_messages_for(session_id, cx).is_empty())
                    .then(|| (tr_s!("chat.waiting_connection"), PathBuf::new(), false))
            })
    }

    pub fn chat_requested_model_for(
        &self,
        session_id: Option<&str>,
        turn: usize,
        cx: &ClientUi,
    ) -> Option<String> {
        let status = self.thread_status(session_id, cx)?;
        let pair = self
            .thread_meta(session_id?)
            .and_then(|meta| meta.dual.as_ref());
        let Some((dual, pair)) = status.dual.as_ref().zip(pair) else {
            return status.requested_model.clone();
        };
        let owner = self
            .thread_timeline(session_id, cx)?
            .dual_role_at(&pair.id, turn);
        dual_seat(dual, owner).model.clone()
    }

    pub fn chat_turn_changes_for(
        &self,
        session_id: Option<&str>,
        turn: usize,
        cx: &ClientUi,
    ) -> (Vec<agent::FileChange>, agent::ChangeCompleteness) {
        self.with_timeline_for(
            session_id,
            |timeline| {
                timeline
                    .turns
                    .get(turn)
                    .and_then(|turn| turn.changes.as_ref())
                    .map(|changes| (changes.changes.clone(), changes.completeness))
            },
            cx,
        )
        .flatten()
        .unwrap_or((Vec::new(), agent::ChangeCompleteness::Partial))
    }

    pub fn chat_rewind_target_for(
        &self,
        session_id: Option<&str>,
        turn: usize,
        steer: Option<&str>,
        cx: &ClientUi,
    ) -> Option<RewindTarget> {
        let status = self
            .thread_status(session_id, cx)
            .filter(|_| !self.view_only)?;
        let mut rewind = status.rewind.clone()?;
        let absolute = self.absolute_turn_for(session_id, turn);
        let (checkpoint_id, later_turns, started, returns, undo_open) = self.with_timeline_for(
            session_id,
            |timeline| {
                let undo_open = timeline.entries.iter().any(|entry| {
                    matches!(
                        &entry.content,
                        tcode_core::session::EntryContent::Rewound(rewound)
                            if rewound.undo_token.is_some()
                    )
                });
                let returns = match steer {
                    None => timeline.rewind_return(turn, absolute),
                    Some(_) => timeline.left_session(turn).map(|_| None),
                }
                .map(|returns| {
                    returns.map(|to| {
                        let harness = self.harness_name(
                            to.session.acp_agent.as_deref(),
                            to.session.profile.as_deref(),
                            to.provider,
                        );
                        let left = (!to.harness_rewinds).then(|| to.session.id.clone());
                        (harness, left)
                    })
                });
                if returns == Some(None) {
                    return None;
                }
                let meta = timeline.turns.get(turn)?;
                let returns = returns.flatten();
                let left = returns.as_ref().and_then(|(_, left)| left.clone());
                let checkpoint = match steer {
                    None => left.or_else(|| meta.provider_checkpoint_id.clone()),
                    Some(steer) => meta
                        .steer_checkpoints
                        .iter()
                        .find(|(id, _)| id == steer)
                        .map(|(_, checkpoint)| checkpoint.clone()),
                }?;
                let opened: HashSet<usize> = timeline
                    .entries
                    .iter()
                    .filter(|entry| {
                        entry.turn >= turn
                            && matches!(
                                entry.content,
                                tcode_core::session::EntryContent::Item(
                                    agent::ItemContent::UserMessage { .. }
                                )
                            )
                    })
                    .map(|entry| entry.turn)
                    .collect();
                let later = opened.len() - usize::from(steer.is_some() && opened.contains(&turn));
                Some((
                    checkpoint,
                    later,
                    meta.start_ts,
                    returns.map(|(harness, left)| (harness, left.is_some())),
                    undo_open,
                ))
            },
            cx,
        )??;
        let undoes_hand_over = rewind.undoes_hand_over(absolute, steer.is_some());
        let one_session = status.dual.is_none()
            && (!undoes_hand_over || returns.as_ref().is_some_and(|(_, opened)| *opened));
        let across_sessions = !one_session && (undoes_hand_over || returns.is_some());
        if returns.is_some() || across_sessions {
            rewind = tcode_protocol::RewindStatus {
                modes: vec![tcode_core::session::RewindReturn::MODE],
                first_turn_conversation: true,
                steer_targets: false,
                later_history: agent::LaterHistory::Truncated,
                preview: agent::RewindPreviewKind::None,
                restores_command_edits: false,
                ..rewind
            };
        }
        let modes: Vec<agent::RewindMode> = rewind
            .modes
            .iter()
            .copied()
            .filter(|&mode| rewind.offers(mode, absolute, steer.is_some()))
            .collect();
        if modes.is_empty() {
            return None;
        }
        let since = started.map(|ms| ms / 1000);
        let delegated_after = self
            .index_replica
            .0
            .iter()
            .filter(|meta| {
                meta.parent_session_id.as_deref() == Some(status.session_id.as_str())
                    && since.is_some_and(|since| meta.created_at >= since)
            })
            .count();
        let returns = returns.filter(|_| one_session);
        let returning = returns.is_some();
        let harness = returns.map_or_else(
            || self.harness_name_for(session_id, cx),
            |(harness, _)| harness,
        );
        Some(RewindTarget {
            returns: returning,
            undoes_hand_over,
            in_progress: rewind
                .pending
                .as_ref()
                .is_some_and(|pending| !pending.undo && pending.checkpoint_id == checkpoint_id),
            checkpoint_id,
            modes,
            later_turns,
            undo_open,
            delegated_after,
            queued: status.queued_messages.len(),
            turn_running: status.activity.turn_running,
            worktree: status.worktree.is_some(),
            harness,
            rewind,
        })
    }

    pub fn chat_fork_target_for(
        &self,
        session_id: Option<&str>,
        turn: usize,
        cx: &ClientUi,
    ) -> Option<ForkTarget> {
        let fork = self
            .thread_status(session_id, cx)
            .filter(|_| !self.view_only)?
            .fork_at?;
        let checkpoint_id = self.with_timeline_for(
            session_id,
            |timeline| {
                if fork.left_only && timeline.left_session(turn).is_none() {
                    return None;
                }
                timeline.fork_edge(turn)?;
                Some(timeline.turns[turn].provider_checkpoint_id.clone())
            },
            cx,
        )??;
        Some(ForkTarget {
            turn: self.absolute_turn_for(session_id, turn),
            checkpoint_id,
            blocked: fork.blocked,
        })
    }

    pub(crate) fn client_id(&self) -> &str {
        self.preview.client_id()
    }

    pub fn harness_name_for(&self, session_id: Option<&str>, cx: &ClientUi) -> String {
        let Some(status) = self.thread_status(session_id, cx) else {
            return tr_s!("providers.harness.unnamed");
        };
        self.harness_name(
            status.acp_agent_id.as_deref(),
            status.requested_profile_id.as_deref(),
            status.provider,
        )
    }

    pub fn harness_name_of(&self, meta: &SessionMeta) -> String {
        self.harness_name(
            meta.acp_agent_id.as_deref(),
            meta.profile_id.as_deref(),
            meta.provider,
        )
    }

    pub(super) fn harness_name(
        &self,
        acp_agent_id: Option<&str>,
        profile_id: Option<&str>,
        provider: agent::ProviderKind,
    ) -> String {
        acp_agent_id
            .and_then(|id| self.installed_acp_agent(id))
            .map(|agent| agent.name)
            .unwrap_or_else(|| {
                self.provider_profile_display_name(
                    profile_id
                        .unwrap_or(tcode_core::settings::Settings::builtin_profile_id(provider)),
                )
            })
    }

    pub fn preview_rewind_for(
        &self,
        session_id: String,
        turn: usize,
        steer: Option<String>,
        checkpoint_id: String,
        mode: agent::RewindMode,
        cx: &mut ClientUi,
    ) -> Task<Result<agent::RewindPreviewResult, String>> {
        let command = self.command(
            Command::PreviewRewind {
                turn: self.absolute_turn_for(Some(&session_id), turn),
                session_id,
                steer,
                checkpoint_id: Some(checkpoint_id),
                mode,
            },
            cx,
        );
        cx.spawn(async move |_| match command.await {
            Ok(CommandResponse::RewindPreview(result)) => Ok(result),
            Ok(other) => Err(format!("unexpected answer {other:?}")),
            Err(error) => Err(error.message),
        })
    }

    pub fn ask_side_question_for(
        &self,
        session_id: String,
        question: String,
        cx: &mut ClientUi,
    ) -> Task<Result<agent::SideAnswer, tcode_protocol::ProtocolError>> {
        let command = self.command(
            Command::AskSideQuestion {
                session_id,
                question,
            },
            cx,
        );
        cx.spawn(async move |_| match command.await {
            Ok(CommandResponse::SideAnswer(answer)) => Ok(answer),
            Ok(other) => Err(tcode_protocol::ProtocolError::new(
                "side_question_failed",
                format!("unexpected answer {other:?}"),
            )),
            Err(error) => Err(error),
        })
    }

    pub(crate) fn read_background_output_for(
        &self,
        session_id: String,
        task_id: String,
        cx: &mut ClientUi,
    ) -> Task<Option<agent::BackgroundOutput>> {
        let command = self.command(
            Command::ReadBackgroundOutput {
                session_id,
                task_id,
            },
            cx,
        );
        cx.spawn(async move |_| match command.await {
            Ok(CommandResponse::BackgroundOutput(output)) => Some(output),
            Ok(other) => {
                log::debug!("unexpected answer {other:?}");
                None
            }
            Err(error) => {
                log::debug!("background output could not be read: {}", error.message);
                None
            }
        })
    }

    pub fn chat_git_controls_for(
        &self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> Option<(QuickAction, Vec<MenuItem>)> {
        if self.view_only() {
            return None;
        }
        let git = self.thread_git(session_id, cx)?;
        let remote = self.space_allows(|policy| policy.git_remote);
        git.status.as_ref().map(|status| {
            if remote {
                (quick_action(status, git.busy), menu_items(status, git.busy))
            } else {
                tcode_core::git::local_controls(status, git.busy)
            }
        })
    }

    pub fn chat_git_error_for(&self, session_id: Option<&str>, cx: &ClientUi) -> Option<String> {
        self.thread_git(session_id, cx)?.error.clone()
    }

    pub fn generate_commit_message_for(
        &self,
        session_id: Option<&str>,
        included: Option<Vec<String>>,
        cx: &mut ClientUi,
    ) -> Task<Result<String, String>> {
        extract_query!(
            self,
            Query::GenerateCommitMessage { session_id: session_id.unwrap_or_default().to_owned(), included },
            QueryResponse::CommitMessage(message) => message,
            "commit-message",
            cx
        )
    }

    pub(crate) fn thread_messages(
        &self,
        session_id: &str,
        query: String,
        cx: &mut ClientUi,
    ) -> Task<Result<Vec<tcode_protocol::MessageMark>, String>> {
        extract_query!(
            self,
            Query::ThreadMessages { session_id: session_id.to_owned(), query },
            QueryResponse::ThreadMessages(messages) => messages,
            "thread-messages",
            cx
        )
    }

    pub(crate) fn thread_turn_marks(
        &self,
        session_id: &str,
        cx: &mut ClientUi,
    ) -> Task<Result<Vec<tcode_core::turn_marks::TurnMark>, String>> {
        extract_query!(
            self,
            Query::ThreadTurnMarks { session_id: session_id.to_owned() },
            QueryResponse::ThreadTurnMarks(marks) => marks,
            "turn-marks",
            cx
        )
    }

    pub fn absolute_turn_for(&self, session_id: Option<&str>, local: usize) -> usize {
        local
            + self
                .thread(session_id)
                .map_or(0, |thread| thread.turn_offset)
    }

    pub fn session_plan_for(
        &self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> Option<&SessionPlan> {
        self.watched(session_id, Part::Status, cx)?.plan.as_ref()
    }

    pub fn session_status_for(
        &self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> Option<&SessionStatus> {
        self.thread_status(session_id, cx)
    }

    pub(crate) fn stop_seen(
        &self,
        session_id: Option<&str>,
        task: Option<&str>,
        cx: &ClientUi,
    ) -> Option<Instant> {
        let thread = self.watched(session_id, Part::Status, cx)?;
        let (_, seen) = thread.stops_seen.get(&task.map(str::to_owned))?;
        Some(*seen)
    }
}
