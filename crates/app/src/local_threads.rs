use std::cmp::Reverse;
use std::collections::HashMap;

use tcode_client::HostLink;
use tcode_core::project::{Project, SessionMeta};
use tcode_core::thread_sort::{self, Attention, Standing};
use tcode_protocol::{Command, ServerEvent, SessionActivity, Subscription, Topic, UpdateProgress};
use tcode_traverse::HostMux;

#[derive(Default)]
pub(crate) struct LocalThreads {
    sessions: Vec<SessionMeta>,
    projects: Vec<Project>,
    activity: HashMap<String, SessionActivity>,
    last_project_id: Option<String>,
    continue_on_restart: bool,
    update: Option<String>,
}

impl LocalThreads {
    pub(crate) fn apply(&mut self, event: ServerEvent) {
        match event {
            ServerEvent::IndexSnapshot(snapshot) => {
                self.sessions = snapshot.sessions;
                self.projects = snapshot.projects;
                self.activity = snapshot.summary.activity;
            }
            ServerEvent::IndexUpsertSession(meta) => {
                self.sessions.retain(|known| known.id != meta.id);
                self.sessions.push(*meta);
            }
            ServerEvent::IndexRemoveSession { session_id } => {
                self.sessions.retain(|known| known.id != session_id);
            }
            ServerEvent::IndexUpsertProject(project) => {
                match self
                    .projects
                    .iter_mut()
                    .find(|known| known.id == project.id)
                {
                    Some(known) => *known = project,
                    None => self.projects.push(project),
                }
            }
            ServerEvent::IndexRemoveProject { project_id } => {
                self.projects.retain(|known| known.id != project_id);
            }
            ServerEvent::IndexSummaryReplaced(summary) => self.activity = summary.activity,
            ServerEvent::IndexActivitiesChanged { upserts, removed } => {
                for id in removed {
                    self.activity.remove(&id);
                }
                self.activity.extend(upserts);
            }
            ServerEvent::SettingsSnapshot(settings) | ServerEvent::SettingsReplaced(settings) => {
                self.last_project_id = settings.last_project_id;
                self.continue_on_restart = settings.continue_on_restart;
            }
            ServerEvent::ProvidersReplaced(providers) => {
                let update = providers.tcode_update;
                let ready = update.progress.is_some_and(|progress| {
                    progress.is(UpdateProgress::READY) || progress.is(UpdateProgress::WAITING)
                });
                self.update = update.latest.filter(|_| ready);
            }
            _ => {}
        }
    }

    pub(crate) fn at_work(&self) -> usize {
        self.activity.values().filter(|it| it.at_work()).count()
    }

    pub(crate) fn continues_on_restart(&self) -> bool {
        self.continue_on_restart
    }

    pub(crate) fn activity(&self, id: &str) -> Option<&SessionActivity> {
        self.activity.get(id)
    }

    pub(crate) fn update(&self) -> Option<&str> {
        self.update.as_deref()
    }

    pub(crate) fn project(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|project| project.id == id)
    }

    pub(crate) fn needing(&self, attention: Attention) -> Vec<SessionMeta> {
        let mut threads: Vec<_> = self
            .sessions
            .iter()
            .filter(|meta| thread_sort::in_roster(meta) && self.attention(meta) == attention)
            .cloned()
            .collect();
        thread_sort::sort_threads(&mut threads, |meta| self.standing(meta));
        if attention == Attention::Unread {
            threads.sort_by_key(|meta| !self.activity(&meta.id).is_some_and(|it| it.failed));
        }
        threads
    }

    pub(crate) fn recent(&self) -> Vec<SessionMeta> {
        let mut threads: Vec<_> = self
            .sessions
            .iter()
            .filter(|meta| {
                thread_sort::in_roster(meta)
                    && !meta.is_settled()
                    && self.attention(meta) == Attention::Idle
            })
            .cloned()
            .collect();
        threads.sort_by_key(|meta| Reverse(self.last_used(meta)));
        threads
    }

    fn last_used(&self, meta: &SessionMeta) -> u64 {
        thread_sort::shown_timestamp(meta, self.standing(meta))
    }

    fn attention(&self, meta: &SessionMeta) -> Attention {
        match self.standing(meta).attention {
            Attention::Idle
                if self
                    .activity(&meta.id)
                    .is_some_and(|it| it.background.tasks > 0) =>
            {
                Attention::Working
            }
            attention => attention,
        }
    }

    fn standing(&self, meta: &SessionMeta) -> Standing {
        let activity = self.activity.get(&meta.id);
        Standing {
            attention: SessionActivity::attention(activity, activity.is_some_and(|it| it.unread)),
            last_activity_at: activity.and_then(|it| it.last_activity_at),
        }
    }

    pub(crate) fn project_for_new_thread(&self) -> Option<&Project> {
        let mut projects = self.projects.iter().filter(|project| !project.quick_chat);
        projects
            .clone()
            .find(|project| Some(&project.id) == self.last_project_id.as_ref())
            .or_else(|| projects.next())
    }

    pub(crate) fn projects_by_use(&self) -> Vec<&Project> {
        let mut used = HashMap::new();
        for meta in &self.sessions {
            if let Some(project) = &meta.project_id {
                let last = used.entry(project.as_str()).or_insert(0);
                *last = self.last_used(meta).max(*last);
            }
        }
        let mut projects: Vec<_> = self
            .projects
            .iter()
            .filter(|project| !project.quick_chat)
            .collect();
        projects.sort_by_key(|project| {
            Reverse(
                used.get(project.id.as_str())
                    .copied()
                    .unwrap_or(project.created_at),
            )
        });
        projects
    }
}

pub(crate) struct Watch {
    link: HostLink,
    _pump: smol::Task<()>,
}

impl Watch {
    pub(crate) fn open(mux: &HostMux) -> Result<Self, String> {
        let connection = mux.attach(
            tcode_protocol::Principal::Full,
            tcode_client::attachment::AttachmentPolicy::LOCAL,
        );
        let link = HostLink::new(connection.to_host, connection.from_host);
        let pumped = link.clone();
        let watch = Self {
            link,
            _pump: smol::spawn(async move { pumped.pump().await }),
        };
        for topic in [Topic::Settings, Topic::Index, Topic::Providers] {
            watch
                .link
                .subscribe(Subscription::new(topic))
                .map_err(|error| error.message)?;
        }
        Ok(watch)
    }

    pub(crate) fn restart_to_update(&self) {
        let applied = self.link.command(Command::ApplyTcodeUpdate { idle: false });
        smol::spawn(async move {
            if let Err(error) = applied.await {
                log::error!("Tcode could not restart to update: {}", error.message);
            }
        })
        .detach();
    }

    pub(crate) fn events(&self) -> async_channel::Receiver<tcode_protocol::EventEnvelope> {
        self.link.events()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.link.close();
    }
}

pub(crate) async fn current(mux: &HostMux) -> Option<LocalThreads> {
    let watch = Watch::open(mux)
        .inspect_err(|error| log::error!("could not read this machine's threads: {error}"))
        .ok()?;
    let events = watch.events();
    let mut threads = LocalThreads::default();
    loop {
        let event = events.recv().await.ok()?.event;
        let complete = matches!(event, ServerEvent::IndexSnapshot(_));
        threads.apply(event);
        if complete {
            return Some(threads);
        }
    }
}
