use agent::{ApprovalClass, DualRelay, DualRole};
use tcode_core::collaboration::{Collaboration, ModelRef};
use tcode_core::control::RemoteChildState;
use tcode_core::dual::{self, Dual, Seat};
use tcode_core::session::QueuedMessageKind;
use tcode_core::settlement::AgentDelivery;
use tcode_protocol::{DualSeat, DualStatus};

use super::active_session::Runtime;
use super::*;

const PROMPT_FRAME_BYTES: usize = 1024;
const UNTOLD_WINDOW_TOKENS: u64 = 128_000;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct MissedWork {
    relay: DualRelay,
    transcript: Arc<str>,
}

impl MissedWork {
    pub(super) fn prompt(&self, message: &str) -> String {
        dual::assemble_prompt(&self.transcript, self.relay.whole, message)
    }
}

macro_rules! standby_seat {
    ($($field:ident: $type:ty,)*) => {
        #[derive(Default)]
        pub(super) struct StandbySeat {
            $($field: $type,)*
            ending_turn: bool,
        }

        impl StandbySeat {
            fn exchange(&mut self, active: &mut ActiveSession) {
                $(std::mem::swap(&mut self.$field, &mut active.$field);)*
            }
        }
    };
}

standby_seat! {
    runtime: Runtime,
    provider_processes: agent::SessionProcesses,
    live_model: Option<String>,
    live_cwd: PathBuf,
    live_profile_id: Option<String>,
    live_option_selections: Vec<OptionSelection>,
    collaboration_brief: Option<String>,
    live_collaboration_brief: Option<String>,
    confirmed_option_selections: Vec<OptionSelection>,
    confirmed_model: Option<Option<String>>,
    settings_refused: Option<super::active_session::LiveSettings>,
    background_task_count: usize,
    background: super::background::BackgroundWork,
    open_requests: HashMap<String, String>,
    mcp_servers_attached: bool,
    provider_commands: Vec<ProviderCommand>,
    provider_options: Vec<OptionDescriptor>,
    _pump: Option<HostTask<()>>,
}

impl StandbySeat {
    pub(super) fn stop(&self) {
        if let Runtime::Live(commands) = &self.runtime {
            let _ = commands.try_send(SessionCommand::Shutdown);
        }
        self.provider_processes.stop();
    }

    fn close(&mut self) {
        self.runtime = Runtime::Idle;
        self.background_task_count = 0;
        self.background.clear();
        self.open_requests.clear();
        self.ending_turn = false;
        self._pump = None;
    }

    pub(super) fn is_live(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_))
    }
}

fn set_effort(selections: &mut Vec<OptionSelection>, effort: Option<&str>) {
    selections.retain(|selection| selection.id != agent::EFFORT_OPTION_ID);
    if let Some(effort) = effort {
        selections.push(OptionSelection {
            id: agent::EFFORT_OPTION_ID.into(),
            value: effort.into(),
        });
    }
}

fn permission_classes(provider: ProviderKind) -> BTreeSet<ApprovalClass> {
    match permission_control(provider) {
        Some(OptionDescriptor::Select { options, .. }) => options
            .into_iter()
            .filter_map(|option| option.approval)
            .collect(),
        _ => BTreeSet::new(),
    }
}

fn carry_permission(from: &Seat, to: &mut Seat) {
    if permission_classes(from.provider).len() < 2 {
        return;
    }
    let Some(control) = permission_control(to.provider) else {
        return;
    };
    let carried = if from.provider == to.provider {
        from.option_selections
            .iter()
            .find(|selection| selection.id == control.id())
            .cloned()
    } else {
        let class = agent::session_approval_class(from.provider, &from.option_selections);
        if agent::session_approval_class(to.provider, &to.option_selections) == class {
            return;
        }
        let closest = permission_classes(to.provider)
            .into_iter()
            .rfind(|offered| *offered <= class);
        let Some(selection) = closest.and_then(|closest| {
            super::space_policy::permission_where(to.provider, |offered| offered == closest)
        }) else {
            return;
        };
        Some(selection)
    };
    to.option_selections
        .retain(|selection| selection.id != control.id());
    to.option_selections.extend(carried);
}

impl ActiveSession {
    fn swap_seat(&mut self) {
        let SessionMeta {
            provider,
            profile_id,
            acp_agent_id,
            model,
            option_selections,
            resume_cursor,
            scheduled_wakes,
            pending_fork,
            session_transfer_from,
            handoff_due,
            dual: Some(dual),
            ..
        } = &mut self.meta
        else {
            return;
        };
        let other = &mut dual.other;
        std::mem::swap(provider, &mut other.provider);
        std::mem::swap(profile_id, &mut other.profile_id);
        std::mem::swap(acp_agent_id, &mut other.acp_agent_id);
        std::mem::swap(model, &mut other.model);
        std::mem::swap(option_selections, &mut other.option_selections);
        std::mem::swap(resume_cursor, &mut other.resume_cursor);
        std::mem::swap(scheduled_wakes, &mut other.scheduled_wakes);
        std::mem::swap(pending_fork, &mut other.pending_fork);
        std::mem::swap(session_transfer_from, &mut other.session_transfer_from);
        std::mem::swap(handoff_due, &mut other.handoff_due);
        dual.role = dual.role.other();
        let mut standby = self.standby.take().unwrap_or_default();
        standby.exchange(self);
        self.standby = Some(standby);
    }

