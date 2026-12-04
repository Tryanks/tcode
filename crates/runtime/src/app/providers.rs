use super::*;
use tcode_core::provider_status::{ProviderLogin, ProviderProbeDiagnostic, ProviderStatusKind};
use tcode_protocol::{ProviderUpdateAvailable, ProviderUpdateRun};
use tcode_services::provider_login::{self, LoginEvent, LoginHandle};

#[derive(Default)]
struct VersionCheckRound {
    pending: usize,
    updates: Vec<ProviderUpdateAvailable>,
}

struct UpdateRun {
    operation: RuntimeOperationId,
    status: ProviderUpdateRun,
    pending: std::collections::VecDeque<ProviderKind>,
    /// The current harness's update while it runs; dropping it stops the update.
    running: Option<HostTask<()>>,
}

/// What a listing of a harness's models is started with. The models are
/// listed again when these change, and for no other edit to the harness.
#[derive(Clone, PartialEq)]
struct ListingInputs {
    /// Whether any account of the harness takes new threads.
    enabled: bool,
    binary_path: Option<PathBuf>,
    home_path: Option<PathBuf>,
    env: Vec<EnvVar>,
    shared_env: Vec<EnvVar>,
    /// Whether Claude's manifest may be fetched.
    network: bool,
}

#[derive(Default)]
struct ModelRefresh {
    generation: u64,
    loading: bool,
    /// Why the latest listing that ended failed.
    failure: Option<String>,
    /// The harness processes the latest listing started, which the next one
    /// stops.
    processes: agent::SessionProcesses,
    /// What the latest listing of a native harness was started with; `None`
    /// until this host lists its models.
    inputs: Option<ListingInputs>,
    /// The harness's account, secrets or version changed while the listing
    /// ran, so its answer may be the old one's: it is not taken, and the
    /// models are listed once more when it ends.
    again: bool,
}

impl ModelRefresh {
    /// A new listing, which replaces one still running: that one's harness
    /// is stopped, and its answer is not taken.
    fn begin(&mut self) -> (u64, agent::SessionProcesses) {
        self.stop();
        self.loading = true;
        (self.generation, self.processes.clone())
    }

    /// Stops the listing still running, whose answer is not taken.
    fn stop(&mut self) {
        self.processes.stop();
        *self = ModelRefresh {
            generation: self.generation + 1,
            loading: false,
            failure: None,
            processes: agent::SessionProcesses::default(),
            inputs: self.inputs.take(),
            again: false,
        };
    }

    /// Ends the listing of `generation` with why it failed, if it did;
    /// `false` when a later one replaced it.
    fn finish(&mut self, generation: u64, failure: Option<String>) -> bool {
        if self.generation != generation {
            return false;
        }
        self.loading = false;
        self.failure = failure;
        true
    }
}

struct SecretWrite {
    completion: smol::channel::Receiver<Result<(), String>>,
    result: Option<Result<(), String>>,
}

/// A sign-in the host is running; the handle arrives once the CLI spawned.
struct RunningLogin {
    generation: u64,
    handle: Option<LoginHandle>,
    url: Option<String>,
}

/// A new profile's config directory, made for it in `profile-homes`.
struct PreparedHome {
    id: String,
    home: PathBuf,
    /// Writing its `.claude.json` or copying the user's configuration in.
    seeded: Result<(), String>,
}

type SecretWrites = HashMap<String, HashMap<String, Arc<smol::lock::Mutex<SecretWrite>>>>;

/// How long a running session has to answer a usage read before a process
/// is started for it instead; the same bound a started one gets.
const LIVE_USAGE_TIMEOUT: Duration = Duration::from_secs(20);

pub struct ProviderCatalog {
    pub model_catalogs: HashMap<ProviderKind, Vec<ModelSpec>>,
    model_refreshes: HashMap<ProviderKind, ModelRefresh>,
    /// What of each provider's catalog in `model_catalogs` could not be
    /// read and was left out.
    model_problems: HashMap<ProviderKind, Vec<String>>,
    /// What each installed ACP agent offered a new session when last probed,
    /// by agent id.
    pub(super) acp_catalogs: HashMap<String, agent::AcpCatalog>,
    acp_refreshes: HashMap<String, ModelRefresh>,
    pub provider_versions: HashMap<ProviderKind, ProviderVersionState>,
    version_rounds: HashMap<u64, VersionCheckRound>,
    next_version_round: u64,
    update_run: Option<UpdateRun>,
    pub tcode_update: TcodeUpdateState,
    pub provider_snapshots: HashMap<String, ProviderSnapshot>,
    /// Latest account usage per profile id (Codex / Claude Code).
    pub provider_usage: HashMap<String, tcode_core::usage::ProviderUsage>,
    /// Profile ids with a usage fetch in flight.
    pub usage_checking: HashSet<String>,
    profile_revisions: HashMap<String, u64>,
    secret_writes: SecretWrites,
    pub(super) provider_secret_names: HashMap<String, HashSet<String>>,
    /// Why secrets.json could not be read when the names above were last
    /// read. No secret is shown as saved and none is written over the file.
    pub(super) secrets_unreadable: Option<String>,
    /// Why the login shell's environment could not be read at start.
    login_shell_unread: Option<String>,
    logins: HashMap<String, RunningLogin>,
    next_login: u64,
}

impl ProviderCatalog {
    pub(super) fn new(
        model_catalogs: HashMap<ProviderKind, Vec<ModelSpec>>,
        acp_catalogs: HashMap<String, agent::AcpCatalog>,
        provider_secret_names: std::io::Result<HashMap<String, HashSet<String>>>,
    ) -> Self {
        let (provider_secret_names, secrets_unreadable) = match provider_secret_names {
            Ok(names) => (names, None),
            Err(error) => {
                log::error!("running without the saved secrets: {error}");
                (HashMap::new(), Some(error.to_string()))
            }
        };
        Self {
            model_catalogs,
            model_refreshes: HashMap::new(),
            model_problems: HashMap::new(),
            acp_catalogs,
            acp_refreshes: HashMap::new(),
            provider_versions: HashMap::new(),
            version_rounds: HashMap::new(),
            next_version_round: 0,
            update_run: None,
            tcode_update: TcodeUpdateState::default(),
            provider_snapshots: HashMap::new(),
            provider_usage: HashMap::new(),
            usage_checking: HashSet::new(),
            profile_revisions: HashMap::new(),
            secret_writes: HashMap::new(),
            provider_secret_names,
            secrets_unreadable,
            login_shell_unread: None,
            logins: HashMap::new(),
            next_login: 0,
        }
    }

    /// [`ModelRefresh::begin`] for `provider`'s models.
    /// [`ModelRefresh::begin`] for installed ACP agent `id`'s catalog.
    pub(super) fn begin_acp_refresh(&mut self, id: &str) -> (u64, agent::SessionProcesses) {
        self.acp_refreshes.entry(id.to_owned()).or_default().begin()
    }

    /// [`ModelRefresh::finish`] for installed ACP agent `id`'s catalog, whose
    /// failures only the log tells.
    pub(super) fn finish_acp_refresh(&mut self, id: &str, generation: u64) -> bool {
        self.acp_refreshes
            .get_mut(id)
            .is_some_and(|refresh| refresh.finish(generation, None))
    }

    /// Stop listing ACP agent `id`'s catalog.
    pub(super) fn cancel_acp_refresh(&mut self, id: &str) {
        if let Some(refresh) = self.acp_refreshes.remove(id) {
            refresh.processes.stop();
        }
    }

    /// A sign-in begun under the old configuration ends with it.
    pub(super) fn invalidate_profile_reads(&mut self, id: &str) {
        self.provider_snapshots.remove(id);
        self.logins.remove(id);
        self.provider_usage.remove(id);
        self.usage_checking.remove(id);
        *self.profile_revisions.entry(id.to_owned()).or_default() += 1;
    }

    pub(super) fn invalidate_versions(&mut self) {
        for status in self.provider_versions.values_mut() {
            *status = ProviderVersionState {
                revision: status.revision + 1,
                updating: status.updating,
                announced: status.announced.take(),
                ..Default::default()
            };
        }
    }

    fn complete_version_check(
        &mut self,
        round: u64,
        provider: ProviderKind,
        revision: u64,
        installation: Option<Installation>,
        assessment: provider_updates::Assessment,
        latest_error: Option<String>,
    ) -> Option<RuntimeToast> {
        let status = self.provider_versions.entry(provider).or_default();
        let update = if status.revision == revision {
            status.checking = false;
            status.installation = installation;
            status.installed = assessment.current;
            status.latest = assessment.latest;
            status.latest_error = latest_error;
            status.update_available = assessment.update_available;
            if status.update_available
                && status.announced != status.latest
                && let Some(version) = &status.latest
            {
                status.announced = Some(version.clone());
                Some(ProviderUpdateAvailable {
                    provider,
                    version: version.clone(),
                    automatic: status
                        .installation
                        .as_ref()
                        .and_then(|installation| installation.update.as_ref())
                        .is_some_and(|command| !command.requires_terminal),
                })
            } else {
                None
            }
        } else {
            None
        };
        if let Some(round_state) = self.version_rounds.get_mut(&round) {
            if let Some(update) = update {
                round_state.updates.push(update);
            }
            round_state.pending -= 1;
            if round_state.pending == 0 {
                let mut round = self.version_rounds.remove(&round).unwrap();
                round.updates.sort_by_key(|update| {
                    ProviderKind::NATIVE
                        .iter()
                        .position(|provider| *provider == update.provider)
                });
                return (!round.updates.is_empty()).then_some(
                    RuntimeToast::ProviderUpdatesAvailable {
                        updates: round.updates,
                    },
                );
            }
        }
        None
    }

