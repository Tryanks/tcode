use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tcode_client::machines::{
    MACHINE_REFUSES, MACHINE_REMOVED, MACHINE_UNREACHABLE, MachineLink, NO_GROUP, NOT_MEMBER,
    PROTOCOL_MISMATCH,
};
use tcode_core::control::{Reach, RemoteChild, RemoteChildState, RemoteParent};
use tcode_core::settlement::AgentReport;
use tcode_core::ui::ConversationDestination;
use tcode_protocol::{
    Command, EndedProjectMove, MachineRequest, MachineResponse, MoveBlocker, MoveOutcome, MovePart,
    MovePause, MovePhase, MoveState, ProjectMovePreview, ProjectMoveStatus, ProjectMovesState,
};
use tcode_services::project_move as disk;
use tcode_services::store::Mutation;

use crate::app::*;

pub(crate) const PROJECT_MOVING: &str = "project_moving";
pub(crate) const THREAD_MOVED: &str = "thread_moved";

fn refusal(code: &str, message: impl Into<String>) -> ProtocolError {
    ProtocolError::new(code, message)
}

fn host_stopped() -> ProtocolError {
    refusal("transport_closed", "Host stopped before the move was done.")
}

#[derive(Default)]
pub(crate) struct Moves {
    outgoing: BTreeMap<String, Outgoing>,
    aborting: HashMap<String, Journal>,
    aborts_waiting: bool,
    pub(super) moved_threads: HashMap<String, String>,
    pub(super) arrived: HashMap<String, tcode_services::store::MoveIn>,
    pub(super) committing: HashMap<String, String>,
    ended: Vec<EndedProjectMove>,
    next_run: u64,
    unreadable: Option<UnreadableFile>,
}