    pub(super) fn in_seat<R>(&mut self, role: DualRole, act: impl FnOnce(&mut Self) -> R) -> R {
        let elsewhere = self
            .meta
            .dual
            .as_ref()
            .is_some_and(|dual| dual.role != role);
        if elsewhere {
            self.swap_seat();
        }
        let done = act(self);
        if elsewhere {
            self.swap_seat();
        }
        done
    }

    pub(super) fn seat(&self, role: DualRole) -> Seat {
        seat_in(&self.meta, role)
    }

    pub(super) fn role(&self) -> DualRole {
        self.meta
            .dual
            .as_ref()
            .map_or(DualRole::Lead, |dual| dual.role)
    }

    pub(super) fn owner_of(&self, turn: usize) -> DualRole {
        self.meta.dual.as_ref().map_or(DualRole::Lead, |dual| {
            self.timeline.dual_role_at(&dual.id, turn)
        })
    }

    fn forget_session(&mut self, role: DualRole) {
        self.in_seat(role, |active| {
            active.restart_to_idle();
            active.meta.resume_cursor = None;
            active.meta.pending_fork = None;
            active.meta.session_transfer_from = None;
            active.meta.handoff_due = true;
        });
        self.settle_standby();
    }

    pub(super) fn share_permission(&mut self) {
        let own = seated(&self.meta);
        let Some(dual) = &mut self.meta.dual else {
            return;
        };
        carry_permission(&own, &mut dual.other);
        let other = dual.role.other();
        self.in_seat(other, |active| active.send_permission());
    }

    pub(super) fn note_request(&mut self, event: &mut AgentEvent, commands: &ProviderCommands) {
        let of_standby = self.standby_is(commands);
        let mut others = &HashMap::new();
        let open = match &mut self.standby {
            Some(standby) if of_standby => {
                others = &self.open_requests;
                &mut standby.open_requests
            }
            Some(standby) => {
                others = &standby.open_requests;
                &mut self.open_requests
            }
            None => &mut self.open_requests,
        };
        let (id, asks) = match event {
            AgentEvent::ApprovalRequested(agent::ApprovalRequest { id, .. })
            | AgentEvent::UserInputRequested { request_id: id, .. } => (id, true),
            AgentEvent::ApprovalResolved { request_id: id, .. }
            | AgentEvent::UserInputResolved { request_id: id, .. } => (id, false),
            _ => return,
        };
        let own = id.clone();
        let known = open.iter().find(|(_, held)| **held == own);
        match known.map(|(shown, _)| shown.clone()) {
            Some(shown) => *id = shown,
            None if asks && others.contains_key(id) => id.push_str("-dual"),
            None => {}
        }
        if asks {
            open.insert(id.clone(), own);
        } else {
            open.remove(id);
        }
    }

    pub(super) fn asked_by_standby(&self, request_id: &str) -> bool {
        self.standby
            .as_ref()
            .is_some_and(|standby| standby.open_requests.contains_key(request_id))
    }

    pub(super) fn asker(&self, request_id: &str) -> Option<(&ProviderCommands, String)> {
        let (runtime, open) = match &self.standby {
            Some(standby) if self.asked_by_standby(request_id) => {
                (&standby.runtime, &standby.open_requests)
            }
            _ => (&self.runtime, &self.open_requests),
        };
        let Runtime::Live(commands) = runtime else {
            return None;
        };
        let own = open
            .get(request_id)
            .map_or(request_id, |own| own.as_str())
            .to_owned();
        Some((commands, own))
    }

    fn asker_is_gone(&self, request_id: &str) -> bool {
        !self.open_requests.contains_key(request_id) && !self.asked_by_standby(request_id)
    }

    pub(super) fn standby_is(&self, commands: &ProviderCommands) -> bool {
        self.standby.as_ref().is_some_and(|standby| {
            matches!(&standby.runtime, Runtime::Live(live) if live.same_channel(commands))
        })
    }

    pub(super) fn settle_standby(&mut self) {
        let kept = self
            .meta
            .dual
            .as_ref()
            .is_some_and(|dual| dual.other.resume_cursor.is_some());
        if !kept && let Some(standby) = self.standby.take() {
            standby.stop();
        }
    }

    pub(super) fn background_work(&self) -> usize {
        self.harness_background() + self.meta.terminal_runs.len()
    }

    pub(super) fn harness_background(&self) -> usize {
        self.background_task_count
            + self
                .standby
                .as_ref()
                .map_or(0, |standby| standby.background_task_count)
    }

    pub(super) fn background_statuses(&self) -> Vec<tcode_protocol::BackgroundTaskStatus> {
        let standby = self.standby.as_ref().map(|standby| &standby.background);
        let works: Vec<_> = std::iter::once(&self.background).chain(standby).collect();
        super::background::statuses(&works, &self.timeline)
    }

    pub(super) fn seats_running(&self, task_id: Option<&str>) -> Vec<DualRole> {
        let role = self.role();
        let standby_runs = self.standby.as_ref().is_some_and(|standby| match task_id {
            Some(id) => standby.background.holds(id),
            None => standby.background_task_count > 0,
        });
        let own_runs = !standby_runs || (task_id.is_none() && self.background_task_count > 0);
        own_runs
            .then_some(role)
            .into_iter()
            .chain(standby_runs.then_some(role.other()))
            .collect()
    }