    fn complete_usage(
        &mut self,
        id: String,
        revision: u64,
        usage: Option<tcode_core::usage::ProviderUsage>,
    ) {
        if self.profile_revisions.get(&id).copied().unwrap_or(0) != revision {
            return;
        }
        self.usage_checking.remove(&id);
        let Some(mut usage) = usage else {
            return;
        };
        // A failed fetch keeps the last successful windows on screen, dated
        // by that fetch, so a transient CLI error does not blank the numbers.
        if usage.error.is_some()
            && usage.windows.is_empty()
            && let Some(previous) = self.provider_usage.get(&id)
            && !previous.windows.is_empty()
        {
            usage.fetched_at = previous.fetched_at;
            usage.windows = previous.windows.clone();
            if usage.plan.is_none() {
                usage.plan = previous.plan.clone();
            }
        }
        self.provider_usage.insert(id, usage);
    }

    pub(super) fn status_snapshot(
        &self,
        acp_marketplace_items: Vec<AcpMarketplaceItem>,
        acp_registry_error: Option<String>,
        acp_registry_loaded: bool,
        acp_installing: HashSet<String>,
        plugins: Vec<tcode_protocol::ProviderPluginCatalog>,
    ) -> ProvidersStatus {
        ProvidersStatus {
            model_catalogs: self.model_catalogs.clone(),
            models_loading: self
                .model_refreshes
                .iter()
                .map(|(provider, refresh)| (*provider, refresh.loading))
                .collect(),
            model_errors: self
                .model_refreshes
                .iter()
                .filter_map(|(provider, refresh)| Some((*provider, refresh.failure.clone()?)))
                .collect(),
            model_problems: self.model_problems.clone(),
            acp_models: self
                .acp_catalogs
                .iter()
                .map(|(id, catalog)| (id.clone(), catalog.models.clone()))
                .collect(),
            provider_versions: self
                .provider_versions
                .iter()
                .map(|(&provider, status)| {
                    let command = status
                        .installation
                        .as_ref()
                        .and_then(|installation| installation.update.as_ref());
                    (
                        provider,
                        ProtocolProviderVersionStatus {
                            installed: status.installed.clone(),
                            latest: status.latest.clone(),
                            update_available: status.update_available,
                            latest_error: status.latest_error.clone(),
                            checking: status.checking,
                            updating: status.updating,
                            update_command: command.map(|command| command.display()),
                            update_command_summary: command.map(|command| command.summary()),
                            update_requires_terminal: command
                                .is_some_and(|command| command.requires_terminal),
                        },
                    )
                })
                .collect(),
            update_run: self.update_run.as_ref().map(|run| run.status.clone()),
            tcode_update: TcodeUpdateStatus {
                current: self.tcode_update.current.clone(),
                latest: self.tcode_update.latest.clone(),
                release_url: self.tcode_update.release_url.clone(),
                update_available: self.tcode_update.update_available,
                check_error: self.tcode_update.check_error.clone(),
                checking: self.tcode_update.checking,
            },
            provider_snapshots: self.provider_snapshots.clone(),
            provider_usage: self.provider_usage.clone(),
            usage_checking: self.usage_checking.clone(),
            acp_marketplace_items,
            acp_registry_error,
            acp_registry_loaded,
            acp_installing,
            providers_checked_at: self
                .provider_snapshots
                .values()
                .filter_map(|snapshot| snapshot.checked_at)
                .max(),
            providers_checking: self
                .provider_snapshots
                .values()
                .any(|snapshot| snapshot.checking)
                || self
                    .provider_versions
                    .values()
                    .any(|status| status.checking)
                || self.tcode_update.checking,
            secret_names: self.provider_secret_names.clone(),
            secrets_unreadable: self.secrets_unreadable.clone(),
            login_shell_unread: self.login_shell_unread.clone(),
            plugins,
            harnesses: Vec::new(),
        }
    }
}

impl AppState {
    /// Why the login shell's environment could not be read before the host
    /// started, which every client is shown with the harnesses.
    pub(crate) fn login_shell_unread(&mut self, error: Option<String>) {
        self.providers.login_shell_unread = error;
    }

    /// List every harness's models, as the host starts. From then on they
    /// are listed again only when something that decides them changes
    /// ([`Self::relist_changed_models`], [`Self::relist_models`]), when a
    /// session reports them ([`Self::adopt_session_models`]), or when the
    /// user asks ([`Self::refresh_models`]); never on a timer.
    pub fn refresh_model_catalogs(&mut self, cx: &mut HostCx) {
        for provider in ProviderKind::NATIVE {
            self.start_model_listing(provider, cx);
        }
    }

    fn listing_inputs(&self, provider: ProviderKind) -> ListingInputs {
        let settings = self.settings.provider(provider);
        ListingInputs {
            enabled: self
                .settings
                .profiles_for_kind(provider)
                .iter()
                .any(|profile| profile.settings.enabled),
            binary_path: settings.binary_path,
            home_path: settings.home_path,
            env: settings.env,
            shared_env: settings.shared_env,
            network: provider == ProviderKind::ClaudeCode && self.provider_update_checks_enabled(),
        }
    }

    /// The settings changed: the harnesses whose listing they change are
    /// listed again. A name, a colour or a hidden model changes no listing.
    pub(super) fn relist_changed_models(&mut self, cx: &mut HostCx) {
        for provider in ProviderKind::NATIVE {
            let listed = self
                .providers
                .model_refreshes
                .get(&provider)
                .and_then(|refresh| refresh.inputs.as_ref());
            if listed.is_some_and(|listed| *listed != self.listing_inputs(provider)) {
                self.start_model_listing(provider, cx);
            }
        }
    }

    /// `provider`'s account, secrets or CLI version changed, which its
    /// settings do not show: its models are listed again, after the listing
    /// still running, whose answer may be from before the change.
    pub(super) fn relist_models(&mut self, provider: ProviderKind, cx: &mut HostCx) {
        let Some(refresh) = self
            .providers
            .model_refreshes
            .get_mut(&provider)
            .filter(|refresh| refresh.inputs.is_some())
        else {
            return;
        };
        if refresh.loading {
            refresh.again = true;
        } else {
            self.start_model_listing(provider, cx);
        }
    }

    /// The user asked for `provider`'s models again, in place of a listing
    /// still running: asking again is how one that does not end is stopped.
    pub fn refresh_models(&mut self, provider: ProviderKind, cx: &mut HostCx) {
        if provider != ProviderKind::Acp {
            self.start_model_listing(provider, cx);
        }
    }

    /// Whether a listing of the models of profile `id`'s harness, which runs
    /// as its built-in profile, reads that profile's usage too.
    fn listing_reads_usage(&self, id: &str) -> bool {
        self.settings.resolved_profile(id).is_some_and(|profile| {
            id == Settings::builtin_profile_id(profile.kind)
                && agent::listing_reads_account_usage(profile.kind)
                && profile.supports_account_usage()
        })
    }

    /// The profile `id` names, or the harness whose shared secrets it names,
    /// when the listing of that harness's models runs as it.
    fn listed_as(id: &str) -> Option<ProviderKind> {
        ProviderKind::NATIVE.into_iter().find(|kind| {
            Settings::builtin_profile_id(*kind) == id || Settings::harness_secret_id(*kind) == id
        })
    }

