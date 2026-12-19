use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentChoice {
    pub profile_id: String,
    pub provider: agent::ProviderKind,
    pub name: String,
    pub models: Vec<(String, String)>,
    pub acp_agents: Vec<(String, String)>,
}

impl AgentChoice {
    pub(crate) fn whole_grant(&self) -> tcode_protocol::AgentGrant {
        tcode_protocol::AgentGrant {
            profile_id: self.profile_id.clone(),
            models: tcode_protocol::ModelGrant::Every,
            acp_agents: self.acp_agents.iter().map(|(id, _)| id.clone()).collect(),
        }
    }
}

impl WorkspaceStore {
    pub(crate) fn agent_choices(&self) -> Vec<AgentChoice> {
        let settings = self.settings_ref();
        let mut choices: Vec<AgentChoice> = self
            .enabled_profiles()
            .into_iter()
            .map(|profile| AgentChoice {
                provider: profile.kind,
                name: settings.profile_display_name(&profile.id),
                models: self
                    .profile_catalog(&profile.id)
                    .into_iter()
                    .map(|model| (model.id, model.display_name))
                    .collect(),
                acp_agents: Vec::new(),
                profile_id: profile.id,
            })
            .collect();
        let acp = self.settings_installed_acp_agents();
        if !acp.is_empty() {
            choices.push(AgentChoice {
                profile_id: tcode_core::settings::Settings::builtin_profile_id(
                    agent::ProviderKind::Acp,
                )
                .to_owned(),
                provider: agent::ProviderKind::Acp,
                name: crate::tr_s!("space_policy.acp_agents"),
                models: Vec::new(),
                acp_agents: acp
                    .into_iter()
                    .map(|agent| (agent.id, agent.name))
                    .collect(),
            });
        }
        choices
    }

    pub fn all_provider_profiles(&self) -> Vec<ResolvedProfile> {
        if !self.scope.is_full() {
            return self
                .scoped_providers
                .iter()
                .map(|choice| ResolvedProfile {
                    id: choice.profile_id.clone().unwrap_or_else(|| {
                        tcode_core::settings::provider_key(choice.provider).to_owned()
                    }),
                    kind: choice.provider,
                    settings: ProviderSettings {
                        enabled: true,
                        ..Default::default()
                    },
                    shared_env: Vec::new(),
                })
                .collect();
        }
        agent::ProviderKind::NATIVE
            .into_iter()
            .flat_map(|kind| self.settings_replica.profiles_for_kind(kind))
            .collect()
    }

    pub fn enabled_profiles(&self) -> Vec<ResolvedProfile> {
        self.all_provider_profiles()
            .into_iter()
            .filter(|profile| profile.settings.enabled)
            .collect()
    }

    pub(super) fn scoped_choice(&self, profile_id: &str) -> Option<&ScopedProviderChoice> {
        self.scoped_providers.iter().find(|choice| {
            choice
                .profile_id
                .as_deref()
                .unwrap_or(tcode_core::settings::provider_key(choice.provider))
                == profile_id
        })
    }

    pub fn profile_catalog(&self, profile_id: &str) -> Vec<agent::ModelSpec> {
        if !self.scope.is_full() {
            return self
                .scoped_choice(profile_id)
                .map(|choice| choice.models.clone())
                .unwrap_or_default();
        }
        self.settings_replica
            .resolved_profile(profile_id)
            .filter(ResolvedProfile::uses_native_model_catalog)
            .map(|profile| self.provider_model_catalog(profile.kind))
            .unwrap_or_default()
    }

    pub fn settings_installed_acp_agents(&self) -> Vec<tcode_core::acp::InstalledAcpAgent> {
        self.settings_replica
            .installed_acp_agents()
            .into_iter()
            .cloned()
            .collect()
    }

    pub fn providers_checked_at(&self) -> Option<u64> {
        self.providers_replica.providers_checked_at
    }

    pub fn providers_checking(&self) -> bool {
        self.providers_replica.providers_checking
    }

    pub fn provider_usage(&self, profile_id: &str) -> Option<tcode_core::usage::ProviderUsage> {
        self.providers_replica
            .provider_usage
            .get(profile_id)
            .cloned()
    }

    pub fn usage_checking(&self, profile_id: &str) -> bool {
        self.providers_replica.usage_checking.contains(profile_id)
    }

    pub fn provider_profile_kind(&self, profile_id: &str) -> Option<agent::ProviderKind> {
        if let Some(choice) = self.scoped_choice(profile_id) {
            return Some(choice.provider);
        }
        self.settings_replica
            .resolved_profile(profile_id)
            .map(|profile| profile.kind)
    }

    pub fn provider_profile_settings(&self, profile_id: &str) -> ProviderSettings {
        self.settings_replica
            .resolved_profile(profile_id)
            .map(|profile| profile.settings)
            .unwrap_or_default()
    }