    pub(super) fn background_control(&self) -> Option<agent::BackgroundControl> {
        let own = self.meta.provider.caps().background;
        let harness = self
            .seats_running(None)
            .into_iter()
            .find_map(|role| self.seat(role).provider.caps().background)
            .map(|running| agent::BackgroundControl {
                stop: running.stop,
                move_running: own.is_some_and(|own| own.move_running)
                    && self.meta.native_subagent.is_none(),
                reads_output: running.reads_output,
            });
        let only_held_rows =
            !self.meta.terminal_runs.is_empty() && self.background_statuses().is_empty();
        if !only_held_rows || harness.is_some_and(|control| control.stop.stops()) {
            return harness;
        }
        Some(agent::BackgroundControl {
            stop: agent::BackgroundStop::Each,
            move_running: harness.is_some_and(|control| control.move_running),
            reads_output: harness.is_some_and(|control| control.reads_output),
        })
    }

    fn live_seats(&self) -> [bool; 2] {
        let standby = self.standby.as_ref();
        [
            matches!(self.runtime, Runtime::Live(_)),
            standby.is_some_and(|standby| standby.is_live()),
        ]
    }

    fn started_work(&self) -> Vec<(String, usize)> {
        let own = self.role();
        self.timeline
            .running_items()
            .flat_map(|(entry, _)| {
                let seat = usize::from(self.owner_of(entry.turn) != own);
                std::iter::once(&entry.id)
                    .chain(entry.agents.iter().map(|agent| &agent.id))
                    .map(move |item| (item.clone(), seat))
            })
            .collect()
    }

    pub(super) fn holds_process(&self) -> bool {
        self.live_seats().contains(&true)
    }

    pub(super) fn runs(&self) -> bool {
        self.holds_process() || matches!(self.runtime, Runtime::Starting { .. })
    }

    pub(super) fn hand_over_waits(&self) -> bool {
        self.queue.iter().any(|message| message.kind.hands_over())
    }

    pub(super) fn standby_ends_turn(&self) -> bool {
        self.standby
            .as_ref()
            .is_some_and(|standby| standby.ending_turn)
    }

    pub(super) fn waits_for_standby(&self) -> bool {
        !self.queue_held && !self.queue.is_empty() && self.standby_ends_turn()
    }

    pub(super) fn call_off_hand_over(&mut self) {
        self.hand_over = None;
        self.executor_at_work = false;
        let delivering = self.delivery_in_flight;
        self.queue
            .retain(|message| Some(message.id) == delivering || !message.kind.hands_over());
    }

    fn close_talking_standby(&mut self) {
        if let Some(standby) = &mut self.standby
            && standby.ending_turn
        {
            standby.stop();
            standby.close();
        }
    }

    pub(super) fn drop_held_hand_over(&mut self) {
        self.call_off_hand_over();
        self.queue_held &= !self.queue.is_empty();
    }

    fn adopt_seat(&mut self, mut wanted: Seat, commands: Vec<ProviderCommand>) {
        let meta = &self.meta;
        let same_account = meta.provider == wanted.provider && meta.profile_id == wanted.profile_id;
        if !same_account {
            if let Some(dual) = &meta.dual {
                carry_permission(&dual.other, &mut wanted);
            }
            carry_permission(&seated(meta), &mut wanted);
            self.restart_to_idle();
            self.provider_options.clear();
            self.confirmed_option_selections.clear();
            self.provider_commands = commands;
            let meta = &mut self.meta;
            meta.provider = wanted.provider;
            meta.profile_id = wanted.profile_id;
            meta.acp_agent_id = None;
            meta.model = wanted.model;
            meta.option_selections = wanted.option_selections;
            meta.resume_cursor = None;
            meta.pending_fork = None;
            meta.session_transfer_from = None;
            meta.handoff_due = true;
            return;
        }
        let effort = effort_selection(&wanted.option_selections);
        if meta.model == wanted.model && effort_selection(&meta.option_selections) == effort {
            return;
        }
        let meta = &mut self.meta;
        meta.model = wanted.model;
        set_effort(&mut meta.option_selections, effort.as_deref());
        self.push_live_option(agent::EFFORT_OPTION_ID);
    }

    fn restamp_queue(&mut self) {
        let options = self.turn_options();
        let delivering = self.delivery_in_flight;
        for message in &mut self.queue {
            if Some(message.id) != delivering {
                message.options.effort.clone_from(&options.effort);
                message.context_window_changed = None;
            }
        }
    }

    pub(super) fn dual_status(&self) -> Option<DualStatus> {
        let dual = self.meta.dual.as_ref()?;
        let told = |role| {
            let seat = self.seat(role);
            DualSeat {
                provider: seat.provider,
                profile_id: seat.profile_id,
                model: seat.model,
                effort: effort_selection(&seat.option_selections),
            }
        };
        Some(DualStatus {
            role: dual.role,
            lead: told(DualRole::Lead),
            executor: told(DualRole::Executor),
        })
    }
}

pub(super) fn seat_in(meta: &SessionMeta, role: DualRole) -> Seat {
    match &meta.dual {
        Some(dual) if dual.role != role => dual.other.clone(),
        _ => seated(meta),
    }
}

fn seated(meta: &SessionMeta) -> Seat {
    Seat {
        provider: meta.provider,
        profile_id: meta.profile_id.clone(),
        acp_agent_id: meta.acp_agent_id.clone(),
        model: meta.model.clone(),
        option_selections: meta.option_selections.clone(),
        resume_cursor: meta.resume_cursor.clone(),
        scheduled_wakes: meta.scheduled_wakes.clone(),
        pending_fork: meta.pending_fork.clone(),
        session_transfer_from: meta.session_transfer_from.clone(),
        handoff_due: meta.handoff_due,
    }
}