    fn start_model_listing(&mut self, provider: ProviderKind, cx: &mut HostCx) {
        let inputs = self.listing_inputs(provider);
        let refresh = self.providers.model_refreshes.entry(provider).or_default();
        refresh.inputs = Some(inputs.clone());
        if !inputs.enabled {
            return refresh.stop();
        }
        let (generation, processes) = refresh.begin();
        let profile_id = Settings::builtin_profile_id(provider);
        let reads_usage = self.listing_reads_usage(profile_id);
        let binary = inputs.binary_path.clone();
        let launch_env = self.prepare_profile_env(profile_id, cx);
        let store = self.store.clone();
        // Claude's manifest cache lives next to the persisted catalogs and
        // phones home only under the same switch as CLI update checks.
        let catalog = CatalogRefresh {
            cache_dir: Some(store.root().clone()),
            network: inputs.network,
            account_usage: reads_usage,
        };
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let result = match launch_env.await {
                Ok(launch_env) => list_models(provider, binary, launch_env, catalog, &processes)
                    .await
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error),
            };
            host_cx.enqueue(move |state, cx| {
                let Some(refresh) = state
                    .providers
                    .model_refreshes
                    .get_mut(&provider)
                    .filter(|refresh| refresh.generation == generation)
                else {
                    return;
                };
                if refresh.again {
                    return state.start_model_listing(provider, cx);
                }
                refresh.loading = false;
                refresh.failure = result.as_ref().err().cloned();
                if let Some(usage) = result
                    .as_ref()
                    .ok()
                    .and_then(|listing| listing.account_usage.clone())
                {
                    let revision = state
                        .providers
                        .profile_revisions
                        .get(profile_id)
                        .copied()
                        .unwrap_or(0);
                    state.providers.complete_usage(
                        profile_id.to_owned(),
                        revision,
                        tcode_services::provider_usage::usage_from_payload(provider, usage),
                    );
                }
                match result {
                    Ok(listing) => {
                        state.adopt_models(provider, listing.models);
                        if listing.problems.is_empty() {
                            state.providers.model_problems.remove(&provider);
                        } else {
                            state
                                .providers
                                .model_problems
                                .insert(provider, listing.problems);
                        }
                    }
                    Err(err) => {
                        log::warn!("failed to list {provider:?} models: {err}");
                        // The usage the listing was to read is read on its own.
                        if reads_usage
                            && let Some(profile) = state.settings.resolved_profile(profile_id)
                        {
                            state.refresh_profile_usage(profile, false, None, cx);
                        }
                    }
                }
            });
        });
    }

    /// `provider`'s models as its harness last gave them, kept for the next
    /// start.
    fn adopt_models(&mut self, provider: ProviderKind, models: Vec<ModelSpec>) {
        if self.providers.model_catalogs.get(&provider) == Some(&models) {
            return;
        }
        if let Err(err) = self.store.save_models(provider, &models) {
            log::warn!("failed to persist {provider:?} model catalog: {err}");
        }
        self.providers.model_catalogs.insert(provider, models);
    }

    /// A running session reported its harness's models
    /// ([`AgentEvent::ProviderModels`]): they are the harness's own answer,
    /// had without starting it again. A native harness's catalog is the one
    /// its own account sees, so a session of another account leaves it be.
    pub(super) fn adopt_session_models(&mut self, session_id: &str, models: &[ModelSpec]) {
        let Some(session) = self.resident(session_id) else {
            return;
        };
        let provider = session.meta.provider;
        if let Some(id) = session.meta.acp_agent_id.clone() {
            return self.adopt_acp_session_models(&id, models);
        }
        let own_account = session
            .live_profile_id
            .as_deref()
            .is_none_or(|id| id == Settings::builtin_profile_id(provider));
        if provider == ProviderKind::Acp || !own_account {
            return;
        }
        self.adopt_models(provider, models.to_vec());
        // The listing that failed is answered now.
        if let Some(refresh) = self.providers.model_refreshes.get_mut(&provider)
            && !refresh.loading
        {
            refresh.failure = None;
        }
    }

    /// A profile's name wherever threads and pickers show it: an unnamed
    /// default account beside other accounts reads as who it is signed in as.
    pub(crate) fn profile_display_name(&self, id: &str) -> String {
        let email = self
            .providers
            .provider_snapshots
            .get(id)
            .and_then(|snapshot| snapshot.auth.as_ref())
            .filter(|auth| auth.status == tcode_core::provider_status::AuthStatus::Authenticated)
            .and_then(|auth| auth.email.as_deref());
        self.settings.profile_display_name_as(id, email)
    }

    /// Whether the on-launch provider version check is enabled (default on).
    pub fn provider_update_checks_enabled(&self) -> bool {
        !self.settings.provider_update_checks_disabled
    }

    /// Resolve the binary path for a built-in provider profile.
    pub(super) fn resolve_provider_binary(&self, provider: ProviderKind) -> Option<PathBuf> {
        self.resolve_profile_binary(Settings::builtin_profile_id(provider))
    }

    /// Resolve the binary path for a profile: its settings override, else a
    /// PATH lookup of the protocol's bare command name.
    pub(super) fn resolve_profile_binary(&self, profile_id: &str) -> Option<PathBuf> {
        let profile = self.settings.resolved_profile(profile_id)?;
        profile
            .settings
            .binary_path
            .or_else(|| agent::find_on_path(profile.kind.harness().binary_name))
    }

    /// Probe every profile's status again after an edit to how a provider's
    /// CLI is launched (binary path, home, environment). The models such an
    /// edit changes are listed again as the edit is applied
    /// ([`Self::relist_changed_models`]).
    pub fn reload_provider(&mut self, cx: &mut HostCx) {
        self.refresh_provider_status(cx);
        if self.provider_update_checks_enabled() {
            self.check_provider_versions(cx);
        }
    }

    // A *profile* is a named configuration on top of a protocol `ProviderKind`.
    // The built-in native-provider cards are profiles too, with the stable ids
    // of `Settings::builtin_profile_id`.
    // The model catalog and update-check version stay keyed by kind; status
    // probes and card config (env, binary, home, accent, custom/hidden models)
    // are profile-specific, as are secrets.

    /// Every selectable native profile, grouped by kind. ACP is handled
    /// separately through the installed-agent list.
    pub(super) fn all_profiles(&self) -> Vec<ResolvedProfile> {
        ProviderKind::NATIVE
            .iter()
            .flat_map(|kind| self.settings.profiles_for_kind(*kind))
            .collect()
    }

    pub fn update_profile_settings(
        &mut self,
        id: &str,
        patch: ProfileSettingsPatch,
        cx: &mut HostCx,
    ) {
        let mut settings = self.settings.clone();
        let builtin = Settings::builtin_kind_from_id(id);
        if let ProfileSettingsPatch::SetHarnessEnabled { enabled } = patch {
            let Some(kind) = settings.resolved_profile(id).map(|profile| profile.kind) else {
                return;
            };
            settings.provider_mut(kind).enabled = enabled;
            for profile in settings.profiles.values_mut() {
                if profile.kind == kind {
                    profile.settings.enabled = enabled;
                }
            }
            return self.update_settings(settings, cx);
        }
        let target = if let Some(kind) = builtin {
            settings.provider_mut(kind)
        } else if let Some(profile) = settings.profiles.get_mut(id) {
            &mut profile.settings
        } else {
            return;
        };
        let text = |value: Option<String>| {
            value
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        match patch {
            ProfileSettingsPatch::SetEnabled { enabled } => target.enabled = enabled,
            ProfileSettingsPatch::SetHarnessEnabled { .. } => {}
            ProfileSettingsPatch::SetDisplayName(name) => target.display_name = text(name),
            ProfileSettingsPatch::SetAccentColor(color) => target.accent_color = text(color),
            ProfileSettingsPatch::SetEnv(env) => target.env = named(env),
            // The harness's own fields live on its built-in card.
            ProfileSettingsPatch::SetSharedEnv(env) if builtin.is_some() => {
                target.shared_env = named(env)
            }
            ProfileSettingsPatch::SetToggle { id, enabled } if builtin.is_some() => {
                target.set_toggle(&id, enabled)
            }
            ProfileSettingsPatch::SetHomePath(home) if builtin.is_some() => {
                target.home_path = text(home.map(|home| home.display().to_string())).map(Into::into)
            }
            ProfileSettingsPatch::SetDefaultPermission(value) if builtin.is_some() => {
                target.default_permission = text(value)
            }
            ProfileSettingsPatch::SetSharedEnv(_)
            | ProfileSettingsPatch::SetToggle { .. }
            | ProfileSettingsPatch::SetDefaultPermission(_)
            | ProfileSettingsPatch::SetHomePath(_) => return,
            ProfileSettingsPatch::SetBinaryPath(path) => {
                target.binary_path =
                    text(path.map(|path| path.display().to_string())).map(Into::into)
            }
            ProfileSettingsPatch::SetLaunchArgs(args) => target.launch_args = text(args),
            ProfileSettingsPatch::SetCustomModels(models) => target.custom_models = models,
            ProfileSettingsPatch::SetHiddenModels(models) => target.hidden_models = models,
        }
        self.update_settings(settings, cx);
    }

    /// Store (or clear) one sensitive env value for a profile, a harness's
    /// shared variables or an ACP agent in `secrets.json`.
    pub fn set_profile_secret(
        &mut self,
        id: &str,
        name: &str,
        value: Option<&str>,
        cx: &mut HostCx,
    ) {
        if let Some(error) = self.providers.secrets_unreadable.clone() {
            self.report_error(RuntimeError::FileUnreadable { error }, cx);
            return;
        }
        self.executions.secret_changed(id);
        self.providers.invalidate_profile_reads(id);
        if let Some(kind) = ProviderKind::NATIVE
            .into_iter()
            .find(|kind| Settings::harness_secret_id(*kind) == id)
        {
            for profile in self.settings.profiles_for_kind(kind) {
                self.providers.invalidate_profile_reads(&profile.id);
            }
            self.providers.invalidate_versions();
        }
        if Settings::builtin_kind_from_id(id).is_some() {
            self.providers.invalidate_versions();
        }
        let (completion, pending) = smol::channel::bounded(1);
        self.providers
            .secret_writes
            .entry(id.to_owned())
            .or_default()
            .insert(
                name.to_owned(),
                Arc::new(smol::lock::Mutex::new(SecretWrite {
                    completion: pending,
                    result: None,
                })),
            );
        self.enqueue_store_write(
            StoreWrite::SetProfileSecret {
                profile_id: id.to_string(),
                key: name.to_string(),
                value: value.map(str::to_string),
                completion,
            },
            cx,
        );
        let names = self
            .providers
            .provider_secret_names
            .entry(id.to_string())
            .or_default();
        if value.is_some() {
            names.insert(name.to_string());
        } else {
            names.remove(name);
        }
        if let Some(provider) = Self::listed_as(id) {
            self.relist_models(provider, cx);
        }
        self.resume_provider_queues(cx);
    }

    /// Create an endpoint profile of `provider`: a named API endpoint (a
    /// preset or any compatible URL) written as the harness's own endpoint
    /// variables, its model registered as a custom slug so the picker shows
    /// it, in a config directory of its own seeded so the CLI runs without
    /// first-run prompts, with the key stored in `secrets.json`.
    pub fn create_third_party_profile(
        &mut self,
        provider: ProviderKind,
        new: NewEndpointProfile<'_>,
        inherit_config: bool,
        cx: &mut HostCx,
    ) {
        let NewEndpointProfile {
            name,
            base_url,
            model,
            api_key,
        } = new;
        let Some(endpoint) = provider
            .harness()
            .endpoint
            .filter(|endpoint| endpoint.profiles)
        else {
            return;
        };
        let key_env = endpoint.key_envs[0];
        let name = name.trim();
        let name = if name.is_empty() { "Third-party" } else { name };
        let model = model.map(str::trim).filter(|m| !m.is_empty());

        let mut env = vec![EnvVar {
            name: endpoint.base_url_env.into(),
            value: base_url.trim().to_string(),
            sensitive: false,
        }];
        if let (Some(model), Some(model_env)) = (model, endpoint.model_env) {
            env.push(EnvVar {
                name: model_env.into(),
                value: model.to_string(),
                sensitive: false,
            });
        }
        env.push(EnvVar {
            name: key_env.into(),
            value: String::new(),
            sensitive: true,
        });
        let settings = ProviderSettings {
            display_name: Some(name.to_string()),
            env,
            custom_models: model.map(|m| vec![m.to_string()]).unwrap_or_default(),
            ..ProviderSettings::default()
        };
        let api_key = api_key.trim().to_string();
        let prepared = self.prepare_account_home(provider, name, true, inherit_config, cx);
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let prepared = prepared.await;
            host_cx.enqueue(move |state, cx| {
                let PreparedHome { id, home, seeded } = match prepared {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        return state.report_error(RuntimeError::ProfileConfig { error }, cx);
                    }
                };
                if state.settings.profiles.contains_key(&id) {
                    return;
                }
                if let Err(error) = seeded {
                    state.report_error(RuntimeError::ProfileConfig { error }, cx);
                }
                let profile = ProviderProfile {
                    kind: provider,
                    settings: ProviderSettings {
                        home_path: Some(home),
                        ..settings
                    },
                };
                let mut settings = state.settings.clone();
                settings.profiles.insert(id.clone(), profile);
                state.update_settings(settings, cx);
                state.set_profile_secret(&id, key_env, Some(&api_key), cx);
            });
        });
    }

    /// Add a profile for another account of `provider` in its own config
    /// directory and start its sign-in. Resolves to the new profile's id.
    /// The account runs its harness's binary.
    pub fn create_account_profile(
        &mut self,
        provider: ProviderKind,
        name: &str,
        inherit_config: bool,
        cx: &mut HostCx,
    ) -> HostTask<Result<String, ProtocolError>> {
        let name = name.trim();
        let name = if name.is_empty() {
            provider.display_name()
        } else {
            name
        };
        let settings = ProviderSettings {
            display_name: Some(name.to_string()),
            ..ProviderSettings::default()
        };
        let prepared = self.prepare_account_home(provider, name, false, inherit_config, cx);
        let host_cx = cx.clone();
        cx.spawn_background(async move {
            let prepared = prepared.await;
            host_cx
                .enqueue_and_wait(move |state, cx| {
                    let PreparedHome { id, home, seeded } =
                        prepared.map_err(|message| ProtocolError {
                            code: "profile_config".into(),
                            message,
                        })?;
                    if state.settings.profiles.contains_key(&id) {
                        return Err(ProtocolError {
                            code: "profile_exists".into(),
                            message: "A profile with this name was just added.".into(),
                        });
                    }
                    if let Err(error) = seeded {
                        state.report_error(RuntimeError::ProfileConfig { error }, cx);
                    }
                    let profile = ProviderProfile {
                        kind: provider,
                        settings: ProviderSettings {
                            home_path: Some(home),
                            ..settings
                        },
                    };
                    let mut settings = state.settings.clone();
                    settings.profiles.insert(id.clone(), profile);
                    state.update_settings(settings, cx);
                    state.start_provider_login(&id, cx);
                    Ok(id)
                })
                .await
                .map_err(|_| ProtocolError {
                    code: "transport_closed".into(),
                    message: "Host stopped before creating the profile.".into(),
                })?
        })
    }

    /// Make a new profile's config directory in `profile-homes`, named for
    /// the first id `name` may take that no directory there already has: one
    /// that is there is the config directory of an account whose profile the
    /// settings no longer hold, and stays that account's. The harness seeds
    /// it (for an endpoint profile when `api_key`) and, with `inherit`,
    /// copies in the user's configuration from the built-in profile's config
    /// directory. Fails only when no directory could be made.
    fn prepare_account_home(
        &self,
        provider: ProviderKind,
        name: &str,
        api_key: bool,
        inherit: bool,
        cx: &HostCx,
    ) -> impl std::future::Future<Output = Result<PreparedHome, String>> + use<> {
        // Deleted accounts can still be referenced by threads, titles and space grants.
        let mut ids = self
            .settings
            .profile_id_candidates(&format!("{name}-{}", uuid::Uuid::new_v4()));
        let homes = self.store.root().join("profile-homes");
        let builtin =
            inherit.then(|| self.prepare_profile_env(Settings::builtin_profile_id(provider), cx));
        let host_cx = cx.clone();
        async move {
            let source = match builtin {
                Some(launch_env) => launch_env
                    .await
                    .map(|launch_env| agent::harness::config_dir(provider, &launch_env)),
                None => Ok(None),
            };
            host_cx
                .unblock(move || {
                    std::fs::create_dir_all(&homes).map_err(|error| error.to_string())?;
                    let (id, home) = loop {
                        let id = ids.next().expect("profile ids never run out");
                        let home = homes.join(&id);
                        match std::fs::create_dir(&home) {
                            Ok(()) => break (id, home),
                            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                            Err(error) => return Err(error.to_string()),
                        }
                    };
                    let inherit_from = source.as_ref().ok().cloned().flatten();
                    let seeded = agent::harness::prepare_account_home(
                        provider,
                        &home,
                        inherit_from.as_deref(),
                        api_key,
                    )
                    .map_err(|error| error.to_string())
                    .and(source.map(drop));
                    Ok(PreparedHome { id, home, seeded })
                })
                .await
        }
    }

    pub fn delete_profile(&mut self, id: &str, cx: &mut HostCx) -> HostTask<()> {
        if Settings::is_builtin_profile_id(id) || self.settings_change_refused(cx) {
            return cx.spawn_background(async {});
        }
        let mut settings = self.settings.clone();
        let Some(profile) = settings.profiles.remove(id) else {
            return cx.spawn_background(async {});
        };
        settings.favorite_models.retain(|favorite| {
            !matches!(favorite, FavoriteModel::Row { profile_id: Some(starred), .. } if starred == id)
        });
        match self.providers.secrets_unreadable.clone() {
            Some(error) => self.report_error(RuntimeError::FileUnreadable { error }, cx),
            None => self.enqueue_store_write(StoreWrite::ClearProfileSecrets(id.to_string()), cx),
        }
        self.providers.provider_secret_names.remove(id);
        self.providers.secret_writes.remove(id);
        self.update_settings(settings, cx);

        // Only the directory Tcode made; a home the user chose is theirs.
        let home = self.store.root().join("profile-homes").join(id);
        if profile.settings.home_path.as_ref() != Some(&home) {
            return cx.spawn_background(async {});
        }
        let removed = cx.unblock(move || match std::fs::remove_dir_all(&home) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        });
        let host_cx = cx.clone();
        cx.spawn_background(async move {
            if let Err(error) = removed.await {
                host_cx.enqueue(move |state, cx| {
                    state.report_error(RuntimeError::ProfileConfig { error }, cx);
                });
            }
        })
    }

    /// The snapshots as clients see them: a Claude account profile whose CLI
    /// cannot keep its sign-in apart from the other account profiles' says so.
    pub(super) fn flag_shared_credentials(
        &self,
        snapshots: &mut HashMap<String, ProviderSnapshot>,
    ) {
        if !cfg!(target_os = "macos") {
            return;
        }
        let accounts: Vec<ResolvedProfile> = self
            .settings
            .profiles_for_kind(ProviderKind::ClaudeCode)
            .into_iter()
            .filter(ResolvedProfile::supports_account_login)
            .collect();
        for profile in &accounts {
            let Some(snapshot) = snapshots.get_mut(&profile.id) else {
                continue;
            };
            if !claude_shares_credentials(snapshot.version.as_deref(), accounts.len()) {
                continue;
            }
            if snapshot.status != Some(ProviderStatusKind::Error) {
                snapshot.status = Some(ProviderStatusKind::Warning);
            }
            snapshot
                .diagnostic
                .get_or_insert(ProviderProbeDiagnostic::SharedCredentials);
        }
    }

    /// Probe every provider profile: is the CLI there, what version, and who is signed
    /// in? Runs the same `--version` call the version check uses, plus the
    /// provider's own auth surface where one is unambiguous (`claude auth
    /// status --json`; Codex's `auth.json`). Multi-provider CLIs report an
    /// indeterminate auth state until their model/session requests run.
    pub fn refresh_provider_status(&mut self, cx: &mut HostCx) {
        for profile in self.all_profiles() {
            self.refresh_profile_status(profile, cx);
        }
    }

    fn refresh_profile_status(&mut self, profile: ResolvedProfile, cx: &mut HostCx) {
        let profile_id = profile.id.clone();
        let provider = profile.kind;
        let revision = self
            .providers
            .profile_revisions
            .get(&profile_id)
            .copied()
            .unwrap_or(0);
        let snapshot = self
            .providers
            .provider_snapshots
            .entry(profile_id.clone())
            .or_default();
        if snapshot.checking {
            return;
        }
        snapshot.checking = true;
        let binary = self.resolve_profile_binary(&profile_id);
        let launch_env = self.prepare_profile_env(&profile_id, cx);
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let snapshot = match launch_env.await {
                Ok(launch_env) => Ok(probe_provider(provider, binary, launch_env).await),
                Err(error) => Err(error),
            };
            log::info!("probe {provider:?} profile {profile_id} -> {snapshot:?}");
            host_cx.enqueue(move |state, cx| {
                if state
                    .providers
                    .profile_revisions
                    .get(&profile_id)
                    .copied()
                    .unwrap_or(0)
                    != revision
                    || state.settings.resolved_profile(&profile_id).as_ref() != Some(&profile)
                {
                    return;
                }
                let snapshots = &mut state.providers.provider_snapshots;
                match snapshot.map(|snapshot| endpoint_profile_snapshot(&profile, snapshot)) {
                    Ok(snapshot) => {
                        let login = snapshots
                            .remove(&profile_id)
                            .and_then(|previous| previous.login);
                        snapshots.insert(profile_id, ProviderSnapshot { login, ..snapshot });
                    }
                    Err(error) => {
                        if let Some(snapshot) = snapshots.get_mut(&profile_id) {
                            snapshot.checking = false;
                        }
                        state.report_error(RuntimeError::PersistSettings { error }, cx);
                    }
                }
            });
        });
    }

    fn set_provider_login(&mut self, profile_id: &str, login: Option<ProviderLogin>) {
        self.providers
            .provider_snapshots
            .entry(profile_id.to_owned())
            .or_default()
            .login = login;
    }

    /// Run the CLI's own sign-in for a profile. Its progress is the profile
    /// snapshot's `login`; a sign-in already running is left alone.
    pub fn start_provider_login(&mut self, profile_id: &str, cx: &mut HostCx) {
        let Some(profile) = self
            .settings
            .resolved_profile(profile_id)
            .filter(|profile| profile.supports_account_login())
        else {
            return;
        };
        if self.providers.logins.contains_key(profile_id) {
            return;
        }
        let generation = self.providers.next_login;
        self.providers.next_login += 1;
        self.providers.logins.insert(
            profile_id.to_owned(),
            RunningLogin {
                generation,
                handle: None,
                url: None,
            },
        );
        self.set_provider_login(profile_id, Some(ProviderLogin::Starting));
        let binary = self
            .resolve_profile_binary(profile_id)
            .unwrap_or_else(|| profile.kind.harness().binary_name.into());
        let launch_env = self.prepare_profile_env(profile_id, cx);
        let profile_id = profile_id.to_owned();
        let provider = profile.kind;
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let started = match launch_env.await {
                Ok(launch_env) => provider_login::start_login(provider, &binary, &launch_env)
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error),
            };
            let mut run = match started {
                Ok((handle, run)) => {
                    let profile_id = profile_id.clone();
                    host_cx.enqueue(move |state, _cx| {
                        if let Some(login) = state
                            .providers
                            .logins
                            .get_mut(&profile_id)
                            .filter(|login| login.generation == generation)
                        {
                            login.handle = Some(handle);
                        }
                    });
                    run
                }
                Err(error) => {
                    let event = LoginEvent::Finished(Err(error));
                    host_cx.enqueue(move |state, cx| {
                        state.apply_provider_login_event(&profile_id, generation, event, cx)
                    });
                    return;
                }
            };
            while let Some(event) = run.next().await {
                let profile_id = profile_id.clone();
                host_cx.enqueue(move |state, cx| {
                    state.apply_provider_login_event(&profile_id, generation, event, cx)
                });
            }
        });
    }

    fn apply_provider_login_event(
        &mut self,
        profile_id: &str,
        generation: u64,
        event: LoginEvent,
        cx: &mut HostCx,
    ) {
        let Some(login) = self
            .providers
            .logins
            .get_mut(profile_id)
            .filter(|login| login.generation == generation)
        else {
            return;
        };
        match event {
            LoginEvent::Url(url) => login.url = Some(url),
            LoginEvent::DeviceCode(code) => {
                let url = login.url.clone();
                self.set_provider_login(
                    profile_id,
                    Some(ProviderLogin::AwaitingDevice { url, code }),
                );
            }
            LoginEvent::AwaitingCode => {
                let url = login.url.clone();
                self.set_provider_login(profile_id, Some(ProviderLogin::AwaitingCode { url }));
            }
            LoginEvent::Finished(Ok(())) => self.provider_account_changed(profile_id, cx),
            LoginEvent::Finished(Err(message)) => {
                self.providers.logins.remove(profile_id);
                self.set_provider_login(profile_id, Some(ProviderLogin::Failed { message }));
            }
        }
    }

    pub fn submit_provider_login_code(&mut self, profile_id: &str, code: &str) {
        let code = code.trim();
        let Some(handle) = self
            .providers
            .logins
            .get(profile_id)
            .and_then(|login| login.handle.as_ref())
        else {
            return;
        };
        if code.is_empty() {
            return;
        }
        handle.submit_code(code.to_owned());
        self.set_provider_login(profile_id, Some(ProviderLogin::Finishing));
    }

    /// Stop a running sign-in, or dismiss a failed one.
    pub fn cancel_provider_login(&mut self, profile_id: &str) {
        if let Some(login) = self.providers.logins.remove(profile_id)
            && let Some(handle) = login.handle
        {
            handle.cancel();
        }
        if let Some(snapshot) = self.providers.provider_snapshots.get_mut(profile_id) {
            snapshot.login = None;
        }
    }

    /// Sign a profile out of its native account through its CLI.
    pub fn logout_provider(&mut self, profile_id: &str, cx: &mut HostCx) {
        let Some(profile) = self
            .settings
            .resolved_profile(profile_id)
            .filter(|profile| profile.supports_account_login())
        else {
            return;
        };
        self.cancel_provider_login(profile_id);
        let binary = self
            .resolve_profile_binary(profile_id)
            .unwrap_or_else(|| profile.kind.harness().binary_name.into());
        let launch_env = self.prepare_profile_env(profile_id, cx);
        let profile_id = profile_id.to_owned();
        let provider = profile.kind;
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let result = match launch_env.await {
                Ok(launch_env) => provider_login::logout(provider, &binary, &launch_env).await,
                Err(error) => Err(error),
            };
            host_cx.enqueue(move |state, cx| match result {
                Ok(()) => state.provider_account_changed(&profile_id, cx),
                Err(message) => state.report_error(RuntimeError::ProviderMessage(message), cx),
            });
        });
    }

    /// The profile signed in or out: what was read under the old account is
    /// dropped and read again.
    fn provider_account_changed(&mut self, profile_id: &str, cx: &mut HostCx) {
        self.providers.invalidate_profile_reads(profile_id);
        if let Some(provider) = Self::listed_as(profile_id) {
            self.relist_models(provider, cx);
        }
        if let Some(profile) = self.settings.resolved_profile(profile_id) {
            self.refresh_profile_status(profile.clone(), cx);
            self.refresh_profile_usage(profile, true, None, cx);
        }
    }

    /// Fetch account usage / rate-limit windows for every usage-capable profile.
    pub fn refresh_provider_usage(&mut self, cx: &mut HostCx) {
        for profile in self.all_profiles() {
            self.refresh_profile_usage(profile, false, None, cx);
        }
    }

    /// After a thread's turn: the usage of the profile it ran on, unless that
    /// already has a result from the last two minutes. A turn moves no other
    /// profile's usage, and the thread's own harness answers when it can.
    pub(super) fn refresh_session_usage_if_stale(&mut self, session_id: &str, cx: &mut HostCx) {
        let Some(session) = self.resident(session_id) else {
            return;
        };
        let Some(profile) = self.settings.resolved_profile(
            session
                .meta
                .profile_id
                .as_deref()
                .unwrap_or_else(|| Settings::builtin_profile_id(session.meta.provider)),
        ) else {
            return;
        };
        // A process still running under the account the thread switched away from
        // answers for that account, not this one.
        let live = match &session.runtime {
            Runtime::Live(commands)
                if session.meta.provider == profile.kind
                    && session.live_profile_id == session.meta.profile_id =>
            {
                Some(commands.clone())
            }
            _ => None,
        };
        self.refresh_profile_usage(profile, true, live, cx);
    }

    /// `live` is a running session of the profile to ask first; a session
    /// that cannot answer leaves the read to a process started for it.
    fn refresh_profile_usage(
        &mut self,
        profile: ResolvedProfile,
        stale_only: bool,
        live: Option<ProviderCommands>,
        cx: &mut HostCx,
    ) {
        let profile_id = profile.id.clone();
        let provider = profile.kind;
        if !profile.supports_account_usage()
            || self
                .providers
                .provider_snapshots
                .get(&profile_id)
                .is_some_and(|snapshot| !snapshot.installed && !snapshot.checking)
            || self.providers.usage_checking.contains(&profile_id)
            // The listing of its models answers for its usage when it ends.
            || self.listing_reads_usage(&profile_id)
                && self
                    .providers
                    .model_refreshes
                    .get(&provider)
                    .is_some_and(|refresh| refresh.loading)
            || stale_only
                && self
                    .providers
                    .provider_usage
                    .get(&profile_id)
                    .is_some_and(|usage| {
                        cx.clock().unix_secs().saturating_sub(usage.fetched_at) < 120
                    })
        {
            return;
        }
        self.providers.usage_checking.insert(profile_id.clone());
        let revision = self
            .providers
            .profile_revisions
            .get(&profile_id)
            .copied()
            .unwrap_or(0);
        let answer = live.and_then(|commands| {
            let (reply, answer) = smol::channel::bounded(1);
            commands
                .try_send(SessionCommand::ReadAccountUsage { reply })
                .is_ok()
                .then_some(answer)
        });
        let binary = self.resolve_profile_binary(&profile_id);
        let launch_env = self.prepare_profile_env(&profile_id, cx);
        let host_cx = cx.clone();
        let timeout = cx.clock().timer(LIVE_USAGE_TIMEOUT);
        HostCx::spawn_detached(cx, async move {
            let answered = match answer {
                Some(answer) => smol::future::or(async { answer.recv().await.ok() }, async {
                    timeout.await;
                    None
                })
                .await
                .and_then(|payload| {
                    tcode_services::provider_usage::usage_from_payload(provider, payload)
                }),
                None => None,
            };
            let launch_env = launch_env.await;
            let usage = match answered {
                Some(usage) => Some(usage),
                None => {
                    let launch_env = match &launch_env {
                        Ok(env) => env.clone(),
                        Err(error) => {
                            let error = error.clone();
                            host_cx.enqueue(move |state, cx| {
                                state.providers.complete_usage(profile_id, revision, None);
                                state.report_error(RuntimeError::PersistSettings { error }, cx);
                            });
                            return;
                        }
                    };
                    tcode_services::provider_usage::fetch_provider_usage(
                        provider, binary, launch_env,
                    )
                    .await
                }
            };
            // Claude Code reports `max` for both the Max and the Ultra plan;
            // its account file names which one.
            let usage = usage.map(|mut usage| {
                if provider == ProviderKind::ClaudeCode
                    && let Ok(launch_env) = &launch_env
                    && let Some(name) =
                        tcode_services::provider_auth::claude_account_plan_name(launch_env)
                {
                    usage.plan = Some(name);
                }
                usage
            });
            host_cx.enqueue(move |state, _cx| {
                if state.settings.resolved_profile(&profile_id).as_ref() == Some(&profile) {
                    state.providers.complete_usage(profile_id, revision, usage);
                }
            });
        });
    }

    /// Check every provider and the running tcode build in the background,
    /// emitting one merged toast for newly available CLI updates per round.
    pub fn check_provider_versions(&mut self, cx: &mut HostCx) {
        let round = self.providers.next_version_round;
        self.providers.next_version_round += 1;
        self.providers
            .version_rounds
            .insert(round, VersionCheckRound::default());
        for provider in ProviderKind::NATIVE {
            let binary = self.resolve_provider_binary(provider);
            let providers = &mut *self.providers;
            let status = providers.provider_versions.entry(provider).or_default();
            if status.checking || status.updating {
                continue;
            }
            status.checking = true;
            providers.version_rounds.get_mut(&round).unwrap().pending += 1;
            let revision = status.revision;
            let program = binary
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| provider.harness().binary_name.to_owned());
            let launch_env = self.prepare_profile_env(Settings::builtin_profile_id(provider), cx);
            let host_cx = cx.clone();
            HostCx::spawn_detached(cx, async move {
                let env = match launch_env.await {
                    Ok(env) => env.pairs(provider),
                    Err(error) => {
                        host_cx.enqueue(move |state, cx| {
                            let assessment = provider_updates::check(ProviderCheckInput {
                                installed_output: None,
                                latest_output: None,
                            });
                            if let Some(toast) = state.providers.complete_version_check(
                                round, provider, revision, None, assessment, None,
                            ) {
                                emit_runtime(cx, RuntimeEvent::Toast(toast));
                            }
                            state.report_error(RuntimeError::PersistSettings { error }, cx);
                        });
                        return;
                    }
                };
                let installed = run_capture_env(&program, &["--version"], &env).await;
                let installation = match binary.as_deref() {
                    Some(binary) => {
                        Some(provider_updates::resolve_installation(provider, binary, &env).await)
                    }
                    None => None,
                };
                let latest = match installation.as_ref() {
                    Some(installation) => {
                        let installation = installation.clone();
                        host_cx
                            .unblock(move || provider_updates::latest_version(&installation))
                            .await
                    }
                    None => Ok(None),
                };
                let (latest, latest_error) = match latest {
                    Ok(latest) => (latest, None),
                    Err(error) => (None, Some(error)),
                };
                let assessment = provider_updates::check(ProviderCheckInput {
                    installed_output: installed.as_deref(),
                    latest_output: latest.as_deref(),
                });
                host_cx.enqueue(move |state, cx| {
                    if let Some(toast) = state.providers.complete_version_check(
                        round,
                        provider,
                        revision,
                        installation,
                        assessment,
                        latest_error,
                    ) {
                        emit_runtime(cx, RuntimeEvent::Toast(toast));
                    }
                });
            });
        }

        if self.providers.version_rounds[&round].pending == 0 {
            self.providers.version_rounds.remove(&round);
        }
        if self.providers.tcode_update.checking {
            return;
        }
        self.providers.tcode_update.checking = true;
        let current = self.providers.tcode_update.current.clone();
        let releases = self.releases.clone();
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let fetched = host_cx.unblock(move || releases.latest_json()).await;
            let fetched = match &fetched {
                Ok(bytes) => Ok(bytes.as_slice()),
                Err(error) => Err(error.as_str()),
            };
            let assessment = app_releases::check(&current, fetched);
            host_cx.enqueue(move |state, cx| {
                let already = state.providers.tcode_update.update_available;
                let status = &mut state.providers.tcode_update;
                status.checking = false;
                status.latest = assessment.latest;
                status.release_url = assessment.release_url;
                status.update_available = assessment.update_available;
                status.check_error = assessment.failure;
                if status.update_available
                    && !already
                    && let Some(version) = &status.latest
                {
                    emit_runtime(
                        cx,
                        RuntimeEvent::Notice(RuntimeNotice::TcodeUpdateAvailable {
                            version: version.clone(),
                        }),
                    );
                }
            });
        });
    }

    pub fn update_providers(&mut self, providers: Vec<ProviderKind>, cx: &mut HostCx) {
        if self.providers.update_run.is_some() {
            return;
        }
        let mut seen = HashSet::new();
        let pending: std::collections::VecDeque<_> = providers
            .into_iter()
            .filter(|provider| seen.insert(*provider))
            .collect();
        if pending.is_empty() {
            return;
        }
        let operation = self.next_operation_id();
        let status = ProviderUpdateRun {
            total: pending.len(),
            completed: 0,
            current: pending.front().copied(),
            failed: Vec::new(),
        };
        emit_runtime(
            cx,
            RuntimeEvent::Toast(RuntimeToast::ProviderUpdateStarted {
                operation,
                run: status.clone(),
            }),
        );
        self.providers.update_run = Some(UpdateRun {
            operation,
            status,
            pending,
            running: None,
        });
        self.start_next_provider_update(cx);
    }

    fn complete_provider_update(&mut self, provider: ProviderKind, ok: bool, cx: &mut HostCx) {
        if let Some(status) = self.providers.provider_versions.get_mut(&provider) {
            status.updating = false;
            if ok {
                status.update_available = false;
            }
        }
        if ok {
            self.relist_models(provider, cx);
        }
        let Some(run) = self.providers.update_run.as_mut() else {
            return;
        };
        run.status.completed += 1;
        if !ok {
            run.status.failed.push(provider);
        }
        self.start_next_provider_update(cx);
    }

    fn start_next_provider_update(&mut self, cx: &mut HostCx) {
        let Some(run) = self.providers.update_run.as_mut() else {
            return;
        };
        let Some(provider) = run.pending.pop_front() else {
            let mut run = self.providers.update_run.take().unwrap();
            run.status.current = None;
            emit_runtime(
                cx,
                RuntimeEvent::Toast(RuntimeToast::ProviderUpdateFinished {
                    operation: run.operation,
                    run: run.status,
                }),
            );
            self.refresh_provider_status(cx);
            self.check_provider_versions(cx);
            return;
        };
        run.status.current = Some(provider);
        emit_runtime(
            cx,
            RuntimeEvent::Toast(RuntimeToast::ProviderUpdateProgress {
                operation: run.operation,
                run: run.status.clone(),
            }),
        );
        let installation = self
            .providers
            .provider_versions
            .get(&provider)
            .and_then(|s| s.installation.clone());
        let Some(command) = installation
            .and_then(|installation| installation.update)
            .filter(|command| !command.requires_terminal)
        else {
            self.complete_provider_update(provider, false, cx);
            return;
        };
        let status = self
            .providers
            .provider_versions
            .entry(provider)
            .or_default();
        status.updating = true;
        status.checking = false;
        status.revision += 1;

        let host_cx = cx.clone();
        let running = cx.spawn_background(async move {
            let ok = command.run().await;
            host_cx.enqueue(move |state, cx| {
                state.complete_provider_update(provider, ok, cx);
            });
        });
        if let Some(run) = self.providers.update_run.as_mut() {
            run.running = Some(running);
        }
    }

    /// Stop the running harness updates: the current one's command and what it
    /// started are killed, the rest are not run, and every harness's version
    /// is read again, since the one stopped may be partly updated.
    pub(crate) fn cancel_provider_update(&mut self, cx: &mut HostCx) {
        let Some(run) = self.providers.update_run.take() else {
            return;
        };
        drop(run.running);
        if let Some(status) = run
            .status
            .current
            .and_then(|provider| self.providers.provider_versions.get_mut(&provider))
        {
            status.updating = false;
            status.revision += 1;
        }
        emit_runtime(
            cx,
            RuntimeEvent::Toast(RuntimeToast::ProviderUpdateCancelled {
                operation: run.operation,
                run: run.status,
            }),
        );
        self.refresh_provider_status(cx);
        self.check_provider_versions(cx);
    }

    /// The installation a session's command menus come from: a native
    /// profile's home, or one ACP agent.
    pub(super) fn commands_cache_key(
        &self,
        provider: ProviderKind,
        profile_id: Option<&str>,
        acp_agent_id: Option<&str>,
    ) -> Option<CommandsCacheKey> {
        let home = match provider {
            ProviderKind::Acp => None,
            ProviderKind::Codex
            | ProviderKind::ClaudeCode
            | ProviderKind::Pi
            | ProviderKind::OpenCode
            | ProviderKind::Cursor
            | ProviderKind::Grok
            | ProviderKind::Antigravity => self
                .settings
                .resolved_profile(
                    profile_id.unwrap_or_else(|| Settings::builtin_profile_id(provider)),
                )
                .and_then(|profile| profile.settings.home_path),
        };
        CommandsCacheKey::new(provider, home, acp_agent_id)
    }

    pub(super) fn cached_provider_commands(
        &self,
        provider: ProviderKind,
        profile_id: Option<&str>,
        acp_agent_id: Option<&str>,
    ) -> Vec<ProviderCommand> {
        self.commands_cache_key(provider, profile_id, acp_agent_id)
            .map(|key| self.store.load_commands(&key))
            .unwrap_or_default()
    }

    pub(super) fn cached_provider_commands_for(&self, meta: &SessionMeta) -> Vec<ProviderCommand> {
        self.cached_provider_commands(
            meta.provider,
            meta.profile_id.as_deref(),
            meta.acp_agent_id.as_deref(),
        )
    }

    pub(super) fn prepare_session_env(
        &self,
        meta: &SessionMeta,
        cx: &HostCx,
    ) -> impl std::future::Future<Output = Result<LaunchEnv, String>> + use<> {
        let native = (meta.provider != ProviderKind::Acp).then(|| {
            self.prepare_profile_env(
                meta.profile_id
                    .as_deref()
                    .unwrap_or_else(|| Settings::builtin_profile_id(meta.provider)),
                cx,
            )
        });
        let acp = (meta.provider == ProviderKind::Acp)
            .then(|| {
                meta.acp_agent_id
                    .as_deref()
                    .map(|id| self.prepare_acp_env(id, cx))
            })
            .flatten();
        async move {
            if let Some(env) = native {
                return env.await;
            }
            match acp {
                Some(env) => env.await,
                None => Ok(LaunchEnv::default()),
            }
        }
    }

    /// The environment installed ACP agent `agent_id` runs with: its own
    /// variables, the saved secrets among them.
    pub(super) fn prepare_acp_env(
        &self,
        agent_id: &str,
        cx: &HostCx,
    ) -> impl std::future::Future<Output = Result<LaunchEnv, String>> + use<> {
        let acp = self.settings.acp_agent(agent_id).map(|agent| {
            let id = Settings::acp_secret_id(&agent.id);
            let names = agent
                .env
                .iter()
                .filter(|var| var.sensitive)
                .map(|var| var.name.clone())
                .collect();
            let writes = self.pending_secret_writes(&id, &names);
            (id, agent.env.clone(), writes)
        });
        let store = self.settings_store.clone();
        let host_cx = cx.clone();
        async move {
            let Some((id, env, writes)) = acp else {
                return Ok(LaunchEnv::default());
            };
            await_secret_writes(writes).await?;
            let secrets = if env.iter().any(|var| var.sensitive) {
                host_cx
                    .unblock(move || store.profile_secrets(&id))
                    .await
                    .map_err(|error| error.to_string())?
            } else {
                Default::default()
            };
            Ok(LaunchEnv {
                env: env_pairs(&env, &secrets),
                home: None,
            })
        }
    }

    // Only credential writes gate a launch; unrelated log batches must not
    // turn an ordinary refresh into a database flush barrier.
    pub(super) fn prepare_profile_env(
        &self,
        profile_id: &str,
        cx: &HostCx,
    ) -> impl std::future::Future<Output = Result<LaunchEnv, String>> + use<> {
        let profile_id = profile_id.to_owned();
        let settings = self.settings.clone();
        let store = self.settings_store.clone();
        let host_cx = cx.clone();
        let profile = settings.resolved_profile(&profile_id);
        let harness_id = profile
            .as_ref()
            .map(|profile| Settings::harness_secret_id(profile.kind));
        let sensitive = |env: &[EnvVar]| -> HashSet<String> {
            env.iter()
                .filter(|var| var.sensitive && !var.name.trim().is_empty())
                .map(|var| var.name.clone())
                .collect()
        };
        let own = profile
            .as_ref()
            .map(|profile| sensitive(&profile.settings.env))
            .unwrap_or_default();
        let shared = profile
            .as_ref()
            .map(|profile| sensitive(&profile.shared_env))
            .unwrap_or_default();
        let writes: Vec<_> = self
            .pending_secret_writes(&profile_id, &own)
            .into_iter()
            .chain(
                harness_id
                    .as_deref()
                    .map(|id| self.pending_secret_writes(id, &shared))
                    .unwrap_or_default(),
            )
            .collect();
        async move {
            await_secret_writes(writes).await?;
            if own.is_empty() && shared.is_empty() {
                return Ok(launch_env_for_profile(
                    &settings,
                    &profile_id,
                    Default::default(),
                    Default::default(),
                ));
            }
            host_cx
                .unblock(move || {
                    let read = |id: &str, names: &HashSet<String>| {
                        if names.is_empty() {
                            return Ok(Default::default());
                        }
                        store.profile_secrets(id).map_err(|error| error.to_string())
                    };
                    let secrets = read(&profile_id, &own)?;
                    let shared_secrets = match &harness_id {
                        Some(id) => read(id, &shared)?,
                        None => Default::default(),
                    };
                    Ok(launch_env_for_profile(
                        &settings,
                        &profile_id,
                        shared_secrets,
                        secrets,
                    ))
                })
                .await
        }
    }

    /// The secret writes still landing for `id` among `names`.
    fn pending_secret_writes(
        &self,
        id: &str,
        names: &HashSet<String>,
    ) -> Vec<Arc<smol::lock::Mutex<SecretWrite>>> {
        self.providers
            .secret_writes
            .get(id)
            .into_iter()
            .flat_map(|writes| writes.iter())
            .filter(|(name, _)| names.contains(*name))
            .map(|(_, write)| write.clone())
            .collect()
    }

    pub(super) fn profile_models(&self, profile: &ResolvedProfile) -> Vec<ModelSpec> {
        let mut models = if profile.uses_native_model_catalog() {
            self.models_for(profile.kind).to_vec()
        } else {
            Vec::new()
        };
        for id in &profile.settings.custom_models {
            if !models.iter().any(|model| &model.id == id) {
                models.push(ModelSpec {
                    id: id.clone(),
                    display_name: id.clone(),
                    is_default: false,
                    options: Vec::new(),
                });
            }
        }
        models
    }

    /// The cached model catalog for `provider` (empty when never fetched).
    pub(crate) fn models_for(&self, provider: ProviderKind) -> &[ModelSpec] {
        self.providers
            .model_catalogs
            .get(&provider)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn set_sidebar_collapsed(&mut self, collapsed: bool, cx: &mut HostCx) {
        // Persist so the choice survives a restart (save errors are cosmetic).
        self.settings.sidebar_collapsed = collapsed;
        self.persist_settings(cx);
    }
}

