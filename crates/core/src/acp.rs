use agent::AcpLaunch;
use serde::{Deserialize, Deserializer};

use crate::settings::EnvVar;

crate::serde_types! {
    pub struct InstalledAcpAgent {
        id: String,
        name: String,
        = version: String,
        = icon: Option<String>,
        launch: AcpLaunch,
        + enabled: bool,
        #[serde(deserialize_with = "env_rows")]
        = env: Vec<EnvVar>,
        = launch_args: Option<String>,
        ? hidden_models: Vec<String>,
    }

    pub enum AcpAgentPatch @eq @tag("kind") {
        SetEnabled { enabled: bool },
        SetLaunchArgs { launch_args: Option<String> },
        SetEnv { env: Vec<EnvVar> },
        SetHiddenModels { hidden_models: Vec<String> },
    }
}

fn env_rows<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<EnvVar>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Row {
        Var(EnvVar),
        Pair(String, String),
    }
    Ok(Vec::<Row>::deserialize(deserializer)?
        .into_iter()
        .map(|row| match row {
            Row::Var(var) => var,
            Row::Pair(name, value) => EnvVar {
                name,
                value,
                sensitive: false,
            },
        })
        .collect())
}

impl InstalledAcpAgent {
    pub fn offered_for_new_sessions(&self) -> bool {
        !agent::HIDDEN_ACP_AGENT_IDS.contains(&self.id.as_str())
    }

    pub fn extra_args(&self) -> Result<Vec<String>, String> {
        self.launch_args
            .as_deref()
            .map_or(Ok(Vec::new()), crate::settings::split_args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_saved_with_variable_pairs_loads_them_as_rows() {
        let agent: InstalledAcpAgent = serde_json::from_str(
            r#"{"id":"gemini","name":"Gemini CLI","launch":{"kind":"custom","command":"gemini","args":[],"env":[]},
                "env":[["GEMINI_MODEL","gemini-3-pro"],["A","b=c"]]}"#,
        )
        .unwrap();
        assert!(agent.hidden_models.is_empty());
        assert_eq!(
            agent.env,
            vec![
                EnvVar {
                    name: "GEMINI_MODEL".into(),
                    value: "gemini-3-pro".into(),
                    sensitive: false,
                },
                EnvVar {
                    name: "A".into(),
                    value: "b=c".into(),
                    sensitive: false,
                },
            ]
        );
    }
}