fn is_the_users(message: &QueuedMessage) -> bool {
    message.kind == QueuedMessageKind::User && message.origin != MessageOrigin::Server
}

impl AppState {
    fn dual_seat(&self, project_id: Option<&str>, model: &ModelRef, effort: Option<&str>) -> Seat {
        let mut option_selections: Vec<OptionSelection> = self
            .initial_permission_selection(project_id, model.provider, None)
            .into_iter()
            .collect();
        set_effort(&mut option_selections, effort);
        Seat {
            provider: model.provider,
            profile_id: model
                .profile_id
                .clone()
                .filter(|id| !Settings::is_builtin_profile_id(id)),
            acp_agent_id: None,
            model: Some(model.model.clone()),
            option_selections,
            resume_cursor: None,
            scheduled_wakes: Vec::new(),
            pending_fork: None,
            session_transfer_from: None,
            handoff_due: true,
        }
    }

    pub(super) fn form_pair(&self, meta: &mut SessionMeta, collaboration: &Collaboration) {
        let Some((_, executor)) = collaboration.dual_models() else {
            return;
        };
        let mut other = self.dual_seat(
            meta.project_id.as_deref(),
            executor,
            collaboration.dual_effort(DualRole::Executor),
        );
        set_effort(
            &mut meta.option_selections,
            collaboration.dual_effort(DualRole::Lead),
        );
        carry_permission(&seated(meta), &mut other);
        meta.dual = Some(Dual {
            id: uuid::Uuid::new_v4().to_string(),
            role: DualRole::Lead,
            other,
        });
    }

    fn losing_work(&mut self, id: &str, cx: &mut HostCx, act: impl FnOnce(&mut Self, &mut HostCx)) {
        if self
            .resident(id)
            .is_none_or(|active| active.meta.dual.is_none())
        {
            return act(self, cx);
        }
        let live = |state: &Self| {
            state
                .resident(id)
                .map_or([false; 2], ActiveSession::live_seats)
        };
        let before = live(self);
        let started = self
            .resident(id)
            .map(ActiveSession::started_work)
            .unwrap_or_default();
        act(self, cx);
        let after = live(self);
        self.interrupt_seats(id, started, |seat| before[seat] && !after[seat], cx);
        self.withdraw_requests(id, cx);
    }

    fn withdraw_requests(&mut self, id: &str, cx: &mut HostCx) {
        let Some(active) = self.resident(id) else {
            return;
        };
        let approvals = self
            .approval_requests(id)
            .iter()
            .filter(|request| active.asker_is_gone(&request.id))
            .map(|request| AgentEvent::ApprovalResolved {
                request_id: request.id.clone(),
                decision: ApprovalDecision::Cancel,
            });
        let question = active
            .timeline
            .pending_user_input
            .iter()
            .filter(|input| input.delivery.is_blocking() && active.asker_is_gone(&input.request_id))
            .map(|input| AgentEvent::UserInputResolved {
                request_id: input.request_id.clone(),
                answers: serde_json::Map::new(),
            });
        let withdrawn: Vec<_> = approvals.chain(question).collect();
        for event in withdrawn {
            self.on_event(id, event, cx);
        }
    }

    fn interrupt_seats(
        &mut self,
        id: &str,
        started: Vec<(String, usize)>,
        lost: impl Fn(usize) -> bool,
        cx: &mut HostCx,
    ) {
        let lost: HashSet<String> = started
            .into_iter()
            .filter(|(_, seat)| lost(*seat))
            .map(|(item, _)| item)
            .collect();
        if !lost.is_empty() {
            self.interrupt_started_work(id, |item| lost.contains(item), cx);
        }
    }

    pub(super) fn interrupt_closed_seat(&mut self, id: &str, cx: &mut HostCx) {
        let started = self
            .resident(id)
            .filter(|active| active.live_seats()[1])
            .map(ActiveSession::started_work);
        match started {
            Some(started) => self.interrupt_seats(id, started, |seat| seat == 0, cx),
            None => self.interrupt_native_subagent_work(id, cx),
        }
    }

    pub(super) fn give_up_hand_over(&mut self, id: &str, cx: &mut HostCx) {
        let waits = |state: &Self| {
            state
                .resident(id)
                .is_some_and(ActiveSession::hand_over_waits)
        };
        let waited = waits(self);
        if let Some(active) = self.resident_mut(id) {
            active.call_off_hand_over();
        }
        if waited && !waits(self) {
            self.tell_watches_of_turn_end(id, cx);
        }
    }

    pub(super) fn stop_hand_over(&mut self, id: &str, cx: &mut HostCx) {
        self.losing_work(id, cx, |state, _| {
            if let Some(active) = state.resident_mut(id) {
                active.close_talking_standby();
            }
        });
        self.give_up_hand_over(id, cx);
    }

    pub(super) fn forget_sessions(&mut self, id: &str, roles: Vec<DualRole>, cx: &mut HostCx) {
        self.losing_work(id, cx, |state, _| {
            if let Some(active) = state.resident_mut(id) {
                for role in roles {
                    active.forget_session(role);
                }
            }
        });
    }

    pub(super) fn dissolve_pair(&mut self, id: &str, cx: &mut HostCx) {
        self.losing_work(id, cx, |state, _| state.part_models(id));
    }

