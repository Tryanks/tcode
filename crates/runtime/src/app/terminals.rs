use super::tcode_plugins::terminal::RunEnding;
use super::*;
use crate::terminal::{TerminalEntry, TerminalProjection, TerminalUpdate};
use tcode_protocol::terminal::MAX_TERMINAL_CELLS;
use term::TermEvent;

impl AppState {
    pub(crate) fn reap_terminal_projections(&mut self) {
        self.terminal_projections
            .retain(|id, _| self.terminal_registry.terminal(*id).is_some());
    }

    pub(crate) fn terminal_handle(&self, terminal_id: u64) -> Option<Arc<term::Terminal>> {
        self.terminal_registry.terminal(terminal_id)
    }

    fn terminal_subscribed(&self, terminal_id: u64) -> bool {
        self.subscriptions
            .contains(&Topic::Terminal { terminal_id })
    }

    fn emit_terminal(&mut self, terminal_id: u64, event: ServerEvent, cx: &mut HostCx) {
        cx.emit_domain(Topic::Terminal { terminal_id }, event);
    }

    pub(crate) fn refresh_terminal_projection(&mut self, terminal_id: u64, cx: &HostCx) {
        let Some(terminal) = self.terminal_handle(terminal_id) else {
            return;
        };
        let projection = self
            .terminal_projections
            .entry(terminal_id)
            .or_insert_with(TerminalProjection::new);
        projection.reset(&terminal, cx.clock().now());
    }

    pub(crate) fn terminal_frame(&self, terminal_id: u64) -> Option<tcode_protocol::TerminalFrame> {
        Some(self.terminal_projections.get(&terminal_id)?.frame.clone())
    }

    pub(crate) fn on_terminal_events(
        &mut self,
        terminal_id: u64,
        bell: bool,
        clipboard: Option<tcode_protocol::terminal::TerminalClipboard>,
        cx: &mut HostCx,
    ) {
        let Some(projection) = self.terminal_projections.get_mut(&terminal_id) else {
            return;
        };
        projection.bell |= bell;
        if clipboard.is_some() {
            projection.clipboard = clipboard;
        }
        self.schedule_terminal_projection(terminal_id, cx);
    }

    pub(crate) fn write_terminal_input(
        &mut self,
        terminal_id: u64,
        bytes: Vec<u8>,
        cx: &mut HostCx,
    ) {
        if let Some(terminal) = self.terminal_handle(terminal_id) {
            terminal.write_input(bytes);
        }
        self.schedule_terminal_projection(terminal_id, cx);
    }

    pub(crate) fn schedule_terminal_projection(&mut self, terminal_id: u64, cx: &mut HostCx) {
        let Some(projection) = self.terminal_projections.get_mut(&terminal_id) else {
            return;
        };
        if projection.scheduled {
            return;
        }
        let now = cx.clock().now();
        let elapsed = projection
            .last_projected
            .map_or(crate::terminal::FRAME_INTERVAL, |at| {
                now.saturating_duration_since(at)
            });
        if elapsed >= crate::terminal::FRAME_INTERVAL {
            self.project_terminal(terminal_id, cx);
            return;
        }
        projection.scheduled = true;
        let frame = cx.clock().timer(crate::terminal::FRAME_INTERVAL - elapsed);
        let tick = cx.clone();
        cx.spawn_detached(async move {
            frame.await;
            tick.enqueue(move |state, cx| {
                if let Some(projection) = state.terminal_projections.get_mut(&terminal_id) {
                    projection.scheduled = false;
                }
                state.project_terminal(terminal_id, cx);
            });
        });
    }

    fn project_terminal(&mut self, terminal_id: u64, cx: &mut HostCx) {
        let Some(terminal) = self.terminal_handle(terminal_id) else {
            return;
        };
        if !self.terminal_subscribed(terminal_id) {
            return;
        }
        let Some(projection) = self.terminal_projections.get_mut(&terminal_id) else {
            return;
        };
        let update = projection.project(&terminal, cx.clock().now());
        let owes_history = projection.owes_history();
        match update {
            Some(TerminalUpdate::Frame(frame)) => self.emit_terminal(
                terminal_id,
                ServerEvent::TerminalFrame {
                    terminal_id,
                    frame: Box::new(frame),
                },
                cx,
            ),
            Some(TerminalUpdate::Delta(delta)) => self.emit_terminal(
                terminal_id,
                ServerEvent::TerminalDelta {
                    terminal_id,
                    delta: Box::new(delta),
                },
                cx,
            ),
            None => {}
        }
        if owes_history {
            self.schedule_terminal_projection(terminal_id, cx);
        }
    }

