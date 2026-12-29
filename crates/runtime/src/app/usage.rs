use super::*;
use tcode_protocol::{UsageScan, UsageSource, UsageSourceStatus, UsageUnavailable};
use tcode_services::usage::{self, UsageWindow};

impl AppState {
    pub(crate) fn scan_usage(&mut self, cx: &mut HostCx) {
        if self
            .providers
            .usage_scan
            .as_ref()
            .is_some_and(|state| state.completed_at.is_none())
        {
            return;
        }
        let settings = self.settings.clone();
        let secrets = self.settings_store.clone();
        let store = self.store.clone();
        let mut sources = Vec::new();
        for provider in ProviderKind::NATIVE {
            for profile in settings.profiles_for_kind(provider) {
                sources.push(UsageSource {
                    provider,
                    profile_id: Some(profile.id),
                    status: if provider == ProviderKind::Cursor {
                        UsageSourceStatus::Unavailable(UsageUnavailable::AccountApiOnly)
                    } else {
                        UsageSourceStatus::Scanning
                    },
                });
            }
        }
        sources.push(UsageSource {
            provider: ProviderKind::Acp,
            profile_id: None,
            status: UsageSourceStatus::Unavailable(UsageUnavailable::NoLogLocation),
        });
        let scan = UsageScan {
            sources,
            completed_at: None,
        };
        self.providers.usage_scan = Some(scan.clone());
        let host = cx.clone();
        cx.unblock_then(
            move || {
                usage::scan(
                    &store,
                    scan,
                    |provider, id| disk_usage::account_env(&settings, &secrets, provider, id),
                    |progress| {
                        host.enqueue(move |app, _| app.providers.usage_scan = Some(progress))
                    },
                )
            },
            |app, scan, _| app.providers.usage_scan = Some(scan),
        );
    }

    pub(crate) fn usage_report(
        &mut self,
        boundaries_ms: Vec<u64>,
        cx: &mut HostCx,
    ) -> HostTask<Result<QueryResponse, ProtocolError>> {
        let Some(window) = UsageWindow::new(boundaries_ms) else {
            return cx.spawn_background(async {
                Err(ProtocolError::new(
                    "invalid_usage_window",
                    "Expected 2 to 91 increasing Unix millisecond boundaries",
                ))
            });
        };
        if self.providers.usage_scan.is_none() {
            self.scan_usage(cx);
        }
        let store = self.store.clone();
        let mut roots: HashMap<_, _> = self
            .projects
            .iter()
            .map(|p| (p.root.clone(), p.id.clone()))
            .collect();
        for meta in self.sessions.iter() {
            if let Some(worktree) = &meta.worktree
                && let Some(id) = roots.get(&worktree.root_project_path)
            {
                roots.insert(meta.cwd.clone(), id.clone());
            }
            for worktree in &meta.other_worktrees {
                if let Some(id) = roots.get(&worktree.info.root_project_path) {
                    roots.insert(worktree.path.clone(), id.clone());
                }
            }
        }
        let prices = self.providers.usage_prices.clone();
        let overrides = self.settings.usage_prices_per_million_usd.clone();
        cx.unblock(move || {
            window
                .report(&store, roots, &prices.current(store.root()), &overrides)
                .map(|report| QueryResponse::UsageReport(Box::new(report)))
                .map_err(|error| ProtocolError::new("io_error", error.to_string()))
        })
    }
}