    fn part_models(&mut self, id: &str) {
        let Some(active) = self
            .resident_mut(id)
            .filter(|active| active.meta.dual.is_some())
        else {
            return;
        };
        active.call_off_hand_over();
        let Some(dual) = active.meta.dual.take() else {
            return;
        };
        if active.timeline.missed_from(&dual.id, dual.role).is_some() {
            active.meta.resume_cursor = None;
            active.meta.handoff_due = true;
        }
        active.meta.collaboration_id = None;
        active.settle_standby();
        self.refresh_collaboration_briefs();
        self.refresh_control_access();
    }

    fn dual_scheme(&self, meta: &SessionMeta) -> Option<&Collaboration> {
        self.settings
            .collaboration(meta.collaboration_id.as_deref()?)
            .filter(|scheme| scheme.is_dual())
    }

    pub(super) fn answering_account(
        &self,
        active: &ActiveSession,
    ) -> (ProviderKind, Option<String>, Option<String>) {
        let lead = active
            .meta
            .dual
            .as_ref()
            .and_then(|_| self.dual_scheme(&active.meta))
            .and_then(Collaboration::dual_models)
            .map(|(lead, _)| (lead.provider, lead.profile_id.clone(), None));
        lead.unwrap_or_else(|| {
            let seat = active.seat(DualRole::Lead);
            (seat.provider, seat.profile_id, seat.acp_agent_id)
        })
    }

    fn leave_pair(&mut self, id: &str, cx: &mut HostCx) {
        let Some(active) = self.resident(id) else {
            return;
        };
        let kept = active
            .meta
            .collaboration_id
            .clone()
            .filter(|scheme| self.settings.collaboration(scheme).is_some());
        if active.role() == DualRole::Executor {
            self.change_seat(id, cx);
            self.forget_sessions(id, vec![DualRole::Lead], cx);
        }
        self.dissolve_pair(id, cx);
        if let Some(active) = self.resident_mut(id) {
            active.meta.collaboration_id = kept;
        }
        self.refresh_collaboration_briefs();
        self.refresh_control_access();
    }

    pub(super) fn refresh_pair(&mut self, id: &str, cx: &mut HostCx) {
        let Some(before) = self.resident(id).map(|active| active.meta.clone()) else {
            return;
        };
        let mut meta = before.clone();
        let scheme = self.dual_scheme(&meta).cloned();
        if meta.dual.is_none()
            && let Some(scheme) = &scheme
        {
            self.form_pair(&mut meta, scheme);
            if let Some(active) = self.resident_mut(id) {
                active.meta = meta.clone();
            }
            self.refresh_collaboration_briefs();
            self.refresh_control_access();
        }
        let wanted = scheme.and_then(|scheme| {
            let (lead, executor) = scheme.dual_models()?;
            let project_id = meta.project_id.as_deref();
            Some(
                [(DualRole::Lead, lead), (DualRole::Executor, executor)].map(|(role, model)| {
                    let seat = self.dual_seat(project_id, model, scheme.dual_effort(role));
                    let commands = self.cached_provider_commands(
                        seat.provider,
                        seat.profile_id.as_deref(),
                        None,
                    );
                    (role, seat, commands)
                }),
            )
        });
        match wanted {
            Some(seats) => self.losing_work(id, cx, |state, _| {
                if let Some(active) = state.resident_mut(id) {
                    for (role, seat, commands) in seats {
                        active.in_seat(role, |active| active.adopt_seat(seat, commands));
                    }
                }
            }),
            None => self.leave_pair(id, cx),
        }
        if self
            .resident(id)
            .is_some_and(|active| active.meta != before)
        {
            self.mutate_resident_meta(id, false, cx, |_| {});
        }
    }

    pub(super) fn change_seat(&mut self, id: &str, cx: &mut HostCx) {
        let Some(active) = self.resident_mut(id) else {
            return;
        };
        if active.meta.moved_from.is_some() {
            active.meta.resume_cursor = None;
            active.meta.handoff_due = true;
            active.restart_to_idle();
        } else if matches!(active.runtime, Runtime::Starting { .. }) {
            active.restart_to_idle();
        }
        active.swap_seat();
        if active.provider_commands.is_empty() {
            let meta = active.meta.clone();
            let commands = self.cached_provider_commands_for(&meta);
            if let Some(active) = self.resident_mut(id) {
                active.provider_commands = commands;
            }
        }
        self.mutate_resident_meta(id, false, cx, |_| {});
    }

    pub(super) fn take_seat(&mut self, id: &str, cx: &mut HostCx) {
        if self.suspending() || self.rewind_requests.contains_key(id) {
            return;
        }
        let now = cx.clock().wall();
        self.refresh_policy_holds(id);
        let Some(active) = self.resident(id).filter(|active| active.between_turns()) else {
            return;
        };
        let paired = active.meta.dual.is_some();
        if !paired && self.dual_scheme(&active.meta).is_none() {
            return;
        }
        if let Some((to, refusal)) = self.hand_over_refusal(active) {
            self.refuse_hand_over(id, to, refusal, cx);
            return;
        }
        let Some(next) = active.next_due(now) else {
            return;
        };
        let asked = is_the_users(next);
        let handed_to = match next.kind {
            QueuedMessageKind::HandOver { to } => Some(to),
            _ => None,
        };
        if asked {
            self.refresh_pair(id, cx);
        } else if !paired {
            return;
        }
        let Some(active) = self.resident_mut(id) else {
            return;
        };
        active.restamp_queue();
        let role = active.role();
        let to = handed_to.unwrap_or(if asked { DualRole::Lead } else { role });
        if active.meta.dual.is_none() {
            self.ensure_session_started(id, cx);
            return;
        }
        if to == role {
            return;
        }
        self.requeue_unconfirmed_steers(id, cx);
        self.change_seat(id, cx);
        let native_subagents_running = self.has_running_native_subagents(id);
        let Some(active) = self.resident_mut(id) else {
            return;
        };
        active.restamp_queue();
        if active.restart_required()
            && !active.settings_restart_deferred()
            && !native_subagents_running
        {
            active.restart_to_idle();
        }
        self.ensure_session_started(id, cx);
    }