    pub(crate) fn resize_terminal(
        &mut self,
        terminal_id: u64,
        cols: u16,
        rows: u16,
        cell_width: u16,
        cell_height: u16,
        cx: &mut HostCx,
    ) {
        let Some(terminal) = self.terminal_handle(terminal_id) else {
            return;
        };
        terminal.resize_with_cell_size(
            usize::from(cols.min(MAX_TERMINAL_CELLS)),
            usize::from(rows.min(MAX_TERMINAL_CELLS)),
            u32::from(cell_width.max(1)),
            u32::from(cell_height.max(1)),
        );
        self.schedule_terminal_projection(terminal_id, cx);
    }

    pub(crate) fn clear_terminal(&mut self, terminal_id: u64, cx: &mut HostCx) {
        if let Some(terminal) = self.terminal_handle(terminal_id) {
            terminal.clear();
        }
        self.schedule_terminal_projection(terminal_id, cx);
    }

    fn terminals_kept_at(&self, thread_id: &str) -> ConversationDestination {
        self.resident(thread_id).map_or_else(
            || ConversationDestination::Thread(thread_id.to_owned()),
            conversation_destination,
        )
    }

    pub(super) fn terminals_of(&self, thread_id: &str) -> Option<&TerminalWorkspace> {
        match self.residents.live.get(thread_id) {
            Some(session) => Some(&session.terminal_workspace),
            None => self
                .terminal_workspaces
                .get(&self.terminals_kept_at(thread_id)),
        }
    }

    pub(super) fn terminals_of_mut(&mut self, thread_id: &str) -> &mut TerminalWorkspace {
        let kept_at = self.terminals_kept_at(thread_id);
        match self.residents.live.get_mut(thread_id) {
            Some(session) => &mut session.terminal_workspace,
            None => self.terminal_workspaces.entry(kept_at).or_default(),
        }
    }

    pub(super) fn terminal_owner(&self, terminal_id: u64) -> Option<&str> {
        let on_screen = self
            .residents
            .live
            .iter()
            .map(|(id, session)| (id.as_str(), &session.terminal_workspace));
        let kept = self
            .terminal_workspaces
            .iter()
            .filter_map(|(destination, workspace)| match destination {
                ConversationDestination::Thread(id) => Some((id.as_str(), workspace)),
                ConversationDestination::ProjectDraft(_) => None,
            });
        on_screen
            .chain(kept)
            .find_map(|(id, workspace)| workspace.terminal(terminal_id).map(|_| id))
    }

    pub(super) fn terminal_limit_reached(&self, thread_id: &str) -> bool {
        let open = self
            .terminals_of(thread_id)
            .map_or(0, |workspace| workspace.terminals.len());
        let pending = self
            .pending_terminal_spawns
            .get(thread_id)
            .into_iter()
            .flat_map(HashMap::values)
            .filter(|action| {
                !matches!(
                    action,
                    TerminalSpawnAction::Restart {
                        terminal_id: Some(_)
                    }
                )
            })
            .count();
        open + pending >= MAX_TERMINALS_PER_SESSION
    }

    pub(super) fn model_terminals_starting(&self, thread_id: &str) -> usize {
        self.pending_terminal_spawns
            .get(thread_id)
            .into_iter()
            .flat_map(HashMap::values)
            .filter(|action| matches!(action, TerminalSpawnAction::Model { .. }))
            .count()
    }

    pub(super) fn holds_terminal_context(&self, thread_id: &str, context_id: u64) -> bool {
        self.terminals_of(thread_id).is_some_and(|workspace| {
            workspace
                .contexts
                .iter()
                .any(|context| context.id == context_id)
        })
    }

    pub(super) fn restore_terminal_workspace(&mut self, active: &mut ActiveSession) {
        let destination = conversation_destination(active);
        if let Some(workspace) = self
            .terminal_workspaces
            .remove(&destination)
            .filter(TerminalWorkspace::kept)
        {
            active.terminal_workspace = workspace;
        }
    }

