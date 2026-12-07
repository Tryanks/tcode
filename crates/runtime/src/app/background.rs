use std::collections::{HashMap, HashSet};

use agent::{BackgroundKind, BackgroundTask, ItemContent};
use tcode_core::session::Timeline;
use tcode_protocol::BackgroundTaskStatus;

#[derive(Default)]
pub(super) struct BackgroundWork {
    /// What the harness lists now, in its order.
    tasks: Vec<BackgroundTask>,
    stops: HashMap<String, u64>,
    listed_calls: HashSet<String>,
}

impl BackgroundWork {
    pub(super) fn list(&mut self, tasks: &[BackgroundTask]) {
        self.stops
            .retain(|id, _| tasks.iter().any(|task| &task.id == id));
        self.listed_calls
            .extend(tasks.iter().filter_map(|task| task.item_id.clone()));
        self.tasks = tasks.to_vec();
    }

    pub(super) fn stopping(&mut self, task_id: Option<&str>, now: u64) {
        for task in &self.tasks {
            if task_id.is_none_or(|id| id == task.id) {
                self.stops.entry(task.id.clone()).or_insert(now);
            }
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The work as clients see it: what the harness lists, in its order,
    /// then the calls of `timeline` going on in the background that none of
    /// that claims.
    pub(super) fn statuses(&self, timeline: &Timeline) -> Vec<BackgroundTaskStatus> {
        let claimed: HashSet<&str> = self
            .tasks
            .iter()
            .filter_map(|task| task.item_id.as_deref())
            .collect();
        let listed = self.tasks.iter().map(|task| BackgroundTaskStatus {
            task: task.clone(),
            listed: true,
            stopping_since: self.stops.get(&task.id).copied(),
            ended: false,
        });
        let unlisted = timeline
            .running_background_items()
            .filter(|(entry, _)| !claimed.contains(entry.id.as_str()))
            .map(|(entry, content)| {
                let (kind, name) = match content {
                    ItemContent::CommandExecution { command, .. } => {
                        (BackgroundKind::Command, command.clone())
                    }
                    ItemContent::Subagent {
                        description,
                        agent_type,
                        ..
                    } => (
                        BackgroundKind::Agent,
                        if description.trim().is_empty() {
                            agent_type.clone()
                        } else {
                            description.clone()
                        },
                    ),
                    ItemContent::ToolCall { name, .. } => (BackgroundKind::Other, name.clone()),
                    _ => (BackgroundKind::Other, entry.id.clone()),
                };
                BackgroundTaskStatus {
                    task: BackgroundTask {
                        id: entry.id.clone(),
                        name,
                        kind,
                        item_id: Some(entry.id.clone()),
                        started_at: entry.ts.unwrap_or_default(),
                        started_reported: false,
                    },
                    listed: false,
                    stopping_since: None,
                    ended: self.listed_calls.contains(&entry.id),
                }
            });
        listed.chain(unlisted).collect()
    }
}
