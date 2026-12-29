use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::PathBuf;

use agent::ProviderKind;
use tcode_core::settings::{UsagePrice, provider_key};
use tcode_core::usage::UsageCost;
use tcode_protocol::{AccountUsage, ModelUsage, ProjectUsage, UsageReport, UsageTotals};

use super::{SessionStore, UsagePrices, UsageRecord, UsageTokens, grok};

#[derive(Default)]
struct Group {
    tokens: UsageTokens,
    cost: UsageCost,
    sessions: HashSet<usize>,
}

impl Group {
    fn add(&mut self, tokens: UsageTokens, cost: UsageCost, session: Option<usize>) {
        self.tokens.accumulate(tokens);
        self.cost.accumulate(cost);
        self.sessions.extend(session);
    }

    fn totals(self) -> UsageTotals {
        UsageTotals {
            tokens: self.tokens,
            sessions: self.sessions.len() as u64,
            cost: Some(self.cost),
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
        prices: &UsagePrices,
        overrides: &BTreeMap<String, UsagePrice>,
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
        let mut total = Group::default();
        let mut accounts = HashMap::new();
        let mut models = HashMap::new();
        let mut projects = HashMap::new();
        let empty_buckets = || Vec::from_iter((1..self.0.len()).map(|_| Group::default()));
        let mut buckets = empty_buckets();
        let range = self.0[0]..self.0[buckets.len()];
        let manual = |record: &UsageRecord| {
            overrides
                .get(record.model.as_deref()?.trim())
                .copied()
                .filter(|price| price.is_valid())
        };
        let mut add = |provider, profile_id: String, record: UsageRecord| {
            let cost = prices.table.cost(provider, &record, manual(&record));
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
            total.add(tokens, cost, None);
            buckets[bucket].add(tokens, cost, session);
            let (account, series) = accounts
                .entry((provider, profile_id))
                .or_insert_with(|| (Group::default(), empty_buckets()));
            account.add(tokens, cost, session);
            series[bucket].add(tokens, cost, session);
            models
                .entry((provider, record.model_provider, record.model))
                .or_insert_with(Group::default)
                .add(tokens, cost, session);
            projects
                .entry(project_id)
                .or_insert_with(Group::default)
                .add(tokens, cost, session);
        };
        let mut grok = grok::Turns::default();
        store.visit_usage(range, |provider, profile, record| {
            if provider == ProviderKind::Grok {
                grok.push(profile, record, manual, &mut add);
            } else {
                add(provider, profile, record);
            }
        })?;
        grok.flush(manual, add);
        let mut total = total.totals();
        total.sessions = sessions.len() as u64;
        let mut accounts: Vec<_> = accounts
            .into_iter()
            .map(|((provider, profile_id), (account, series))| AccountUsage {
                provider,
                profile_id,
                usage: account.totals(),
                buckets: series.into_iter().map(Group::totals).collect(),
            })
            .collect();
        let mut models: Vec<_> = models
            .into_iter()
            .map(|((provider, model_provider, model), g)| ModelUsage {
                provider,
                model_provider,
                model,
                usage: g.totals(),
            })
            .collect();
        let mut projects: Vec<_> = projects
            .into_iter()
            .map(|(project_id, g)| ProjectUsage {
                project_id,
                usage: g.totals(),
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
            pricing: Some(prices.status),
            total,
            accounts,
            models,
            projects,
            buckets: buckets.into_iter().map(Group::totals).collect(),
        })
    }
}
