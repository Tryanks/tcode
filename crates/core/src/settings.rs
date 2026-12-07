use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use agent::ProviderKind;
use serde::{Deserialize, Serialize};

use crate::acp::InstalledAcpAgent;
pub use crate::provider_colors::{PROVIDER_COLOR_PALETTE, builtin_provider_color};
use crate::pull_request::HostKind;
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceControlSettings {
    #[serde(default)]
    pub hosts: BTreeMap<String, HostSettings>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub status: BTreeMap<String, HostStatus>,
}

impl SourceControlSettings {
    pub fn kind(&self, host: &str) -> Option<HostKind> {
        HostKind::of(
            self.hosts
                .get(host)
                .map(|choice| choice.kind)
                .or_else(|| self.status.get(host).map(|status| status.kind)),
            host,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSettings {
    pub kind: HostKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub account: Option<String>,
}

impl HostSettings {
    pub fn new(kind: HostKind) -> Self {
        Self {
            kind,
            enabled: true,
            account: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyGitHubSettings {
    #[serde(default)]
    pub hosts: BTreeMap<String, LegacyGitHubHost>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyGitHubHost {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CredentialSource {
    Saved,
    SavedBasic { email: String },
    SavedBearer,
    Env { name: String },
    Cli { tool: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostProblem {
    NoCredential {
        tools_missing: Vec<String>,
    },
    NotSignedIn {
        tool: String,
        command: Option<String>,
    },
    Unverified,
    Rejected {
        status: u16,
        at: u64,
    },
    CredentialsUnreadable {
        error: String,
    },
    CliFailed {
        tool: String,
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostAccount {
    pub login: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TokenCheck {
    Accepted { account: Option<HostAccount> },
    Rejected { status: u16 },
    MissingScopes { scopes: Vec<String> },
    Unreachable { status: Option<u16> },
    Unreadable { status: u16, error: String },
    Unconfirmed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostStatus {
    pub kind: HostKind,
    pub added: bool,
    pub token_set: bool,
    pub source: Option<CredentialSource>,
    pub accounts: Vec<String>,
    pub env_overrides_account: bool,
    pub order: Vec<CredentialSource>,
    pub problem: Option<HostProblem>,
    pub token_url: Option<String>,
    pub access_token_url: Option<String>,
    pub token_scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
    #[default]
    System,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSort {
    #[default]
    RecentActivity,
    NameAsc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarLayout {
    #[default]
    Flat,
    Grouped,
}

impl ProjectSort {
    pub fn next(self) -> Self {
        match self {
            ProjectSort::RecentActivity => ProjectSort::NameAsc,
            ProjectSort::NameAsc => ProjectSort::RecentActivity,
        }
    }
}

pub fn provider_key(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Codex => "codex",
        ProviderKind::ClaudeCode => "claude",
        ProviderKind::Pi => "pi",
        ProviderKind::OpenCode => "opencode",
        ProviderKind::Cursor => "cursor",
        ProviderKind::Grok => "grok",
        ProviderKind::Antigravity => "antigravity",
        ProviderKind::Acp => "acp",
    }
}

pub fn acp_color_key(agent_id: &str) -> String {
    format!("acp:{agent_id}")
}

pub fn provider_label(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Acp => "ACP",
        provider => provider.display_name(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(default)]
    pub sensitive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<EnvVar>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_env: Vec<EnvVar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_args: Option<String>,
    #[serde(flatten)]
    pub pi: PiProviderSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_permission: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_models: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_models: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ProfileSettingsPatch {
    SetEnabled { enabled: bool },
    SetHarnessEnabled { enabled: bool },
    SetDisplayName(Option<String>),
    SetAccentColor(Option<String>),
    SetEnv(Vec<EnvVar>),
    SetSharedEnv(Vec<EnvVar>),
    SetBinaryPath(Option<PathBuf>),
    SetHomePath(Option<PathBuf>),
    SetLaunchArgs(Option<String>),
    SetToggle { id: String, enabled: bool },
    SetDefaultPermission(Option<String>),
    SetCustomModels(Vec<String>),
    SetHiddenModels(Vec<String>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PiProviderSettings {
    #[serde(default, rename = "pi_trust_project_extensions")]
    pub trust_project_extensions: bool,
}

fn default_true() -> bool {
    true
}

impl Default for ProviderSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            display_name: None,
            accent_color: None,
            env: Vec::new(),
            shared_env: Vec::new(),
            binary_path: None,
            home_path: None,
            launch_args: None,
            pi: PiProviderSettings::default(),
            default_permission: None,
            custom_models: Vec::new(),
            hidden_models: Vec::new(),
        }
    }
}

impl ProviderSettings {
    pub fn accent_rgb(&self) -> Option<u32> {
        let hex = self.accent_color.as_deref()?.trim().trim_start_matches('#');
        (hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit()))
            .then(|| u32::from_str_radix(hex, 16).ok())
            .flatten()
    }

    pub fn toggle(&self, id: &str) -> bool {
        match id {
            agent::harness::TRUST_PROJECT_EXTENSIONS => self.pi.trust_project_extensions,
            _ => false,
        }
    }

    pub fn set_toggle(&mut self, id: &str, enabled: bool) {
        if id == agent::harness::TRUST_PROJECT_EXTENSIONS {
            self.pi.trust_project_extensions = enabled;
        }
    }

    pub fn extra_args(&self) -> Result<Vec<String>, String> {
        self.launch_args
            .as_deref()
            .map_or(Ok(Vec::new()), split_args)
    }
}

pub fn split_args(text: &str) -> Result<Vec<String>, String> {
    shell_words::split(text).map_err(|error| error.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProfile {
    pub kind: ProviderKind,
    #[serde(flatten)]
    pub settings: ProviderSettings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProfile {
    pub id: String,
    pub kind: ProviderKind,
    pub settings: ProviderSettings,
    pub shared_env: Vec<EnvVar>,
}

impl ResolvedProfile {
    pub fn uses_native_model_catalog(&self) -> bool {
        Settings::is_builtin_profile_id(&self.id) || self.supports_account_usage()
    }

    pub fn supports_account_login(&self) -> bool {
        self.kind.caps().account_login && self.supports_account_usage()
    }

    pub fn supports_account_usage(&self) -> bool {
        let Some(endpoint) = self.kind.harness().endpoint else {
            return false;
        };
        let env: Vec<&EnvVar> = self.shared_env.iter().chain(&self.settings.env).collect();
        !env.iter().enumerate().any(|(index, var)| {
            if env[index + 1..].iter().any(|later| later.name == var.name) {
                return false;
            }
            let configured = var.sensitive || !var.value.trim().is_empty();
            configured
                && (endpoint.key_envs.contains(&var.name.as_str())
                    || (endpoint.backend_switches.contains(&var.name.as_str())
                        && var.value != "0"
                        && var.value != "false")
                    || (!endpoint.base_url_env.is_empty()
                        && var.name == endpoint.base_url_env
                        && (var.sensitive
                            || var.value.trim().trim_end_matches('/').to_ascii_lowercase()
                                != endpoint.native_base_url)))
        })
    }

    pub fn is_endpoint_profile(&self) -> bool {
        let Some(endpoint) = self.kind.harness().endpoint else {
            return false;
        };
        !Settings::is_builtin_profile_id(&self.id)
            && self.settings.env.iter().any(|var| {
                (!endpoint.base_url_env.is_empty() && var.name == endpoint.base_url_env)
                    || endpoint.key_envs.contains(&var.name.as_str())
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChildApprovalMode {
    Orchestrator,
    AlwaysAllow,
    Manual,
    #[default]
    Auto,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubagentSettings {
    pub child_approval: ChildApprovalMode,
    pub child_worktrees: bool,
}

impl SubagentSettings {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FavoriteModel {
    Row {
        provider: ProviderKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        acp_agent_id: Option<String>,
        model: String,
    },
    Id(String),
}

impl FavoriteModel {
    fn id_on(
        &self,
        provider: ProviderKind,
        profile_id: Option<&str>,
        acp_agent_id: Option<&str>,
    ) -> Option<&str> {
        match self {
            Self::Row {
                provider: starred_provider,
                profile_id: starred_profile,
                acp_agent_id: starred_acp_agent,
                model,
            } => (*starred_provider == provider
                && starred_profile.as_deref() == profile_id
                && starred_acp_agent.as_deref() == acp_agent_id)
                .then_some(model),
            Self::Id(id) => Some(id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleGenerationSettings {
    pub provider: ProviderKind,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageMode {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub image_mode: ImageMode,
    #[serde(default = "default_true")]
    pub allow_input: bool,
    #[serde(default = "default_true")]
    pub show_agent_cursor: bool,
}

impl Default for ComputerUseSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            image_mode: ImageMode::default(),
            allow_input: true,
            show_agent_cursor: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_url: Option<String>,
    #[serde(default = "default_true")]
    pub allow_evaluate: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum SettingsPatch {
    SourceControlHost {
        host: String,
        kind: HostKind,
        enabled: Option<bool>,
        account: Option<Option<String>>,
    },
    RemoveSourceControlHost {
        host: String,
    },
    Language(Option<String>),
    ThemeMode(ThemeMode),
    WordWrapDiffs(bool),
    SkipDeleteConfirmation(bool),
    LiveCommandPanelDisabled(bool),
    ProviderUpdateChecksDisabled(bool),
    InactiveFrameThrottleDisabled(bool),
    ScrollToLatestOnSend(bool),
    ShortenLongCommands(bool),
    ResumeOnLimitReset(bool),
    BackgroundCommandsOnSteer(bool),
    AutoSettleAfterDays(Option<f64>),
    AutoSettleOnMerge(bool),
    ProjectSettlement {
        project_id: String,
        value: Option<ProjectSettlementSettings>,
    },
    ProjectMergeMethod {
        project_id: String,
        method: crate::pull_request::PullRequestMergeMethod,
    },
    RemoveAgentCreditsOnMerge(bool),
    OrchestrateChildApproval(ChildApprovalMode),
    OrchestrateChildWorktrees(bool),
    ComputerUseEnabled(bool),
    ComputerUseImageMode(ImageMode),
    ComputerUseAllowInput(bool),
    ComputerUseShowAgentCursor(bool),
    BrowserEnabled(bool),
    BrowserHomeUrl(Option<String>),
    BrowserAllowEvaluate(bool),
    ControlEnabled(bool),
    ControlMachines(bool),
    ControlAgents(crate::control::AgentScope),
    VisualizeEnabled(bool),
    SaveCollaboration(crate::collaboration::Collaboration),
    RemoveCollaboration {
        id: String,
    },
    ModelGuide(crate::collaboration::ModelGuide),
    SettlementAutomation(crate::control::SettlementAutomation),
    TitleGeneration(Option<TitleGenerationSettings>),
    SidebarLayout(SidebarLayout),
    RemoteHostingEnabled(bool),
    Traverse(TraverseSetting),
    RemoteHostName(Option<String>),
    LastProject(Option<String>),
    NewProjectDir(Option<String>),
    ProjectStart(ProjectStart),
    ProjectStartCustom(Option<String>),
}

pub const DEFAULT_NEW_PROJECT_DIR: &str = "~/TcodeProjects";

fn host_folder(value: Option<String>) -> Result<Option<String>, &'static str> {
    let Some(value) = value.filter(|dir| !dir.trim().is_empty()) else {
        return Ok(None);
    };
    let path = std::path::Path::new(value.trim());
    if path.strip_prefix("~").is_ok() || path.is_absolute() {
        Ok(Some(value))
    } else {
        Err("A folder must be an absolute path, ~ or a path under ~.")
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStart {
    #[default]
    Home,
    NewProjectDir,
    Custom,
}

impl ProjectStart {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "TraverseSettingFile")]
pub struct TraverseSetting {
    pub sources: Vec<TraverseSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraverseSource {
    #[serde(flatten)]
    pub instance: TraverseInstance,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TraverseInstance {
    Official,
    Custom { url: String },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TraverseSettingFile {
    Sources { sources: Vec<TraverseSource> },
    Mode(TraverseMode),
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
enum TraverseMode {
    Official,
    Custom { url: String },
    Off,
}

impl From<TraverseSettingFile> for TraverseSetting {
    fn from(file: TraverseSettingFile) -> Self {
        let official = |enabled| TraverseSource {
            instance: TraverseInstance::Official,
            enabled,
        };
        let sources = match file {
            TraverseSettingFile::Sources { sources } => sources,
            TraverseSettingFile::Mode(TraverseMode::Official) => vec![official(true)],
            TraverseSettingFile::Mode(TraverseMode::Off) => vec![official(false)],
            TraverseSettingFile::Mode(TraverseMode::Custom { url }) => vec![
                official(false),
                TraverseSource {
                    instance: TraverseInstance::Custom { url },
                    enabled: true,
                },
            ],
        };
        Self::new(sources)
    }
}

impl Default for TraverseSetting {
    fn default() -> Self {
        Self {
            sources: vec![TraverseSource {
                instance: TraverseInstance::Official,
                enabled: true,
            }],
        }
    }
}

impl TraverseSetting {
    pub fn new(sources: Vec<TraverseSource>) -> Self {
        let official = sources
            .iter()
            .find(|source| source.instance == TraverseInstance::Official)
            .is_some_and(|source| source.enabled);
        let mut normalized = vec![TraverseSource {
            instance: TraverseInstance::Official,
            enabled: official,
        }];
        for source in sources {
            if !normalized
                .iter()
                .any(|kept| kept.instance == source.instance)
            {
                normalized.push(source);
            }
        }
        Self {
            sources: normalized,
        }
    }

    pub fn enabled(&self) -> impl Iterator<Item = &TraverseInstance> {
        self.sources
            .iter()
            .filter(|source| source.enabled)
            .map(|source| &source.instance)
    }

    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            home_url: None,
            allow_evaluate: true,
        }
    }
}

impl BrowserSettings {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualizeSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for VisualizeSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl VisualizeSettings {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub source_control: SourceControlSettings,
    #[serde(default, skip_serializing)]
    pub github: Option<LegacyGitHubSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub providers: BTreeMap<String, ProviderSettings>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, ProviderProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_binary: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_binary: Option<PathBuf>,
    #[serde(default)]
    pub theme_mode: ThemeMode,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default)]
    pub word_wrap_diffs: bool,
    #[serde(default)]
    pub skip_delete_confirmation: bool,
    #[serde(default)]
    pub live_command_panel_disabled: bool,
    #[serde(default)]
    pub provider_update_checks_disabled: bool,
    #[serde(default)]
    pub inactive_frame_throttle_disabled: bool,
    #[serde(default = "default_true")]
    pub scroll_to_latest_on_send: bool,
    #[serde(default = "default_true")]
    pub shorten_long_commands: bool,
    #[serde(default = "default_true")]
    pub resume_on_limit_reset: bool,
    #[serde(default)]
    pub background_commands_on_steer: bool,
    #[serde(default = "default_auto_settle_after_days")]
    pub auto_settle_after_days: Option<f64>,
    #[serde(default)]
    pub auto_settle_on_merge: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub project_settlement_overrides: BTreeMap<String, ProjectSettlementSettings>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub project_merge_methods: BTreeMap<String, crate::pull_request::PullRequestMergeMethod>,
    #[serde(default)]
    pub remove_agent_credits_on_merge: bool,
    #[serde(
        default,
        rename = "orchestrate",
        skip_serializing_if = "SubagentSettings::is_default"
    )]
    pub subagents: SubagentSettings,
    #[serde(default)]
    pub computer_use: ComputerUseSettings,
    #[serde(default, skip_serializing_if = "BrowserSettings::is_default")]
    pub browser: BrowserSettings,
    #[serde(
        default,
        skip_serializing_if = "crate::control::ControlSettings::is_default"
    )]
    pub control: crate::control::ControlSettings,
    #[serde(default, skip_serializing_if = "VisualizeSettings::is_default")]
    pub visualize: VisualizeSettings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collaborations: Vec<crate::collaboration::Collaboration>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_guides: Vec<crate::collaboration::ModelGuide>,
    #[serde(
        default,
        skip_serializing_if = "crate::control::SettlementAutomation::is_default"
    )]
    pub settlement_automation: crate::control::SettlementAutomation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_generation: Option<TitleGenerationSettings>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_projects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub favorite_models: Vec<FavoriteModel>,
    #[serde(default)]
    pub project_sort: ProjectSort,
    #[serde(default)]
    pub sidebar_layout: SidebarLayout,
    #[serde(default)]
    pub remote_hosting_enabled: bool,
    #[serde(default, skip_serializing_if = "TraverseSetting::is_default")]
    pub traverse: TraverseSetting,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_host_name: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub last_visited: HashMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_project_dir: Option<String>,
    #[serde(default, skip_serializing_if = "ProjectStart::is_default")]
    pub project_start: ProjectStart,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_start_custom: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub acp_agents: BTreeMap<String, InstalledAcpAgent>,
    #[serde(flatten, default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub unknown: serde_json::Map<String, serde_json::Value>,
}

pub const AUTO_SETTLE_DEFAULT_DAYS: f64 = 3.0;
pub const AUTO_SETTLE_DAYS: std::ops::RangeInclusive<f64> = 1.0..=90.0;

const fn default_auto_settle_after_days() -> Option<f64> {
    Some(AUTO_SETTLE_DEFAULT_DAYS)
}

fn auto_settle_days(days: Option<f64>) -> Result<Option<f64>, &'static str> {
    match days {
        Some(days) if !AUTO_SETTLE_DAYS.contains(&days) => {
            Err("Auto-settle days must be between 1 and 90.")
        }
        days => Ok(days),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectSettlementSettings {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_days_override"
    )]
    pub auto_settle_after_days: Option<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_settle_on_merge: Option<bool>,
}

fn deserialize_days_override<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<f64>>, D::Error> {
    Option::<f64>::deserialize(deserializer).map(Some)
}

impl Default for Settings {
    fn default() -> Self {
        macro_rules! default_zero {
            ($($field:ident)*) => {
                Self {
                    $($field: Default::default(),)*
                    scroll_to_latest_on_send: true,
                    shorten_long_commands: true,
                    resume_on_limit_reset: true,
                    auto_settle_after_days: default_auto_settle_after_days(),
                }
            };
        }
        default_zero! {
            source_control github language providers profiles codex_binary claude_binary
            theme_mode sidebar_collapsed word_wrap_diffs skip_delete_confirmation
            live_command_panel_disabled provider_update_checks_disabled
            inactive_frame_throttle_disabled background_commands_on_steer auto_settle_on_merge
            project_settlement_overrides project_merge_methods remove_agent_credits_on_merge
            subagents computer_use browser control visualize collaborations model_guides
            settlement_automation title_generation collapsed_projects favorite_models
            project_sort sidebar_layout remote_hosting_enabled traverse remote_host_name
            last_visited last_project_id new_project_dir project_start project_start_custom
            acp_agents unknown
        }
    }
}

impl Settings {
    pub fn new_project_dir(&self) -> &str {
        self.new_project_dir
            .as_deref()
            .unwrap_or(DEFAULT_NEW_PROJECT_DIR)
    }

    pub fn model_guide(
        &self,
        model: &crate::collaboration::ModelRef,
    ) -> Option<&crate::collaboration::ModelGuide> {
        self.model_guides.iter().find(|guide| &guide.model == model)
    }

    pub fn collaboration(&self, id: &str) -> Option<&crate::collaboration::Collaboration> {
        self.collaborations
            .iter()
            .find(|collaboration| collaboration.id == id)
    }

    pub fn project_start_dir(&self) -> &str {
        match self.project_start {
            ProjectStart::Home => "~",
            ProjectStart::NewProjectDir => self.new_project_dir(),
            ProjectStart::Custom => self.project_start_custom.as_deref().unwrap_or("~"),
        }
    }

    pub fn apply(&mut self, patch: SettingsPatch) -> Result<(), &'static str> {
        match patch {
            SettingsPatch::SourceControlHost {
                host,
                kind,
                enabled,
                account,
            } => {
                let entry = self
                    .source_control
                    .hosts
                    .entry(host.trim().to_ascii_lowercase())
                    .or_insert_with(|| HostSettings::new(kind));
                if entry.kind != kind {
                    return Err("A host's kind does not change.");
                }
                if let Some(enabled) = enabled {
                    entry.enabled = enabled;
                }
                if let Some(account) = account {
                    entry.account = account.filter(|value| !value.trim().is_empty());
                }
            }
            SettingsPatch::RemoveSourceControlHost { host } => {
                self.source_control
                    .hosts
                    .remove(&host.trim().to_ascii_lowercase());
            }
            SettingsPatch::Language(value) => self.language = value,
            SettingsPatch::ThemeMode(value) => self.theme_mode = value,
            SettingsPatch::WordWrapDiffs(value) => self.word_wrap_diffs = value,
            SettingsPatch::SkipDeleteConfirmation(value) => {
                self.skip_delete_confirmation = value;
            }
            SettingsPatch::LiveCommandPanelDisabled(value) => {
                self.live_command_panel_disabled = value;
            }
            SettingsPatch::ProviderUpdateChecksDisabled(value) => {
                self.provider_update_checks_disabled = value;
            }
            SettingsPatch::InactiveFrameThrottleDisabled(value) => {
                self.inactive_frame_throttle_disabled = value;
            }
            SettingsPatch::ScrollToLatestOnSend(value) => {
                self.scroll_to_latest_on_send = value;
            }
            SettingsPatch::ShortenLongCommands(value) => {
                self.shorten_long_commands = value;
            }
            SettingsPatch::BackgroundCommandsOnSteer(value) => {
                self.background_commands_on_steer = value;
            }
            SettingsPatch::ResumeOnLimitReset(value) => {
                self.resume_on_limit_reset = value;
            }
            SettingsPatch::AutoSettleAfterDays(value) => {
                self.auto_settle_after_days = auto_settle_days(value)?;
            }
            SettingsPatch::AutoSettleOnMerge(value) => self.auto_settle_on_merge = value,
            SettingsPatch::ProjectSettlement { project_id, value } => {
                if let Some(mut value) = value {
                    if let Some(days) = value.auto_settle_after_days {
                        value.auto_settle_after_days = Some(auto_settle_days(days)?);
                    }
                    self.project_settlement_overrides.insert(project_id, value);
                } else {
                    self.project_settlement_overrides.remove(&project_id);
                }
            }
            SettingsPatch::ProjectMergeMethod { project_id, method } => {
                self.project_merge_methods.insert(project_id, method);
            }
            SettingsPatch::RemoveAgentCreditsOnMerge(value) => {
                self.remove_agent_credits_on_merge = value;
            }
            SettingsPatch::OrchestrateChildApproval(value) => {
                self.subagents.child_approval = value;
            }
            SettingsPatch::OrchestrateChildWorktrees(value) => {
                self.subagents.child_worktrees = value;
            }
            SettingsPatch::ComputerUseEnabled(value) => self.computer_use.enabled = value,
            SettingsPatch::ComputerUseImageMode(value) => self.computer_use.image_mode = value,
            SettingsPatch::ComputerUseAllowInput(value) => self.computer_use.allow_input = value,
            SettingsPatch::ComputerUseShowAgentCursor(value) => {
                self.computer_use.show_agent_cursor = value
            }
            SettingsPatch::BrowserEnabled(value) => self.browser.enabled = value,
            SettingsPatch::BrowserHomeUrl(value) => self.browser.home_url = value,
            SettingsPatch::BrowserAllowEvaluate(value) => self.browser.allow_evaluate = value,
            SettingsPatch::ControlEnabled(value) => self.control.enabled = value,
            SettingsPatch::ControlMachines(value) => self.control.machines = value,
            SettingsPatch::ControlAgents(value) => self.control.agents = value,
            SettingsPatch::VisualizeEnabled(value) => self.visualize.enabled = value,
            SettingsPatch::SaveCollaboration(collaboration) => {
                match self
                    .collaborations
                    .iter_mut()
                    .find(|held| held.id == collaboration.id)
                {
                    Some(held) => *held = collaboration,
                    None => self.collaborations.push(collaboration),
                }
            }
            SettingsPatch::RemoveCollaboration { id } => {
                self.collaborations
                    .retain(|collaboration| collaboration.id != id);
            }
            SettingsPatch::ModelGuide(guide) => {
                self.model_guides.retain(|held| held.model != guide.model);
                if !guide.text.trim().is_empty() || guide.thread_id.is_some() {
                    self.model_guides.push(guide);
                }
            }
            SettingsPatch::SettlementAutomation(value) => self.settlement_automation = value,
            SettingsPatch::TitleGeneration(value) => self.title_generation = value,
            SettingsPatch::SidebarLayout(value) => self.sidebar_layout = value,
            SettingsPatch::RemoteHostingEnabled(value) => self.remote_hosting_enabled = value,
            SettingsPatch::Traverse(value) => self.traverse = TraverseSetting::new(value.sources),
            SettingsPatch::RemoteHostName(value) => self.remote_host_name = value,
            SettingsPatch::LastProject(value) => self.last_project_id = value,
            SettingsPatch::NewProjectDir(value) => {
                self.new_project_dir = host_folder(value)?;
            }
            SettingsPatch::ProjectStart(value) => self.project_start = value,
            SettingsPatch::ProjectStartCustom(value) => {
                self.project_start_custom = host_folder(value)?;
            }
        }
        Ok(())
    }
}

impl SettingsPatch {
    pub fn is_display_preference(&self) -> bool {
        macro_rules! classify {
            (display: [$($d:ident),*]; restricted_tuple: [$($t:ident),*]; restricted_struct: [$($s:ident),*]) => {
                match self {
                    $(Self::$d(_) => true,)*
                    $(Self::$t(_) => false,)*
                    $(Self::$s { .. } => false,)*
                }
            };
        }
        classify!(
            display: [
                Language, ThemeMode, WordWrapDiffs, LiveCommandPanelDisabled,
                InactiveFrameThrottleDisabled, ScrollToLatestOnSend, ShortenLongCommands
            ];
            restricted_tuple: [
                SkipDeleteConfirmation, ProviderUpdateChecksDisabled, ResumeOnLimitReset,
                BackgroundCommandsOnSteer, AutoSettleAfterDays, AutoSettleOnMerge,
                RemoveAgentCreditsOnMerge, OrchestrateChildApproval, OrchestrateChildWorktrees,
                ComputerUseEnabled, ComputerUseImageMode, ComputerUseAllowInput,
                ComputerUseShowAgentCursor, BrowserEnabled, BrowserHomeUrl, BrowserAllowEvaluate,
                ControlEnabled, ControlMachines, ControlAgents, VisualizeEnabled,
                SaveCollaboration, ModelGuide, SettlementAutomation, TitleGeneration, SidebarLayout,
                RemoteHostingEnabled, Traverse, RemoteHostName, LastProject, NewProjectDir,
                ProjectStart, ProjectStartCustom
            ];
            restricted_struct: [
                SourceControlHost, RemoveSourceControlHost, ProjectSettlement, ProjectMergeMethod,
                RemoveCollaboration
            ]
        )
    }
}

impl Settings {
    pub fn provider(&self, provider: ProviderKind) -> ProviderSettings {
        self.providers
            .get(provider_key(provider))
            .cloned()
            .unwrap_or_default()
    }

    pub fn provider_mut(&mut self, provider: ProviderKind) -> &mut ProviderSettings {
        self.providers
            .entry(provider_key(provider).to_string())
            .or_default()
    }

    pub fn builtin_profile_id(kind: ProviderKind) -> &'static str {
        match kind {
            ProviderKind::Cursor => "native:cursor",
            ProviderKind::Grok => "native:grok",
            ProviderKind::Antigravity => "native:antigravity",
            ProviderKind::ClaudeCode
            | ProviderKind::Codex
            | ProviderKind::Pi
            | ProviderKind::OpenCode
            | ProviderKind::Acp => provider_key(kind),
        }
    }

    pub fn favorite_ids(&self, provider: ProviderKind, profile_id: &str) -> Vec<String> {
        let profile_id = Some(profile_id).filter(|id| !Self::is_builtin_profile_id(id));
        self.favorite_models
            .iter()
            .filter_map(|favorite| favorite.id_on(provider, profile_id, None))
            .map(str::to_owned)
            .collect()
    }

    pub fn acp_favorite_ids(&self, agent_id: &str) -> Vec<String> {
        self.favorite_models
            .iter()
            .filter_map(|favorite| favorite.id_on(ProviderKind::Acp, None, Some(agent_id)))
            .map(str::to_owned)
            .collect()
    }

    pub fn toggle_favorite_model(
        &mut self,
        provider: ProviderKind,
        profile_id: Option<String>,
        acp_agent_id: Option<String>,
        model: String,
    ) {
        let profile_id = profile_id.filter(|id| !Self::is_builtin_profile_id(id));
        let starred = self.favorite_models.len();
        self.favorite_models.retain(|favorite| {
            favorite.id_on(provider, profile_id.as_deref(), acp_agent_id.as_deref())
                != Some(model.as_str())
        });
        if self.favorite_models.len() == starred {
            self.favorite_models.push(FavoriteModel::Row {
                provider,
                profile_id,
                acp_agent_id,
                model,
            });
        }
    }

    pub fn is_builtin_profile_id(id: &str) -> bool {
        Self::builtin_kind_from_id(id).is_some()
    }

    pub fn builtin_kind_from_id(id: &str) -> Option<ProviderKind> {
        ProviderKind::NATIVE
            .into_iter()
            .chain([ProviderKind::Acp])
            .find(|kind| Self::builtin_profile_id(*kind) == id)
    }

    pub fn resolved_profile(&self, id: &str) -> Option<ResolvedProfile> {
        if let Some(kind) = Self::builtin_kind_from_id(id) {
            let settings = self.provider(kind);
            return Some(ResolvedProfile {
                id: id.to_string(),
                kind,
                shared_env: settings.shared_env.clone(),
                settings,
            });
        }
        let profile = self.profiles.get(id)?;
        Some(self.resolve_user_profile(id, profile))
    }

    fn resolve_user_profile(&self, id: &str, profile: &ProviderProfile) -> ResolvedProfile {
        let harness = self.provider(profile.kind);
        let mut settings = profile.settings.clone();
        settings.binary_path = settings.binary_path.or(harness.binary_path);
        settings.launch_args = settings.launch_args.or(harness.launch_args);
        settings.pi = harness.pi;
        settings.shared_env = Vec::new();
        ResolvedProfile {
            id: id.to_string(),
            kind: profile.kind,
            settings,
            shared_env: harness.shared_env,
        }
    }

    pub fn harness_secret_id(kind: ProviderKind) -> String {
        format!("harness:{}", provider_key(kind))
    }

    pub fn acp_secret_id(agent_id: &str) -> String {
        acp_color_key(agent_id)
    }

    pub fn owns_secrets(&self, id: &str) -> bool {
        self.resolved_profile(id).is_some()
            || ProviderKind::NATIVE
                .into_iter()
                .any(|kind| Self::harness_secret_id(kind) == id)
            || id
                .strip_prefix("acp:")
                .is_some_and(|agent| self.acp_agents.contains_key(agent))
    }

    pub fn profiles_for_kind(&self, kind: ProviderKind) -> Vec<ResolvedProfile> {
        let builtin = self.provider(kind);
        let mut out = vec![ResolvedProfile {
            id: Self::builtin_profile_id(kind).to_string(),
            kind,
            shared_env: builtin.shared_env.clone(),
            settings: builtin,
        }];
        for (id, profile) in &self.profiles {
            if profile.kind == kind {
                out.push(self.resolve_user_profile(id, profile));
            }
        }
        out
    }

    pub fn profile_display_name(&self, id: &str) -> String {
        self.profile_display_name_as(id, None)
    }

    pub fn profile_display_name_as(&self, id: &str, signed_in_as: Option<&str>) -> String {
        let Some(profile) = self.resolved_profile(id) else {
            return id.to_string();
        };
        let product = provider_label(profile.kind);
        match self.profile_qualifier_as(id, signed_in_as) {
            Some(name) => format!("{product} ({name})"),
            None => product.to_string(),
        }
    }

    pub fn profile_qualifier_as(&self, id: &str, signed_in_as: Option<&str>) -> Option<String> {
        let profile = self.resolved_profile(id)?;
        let builtin = Self::is_builtin_profile_id(id);
        let account = signed_in_as
            .filter(|_| {
                builtin
                    && self
                        .profiles
                        .values()
                        .any(|other| other.kind == profile.kind)
            })
            .and_then(|email| email.split('@').next())
            .map(str::trim)
            .filter(|local| !local.is_empty());
        profile
            .settings
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .or(account)
            .or_else(|| (!builtin).then_some(id))
            .map(str::to_owned)
    }

    pub fn profile_id_candidates(&self, name: &str) -> impl Iterator<Item = String> + use<> {
        let base: String = name
            .trim()
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let base = base.trim_matches('-');
        let base = if base.is_empty() { "profile" } else { base }.to_string();
        let taken: BTreeSet<String> = self.profiles.keys().cloned().collect();
        std::iter::once(base.clone())
            .chain((2..).map(move |n| format!("{base}-{n}")))
            .filter(move |id| !Self::is_builtin_profile_id(id) && !taken.contains(id))
    }

    pub fn provider_color(&self, key: &str) -> u32 {
        if let Some(accent) = self
            .resolved_profile(key)
            .and_then(|profile| profile.settings.accent_rgb())
        {
            return accent;
        }
        if let Some(color) = Self::builtin_kind_from_id(key).and_then(builtin_provider_color) {
            return color;
        }
        let acp_keys: Vec<String> = self.acp_agents.keys().map(|id| acp_color_key(id)).collect();
        let mut known: Vec<&str> = self
            .profiles
            .keys()
            .map(String::as_str)
            .chain(acp_keys.iter().map(String::as_str))
            .collect();
        known.sort_unstable();
        crate::provider_colors::palette_color(key, &known)
    }

    pub fn acp_agent(&self, id: &str) -> Option<&InstalledAcpAgent> {
        self.acp_agents.get(id)
    }

    pub fn installed_acp_agents(&self) -> Vec<&InstalledAcpAgent> {
        self.acp_agents.values().collect()
    }

    pub fn migrate_legacy(&mut self) {
        self.unknown.remove("remote_port");
        for (host, legacy) in self.github.take().unwrap_or_default().hosts {
            self.source_control
                .hosts
                .entry(host.trim().to_ascii_lowercase())
                .or_insert(HostSettings {
                    kind: HostKind::Github,
                    enabled: legacy.enabled,
                    account: legacy.account,
                });
        }
        for (provider, legacy) in [
            (ProviderKind::Codex, self.codex_binary.take()),
            (ProviderKind::ClaudeCode, self.claude_binary.take()),
        ] {
            if let Some(path) = legacy {
                let entry = self.provider_mut(provider);
                if entry.binary_path.is_none() {
                    entry.binary_path = Some(path);
                }
            }
        }
        let harnesses = self.providers.clone();
        for profile in self.profiles.values_mut() {
            let harness = harnesses
                .get(provider_key(profile.kind))
                .cloned()
                .unwrap_or_default();
            let own = &mut profile.settings;
            if own.binary_path == harness.binary_path {
                own.binary_path = None;
            }
            if own.launch_args == harness.launch_args {
                own.launch_args = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computer_use_settings_from_the_foreground_typing_era_still_load() {
        for file in [
            r#"{"enabled":true,"allow_input":false,"allow_foreground_fallback":true}"#,
            r#"{"enabled":true,"allow_input":false,"foreground_default":"deny","foreground_apps":{"com.apple.Notes":{"name":"Notes","allow":true}}}"#,
        ] {
            let settings: ComputerUseSettings = serde_json::from_str(file).unwrap();
            assert_eq!(
                settings,
                ComputerUseSettings {
                    enabled: true,
                    allow_input: false,
                    ..ComputerUseSettings::default()
                }
            );
        }
    }

    #[test]
    fn child_approval_settings_preserve_old_orchestrator_and_default_to_auto() {
        for (json, expected) in [
            (r#"{}"#, ChildApprovalMode::Auto),
            (
                r#"{"child_approval":"orchestrator"}"#,
                ChildApprovalMode::Orchestrator,
            ),
            (r#"{"child_approval":"auto"}"#, ChildApprovalMode::Auto),
            (
                r#"{"child_approval":"always_allow"}"#,
                ChildApprovalMode::AlwaysAllow,
            ),
            (r#"{"child_approval":"manual"}"#, ChildApprovalMode::Manual),
        ] {
            let settings: SubagentSettings = serde_json::from_str(json).unwrap();
            assert_eq!(settings.child_approval, expected, "{json}");
        }
        assert_eq!(
            SubagentSettings::default().child_approval,
            ChildApprovalMode::Auto
        );
        assert_eq!(
            serde_json::to_value(ChildApprovalMode::Auto).unwrap(),
            "auto"
        );
    }

    #[test]
    fn older_settings_preserve_access_policy_and_accept_partial_feature_blocks() {
        let legacy: Settings =
            serde_json::from_str(r#"{"theme_mode":"system","sidebar_provider_marks":true}"#)
                .unwrap();
        assert_eq!(legacy.auto_settle_after_days, Some(3.0));
        assert!(!legacy.auto_settle_on_merge);
        assert!(legacy.scroll_to_latest_on_send);
        assert!(!legacy.sidebar_collapsed);
        assert!(!legacy.remote_hosting_enabled);
        assert_eq!(legacy.remote_host_name, None);
        assert!(legacy.profiles.is_empty());
        assert_eq!(legacy.title_generation, None);
        assert!(!legacy.computer_use.enabled);
        assert!(legacy.browser.enabled);
        assert!(legacy.browser.allow_evaluate);
        assert!(legacy.visualize.enabled);
        assert_eq!(legacy.browser.home_url, None);

        let partial: Settings = serde_json::from_str(
            r#"{
            "computer_use":{"enabled":true},
            "browser":{"enabled":false},
            "orchestrate":{},
            "plugins":{"providers":{"claude":true,"kiro":true}},
            "title_generation":{"provider":"codex","model":"m"}
        }"#,
        )
        .unwrap();
        assert!(partial.computer_use.enabled);
        assert_eq!(partial.computer_use.image_mode, ImageMode::Auto);
        assert!(partial.computer_use.allow_input);
        assert!(partial.computer_use.show_agent_cursor);
        assert!(!partial.browser.enabled);
        assert!(partial.browser.allow_evaluate);
        assert!(!partial.subagents.child_worktrees);
        assert_eq!(partial.title_generation.unwrap().profile_id, None);
    }

    #[test]
    fn an_orchestrate_block_with_its_model_lists_keeps_only_the_subagent_settings() {
        let older: Settings = serde_json::from_str(
            r#"{"orchestrate":{
                "decision_models":[{"provider":"claude","model":"claude-fable-5-1","bundled":"fable"}],
                "child_models":[{"provider":"codex","model":"gpt-6.1-sol","fast":true,"description":"notes"}],
                "child_approval":"manual",
                "child_worktrees":true
            }}"#,
        )
        .unwrap();
        assert_eq!(
            older.subagents,
            SubagentSettings {
                child_approval: ChildApprovalMode::Manual,
                child_worktrees: true,
            }
        );
        assert!(older.unknown.is_empty());
        assert_eq!(
            serde_json::to_value(&older).unwrap()["orchestrate"],
            serde_json::json!({"child_approval": "manual", "child_worktrees": true})
        );
    }

    #[test]
    fn a_control_block_with_its_grants_keeps_only_whether_it_is_on() {
        let older: Settings = serde_json::from_str(
            r#"{"control":{
                "enabled":false,
                "default_grant":{"scope":"host","tiers":["observe"],"categories":["delete"]},
                "project_overrides":{"p":{"scope":{"projects":["q"]},"tiers":["observe","organize","operate"],"categories":[]}}
            }}"#,
        )
        .unwrap();
        assert!(!older.control.enabled);
        assert!(older.unknown.is_empty());
        assert_eq!(
            serde_json::to_value(&older).unwrap()["control"],
            serde_json::json!({"enabled": false})
        );
    }

    #[test]
    fn custom_providers_take_distinct_palette_slots_apart_from_the_brands() {
        for (profiles, agents) in [
            (vec!["work-claude".to_string()], vec!["gemini"]),
            (
                ["work-claude", "proxy-codex", "lab"]
                    .map(String::from)
                    .to_vec(),
                vec!["gemini", "goose"],
            ),
            ((0..13).map(|i| format!("profile-{i:02}")).collect(), vec![]),
        ] {
            let mut settings = Settings::default();
            for id in &profiles {
                settings.profiles.insert(
                    id.clone(),
                    ProviderProfile {
                        kind: ProviderKind::ClaudeCode,
                        settings: ProviderSettings::default(),
                    },
                );
            }
            for id in &agents {
                settings.acp_agents.insert(
                    (*id).into(),
                    InstalledAcpAgent {
                        id: (*id).into(),
                        name: (*id).into(),
                        version: String::new(),
                        icon: None,
                        launch: agent::AcpLaunch::Npx {
                            package: (*id).into(),
                            args: Vec::new(),
                            env: Vec::new(),
                        },
                        enabled: true,
                        env: Vec::new(),
                        launch_args: None,
                    },
                );
            }
            let keys: Vec<_> = profiles
                .into_iter()
                .chain(agents.iter().map(|id| format!("acp:{id}")))
                .collect();
            let colors: Vec<u32> = keys
                .iter()
                .map(|key| settings.provider_color(key))
                .collect();
            let mut first_palette: Vec<_> = colors
                .iter()
                .take(PROVIDER_COLOR_PALETTE.len())
                .copied()
                .collect();
            first_palette.sort_unstable();
            first_palette.dedup();
            assert_eq!(
                first_palette.len(),
                keys.len().min(PROVIDER_COLOR_PALETTE.len()),
                "{colors:06X?}"
            );
            for color in &colors {
                assert!(PROVIDER_COLOR_PALETTE.contains(color));
                assert!(![0xD97757, 0x8B5CF6, 0x4D9ABF, 0x22A06B].contains(color));
            }
        }
    }

    #[test]
    fn card_accent_wins_over_brand_and_palette_when_valid() {
        let mut settings = Settings::default();
        settings.profiles.insert(
            "work-claude".into(),
            ProviderProfile {
                kind: ProviderKind::ClaudeCode,
                settings: ProviderSettings {
                    accent_color: Some("#2563eb".into()),
                    ..ProviderSettings::default()
                },
            },
        );
        settings.profiles.insert(
            "broken".into(),
            ProviderProfile {
                kind: ProviderKind::Codex,
                settings: ProviderSettings {
                    accent_color: Some("blue".into()),
                    ..ProviderSettings::default()
                },
            },
        );
        settings.provider_mut(ProviderKind::Codex).accent_color = Some("00FF00".into());
        assert_eq!(settings.provider_color("work-claude"), 0x2563EB);
        assert_eq!(settings.provider_color("codex"), 0x00FF00);
        assert!(PROVIDER_COLOR_PALETTE.contains(&settings.provider_color("broken")));
    }

    #[test]
    fn old_pi_provider_settings_field_names_remain_serde_compatible() {
        let legacy: ProviderSettings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.pi.trust_project_extensions);

        let old_json = r#"{
            "pi_trust_project_extensions": true
        }"#;
        let settings: ProviderSettings = serde_json::from_str(old_json).unwrap();
        assert!(settings.pi.trust_project_extensions);
        let serialized = serde_json::to_value(&settings).unwrap();
        assert_eq!(serialized["pi_trust_project_extensions"], true);
        assert!(serialized.get("pi").is_none());
    }

    #[test]
    fn favorites_read_older_bare_ids_beside_rows() {
        let mut settings: Settings = serde_json::from_str(
            r#"{"favorite_models":["opus",
                {"provider":"codex","model":"gpt-6.1-sol","profile_id":"second"},
                {"provider":"codex","model":"gpt-6-astra"}]}"#,
        )
        .unwrap();
        assert_eq!(
            settings.favorite_ids(ProviderKind::ClaudeCode, "claude"),
            ["opus"]
        );
        assert_eq!(
            settings.favorite_ids(ProviderKind::ClaudeCode, "second-claude"),
            ["opus"]
        );
        assert_eq!(
            settings.favorite_ids(ProviderKind::Codex, "codex"),
            ["opus", "gpt-6-astra"]
        );
        assert_eq!(
            settings.favorite_ids(ProviderKind::Codex, "second"),
            ["opus", "gpt-6.1-sol"]
        );
        assert_eq!(
            serde_json::to_value(&settings).unwrap()["favorite_models"],
            serde_json::json!([
                "opus",
                {"provider":"codex","model":"gpt-6.1-sol","profile_id":"second"},
                {"provider":"codex","model":"gpt-6-astra"}
            ])
        );

        settings.toggle_favorite_model(ProviderKind::ClaudeCode, None, None, "opus".into());
        assert_eq!(
            settings.favorite_ids(ProviderKind::ClaudeCode, "second-claude"),
            Vec::<String>::new(),
            "a bare id has one star to take off"
        );
    }

    #[test]
    fn a_favorite_stars_one_account() {
        let mut settings = Settings::default();
        settings.toggle_favorite_model(
            ProviderKind::Codex,
            Some("second".into()),
            None,
            "model".into(),
        );
        settings.toggle_favorite_model(
            ProviderKind::Codex,
            Some("codex".into()),
            None,
            "built-in".into(),
        );
        settings.toggle_favorite_model(
            ProviderKind::Acp,
            None,
            Some("custom:alpha".into()),
            "model".into(),
        );
        assert_eq!(
            settings.favorite_ids(ProviderKind::Codex, "second"),
            ["model"]
        );
        assert_eq!(
            settings.favorite_ids(ProviderKind::Codex, "codex"),
            ["built-in"]
        );
        assert_eq!(
            settings.favorite_ids(ProviderKind::ClaudeCode, "claude"),
            Vec::<String>::new()
        );
        assert_eq!(settings.acp_favorite_ids("custom:alpha"), ["model"]);
        assert_eq!(
            settings.acp_favorite_ids("custom:beta"),
            Vec::<String>::new()
        );
        assert_eq!(
            serde_json::to_value(&settings).unwrap()["favorite_models"][2],
            serde_json::json!({
                "provider": "acp",
                "acp_agent_id": "custom:alpha",
                "model": "model"
            })
        );

        settings.toggle_favorite_model(
            ProviderKind::Codex,
            Some("second".into()),
            None,
            "model".into(),
        );
        settings.toggle_favorite_model(ProviderKind::Codex, None, None, "built-in".into());
        settings.toggle_favorite_model(
            ProviderKind::Acp,
            None,
            Some("custom:alpha".into()),
            "model".into(),
        );
        assert!(settings.favorite_models.is_empty());
    }

    #[test]
    fn resolves_builtin_and_user_profiles() {
        let mut settings = Settings::default();
        settings.provider_mut(ProviderKind::ClaudeCode).display_name = Some("Claude".into());

        let id = settings
            .profile_id_candidates("Klaude Kode")
            .next()
            .unwrap();
        assert_eq!(id, "klaude-kode");
        settings.profiles.insert(
            id.clone(),
            ProviderProfile {
                kind: ProviderKind::ClaudeCode,
                settings: ProviderSettings {
                    display_name: Some("Klaude Kode".into()),
                    env: vec![EnvVar {
                        name: "ANTHROPIC_BASE_URL".into(),
                        value: "https://api.kimi.com/coding/".into(),
                        sensitive: false,
                    }],
                    ..ProviderSettings::default()
                },
            },
        );

        let builtin = settings.resolved_profile("claude").unwrap();
        assert_eq!(builtin.kind, ProviderKind::ClaudeCode);
        assert!(Settings::is_builtin_profile_id("claude"));

        let custom = settings.resolved_profile(&id).unwrap();
        assert_eq!(custom.kind, ProviderKind::ClaudeCode);
        assert_eq!(custom.settings.env[0].value, "https://api.kimi.com/coding/");
        assert!(!Settings::is_builtin_profile_id(&id));

        let claude_profiles = settings.profiles_for_kind(ProviderKind::ClaudeCode);
        assert_eq!(claude_profiles.len(), 2);
        assert_eq!(claude_profiles[0].id, "claude");
        assert_eq!(claude_profiles[1].id, id);
        assert_eq!(settings.profiles_for_kind(ProviderKind::Codex).len(), 1);
        assert_eq!(settings.profiles_for_kind(ProviderKind::Pi).len(), 1);
        assert_eq!(settings.profiles_for_kind(ProviderKind::OpenCode).len(), 1);
        assert_eq!(
            settings.resolved_profile("pi").unwrap().kind,
            ProviderKind::Pi
        );
        assert_eq!(
            settings.resolved_profile("opencode").unwrap().kind,
            ProviderKind::OpenCode
        );

        assert_eq!(
            settings.profile_display_name("claude"),
            "Claude Code (Claude)"
        );
        assert_eq!(
            settings.profile_display_name(&id),
            "Claude Code (Klaude Kode)"
        );
        assert_eq!(settings.resolved_profile("nope"), None);

        assert_eq!(
            settings
                .profile_id_candidates("Klaude Kode")
                .next()
                .unwrap(),
            "klaude-kode-2"
        );
    }

    #[test]
    fn a_user_profile_named_after_a_new_native_provider_keeps_its_identity() {
        let settings: Settings = serde_json::from_str(
            r##"{"profiles":{"cursor":{"kind":"claude_code","display_name":"Cursor","accent_color":"#123456"}}}"##,
        )
        .unwrap();
        assert_eq!(
            settings.resolved_profile("cursor").unwrap().kind,
            ProviderKind::ClaudeCode
        );
        let [builtin] = settings
            .profiles_for_kind(ProviderKind::Cursor)
            .try_into()
            .unwrap();
        assert_eq!(builtin.kind, ProviderKind::Cursor);
        assert_eq!(
            settings.resolved_profile(&builtin.id).unwrap().kind,
            ProviderKind::Cursor
        );
        assert!(!Settings::is_builtin_profile_id(
            &settings.profile_id_candidates(&builtin.id).next().unwrap()
        ));
        let thread = crate::project::SessionMeta::new(ProviderKind::Cursor, "/x".into(), None);
        assert_ne!(
            settings.provider_color(&thread.provider_color_key()),
            0x123456
        );
    }

    #[test]
    fn unknown_keys_survive_a_round_trip() {
        let json = r#"{
            "theme_mode": "dark",
            "a_future_field": {"nested": [1, 2, 3]},
            "diff_view_mode": "line",
            "another": "value"
        }"#;
        let settings: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.theme_mode, ThemeMode::Dark);

        let written = serde_json::to_string(&settings).unwrap();
        let back: serde_json::Value = serde_json::from_str(&written).unwrap();
        assert_eq!(
            back.get("a_future_field"),
            Some(&serde_json::json!({"nested": [1, 2, 3]})),
            "an unknown field was dropped on save"
        );
        assert_eq!(back.get("another"), Some(&serde_json::json!("value")));
        assert_eq!(back.get("diff_view_mode"), Some(&serde_json::json!("line")));
    }

    #[test]
    fn hosting_settings_from_the_http_listener_builds_migrate_to_official_traverse() {
        let mut legacy: Settings = serde_json::from_str(
            r#"{"remote_hosting_enabled":true,"remote_port":47421,"remote_host_name":"Studio"}"#,
        )
        .unwrap();
        legacy.migrate_legacy();
        assert!(legacy.remote_hosting_enabled);
        assert_eq!(
            serde_json::to_value(&legacy.traverse).unwrap(),
            serde_json::json!({"sources": [{"kind": "official", "enabled": true}]})
        );
        assert_eq!(legacy.remote_host_name.as_deref(), Some("Studio"));
        let written: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&legacy).unwrap()).unwrap();
        assert_eq!(written.get("remote_port"), None);
        assert_eq!(written.get("traverse"), None, "the default is not written");
    }

    #[test]
    fn traverse_settings_load_as_a_source_list_with_the_official_source_first() {
        let official = |enabled| serde_json::json!({"kind": "official", "enabled": enabled});
        let custom = |url: &str, enabled| serde_json::json!({"kind": "custom", "url": url, "enabled": enabled});
        for (file, expected) in [
            (r#"{}"#, vec![official(true)]),
            (r#"{"traverse":{"mode":"official"}}"#, vec![official(true)]),
            (r#"{"traverse":{"mode":"off"}}"#, vec![official(false)]),
            (
                r#"{"traverse":{"mode":"custom","url":"https://traverse.example/"}}"#,
                vec![official(false), custom("https://traverse.example/", true)],
            ),
            (
                r#"{"traverse":{"sources":[{"kind":"official","enabled":true},{"kind":"custom","url":"https://a.example/","enabled":true},{"kind":"custom","url":"https://b.example/","enabled":false}]}}"#,
                vec![
                    official(true),
                    custom("https://a.example/", true),
                    custom("https://b.example/", false),
                ],
            ),
            (
                r#"{"traverse":{"sources":[{"kind":"custom","url":"https://a.example/","enabled":true},{"kind":"official","enabled":true},{"kind":"official","enabled":false},{"kind":"custom","url":"https://a.example/","enabled":false}]}}"#,
                vec![official(true), custom("https://a.example/", true)],
            ),
            (
                r#"{"traverse":{"sources":[{"kind":"custom","url":"https://a.example/","enabled":true}]}}"#,
                vec![official(false), custom("https://a.example/", true)],
            ),
        ] {
            let settings: Settings = serde_json::from_str(file).unwrap();
            assert_eq!(
                serde_json::to_value(&settings.traverse).unwrap(),
                serde_json::json!({ "sources": expected }),
                "{file}"
            );
        }

        let mut patched = Settings::default();
        let off: TraverseSetting = serde_json::from_str(r#"{"mode":"off"}"#).unwrap();
        patched.apply(SettingsPatch::Traverse(off)).unwrap();
        assert_eq!(
            serde_json::to_value(&patched).unwrap().get("traverse"),
            Some(&serde_json::json!({"sources": [official(false)]}))
        );
        assert_eq!(patched.traverse.enabled().count(), 0);
    }
}

#[cfg(test)]
mod account_usage_tests {
    use super::*;

    #[test]
    fn resolved_custom_endpoint_is_not_a_native_account() {
        let settings: Settings = serde_json::from_str(r#"{"profiles":{"custom":{"kind":"claude_code","display_name":"Kimi","env":[{"name":"ANTHROPIC_BASE_URL","value":"https://api.example.com/anthropic"},{"name":"ANTHROPIC_API_KEY","sensitive":true}]}}}"#).unwrap();
        let mut custom = settings.resolved_profile("custom").unwrap();
        assert!(
            !custom.supports_account_usage(),
            "custom protocol compatibility does not imply native subscription support"
        );
        custom.settings.display_name = Some("Claude".into());
        assert!(!custom.supports_account_usage());
        custom.settings.env.clear();
        assert!(
            custom.supports_account_usage(),
            "a custom profile using native account auth remains eligible, even signed out"
        );
    }
}

#[cfg(test)]
mod harness_settings_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn account_copies_of_the_harness_binary_are_dropped_and_their_own_kept() {
        let mut settings: Settings = serde_json::from_str(
            r#"{
                "providers": {"claude": {"binary_path": "/a/claude", "launch_args": "--chrome"}},
                "profiles": {
                    "work": {"kind": "claude_code", "display_name": "Work",
                             "binary_path": "/a/claude", "launch_args": "--debug"},
                    "kimi": {"kind": "claude_code", "binary_path": "/b/claude",
                             "launch_args": "--chrome"}
                }
            }"#,
        )
        .unwrap();
        settings.migrate_legacy();
        let own = |id: &str| settings.profiles[id].settings.clone();
        assert_eq!(own("work").binary_path, None);
        assert_eq!(own("work").launch_args.as_deref(), Some("--debug"));
        assert_eq!(
            own("kimi").binary_path.as_deref(),
            Some(Path::new("/b/claude"))
        );
        assert_eq!(own("kimi").launch_args, None);

        settings.provider_mut(ProviderKind::ClaudeCode).binary_path = Some("/c/claude".into());
        let work = settings.resolved_profile("work").unwrap().settings;
        assert_eq!(work.binary_path.as_deref(), Some(Path::new("/c/claude")));
        assert_eq!(work.launch_args.as_deref(), Some("--debug"));
        let kimi = settings.resolved_profile("kimi").unwrap().settings;
        assert_eq!(kimi.binary_path.as_deref(), Some(Path::new("/b/claude")));
        assert_eq!(kimi.launch_args.as_deref(), Some("--chrome"));
    }

    #[test]
    fn the_default_account_is_named_for_its_email_beside_another() {
        let mut settings = Settings::default();
        let email = Some("user@example.com");
        assert_eq!(
            settings.profile_display_name_as("claude", email),
            "Claude Code"
        );
        settings.profiles.insert(
            "kimi".into(),
            ProviderProfile {
                kind: ProviderKind::ClaudeCode,
                settings: ProviderSettings::default(),
            },
        );
        assert_eq!(
            settings.profile_display_name_as("claude", email),
            "Claude Code (user)"
        );
        assert_eq!(
            settings.profile_display_name_as("claude", None),
            "Claude Code"
        );
        assert_eq!(settings.profile_display_name_as("codex", email), "Codex");
        settings.provider_mut(ProviderKind::ClaudeCode).display_name = Some("Mine".into());
        assert_eq!(
            settings.profile_display_name_as("claude", email),
            "Claude Code (Mine)"
        );
    }
}
