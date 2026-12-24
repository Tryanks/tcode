use super::*;
use tcode_core::session::TimelineSubagent;
use tcode_protocol::{AskingKind, SubagentAsking};

const UNNAMED_MIRROR: &str = "subagent";

impl AppState {
    pub(super) fn reroute_native_subagent_event(
        &mut self,
        parent_session_id: &str,
        event: &AgentEvent,
        cx: &mut HostCx,
    ) -> bool {
        if let AgentEvent::ItemBackgrounded {
            item_id,
            parent_item_id: Some(parent_item_id),
        } = event
        {
            if let Some(mirror_id) =
                self.ensure_native_subagent_mirror(parent_session_id, parent_item_id, None, cx)
            {
                let event = AgentEvent::ItemBackgrounded {
                    item_id: item_id.clone(),
                    parent_item_id: None,
                };
                self.record_event(&mirror_id, &event, cx);
            }
            return true;
        }
        if let AgentEvent::SessionMoved {
            from,
            to,
            parent_item_id: Some(parent_item_id),
        } = event
        {
            if let Some(mirror_id) =
                self.ensure_native_subagent_mirror(parent_session_id, parent_item_id, None, cx)
            {
                self.mutate_resident_meta(&mirror_id, false, cx, |meta| meta.cwd = to.clone());
                let moved = AgentEvent::SessionMoved {
                    from: from.clone(),
                    to: to.clone(),
                    parent_item_id: None,
                };
                self.record_event(&mirror_id, &moved, cx);
            }
            return true;
        }
        if let AgentEvent::Delta { item_id, .. } = event {
            let key = (parent_session_id.to_string(), item_id.clone());
            let Some(mirror_id) = self.native_subagent_streams.get(&key).cloned() else {
                return false;
            };
            self.record_event(&mirror_id, event, cx);
            return true;
        }
        let Some(item) = lifecycle_item(event) else {
            return false;
        };

        if let Some(parent_item_id) = item
            .parent_item_id
            .as_deref()
            .filter(|_| item.run_id().is_none())
        {
            let mirror_id =
                self.ensure_native_subagent_mirror(parent_session_id, parent_item_id, None, cx);
            let Some(mirror_id) = mirror_id else {
                log::warn!(
                    "dropping native subagent child item {}: parent session {} is missing",
                    item.id,
                    parent_session_id
                );
                return true;
            };
            if !self.native_subagent_turns.contains_key(&mirror_id) {
                self.sync_mirror_turn(&mirror_id, true, parent_item_id, TurnStatus::Completed, cx);
            }
            self.record_event(&mirror_id, &strip_parent_item_id(event), cx);
            let key = (parent_session_id.to_string(), item.id.clone());
            if matches!(event, AgentEvent::ItemCompleted(_)) {
                self.native_subagent_streams.remove(&key);
            } else {
                self.native_subagent_streams.insert(key, mirror_id.clone());
            }
            if let ItemContent::Subagent { .. } = &item.content {
                let nested = match self.find_native_subagent_mirror(parent_session_id, &item.id, cx)
                {
                    Some(nested) => {
                        self.mutate_meta(&nested, false, false, cx, |meta| {
                            if meta.parent_session_id.as_deref() != Some(mirror_id.as_str()) {
                                meta.parent_session_id = Some(mirror_id.clone());
                                true
                            } else {
                                false
                            }
                        });
                        Some(nested)
                    }
                    None => {
                        self.ensure_native_subagent_mirror(&mirror_id, &item.id, Some(item), cx)
                    }
                };
                if let Some(nested) = nested {
                    self.native_subagent_sessions.insert(
                        (parent_session_id.to_string(), item.id.clone()),
                        nested.clone(),
                    );
                    self.apply_subagent_snapshot(&mirror_id, &nested, item, cx);
                }
            }
            return true;
        }

        let ItemContent::Subagent { in_run, .. } = &item.content else {
            return false;
        };
        let runs_itself = in_run
            .as_ref()
            .is_none_or(|place| !place.queued && place.cached_from.is_none());
        if runs_itself
            && let Some(mirror_id) =
                self.ensure_native_subagent_mirror(parent_session_id, &item.id, Some(item), cx)
        {
            self.apply_subagent_snapshot(parent_session_id, &mirror_id, item, cx);
        }
        false
    }