/// The reasoning-effort selection value, if any.
pub(super) fn effort_selection(selections: &[OptionSelection]) -> Option<String> {
    selections
        .iter()
        .find(|s| s.id == agent::EFFORT_OPTION_ID)
        .and_then(|s| s.value.as_str().map(str::to_string))
}

/// Selections sorted by id for order-independent comparison, optionally dropping
/// the reasoning-effort entry (which, for per-turn providers, never forces a
/// restart).
pub(super) fn normalized_selections(
    selections: &[OptionSelection],
    ignore_effort: bool,
) -> Vec<(String, serde_json::Value)> {
    let mut out: Vec<(String, serde_json::Value)> = selections
        .iter()
        .filter(|s| !(ignore_effort && s.id == agent::EFFORT_OPTION_ID))
        .map(|s| (s.id.clone(), s.value.clone()))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// What a new endpoint profile is made of.
pub struct NewEndpointProfile<'a> {
    pub name: &'a str,
    pub base_url: &'a str,
    pub model: Option<&'a str>,
    pub api_key: &'a str,
}

/// Variables as saved: trimmed names, without a row that has none.
pub(super) fn named(env: Vec<EnvVar>) -> Vec<EnvVar> {
    env.into_iter()
        .map(|var| EnvVar {
            name: var.name.trim().to_owned(),
            ..var
        })
        .filter(|var| !var.name.is_empty())
        .collect()
}