    fn hand_over_refusal(&self, active: &ActiveSession) -> Option<(DualRole, String)> {
        let (to, held) = active.queue.iter().find_map(|message| match message.kind {
            QueuedMessageKind::HandOver { to } => Some((to, message.space_held)),
            _ => None,
        })?;
        let seat = active.seat(to);
        let usable = provider_execution::resolve_selection(
            &self.settings,
            seat.provider,
            seat.profile_id.as_deref(),
            seat.acp_agent_id.as_deref(),
        );
        match usable {
            Err(error) => Some((to, error.message)),
            Ok(_) if held => Some((
                to,
                "The space this turn runs for no longer allows this thread's models.".to_owned(),
            )),
            Ok(_) => None,
        }
    }

    fn refuse_hand_over(&mut self, id: &str, to: DualRole, reason: String, cx: &mut HostCx) {
        let failed = AgentEvent::ProviderStartFailed {
            error: match to {
                DualRole::Lead => format!("The decision model could not take over: {reason}"),
                DualRole::Executor => format!("The executing model could not take over: {reason}"),
            },
        };
        self.record_event(id, &failed, cx);
        self.give_up_hand_over(id, cx);
        self.fail_child_expectation(id, &reason, cx);
        self.report_error(RuntimeError::External(reason), cx);
        self.evaluate_thread_settlement(id, cx);
        self.mark_resident_idle(id, cx);
    }

    pub(super) fn awaits_subagents(&self, id: &str) -> bool {
        let projection = snapshots::ActivityProjection::new(self);
        self.sessions
            .iter()
            .filter(|child| child.parent_session_id.as_deref() == Some(id))
            .filter_map(|child| projection.agent_status(child))
            .any(|agent| agent.delivery == AgentDelivery::Running && agent.execution.running())
            || self.resident(id).is_some_and(|active| {
                active
                    .meta
                    .remote_children
                    .iter()
                    .any(|child| child.subagent && child.state == RemoteChildState::Running)
            })
    }

    pub(super) fn pass_work_on(&mut self, id: &str, completed: bool, cx: &mut HostCx) -> bool {
        if self
            .resident(id)
            .is_none_or(|active| active.meta.dual.is_none())
        {
            return false;
        }
        let subagents_running = self.has_running_native_subagents(id) || self.awaits_subagents(id);
        let Some(active) = self.resident_mut(id) else {
            return false;
        };
        if !completed {
            active.hand_over = None;
            active.executor_at_work = false;
            return false;
        }
        if !active.pending_steers.is_empty() {
            return false;
        }
        let note = active.hand_over.take();
        let ended_alone = active.executor_at_work
            && !active.hand_over_waits()
            && active.background_task_count == 0
            && active.background.is_empty()
            && active.meta.scheduled_wakes.is_empty()
            && active.meta.terminal_runs.is_empty()
            && !subagents_running
            && !(active.meta.provider.caps().background.is_some()
                && active.timeline.last_turn_runs_a_command())
            && !active.queue.iter().any(|message| {
                !message.reports.is_empty()
                    || (is_the_users(message) && message.not_before.is_none())
            });
        if note.is_none() && !ended_alone {
            return false;
        }
        active.executor_at_work = false;
        let to = active.role().other();
        let mut message = active.host_message(
            MessageOrigin::Server,
            dual::hand_over_message(to, note.as_deref()),
            QueuedMessageKind::HandOver { to },
            cx,
        );
        message.envelope.steer_when_running = false;
        active.queue.insert(0, message);
        true
    }

    pub(super) fn pass_quiet_work_on(&mut self, id: &str, cx: &mut HostCx) -> bool {
        self.resident(id).is_some_and(|active| {
            active.executor_at_work
                && matches!(active.runtime, Runtime::Live(_))
                && !active.meta.provider.caps().answers_background_in_own_turn
                && active.between_turns()
                && active.timeline.last_turn_status == Some(TurnStatus::Completed)
        }) && self.pass_work_on(id, true, cx)
    }

    pub(super) fn subagent_changed(&mut self, lead: &str, cx: &mut HostCx) {
        if self
            .resident(lead)
            .is_some_and(|active| active.executor_at_work)
        {
            let lead = lead.to_owned();
            cx.enqueue(move |state, cx| {
                if state.pass_quiet_work_on(&lead, cx) {
                    state.resume_provider_queue(&lead, cx);
                }
            });
        }
    }

    pub(super) fn pass_ended_work_on(&mut self, id: &str, event: &AgentEvent, cx: &mut HostCx) {
        let ended = subagents::lifecycle_item(event)
            .and_then(|item| item.content.status())
            .is_some_and(|status| status != ItemStatus::InProgress);
        if ended && self.pass_quiet_work_on(id, cx) {
            self.resume_provider_queue(id, cx);
        }
    }

