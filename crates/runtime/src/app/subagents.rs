use super::*;
use tcode_protocol::{AskingKind, SubagentAsking};

impl AppState {
    /// Reroute provider-native subagent transcript items into read-only mirror
    /// sessions. Returns true when the event was consumed instead of entering
    /// the parent session's ordinary event path.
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
                let meta = self.resident_mut(&mirror_id).map(|mirror| {
                    mirror.meta.cwd = to.clone();
                    mirror.meta.clone()
                });
                if let Some(meta) = meta {
                    self.persist_meta(&meta, cx);
                }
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

        // Check child ownership before content: a Subagent item inside a mirror
        // is content of that mirror, and has a nested mirror of its own under
        // it from the spawn on: the grandchild's transcript may reach the host
        // late or never, and its row must open while it runs.
        if let Some(parent_item_id) = item.parent_item_id.as_deref() {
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
            // A child item before any Subagent status means the subagent is
            // evidently running: open its turn. One arriving after the terminal
            // status is folded into that closed turn rather than opening a
            // zero-length one — the provider orders the terminal update after
            // the transcript's final flush, so this is only a stray straggler
            // and it still belongs to the work it came from.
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
            if let ItemContent::Subagent {
                agent_type,
                description,
                ..
            } = &item.content
            {
                // A grandchild whose transcript came first already has a
                // placeholder, made under the lead while nothing said whose
                // it was: the spawn names it, and says it is this subagent's.
                let nested = match self.find_native_subagent_mirror(parent_session_id, &item.id, cx)
                {
                    Some(nested) => {
                        if let Some(mut meta) = self.find_meta(&nested)
                            && meta.parent_session_id.as_deref() != Some(mirror_id.as_str())
                        {
                            meta.parent_session_id = Some(mirror_id.clone());
                            self.persist_meta(&meta, cx);
                        }
                        Some(nested)
                    }
                    None => self.ensure_native_subagent_mirror(
                        &mirror_id,
                        &item.id,
                        Some((agent_type, description)),
                        cx,
                    ),
                };
                if let Some(nested) = nested {
                    self.native_subagent_sessions.insert(
                        (parent_session_id.to_string(), item.id.clone()),
                        nested.clone(),
                    );
                    self.apply_subagent_snapshot(&nested, item, cx);
                }
            }
            return true;
        }