struct Outgoing {
    journal: Journal,
    phase: MovePhase,
    done: u64,
    total: u64,
    paused: Option<MovePause>,
    commit_unknown: bool,
    run: u64,
    driver: Option<HostTask<()>>,
    waits: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Journal {
    move_id: String,
    project_id: String,
    machine: String,
    root: String,
    include_ignored: bool,
    project_name: String,
    project_root: PathBuf,
    thread_ids: Vec<String>,
    stage: Stage,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    former_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reach: Option<Reach>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Stage {
    Sending,
    CommitSent,
    Committed { project_id: String },
    Aborting,
}

impl Journal {
    fn limit(&self) -> Option<Vec<String>> {
        self.reach.as_ref().and_then(Reach::limit)
    }

    fn ended(&self, outcome: MoveOutcome) -> EndedProjectMove {
        EndedProjectMove {
            move_id: self.move_id.clone(),
            project_id: self.project_id.clone(),
            project_name: self.project_name.clone(),
            machine: self.machine.clone(),
            thread_ids: self.thread_ids.clone(),
            outcome,
        }
    }

    fn record(&self) -> Mutation {
        Mutation::put_move_record(
            &self.move_id,
            serde_json::to_vec(self).expect("a move journal serializes"),
        )
    }
}

fn wait_after(waits: u32) -> Duration {
    Duration::from_secs(5u64.saturating_mul(1 << waits.min(5)).min(120))
}

enum Stop {
    Superseded,
    Unreachable(MovePause),
    Failed(MovePause),
}

fn failed(message: String) -> Stop {
    Stop::Failed(MovePause::Failed { message })
}

fn stop_for(error: ProtocolError) -> Stop {
    match error.code.as_str() {
        MACHINE_UNREACHABLE => Stop::Unreachable(MovePause::Unreachable),
        NO_GROUP => Stop::Unreachable(MovePause::NoGroup),
        MACHINE_REFUSES => Stop::Unreachable(MovePause::Refused),
        PROTOCOL_MISMATCH => Stop::Failed(MovePause::Version),
        NOT_MEMBER => Stop::Failed(MovePause::NotMember),
        _ => failed(format!("{}: {}", error.code, error.message)),
    }
}

impl AppState {
    pub(crate) fn resume_project_moves(&mut self, cx: &mut HostCx) {
        let named = |what: &'static str| {
            move |error: std::io::Error| {
                std::io::Error::new(error.kind(), format!("{what}: {error}"))
            }
        };
        let (moved, moved_unreadable) = UnreadableFile::read(
            self.store
                .moved_threads()
                .map_err(named("where moved threads went")),
        );
        let (arrived, arrived_unreadable) = UnreadableFile::read(
            self.store
                .moves_in()
                .map_err(named("the moves that arrived")),
        );
        let (records, records_unreadable) = UnreadableFile::read(
            self.store
                .project_moves()
                .map_err(named("the projects moving away")),
        );
        let mut journals = Vec::new();
        let mut journal_unreadable = None;
        for body in records {
            match serde_json::from_slice::<Journal>(&body) {
                Ok(journal) => journals.push(journal),
                Err(error) => {
                    journal_unreadable = UnreadableFile::read::<()>(Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("a project move this build cannot read: {error}"),
                    )))
                    .1;
                }
            }
        }
        self.moves.moved_threads = moved;
        self.moves.arrived = arrived;
        self.moves.unreadable = moved_unreadable
            .or(arrived_unreadable)
            .or(records_unreadable)
            .or(journal_unreadable);
        for journal in journals {
            if journal.stage == Stage::Aborting {
                self.moves.aborting.insert(journal.move_id.clone(), journal);
                continue;
            }
            let phase = match journal.stage {
                Stage::Sending => MovePhase::Preparing,
                _ => MovePhase::Committing,
            };
            let project_id = journal.project_id.clone();
            self.insert_outgoing(journal, phase);
            self.start_move_driver(&project_id, cx);
        }
        if !self.moves.aborting.is_empty() {
            self.retry_aborts(0, cx);
        }
    }

    pub(super) fn move_records_refusal(&mut self, cx: &mut HostCx) -> Option<ProtocolError> {
        let unreadable = self.moves.unreadable.as_mut()?;
        let first = unreadable.first_refusal().is_some();
        let error = unreadable.refusal();
        if first {
            self.report_error(
                RuntimeError::FileUnreadable {
                    error: error.clone(),
                },
                cx,
            );
        }
        Some(refusal("move_records_unreadable", error))
    }

    fn insert_outgoing(&mut self, journal: Journal, phase: MovePhase) -> u64 {
        self.moves.next_run += 1;
        let run = self.moves.next_run;
        self.moves.outgoing.insert(
            journal.project_id.clone(),
            Outgoing {
                commit_unknown: journal.stage == Stage::CommitSent,
                journal,
                phase,
                done: 0,
                total: 0,
                paused: None,
                run,
                driver: None,
                waits: 0,
            },
        );
        run
    }

    pub(crate) fn project_moving(&self, project_id: &str) -> bool {
        self.moves.outgoing.contains_key(project_id)
    }

    pub(crate) fn thread_moving(&self, id: &str) -> bool {
        self.moves.outgoing.values().any(|outgoing| {
            outgoing
                .journal
                .thread_ids
                .iter()
                .any(|moving| moving == id)
        }) || self
            .current_meta(id)
            .and_then(|meta| meta.project_id.as_deref())
            .is_some_and(|project| self.project_moving(project))
    }

    pub(crate) fn moved_thread_machine(&self, id: &str) -> Option<&str> {
        self.moves.moved_threads.get(id).map(String::as_str)
    }

    pub(crate) fn move_refusal(&self, command: &Command) -> Option<ProtocolError> {
        let project = match command {
            Command::MoveSession { project_id, .. }
            | Command::SetProjectIcon { project_id, .. }
            | Command::SetProjectRoot { project_id, .. }
            | Command::DeleteProject { project_id }
            | Command::StartDraft { project_id, .. }
            | Command::StartExternalImport { project_id, .. } => Some(project_id),
            _ => None,
        };
        if project.is_some_and(|project| self.project_moving(project)) {
            return Some(project_moving());
        }
        let id = command.session_id()?;
        if matches!(
            command,
            Command::MarkSessionRead { .. }
                | Command::MarkSessionUnread { .. }
                | Command::LoadBranches { .. }
                | Command::SetTerminalHeight { .. }
                | Command::ToggleTerminalPanel { .. }
                | Command::CloseTerminalPanel { .. }
        ) {
            return None;
        }
        if self.thread_moving(id) {
            return Some(project_moving());
        }
        if self.current_meta(id).is_none()
            && let Some(machine) = self.moved_thread_machine(id)
        {
            return Some(moved_away(id, machine));
        }
        None
    }

    fn moving_threads(&self, project_id: &str) -> Vec<SessionMeta> {
        self.project_descendant_ids(project_id)
            .iter()
            .filter_map(|id| self.find_meta(id))
            .collect()
    }

    fn local_blockers(&self, project: &Project, threads: &[SessionMeta]) -> Vec<MoveBlocker> {
        let mut blockers = Vec::new();
        if project.quick_chat {
            blockers.push(MoveBlocker::QuickChat);
        }
        let (mut running, mut pending, mut queued, mut terminals) = (0, 0, 0, 0);
        let live = |workspace: &TerminalWorkspace| {
            let terminals = workspace.terminals.iter();
            terminals
                .filter(|entry| entry.terminal.exit().is_none())
                .count()
        };
        let parked = |destination: ConversationDestination| {
            self.terminal_workspaces.get(&destination).map_or(0, live)
        };
        for meta in threads {
            terminals += parked(ConversationDestination::Thread(meta.id.clone()));
            terminals += self.model_terminals_starting(&meta.id);
            pending += self.approval_requests(&meta.id).len();
            let Some(active) = self.resident(&meta.id) else {
                continue;
            };
            if active.turn_in_flight
                || active.delivery_in_flight.is_some()
                || active.background_work() > 0
                || active.preparing_turn()
                || active.timeline.turn_running
            {
                running += 1;
            }
            if active.timeline.pending_user_input.is_some() {
                pending += 1;
            }
            if !active.queue.is_empty() {
                queued += 1;
            }
            terminals += live(&active.terminal_workspace);
        }
        terminals += parked(ConversationDestination::ProjectDraft(project.id.clone()));
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        if running > 0 {
            blockers.push(MoveBlocker::ThreadsRunning(count(running)));
        }
        if pending > 0 {
            blockers.push(MoveBlocker::PendingApprovals(count(pending)));
        }
        if queued > 0 {
            blockers.push(MoveBlocker::QueuedMessages(count(queued)));
        }
        if terminals > 0 {
            blockers.push(MoveBlocker::TerminalsOpen(count(terminals)));
        }
        blockers
    }

    fn move_target(&self, project_id: &str) -> Result<(MachineLink, Project), ProtocolError> {
        let link = self.machine_link()?.clone();
        let project = self
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .cloned()
            .ok_or_else(|| refusal("unknown_project", "This project is no longer available."))?;
        Ok((link, project))
    }

    pub(crate) fn move_project(
        &mut self,
        project_id: &str,
        machine: &str,
        root: &str,
        include_ignored: bool,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        if let Some(error) = self.move_records_refusal(cx) {
            return cx.spawn_background(async move { Err(error) });
        }
        if self.project_moving(project_id) {
            return cx.spawn_background(async move { Err(already_moving()) });
        }
        let prepared = self.move_target(project_id).and_then(|(link, project)| {
            let threads = self.moving_threads(project_id);
            blocked(self.local_blockers(&project, &threads))?;
            Ok((link, project, threads))
        });
        let host = cx.clone();
        let reach = cx.reach.clone();
        let (machine, root, project_id) =
            (machine.to_owned(), root.to_owned(), project_id.to_owned());
        cx.spawn_background(async move {
            let (link, project, threads) = prepared?;
            let checkouts = {
                let (root, threads) = (project.root.clone(), threads.clone());
                host.unblock(move || code_blockers(&root, &threads)).await
            };
            blocked(checkouts.map_err(|message| refusal("move_preview_failed", message))?)?;
            let thread_ids: Vec<String> = threads.iter().map(|meta| meta.id.clone()).collect();
            match link
                .call(
                    &machine,
                    MachineRequest::MovePreflight {
                        project_name: project.name.clone(),
                        root: Some(root.clone()),
                        thread_ids: thread_ids.clone(),
                    },
                    reach.as_ref().and_then(Reach::limit),
                )
                .await?
            {
                MachineResponse::MovePreflight { .. } => {}
                other => return Err(unexpected(&other)),
            }
            host.enqueue_and_wait(move |app, cx| {
                if app.project_moving(&project.id) {
                    return Err(already_moving());
                }
                let threads = app.moving_threads(&project.id);
                blocked(app.local_blockers(&project, &threads))?;
                let journal = Journal {
                    move_id: uuid::Uuid::new_v4().to_string(),
                    project_id: project.id.clone(),
                    machine,
                    root,
                    include_ignored,
                    project_name: project.name.clone(),
                    project_root: project.root.clone(),
                    thread_ids: threads.iter().map(|meta| meta.id.clone()).collect(),
                    stage: Stage::Sending,
                    former_ids: project.former_ids.clone(),
                    reach,
                };
                app.stop_moving_providers(&journal.thread_ids, cx);
                app.insert_outgoing(journal, MovePhase::Preparing);
                app.start_move_driver(&project_id, cx);
                Ok(())
            })
            .await
            .map_err(|()| host_stopped())?
        })
    }

    pub(crate) fn resume_project_move(
        &mut self,
        project_id: &str,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let result = match self.moves.outgoing.get(project_id) {
            None => Err(refusal("no_project_move", "This project is not moving.")),
            Some(outgoing) if outgoing.phase == MovePhase::Cancelling => {
                Err(refusal("move_cancelling", "This move is being cancelled."))
            }
            Some(outgoing) => {
                if outgoing.phase == MovePhase::Paused && outgoing.driver.is_none() {
                    self.start_move_driver(project_id, cx);
                }
                Ok(())
            }
        };
        cx.spawn_background(async move { result })
    }

    fn stop_moving_providers(&mut self, ids: &[String], cx: &mut HostCx) {
        for id in ids {
            self.stop_resident(id, cx);
            self.terminal_workspaces
                .remove(&ConversationDestination::Thread(id.clone()));
        }
    }

    fn start_move_driver(&mut self, project_id: &str, cx: &mut HostCx) {
        let Ok(link) = self.machine_link().cloned() else {
            self.pause_move(project_id, None, Stop::Unreachable(MovePause::NoGroup), cx);
            return;
        };
        let Some(outgoing) = self.moves.outgoing.get_mut(project_id) else {
            return;
        };
        let driver = Driver {
            host: cx.clone(),
            link,
            store: self.store.clone(),
            project_id: project_id.to_owned(),
            run: outgoing.run,
        };
        outgoing.driver = Some(cx.spawn_background(driver.drive()));
        self.publish_project_moves(cx);
    }

    fn pause_move(&mut self, project_id: &str, run: Option<u64>, stop: Stop, cx: &mut HostCx) {
        let Some(outgoing) = self
            .moves
            .outgoing
            .get_mut(project_id)
            .filter(|outgoing| run.is_none_or(|run| run == outgoing.run))
        else {
            return;
        };
        outgoing.driver = None;
        let retry = match stop {
            Stop::Superseded => return,
            Stop::Unreachable(pause) => {
                outgoing.paused = Some(pause);
                true
            }
            Stop::Failed(pause) => {
                outgoing.paused = Some(pause);
                false
            }
        };
        outgoing.phase = MovePhase::Paused;
        if retry {
            let (wait, run) = (wait_after(outgoing.waits), outgoing.run);
            outgoing.waits += 1;
            let timer = cx.clock().timer(wait);
            let host = cx.clone();
            let project_id = project_id.to_owned();
            cx.spawn_detached(async move {
                timer.await;
                host.enqueue(move |app, cx| {
                    if app.moves.outgoing.get(&project_id).is_some_and(|outgoing| {
                        outgoing.run == run
                            && outgoing.phase == MovePhase::Paused
                            && outgoing.driver.is_none()
                    }) {
                        app.start_move_driver(&project_id, cx);
                    }
                });
            });
        }
        self.publish_project_moves(cx);
    }

    pub(crate) fn cancel_project_move(
        &mut self,
        project_id: &str,
        force: bool,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let refused = |error| cx.spawn_background(async move { Err(error) });
        let Some(outgoing) = self.moves.outgoing.get_mut(project_id) else {
            return refused(refusal("no_project_move", "This project is not moving."));
        };
        if outgoing.phase == MovePhase::Cancelling {
            return refused(refusal("move_cancelling", "This move is being cancelled."));
        }
        match outgoing.journal.stage {
            Stage::Committed { .. } => {
                return refused(refusal(
                    "move_committed",
                    "The other machine has the project now; this machine is letting it go.",
                ));
            }
            Stage::CommitSent if !force => {
                return refused(refusal(
                    "move_commit_unknown",
                    "The other machine was asked to take the project and has not said whether \
                     it did; the move can only be cancelled by accepting that it may have.",
                ));
            }
            _ => {}
        }
        let forced = outgoing.journal.stage == Stage::CommitSent;
        self.moves.next_run += 1;
        outgoing.run = self.moves.next_run;
        outgoing.phase = MovePhase::Cancelling;
        outgoing.paused = None;
        let driver = outgoing.driver.take();
        let mut journal = outgoing.journal.clone();
        journal.stage = Stage::Aborting;
        let ended = journal.ended(MoveOutcome::Cancelled { forced });
        self.publish_project_moves(cx);
        let link = self.machine_link().ok().cloned();
        let store = self.store.clone();
        let host = cx.clone();
        let project_id = project_id.to_owned();
        cx.spawn_background(async move {
            if let Some(driver) = driver {
                driver.await;
            }
            let recorded = {
                let (store, record) = (store.clone(), journal.record());
                host.unblock(move || store.apply(&[record])).await
            };
            let aborted = match &link {
                Some(link) => abort(link, &journal).await,
                None => false,
            };
            let data_dir = store.root().clone();
            let left = {
                let journal = journal.clone();
                host.unblock(move || {
                    disk::end_outgoing(&data_dir, &journal.move_id, &journal.project_root)
                })
                .await
                .err()
            };
            let keep_trying = !aborted && recorded.is_ok();
            if !keep_trying {
                let (store, id) = (store.clone(), journal.move_id.clone());
                if let Err(error) = host
                    .unblock(move || store.apply(&[Mutation::remove_move_record(&id)]))
                    .await
                {
                    log::warn!("could not end the record of a cancelled move: {error}");
                }
            }
            host.enqueue_and_wait(move |app, cx| {
                if let Some(error) = left {
                    app.report_error(RuntimeError::MoveLeftBehind { error }, cx);
                }
                app.moves.outgoing.remove(&project_id);
                app.record_ended(ended);
                if keep_trying {
                    app.moves.aborting.insert(journal.move_id.clone(), journal);
                    app.retry_aborts(0, cx);
                }
                app.publish_project_moves(cx);
            })
            .await
            .map_err(|()| host_stopped())
        })
    }

    fn retry_aborts(&mut self, waits: u32, cx: &mut HostCx) {
        if self.moves.aborts_waiting {
            return;
        }
        let Ok(link) = self.machine_link().cloned() else {
            return;
        };
        self.moves.aborts_waiting = true;
        let journals: Vec<Journal> = self.moves.aborting.values().cloned().collect();
        let timer = cx.clock().timer(wait_after(waits));
        let host = cx.clone();
        let store = self.store.clone();
        cx.spawn_detached(async move {
            timer.await;
            let mut told = Vec::new();
            for journal in journals {
                if abort(&link, &journal).await {
                    let (store, id) = (store.clone(), journal.move_id.clone());
                    if host
                        .unblock(move || store.apply(&[Mutation::remove_move_record(&id)]))
                        .await
                        .is_ok()
                    {
                        told.push(journal.move_id);
                    }
                }
            }
            host.enqueue(move |app, cx| {
                app.moves.aborts_waiting = false;
                for id in told {
                    app.moves.aborting.remove(&id);
                }
                if !app.moves.aborting.is_empty() {
                    app.retry_aborts(waits + 1, cx);
                }
            });
        });
    }

    pub(crate) fn project_move_preview(
        &mut self,
        project_id: &str,
        machine: &str,
        cx: &mut HostCx,
    ) -> HostTask<Result<ProjectMovePreview, ProtocolError>> {
        let prepared = self.move_target(project_id).map(|(link, project)| {
            let threads = self.moving_threads(project_id);
            let blockers = self.local_blockers(&project, &threads);
            (link, project, threads, blockers)
        });
        let host = cx.clone();
        let reach = cx.reach.as_ref().and_then(Reach::limit);
        let machine = machine.to_owned();
        cx.spawn_background(async move {
            let (link, project, threads, mut blockers) = prepared?;
            let code = {
                let (root, threads) = (project.root.clone(), threads.clone());
                host.unblock(move || code_preview(&root, &threads)).await
            };
            let mut code = code.map_err(|message| refusal("move_preview_failed", message))?;
            blockers.append(&mut code.blockers);
            let machines = link.machines(true, reach.clone()).await?;
            let target = machines
                .iter()
                .find(|candidate| candidate.id == machine && !candidate.this_machine);
            let mut default_root = String::new();
            match target {
                None => blockers.push(MoveBlocker::TargetUnreachable),
                Some(target) if target.reachable != Some(true) => {
                    blockers.push(MoveBlocker::TargetUnreachable)
                }
                Some(target) if target.protocol_ok == Some(false) => {
                    blockers.push(MoveBlocker::TargetVersion)
                }
                Some(_) => match link
                    .call(
                        &machine,
                        MachineRequest::MovePreflight {
                            project_name: project.name.clone(),
                            root: None,
                            thread_ids: threads.iter().map(|meta| meta.id.clone()).collect(),
                        },
                        reach,
                    )
                    .await
                {
                    Ok(MachineResponse::MovePreflight { default_root: root }) => {
                        default_root = root
                    }
                    Ok(other) => return Err(unexpected(&other)),
                    Err(error) => match error.code.as_str() {
                        MACHINE_REFUSES => blockers.push(MoveBlocker::TargetRefuses),
                        MACHINE_UNREACHABLE => blockers.push(MoveBlocker::TargetUnreachable),
                        tcode_client::machines::PROTOCOL_MISMATCH => {
                            blockers.push(MoveBlocker::TargetVersion)
                        }
                        _ => return Err(error),
                    },
                },
            }
            Ok(ProjectMovePreview {
                default_root,
                git: code.git,
                branches: code.branches,
                bytes: code.bytes,
                dirty_checkouts: code.dirty_checkouts,
                threads: threads
                    .iter()
                    .filter(|meta| meta.archived_at.is_none())
                    .count() as u32,
                archived_threads: threads
                    .iter()
                    .filter(|meta| meta.archived_at.is_some())
                    .count() as u32,
                ignored_files: code.ignored_files,
                blockers,
                relayed: target.and_then(|target| target.relayed).unwrap_or(false),
            })
        })
    }

    pub(crate) fn project_moves_snapshot(&self) -> ProjectMovesState {
        ProjectMovesState {
            moving: self
                .moves
                .outgoing
                .values()
                .map(|outgoing| ProjectMoveStatus {
                    move_id: outgoing.journal.move_id.clone(),
                    project_id: outgoing.journal.project_id.clone(),
                    machine: outgoing.journal.machine.clone(),
                    phase: outgoing.phase,
                    done: outgoing.done,
                    total: outgoing.total,
                    paused: outgoing.paused.clone(),
                    commit_unknown: outgoing.commit_unknown,
                })
                .collect(),
            ended: self.moves.ended.clone(),
        }
    }

    fn record_ended(&mut self, ended: EndedProjectMove) {
        if !self
            .moves
            .ended
            .iter()
            .any(|known| known.move_id == ended.move_id)
        {
            self.moves.ended.push(ended);
        }
    }

    fn publish_project_moves(&self, cx: &mut HostCx) {
        cx.emit_domain(
            Topic::ProjectMoves,
            ServerEvent::ProjectMovesReplaced(self.project_moves_snapshot()),
        );
    }

    fn left_lead(&self, meta: &SessionMeta, moving: &[String]) -> Option<SessionMeta> {
        meta.parent_session_id
            .as_ref()
            .filter(|lead| !moving.contains(lead))
            .and_then(|lead| self.find_meta(lead))
    }

    fn lead_left_behind(
        &self,
        mut meta: SessionMeta,
        moving: &[String],
        here: &str,
        move_id: &str,
    ) -> SessionMeta {
        let Some(lead) = self.left_lead(&meta, moving) else {
            return meta;
        };
        meta.parent_session_id = None;
        meta.remote_parent = Some(RemoteParent {
            machine: here.to_owned(),
            thread_id: lead.id,
            title: lead.title,
        });
        if let Some(started_by) = &mut meta.started_by {
            started_by.machine = Some(here.to_owned());
        }
        if let Some(expectation) = &mut meta.expectation
            && expectation.undelivered.is_some()
        {
            expectation.undelivered_id = Some(moved_report(move_id, &meta.id));
        }
        meta
    }

    fn hand_children_over(&mut self, journal: &Journal, cx: &mut HostCx) {
        let now = cx.clock().unix_secs();
        let handed: Vec<(String, SessionMeta)> = journal
            .thread_ids
            .iter()
            .filter_map(|id| self.find_meta(id))
            .filter_map(|meta| Some((self.left_lead(&meta, &journal.thread_ids)?.id, meta)))
            .collect();
        for (lead, child) in handed {
            let report = moved_report(&journal.move_id, &child.id);
            let reported = child
                .expectation
                .as_ref()
                .map_or(AgentReport::None, |expectation| expectation.state);
            let held = child
                .expectation
                .as_ref()
                .is_some_and(|expectation| expectation.undelivered.is_some());
            let state = if child.is_settled() {
                RemoteChildState::Settled
            } else if child.cancelled_at.is_some() {
                RemoteChildState::Cancelled
            } else {
                match reported {
                    AgentReport::Failed => RemoteChildState::Failed,
                    AgentReport::Reported | AgentReport::Unreported => RemoteChildState::Reported,
                    AgentReport::None | AgentReport::Expected if child.cut_off.is_some() => {
                        RemoteChildState::Interrupted
                    }
                    AgentReport::None | AgentReport::Expected => RemoteChildState::Running,
                }
            };
            let taken = !held && !reported.pending() && reported != AgentReport::None;
            let remote = RemoteChild {
                machine: journal.machine.clone(),
                thread_id: child.id.clone(),
                title: child.title.clone(),
                request_id: child
                    .started_by
                    .as_ref()
                    .map_or_else(|| child.id.clone(), |by| by.request_id.clone()),
                subagent: true,
                state,
                updated_at: now,
                pending: None,
                report_taken: taken.then(|| report.clone()),
                report_taken_unsent: taken,
                turn: None,
                heard: Vec::new(),
                reach: Some(self.turn_reach_of(&child.id)),
            };
            self.change_meta(&lead, cx, |meta| {
                meta.remote_children
                    .retain(|known| known.thread_id != remote.thread_id);
                meta.remote_children.push(remote);
            });
            if let Some(resident) = self.resident_mut(&lead) {
                let handovers = resident
                    .queue
                    .iter_mut()
                    .flat_map(|message| &mut message.reports)
                    .chain(
                        resident
                            .pending_steers
                            .iter_mut()
                            .flat_map(|steer| &mut steer.reports),
                    );
                for handover in handovers {
                    if handover.child == child.id && handover.remote.is_none() {
                        handover.remote = Some((journal.machine.clone(), report.clone()));
                    }
                }
            }
        }
        self.send_report_taken_to(Some(&journal.machine), cx);
    }

    fn let_moved_project_go(
        &mut self,
        journal: &Journal,
        cx: &mut HostCx,
    ) -> Option<HostTask<Result<(), ProtocolError>>> {
        self.hand_children_over(journal, cx);
        for id in &journal.thread_ids {
            self.moves
                .moved_threads
                .insert(id.clone(), journal.machine.clone());
        }
        self.record_ended(journal.ended(MoveOutcome::Moved));
        self.publish_project_moves(cx);
        let mut ids = journal.thread_ids.clone();
        for meta in self.moving_threads(&journal.project_id) {
            if !ids.contains(&meta.id) {
                ids.push(meta.id);
            }
        }
        self.projects
            .iter()
            .any(|project| project.id == journal.project_id)
            .then(|| self.remove_project_and_threads(&journal.project_id, &ids, true, cx))
    }

    fn end_moved_project(&mut self, project_id: &str, run: u64, cx: &mut HostCx) {
        if self
            .moves
            .outgoing
            .get(project_id)
            .is_none_or(|outgoing| outgoing.run != run)
        {
            return;
        }
        if let Some(driver) = self
            .moves
            .outgoing
            .remove(project_id)
            .and_then(|outgoing| outgoing.driver)
        {
            driver.detach();
        }
        self.publish_project_moves(cx);
    }
}

