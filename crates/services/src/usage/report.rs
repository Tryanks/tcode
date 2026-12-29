use std::collections::{HashMap, HashSet};
use std::io;
use std::path::PathBuf;

use tcode_core::settings::provider_key;
use tcode_protocol::{AccountUsage, ModelUsage, ProjectUsage, UsageReport, UsageTotals};

use super::{SessionStore, UsageTokens};

#[derive(Default)]
struct Group {
    totals: UsageTotals,
    sessions: HashSet<usize>,
}

impl Group {
    fn add(&mut self, tokens: UsageTokens, session: Option<usize>) {
        self.totals.tokens.accumulate(tokens);
        if let Some(session) = session
            && self.sessions.insert(session)
        {
            self.totals.sessions += 1;
        }
    }
}

pub struct UsageWindow(Vec<u64>);

impl UsageWindow {
    pub fn new(boundaries_ms: Vec<u64>) -> Option<Self> {
        ((2..=91).contains(&boundaries_ms.len())
            && boundaries_ms.windows(2).all(|pair| pair[0] < pair[1])
            && boundaries_ms.last().copied()? <= i64::MAX as u64)
            .then_some(Self(boundaries_ms))
    }

    pub fn report(
        &self,
        store: &SessionStore,
        mut roots: HashMap<PathBuf, String>,
    ) -> io::Result<UsageReport> {
        let worktrees = crate::worktree::worktrees_root(store.root());
        let buckets: Vec<_> = roots
            .iter()
            .filter_map(|(root, project)| {
                let git = root.join(".git");
                if !git.is_dir() {
                    return None;
                }
                let key = crate::worktree::worktree_bucket(&git.canonicalize().ok()?);
                Some((worktrees.join(key), project.clone()))
            })
            .collect();
        roots.extend(buckets);
        let mut sessions = HashMap::new();
        let mut total = UsageTotals::default();
        let mut accounts = HashMap::new();
        let mut models = HashMap::new();
        let mut projects = HashMap::new();
        let mut buckets = Vec::from_iter((1..self.0.len()).map(|_| Group::default()));
        let range = self.0[0]..self.0[buckets.len()];
        store.visit_usage(range, |provider, profile_id, record| {
            let session = record.session_id.map(|id| {
                let next = sessions.len();
                *sessions
                    .entry((provider, profile_id.clone(), id))
                    .or_insert(next)
            });
            let project_id = record
                .cwd
                .as_ref()
                .and_then(|cwd| cwd.ancestors().find_map(|dir| roots.get(dir)))
                .cloned();
            let bucket = self.0.partition_point(|&edge| edge <= record.timestamp_ms) - 1;
            let tokens = record.tokens;
            total.tokens.accumulate(tokens);
            buckets[bucket].add(tokens, session);
            accounts
                .entry((provider, profile_id))
                .or_insert_with(Group::default)
                .add(tokens, session);
            models
                .entry((provider, record.model_provider, record.model))
                .or_insert_with(Group::default)
                .add(tokens, session);
            projects
                .entry(project_id)
                .or_insert_with(Group::default)
                .add(tokens, session);
        })?;
        total.sessions = sessions.len() as u64;
        let mut accounts: Vec<_> = accounts
            .into_iter()
            .map(|((provider, profile_id), g)| AccountUsage {
                provider,
                profile_id,
                usage: g.totals,
            })
            .collect();
        let mut models: Vec<_> = models
            .into_iter()
            .map(|((provider, model_provider, model), g)| ModelUsage {
                provider,
                model_provider,
                model,
                usage: g.totals,
            })
            .collect();
        let mut projects: Vec<_> = projects
            .into_iter()
            .map(|(project_id, g)| ProjectUsage {
                project_id,
                usage: g.totals,
            })
            .collect();
        let rank = |usage: &UsageTotals| std::cmp::Reverse(usage.tokens.total());
        accounts
            .sort_by(|a, b| (rank(&a.usage), &a.profile_id).cmp(&(rank(&b.usage), &b.profile_id)));
        models.sort_by(|a, b| {
            (
                rank(&a.usage),
                provider_key(a.provider),
                &a.model_provider,
                &a.model,
            )
                .cmp(&(
                    rank(&b.usage),
                    provider_key(b.provider),
                    &b.model_provider,
                    &b.model,
                ))
        });
        projects
            .sort_by(|a, b| (rank(&a.usage), &a.project_id).cmp(&(rank(&b.usage), &b.project_id)));
        Ok(UsageReport {
            total,
            accounts,
            models,
            projects,
            buckets: buckets.into_iter().map(|g| g.totals).collect(),
        })
    }
}
