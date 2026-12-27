use std::path::Path;

use crate::{AgentError, PluginOp, PluginScope, ProviderKind};

pub fn plugin_op_command(
    provider: ProviderKind,
    program: Option<&Path>,
    op: &PluginOp,
) -> Option<String> {
    let (default, argv) = match provider {
        ProviderKind::ClaudeCode => ("claude", claude::op_args(op).ok()?),
        ProviderKind::Grok => ("grok", grok::op_args(op).ok()?),
        ProviderKind::Antigravity => ("agy", antigravity::op_args(op).ok()?),
        ProviderKind::Codex => ("codex", codex_request(op)?),
        ProviderKind::Pi => ("pi", pi::op_args(op).ok()?),
        ProviderKind::OpenCode => ("opencode", opencode::op_args(op).ok()?),
        ProviderKind::Cursor | ProviderKind::Acp => return None,
    };
    let program = program.map_or_else(|| default.to_string(), |path| path.display().to_string());
    Some(shell_words::join(std::iter::once(program).chain(argv)))
}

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

#[cfg_attr(not(feature = "process"), allow(dead_code))]
pub(crate) fn marketplace_remove_actions(
    marketplaces: &[crate::ProviderPluginMarketplace],
    entries: &[crate::ProviderPluginEntry],
) -> Vec<crate::MarketplaceAction> {
    let mut actions = vec![crate::MarketplaceAction::Add];
    for marketplace in marketplaces {
        actions.push(crate::MarketplaceAction::Remove {
            marketplace: marketplace.name.clone(),
            uninstalls: entries
                .iter()
                .filter(|entry| {
                    !entry.installations.is_empty()
                        && entry.source.marketplace.as_deref() == Some(marketplace.name.as_str())
                })
                .map(|entry| entry.id.clone())
                .collect(),
        });
    }
    actions
}

#[cfg(feature = "process")]
pub(crate) mod cli {
    use crate::{AgentError, PluginContext, PluginOpOutcome, ProviderKind};

    pub(crate) const DETAILS_CONCURRENCY: usize = 4;