/// Wait for credential writes a launch reads to land.
async fn await_secret_writes(
    writes: Vec<Arc<smol::lock::Mutex<SecretWrite>>>,
) -> Result<(), String> {
    for write in writes {
        let mut write = write.lock().await;
        if write.result.is_none() {
            write.result = Some(write.completion.recv().await.unwrap_or_else(|_| {
                Err(
                    "the session store writer stopped before saving provider credentials"
                        .to_owned(),
                )
            }));
        }
        write
            .result
            .as_ref()
            .expect("completed secret write")
            .clone()?;
    }
    Ok(())
}

/// A profile's launch environment: its harness's shared variables, then its
/// own, whose values win.
impl AppState {
    /// The MCP servers `profile_id`'s harness is configured with in its own
    /// files, as a host task: the read happens off the state.
    pub(crate) fn native_mcp_servers(
        &self,
        profile_id: String,
        cx: &HostCx,
    ) -> crate::host::HostTask<Result<Vec<agent::NativeMcpServer>, String>> {
        let settings = self.settings.clone();
        let secrets = self.settings_store.clone();
        cx.unblock(move || {
            let profile = settings
                .resolved_profile(&profile_id)
                .ok_or("unknown profile")?;
            let provider = profile.kind;
            let binary_path = profile.settings.binary_path;
            let unreadable = |error: std::io::Error| error.to_string();
            let launch_env = launch_env_for_profile(
                &settings,
                &profile_id,
                secrets
                    .profile_secrets(&Settings::harness_secret_id(provider))
                    .map_err(unreadable)?,
                secrets.profile_secrets(&profile_id).map_err(unreadable)?,
            );
            agent::native_mcp::servers(provider, binary_path, &launch_env)
                .unwrap_or_else(|| Err("no MCP configuration to read".to_owned()))
        })
    }
}