pub(in crate::app) fn project_moving() -> ProtocolError {
    refusal(
        PROJECT_MOVING,
        "This project is moving to another machine; wait for the move to end or cancel it.",
    )
}

fn moved_report(move_id: &str, child: &str) -> String {
    format!("moved:{move_id}:{child}")
}

fn already_moving() -> ProtocolError {
    refusal(
        "move_in_progress",
        "This project is already moving to another machine.",
    )
}

fn moved_away(id: &str, machine: &str) -> ProtocolError {
    refusal(
        THREAD_MOVED,
        format!("Thread {id} moved to machine {machine} of the group."),
    )
}

fn unexpected(answer: &MachineResponse) -> ProtocolError {
    refusal(
        "unexpected_reply",
        format!("the other machine answered {answer:?}"),
    )
}

fn blocked(blockers: Vec<MoveBlocker>) -> Result<(), ProtocolError> {
    if blockers.is_empty() {
        return Ok(());
    }
    Err(refusal(
        "move_blocked",
        serde_json::to_string(&blockers).expect("move blockers serialize"),
    ))
}

fn code_blockers(
    root: &std::path::Path,
    threads: &[SessionMeta],
) -> Result<Vec<MoveBlocker>, String> {
    if disk::inside_larger_repository(root)? {
        return Ok(vec![MoveBlocker::InsideRepository]);
    }
    let mut blockers: Vec<MoveBlocker> = disk::uncarried_paths(root, threads)
        .into_iter()
        .map(|(thread, path)| MoveBlocker::MissingCheckout {
            thread,
            path: path.display().to_string(),
        })
        .collect();
    if !disk::is_git_project(root) {
        return Ok(blockers);
    }
    for (_, path) in disk::checkouts(root, threads) {
        if disk::git::interrupted(&path)? {
            blockers.push(MoveBlocker::MergeInProgress {
                path: path.display().to_string(),
            });
        }
    }
    Ok(blockers)
}