    pub(crate) async fn fetch_details<K, F, Fut>(
        keys: &[K],
        fetch: F,
    ) -> Vec<(K, Result<String, AgentError>)>
    where
        K: Clone + Send + 'static,
        F: Fn(K) -> Fut,
        Fut: std::future::Future<Output = Result<String, AgentError>> + Send + 'static,
    {
        let mut results = Vec::with_capacity(keys.len());
        for chunk in keys.chunks(DETAILS_CONCURRENCY) {
            let tasks: Vec<_> = chunk
                .iter()
                .cloned()
                .map(|key| {
                    let fut = fetch(key.clone());
                    smol::spawn(async move { (key, fut.await) })
                })
                .collect();
            for task in tasks {
                results.push(task.await);
            }
        }
        results
    }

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
            Ok(done_message(&self.into_stdout()?))
        }
    }

    pub(crate) fn done_message(message: &str) -> PluginOpOutcome {
        let message = message.trim();
        PluginOpOutcome::Done {
            diagnostics: (!message.is_empty())
                .then(|| ("message".into(), message.to_string()))
                .into_iter()
                .collect(),
        }
    }

    pub(crate) fn parse_json<T: serde::de::DeserializeOwned>(
        stdout: &str,
        cmd: &str,
    ) -> Result<T, AgentError> {
        serde_json::from_str(stdout.trim())
            .map_err(|error| AgentError::Protocol(format!("unexpected `{cmd}` output: {error}")))
    }

    pub(crate) fn apply_detail<T>(
        entry: &mut crate::ProviderPluginEntry,
        res: Result<T, AgentError>,
        apply: impl FnOnce(&mut crate::ProviderPluginEntry, T),
    ) {
        match res {
            Ok(value) => apply(entry, value),
            Err(error) => entry
                .diagnostics
                .push(("details_error".into(), crate::native_message(&error))),
        }
    }

    pub(crate) fn push_enable_actions(
        enabled: crate::Tri,
        scope: crate::PluginScope,
        actions: &mut Vec<crate::PluginAction>,
    ) {
        if enabled != crate::Tri::Yes {
            actions.push(crate::PluginAction::Enable { scope });
        }
        if enabled != crate::Tri::No {
            actions.push(crate::PluginAction::Disable { scope });
        }
    }

    pub(crate) fn args(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_string()).collect()
    }

    #[test]
    fn plugin_command_uses_the_project_directory_and_isolates_the_session() {
        let context = PluginContext {
            binary_path: Some("/opt/claude/bin/claude".into()),
            launch_env: crate::LaunchEnv {
                env: Vec::new(),
                home: Some("/tmp/isolated/.claude".into()),
            },
            cwd: std::env::temp_dir(),
            project: true,
        };
        let command = command(
            ProviderKind::ClaudeCode,
            "claude",
            &context,
            &[],
            &["CLAUDECODE"],
        )
        .unwrap();
        assert_eq!(command.get_current_dir(), Some(context.cwd.as_path()));
        let envs: Vec<_> = command.get_envs().collect();
        assert!(envs.contains(&("CLAUDECODE".as_ref(), None)));
        assert!(envs.contains(&(
            "CLAUDE_CONFIG_DIR".as_ref(),
            Some("/tmp/isolated/.claude".as_ref())
        )));
        assert!(!envs.iter().any(|(key, _)| *key == "HOME"));
    }

    fn command(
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

    pub(crate) fn operand(value: &str) -> Result<String, AgentError> {
        super::operand_for(value, "to `claude plugin`", false)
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

    pub(crate) fn op_args(op: &PluginOp) -> Result<Vec<String>, AgentError> {
        let plugin = |verb: &str, target: String, scope: PluginScope| {
            super::require_user_scope(scope, "Grok installs plugins for the user only")?;
            Ok(vec!["plugin".into(), verb.into(), target])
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
        operand(super::split_plugin_id(id))
    }

    pub(crate) fn operand(value: &str) -> Result<String, AgentError> {
        super::operand_for(value, "to `grok plugin`", false)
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
        super::operand_for(value, "as a package source", true)
    }
}

pub(crate) mod opencode {
    use super::pi::source_operand;
    use crate::{AgentError, PluginOp, PluginScope};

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
    use crate::{AgentError, PluginOp};

    pub(crate) fn op_args(op: &PluginOp) -> Result<Vec<String>, AgentError> {
        match op {
            PluginOp::Update { .. } => Err(AgentError::Protocol(
                "`agy plugin` has no update command".into(),
            )),
            PluginOp::AddMarketplace { .. } | PluginOp::RemoveMarketplace { .. } => Err(
                AgentError::Protocol(
                    "Antigravity installs plugins from the official marketplace, GitHub URLs or local paths"
                        .into(),
                ),
            ),
            PluginOp::Install { id, scope, .. } => {
                super::require_user_scope(*scope, "Antigravity manages plugins for the user only")?;
                Ok(vec!["plugin".into(), "install".into(), source_operand(id)?])
            }
            PluginOp::Uninstall { id, scope } => {
                super::require_user_scope(*scope, "Antigravity manages plugins for the user only")?;
                Ok(vec!["plugin".into(), "uninstall".into(), name(id)?])
            }
            PluginOp::SetEnabled { id, scope, enabled } => {
                super::require_user_scope(*scope, "Antigravity manages plugins for the user only")?;
                let verb = if *enabled { "enable" } else { "disable" };
                Ok(vec!["plugin".into(), verb.into(), name(id)?])
            }
        }
    }

    fn name(id: &str) -> Result<String, AgentError> {
        source_operand(super::split_plugin_id(id))
    }
}

fn operand_for(value: &str, what: &str, trim: bool) -> Result<String, AgentError> {
    let invalid = if trim {
        value.trim().is_empty()
    } else {
        value.is_empty()
    };
    if invalid || value.starts_with('-') {
        return Err(AgentError::Protocol(format!(
            "refusing to pass {value:?} {what}"
        )));
    }
    Ok(value.to_string())
}

pub(crate) fn require_user_scope(scope: PluginScope, prefix: &str) -> Result<(), AgentError> {
    match scope {
        PluginScope::User => Ok(()),
        other => Err(AgentError::Protocol(format!(
            "{prefix}, not in the {other:?} scope"
        ))),
    }
}

#[cfg(all(test, feature = "process"))]
pub(crate) mod test_helpers {
    pub(crate) fn fixture(provider: &str, name: &str) -> String {
        let path = format!(
            "{}/tests/fixtures/plugins/{provider}/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    pub(crate) fn output(stdout: &str, stderr: &str, success: bool) -> super::cli::CliOutput {
        super::cli::CliOutput {
            success,
            status: if success {
                "exit status: 0"
            } else {
                "exit status: 1"
            }
            .into(),
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }
}

fn split_plugin_id(id: &str) -> &str {
    match id.rsplit_once('@') {
        Some((name, _)) if !name.is_empty() => name,
        _ => id,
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