pub(super) fn launch_env_for_profile(
    settings: &Settings,
    profile_id: &str,
    shared_secrets: std::collections::BTreeMap<String, String>,
    secrets: std::collections::BTreeMap<String, String>,
) -> LaunchEnv {
    let Some(profile) = settings.resolved_profile(profile_id) else {
        return LaunchEnv::default();
    };
    let mut env = env_pairs(&profile.shared_env, &shared_secrets);
    env.extend(env_pairs(&profile.settings.env, &secrets));
    LaunchEnv {
        env,
        home: profile.settings.home_path.clone(),
    }
}

/// Variables as `KEY=VALUE` pairs. Sensitive rows keep their value only in
/// secrets.json; a row whose secret was never saved contributes nothing.
pub(super) fn env_pairs(
    env: &[EnvVar],
    secrets: &std::collections::BTreeMap<String, String>,
) -> Vec<(String, String)> {
    env.iter()
        .filter(|var| !var.name.trim().is_empty())
        .filter_map(|var| {
            let value = if var.sensitive {
                secrets.get(&var.name).cloned()?
            } else {
                var.value.clone()
            };
            Some((var.name.trim().to_string(), value))
        })
        .collect()
}

/// An endpoint profile signed out is one without its API key: the CLI's own
/// advice to sign in does not apply to it.
fn endpoint_profile_snapshot(
    profile: &ResolvedProfile,
    snapshot: ProviderSnapshot,
) -> ProviderSnapshot {
    let signed_out = snapshot.auth.as_ref().is_some_and(|auth| {
        auth.status == tcode_core::provider_status::AuthStatus::Unauthenticated
    });
    if signed_out && profile.is_endpoint_profile() {
        return ProviderSnapshot {
            diagnostic: Some(ProviderProbeDiagnostic::MissingApiKey),
            message: None,
            ..snapshot
        };
    }
    snapshot
}