#[derive(Default)]
struct CodePreview {
    git: bool,
    branches: u32,
    bytes: u64,
    dirty_checkouts: u32,
    ignored_files: Vec<String>,
    blockers: Vec<MoveBlocker>,
}

fn code_preview(root: &std::path::Path, threads: &[SessionMeta]) -> Result<CodePreview, String> {
    if !disk::is_git_project(root) {
        return Ok(CodePreview {
            bytes: directory_bytes(root).map_err(|error| format!("{}: {error}", root.display()))?,
            blockers: code_blockers(root, threads)?,
            ..CodePreview::default()
        });
    }
    let checkouts = disk::checkouts(root, threads);
    let mut preview = CodePreview {
        git: true,
        branches: disk::git::branch_count(root)?,
        bytes: disk::git::object_bytes(root)?,
        blockers: code_blockers(root, threads)?,
        ..CodePreview::default()
    };
    for (_, path) in &checkouts {
        if disk::git::dirty(path)? {
            preview.dirty_checkouts += 1;
        }
    }
    let mut seen = HashSet::new();
    for (_, files) in disk::ignored_files(&checkouts)? {
        for file in files {
            if seen.insert(file.clone()) {
                preview.ignored_files.push(file);
            }
        }
    }
    Ok(preview)
}

fn directory_bytes(root: &std::path::Path) -> std::io::Result<u64> {
    let mut total = 0;
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                total += entry.metadata()?.len();
            }
        }
    }
    Ok(total)
}

