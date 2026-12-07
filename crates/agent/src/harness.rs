use serde::{Deserialize, Serialize};

use crate::ProviderKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HarnessFacts {
    pub binary_name: &'static str,
    pub install_command: Option<&'static str>,
    pub doctor_command: Option<&'static str>,
    pub sign_in_command: Option<&'static str>,
    pub config_dir_env: Option<&'static str>,
    pub default_config_dir: Option<&'static str>,
    /// The arguments that sign an account in and out, for a harness whose
    /// sign-in Tcode runs ([`crate::Caps::account_login`]). Antigravity has
    /// none to sign out with: it signs out over ACP
    /// (`crate::antigravity::sign_out`).
    pub login_args: &'static [&'static str],
    pub logout_args: &'static [&'static str],
    pub login_code_prompt: Option<&'static str>,
    pub endpoint: Option<Endpoint>,
    pub toggles: &'static [&'static str],
    pub native_mcp: Option<NativeMcpConfig>,
    pub min_version: Option<(u32, u32, u32)>,
}

impl HarnessFacts {
    pub fn unsupported(&self, installed: (u32, u32, u32)) -> Option<(u32, u32, u32)> {
        self.min_version.filter(|min| installed < *min)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeMcpConfig {
    McpServersJson,
    CodexToml,
    /// `mcp.servers` in what `opencode debug config` resolves.
    OpenCodeResolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMcpServer {
    pub name: String,
    pub remote: bool,
    /// The command it runs, or the origin it is reached at.
    pub target: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    pub base_url_env: &'static str,
    pub native_base_url: &'static str,
    pub key_envs: &'static [&'static str],
    pub model_env: Option<&'static str>,
    pub backend_switches: &'static [&'static str],
    pub profiles: bool,
    pub presets: &'static [EndpointPreset],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndpointPreset {
    pub name: &'static str,
    pub base_url: &'static str,
    pub model: Option<&'static str>,
}

pub const TRUST_PROJECT_EXTENSIONS: &str = "trust_project_extensions";

const CLAUDE_ENDPOINT: Endpoint = Endpoint {
    base_url_env: "ANTHROPIC_BASE_URL",
    native_base_url: "https://api.anthropic.com",
    key_envs: &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"],
    model_env: Some("ANTHROPIC_MODEL"),
    backend_switches: &[
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
    ],
    profiles: true,
    presets: &[EndpointPreset {
        name: "Kimi",
        base_url: "https://api.kimi.com/coding/",
        model: Some("k3[1m]"),
    }],
};

// Codex reaches a third-party API through a `[model_providers]` table in its
// config.toml rather than through these variables alone, so it offers no
// endpoint profiles; the variables still tell an API-key setup from a
// signed-in account.
const CODEX_ENDPOINT: Endpoint = Endpoint {
    base_url_env: "OPENAI_BASE_URL",
    native_base_url: "https://api.openai.com/v1",
    key_envs: &["OPENAI_API_KEY", "CODEX_API_KEY"],
    model_env: None,
    backend_switches: &[],
    profiles: false,
    presets: &[],
};

// Antigravity signs in through the OS keyring; GEMINI_API_KEY and AGY_ADC_AUTH
// switch it off the Google account subscription whose quotas `/usage` reports.
const ANTIGRAVITY_ENDPOINT: Endpoint = Endpoint {
    base_url_env: "",
    native_base_url: "",
    key_envs: &["GEMINI_API_KEY"],
    model_env: None,
    backend_switches: &["AGY_ADC_AUTH"],
    profiles: false,
    presets: &[],
};

impl ProviderKind {
    pub fn harness(self) -> HarnessFacts {
        let windows = cfg!(windows);
        let none = HarnessFacts {
            binary_name: "",
            install_command: None,
            doctor_command: None,
            sign_in_command: None,
            config_dir_env: None,
            default_config_dir: None,
            login_args: &[],
            logout_args: &[],
            login_code_prompt: None,
            endpoint: None,
            toggles: &[],
            native_mcp: None,
            min_version: None,
        };
        match self {
            ProviderKind::ClaudeCode => HarnessFacts {
                binary_name: "claude",
                install_command: Some(if windows {
                    "irm https://claude.ai/install.ps1 | iex"
                } else {
                    "curl -fsSL https://claude.ai/install.sh | bash"
                }),
                doctor_command: Some("claude doctor"),
                sign_in_command: Some("claude auth login"),
                config_dir_env: Some("CLAUDE_CONFIG_DIR"),
                default_config_dir: Some("~/.claude"),
                login_args: &["auth", "login"],
                logout_args: &["auth", "logout"],
                login_code_prompt: Some("Paste code"),
                endpoint: Some(CLAUDE_ENDPOINT),
                toggles: &[],
                native_mcp: Some(NativeMcpConfig::McpServersJson),
                min_version: Some((2, 1, 318)),
            },
            ProviderKind::Codex => HarnessFacts {
                binary_name: "codex",
                install_command: Some("npm install -g @openai/codex"),
                doctor_command: Some("codex doctor"),
                sign_in_command: Some("codex login"),
                config_dir_env: Some("CODEX_HOME"),
                default_config_dir: Some("~/.codex"),
                // The device-code flow prints a page and a one-time code
                // instead of opening a local callback server.
                login_args: &["login", "--device-auth"],
                logout_args: &["logout"],
                login_code_prompt: None,
                endpoint: Some(CODEX_ENDPOINT),
                toggles: &[],
                native_mcp: Some(NativeMcpConfig::CodexToml),
                // `thread/revert` and `thread/reverted`, the newest app-server
                // methods the adapter uses, first appear in codex-cli 0.148.0
                // (`app-server-protocol/src/protocol/common.rs`).
                min_version: Some((0, 148, 0)),
            },
            ProviderKind::Pi => HarnessFacts {
                binary_name: "pi",
                install_command: Some("npm install -g @earendil-works/pi-coding-agent"),
                config_dir_env: Some("PI_CODING_AGENT_DIR"),
                default_config_dir: Some("~/.pi/agent"),
                toggles: &[TRUST_PROJECT_EXTENSIONS],
                native_mcp: Some(NativeMcpConfig::McpServersJson),
                // `pi.registerMcpServer()`, through which Tcode's MCP servers
                // reach a session, first appears in 0.99.0; a run an extension
                // starts keeps the prompt sections of `before_agent_start`
                // from 1.2.0 (`CHANGELOG.md`).
                min_version: Some((1, 2, 0)),
                ..none
            },
            ProviderKind::OpenCode => HarnessFacts {
                binary_name: "opencode",
                install_command: Some(if windows {
                    "npm install -g @opencode/cli"
                } else {
                    "curl -fsSL https://opencode.ai/v2/install | bash"
                }),
                sign_in_command: Some("opencode auth login"),
                native_mcp: Some(NativeMcpConfig::OpenCodeResolved),
                // The adapter waits for the server's `/api/info`, which 2.0.6
                // is the first release to serve (2.0.0–2.0.5 never answer it);
                // every other route and event it reads is in 2.0.6's binary.
                min_version: Some((2, 0, 6)),
                ..none
            },
            ProviderKind::Cursor => HarnessFacts {
                binary_name: "cursor-agent",
                install_command: Some(if windows {
                    "irm 'https://cursor.com/install?win32=true' | iex"
                } else {
                    "curl https://cursor.com/install -fsS | bash"
                }),
                sign_in_command: Some("cursor-agent login"),
                config_dir_env: Some("CURSOR_CONFIG_DIR"),
                default_config_dir: Some("~/.cursor"),
                ..none
            },
            ProviderKind::Grok => HarnessFacts {
                binary_name: "grok",
                install_command: Some("npm install -g @xai-official/grok"),
                sign_in_command: Some("grok login"),
                config_dir_env: Some("GROK_HOME"),
                default_config_dir: Some("~/.grok"),
                ..none
            },
            ProviderKind::Antigravity => HarnessFacts {
                binary_name: "agy",
                install_command: Some(if windows {
                    "irm https://antigravity.google/cli/install.ps1 | iex"
                } else {
                    "curl -fsSL https://antigravity.google/cli/install.sh | bash"
                }),
                sign_in_command: Some("agy acp --login"),
                // Prints the sign-in page, then "Then paste the authorization
                // code, or the full URL of the page you land on, and press
                // Enter:" (1.5.14).
                login_args: &["acp", "--login"],
                login_code_prompt: Some("paste the authorization code"),
                endpoint: Some(ANTIGRAVITY_ENDPOINT),
                native_mcp: Some(NativeMcpConfig::McpServersJson),
                min_version: Some((1, 5, 0)),
                ..none
            },
            ProviderKind::Acp => none,
        }
    }
}

#[cfg(feature = "process")]
pub fn config_dir(kind: ProviderKind, launch_env: &crate::LaunchEnv) -> Option<std::path::PathBuf> {
    match kind {
        ProviderKind::ClaudeCode => crate::claude::config_dir(launch_env),
        ProviderKind::Codex => crate::codex::home_dir(launch_env),
        ProviderKind::Pi => crate::pi::agent_dir(launch_env),
        _ => None,
    }
}

/// Seed a new account's empty config directory `home` so the CLI starts in it
/// without first-run prompts, copying the user's own configuration from
/// `inherit` when given. `api_key` seeds it for an endpoint profile, which
/// never signs in. Blocking.
#[cfg(feature = "process")]
pub fn prepare_account_home(
    kind: ProviderKind,
    home: &std::path::Path,
    inherit: Option<&std::path::Path>,
    api_key: bool,
) -> std::io::Result<()> {
    match kind {
        ProviderKind::ClaudeCode => {
            let seed = if api_key {
                r#"{"hasCompletedOnboarding":true,"bypassPermissionsModeAccepted":true}"#
            } else {
                r#"{"hasCompletedOnboarding":true}"#
            };
            std::fs::write(home.join(".claude.json"), seed)?;
            inherit.map_or(Ok(()), |from| crate::claude::inherit_config(from, home))
        }
        ProviderKind::Codex => {
            inherit.map_or(Ok(()), |from| crate::codex::inherit_config(from, home))
        }
        _ => Ok(()),
    }
}