    pub(super) fn hand_off_missed_work(&mut self, id: &str, cx: &mut HostCx) -> bool {
        let now = cx.clock().wall();
        let due = |state: &Self| -> Option<(u64, bool, usize)> {
            let active = state.resident(id)?;
            let dual = active.meta.dual.as_ref()?;
            let message = active.next_dispatchable(now)?;
            if active.cwd_changed_while_live() || active.profile_changed_while_live() {
                return None;
            }
            let whole = active.meta.moved_from.is_some()
                || active.session_transfer_failed()
                || active.meta.handoff_due;
            let from = if whole {
                0
            } else {
                active.timeline.missed_from(&dual.id, dual.role)?
            };
            Some((message.id, whole, from))
        };
        if due(self).is_none() {
            return true;
        }
        if !self.event_records.contains_key(id) {
            self.hydrate_log(id, None, cx);
            return false;
        }
        self.close_abandoned_turn(id, cx);
        let Some((message_id, whole, from)) = due(self) else {
            return true;
        };
        let missed = self.missed_work(id, message_id, whole, from, cx);
        if missed.is_none() {
            self.mutate_resident_meta(id, false, cx, |meta| {
                meta.moved_from = None;
                meta.session_transfer_from = None;
                meta.handoff_due = false;
            });
        }
        if let Some(message) = self
            .resident_mut(id)
            .and_then(|active| active.queue.iter_mut().find(|m| m.id == message_id))
        {
            message.missed_work = missed;
        }
        true
    }

    fn missed_work(
        &self,
        id: &str,
        message_id: u64,
        whole: bool,
        from: usize,
        cx: &HostCx,
    ) -> Option<MissedWork> {
        let active = self.resident(id)?;
        let dual = active.meta.dual.as_ref()?;
        let message = active.queue.iter().find(|m| m.id == message_id)?;
        let conversation = self
            .conversation(id)
            .filter(|timeline| has_meaningful_history(timeline))?;
        let known = active.timeline.last_prompt(dual.role).filter(|_| !whole);
        let room = self.transcript_room(active, known, message.text.len());
        let mut transcript = dual::transcript(conversation, from, room);
        if let Some(from_dir) = &active.meta.moved_from {
            transcript.push_str(&moved_notice(from_dir, &active.meta.cwd));
        }
        let note = match message.kind {
            QueuedMessageKind::HandOver { .. } => {
                dual::parse_hand_over(&message.text).and_then(|(_, note)| note)
            }
            _ => None,
        };
        let last_turn = active.timeline.turns.len().saturating_sub(1);
        let worked = active.timeline.hand_overs().any(|(_, relay)| {
            relay.pair == dual.id && (relay.from == dual.role || relay.to == dual.role)
        });
        Some(MissedWork {
            relay: DualRelay {
                id: format!("dual-{}", uuid::Uuid::new_v4()),
                pair: dual.id.clone(),
                from: active.timeline.dual_role_at(&dual.id, last_turn),
                to: dual.role,
                note: note.map(str::to_owned),
                whole,
                restarted: whole && worked,
                known_tokens: known.map(|last| last.tokens),
                idle_ms: known
                    .and_then(|last| last.at)
                    .map(|at| cx.clock().unix_millis().saturating_sub(at)),
            },
            transcript: transcript.into(),
        })
    }

    pub(super) fn transcript_room(
        &self,
        active: &ActiveSession,
        known: Option<tcode_core::session::LastPrompt>,
        message_bytes: usize,
    ) -> usize {
        let window = agent::context_window::selected(
            &self.model_option_descriptors(active),
            &active.meta.option_selections,
        )
        .or(known.and_then(|last| last.window))
        .unwrap_or(UNTOLD_WINDOW_TOKENS);
        let free = window.saturating_sub(known.map_or(0, |last| last.tokens)) as usize;
        let by_harness = active.meta.provider.caps().longest_message;
        (free / 4 * 3 * 3)
            .min(by_harness.unwrap_or(usize::MAX))
            .saturating_sub(message_bytes + PROMPT_FRAME_BYTES)
    }

    pub(super) fn record_missed_work(
        &mut self,
        id: &str,
        missed: &MissedWork,
        message: &str,
        cx: &mut HostCx,
    ) {
        let Some(active) = self.resident(id) else {
            return;
        };
        let meta = &active.meta;
        if meta.dual.is_none() {
            return;
        }
        let from = active.seat(missed.relay.from);
        let event = AgentEvent::ProviderRelay {
            from_provider: from.provider,
            from_model: from.model,
            to_provider: meta.provider,
            to_model: meta.model.clone(),
            prompt: Some(missed.prompt(message)),
            moved_from: meta.moved_from.clone(),
            left: None,
            dual: Some(missed.relay.clone()),
        };
        self.mutate_resident_meta(id, false, cx, |meta| {
            meta.moved_from = None;
            meta.session_transfer_from = None;
            meta.handoff_due = false;
        });
        self.record_event(id, &event, cx);
    }

    fn shows_item(&self, id: &str, item: &str) -> bool {
        self.resident(id)
            .is_some_and(|active| active.timeline.entries.iter().any(|entry| entry.id == item))
    }