async fn abort(link: &MachineLink, journal: &Journal) -> bool {
    match link
        .call(
            &journal.machine,
            MachineRequest::MoveAbort {
                move_id: journal.move_id.clone(),
            },
            None,
        )
        .await
    {
        Ok(MachineResponse::Done) => true,
        Ok(_) => false,
        Err(error) => error.code == MACHINE_REMOVED,
    }
}

struct Driver {
    host: HostCx,
    link: MachineLink,
    store: tcode_services::store::SessionStore,
    project_id: String,
    run: u64,
}

impl Driver {
    async fn drive(self) {
        let Some(journal) = self.journal().await else {
            return;
        };
        let outcome = match journal.stage.clone() {
            Stage::Sending => self.send(journal).await,
            Stage::CommitSent => self.settle_commit(journal).await,
            Stage::Committed { .. } => self.finish(journal).await,
            Stage::Aborting => Ok(()),
        };
        if let Err(stop) = outcome {
            let (project_id, run) = (self.project_id.clone(), self.run);
            self.host
                .enqueue(move |app, cx| app.pause_move(&project_id, Some(run), stop, cx));
        }
    }

    async fn journal(&self) -> Option<Journal> {
        let (project_id, run) = (self.project_id.clone(), self.run);
        self.host
            .enqueue_and_wait(move |app, _| {
                app.moves
                    .outgoing
                    .get(&project_id)
                    .filter(|outgoing| outgoing.run == run)
                    .map(|outgoing| outgoing.journal.clone())
            })
            .await
            .ok()
            .flatten()
    }

