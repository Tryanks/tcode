use std::path::PathBuf;

use crate::plugin_command::{
    antigravity::op_args,
    cli::{self, args},
};
use crate::{
    AgentError, DeclaredComponents, PluginAction, PluginContext, PluginInstallation, PluginListing,
    PluginOp, PluginOpOutcome, PluginScope, PluginSource, PluginSourceKind, ProviderKind,
    ProviderPluginEntry, Tri,
};

pub(crate) async fn list(context: &PluginContext) -> Result<PluginListing, AgentError> {
    let stdout = cli::run(
        ProviderKind::Antigravity,
        "agy",
        context,
        &args(&["plugin", "list", "--json"]),
        &[],
    )
    .await?
    .into_stdout()?;
    Ok(listing(parse_listed(&stdout)?))
}

pub(crate) async fn run(
    context: &PluginContext,
    op: &PluginOp,
) -> Result<PluginOpOutcome, AgentError> {
    let argv = op_args(op)?;
    let output = cli::run(ProviderKind::Antigravity, "agy", context, &argv, &[]).await?;
    if output.success || !matches!(op, PluginOp::Install { .. }) {
        return output.into_done_outcome();
    }
    match super::other_signed_in_env(context.binary_path.clone(), &context.launch_env).await {
        Some(launch_env) => {
            let context = PluginContext {
                launch_env,
                ..context.clone()
            };
            cli::run(ProviderKind::Antigravity, "agy", &context, &argv, &[])
                .await?
                .into_done_outcome()
        }
        None => output.into_done_outcome(),
    }
}

crate::wire::wire_types! {
    struct Listed @camel {
        name: String, ? enabled: bool, ? version: String, ? source: String, ? path: PathBuf,
        ? description: String, ? skills: Vec<String>, ? agents: Vec<String>,
        ? hooks: Vec<String>, ? mcp_servers: Vec<String>
    }
}

fn parse_listed(stdout: &str) -> Result<Vec<Listed>, AgentError> {
    if stdout.trim().is_empty() {
        return Ok(Vec::new());
    }
    cli::parse_json(stdout, "agy plugin list --json")
}

fn listing(listed: Vec<Listed>) -> PluginListing {
    let mut entries: Vec<ProviderPluginEntry> = listed
        .into_iter()
        .map(|row| {
            let source_kind = match row.source.as_deref() {
                Some("antigravity-plugins-official") => PluginSourceKind::Official,
                Some(source) if source.starts_with("http://") || source.starts_with("https://") => {
                    PluginSourceKind::Git
                }
                Some(source) if source.starts_with('/') || source.starts_with('.') => {
                    PluginSourceKind::LocalPath
                }
                Some(_) => PluginSourceKind::ThirdParty,
                None => PluginSourceKind::Unknown,
            };
            let enabled = row.enabled.map(Tri::from).unwrap_or_default();
            let mut actions = Vec::new();
            cli::push_enable_actions(enabled, PluginScope::User, &mut actions);
            actions.push(PluginAction::Uninstall {
                scope: PluginScope::User,
            });
            let id = match row.source.as_deref() {
                Some(marketplace) if source_kind == PluginSourceKind::Official => {
                    format!("{}@{marketplace}", row.name)
                }
                _ => row.name.clone(),
            };
            ProviderPluginEntry {
                id,
                name: row.name,
                description: row.description,
                version: row.version.clone(),
                source: PluginSource {
                    marketplace: row.source.filter(|_| {
                        matches!(
                            source_kind,
                            PluginSourceKind::Official | PluginSourceKind::ThirdParty
                        )
                    }),
                    kind: source_kind,
                },
                installations: vec![PluginInstallation {
                    scope: PluginScope::User,
                    location: row.path,
                    version: row.version,
                    scope_enabled: row.enabled,
                    other_project: false,
                }],
                enabled,
                declared: Some(DeclaredComponents {
                    skills: row.skills,
                    agents: row.agents,
                    hooks: row.hooks,
                    mcp_servers: row.mcp_servers,
                    ..DeclaredComponents::default()
                }),
                actions,
                ..ProviderPluginEntry::default()
            }
        })
        .collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    PluginListing {
        entries,
        marketplaces: Vec::new(),
        marketplace_actions: Vec::new(),
        errors: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_plugins_map_enabled_state_sources_and_components() {
        let json = r#"[
            {
                "name": "sample-official",
                "enabled": true,
                "version": "1.2.3",
                "source": "antigravity-plugins-official",
                "path": "/home/me/.gemini/config/plugins/sample-official",
                "skills": ["skill-a", "skill-b"],
                "agents": ["helper"],
                "mcpServers": ["srv"]
            },
            {
                "name": "sample-local",
                "enabled": false,
                "version": "0.1.0",
                "source": "/work/my-plugin",
                "path": "/home/me/.gemini/config/plugins/sample-local"
            }
        ]"#;
        let result = listing(parse_listed(json).unwrap());
        assert_eq!(result.entries.len(), 2);

        let local = &result.entries[0];
        assert_eq!(local.name, "sample-local");
        assert_eq!(local.enabled, Tri::No);
        assert_eq!(local.source.kind, PluginSourceKind::LocalPath);
        assert_eq!(
            local.actions,
            vec![
                PluginAction::Enable {
                    scope: PluginScope::User
                },
                PluginAction::Uninstall {
                    scope: PluginScope::User
                }
            ]
        );

        let official = &result.entries[1];
        assert_eq!(official.id, "sample-official@antigravity-plugins-official");
        assert_eq!(official.enabled, Tri::Yes);
        assert_eq!(official.source.kind, PluginSourceKind::Official);
        let declared = official.declared.as_ref().unwrap();
        assert_eq!(
            declared.skills.as_deref(),
            Some(&["skill-a".to_string(), "skill-b".to_string()][..])
        );
        assert_eq!(
            declared.mcp_servers.as_deref(),
            Some(&["srv".to_string()][..])
        );
    }
}