    fn mirror_title(&self, holder_id: &str, item: &ThreadItem) -> Option<String> {
        let ItemContent::Subagent {
            agent_type,
            description,
            in_run,
            ..
        } = &item.content
        else {
            return None;
        };
        let first_line = description.lines().next().unwrap_or_default().trim();
        let Some(place) = in_run else {
            return Some(format!("{agent_type}: {first_line}"));
        };
        let phase = place.phase.and_then(|index| {
            let timeline = &self.resident(holder_id)?.timeline;
            let run = timeline
                .entries
                .iter()
                .rev()
                .find(|entry| Some(entry.id.as_str()) == item.run_id())?;
            let EntryContent::Item(ItemContent::ToolCall {
                workflow: Some(workflow),
                ..
            }) = &run.content
            else {
                return None;
            };
            workflow.phases.iter().find(|phase| phase.index == index)
        });
        Some(match phase {
            Some(phase) => format!("{}: {first_line}", phase.title),
            None => first_line.to_owned(),
        })
    }

    fn apply_subagent_snapshot(
        &mut self,
        holder_id: &str,
        mirror_id: &str,
        item: &ThreadItem,
        cx: &mut HostCx,
    ) {
        let ItemContent::Subagent {
            status,
            model,
            effort,
            ..
        } = &item.content
        else {
            return;
        };
        let in_progress = matches!(status, ItemStatus::InProgress);
        let title = self
            .resident(mirror_id)
            .filter(|mirror| mirror.meta.title == UNNAMED_MIRROR)
            .and_then(|_| self.mirror_title(holder_id, item));
        let meta = self.resident_mut(mirror_id).map(|mirror| {
            let named = title.is_some();
            if let Some(title) = title {
                mirror.meta.title = title;
                mirror.meta.workflow_run = item.run_id().map(str::to_owned);
            }
            let mut settings_changed = false;
            if let Some(model) = model
                && mirror.meta.model.as_ref() != Some(model)
            {
                mirror.meta.model = Some(model.clone());
                settings_changed = true;
            }
            if let Some(effort) = effort {
                let value = serde_json::Value::String(effort.clone());
                if let Some(selection) = mirror
                    .meta
                    .option_selections
                    .iter_mut()
                    .find(|selection| selection.id == agent::EFFORT_OPTION_ID)
                {
                    if selection.value != value {
                        selection.value = value;
                        settings_changed = true;
                    }
                } else {
                    mirror.meta.option_selections.push(OptionSelection {
                        id: agent::EFFORT_OPTION_ID.into(),
                        value,
                    });
                    settings_changed = true;
                }
            }
            if !in_progress || named || settings_changed {
                mirror.meta.updated_at = cx.clock().unix_secs();
                Some(mirror.meta.clone())
            } else {
                None
            }
        });
        if let Some(meta) = meta.flatten() {
            self.persist_meta(&meta, cx);
        }
        let turn_status = match status {
            ItemStatus::Failed | ItemStatus::Declined => TurnStatus::Failed,
            ItemStatus::Interrupted => TurnStatus::Interrupted,
            _ => TurnStatus::Completed,
        };
        self.sync_mirror_turn(mirror_id, in_progress, &item.id, turn_status, cx);
    }

    fn sync_mirror_turn(
        &mut self,
        mirror_id: &str,
        running: bool,
        subagent_item_id: &str,
        status: TurnStatus,
        cx: &mut HostCx,
    ) {
        let open = self
            .native_subagent_turns
            .insert(mirror_id.to_string(), running)
            .unwrap_or(false);
        if let Some(mirror) = self.resident_mut(mirror_id) {
            mirror.turn_in_flight = running;
        }
        if running && !open {
            if let Some(owner_id) = self.native_subagent_owner_id(mirror_id)
                && let Some(owner) = self.resident_mut(&owner_id)
            {
                owner.idle_since = None;
            }
            self.record_event(
                mirror_id,
                &AgentEvent::TurnStarted {
                    turn_id: subagent_item_id.to_string(),
                },
                cx,
            );
        } else if !running && open {
            self.record_event(
                mirror_id,
                &AgentEvent::TurnCompleted {
                    turn_id: subagent_item_id.to_string(),
                    status,
                    usage: None,
                },
                cx,
            );
            if let Some(owner_id) = self.native_subagent_owner_id(mirror_id) {
                self.evaluate_thread_settlement(&owner_id, cx);
                if !self.has_running_native_subagents(&owner_id) {
                    self.mark_resident_idle(&owner_id, cx);
                }
            }
        }
    }

    fn native_subagent_owner_id(&self, mirror_id: &str) -> Option<String> {
        let mut walked = HashSet::new();
        let mut owner = self.find_meta(mirror_id);
        while let Some(meta) =
            owner.take_if(|meta| meta.native_subagent.is_some() && walked.insert(meta.id.clone()))
        {
            owner = meta
                .parent_session_id
                .and_then(|parent| self.find_meta(&parent));
        }
        owner.map(|meta| meta.id)
    }

