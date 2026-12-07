//! The native command each plugin operation runs: the adapters run it, and a
//! client shows it to the person before anything runs.

use std::path::Path;

use crate::{PluginOp, ProviderKind};

pub fn plugin_op_command(
    provider: ProviderKind,
    program: Option<&Path>,
    op: &PluginOp,
) -> Option<String> {
    let (default, argv) = match provider {
        ProviderKind::ClaudeCode => ("claude", claude::op_args(op).ok()?),
        ProviderKind::Grok => ("grok", grok::op_args(op).ok()?),
        ProviderKind::Antigravity => ("agy", antigravity::op_args(op).ok()?),
        // Codex is driven over its app server, so the request stands in
        // for a command line.
        ProviderKind::Codex => ("codex", codex_request(op)?),
        ProviderKind::Pi => ("pi", pi::op_args(op).ok()?),
        ProviderKind::OpenCode => ("opencode", opencode::op_args(op).ok()?),
        ProviderKind::Cursor | ProviderKind::Acp => return None,
    };
    let program = program.map_or_else(|| default.to_string(), |path| path.display().to_string());
    Some(shell_words::join(std::iter::once(program).chain(argv)))
}

/// Codex installs and enables plugins for the user only.
fn codex_request(op: &PluginOp) -> Option<Vec<String>> {
    if let PluginOp::Install { scope, .. }
    | PluginOp::Uninstall { scope, .. }
    | PluginOp::SetEnabled { scope, .. } = op
        && *scope != crate::PluginScope::User
    {
        return None;
    }
    let (method, target) = match op {
        PluginOp::Install { id, .. } => ("plugin/install", id.clone()),
        PluginOp::Uninstall { id, .. } => ("plugin/uninstall", id.clone()),
        PluginOp::SetEnabled { id, enabled, .. } => (
            "config/value/write",
            format!("plugins.{id}.enabled={enabled}"),
        ),
        PluginOp::Update { .. } => return None,
        PluginOp::AddMarketplace { source } => ("marketplace/add", source.clone()),
        PluginOp::RemoveMarketplace { name } => ("marketplace/remove", name.clone()),
    };
    Some(vec!["app-server".into(), method.into(), target])
}

#[cfg(feature = "process")]
pub(crate) mod cli {
    use crate::{AgentError, PluginContext, PluginOpOutcome, ProviderKind};

    pub(crate) struct CliOutput {
        pub(crate) success: bool,
        pub(crate) status: String,
        pub(crate) stdout: String,
        pub(crate) stderr: String,
    }

    impl CliOutput {
        pub(crate) fn message(&self) -> String {
            [self.stderr.trim(), self.stdout.trim()]
                .into_iter()
                .find(|text| !text.is_empty())
                .map_or_else(|| self.status.clone(), str::to_string)
        }

        pub(crate) fn into_stdout(self) -> Result<String, AgentError> {
            if self.success {
                Ok(self.stdout)
            } else {
                Err(AgentError::Provider(self.message()))
            }
        }

        pub(crate) fn into_done_outcome(self) -> Result<PluginOpOutcome, AgentError> {
            let stdout = self.into_stdout()?;
            let message = stdout.trim();
            Ok(PluginOpOutcome::Done {
                diagnostics: if message.is_empty() {
                    Vec::new()
                } else {
                    vec![("message".into(), message.to_string())]
                },
            })
        }
    }

