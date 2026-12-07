use super::*;

impl AppState {
    /// The command asked for while the provider was starting; clears it.
    fn take_requested_command(&mut self, session_id: &str) -> Option<SessionCommand> {
        let session = self.resident_mut(session_id)?;
        if session
            .requested_command
            .as_ref()
            .is_some_and(provider_execution::command_uses_model)
            && let Runtime::Live(commands) = &session.runtime
            && commands.input_allowed().is_err()
        {
            return None;
        }
        session.requested_command.take()
    }

    /// Spawn the provider process for the active session if it isn't running.
    pub(super) fn ensure_started(&mut self, target_id: &str, cx: &mut HostCx) {
        let Some(session_id) = self
            .resident(target_id)
            .map(|session| session.meta.id.as_str())
            .map(str::to_owned)
        else {
            return;
        };
        self.ensure_session_started(&session_id, cx);
    }

    /// Spawn a provider for either the foreground session or a parked child.
    pub(super) fn ensure_session_started(&mut self, session_id: &str, cx: &mut HostCx) {
        // Nothing works in a thread whose project is moving away.
        if self.thread_moving(session_id) {
            return;
        }
        let idle = self
            .residents
            .live
            .get(session_id)
            .filter(|active| active.meta.id == session_id)
            .map(|active| matches!(active.runtime, Runtime::Idle))
            .or_else(|| {
                self.residents
                    .parked
                    .get(session_id)
                    .map(|active| matches!(active.runtime, Runtime::Idle))
            })
            .unwrap_or(false);
        if !idle {
            return;
        }
        let Some(meta) = self
            .resident(session_id)
            .map(|session| session.meta.clone())
        else {
            return;
        };
        let execution = match self.executions.prepare(&self.settings, &meta) {
            Ok(execution) => execution,
            Err(_) => return,
        };
        self.requeue_unconfirmed_steers(session_id, cx);
        self.next_start_generation = self
            .next_start_generation
            .checked_add(1)
            .expect("provider start generation overflow");
        let generation = self.next_start_generation;
        let collaboration_brief = self.collaboration_brief(&meta);
        let active = self.resident_mut(session_id).unwrap();
        if active.meta.moved_from.is_some() {
            // The native session belongs to the directory the thread left.
            active.meta.resume_cursor = None;
            active.meta.pending_fork = None;
        }
        active.runtime = Runtime::Starting { generation };
        active.provider_processes = agent::SessionProcesses::default();
        let processes = active.provider_processes.clone();
        let clock = agent::Clock::new(cx.clock().clone());
        active.mcp_servers_attached = true;
        active.idle_since = None;
        active.live_model = active.meta.model.clone();
        active.live_cwd = active.meta.cwd.clone();
        active.live_profile_id = active.meta.profile_id.clone();
        active.live_option_selections = active.meta.option_selections.clone();
        active.collaboration_brief = collaboration_brief.clone();
        active.live_collaboration_brief = collaboration_brief.clone();
        active.confirmed_option_selections.clear();
        active.confirmed_model = None;
        active.settings_refused = None;

        let meta = active.meta.clone();
        let settings = self.settings.clone();
        let launch_env = self.prepare_session_env(&meta, cx);
        let write_journal = meta
            .provider
            .caps()
            .relayed_history
            .then(|| self.write_journal_dir(&meta.id));
        // The thread switched accounts since its session last ran: that session
        // is copied into this profile's home before the provider resumes it.
        let transfer = meta
            .session_transfer_from
            .as_deref()
            .zip(meta.resume_cursor.clone())
            .map(|(home, cursor)| (self.prepare_profile_env(home, cx), cursor));
        let preview_registration = if meta.provider.caps().mcp_servers {
            if let Some(error) = self.mcp.unavailable.take() {
                self.report_error(RuntimeError::McpUnavailable { error }, cx);
            }
            self.preview_registration_for(&meta)
        } else {
            None
        };
        let pull_request_registration = if self.pull_request_tools_offered(meta.provider) {
            self.pull_request_registration_for(&meta)
        } else {
            None
        };
        let computer_use_registration = if computer_use_attaches(meta.provider, &self.settings) {
            self.computer_use_registration_for(&meta)
        } else {
            None
        };
        let control_registration = self.control_registration_for(&meta);
        let visualize_registration = self.visualize_registration_for(&meta);
        // A harness that keeps its servers' instructions from the model is given them here.
        let server_instructions = (!meta.provider.caps().mcp_server_instructions)
            .then(|| self.mcp_server_instructions(&meta))
            .filter(|servers| !servers.is_empty())
            .map(|servers| {
                let mut text = String::from("<mcp_server_instructions>\n");
                for (name, instructions) in servers {
                    text.push_str(&format!("## {name}\n{instructions}\n\n"));
                }
                text.push_str("</mcp_server_instructions>\n");
                text
            });
        let instructions: Vec<String> = pull_request_registration
            .is_some()
            .then(|| self.pull_request_instructions(&meta.id))
            .into_iter()
            .chain(collaboration_brief)
            .chain(server_instructions)
            .collect();
        let instructions = (!instructions.is_empty()).then(|| instructions.concat());
        let provider_launcher = self.provider_launcher.clone();
        let session_id = meta.id.clone();
        if let Some(cursor) = &meta.resume_cursor {
            log::info!(
                "starting provider {:?} with resume cursor: {}",
                meta.provider,
                cursor.0
            );
        } else {
            log::info!("starting provider {:?} (fresh session)", meta.provider);
        }

        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let mut transfer_failed = None;
            let result = async {
                let launch_env = launch_env.await.map_err(agent::AgentError::Spawn)?;
                if let Some((from, cursor)) = transfer {
                    let to = launch_env.clone();
                    let provider = meta.provider;
                    let copied = match from.await {
                        Ok(from) => {
                            host_cx
                                .unblock(move || {
                                    agent::transfer_session(provider, &from, &to, &cursor)
                                })
                                .await
                        }
                        Err(error) => Err(std::io::Error::other(error)),
                    };
                    if let Err(error) = copied {
                        log::warn!(
                            "session {} could not be carried to its new profile: {error}",
                            meta.id
                        );
                        transfer_failed = Some(error);
                    }
                }
                let mut opts = session_options(
                    &meta,
                    &settings,
                    launch_env,
                    McpServers {
                        preview: preview_registration,
                        computer_use: computer_use_registration,
                        control: control_registration,
                        visualize: visualize_registration,
                    },
                )
                .map_err(agent::AgentError::Spawn)?;
                opts.mcp_servers.extend(pull_request_registration);
                opts.instructions = instructions;
                opts.processes = processes.clone();
                opts.clock = clock.clone();
                opts.write_journal = write_journal;
                if transfer_failed.is_some() {
                    opts.resume = None;
                    opts.fork = None;
                }
                execution.launch(provider_launcher, opts).await
            }
            .await;
            host_cx.enqueue(move |state, cx| {
                let matches_active = state.residents.live.get(&session_id).is_some_and(|active| {
                    active.meta.id == session_id && active.is_starting_generation(generation)
                });
                // The session may have been parked (thread switch) while its
                // start was in flight; the attempt then adopts the parked entry.
                let matches_parked = !matches_active
                    && state
                        .resident(&session_id)
                        .is_some_and(|parked| parked.is_starting_generation(generation));
                if transfer_failed.is_some()
                    && (matches_active || matches_parked)
                    && let Some(resident) = state.resident_mut(&session_id)
                {
                    resident.fail_session_transfer();
                }
                match result {
                    Ok(handle) => {
                        if !matches_active && !matches_parked {
                            // Superseded by a newer start, or the session is gone.
                            let _ = handle.commands.try_send(SessionCommand::Shutdown);
                            processes.stop();
                            return;
                        }
                        let commands = handle.commands.clone();
                        let events = handle.events.clone();
                        let pump_session = session_id.clone();
                        let pump_commands = handle.commands.clone();
                        let pump_cx = cx.clone();
                        let pump = HostCx::spawn_background(cx, async move {
                            while let Ok(event) = events.recv().await {
                                let event_session = pump_session.clone();
                                let event_commands = pump_commands.clone();
                                pump_cx.enqueue(move |state, cx| {
                                    // A provider detached to idle may still have events
                                    // queued; they must not reach a restarted one.
                                    let current = state.resident(&event_session).is_some_and(
                                        |session| matches!(&session.runtime, Runtime::Live(live) if live.same_channel(&event_commands)),
                                    );
                                    if current {
                                        state.on_event(&event_session, event, cx);
                                    }
                                });
                            }
                            pump_cx.enqueue(move |state, cx| {
                                state.on_event_stream_ended(&pump_session, &pump_commands, cx);
                            });
                        });
                        if handle.started_anew
                            && let Some(resident) = state.resident_mut(&session_id)
                        {
                            // The session holds none of the conversation, which
                            // the next message hands it.
                            resident.meta.handoff_due = true;
                            let meta = resident.meta.clone();
                            state.persist_meta(&meta, cx);
                        }
                        if let Some(resident) = state.resident_mut(&session_id) {
                            resident.runtime = Runtime::Live(commands.clone());
                            resident._pump = Some(pump);
                            if let Some(descriptor) = resident.permission_descriptor() {
                                let id = match &descriptor {
                                    OptionDescriptor::Select { id, .. }
                                    | OptionDescriptor::Boolean { id, .. } => id.clone(),
                                };
                                let default = descriptor.default_value();
                                let selected = resident
                                    .meta
                                    .option_selections
                                    .iter()
                                    .find(|selection| selection.id == id);
                                let live = resident
                                    .live_option_selections
                                    .iter()
                                    .find(|selection| selection.id == id);
                                let selected_value = selected
                                    .map(|selection| selection.value.clone())
                                    .or_else(|| default.clone());
                                let live_value = live
                                    .map(|selection| selection.value.clone())
                                    .or(default);
                                if !descriptor.requires_restart(
                                    live_value.as_ref(),
                                    selected_value.as_ref(),
                                ) && let Some(selection) = selected
                                    && Some(selection) != live
                                {
                                    let _ = commands.try_send(SessionCommand::SetOption {
                                        id: selection.id.clone(),
                                        value: selection.value.clone(),
                                    });
                                }
                            }
                        }
                        if commands.configuration_changed() && !state.rewind_requests.contains_key(&session_id) {
                            state.resume_provider_queue(&session_id, cx);
                            return;
                        }
                        // A rewind waiting for the start takes the place of
                        // the queue's next message.
                        if state.send_waiting_rewinds(&session_id, &commands, cx) {
                        } else if let Some(command) = state.take_requested_command(&session_id) {
                            if commands.try_send(command).is_err() {
                                state.report_error(RuntimeError::ProcessGone, cx);
                            }
                        } else if !matches_active {
                            // Work through the parked queue exactly as a
                            // finished background turn would.
                            state.on_background_turn_completed(&session_id, cx);
                        } else if state.dispatch_next_queued(&session_id, cx).is_err() {
                            state.report_error(RuntimeError::ProcessGone, cx);
                        }
                    }
                    Err(err) => {
                        if (matches_active || matches_parked) && execution.allowed().is_err() {
                            if let Some(session) = state.resident_mut(&session_id) {
                                session.runtime = Runtime::Idle;
                            }
                            state.resume_provider_queue(&session_id, cx);
                            return;
                        }
                        if matches_active || matches_parked {
                            // The queue is deliberately KEPT in both cases: it
                            // holds text the user typed but that was never
                            // sent. It stays visible in the queue strip and
                            // flushes on the next successful start; clearing it
                            // would destroy their words along with the process.
                            if let Some(resident) = state.resident_mut(&session_id) {
                                resident.runtime = Runtime::Idle;
                                resident.delivery_in_flight = None;
                                resident.turn_in_flight = false;
                                resident.background_task_count = 0;
                                resident.background.clear();
                            }
                            state.settle_rewind_unanswered(
                                &session_id,
                                agent::RewindFailureReason::ProcessGone,
                                cx,
                            );
                            let error_event = AgentEvent::ProviderStartFailed {
                                error: err.to_string(),
                            };
                            state.record_event(&session_id, &error_event, cx);
                            let is_child = state.sessions.iter().any(|meta| {
                                meta.id == session_id && (meta.parent_session_id.is_some() || meta.remote_parent.is_some())
                            });
                            if is_child {
                                if let Some(child) = state.resident_mut(&session_id) {
                                    child.queue.clear();
                                }
                                state.fail_child_expectation(
                                    &session_id,
                                    &err.to_string(),
                                    cx,
                                );
                            }
                            state.evaluate_thread_settlement(&session_id, cx);
                            let missing_cwd = state
                                .find_meta(&session_id)
                                .filter(|meta| !meta.cwd.is_dir())
                                .map(|meta| (meta.project_id, meta.cwd));
                            let error = match (missing_cwd, err) {
                                (Some((project_id, cwd)), _) => {
                                    RuntimeError::WorkingDirectoryMissing {
                                        session_id: session_id.clone(),
                                        project_id,
                                        cwd,
                                    }
                                }
                                (None, agent::AgentError::BatchLineBreak { program }) => {
                                    RuntimeError::ProviderBatchLineBreak { program }
                                }
                                (None, err) => RuntimeError::ProviderStart {
                                    harness: state.thread_harness_name(&session_id),
                                    error: err.to_string(),
                                },
                            };
                            state.report_error(error, cx);
                        }
                    }
                }
            });
        });
    }

    /// The provider's event stream ended without a `SessionClosed`. If the
    /// session still owns that exact provider (same command channel, still
    /// Live), the adapter died without announcing it — and the lifecycle flags
    /// (`turn_in_flight`, `delivery_in_flight`, `background_task_count`) have
    /// no other reset path, so the thread would sit at "Working" forever.
    /// Synthesize the close so the ordinary teardown runs no matter which
    /// adapter exit path forgot to emit it. The same-channel check keeps a
    /// stale pump (session already closed, restarted, or shut down mid-event)
    /// from tearing down a successor provider.
    pub(super) fn on_event_stream_ended(
        &mut self,
        session_id: &str,
        pump_commands: &ProviderCommands,
        cx: &mut HostCx,
    ) {
        let still_owned = self
            .resident(session_id)
            .is_some_and(|session| match &session.runtime {
                Runtime::Live(current) => current.same_channel(pump_commands),
                _ => false,
            });
        if !still_owned {
            return;
        }
        log::warn!(
            "provider event stream for {session_id} ended without SessionClosed; synthesizing close"
        );
        self.on_event(
            session_id,
            AgentEvent::SessionClosed {
                reason: Some("provider event stream ended without a close".into()),
            },
            cx,
        );
    }

    pub(super) fn meta_mut(&mut self, session_id: &str) -> Option<&mut SessionMeta> {
        // Parked sessions keep receiving meta updates (resume cursor, updated_at)
        // — losing the cursor while parked would break the next cold resume.
        self.resident_mut(session_id)
            .map(|session| &mut session.meta)
    }

    pub(super) fn persist_meta(&mut self, meta: &SessionMeta, cx: &mut HostCx) {
        self.enqueue_store_write(
            StoreWrite::UpsertMeta {
                meta: Box::new(meta.clone()),
                initial: false,
            },
            cx,
        );
        self.adopt_meta(meta.clone(), cx);
    }

    /// Take `meta` as the thread's, its store write made by the caller.
    pub(super) fn adopt_meta(&mut self, meta: SessionMeta, cx: &mut HostCx) {
        let old_parent = self
            .sessions
            .iter()
            .find(|old| old.id == meta.id)
            .and_then(|old| old.parent_session_id.clone());
        let parent_changed = self
            .sessions
            .iter()
            .find(|old| old.id == meta.id)
            .is_some_and(|old| old.parent_session_id.is_some() != meta.parent_session_id.is_some());
        if parent_changed {
            self.thread_activity.remove(&meta.id);
        }
        self.advance_decision_revision(&meta.id);
        let id = meta.id.clone();
        let former_parent =
            old_parent.filter(|parent| Some(parent) != meta.parent_session_id.as_ref());
        self.upsert_session_in_memory(meta);
        cx.enqueue(move |state, cx| {
            state.evaluate_thread_settlement(&id, cx);
            if let Some(parent) = former_parent {
                state.evaluate_thread_settlement(&parent, cx);
            }
        });
    }

    /// Close what this thread's provider leaves open before it goes away: the
    /// persisted turn and requests, and its native subagent mirrors. Execution
    /// children own independent providers and keep running.
    pub(super) fn retire_provider_work(&mut self, id: &str, cx: &mut HostCx) {
        let has_open_work = self.resident(id).is_some_and(|session| {
            !session.draft
                && !matches!(session.runtime, Runtime::Idle)
                && (session.turn_in_flight
                    || session.delivery_in_flight.is_some()
                    || session.background_task_count > 0
                    || session.timeline.turn_running
                    || !session.timeline.pending_approvals.is_empty()
                    || session.timeline.pending_user_input.is_some())
        });
        if has_open_work {
            self.record_event(id, &AgentEvent::SessionClosed { reason: None }, cx);
        }
        self.interrupt_native_subagent_work(id, cx);
        self.clear_approvals(id);
    }

    /// Detach this thread's provider and keep the thread resident. Events the
    /// old provider still has queued are dropped by the pump's channel check.
    pub(super) fn detach_provider_to_idle(&mut self, id: &str, cx: &mut HostCx) {
        self.retire_provider_work(id, cx);
        if let Some(session) = self.resident_mut(id) {
            session.shutdown_to_idle();
        }
    }

    pub(crate) fn shutdown_active(&mut self, target_id: &str, cx: &mut HostCx) {
        self.revoke_computer_use_registration(target_id);
        if let Some(session_id) = self
            .resident(target_id)
            .map(|session| session.meta.id.as_str())
            .map(str::to_string)
        {
            self.clear_approvals(&session_id);
            self.drop_rewind_requests(&session_id);
        }
        if let Some(active) = self.residents.live.remove(target_id) {
            if active.draft && self.archived_sharing_affected(&active.meta) {
                self.archived_revision += 1;
            }
            active.stop_provider();
        }
        self.release_stale_session_logs(cx);
    }

    /// Shut down every provider process before the application exits.
    pub fn shutdown_all(&mut self, cx: &mut HostCx) {
        self.stop_storage_pass();
        self.stop_pull_request_workers();
        for id in self
            .mcp
            .computer_use_registrations
            .keys()
            .cloned()
            .collect::<Vec<_>>()
        {
            self.revoke_computer_use_registration(&id);
        }
        for id in self.residents.live.keys().cloned().collect::<Vec<_>>() {
            self.shutdown_active(&id, cx);
        }
        for (_, parked) in self.residents.parked.drain() {
            parked.stop_provider();
        }
        // Drop every conversation-owned PTY, including those parked while an
        // idle thread was off screen.
        self.terminal_workspaces.clear();
        self.rewind_requests.clear();
        self.rewind_previews.clear();
    }

    /// Leave the active session without killing its provider or in-memory work.
    /// Every "switch away" path goes through here; only destructive paths use
    /// `shutdown_active` directly.
    pub(super) fn park_active(&mut self, target_id: &str, cx: &mut HostCx) {
        let Some(mut active) = self.residents.live.remove(target_id) else {
            return;
        };
        if active.draft && self.archived_sharing_affected(&active.meta) {
            self.archived_revision += 1;
        }
        self.park_terminal_workspace(&mut active);
        let native_rewind_pending = self.rewind_requests.contains_key(&active.meta.id);
        let native_subagents_running = self.has_running_native_subagents(&active.meta.id);
        let has_work = active.turn_in_flight
            || active.delivery_in_flight.is_some()
            || !active.queue.is_empty()
            || active.background_task_count > 0
            || native_subagents_running
            || native_rewind_pending;
        let parkable = active.draft
            || has_work
            || matches!(active.runtime, Runtime::Live(_) | Runtime::Starting { .. })
            || self.event_records.contains_key(target_id);
        if !parkable {
            self.release_stale_session_logs(cx);
            return;
        }
        let session_id = active.meta.id.clone();
        if has_work {
            active.idle_since = None;
        }
        self.residents.park(active);
        self.reschedule_scheduled_wake(cx);
        if !has_work {
            self.mark_resident_idle(&session_id, cx);
        }
    }

    /// Start the idle grace and enforce the parked LRU bound. A live provider
    /// keeps the grace its last turn end started, so parking a thread does not
    /// extend its process's life.
    pub(super) fn mark_resident_idle(&mut self, session_id: &str, cx: &mut HostCx) {
        let rewind_pending = self.rewind_requests.contains_key(session_id);
        let native_subagents_running = self.has_running_native_subagents(session_id);
        // A draft holding text exists nowhere but here, so it never idles out.
        let Some(session) = self.residents.resident_mut(session_id).filter(|session| {
            !rewind_pending
                && !native_subagents_running
                && session.fully_idle()
                && !session.holds_draft_text()
        }) else {
            return;
        };
        let armed = session
            .idle_since
            .filter(|_| matches!(session.runtime, Runtime::Live(_)));
        let idle_since = armed.unwrap_or_else(|| cx.clock().now());
        session.idle_since = Some(idle_since);

        let mut residents: Vec<_> = self
            .residents
            .parked
            .iter()
            .filter(|(id, session)| {
                session.fully_idle()
                    && !self.rewind_requests.contains_key(id.as_str())
                    && !self.has_running_native_subagents(id.as_str())
            })
            .filter_map(|(id, session)| {
                session.idle_since.map(|idle| {
                    let replay = !session.draft && matches!(session.runtime, Runtime::Idle);
                    let bytes = if replay {
                        self.event_records
                            .get(id)
                            .map_or(0, SessionLog::retained_bytes)
                    } else {
                        0
                    };
                    (id.clone(), idle, replay, bytes)
                })
            })
            .collect();
        residents.sort_unstable_by_key(|(_, idle, _, _)| *idle);
        for (id, _, replay, bytes) in &residents {
            if *replay && *bytes > MAX_IDLE_REPLAY_BYTES {
                self.drop_background(id, cx);
            }
        }
        residents.retain(|(_, _, replay, bytes)| !*replay || *bytes <= MAX_IDLE_REPLAY_BYTES);
        let mut replay_count = residents.iter().filter(|(_, _, replay, _)| *replay).count();
        let mut replay_bytes: usize = residents.iter().map(|(_, _, _, bytes)| *bytes).sum();
        while replay_count > MAX_IDLE_REPLAY_RESIDENTS
            || replay_bytes > MAX_IDLE_REPLAY_BYTES
            || residents.len() > MAX_IDLE_RESIDENTS
        {
            let replay_over =
                replay_count > MAX_IDLE_REPLAY_RESIDENTS || replay_bytes > MAX_IDLE_REPLAY_BYTES;
            let oldest = residents
                .iter()
                .position(|(_, _, replay, _)| !replay_over || *replay)
                .expect("an exceeded replay budget has an idle replay resident");
            let (id, _, replay, bytes) = residents.remove(oldest);
            log::info!("evicting idle resident {id}");
            self.drop_background(&id, cx);
            replay_count -= usize::from(replay);
            replay_bytes -= bytes;
        }

        if armed.is_some() {
            return;
        }
        let session_id = session_id.to_string();
        let grace = cx.clock().timer_at(idle_since + RESIDENT_IDLE_GRACE);
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            grace.await;
            host_cx.enqueue(move |state, cx| state.reap_idle_resident(&session_id, idle_since, cx));
        });
    }

    /// The idle grace timer's expiry: act only if the resident is still in the
    /// idle period the timer was started for. A parked resident is forgotten;
    /// a viewed one keeps its timeline and only loses its provider process.
    pub(super) fn reap_idle_resident(
        &mut self,
        session_id: &str,
        idle_since: Instant,
        cx: &mut HostCx,
    ) {
        let still_idle = !self.rewind_requests.contains_key(session_id)
            && !self.has_running_native_subagents(session_id)
            && self.residents.resident(session_id).is_some_and(|session| {
                session.idle_since == Some(idle_since) && session.fully_idle()
            });
        if !still_idle {
            return;
        }
        if self.residents.parked.contains_key(session_id) {
            self.drop_background(session_id, cx);
        } else if let Some(viewed) = self.residents.live.get_mut(session_id)
            && matches!(viewed.runtime, Runtime::Live(_))
        {
            log::info!("shutting down idle provider of viewed session {session_id}");
            viewed.shutdown_to_idle();
        }
    }

    /// Shut down and forget a parked session (archive/delete paths).
    pub(super) fn drop_background(&mut self, session_id: &str, cx: &mut HostCx) {
        self.revoke_computer_use_registration(session_id);
        self.clear_approvals(session_id);
        self.drop_rewind_requests(session_id);
        if let Some(parked) = self.residents.take_parked(session_id) {
            parked.stop_provider();
        }
        self.release_stale_session_logs(cx);
        self.reschedule_scheduled_wake(cx);
    }

    pub(super) fn close_orchestrator_children(&mut self, parent_id: &str, cx: &mut HostCx) {
        // Nested subagent mirrors hang under other mirrors, yet they belong to
        // the one provider process that just closed.
        let descendants = descendant_session_ids(&self.sessions, parent_id);
        let child_ids: Vec<_> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.parent_session_id.as_deref() == Some(parent_id)
                    || (meta.native_subagent.is_some() && descendants.contains(&meta.id))
            })
            .map(|meta| meta.id.clone())
            .collect();
        for child_id in child_ids {
            self.drop_background(&child_id, cx);
            self.revoke_preview_registration(&child_id);
            self.revoke_pull_request_registration(&child_id);
            self.revoke_control_registration(&child_id);
            self.revoke_visualize_registration(&child_id);
        }
        self.revoke_preview_registration(parent_id);
        self.revoke_pull_request_registration(parent_id);
        self.revoke_computer_use_registration(parent_id);
        self.revoke_control_registration(parent_id);
        self.revoke_visualize_registration(parent_id);
    }

    pub(super) fn revoke_preview_registration(&mut self, session_id: &str) {
        if let Some(registration) = self.mcp.preview_registrations.remove(session_id)
            && let Some(tokens) = &self.mcp.preview_tokens
        {
            tokens.revoke(&registration.bearer_token);
        }
    }

    pub(super) fn report_error(&mut self, error: RuntimeError, cx: &mut HostCx) {
        log::error!("{error:?}");
        emit_runtime(cx, RuntimeEvent::Error(error));
    }
}