    async fn update(
        &self,
        change: impl FnOnce(&mut Outgoing) + Send + 'static,
    ) -> Result<(), Stop> {
        let (project_id, run) = (self.project_id.clone(), self.run);
        let current = self
            .host
            .enqueue_and_wait(move |app, cx| {
                let Some(outgoing) = app
                    .moves
                    .outgoing
                    .get_mut(&project_id)
                    .filter(|outgoing| outgoing.run == run)
                else {
                    return false;
                };
                change(outgoing);
                app.publish_project_moves(cx);
                true
            })
            .await
            .unwrap_or(false);
        if current {
            Ok(())
        } else {
            Err(Stop::Superseded)
        }
    }

    async fn record(&self, journal: &Journal) -> Result<(), Stop> {
        let (store, record) = (self.store.clone(), journal.record());
        self.host
            .unblock(move || store.apply(&[record]))
            .await
            .map_err(|error| failed(format!("could not record the move: {error}")))?;
        let journal = journal.clone();
        self.update(move |outgoing| outgoing.journal = journal)
            .await
    }

    async fn call(
        &self,
        journal: &Journal,
        request: MachineRequest,
    ) -> Result<MachineResponse, Stop> {
        self.link
            .call(&journal.machine, request, journal.limit())
            .await
            .map_err(stop_for)
    }