/// The names of the secrets saved for every profile, harness and ACP agent
/// whose variables still name them.
pub(super) fn provider_secret_names(
    settings: &Settings,
    settings_store: &SettingsStore,
) -> std::io::Result<HashMap<String, HashSet<String>>> {
    let names = |id: String, env: &[EnvVar]| {
        let saved = settings_store.profile_secrets(&id)?;
        let names = env
            .iter()
            .filter(|var| var.sensitive && saved.contains_key(&var.name))
            .map(|var| var.name.clone())
            .collect();
        Ok((id, names))
    };
    let profiles = ProviderKind::NATIVE
        .into_iter()
        .flat_map(|kind| settings.profiles_for_kind(kind))
        .map(|profile| names(profile.id, &profile.settings.env));
    let harnesses = ProviderKind::NATIVE.into_iter().map(|kind| {
        names(
            Settings::harness_secret_id(kind),
            &settings.provider(kind).shared_env,
        )
    });
    let agents = settings
        .acp_agents
        .values()
        .map(|agent| names(Settings::acp_secret_id(&agent.id), &agent.env));
    profiles.chain(harnesses).chain(agents).collect()
}

/// Whether tcode's computer-use server is offered to a session of `provider`.
/// A harness with its own computer use keeps it; tcode's is not added beside it.
pub(super) fn computer_use_attaches(provider: ProviderKind, settings: &Settings) -> bool {
    settings.computer_use.enabled && !provider.caps().native_computer_use
}