    pub(super) fn owner_process_runs(&self, id: &str) -> bool {
        self.native_subagent_owner_id(id)
            .and_then(|owner| self.resident(&owner))
            .is_some_and(ActiveSession::runs)
    }

    pub(super) fn runs_native_subagents_itself(&self, session_id: &str) -> bool {
        self.sessions.iter().any(|meta| {
            meta.native_subagent.is_some()
                && self.native_subagent_turns.get(&meta.id) == Some(&true)
                && self.native_subagent_owner_id(&meta.id).as_deref() == Some(session_id)
        })
    }

    pub(super) fn has_running_native_subagents(&self, session_id: &str) -> bool {
        if self.native_subagent_turns.values().all(|running| !*running) {
            return false;
        }
        let descendants = descendant_session_ids(&self.sessions, session_id);
        self.sessions.iter().any(|meta| {
            meta.native_subagent.is_some()
                && descendants.contains(&meta.id)
                && self.native_subagent_turns.get(&meta.id) == Some(&true)
        })
    }

    fn find_native_subagent_mirror(
        &mut self,
        session_id: &str,
        subagent_item_id: &str,
        cx: &mut HostCx,
    ) -> Option<String> {
        let key = (session_id.to_string(), subagent_item_id.to_string());
        if let Some(id) = self.native_subagent_sessions.get(&key).cloned() {
            if self.resident(&id).is_none()
                && let Some(meta) = self.find_meta(&id)
            {
                self.load_background_session(meta, cx);
            }
            return Some(id);
        }
        let descendants = descendant_session_ids(&self.sessions, session_id);
        let meta = self
            .sessions
            .iter()
            .find(|meta| {
                meta.native_subagent.as_deref() == Some(subagent_item_id)
                    && meta
                        .parent_session_id
                        .as_ref()
                        .is_some_and(|parent| descendants.contains(parent))
            })
            .cloned()?;
        let id = meta.id.clone();
        if self.resident(&id).is_none() {
            self.load_background_session(meta, cx);
        }
        self.native_subagent_sessions.insert(key, id.clone());
        Some(id)
    }

    fn ensure_native_subagent_mirror(
        &mut self,
        parent_session_id: &str,
        subagent_item_id: &str,
        spawn: Option<&ThreadItem>,
        cx: &mut HostCx,
    ) -> Option<String> {
        if let Some(id) = self.find_native_subagent_mirror(parent_session_id, subagent_item_id, cx)
        {
            return Some(id);
        }
        let key = (parent_session_id.to_string(), subagent_item_id.to_string());

        let parent = self.find_meta(parent_session_id)?.clone();
        let mut meta = SessionMeta::new(parent.provider, parent.cwd.clone(), parent.model.clone());
        meta.project_id = parent.project_id.clone();
        meta.profile_id = parent.profile_id.clone();
        meta.option_selections = parent.option_selections.clone();
        meta.acp_agent_id = parent.acp_agent_id.clone();
        meta.parent_session_id = Some(parent.id.clone());
        meta.native_subagent = Some(subagent_item_id.to_string());
        meta.workflow_run = spawn.and_then(ThreadItem::run_id).map(str::to_owned);
        meta.title = spawn
            .and_then(|item| self.mirror_title(parent_session_id, item))
            .unwrap_or_else(|| UNNAMED_MIRROR.to_owned());

        self.record_new_meta(&meta, cx);
        self.upsert_session_in_memory(meta.clone());

        let id = meta.id.clone();
        let commands = self.cached_provider_commands_for(&meta);
        let mut mirror = Self::build_draft_session(
            meta.project_id.clone().unwrap_or_default(),
            meta.cwd.clone(),
            meta.provider,
            meta.model.clone(),
            meta.acp_agent_id.clone(),
            commands,
        );
        mirror.meta = meta;
        mirror.draft = false;
        self.residents.parked.insert(id.clone(), mirror);
        self.native_subagent_sessions.insert(key, id.clone());
        Some(id)
    }