    pub(crate) fn profile_settings_with_edits_under_way(
        &self,
        profile_id: &str,
    ) -> ProviderSettings {
        let mut settings = self.provider_profile_settings(profile_id);
        for (edited, patch) in self.host.profile_edits_under_way() {
            if edited != profile_id {
                continue;
            }
            match patch {
                ProfileSettingsPatch::SetEnv(env) => settings.env = env,
                ProfileSettingsPatch::SetCustomModels(models) => settings.custom_models = models,
                ProfileSettingsPatch::SetHiddenModels(models) => settings.hidden_models = models,
                _ => {}
            }
        }
        settings
    }

    pub fn provider_model_catalog(&self, provider: agent::ProviderKind) -> Vec<agent::ModelSpec> {
        self.providers_replica
            .model_catalogs
            .get(&provider)
            .cloned()
            .unwrap_or_default()
    }

    pub fn thread_models(
        &self,
        provider: agent::ProviderKind,
        acp_agent_id: Option<&str>,
    ) -> &[agent::ModelSpec] {
        self.providers_replica.thread_models(provider, acp_agent_id)
    }

    pub(crate) fn acp_models(&self, id: &str) -> &[agent::ModelSpec] {
        self.providers_replica
            .acp_models
            .get(id)
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn models_error(&self, provider: agent::ProviderKind) -> Option<&str> {
        self.providers_replica
            .model_errors
            .get(&provider)
            .map(String::as_str)
    }

    pub(crate) fn models_loading(&self, provider: agent::ProviderKind) -> bool {
        self.providers_replica.models_loading.get(&provider) == Some(&true)
            && self
                .providers_replica
                .model_catalogs
                .get(&provider)
                .is_none_or(Vec::is_empty)
    }

    pub fn picker_models_for_profile(&self, profile_id: &str) -> Vec<ResolvedModel> {
        picker_models(
            &self.profile_catalog(profile_id),
            &self.provider_profile_settings(profile_id),
            &self.favorite_ids(profile_id),
        )
    }

    pub(crate) fn host_takes_model_switches(&self) -> bool {
        !self.is_remote()
            || self
                .current_host
                .as_ref()
                .and_then(|live| live.snapshot().version)
                .is_some_and(|version| version.takes_model_switches())
    }

    pub fn acp_dialog_models(&self, agent_id: &str) -> Vec<ResolvedModel> {
        let Some(agent) = self.settings_replica.acp_agent(agent_id) else {
            return Vec::new();
        };
        resolve_models(
            self.acp_models(agent_id),
            &ProviderSettings {
                hidden_models: agent.hidden_models.clone(),
                ..Default::default()
            },
            &self.acp_favorite_ids(agent_id),
        )
    }

    pub fn picker_models_for_acp(&self, agent_id: &str) -> Vec<ResolvedModel> {
        self.acp_dialog_models(agent_id)
            .into_iter()
            .filter(|model| !model.hidden)
            .collect()
    }

    pub(super) fn favorite_ids(&self, profile_id: &str) -> Vec<String> {
        self.provider_profile_kind(profile_id)
            .map(|kind| self.settings_replica.favorite_ids(kind, profile_id))
            .unwrap_or_default()
    }

    pub(super) fn acp_favorite_ids(&self, agent_id: &str) -> Vec<String> {
        self.settings_replica.acp_favorite_ids(agent_id)
    }

    pub fn provider_profile_display_name(&self, profile_id: &str) -> String {
        if let Some(choice) = self.scoped_choice(profile_id) {
            return choice.name.clone();
        }
        let email = self
            .provider_profile_snapshot(profile_id)
            .as_ref()
            .and_then(crate::provider_status::signed_in_account)
            .and_then(|auth| auth.email.clone());
        self.settings_replica
            .profile_display_name_as(profile_id, email.as_deref())
    }

    pub fn provider_profile_short_name(&self, profile_id: &str) -> String {
        if self.scoped_choice(profile_id).is_some() {
            return self.provider_profile_display_name(profile_id);
        }
        let email = self
            .provider_profile_snapshot(profile_id)
            .as_ref()
            .and_then(crate::provider_status::signed_in_account)
            .and_then(|auth| auth.email.clone());
        self.settings_replica
            .profile_qualifier_as(profile_id, email.as_deref())
            .unwrap_or_else(|| self.provider_profile_display_name(profile_id))
    }

    pub fn harness_descriptions(&self) -> &[tcode_protocol::HarnessDescription] {
        &self.providers_replica.harnesses
    }

    pub fn provider_profile_own_settings(&self, profile_id: &str) -> Option<ProviderSettings> {
        self.settings_replica
            .profiles
            .get(profile_id)
            .map(|profile| profile.settings.clone())
    }

    pub fn threads_using_profile(&self, profile_id: &str) -> usize {
        self.index_replica
            .0
            .iter()
            .filter(|meta| meta.profile_id.as_deref() == Some(profile_id))
            .count()
    }

    pub fn provider_profile_supports_account_login(&self, profile_id: &str) -> bool {
        self.settings_replica
            .resolved_profile(profile_id)
            .is_some_and(|profile| profile.supports_account_login())
    }

    pub fn provider_profile_snapshot(&self, profile_id: &str) -> Option<ProviderSnapshot> {
        self.providers_replica
            .provider_snapshots
            .get(profile_id)
            .cloned()
    }

    pub fn provider_version_status(
        &self,
        provider: agent::ProviderKind,
    ) -> Option<ProviderVersionStatus> {
        self.providers_replica
            .provider_versions
            .get(&provider)
            .cloned()
    }

    pub fn provider_update_run(&self) -> Option<tcode_protocol::ProviderUpdateRun> {
        self.providers_replica.update_run.clone()
    }

    pub fn automatic_provider_updates(&self) -> Vec<agent::ProviderKind> {
        agent::ProviderKind::NATIVE
            .into_iter()
            .filter(|provider| {
                self.providers_replica
                    .provider_versions
                    .get(provider)
                    .is_some_and(|status| {
                        status.update_available
                            && status.update_command.is_some()
                            && !status.update_requires_terminal
                    })
            })
            .collect()
    }

    pub fn tcode_update_status(&self) -> tcode_protocol::TcodeUpdateStatus {
        self.providers_replica.tcode_update.clone()
    }

    #[cfg(any(feature = "remote-hosting", target_family = "wasm"))]
    pub(crate) fn update_machine(
        &self,
        machine: Option<&str>,
        request: tcode_protocol::UpdateRequest,
        cx: &mut App,
    ) -> Task<Result<tcode_protocol::UpdateReply, String>> {
        extract_query!(
            self,
            match machine {
                Some(machine) => Query::UpdateMachine {
                    machine: machine.to_owned(),
                    request,
                },
                None => Query::UpdateTo(request),
            },
            QueryResponse::Update(reply) => reply,
            "update",
            cx
        )
    }

    pub fn provider_profile_color(&self, profile_id: &str) -> u32 {
        self.settings_replica.provider_color(profile_id)
    }

    pub fn model_problems(&self, provider: agent::ProviderKind) -> &[String] {
        self.providers_replica
            .model_problems
            .get(&provider)
            .map_or(&[], Vec::as_slice)
    }

    pub fn login_shell_unread(&self) -> Option<&str> {
        self.providers_replica.login_shell_unread.as_deref()
    }

    pub fn provider_secrets_unreadable(&self) -> Option<&str> {
        self.providers_replica.secrets_unreadable.as_deref()
    }

    pub fn provider_profile_stored_secret_names(&self, profile_id: &str) -> HashSet<String> {
        self.providers_replica
            .secret_names
            .get(profile_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn provider_dialog_models(
        &self,
        profile_id: &str,
        custom_models: &[String],
        hidden_models: &[String],
    ) -> Vec<ResolvedModel> {
        let mut settings = self.provider_profile_settings(profile_id);
        settings.custom_models = custom_models.to_vec();
        settings.hidden_models = hidden_models.to_vec();
        resolve_models(
            &self.profile_catalog(profile_id),
            &settings,
            &self.favorite_ids(profile_id),
        )
    }

    pub fn installed_acp_agent(
        &self,
        agent_id: &str,
    ) -> Option<tcode_core::acp::InstalledAcpAgent> {
        self.settings_replica.acp_agent(agent_id).cloned()
    }

    pub fn acp_marketplace_items(&self) -> Vec<AcpMarketplaceItem> {
        self.providers_replica.acp_marketplace_items.clone()
    }

    pub fn provider_plugin_catalog(
        &self,
        profile_id: &str,
        cwd: Option<&std::path::Path>,
    ) -> Option<&tcode_protocol::ProviderPluginCatalog> {
        self.providers_replica.plugins.iter().find(|catalog| {
            catalog.profile_id == profile_id && catalog.context_cwd.as_deref() == cwd
        })
    }

    pub fn provider_plugin_catalogs(&self) -> &[tcode_protocol::ProviderPluginCatalog] {
        &self.providers_replica.plugins
    }

    pub fn acp_registry_error(&self) -> Option<String> {
        self.providers_replica.acp_registry_error.clone()
    }

    pub fn acp_registry_loaded(&self) -> bool {
        self.providers_replica.acp_registry_loaded
    }

    pub fn acp_installing(&self, agent_id: &str) -> bool {
        self.providers_replica.acp_installing.contains(agent_id)
    }
}