/// The in-process MCP servers a session was registered with; each attaches only where the
/// session's provider and settings take it.
#[derive(Default)]
pub(super) struct McpServers {
    pub(super) preview: Option<agent::McpRegistration>,
    pub(super) computer_use: Option<agent::McpRegistration>,
    pub(super) control: Option<agent::McpRegistration>,
    pub(super) visualize: Option<agent::McpRegistration>,
}

pub(super) fn session_options(
    meta: &SessionMeta,
    settings: &Settings,
    launch_env: LaunchEnv,
    servers: McpServers,
) -> Result<SessionOptions, String> {
    let provider_settings = provider_execution::resolve_selection(
        settings,
        meta.provider,
        meta.profile_id.as_deref(),
        meta.acp_agent_id.as_deref(),
    )
    .map_err(|error| error.message)?
    .settings;
    // For an ACP session, which agent to launch (and how) comes from the
    // installed-agent list, keyed by the id the session was created with.
    let acp_agent: Option<InstalledAgent> = meta
        .acp_agent_id
        .as_deref()
        .and_then(|id| settings.acp_agent(id))
        .cloned();
    // Native providers that expose "Launch arguments" use their profile;
    // an ACP agent carries its own from the installed-agent card.
    let extra_args = if meta.provider.caps().launch_args {
        match meta.provider {
            ProviderKind::ClaudeCode
            | ProviderKind::OpenCode
            | ProviderKind::Cursor
            | ProviderKind::Grok
            | ProviderKind::Antigravity => provider_settings.extra_args(),
            ProviderKind::Pi => provider_settings.extra_args().map(|mut extra_args| {
                if provider_settings.pi.trust_project_extensions {
                    extra_args.push("--approve".into());
                }
                extra_args
            }),
            ProviderKind::Acp => acp_agent
                .as_ref()
                .map_or(Ok(Vec::new()), InstalledAgent::extra_args),
            ProviderKind::Codex => Ok(Vec::new()),
        }
        .map_err(|error| format!("Launch arguments: {error}"))?
    } else {
        Vec::new()
    };
    Ok(SessionOptions {
        cwd: meta.cwd.clone(),
        model: meta.model.clone(),
        resume: meta.resume_cursor.clone(),
        fork: meta.pending_fork.clone(),
        binary_path: provider_settings.binary_path.clone(),
        option_selections: meta.option_selections.clone(),
        mcp_servers: [
            meta.provider
                .caps()
                .mcp_servers
                .then_some(servers.preview)
                .flatten(),
            computer_use_attaches(meta.provider, settings)
                .then_some(servers.computer_use)
                .flatten(),
            meta.provider
                .caps()
                .mcp_servers
                .then_some(servers.control)
                .flatten(),
            meta.provider
                .caps()
                .mcp_servers
                .then_some(servers.visualize)
                .flatten(),
        ]
        .into_iter()
        .flatten()
        .collect(),
        launch_env,
        extra_args,
        acp: acp_agent.map(|agent| agent::AcpAgent {
            id: agent.id.clone(),
            name: agent.name.clone(),
            launch: agent.launch.clone(),
        }),
        instructions: None,
        worktrees: meta
            .worktree
            .as_ref()
            .map(|_| meta.cwd.clone())
            .into_iter()
            .chain(meta.other_worktrees.iter().map(|owned| owned.path.clone()))
            .collect(),
        write_journal: None,
        processes: Default::default(),
        clock: Default::default(),
    })
}

/// Claude Code before 2.1.144 keeps the OAuth sign-in in one macOS Keychain
/// item shared by every config directory, so signing in one account profile
/// replaces the others' sign-in.
fn claude_shares_credentials(version: Option<&str>, account_profiles: usize) -> bool {
    account_profiles >= 2
        && version
            .and_then(provider_updates::parse_version)
            .is_some_and(|version| version < (2, 1, 144))
}

#[cfg(test)]
mod provider_lifecycle_tests {
    use super::*;

    #[test]
    fn failed_usage_fetch_keeps_the_last_windows_and_their_time() {
        let mut catalog = ProviderCatalog::new(HashMap::new(), HashMap::new(), Ok(HashMap::new()));
        let windows = tcode_core::usage::ProviderUsage {
            fetched_at: 1_700_000_000,
            plan: Some("max".into()),
            windows: vec![tcode_core::usage::UsageWindow {
                kind: tcode_core::usage::UsageWindowKind::FiveHour,
                scope: None,
                used_percent: 42.,
                resets_at: Some(1_800_000_000),
            }],
            error: None,
        };
        catalog.complete_usage("claude".into(), 0, Some(windows.clone()));
        catalog.complete_usage(
            "claude".into(),
            0,
            Some(tcode_core::usage::ProviderUsage {
                fetched_at: 1_700_000_500,
                error: Some("temporarily unreachable".into()),
                ..Default::default()
            }),
        );
        assert_eq!(
            catalog.provider_usage["claude"],
            tcode_core::usage::ProviderUsage {
                error: Some("temporarily unreachable".into()),
                ..windows.clone()
            }
        );
        catalog.complete_usage(
            "claude".into(),
            0,
            Some(tcode_core::usage::ProviderUsage {
                fetched_at: 1_700_001_000,
                ..windows.clone()
            }),
        );
        assert_eq!(catalog.provider_usage["claude"].error, None);
        assert_eq!(catalog.provider_usage["claude"].fetched_at, 1_700_001_000);
    }
}