    async fn send(&self, journal: Journal) -> Result<(), Stop> {
        self.record(&journal).await?;
        self.update(|outgoing| {
            if outgoing.paused.is_none() {
                outgoing.phase = MovePhase::Preparing;
            }
        })
        .await?;
        let parts = self.parts(&journal).await?;
        let total = parts.iter().map(|part| part.size).sum::<u64>();
        let begun = self
            .call(
                &journal,
                MachineRequest::MoveBegin {
                    move_id: journal.move_id.clone(),
                    project_name: journal.project_name.clone(),
                    root: journal.root.clone(),
                    git: parts.iter().any(|part| part.name == disk::CODE_BUNDLE),
                    thread_ids: journal.thread_ids.clone(),
                    parts: parts.clone(),
                    project_id: Some(journal.project_id.clone()),
                    former_ids: journal.former_ids.clone(),
                },
            )
            .await?;
        let MachineResponse::MoveBegun { received } = begun else {
            return Err(failed(unexpected(&begun).message));
        };
        let held = |name: &str| {
            received
                .iter()
                .find(|(part, _)| part == name)
                .map_or(0, |(_, held)| *held)
        };
        let mut done: u64 = parts
            .iter()
            .map(|part| held(&part.name).min(part.size))
            .sum();
        self.update(move |outgoing| {
            outgoing.phase = MovePhase::SendingCode;
            outgoing.paused = None;
            outgoing.total = total;
            outgoing.done = done;
            outgoing.waits = 0;
        })
        .await?;
        let out = disk::outgoing_dir(self.store.root(), &journal.move_id);
        for part in &parts {
            let phase = if disk::is_code_part(&part.name) {
                MovePhase::SendingCode
            } else {
                MovePhase::SendingThreads
            };
            let mut offset = held(&part.name).min(part.size);
            while offset < part.size {
                let path = out.join(&part.name);
                let length = (part.size - offset).min(disk::CHUNK_BYTES as u64);
                let bytes = self
                    .host
                    .unblock(move || read_at(&path, offset, length as usize))
                    .await
                    .map_err(|error| failed(format!("could not read a part: {error}")))?;
                let answer = self
                    .call(
                        &journal,
                        MachineRequest::MoveChunk {
                            move_id: journal.move_id.clone(),
                            part: part.name.clone(),
                            offset,
                            bytes,
                        },
                    )
                    .await?;
                let MachineResponse::MoveProgress { received } = answer else {
                    return Err(failed(unexpected(&answer).message));
                };
                let received = received.min(part.size);
                done = (done + received).saturating_sub(offset);
                offset = received;
                self.update(move |outgoing| {
                    outgoing.phase = phase;
                    outgoing.done = done;
                })
                .await?;
            }
        }
        self.commit(journal).await
    }