    pub(super) fn subagents_asking(
        &self,
        session_id: &str,
        approvals: &[agent::ApprovalRequest],
        input: Option<&tcode_core::session::PendingUserInput>,
    ) -> Vec<SubagentAsking> {
        let requests = approvals
            .iter()
            .map(|request| (request.parent_item_id.as_deref(), AskingKind::Approval))
            .chain(input.map(|input| (input.parent_item_id.as_deref(), AskingKind::Question)));
        let mut asking: Vec<SubagentAsking> = Vec::new();
        for (item_id, kind) in requests {
            let Some(item_id) = item_id else {
                continue;
            };
            if asking
                .iter()
                .any(|asks| asks.item_id == item_id && asks.kind == kind)
            {
                continue;
            }
            if let Some(spawn) = self.native_subagent_spawn(session_id, item_id)
                && let ItemContent::Subagent {
                    agent_type,
                    description,
                    ..
                } = spawn.content
            {
                asking.push(SubagentAsking {
                    item_id: item_id.to_owned(),
                    agent_type: agent_type.clone(),
                    description: description.clone(),
                    kind,
                    run: spawn.run.map(str::to_owned),
                });
            }
        }
        asking
    }

    fn native_subagent_spawn(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Option<TimelineSubagent<'_>> {
        let holder = self
            .native_subagent_sessions
            .get(&(session_id.to_owned(), item_id.to_owned()))
            .and_then(|mirror| self.find_meta(mirror)?.parent_session_id)
            .unwrap_or_else(|| session_id.to_owned());
        self.resident(&holder)?
            .timeline
            .subagents()
            .rev()
            .find(|subagent| subagent.id == item_id)
    }

    pub(super) fn interrupt_native_subagent_work(
        &mut self,
        parent_session_id: &str,
        cx: &mut HostCx,
    ) {
        if self
            .find_meta(parent_session_id)
            .is_some_and(|meta| meta.native_subagent.is_some())
            && self.owner_process_runs(parent_session_id)
        {
            return;
        }
        self.interrupt_started_work(parent_session_id, |_| true, cx);
    }

    pub(super) fn interrupt_started_work(
        &mut self,
        parent_session_id: &str,
        lost: impl Fn(&str) -> bool,
        cx: &mut HostCx,
    ) {
        let mut native_children: HashMap<&str, Vec<&str>> = HashMap::new();
        for meta in &self.sessions {
            if let Some(item) = meta.native_subagent.as_deref()
                && let Some(parent) = meta.parent_session_id.as_deref()
                && (parent != parent_session_id || lost(item))
            {
                native_children.entry(parent).or_default().push(&meta.id);
            }
        }
        let mut descendants = HashSet::new();
        let mut pending = vec![parent_session_id];
        while let Some(parent) = pending.pop() {
            for child in native_children.get(parent).into_iter().flatten() {
                if descendants.insert(*child) {
                    pending.push(child);
                }
            }
        }
        let ended: HashSet<String> = descendants.iter().map(|id| (*id).to_owned()).collect();
        let running: Vec<_> = self
            .sessions
            .iter()
            .filter(|meta| {
                descendants.contains(meta.id.as_str())
                    && self.native_subagent_turns.get(&meta.id) == Some(&true)
            })
            .filter_map(|meta| Some((meta.id.clone(), meta.native_subagent.clone()?)))
            .collect();
        self.native_subagent_streams
            .retain(|(session_id, _), mirror| {
                session_id != parent_session_id || !ended.contains(mirror)
            });
        self.interrupt_items(parent_session_id, lost, cx);
        for id in ended {
            self.interrupt_process_work(&id, cx);
        }
        for (mirror_id, subagent_item_id) in running {
            self.sync_mirror_turn(
                &mirror_id,
                false,
                &subagent_item_id,
                TurnStatus::Interrupted,
                cx,
            );
            let meta = self.meta_mut(&mirror_id).map(|meta| {
                meta.updated_at = cx.clock().unix_secs();
                meta.clone()
            });
            if let Some(meta) = meta {
                self.persist_meta(&meta, cx);
            }
        }
    }
}

pub(super) fn lifecycle_item(event: &AgentEvent) -> Option<&ThreadItem> {
    match event {
        AgentEvent::ItemStarted(item)
        | AgentEvent::ItemUpdated(item)
        | AgentEvent::ItemCompleted(item) => Some(item),
        _ => None,
    }
}

fn strip_parent_item_id(event: &AgentEvent) -> AgentEvent {
    let strip = |item: &ThreadItem| {
        let mut item = item.clone();
        item.parent_item_id = None;
        item
    };
    match event {
        AgentEvent::ItemStarted(item) => AgentEvent::ItemStarted(strip(item)),
        AgentEvent::ItemUpdated(item) => AgentEvent::ItemUpdated(strip(item)),
        AgentEvent::ItemCompleted(item) => AgentEvent::ItemCompleted(strip(item)),
        _ => unreachable!("only lifecycle events are rerouted"),
    }
}
