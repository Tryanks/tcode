use super::*;

use agent::{
    MarketplaceAction, PluginAction, PluginActionKind, PluginContext, PluginListing, PluginOp,
    PluginOpOutcome, PluginScope, ProviderPluginEntry, list_plugins, run_plugin_op,
};
use tcode_protocol::{
    Command, PluginCatalogState, PluginChallenge, PluginChallengeKind, PluginMarketplaceCount,
    PluginOffer, PluginOfferAccount, PluginOperationTarget, PluginPage, PluginStaleReason,
    ProviderPluginCatalog,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct CatalogKey {
    profile_id: String,
    project: bool,
}

impl CatalogKey {
    fn new(profile_id: &str, cwd: Option<&PathBuf>) -> Self {
        Self {
            profile_id: profile_id.to_string(),
            project: cwd.is_some(),
        }
    }
}

pub(super) struct PluginCatalog {
    context_cwd: Option<PathBuf>,
    launch: PluginLaunch,
    listing: PluginListing,
    state: PluginCatalogState,
    listing_task: Option<HostTask<()>>,
    generation: u64,
    list_request: u64,
    operation: Option<PluginOperation>,
    notes: HashMap<String, Vec<(String, String)>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PluginLaunch {
    provider: ProviderKind,
    binary_path: Option<PathBuf>,
    home: Option<PathBuf>,
}

struct PluginOperation {
    id: RuntimeOperationId,
    subject: String,
    target: PluginOperationTarget,
    op: PluginOp,
    cwd: Option<PathBuf>,
    generation: u64,
    started: bool,
    challenge: Option<PluginChallenge>,
    running: Option<HostTask<()>>,
}

fn error(code: &str, message: &str) -> ProtocolError {
    ProtocolError::new(code, message)
}

fn native_message(error: AgentError) -> String {
    match error {
        AgentError::Provider(message) | AgentError::SignedOut(message) => message,
        other => other.to_string(),
    }
}

pub(crate) fn plugin_command_op(command: &Command) -> Option<(&str, Option<&PathBuf>, PluginOp)> {
    Some(match command {
        Command::InstallProviderPlugin {
            profile_id,
            entry_id,
            scope,
            cwd,
        } => (
            profile_id,
            cwd.as_ref(),
            PluginOp::Install {
                id: entry_id.clone(),
                scope: *scope,
                accept_command: None,
            },
        ),
        Command::UninstallProviderPlugin {
            profile_id,
            entry_id,
            scope,
            cwd,
        } => (
            profile_id,
            cwd.as_ref(),
            PluginOp::Uninstall {
                id: entry_id.clone(),
                scope: *scope,
            },
        ),
        Command::SetProviderPluginEnabled {
            profile_id,
            entry_id,
            scope,
            enabled,
            cwd,
        } => (
            profile_id,
            cwd.as_ref(),
            PluginOp::SetEnabled {
                id: entry_id.clone(),
                scope: *scope,
                enabled: *enabled,
            },
        ),
        Command::UpdateProviderPlugin {
            profile_id,
            entry_id,
            scope,
            cwd,
        } => (
            profile_id,
            cwd.as_ref(),
            PluginOp::Update {
                id: entry_id.clone(),
                scope: *scope,
                accept_command: None,
            },
        ),
        Command::AddProviderMarketplace {
            profile_id,
            source,
            cwd,
        } => (
            profile_id,
            cwd.as_ref(),
            PluginOp::AddMarketplace {
                source: source.trim().to_string(),
            },
        ),
        Command::RemoveProviderMarketplace {
            profile_id,
            name,
            cwd,
        } => (
            profile_id,
            cwd.as_ref(),
            PluginOp::RemoveMarketplace { name: name.clone() },
        ),
        _ => return None,
    })
}

fn emit_plugin_failed(
    cx: &mut HostCx,
    operation: RuntimeOperationId,
    profile_id: &str,
    target: PluginOperationTarget,
    detail: String,
) {
    emit_runtime(
        cx,
        RuntimeEvent::Toast(RuntimeToast::PluginOperationFailed {
            operation,
            profile_id: profile_id.to_string(),
            target,
            detail,
        }),
    );
}

impl AppState {
    fn plugin_launch(&self, profile_id: &str) -> Option<PluginLaunch> {
        let profile = self.settings.resolved_profile(profile_id)?;
        Some(PluginLaunch {
            provider: profile.kind,
            binary_path: profile.settings.binary_path,
            home: profile.settings.home_path,
        })
    }

    pub fn refresh_provider_plugins(
        &mut self,
        profile_id: &str,
        cwd: Option<PathBuf>,
        cx: &mut HostCx,
    ) {
        let Some(launch) = self
            .plugin_launch(profile_id)
            .filter(|launch| launch.provider.caps().plugin_management.manages())
        else {
            return;
        };
        let key = CatalogKey::new(profile_id, cwd.as_ref());
        let catalog = self
            .plugin_catalogs
            .entry(key.clone())
            .or_insert_with(|| PluginCatalog {
                context_cwd: cwd.clone(),
                launch: launch.clone(),
                listing: PluginListing::default(),
                state: PluginCatalogState::Stale {
                    reason: PluginStaleReason::NotLoaded,
                },
                listing_task: None,
                generation: 0,
                list_request: 0,
                operation: None,
                notes: HashMap::new(),
            });
        if catalog.context_cwd != cwd || catalog.launch != launch {
            catalog.context_cwd = cwd;
            catalog.launch = launch;
            catalog.generation += 1;
            catalog.notes.clear();
            if matches!(catalog.state, PluginCatalogState::Fresh) {
                catalog.state = PluginCatalogState::Stale {
                    reason: PluginStaleReason::ContextChanged,
                };
            }
            if let Some(operation) = catalog
                .operation
                .take_if(|operation| operation.challenge.is_some())
            {
                Self::abandon_challenge(profile_id, operation, cx);
            }
        }
        self.list_plugins(&key, cx);
    }

    fn find_plugin_challenge(&self, op_id: RuntimeOperationId) -> Option<CatalogKey> {
        self.plugin_catalogs
            .iter()
            .find(|(_, catalog)| {
                catalog
                    .operation
                    .as_ref()
                    .and_then(|operation| operation.challenge.as_ref())
                    .is_some_and(|challenge| challenge.op_id == op_id)
            })
            .map(|(key, _)| key.clone())
    }

    fn abandon_challenge(profile_id: &str, operation: PluginOperation, cx: &mut HostCx) {
        if !operation.started {
            return;
        }
        let detail = operation
            .challenge
            .and_then(|challenge| challenge.native_text)
            .unwrap_or_default();
        emit_plugin_failed(cx, operation.id, profile_id, operation.target, detail);
    }

    fn list_plugins(&mut self, key: &CatalogKey, cx: &mut HostCx) {
        let Some(catalog) = self.plugin_catalogs.get_mut(key) else {
            return;
        };
        catalog.list_request += 1;
        let request = catalog.list_request;
        let provider = catalog.launch.provider;
        let cwd = catalog.context_cwd.clone();
        let context = self.plugin_context(&key.profile_id, cwd, cx);
        let owner = key.clone();
        let key = key.clone();
        let host_cx = cx.clone();
        let task = cx.spawn_background(async move {
            let result = match context.await {
                Ok(context) => list_plugins(provider, &context).await,
                Err(error) => Err(error),
            };
            host_cx.enqueue(move |state, _cx| {
                let Some(catalog) = state.plugin_catalogs.get_mut(&key) else {
                    return;
                };
                if catalog.list_request != request {
                    return;
                }
                catalog.listing_task = None;
                match result {
                    Ok(listing) => {
                        catalog.listing = listing;
                        catalog.state = PluginCatalogState::Fresh;
                    }
                    Err(error) => {
                        catalog.state = PluginCatalogState::Error {
                            message: native_message(error),
                        }
                    }
                }
            });
        });
        if let Some(catalog) = self.plugin_catalogs.get_mut(&owner) {
            catalog.listing_task = Some(task);
        }
    }

    pub(crate) fn stop_plugin_listing(&mut self, profile_id: &str) {
        for (key, catalog) in self.plugin_catalogs.iter_mut() {
            if key.profile_id == profile_id && catalog.listing_task.take().is_some() {
                catalog.list_request += 1;
                catalog.state = PluginCatalogState::Stale {
                    reason: PluginStaleReason::Stopped,
                };
            }
        }
    }

    pub(super) fn validate_plugin_command(&self, command: &Command) -> Result<(), ProtocolError> {
        let (profile_id, op_and_cwd) =
            if let Command::RefreshProviderPlugins { profile_id, .. } = command {
                (profile_id.as_str(), None)
            } else if let Command::ResolvePluginChallenge { op_id, .. } = command {
                return if self.find_plugin_challenge(*op_id).is_some() {
                    Ok(())
                } else {
                    Err(error(
                        "unknown_plugin_challenge",
                        "This confirmation is no longer pending.",
                    ))
                };
            } else if let Some((profile_id, cwd, op)) = plugin_command_op(command) {
                (profile_id, Some((op, cwd)))
            } else {
                return Ok(());
            };
        let Some(launch) = self.plugin_launch(profile_id) else {
            return Err(error(
                "unknown_profile",
                "This provider profile is no longer available.",
            ));
        };
        let management = launch.provider.caps().plugin_management;
        if !management.manages() {
            return Err(error(
                "plugin_management_unsupported",
                "This provider's plugins cannot be managed from Tcode.",
            ));
        }
        let Some((op, cwd)) = op_and_cwd else {
            return Ok(());
        };
        let catalog = self
            .plugin_catalogs
            .get(&CatalogKey::new(profile_id, cwd))
            .filter(|catalog| catalog.context_cwd.as_ref() == cwd && catalog.launch == launch)
            .ok_or_else(|| {
                error(
                    "plugin_catalog_stale",
                    "List this provider's plugins again before changing them.",
                )
            })?;
        if self
            .plugin_catalogs
            .iter()
            .any(|(key, catalog)| key.profile_id == profile_id && catalog.operation.is_some())
        {
            return Err(error(
                "plugin_operation_in_flight",
                "Another plugin change for this provider is still running.",
            ));
        }
        let offered = |entry_id: &str, action: PluginAction| {
            management.supports(action.kind())
                && catalog
                    .listing
                    .entries
                    .iter()
                    .any(|entry| entry.id == entry_id && entry.actions.contains(&action))
        };
        let available = match &op {
            PluginOp::Install { id, scope, .. } if management.source_install => {
                !id.trim().is_empty() && management.scopes.contains(scope)
            }
            PluginOp::Install { id, scope, .. } => {
                offered(id, PluginAction::Install { scope: *scope })
            }
            PluginOp::Uninstall { id, scope } => {
                offered(id, PluginAction::Uninstall { scope: *scope })
            }
            PluginOp::SetEnabled { id, scope, enabled } => offered(
                id,
                if *enabled {
                    PluginAction::Enable { scope: *scope }
                } else {
                    PluginAction::Disable { scope: *scope }
                },
            ),
            PluginOp::Update { id, scope, .. } => {
                offered(id, PluginAction::Update { scope: *scope })
            }
            PluginOp::AddMarketplace { source } => {
                management.marketplaces
                    && !source.is_empty()
                    && catalog
                        .listing
                        .marketplace_actions
                        .contains(&MarketplaceAction::Add)
            }
            PluginOp::RemoveMarketplace { name } => {
                management.marketplaces && removal(&catalog.listing, name).is_some()
            }
        };
        if available {
            Ok(())
        } else {
            Err(error(
                "plugin_action_unavailable",
                "This plugin action is not available here.",
            ))
        }
    }

    pub fn start_plugin_operation(
        &mut self,
        profile_id: &str,
        cwd: Option<PathBuf>,
        op: PluginOp,
        cx: &mut HostCx,
    ) {
        let (subject, target) = match &op {
            PluginOp::Install { id, scope, .. } => {
                plugin_target(id, *scope, PluginActionKind::Install)
            }
            PluginOp::Uninstall { id, scope } => {
                plugin_target(id, *scope, PluginActionKind::Uninstall)
            }
            PluginOp::SetEnabled { id, scope, enabled } => plugin_target(
                id,
                *scope,
                if *enabled {
                    PluginActionKind::Enable
                } else {
                    PluginActionKind::Disable
                },
            ),
            PluginOp::Update { id, scope, .. } => {
                plugin_target(id, *scope, PluginActionKind::Update)
            }
            PluginOp::AddMarketplace { source } => (
                source.clone(),
                PluginOperationTarget::AddMarketplace {
                    source: source.clone(),
                },
            ),
            PluginOp::RemoveMarketplace { name } => (
                name.clone(),
                PluginOperationTarget::RemoveMarketplace { name: name.clone() },
            ),
        };
        let key = CatalogKey::new(profile_id, cwd.as_ref());
        let id = self.next_operation_id();
        let challenge = match &op {
            PluginOp::RemoveMarketplace { name } => {
                let uninstalls = self
                    .plugin_catalogs
                    .get(&key)
                    .and_then(|catalog| removal(&catalog.listing, name))
                    .unwrap_or_default();
                Some(PluginChallenge {
                    op_id: self.next_operation_id(),
                    profile_id: profile_id.to_string(),
                    entry_id: name.clone(),
                    kind: PluginChallengeKind::ConfirmDestructive { uninstalls },
                    native_text: None,
                })
            }
            _ => None,
        };
        let Some(catalog) = self.plugin_catalogs.get_mut(&key) else {
            return;
        };
        let wait = challenge.is_some();
        catalog.operation = Some(PluginOperation {
            id,
            subject,
            target,
            op,
            cwd,
            generation: catalog.generation,
            started: false,
            challenge,
            running: None,
        });
        if !wait {
            self.execute_plugin_operation(&key, cx);
        }
    }

    fn execute_plugin_operation(&mut self, key: &CatalogKey, cx: &mut HostCx) {
        let profile_id = key.profile_id.as_str();
        let Some(catalog) = self.plugin_catalogs.get_mut(key) else {
            return;
        };
        let provider = catalog.launch.provider;
        let Some(operation) = catalog.operation.as_mut() else {
            return;
        };
        if !operation.started {
            operation.started = true;
            emit_runtime(
                cx,
                RuntimeEvent::Toast(RuntimeToast::PluginOperationStarted {
                    operation: operation.id,
                    profile_id: profile_id.to_string(),
                    target: operation.target.clone(),
                }),
            );
        }
        let id = operation.id;
        let op = operation.op.clone();
        let cwd = operation.cwd.clone();
        let context = self.plugin_context(profile_id, cwd, cx);
        let finished = key.clone();
        let host_cx = cx.clone();
        let running = cx.spawn_background(async move {
            let result = match context.await {
                Ok(context) => run_plugin_op(provider, &context, &op).await,
                Err(error) => Err(error),
            };
            host_cx.enqueue(move |state, cx| {
                state.finish_plugin_operation(&finished, id, result, cx);
            });
        });
        if let Some(operation) = self
            .plugin_catalogs
            .get_mut(key)
            .and_then(|catalog| catalog.operation.as_mut())
        {
            operation.running = Some(running);
        }
    }

    pub(crate) fn cancel_plugin_operation(&mut self, profile_id: &str, cx: &mut HostCx) {
        let Some((key, operation)) = self.plugin_catalogs.iter_mut().find_map(|(key, catalog)| {
            (key.profile_id == profile_id)
                .then(|| {
                    catalog
                        .operation
                        .take_if(|operation| operation.running.is_some())
                })
                .flatten()
                .map(|operation| (key.clone(), operation))
        }) else {
            return;
        };
        let shared = shared_scope(&operation.op)
            .then(|| operation.cwd.clone())
            .flatten();
        drop(operation.running);
        emit_runtime(
            cx,
            RuntimeEvent::Toast(RuntimeToast::PluginOperationCancelled {
                operation: operation.id,
                profile_id: profile_id.to_string(),
                target: operation.target,
            }),
        );
        self.after_plugin_change(&key, shared, cx);
    }

    fn finish_plugin_operation(
        &mut self,
        key: &CatalogKey,
        id: RuntimeOperationId,
        result: Result<PluginOpOutcome, AgentError>,
        cx: &mut HostCx,
    ) {
        let profile_id = key.profile_id.as_str();
        let challenge_id = self.next_operation_id();
        let Some(catalog) = self.plugin_catalogs.get_mut(key) else {
            return;
        };
        let Some(mut operation) = catalog
            .operation
            .take_if(|operation| operation.id == id && operation.challenge.is_none())
        else {
            return;
        };
        let target = operation.target.clone();
        let shared = shared_scope(&operation.op)
            .then(|| operation.cwd.clone())
            .flatten();
        let toast = match result {
            Ok(PluginOpOutcome::AcceptCommand(acceptance))
                if operation.generation == catalog.generation =>
            {
                operation.challenge = Some(PluginChallenge {
                    op_id: challenge_id,
                    profile_id: profile_id.to_string(),
                    entry_id: operation.subject.clone(),
                    kind: PluginChallengeKind::AcceptCommand {
                        command: acceptance.command,
                        sha256: acceptance.sha256,
                        mode: acceptance.mode,
                    },
                    native_text: Some(acceptance.native_text),
                });
                operation.running = None;
                catalog.operation = Some(operation);
                return;
            }
            Ok(PluginOpOutcome::AcceptCommand(acceptance)) => RuntimeToast::PluginOperationFailed {
                operation: id,
                profile_id: profile_id.to_string(),
                target,
                detail: acceptance.native_text,
            },
            Ok(PluginOpOutcome::Done { diagnostics }) => {
                if diagnostics.is_empty() {
                    catalog.notes.remove(&operation.subject);
                } else {
                    catalog.notes.insert(operation.subject.clone(), diagnostics);
                }
                RuntimeToast::PluginOperationSucceeded {
                    operation: id,
                    profile_id: profile_id.to_string(),
                    target,
                }
            }
            Err(error) => {
                catalog.notes.remove(&operation.subject);
                RuntimeToast::PluginOperationFailed {
                    operation: id,
                    profile_id: profile_id.to_string(),
                    target,
                    detail: native_message(error),
                }
            }
        };
        emit_runtime(cx, RuntimeEvent::Toast(toast));
        self.after_plugin_change(key, shared, cx);
    }

    fn after_plugin_change(&mut self, key: &CatalogKey, project: Option<PathBuf>, cx: &mut HostCx) {
        let Some(launch) = self
            .plugin_catalogs
            .get(key)
            .map(|catalog| catalog.launch.clone())
        else {
            return;
        };
        self.enqueue_store_write(
            StoreWrite::InvalidateCommands(CommandsCacheKey::Native {
                provider: launch.provider,
                home: launch.home.clone(),
            }),
            cx,
        );
        let affected: Vec<CatalogKey> = self
            .plugin_catalogs
            .iter_mut()
            .filter(|(_, catalog)| {
                catalog.launch.provider == launch.provider
                    && (catalog.launch.home == launch.home
                        || (project.is_some() && catalog.context_cwd == project))
            })
            .map(|(id, catalog)| {
                if !matches!(catalog.state, PluginCatalogState::Error { .. }) {
                    catalog.state = PluginCatalogState::Stale {
                        reason: PluginStaleReason::Changed,
                    };
                }
                id.clone()
            })
            .collect();
        for key in affected {
            self.list_plugins(&key, cx);
        }
    }

    pub fn resolve_plugin_challenge(
        &mut self,
        op_id: RuntimeOperationId,
        accept: bool,
        cx: &mut HostCx,
    ) -> Result<(), ProtocolError> {
        let unknown = || {
            error(
                "unknown_plugin_challenge",
                "This confirmation is no longer pending.",
            )
        };
        let key = self.find_plugin_challenge(op_id).ok_or_else(unknown)?;
        let profile_id = key.profile_id.clone();
        let current = self.plugin_launch(&profile_id);
        let next_challenge_id = self.next_operation_id();
        let catalog = self.plugin_catalogs.get_mut(&key).ok_or_else(unknown)?;
        let mut operation = catalog.operation.take().ok_or_else(unknown)?;
        if operation.generation != catalog.generation || current.as_ref() != Some(&catalog.launch) {
            Self::abandon_challenge(&profile_id, operation, cx);
            return Err(unknown());
        }
        if !accept {
            Self::abandon_challenge(&profile_id, operation, cx);
            return Ok(());
        }
        let challenge = operation.challenge.take().ok_or_else(unknown)?;
        match challenge.kind {
            PluginChallengeKind::AcceptCommand { sha256, .. } => match &mut operation.op {
                PluginOp::Install { accept_command, .. }
                | PluginOp::Update { accept_command, .. } => *accept_command = Some(sha256),
                _ => return Err(unknown()),
            },
            PluginChallengeKind::ConfirmDestructive { uninstalls } => {
                let current = removal(&catalog.listing, &operation.subject).unwrap_or_default();
                if current != uninstalls {
                    operation.challenge = Some(PluginChallenge {
                        op_id: next_challenge_id,
                        kind: PluginChallengeKind::ConfirmDestructive {
                            uninstalls: current,
                        },
                        ..challenge
                    });
                    catalog.operation = Some(operation);
                    return Err(error(
                        "plugin_challenge_changed",
                        "What this removes has changed; confirm it again.",
                    ));
                }
            }
        }
        catalog.operation = Some(operation);
        self.execute_plugin_operation(&key, cx);
        Ok(())
    }

    pub(crate) fn browse_plugins(
        &self,
        profile_ids: &[String],
        cwd: Option<&PathBuf>,
        search: &str,
        marketplace: Option<&str>,
        limit: usize,
    ) -> PluginPage {
        let entries = |profile_id: &str, cwd: Option<&PathBuf>| {
            self.plugin_catalogs
                .get(&CatalogKey::new(profile_id, cwd))
                .filter(|catalog| catalog.context_cwd.as_ref() == cwd)
                .map_or(&[][..], |catalog| &catalog.listing.entries)
        };
        let mut seen = HashSet::new();
        let available: Vec<&ProviderPluginEntry> = profile_ids
            .iter()
            .flat_map(|profile_id| entries(profile_id, None))
            .filter(|entry| seen.insert(entry.id.as_str()))
            .collect();
        let mut marketplaces: Vec<PluginMarketplaceCount> = Vec::new();
        for name in available
            .iter()
            .filter_map(|entry| entry.source.marketplace.as_ref())
        {
            match marketplaces.iter_mut().find(|known| known.name == *name) {
                Some(known) => known.count += 1,
                None => marketplaces.push(PluginMarketplaceCount {
                    name: name.clone(),
                    count: 1,
                }),
            }
        }
        let marketplace =
            marketplace.filter(|name| marketplaces.iter().any(|known| known.name == *name));
        let search = search.trim().to_lowercase();
        let found = |text: &str| text.to_lowercase().contains(&search);
        let matches: Vec<&ProviderPluginEntry> = available
            .iter()
            .copied()
            .filter(|entry| {
                (marketplace.is_none() || entry.source.marketplace.as_deref() == marketplace)
                    && (search.is_empty()
                        || found(&entry.name)
                        || entry.description.as_deref().is_some_and(found))
            })
            .collect();
        let mut offers: Vec<PluginOffer> = matches
            .iter()
            .take(limit)
            .map(|entry| PluginOffer {
                entry: (*entry).clone(),
                accounts: profile_ids
                    .iter()
                    .map(|profile_id| PluginOfferAccount {
                        profile_id: profile_id.clone(),
                        installed: false,
                        installs: Vec::new(),
                    })
                    .collect(),
            })
            .collect();
        let shown: HashMap<&str, usize> = matches
            .iter()
            .take(limit)
            .enumerate()
            .map(|(index, entry)| (entry.id.as_str(), index))
            .collect();
        for (column, profile_id) in profile_ids.iter().enumerate() {
            for context in std::iter::once(None).chain(cwd.map(Some)) {
                for entry in entries(profile_id, context) {
                    let Some(&index) = shown.get(entry.id.as_str()) else {
                        continue;
                    };
                    let account = &mut offers[index].accounts[column];
                    account.installed |= context.is_none()
                        && entry.installations.iter().any(|installation| {
                            installation.scope == PluginScope::User && !installation.other_project
                        });
                    for action in &entry.actions {
                        if let PluginAction::Install { scope } = action
                            && (*scope == PluginScope::User) == context.is_none()
                            && !account.installs.contains(scope)
                        {
                            account.installs.push(*scope);
                        }
                    }
                }
            }
        }
        PluginPage {
            offers,
            matched: matches.len() as u32,
            total: available.len() as u32,
            marketplaces,
        }
    }

    pub(crate) fn provider_plugin_catalogs(&self) -> Vec<ProviderPluginCatalog> {
        let mut installed: HashMap<ProviderKind, HashSet<&str>> = HashMap::new();
        for catalog in self.plugin_catalogs.values() {
            installed
                .entry(catalog.launch.provider)
                .or_default()
                .extend(
                    catalog
                        .listing
                        .entries
                        .iter()
                        .filter(|entry| !entry.installations.is_empty())
                        .map(|entry| entry.id.as_str()),
                );
        }
        let mut catalogs: Vec<ProviderPluginCatalog> = self
            .plugin_catalogs
            .iter()
            .filter(|(key, _)| self.settings.resolved_profile(&key.profile_id).is_some())
            .map(|(key, catalog)| ProviderPluginCatalog {
                profile_id: key.profile_id.clone(),
                context_cwd: catalog.context_cwd.clone(),
                marketplaces: catalog.listing.marketplaces.clone(),
                marketplace_actions: catalog.listing.marketplace_actions.clone(),
                errors: catalog.listing.errors.clone(),
                entries: catalog
                    .listing
                    .entries
                    .iter()
                    .filter(|entry| installed[&catalog.launch.provider].contains(entry.id.as_str()))
                    .map(|entry| {
                        let mut entry = entry.clone();
                        if let Some(notes) = catalog.notes.get(&entry.id) {
                            entry.diagnostics.extend(notes.iter().cloned());
                        }
                        entry
                    })
                    .collect(),
                state: if self.plugin_launch(&key.profile_id).as_ref() == Some(&catalog.launch) {
                    catalog.state.clone()
                } else {
                    PluginCatalogState::Stale {
                        reason: PluginStaleReason::ContextChanged,
                    }
                },
                loading: catalog.listing_task.is_some(),
                pending: catalog
                    .operation
                    .iter()
                    .map(|operation| operation.subject.clone())
                    .collect(),
                challenges: catalog
                    .operation
                    .iter()
                    .filter_map(|operation| operation.challenge.clone())
                    .collect(),
            })
            .collect();
        catalogs
            .sort_by(|a, b| (&a.profile_id, &a.context_cwd).cmp(&(&b.profile_id, &b.context_cwd)));
        catalogs
    }
}

fn plugin_target(
    id: &str,
    scope: PluginScope,
    action: PluginActionKind,
) -> (String, PluginOperationTarget) {
    (
        id.to_string(),
        PluginOperationTarget::Plugin {
            action,
            scope,
            plugin: id.to_string(),
        },
    )
}

fn shared_scope(op: &PluginOp) -> bool {
    match op {
        PluginOp::Install { scope, .. }
        | PluginOp::Uninstall { scope, .. }
        | PluginOp::SetEnabled { scope, .. }
        | PluginOp::Update { scope, .. } => {
            matches!(scope, PluginScope::Project | PluginScope::Local)
        }
        PluginOp::AddMarketplace { .. } | PluginOp::RemoveMarketplace { .. } => false,
    }
}

fn removal(listing: &PluginListing, name: &str) -> Option<Vec<String>> {
    listing
        .marketplace_actions
        .iter()
        .find_map(|action| match action {
            MarketplaceAction::Remove {
                marketplace,
                uninstalls,
            } if marketplace == name => Some(uninstalls.clone()),
            _ => None,
        })
}

impl AppState {
    fn plugin_context(
        &self,
        profile_id: &str,
        cwd: Option<PathBuf>,
        cx: &HostCx,
    ) -> impl std::future::Future<Output = Result<PluginContext, AgentError>> + use<> {
        let binary_path = self
            .settings
            .resolved_profile(profile_id)
            .and_then(|profile| profile.settings.binary_path);
        let launch_env = self.prepare_profile_env(profile_id, cx);
        async move {
            let launch_env = launch_env.await.map_err(AgentError::Provider)?;
            let project = cwd.is_some();
            let cwd = cwd
                .or_else(|| launch_env.home.clone())
                .or_else(std::env::home_dir)
                .unwrap_or_else(std::env::temp_dir);
            Ok(PluginContext {
                binary_path,
                launch_env,
                cwd,
                project,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{TestAppContext, TestClientState, TestStore};
    use agent::{PluginInstallation, PluginSource, PluginSourceKind};

    fn entry(id: &str, installed: bool) -> ProviderPluginEntry {
        let (name, marketplace) = id.split_once('@').unwrap();
        ProviderPluginEntry {
            id: id.into(),
            name: name.into(),
            description: Some(format!("Works with {name}")),
            source: PluginSource {
                marketplace: Some(marketplace.into()),
                kind: PluginSourceKind::Git,
            },
            installations: installed
                .then_some(PluginInstallation {
                    scope: PluginScope::User,
                    location: None,
                    version: None,
                    scope_enabled: Some(true),
                    other_project: false,
                })
                .into_iter()
                .collect(),
            actions: if installed {
                Vec::new()
            } else {
                vec![PluginAction::Install {
                    scope: PluginScope::User,
                }]
            },
            ..ProviderPluginEntry::default()
        }
    }

    #[test]
    fn a_marketplace_is_browsed_and_only_what_an_account_installed_is_pushed() {
        let cx = &mut TestAppContext::default();
        let store = TestStore::new("tcode-plugin-browse");
        let mut settings = Settings::default();
        settings.profiles.insert(
            "work".into(),
            tcode_core::settings::ProviderProfile {
                kind: ProviderKind::ClaudeCode,
                settings: Default::default(),
            },
        );
        std::fs::create_dir_all(store.root()).unwrap();
        tcode_services::settings::SettingsStore::new(store.root().clone())
            .save(&settings)
            .unwrap();
        let state = cx.new_entity(TestClientState::new((*store).clone()));
        let market = |installed: Option<&str>| -> Vec<ProviderPluginEntry> {
            (0..200)
                .map(|n| format!("tool-{n}@big"))
                .chain(["alpha@small".to_string()])
                .map(|id| entry(&id, installed == Some(id.as_str())))
                .collect()
        };
        state.update(cx, |state, _| {
            let host = &mut state.host;
            for (profile_id, entries) in [
                ("claude", market(Some("alpha@small"))),
                ("work", market(None)),
            ] {
                let launch = host.plugin_launch(profile_id).unwrap();
                host.plugin_catalogs.insert(
                    CatalogKey::new(profile_id, None),
                    PluginCatalog {
                        context_cwd: None,
                        launch,
                        listing: PluginListing {
                            entries,
                            ..PluginListing::default()
                        },
                        state: PluginCatalogState::Fresh,
                        listing_task: None,
                        generation: 0,
                        list_request: 0,
                        operation: None,
                        notes: HashMap::new(),
                    },
                );
            }
        });

        let pushed: Vec<(String, Vec<String>)> = state
            .read(|state| state.host.providers_status_snapshot())
            .plugins
            .into_iter()
            .map(|catalog| {
                (
                    catalog.profile_id,
                    catalog.entries.into_iter().map(|entry| entry.id).collect(),
                )
            })
            .collect();
        assert_eq!(
            pushed,
            [
                ("claude".into(), vec!["alpha@small".to_string()]),
                ("work".into(), vec!["alpha@small".to_string()]),
            ]
        );

        let mut browse = |search: &str, marketplace: Option<&str>, limit| {
            let query = tcode_protocol::Query::BrowsePlugins {
                profile_ids: vec!["claude".into(), "work".into()],
                cwd: None,
                search: search.into(),
                marketplace: marketplace.map(str::to_owned),
                limit,
            };
            match state.query(cx, query) {
                Ok(tcode_protocol::QueryResponse::Plugins(page)) => page,
                other => panic!("expected plugins, got {other:?}"),
            }
        };
        let all = browse("", None, 50);
        assert_eq!((all.offers.len(), all.matched, all.total), (50, 201, 201));
        let narrowed = browse("", Some("small"), 50);
        assert_eq!((narrowed.matched, narrowed.total), (1, 201));
        let accounts: Vec<(bool, usize)> = narrowed.offers[0]
            .accounts
            .iter()
            .map(|account| (account.installed, account.installs.len()))
            .collect();
        assert_eq!(accounts, [(true, 0), (false, 1)]);
        assert_eq!(browse("WITH TOOL-199", None, 50).matched, 1);
    }
}