    async fn parts(&self, journal: &Journal) -> Result<Vec<MovePart>, Stop> {
        let out = disk::outgoing_dir(self.store.root(), &journal.move_id);
        let reused = {
            let out = out.clone();
            self.host.unblock(move || disk::built_parts(&out)).await
        };
        if let Some(parts) = reused {
            return Ok(parts);
        }
        let here = self
            .link
            .machines(false, None)
            .await
            .map_err(stop_for)?
            .into_iter()
            .find(|info| info.this_machine)
            .ok_or(Stop::Unreachable(MovePause::NoGroup))?
            .id;
        let (ids, move_id) = (journal.thread_ids.clone(), journal.move_id.clone());
        let (machine, reach) = (journal.machine.clone(), journal.reach.clone());
        let (barrier, threads) = self
            .host
            .enqueue_and_wait(move |app, cx| {
                let shared = reach
                    .unwrap_or(Reach::Every)
                    .within(&app.groups_shared_with(&machine))
                    .limit()
                    .unwrap_or_default();
                let threads: Vec<SessionMeta> = ids
                    .iter()
                    .filter_map(|id| app.find_meta(id))
                    .map(|mut meta| {
                        meta.turn_reach = Some(app.turn_reach_of(&meta.id));
                        meta.each_reach(|reach| {
                            *reach = reach.take().map(|reach| reach.within(&shared));
                        });
                        app.lead_left_behind(meta, &ids, &here, &move_id)
                    })
                    .collect();
                (app.store_write_barrier(cx), threads)
            })
            .await
            .map_err(|()| Stop::Superseded)?;
        match barrier.recv().await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(failed(format!("the store failed: {error}"))),
            Err(_) => return Err(Stop::Superseded),
        }
        let store = self.store.clone();
        let journal = journal.clone();
        self.host
            .unblock(move || {
                disk::prepare(
                    &store,
                    &out,
                    &disk::Outgoing {
                        move_id: &journal.move_id,
                        project_name: &journal.project_name,
                        root: &journal.project_root,
                        include_ignored: journal.include_ignored,
                        threads: &threads,
                    },
                )
            })
            .await
            .map_err(failed)
    }

    async fn commit(&self, mut journal: Journal) -> Result<(), Stop> {
        journal.stage = Stage::CommitSent;
        self.update(|outgoing| outgoing.phase = MovePhase::Committing)
            .await?;
        self.record(&journal).await?;
        let answer = self
            .link
            .call(
                &journal.machine,
                MachineRequest::MoveCommit {
                    move_id: journal.move_id.clone(),
                },
                journal.limit(),
            )
            .await;
        self.settle(journal, answer).await
    }

    async fn settle(
        &self,
        mut journal: Journal,
        answer: Result<MachineResponse, ProtocolError>,
    ) -> Result<(), Stop> {
        match answer {
            Ok(MachineResponse::MoveCommitted { project_id }) => {
                journal.stage = Stage::Committed { project_id };
                self.record(&journal).await?;
                self.finish(journal).await
            }
            Ok(other) => Err(failed(unexpected(&other).message)),
            Err(error) => match stop_for(error) {
                Stop::Failed(pause) => {
                    journal.stage = Stage::Sending;
                    self.record(&journal).await?;
                    self.update(|outgoing| outgoing.commit_unknown = false)
                        .await?;
                    Err(Stop::Failed(pause))
                }
                stop => {
                    self.update(|outgoing| outgoing.commit_unknown = true)
                        .await?;
                    Err(stop)
                }
            },
        }
    }

    async fn settle_commit(&self, mut journal: Journal) -> Result<(), Stop> {
        let state = self
            .call(
                &journal,
                MachineRequest::MoveStatus {
                    move_id: journal.move_id.clone(),
                },
            )
            .await?;
        self.update(|outgoing| {
            outgoing.phase = MovePhase::Committing;
            outgoing.paused = None;
        })
        .await?;
        match state {
            MachineResponse::MoveState(MoveState::Committed { project_id }) => {
                self.settle(journal, Ok(MachineResponse::MoveCommitted { project_id }))
                    .await
            }
            MachineResponse::MoveState(MoveState::Staging) => {
                let answer = self
                    .link
                    .call(
                        &journal.machine,
                        MachineRequest::MoveCommit {
                            move_id: journal.move_id.clone(),
                        },
                        journal.limit(),
                    )
                    .await;
                self.settle(journal, answer).await
            }
            MachineResponse::MoveState(MoveState::Unknown) => {
                journal.stage = Stage::Sending;
                self.update(|outgoing| outgoing.commit_unknown = false)
                    .await?;
                self.send(journal).await
            }
            other => Err(failed(unexpected(&other).message)),
        }
    }

    async fn finish(&self, journal: Journal) -> Result<(), Stop> {
        let redirects: Vec<Mutation> = journal
            .thread_ids
            .iter()
            .map(|id| Mutation::redirect_thread(id, &journal.machine))
            .collect();
        let store = self.store.clone();
        self.host
            .unblock(move || store.apply(&redirects))
            .await
            .map_err(|error| failed(format!("could not record where the threads went: {error}")))?;
        let let_go = journal.clone();
        let removed = self
            .host
            .enqueue_and_wait(move |app, cx| app.let_moved_project_go(&let_go, cx))
            .await
            .map_err(|()| Stop::Superseded)?;
        if let Some(removed) = removed
            && let Err(error) = removed.await
        {
            log::warn!("{}", error.message);
        }
        let barrier = self
            .host
            .enqueue_and_wait(|app, cx| app.store_write_barrier(cx))
            .await
            .map_err(|()| Stop::Superseded)?;
        match barrier.recv().await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(failed(format!("the store failed: {error}"))),
            Err(_) => return Err(Stop::Superseded),
        }
        let (store, data_dir) = (self.store.clone(), self.store.root().clone());
        let move_id = journal.move_id.clone();
        let ended = self
            .host
            .unblock(move || {
                disk::end_outgoing(&data_dir, &move_id, &journal.project_root)?;
                store
                    .apply(&[Mutation::remove_move_record(&move_id)])
                    .map_err(|error| error.to_string())
            })
            .await;
        if let Err(error) = ended {
            self.host.enqueue(move |app, cx| {
                app.report_error(RuntimeError::MoveLeftBehind { error }, cx)
            });
        }
        let (project_id, run) = (self.project_id.clone(), self.run);
        self.host
            .enqueue_and_wait(move |app, cx| app.end_moved_project(&project_id, run, cx))
            .await
            .map_err(|()| Stop::Superseded)
    }
}

fn read_at(path: &std::path::Path, offset: u64, length: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}