    pub(super) fn park_terminal_workspace(&mut self, active: &mut ActiveSession) {
        let workspace = std::mem::take(&mut active.terminal_workspace);
        if workspace.kept() {
            self.terminal_workspaces
                .insert(conversation_destination(active), workspace);
        }
    }

    pub fn set_terminal_height(&mut self, target_id: &str, height: f32, _cx: &mut HostCx) {
        if self.resident(target_id).is_some() {
            self.terminals_of_mut(target_id).height = height;
        }
    }

    pub(crate) fn terminal_panel_open(&self, target_id: &str) -> bool {
        self.terminals_of(target_id)
            .is_some_and(|workspace| workspace.open)
    }

    pub fn toggle_terminal_panel(&mut self, target_id: &str, cx: &mut HostCx) {
        if self.terminal_panel_open(target_id) {
            self.close_terminal_panel(target_id, cx);
        } else {
            self.open_terminal_panel(target_id, cx);
        }
    }

    pub(super) fn schedule_terminal_spawn(
        &mut self,
        session_id: String,
        cwd: PathBuf,
        action: TerminalSpawnAction,
        cx: &mut HostCx,
    ) {
        self.next_terminal_spawn_id = self
            .next_terminal_spawn_id
            .checked_add(1)
            .expect("terminal spawn id overflow");
        let spawn_id = self.next_terminal_spawn_id;
        let command = match &action {
            TerminalSpawnAction::Model { run, .. } => run.as_ref().map(|run| run.command.clone()),
            TerminalSpawnAction::Restart {
                terminal_id: Some(id),
            } => self
                .terminals_of(&session_id)
                .and_then(|workspace| workspace.terminal(*id)?.command.clone()),
            _ => None,
        };
        self.pending_terminal_spawns
            .entry(session_id.clone())
            .or_default()
            .insert(spawn_id, action);

        let configured = self.settings.terminal_shell.clone();
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let result = host_cx
                .unblock(move || {
                    let (shell, args) =
                        tcode_services::shell::terminal(configured.as_deref(), command.as_deref())?;
                    let label = term::shell_label(&shell);
                    let scoped = tcode_services::process::scoped_program(
                        shell,
                        args,
                        Some(&cwd),
                        Vec::new(),
                    );
                    term::Terminal::spawn_with_guard(
                        cwd,
                        scoped.program,
                        scoped.args,
                        label,
                        scoped.environment,
                        scoped
                            .scope
                            .map(|scope| Box::new(scope) as Box<dyn Send + Sync>),
                    )
                })
                .await;
            host_cx.enqueue(move |state, cx| {
                let pending = state
                    .pending_terminal_spawns
                    .get_mut(&session_id)
                    .and_then(|spawns| spawns.remove(&spawn_id));
                if state
                    .pending_terminal_spawns
                    .get(&session_id)
                    .is_some_and(HashMap::is_empty)
                {
                    state.pending_terminal_spawns.remove(&session_id);
                }
                let terminal_id = match pending {
                    None => None,
                    Some(TerminalSpawnAction::Model {
                        run,
                        space,
                        reach,
                        reply,
                    }) => {
                        let id = state.model_terminal_spawned(
                            &session_id,
                            run,
                            space,
                            reach,
                            result,
                            reply,
                            cx,
                        );
                        if id.is_none() {
                            state.fill_open_drawer(&session_id, cx);
                        }
                        id
                    }
                    Some(action) => state.user_terminal_spawned(&session_id, action, result, cx),
                };
                if let Some(terminal_id) = terminal_id {
                    state.show_spawned_terminal(&session_id, terminal_id, cx);
                }
            });
        });
    }

    fn user_terminal_spawned(
        &mut self,
        session_id: &str,
        action: TerminalSpawnAction,
        result: std::io::Result<term::Terminal>,
        cx: &mut HostCx,
    ) -> Option<u64> {
        self.resident(session_id)?;
        let terminal = match result {
            Ok(terminal) => terminal,
            Err(error) => {
                let error = error.to_string();
                let runtime_error = match action {
                    TerminalSpawnAction::Restart { .. } => RuntimeError::TerminalRestart { error },
                    _ => RuntimeError::TerminalStart { error },
                };
                self.report_error(runtime_error, cx);
                return None;
            }
        };
        if let TerminalSpawnAction::Restart {
            terminal_id: Some(id),
        } = action
        {
            self.end_run(session_id, id, RunEnding::RestartedByUser, cx);
        }
        let now_ms = cx.clock().unix_millis();
        let full = self.terminal_limit_reached(session_id);
        let workspace = self.terminals_of_mut(session_id);
        match action {
            TerminalSpawnAction::Open | TerminalSpawnAction::New => (workspace.terminals.len()
                < MAX_TERMINALS_PER_SESSION)
                .then(|| workspace.push(terminal, now_ms)),
            TerminalSpawnAction::Restart { terminal_id } => {
                if let Some(entry) = workspace
                    .terminals
                    .iter_mut()
                    .find(|entry| Some(entry.id) == terminal_id)
                {
                    entry.restart(terminal, now_ms);
                    Some(entry.id)
                } else {
                    (terminal_id.is_none() && workspace.active_id.is_none() && !full)
                        .then(|| workspace.push(terminal, now_ms))
                }
            }
            TerminalSpawnAction::Split { first, direction } => {
                if workspace.terminals.len() >= MAX_TERMINALS_PER_SESSION
                    || workspace.terminal(first).is_none()
                    || workspace.split_for(first).is_some()
                {
                    return None;
                }
                let second = workspace.push(terminal, now_ms);
                workspace.splits.push(TerminalSplit {
                    first,
                    second,
                    direction,
                });
                Some(second)
            }
            TerminalSpawnAction::Model { .. } => None,
        }
    }

    fn show_spawned_terminal(&mut self, thread_id: &str, terminal_id: u64, cx: &mut HostCx) {
        self.sync_terminal_handles();
        self.terminal_projections
            .insert(terminal_id, TerminalProjection::new());
        if self.terminal_subscribed(terminal_id) {
            self.refresh_terminal_projection(terminal_id, cx);
            if let Some(frame) = self.terminal_frame(terminal_id) {
                self.emit_terminal(
                    terminal_id,
                    ServerEvent::TerminalFrame {
                        terminal_id,
                        frame: Box::new(frame),
                    },
                    cx,
                );
            }
        }
        let Some((events, terminal)) = self
            .terminal_handle(terminal_id)
            .map(|terminal| (terminal.events(), Arc::downgrade(&terminal)))
        else {
            return;
        };
        let thread_id = thread_id.to_owned();
        let event_cx = cx.clone();
        cx.spawn_detached(async move {
            while let Ok(first) = events.recv().await {
                let (mut bell, mut clipboard, mut exited) = (false, None, false);
                let mut note = |event| match event {
                    TermEvent::Bell => bell = true,
                    TermEvent::ClipboardStore { kind, text } => {
                        clipboard = Some(tcode_protocol::terminal::TerminalClipboard {
                            selection: kind == term::rio_vt::clipboard::ClipboardType::Selection,
                            text,
                        });
                    }
                    TermEvent::Exited => exited = true,
                    TermEvent::Wakeup => {}
                };
                note(first);
                while let Ok(event) = events.try_recv() {
                    note(event);
                }
                let (thread_id, terminal) = (thread_id.clone(), terminal.clone());
                event_cx.enqueue(move |state, cx| {
                    if exited {
                        state.terminal_exited(&thread_id, terminal_id, &terminal, cx);
                    }
                    state.on_terminal_events(terminal_id, bell, clipboard, cx);
                });
            }
        });
    }

    pub(super) fn cancel_pending_terminal_spawns(&mut self, session_id: &str) {
        let commands: Vec<_> = self
            .terminals_of(session_id)
            .into_iter()
            .flat_map(|workspace| &workspace.terminals)
            .filter(|entry| !entry.in_drawer())
            .map(|entry| entry.id)
            .collect();
        if let Some(spawns) = self.pending_terminal_spawns.get_mut(session_id) {
            spawns.retain(|_, action| match action {
                TerminalSpawnAction::Model { .. } => true,
                TerminalSpawnAction::Restart {
                    terminal_id: Some(id),
                } => commands.contains(id),
                _ => false,
            });
            if spawns.is_empty() {
                self.pending_terminal_spawns.remove(session_id);
            }
        }
    }

    pub(crate) fn open_terminal_panel(&mut self, target_id: &str, cx: &mut HostCx) {
        let Some(active) = self.resident(target_id) else {
            return;
        };
        let cwd = active.meta.cwd.clone();
        let workspace = self.terminals_of_mut(target_id);
        workspace.open = true;
        if workspace.active_id.is_some() {
            return;
        }
        let already_pending = self
            .pending_terminal_spawns
            .get(target_id)
            .is_some_and(|spawns| {
                spawns.values().any(|action| {
                    matches!(
                        action,
                        TerminalSpawnAction::Open | TerminalSpawnAction::Model { run: None, .. }
                    )
                })
            });
        if !already_pending && !self.terminal_limit_reached(target_id) {
            self.schedule_terminal_spawn(target_id.to_owned(), cwd, TerminalSpawnAction::Open, cx);
        }
    }

    pub(super) fn fill_open_drawer(&mut self, target_id: &str, cx: &mut HostCx) {
        if self.terminal_panel_open(target_id) {
            self.open_terminal_panel(target_id, cx);
        }
    }

    pub fn close_terminal_panel(&mut self, target_id: &str, _cx: &mut HostCx) {
        if self.resident(target_id).is_none() {
            return;
        }
        self.terminals_of_mut(target_id).open = false;
        self.cancel_pending_terminal_spawns(target_id);
    }

    pub fn restart_terminal(&mut self, target_id: &str, named: Option<u64>, cx: &mut HostCx) {
        let Some(active) = self.resident(target_id) else {
            return;
        };
        let cwd = active.meta.cwd.clone();
        let workspace = self.terminals_of(target_id);
        if named
            .is_some_and(|id| workspace.is_none_or(|workspace| workspace.terminal(id).is_none()))
        {
            return;
        }
        let terminal_id = named.or(workspace.and_then(|workspace| workspace.active_id));
        if let Some(spawns) = self.pending_terminal_spawns.get_mut(target_id) {
            spawns.retain(|_, action| {
                !matches!(action, TerminalSpawnAction::Restart { terminal_id: pending } if *pending == terminal_id)
            });
        }
        self.schedule_terminal_spawn(
            target_id.to_owned(),
            cwd,
            TerminalSpawnAction::Restart { terminal_id },
            cx,
        );
    }

    pub(super) fn terminal_split_available(&self, thread_id: &str) -> bool {
        let Some(workspace) = self.terminals_of(thread_id) else {
            return false;
        };
        !self.terminal_limit_reached(thread_id)
            && workspace.active_id.is_some_and(|first| {
                workspace.split_for(first).is_none()
                    && !self.pending_terminal_spawns.get(thread_id).is_some_and(|spawns| {
                        spawns.values().any(|action| {
                            matches!(action, TerminalSpawnAction::Split { first: pending, .. } if *pending == first)
                        })
                    })
            })
    }

    pub fn new_terminal(&mut self, target_id: &str, cx: &mut HostCx) {
        if self.resident(target_id).is_none() || self.terminal_limit_reached(target_id) {
            return;
        }
        let cwd = self.spawn_cwd(target_id);
        self.schedule_terminal_spawn(target_id.to_owned(), cwd, TerminalSpawnAction::New, cx);
    }

    fn spawn_cwd(&self, target_id: &str) -> PathBuf {
        let Some(active) = self.resident(target_id) else {
            return PathBuf::new();
        };
        self.terminals_of(target_id)
            .and_then(TerminalWorkspace::active)
            .map(|entry| entry.terminal.working_directory())
            .filter(|cwd| cwd.is_dir())
            .unwrap_or_else(|| active.meta.cwd.clone())
    }

    pub fn activate_terminal(&mut self, target_id: &str, terminal_id: u64, _cx: &mut HostCx) {
        if self.resident(target_id).is_some() {
            self.terminals_of_mut(target_id).activate(terminal_id);
        }
    }

    pub fn close_terminal(&mut self, target_id: &str, terminal_id: u64, cx: &mut HostCx) {
        if self.resident(target_id).is_none() {
            return;
        }
        self.end_run(target_id, terminal_id, RunEnding::ClosedByUser, cx);
        let in_drawer = self
            .terminals_of(target_id)
            .and_then(|workspace| workspace.terminal(terminal_id))
            .is_some_and(TerminalEntry::in_drawer);
        self.terminals_of_mut(target_id).remove(terminal_id);
        if in_drawer {
            self.cancel_pending_terminal_spawns(target_id);
        } else {
            self.fill_open_drawer(target_id, cx);
        }
    }

    pub fn split_terminal(
        &mut self,
        target_id: &str,
        direction: TerminalSplitDirection,
        cx: &mut HostCx,
    ) {
        if self.resident(target_id).is_none() || !self.terminal_split_available(target_id) {
            return;
        }
        let Some(first) = self
            .terminals_of(target_id)
            .and_then(|workspace| workspace.active_id)
        else {
            return;
        };
        let cwd = self.spawn_cwd(target_id);
        self.schedule_terminal_spawn(
            target_id.to_owned(),
            cwd,
            TerminalSpawnAction::Split { first, direction },
            cx,
        );
    }

    pub fn capture_terminal_selection(
        &mut self,
        target_id: &str,
        terminal_id: u64,
        selection: Option<tcode_protocol::TerminalSelection>,
        _cx: &mut HostCx,
    ) {
        if self.resident(target_id).is_none() {
            return;
        }
        let Some(label) = self
            .terminals_of(target_id)
            .and_then(|workspace| workspace.terminal(terminal_id))
            .map(TerminalEntry::title)
        else {
            return;
        };
        if let Some(selection) = selection {
            self.terminals_of_mut(target_id).add_context(
                label,
                term::SelectedText {
                    line_start: selection.line_start,
                    line_end: selection.line_end,
                    text: selection.text,
                },
            );
        }
    }

    pub fn remove_terminal_context(&mut self, target_id: &str, context_id: u64, _cx: &mut HostCx) {
        if self.holds_terminal_context(target_id, context_id) {
            self.terminals_of_mut(target_id)
                .contexts
                .retain(|context| context.id != context_id);
        }
    }

    pub(crate) fn review_comments(&self, target_id: &str) -> &[ReviewComment] {
        let Some(id) = self
            .resident(target_id)
            .map(|active| active.meta.id.as_str())
        else {
            return &[];
        };
        self.review_comment_drafts
            .get(id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn add_review_comment(
        &mut self,
        target_id: &str,
        comment: ReviewComment,
        _cx: &mut HostCx,
    ) {
        if let Some(id) = self
            .resident(target_id)
            .map(|active| active.meta.id.clone())
        {
            self.review_comment_drafts
                .entry(id.clone())
                .or_default()
                .push(comment);
        }
    }

    pub fn remove_review_comment(&mut self, target_id: &str, index: usize, _cx: &mut HostCx) {
        let Some(id) = self
            .resident(target_id)
            .map(|active| active.meta.id.clone())
        else {
            return;
        };
        if let Some(comments) = self.review_comment_drafts.get_mut(&id)
            && index < comments.len()
        {
            comments.remove(index);
        }
    }

    pub(super) fn clear_review_comments(&mut self, target_id: &str, _cx: &mut HostCx) {
        if let Some(id) = self
            .resident(target_id)
            .map(|active| active.meta.id.clone())
        {
            self.review_comment_drafts.remove(&id);
        }
    }

    pub(super) fn clear_terminal_contexts(&mut self, target_id: &str) {
        if self
            .terminals_of(target_id)
            .is_some_and(|workspace| !workspace.contexts.is_empty())
        {
            self.terminals_of_mut(target_id).contexts.clear();
        }
    }
}

impl AppState {
    pub(super) fn close_settled_idle_terminals(&mut self, id: &str, cx: &mut HostCx) {
        let terminals: Vec<_> = self
            .terminals_of(id)
            .into_iter()
            .flat_map(|workspace| &workspace.terminals)
            .map(|entry| {
                let terminal = entry.terminal.clone();
                (entry.id, terminal.activity_mark(), terminal)
            })
            .collect();
        if terminals.is_empty() {
            return;
        }
        let revision = self.decision_revision(id);
        let id = id.to_owned();
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let idle = host_cx
                .unblock(move || {
                    terminals
                        .into_iter()
                        .filter(|(_, _, terminal)| terminal.idle_shell() == Some(true))
                        .collect::<Vec<_>>()
                })
                .await;
            host_cx.enqueue(move |state, _cx| {
                if state.decision_revision(&id) != revision
                    || !state.find_meta(&id).is_some_and(|meta| meta.is_settled())
                {
                    return;
                }
                for (terminal_id, mark, terminal) in idle {
                    if terminal.activity_mark() == mark
                        && state
                            .terminal_handle(terminal_id)
                            .is_some_and(|current| Arc::ptr_eq(&current, &terminal))
                    {
                        terminal.kill();
                    }
                }
            });
        });
    }
}