    pub(super) fn on_standby_event(&mut self, id: &str, event: AgentEvent, cx: &mut HostCx) {
        if self.reroute_native_subagent_event(id, &event, cx) {
            return;
        }
        let standby_role = self.resident(id).map(|active| active.role().other());
        let known = match &event {
            AgentEvent::TurnCheckpoint { turn_id, .. }
            | AgentEvent::TurnChangesUpdated { turn_id, .. } => {
                self.resident(id).is_some_and(|active| {
                    let turn = active
                        .timeline
                        .turns
                        .iter()
                        .rposition(|turn| turn.provider_turn_id.as_ref() == Some(turn_id));
                    turn.map(|turn| active.owner_of(turn)) == standby_role
                })
            }
            AgentEvent::ItemStarted(item)
            | AgentEvent::ItemUpdated(item)
            | AgentEvent::ItemCompleted(item) => {
                self.shows_item(id, &item.id)
                    || item.run_id().is_some_and(|run| self.shows_item(id, run))
            }
            AgentEvent::Delta { item_id, .. } | AgentEvent::ItemBackgrounded { item_id, .. } => {
                self.shows_item(id, item_id)
            }
            _ => false,
        };
        if known {
            self.record_event(id, &event, cx);
            return;
        }
        let Some(active) = self.resident_mut(id) else {
            return;
        };
        let Some(standby) = active.standby.as_mut() else {
            return;
        };
        match event {
            AgentEvent::ApprovalRequested(_)
            | AgentEvent::ApprovalResolved { .. }
            | AgentEvent::UserInputRequested { .. }
            | AgentEvent::UserInputResolved { .. } => self.on_event(id, event, cx),
            AgentEvent::TurnStarted { .. } => {
                standby.ending_turn = true;
                if let Runtime::Live(commands) = &standby.runtime {
                    let _ = commands.try_send(SessionCommand::Interrupt);
                }
            }
            AgentEvent::TurnCompleted { .. } => {
                standby.ending_turn = false;
                self.resume_provider_queue(id, cx);
            }
            AgentEvent::SessionClosed { reason } => {
                self.losing_work(id, cx, |state, _| {
                    if let Some(active) = state.resident_mut(id)
                        && let Some(standby) = active.standby.as_mut()
                    {
                        standby.close();
                    }
                });
                if let Some(reason) = reason {
                    let message = format!("The waiting model's process ended: {reason}");
                    self.record_event(id, &AgentEvent::Warning { message }, cx);
                }
                if self
                    .resident(id)
                    .is_some_and(|active| matches!(active.runtime, Runtime::Idle))
                {
                    self.close_orchestrator_children(id, cx);
                }
                self.resume_provider_queue(id, cx);
                self.mark_resident_idle(id, cx);
            }
            AgentEvent::BackgroundTasksChanged { count } => {
                standby.background_task_count = count;
                if count == 0 {
                    self.mark_resident_idle(id, cx);
                }
                let id = id.to_owned();
                cx.enqueue(move |state, cx| state.evaluate_thread_settlement(&id, cx));
            }
            AgentEvent::BackgroundTaskList { tasks } => standby.background.list(&tasks),
            AgentEvent::McpServersNotAttached => standby.mcp_servers_attached = false,
            AgentEvent::SessionModel { model } => standby.confirmed_model = Some(Some(model)),
            AgentEvent::ProviderCommands { commands } => standby.provider_commands = commands,
            AgentEvent::ProviderOptions {
                descriptors,
                selections,
            } => {
                active.swap_seat();
                active.adopt_provider_options(&descriptors, &selections);
                active.swap_seat();
                self.mutate_resident_meta(id, false, cx, |_| {});
            }
            AgentEvent::SessionStarted { resume, .. } => {
                self.mutate_resident_meta(id, false, cx, |meta| {
                    if let Some(dual) = &mut meta.dual
                        && dual.other.resume_cursor.replace(resume).is_none()
                    {
                        dual.other.scheduled_wakes.clear();
                    }
                });
            }
            AgentEvent::ScheduledWakes { wakes } => {
                self.mutate_resident_meta(id, false, cx, |meta| {
                    if let Some(dual) = &mut meta.dual {
                        dual.other.scheduled_wakes = wakes;
                    }
                });
                self.scheduled_wakes_changed(id, cx);
            }
            AgentEvent::WokenOnSchedule { .. } => {
                let now = cx.clock().unix_millis();
                self.mutate_meta(id, false, false, cx, |meta| meta.drop_lapsed_wakes(now));
                self.scheduled_wakes_changed(id, cx);
            }
            AgentEvent::SubagentProgressed { item_id, progress } => {
                active.subagent_progress.insert(item_id, progress);
            }
            event => log::debug!("the standby model of {id} said, unasked: {event:?}"),
        }
    }
}

impl AppState {
    pub(super) fn allow_hand_over(&mut self, id: &str, request: &agent::ApprovalRequest) -> bool {
        let dual = self
            .resident(id)
            .is_some_and(|active| active.meta.dual.is_some());
        let Some(option) = request
            .options
            .iter()
            .find(|option| option.kind == agent::ApprovalOptionKind::AllowOnce)
            .filter(|_| {
                dual && request.asks_for_mcp_tool(
                    agent::McpRegistration::SERVER_NAME_CONTROL,
                    control_mcp::HAND_OVER,
                )
            })
        else {
            return false;
        };
        let decision = ApprovalDecision::Option(option.id.clone());
        match self.respond_session_approval(id, request.id.clone(), decision) {
            Ok(()) => true,
            Err(error) => {
                log::warn!("could not let {id} hand its work over: {error}");
                false
            }
        }
    }
}

pub(super) fn moved_notice(from: &Path, to: &Path) -> String {
    format!(
        "The thread has since moved from `{}` to `{}`, the directory you now run in.\n",
        from.display(),
        to.display()
    )
}
