use super::*;
use std::cmp::Reverse;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DraftTarget {
    pub host: HostKey,
    pub project_id: Option<String>,
}

pub(crate) struct DraftChoice {
    pub target: DraftTarget,
    pub host_name: Option<SharedString>,
    pub label: String,
    pub updated_at: Option<u64>,
}

impl DraftTarget {
    pub(crate) fn most_recent<'a>(
        stores: impl ExactSizeIterator<Item = &'a WorkspaceStore>,
    ) -> Option<Self> {
        draft_destinations(stores)
            .into_iter()
            .min_by_key(|choice| {
                (
                    Reverse(choice.updated_at),
                    choice.target.project_id.is_none(),
                    choice.label.to_lowercase(),
                )
            })
            .map(|choice| choice.target)
    }
}

pub(crate) fn draft_choices<'a>(
    stores: impl ExactSizeIterator<Item = &'a WorkspaceStore>,
) -> Vec<DraftChoice> {
    let mut choices = draft_destinations(stores);
    choices.sort_by_cached_key(|choice| {
        (
            choice.target.project_id.is_some(),
            Reverse(choice.updated_at),
            choice.label.to_lowercase(),
        )
    });
    choices
}

fn draft_destinations<'a>(
    stores: impl ExactSizeIterator<Item = &'a WorkspaceStore>,
) -> Vec<DraftChoice> {
    let several = stores.len() > 1;
    let mut choices = Vec::new();
    for store in stores {
        if !store.can_start_thread(several) {
            continue;
        }
        let mut last: HashMap<_, _> = store
            .index_summary
            .outside_updated_at
            .iter()
            .map(|(id, at)| (id.as_str(), *at))
            .collect();
        for meta in store
            .sidebar_sessions()
            .iter()
            .filter(|meta| tcode_core::thread_sort::in_roster(meta))
        {
            if let Some(id) = meta.project_id.as_deref() {
                let at = last.entry(id).or_insert(meta.updated_at);
                *at = (*at).max(meta.updated_at);
            }
        }
        let host_name = several.then(|| store.host_title());
        let mut push = |project_id, label, updated_at| {
            choices.push(DraftChoice {
                host_name: host_name.clone(),
                target: DraftTarget {
                    host: store.host_key(),
                    project_id,
                },
                label,
                updated_at,
            });
        };
        let mut quick = None;
        for project in &store.index_replica.1 {
            let at = last
                .get(project.id.as_str())
                .map(|at| store.host_moment_here_secs(*at));
            if project.quick_chat {
                quick = quick.max(at);
            } else {
                push(Some(project.id.clone()), project.name.clone(), at);
            }
        }
        if store.may_operate() {
            push(None, tr_s!("sidebar.quick_chat"), quick);
        }
    }
    choices
}

impl WorkspaceStore {
    pub(crate) fn sole_project(&self) -> Option<&Project> {
        let mut projects = self.regular_projects();
        let project = projects.next()?;
        projects.next().is_none().then_some(project)
    }

    pub(crate) fn can_start_thread(&self, several: bool) -> bool {
        !(self.view_only() || several && crate::sidebar::host_down(self))
            && (self.scope().is_full() || self.regular_projects().next().is_some())
    }

    pub(crate) fn start_draft_in(&mut self, project_id: Option<String>, cx: &mut Context<Self>) {
        match project_id {
            Some(id) => {
                if let Some(root) = self.project_root(&id) {
                    self.start_draft(id, root, cx);
                }
            }
            None => self.start_scratch_draft(cx),
        }
    }
}
