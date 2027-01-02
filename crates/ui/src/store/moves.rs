use crate::ui_prelude::*;
use std::collections::HashMap;

use crate::session::Task;
use tcode_protocol::{
    Command, EndedProjectMove, MoveOutcome, ProjectMovePreview, ProjectMoveStatus,
    ProjectMovesState, ProtocolError, Query, QueryResponse, Topic,
};

use super::WorkspaceStore;

#[derive(Default)]
pub(super) struct ProjectMoves {
    list: Vec<ProjectMoveStatus>,
    ended: Vec<EndedProjectMove>,
    synced: bool,
    watching: HashMap<String, usize>,
    drafts: HashMap<String, (String, String)>,
}

impl WorkspaceStore {
    pub(crate) fn project_move(&self, project_id: &str) -> Option<&ProjectMoveStatus> {
        self.project_moves
            .list
            .iter()
            .find(|status| status.project_id == project_id)
    }

    pub(crate) fn thread_project_move(
        &self,
        session_id: &str,
        cx: &ClientUi,
    ) -> Option<&ProjectMoveStatus> {
        if self.project_moves.list.is_empty() {
            return None;
        }
        let project_id = self
            .session_status_for(Some(session_id), cx)
            .and_then(|status| status.project_id.as_deref())
            .or_else(|| self.thread_meta(session_id)?.project_id.as_deref())?;
        self.project_move(project_id)
    }

    pub(crate) fn ended_project_move(&self, move_id: &str) -> Option<&EndedProjectMove> {
        self.project_moves
            .ended
            .iter()
            .find(|ended| ended.move_id == move_id)
    }

    pub(crate) fn moved_thread_machine(&self, session_id: &str) -> Option<&str> {
        let moves = &self.project_moves;
        moves
            .ended
            .iter()
            .find(|ended| {
                ended.outcome == MoveOutcome::Moved
                    && ended.thread_ids.iter().any(|id| id == session_id)
            })
            .map(|ended| ended.machine.as_str())
            .or_else(|| {
                moves
                    .drafts
                    .get(session_id)
                    .map(|(machine, _)| machine.as_str())
            })
    }

    pub(crate) fn machines_lived_on(&self) -> Vec<String> {
        let mut machines = Vec::new();
        for meta in self.sidebar_sessions() {
            for machine in meta.lived_on.iter().rev() {
                if !machines.contains(machine) {
                    machines.push(machine.clone());
                }
            }
        }
        machines
    }

    pub(crate) fn watch_project_move(&mut self, project_id: &str) {
        *self
            .project_moves
            .watching
            .entry(project_id.to_owned())
            .or_default() += 1;
    }

    pub(crate) fn unwatch_project_move(&mut self, project_id: &str) {
        let watching = &mut self.project_moves.watching;
        if let Some(count) = watching.get_mut(project_id) {
            *count -= 1;
            if *count == 0 {
                watching.remove(project_id);
            }
        }
    }

    pub(crate) fn project_move_watched(&self, project_id: &str) -> bool {
        self.project_moves.watching.contains_key(project_id)
    }

    pub(crate) fn moved_draft_project(&self, session_id: &str) -> Option<&str> {
        self.project_moves
            .drafts
            .get(session_id)
            .map(|(_, project)| project.as_str())
    }

    pub(crate) fn project_move_preview(
        &self,
        project_id: String,
        machine: String,
        cx: &mut ClientUi,
    ) -> Task<Result<ProjectMovePreview, ProtocolError>> {
        let host = self.host.clone();
        cx.spawn(async move |_| {
            match host
                .query(Query::ProjectMovePreview {
                    project_id,
                    machine,
                })
                .await?
            {
                QueryResponse::ProjectMovePreview(preview) => Ok(preview),
                other => Err(unexpected(&other)),
            }
        })
    }

    pub(crate) fn moved_thread(
        &self,
        thread_id: String,
        cx: &mut ClientUi,
    ) -> Task<Result<Option<String>, ProtocolError>> {
        let host = self.host.clone();
        cx.spawn(
            async move |_| match host.query(Query::MovedThread { thread_id }).await? {
                QueryResponse::MovedThread(machine) => Ok(machine),
                other => Err(unexpected(&other)),
            },
        )
    }

    pub(crate) fn cancel_project_move(
        &mut self,
        project_id: String,
        force: bool,
        cx: &mut ClientUi,
    ) -> Task<Result<tcode_protocol::CommandResponse, ProtocolError>> {
        self.command(Command::CancelProjectMove { project_id, force }, cx)
    }

    pub(super) fn apply_project_moves(
        &mut self,
        state: &ProjectMovesState,
        cx: &mut ModelCx<Self>,
    ) {
        let moves = &mut self.project_moves;
        let fresh: Vec<EndedProjectMove> = if moves.synced {
            state
                .ended
                .iter()
                .filter(|ended| {
                    !moves
                        .ended
                        .iter()
                        .any(|known| known.move_id == ended.move_id)
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        moves.list.clone_from(&state.moving);
        moves.ended.clone_from(&state.ended);
        moves.synced = true;
        let drafts: Vec<(String, (String, String))> = self
            .open_threads()
            .into_iter()
            .filter_map(|id| {
                let status = self.session_status_for(Some(&id), cx)?;
                let project = status.project_id.as_deref().filter(|_| status.draft)?;
                let moved = fresh.iter().find(|ended| {
                    ended.outcome == MoveOutcome::Moved && ended.project_id == project
                })?;
                Some((id, (moved.machine.clone(), project.to_owned())))
            })
            .collect();
        self.project_moves.drafts.extend(drafts);
        for ended in fresh {
            cx.emit(ended);
        }
    }

    pub(super) fn forget_project_moves(&mut self) {
        self.project_moves = ProjectMoves {
            watching: std::mem::take(&mut self.project_moves.watching),
            ..ProjectMoves::default()
        };
    }

    pub(super) fn follow_project_moves(&self) {
        let _ = self
            .host
            .subscribe(tcode_protocol::Subscription::new(Topic::ProjectMoves));
    }
}

pub(super) fn unexpected(answer: &QueryResponse) -> ProtocolError {
    ProtocolError::new(
        "unexpected_response",
        format!("unexpected response: {answer:?}"),
    )
}
