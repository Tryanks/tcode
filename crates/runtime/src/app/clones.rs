use tcode_protocol::{ProjectClone, ProjectCloneState};
use tcode_services::git::{CloneOutcome, clone_repository};

use super::*;

pub(super) struct CloneRun {
    project: Project,
    url: String,
    state: ProjectCloneState,
    stop: smol::channel::Sender<()>,
}

impl AppState {
    pub fn clone_project(
        &mut self,
        url: String,
        name: String,
        parent: Option<String>,
        cx: &mut HostCx,
    ) -> Result<String, ProtocolError> {
        let parent = parent.unwrap_or_else(|| self.settings.new_project_dir().to_owned());
        let root = self
            .user_directories
            .project_folder(&parent, &name)
            .map_err(sessions::project_directory_error)?;
        if self.projects.iter().any(|project| project.root == root) {
            return Err(ProtocolError::new(
                "clone_project_failed",
                format!("{} is already a project", root.display()),
            ));
        }
        let project = Project::from_root(root.clone());
        let id = project.id.clone();
        let (stop, stopped) = smol::channel::bounded(1);
        self.clones.push(CloneRun {
            project,
            url: url.clone(),
            state: ProjectCloneState::Running {
                progress: String::new(),
            },
            stop,
        });
        self.publish_project_clones(cx);
        let updates = cx.clone();
        let clone_id = id.clone();
        cx.unblock(move || {
            let outcome = clone_repository(&url, &root, &stopped, |progress| {
                let id = clone_id.clone();
                updates.enqueue(move |app, cx| {
                    app.set_clone_state(&id, ProjectCloneState::Running { progress }, cx);
                });
            });
            updates.enqueue(move |app, cx| app.finish_clone(&clone_id, outcome, cx));
        })
        .detach();
        Ok(id)
    }

    pub fn cancel_project_clone(&mut self, project_id: &str, cx: &mut HostCx) {
        let Some(run) = self.clones.iter().find(|run| run.project.id == project_id) else {
            return;
        };
        match run.state {
            ProjectCloneState::Running { .. } => {
                run.stop.close();
            }
            ProjectCloneState::Failed { .. } => self.forget_clone(project_id, cx),
        }
    }

    pub(super) fn stop_project_clones(&self) {
        for run in &self.clones {
            run.stop.close();
        }
    }

    pub(super) fn project_clones(&self) -> Vec<ProjectClone> {
        self.clones
            .iter()
            .map(|run| ProjectClone {
                project_id: run.project.id.clone(),
                url: run.url.clone(),
                root: run.project.root.clone(),
                state: run.state.clone(),
            })
            .collect()
    }

    fn publish_project_clones(&self, cx: &mut HostCx) {
        cx.emit_domain(
            Topic::ProjectClones,
            ServerEvent::ProjectClonesReplaced(self.project_clones()),
        );
    }

    fn set_clone_state(&mut self, project_id: &str, state: ProjectCloneState, cx: &mut HostCx) {
        if let Some(run) = self
            .clones
            .iter_mut()
            .find(|run| run.project.id == project_id)
        {
            run.state = state;
            self.publish_project_clones(cx);
        }
    }

    fn finish_clone(&mut self, project_id: &str, outcome: CloneOutcome, cx: &mut HostCx) {
        match outcome {
            CloneOutcome::Failed(message) => {
                self.set_clone_state(project_id, ProjectCloneState::Failed { message }, cx);
            }
            CloneOutcome::Stopped => self.forget_clone(project_id, cx),
            CloneOutcome::Cloned => {
                let project = self
                    .clones
                    .iter()
                    .find(|run| run.project.id == project_id)
                    .map(|run| run.project.clone());
                if let Some(project) = project
                    && !self.projects.iter().any(|known| known.root == project.root)
                {
                    self.register_project(project, cx);
                }
                let project_id = project_id.to_owned();
                cx.enqueue(move |app, cx| app.forget_clone(&project_id, cx));
            }
        }
    }

    fn forget_clone(&mut self, project_id: &str, cx: &mut HostCx) {
        self.clones.retain(|run| run.project.id != project_id);
        self.publish_project_clones(cx);
    }
}