        let ItemContent::Subagent {
            agent_type,
            description,
            ..
        } = &item.content
        else {
            return false;
        };
        let details = (agent_type.as_str(), description.as_str());
        if let Some(mirror_id) =
            self.ensure_native_subagent_mirror(parent_session_id, &item.id, Some(details), cx)
        {
            self.apply_subagent_snapshot(&mirror_id, item, cx);
        }
        false
    }

    /// Fold a Subagent snapshot into its mirror: title, model and effort on
    /// the metadata, and the synthesized turn from its status.
    fn apply_subagent_snapshot(&mut self, mirror_id: &str, item: &ThreadItem, cx: &mut HostCx) {
        let ItemContent::Subagent {
            agent_type,
            description,
            status,
            model,
            effort,
            ..
        } = &item.content
        else {
            return;
        };
        let in_progress = matches!(status, ItemStatus::InProgress);
        let title = mirror_title(agent_type, description);
        let meta = self.resident_mut(mirror_id).map(|mirror| {
            let title_changed = mirror.meta.title == "subagent" && mirror.meta.title != title;
            if title_changed {
                mirror.meta.title = title;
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
            if !in_progress || title_changed || settings_changed {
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

    /// Mirrors never receive provider Turn events, but the chat view derives
    /// its working indicator, live timer, and live work-log expansion from
    /// timeline turn state — so synthesize the boundaries from the parent
    /// Subagent item's lifecycle: `native_subagent_turns` holds `true` while
    /// it is in progress and `false` once it reached a terminal status.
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
            // The mirror no longer holds the thread whose provider runs it.
            if let Some(owner_id) = self.native_subagent_owner_id(mirror_id) {
                self.evaluate_thread_settlement(&owner_id, cx);
                if !self.has_running_native_subagents(&owner_id) {
                    self.mark_resident_idle(&owner_id, cx);
                }
            }
        }
    }

    /// The root session whose provider process owns `mirror_id`.
    fn native_subagent_owner_id(&self, mirror_id: &str) -> Option<String> {
        let mut owner = self.find_meta(mirror_id);
        while let Some(meta) = owner.take_if(|meta| meta.native_subagent.is_some()) {
            owner = meta
                .parent_session_id
                .and_then(|parent| self.find_meta(&parent));
        }
        owner.map(|meta| meta.id)
    }

    /// Whether any provider-native subagent mirror under `session_id` (nested
    /// mirrors included) still has an open turn running in its provider process.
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

    /// The existing mirror for `subagent_item_id` anywhere under `session_id`:
    /// a direct child, or a nested spawn's mirror under another mirror.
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
        details: Option<(&str, &str)>,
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
        // Native children inherit the launch settings until the provider reports
        // a child-specific model or effort on its Subagent item.
        meta.option_selections = parent.option_selections.clone();
        meta.acp_agent_id = parent.acp_agent_id.clone();
        meta.parent_session_id = Some(parent.id.clone());
        meta.native_subagent = Some(subagent_item_id.to_string());
        meta.title = details.map_or_else(
            || "subagent".to_string(),
            |(agent_type, description)| mirror_title(agent_type, description),
        );

        self.thread_activity
            .insert(meta.id.clone(), Default::default());
        self.enqueue_store_write(
            StoreWrite::UpsertMeta {
                meta: Box::new(meta.clone()),
                initial: true,
            },
            cx,
        );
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

    /// The harness's own subagents whose `approvals` and `input` wait on the
    /// user through `session_id`, their lead.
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
            if let Some((agent_type, description)) = self.native_subagent_spawn(session_id, item_id)
            {
                asking.push(SubagentAsking {
                    item_id: item_id.to_owned(),
                    agent_type: agent_type.clone(),
                    description: description.clone(),
                    kind,
                });
            }
        }
        asking
    }

    /// The agent type and description subagent `item_id` of `session_id`
    /// was spawned with.
    fn native_subagent_spawn(&self, session_id: &str, item_id: &str) -> Option<(&String, &String)> {
        // A nested subagent's spawn is an item of the subagent that spawned it.
        let holder = self
            .native_subagent_sessions
            .get(&(session_id.to_owned(), item_id.to_owned()))
            .and_then(|mirror| self.find_meta(mirror)?.parent_session_id)
            .unwrap_or_else(|| session_id.to_owned());
        let timeline = &self.resident(&holder)?.timeline;
        timeline
            .entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.content {
                EntryContent::Item(ItemContent::Subagent {
                    agent_type,
                    description,
                    ..
                }) if entry.id == item_id => Some((agent_type, description)),
                _ => None,
            })
    }

    /// The parent process is gone, so no Subagent status will ever close the
    /// mirrors it was still running, nested ones included.
    pub(super) fn interrupt_native_subagent_work(
        &mut self,
        parent_session_id: &str,
        cx: &mut HostCx,
    ) {
        self.native_subagent_streams
            .retain(|(session_id, _), _| session_id != parent_session_id);
        // Mirrors belong to this provider. An execution child has its own
        // provider and remains independent when this one is intentionally detached.
        let mut native_children: HashMap<&str, Vec<&str>> = HashMap::new();
        for meta in &self.sessions {
            if meta.native_subagent.is_some()
                && let Some(parent) = meta.parent_session_id.as_deref()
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
        let running: Vec<_> = self
            .sessions
            .iter()
            .filter(|meta| {
                descendants.contains(meta.id.as_str())
                    && self.native_subagent_turns.get(&meta.id) == Some(&true)
            })
            .filter_map(|meta| Some((meta.id.clone(), meta.native_subagent.clone()?)))
            .collect();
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

fn lifecycle_item(event: &AgentEvent) -> Option<&ThreadItem> {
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

fn mirror_title(agent_type: &str, description: &str) -> String {
    let first_line = description.lines().next().unwrap_or_default().trim();
    format!("{agent_type}: {first_line}")
}