    pub(crate) fn args(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_string()).collect()
    }

    pub(crate) fn command(
        provider: ProviderKind,
        default: &str,
        context: &PluginContext,
        args: &[String],
        remove_env: &[&str],
    ) -> Result<std::process::Command, AgentError> {
        let binary = crate::resolve_binary(context.binary_path.as_deref(), default)?;
        let mut command = crate::process::command(binary);
        command.args(args).current_dir(&context.cwd);
        for var in remove_env {
            command.env_remove(var);
        }
        for (key, value) in context.launch_env.pairs(provider) {
            command.env(key, value);
        }
        Ok(command)
    }

    pub(crate) async fn run(
        provider: ProviderKind,
        default: &str,
        context: &PluginContext,
        args: &[String],
        remove_env: &[&str],
    ) -> Result<CliOutput, AgentError> {
        let display = format!("{default} {}", args.join(" "));
        let command = command(provider, default, context, args, remove_env)?;
        let output = crate::process::tree_output(command)
            .await
            .map_err(|error| AgentError::Spawn(format!("spawning `{display}`: {error}")))?;
        Ok(CliOutput {
            success: output.status.success(),
            status: output.status.to_string(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

pub(crate) mod claude {
    use crate::{AgentError, PluginOp, PluginScope};

    /// The argv for one mutation. `-y` is never passed: a marketplace-declared
    /// command runs only with the `--accept-command` hash a person accepted.
    /// Every plugin mutation names its scope, because the CLI's default
    /// auto-detects one from the working directory.
    pub(crate) fn op_args(op: &PluginOp) -> Result<Vec<String>, AgentError> {
        let args = match op {
            PluginOp::Install {
                id,
                scope,
                accept_command,
            }
            | PluginOp::Update {
                id,
                scope,
                accept_command,
            } => {
                let verb = if matches!(op, PluginOp::Install { .. }) {
                    "install"
                } else {
                    "update"
                };
                let mut args = plugin_args(verb, id, *scope)?;
                if let Some(sha256) = accept_command {
                    args.extend(["--accept-command".into(), operand(sha256)?]);
                }
                args
            }
            PluginOp::Uninstall { id, scope } => plugin_args("uninstall", id, *scope)?,
            PluginOp::SetEnabled { id, scope, enabled } => {
                plugin_args(if *enabled { "enable" } else { "disable" }, id, *scope)?
            }
            PluginOp::AddMarketplace { source } => vec![
                "plugin".into(),
                "marketplace".into(),
                "add".into(),
                operand(source)?,
                "--scope".into(),
                "user".into(),
            ],
            PluginOp::RemoveMarketplace { name } => vec![
                "plugin".into(),
                "marketplace".into(),
                "remove".into(),
                operand(name)?,
            ],
        };
        Ok(args)
    }

    fn plugin_args(verb: &str, id: &str, scope: PluginScope) -> Result<Vec<String>, AgentError> {
        Ok(vec![
            "plugin".into(),
            verb.into(),
            operand(id)?,
            "--scope".into(),
            scope_arg(scope)?.into(),
            "--json".into(),
        ])
    }

    /// A value placed in a positional slot must not be read as an option.
    pub(crate) fn operand(value: &str) -> Result<String, AgentError> {
        if value.is_empty() || value.starts_with('-') {
            return Err(AgentError::Protocol(format!(
                "refusing to pass {value:?} to `claude plugin`"
            )));
        }
        Ok(value.to_string())
    }

    fn scope_arg(scope: PluginScope) -> Result<&'static str, AgentError> {
        match scope {
            PluginScope::User => Ok("user"),
            PluginScope::Project => Ok("project"),
            PluginScope::Local => Ok("local"),
            PluginScope::Managed => Ok("managed"),
            PluginScope::Session => Err(AgentError::Protocol(
                "Claude Code session plugins have no management command".into(),
            )),
        }
    }
}

pub(crate) mod grok {
    use crate::{AgentError, PluginOp, PluginScope};

    /// The argv for one mutation, without consent: `--trust` is added only for an
    /// install whose challenge a person accepted (`install_step`), and
    /// `--confirm`, which uninstalls every plugin of a multi-plugin repository, is
    /// never passed. Plugins are named as `grok plugin list` names them; installs
    /// take the `name@marketplace` id.
    pub(crate) fn op_args(op: &PluginOp) -> Result<Vec<String>, AgentError> {
        let plugin = |verb: &str, target: String, scope: PluginScope| match scope {
            PluginScope::User => Ok(vec!["plugin".into(), verb.into(), target]),
            other => Err(AgentError::Protocol(format!(
                "Grok installs plugins for the user only, not in the {other:?} scope"
            ))),
        };
        let marketplace = |verb: &str, target: &str| {
            Ok(vec![
                "plugin".into(),
                "marketplace".into(),
                verb.into(),
                operand(target)?,
            ])
        };
        match op {
            PluginOp::Install { id, scope, .. } => plugin("install", operand(id)?, *scope),
            PluginOp::Update { id, scope, .. } => plugin("update", name(id)?, *scope),
            PluginOp::Uninstall { id, scope } => plugin("uninstall", name(id)?, *scope),
            PluginOp::SetEnabled { .. } => Err(AgentError::Protocol(
                "Grok plugin enablement cannot be read back through its CLI".into(),
            )),
            PluginOp::AddMarketplace { source } => marketplace("add", source),
            PluginOp::RemoveMarketplace { name } => marketplace("remove", name),
        }
    }

    fn name(id: &str) -> Result<String, AgentError> {
        operand(split_id(id).0)
    }

    /// A value placed in a positional slot must not be read as an option.
    pub(crate) fn operand(value: &str) -> Result<String, AgentError> {
        if value.is_empty() || value.starts_with('-') {
            return Err(AgentError::Protocol(format!(
                "refusing to pass {value:?} to `grok plugin`"
            )));
        }
        Ok(value.to_string())
    }

    fn split_id(id: &str) -> (&str, Option<&str>) {
        match id.rsplit_once('@') {
            Some((name, marketplace)) if !name.is_empty() => (name, Some(marketplace)),
            _ => (id, None),
        }
    }
}

pub(crate) mod pi {
    use crate::{AgentError, PluginOp, PluginScope};

    fn package(verb: &str, source: &str, scope: PluginScope) -> Result<Vec<String>, AgentError> {
        let mut args = vec![verb.to_string(), source_operand(source)?];
        match scope {
            PluginScope::User => {}
            PluginScope::Project => args.extend(["-l".into(), "--approve".into()]),
            other => {
                return Err(AgentError::Protocol(format!(
                    "pi keeps packages for the user or the project, not in the {other:?} scope"
                )));
            }
        }
        Ok(args)
    }

    pub(crate) fn op_args(op: &PluginOp) -> Result<Vec<String>, AgentError> {
        match op {
            PluginOp::Install { id, scope, .. } => package("install", id, *scope),
            PluginOp::Uninstall { id, scope } => package("remove", id, *scope),
            PluginOp::Update { id, scope, .. } => {
                let mut args = vec![
                    "update".to_string(),
                    "--extension".to_string(),
                    source_operand(id)?,
                ];
                if *scope == PluginScope::Project {
                    args.push("--approve".into());
                }
                Ok(args)
            }
            PluginOp::SetEnabled { .. } => Err(AgentError::Protocol(
                "pi enables package resources only in its `pi config` TUI".into(),
            )),
            PluginOp::AddMarketplace { .. } | PluginOp::RemoveMarketplace { .. } => Err(
                AgentError::Protocol("pi installs packages by source, without marketplaces".into()),
            ),
        }
    }

    pub(super) fn source_operand(value: &str) -> Result<String, AgentError> {
        if value.trim().is_empty() || value.starts_with('-') {
            return Err(AgentError::Protocol(format!(
                "refusing to pass {value:?} as a package source"
            )));
        }
        Ok(value.to_string())
    }
}

pub(crate) mod opencode {
    use super::pi::source_operand;
    use crate::{AgentError, PluginOp, PluginScope};

    /// `opencode plugin` changes the global configuration only.
    pub(crate) fn op_args(op: &PluginOp) -> Result<Vec<String>, AgentError> {
        let (verb, id, scope) = match op {
            PluginOp::Install { id, scope, .. } => ("add", id, scope),
            PluginOp::Uninstall { id, scope } => ("remove", id, scope),
            PluginOp::Update { id, scope, .. } => ("update", id, scope),
            PluginOp::SetEnabled { .. } => {
                return Err(AgentError::Protocol(
                    "`opencode plugin` has no way to disable a plugin".into(),
                ));
            }
            PluginOp::AddMarketplace { .. } | PluginOp::RemoveMarketplace { .. } => {
                return Err(AgentError::Protocol(
                    "OpenCode installs plugins by package, without marketplaces".into(),
                ));
            }
        };
        if *scope != PluginScope::User {
            return Err(AgentError::Protocol(
                "`opencode plugin` changes the global configuration only".into(),
            ));
        }
        Ok(vec!["plugin".into(), verb.into(), source_operand(id)?])
    }
}

pub(crate) mod antigravity {
    use super::pi::source_operand;
    use crate::{AgentError, PluginOp, PluginScope};

    pub(crate) fn op_args(op: &PluginOp) -> Result<Vec<String>, AgentError> {
        let user_only = |scope: PluginScope| match scope {
            PluginScope::User => Ok(()),
            other => Err(AgentError::Protocol(format!(
                "Antigravity manages plugins for the user only, not in the {other:?} scope"
            ))),
        };
        match op {
            PluginOp::Install { id, scope, .. } => {
                user_only(*scope)?;
                Ok(vec!["plugin".into(), "install".into(), source_operand(id)?])
            }
            PluginOp::Uninstall { id, scope } => {
                user_only(*scope)?;
                Ok(vec!["plugin".into(), "uninstall".into(), name(id)?])
            }
            PluginOp::SetEnabled { id, scope, enabled } => {
                user_only(*scope)?;
                let verb = if *enabled { "enable" } else { "disable" };
                Ok(vec!["plugin".into(), verb.into(), name(id)?])
            }
            PluginOp::Update { .. } => Err(AgentError::Protocol(
                "`agy plugin` has no update command".into(),
            )),
            PluginOp::AddMarketplace { .. } | PluginOp::RemoveMarketplace { .. } => Err(
                AgentError::Protocol(
                    "Antigravity installs plugins from the official marketplace, GitHub URLs or local paths"
                        .into(),
                ),
            ),
        }
    }

    fn name(id: &str) -> Result<String, AgentError> {
        let base = match id.rsplit_once('@') {
            Some((name, _)) if !name.is_empty() => name,
            _ => id,
        };
        source_operand(base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PluginScope;

    #[test]
    fn the_command_shown_is_the_one_run_under_the_profiles_cli() {
        let install = PluginOp::Install {
            id: "alpha@tcode-probe".into(),
            scope: PluginScope::Project,
            accept_command: None,
        };
        assert_eq!(
            plugin_op_command(ProviderKind::ClaudeCode, None, &install).as_deref(),
            Some("claude plugin install alpha@tcode-probe --scope project --json")
        );
        assert_eq!(
            plugin_op_command(
                ProviderKind::ClaudeCode,
                Some(Path::new("/opt/my tools/claude")),
                &install
            )
            .as_deref(),
            Some("'/opt/my tools/claude' plugin install alpha@tcode-probe --scope project --json")
        );
        // Grok installs for the user only, so a project install runs nothing.
        assert_eq!(plugin_op_command(ProviderKind::Grok, None, &install), None);
        let user = PluginOp::Install {
            id: "alpha@tcode-probe".into(),
            scope: PluginScope::User,
            accept_command: None,
        };
        assert_eq!(
            plugin_op_command(ProviderKind::Grok, None, &user).as_deref(),
            Some("grok plugin install alpha@tcode-probe")
        );
        assert_eq!(
            plugin_op_command(ProviderKind::Antigravity, None, &user).as_deref(),
            Some("agy plugin install alpha@tcode-probe")
        );
        assert_eq!(
            plugin_op_command(
                ProviderKind::Antigravity,
                None,
                &PluginOp::SetEnabled {
                    id: "alpha@antigravity-plugins-official".into(),
                    scope: PluginScope::User,
                    enabled: false,
                }
            )
            .as_deref(),
            Some("agy plugin disable alpha")
        );
        assert_eq!(plugin_op_command(ProviderKind::Cursor, None, &user), None);
    }
}
