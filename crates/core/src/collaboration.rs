use agent::{EFFORT_OPTION_ID, ProviderKind};

use crate::settings::{Settings, provider_key};

crate::serde_types! {
    pub struct ModelRef @eq @hash {
        provider: ProviderKind,
        ? profile_id: Option<String>,
        model: String,
    }
}

impl ModelRef {
    pub fn profile(&self) -> &str {
        self.profile_id
            .as_deref()
            .unwrap_or_else(|| Settings::builtin_profile_id(self.provider))
    }

    pub fn is(&self, provider: ProviderKind, profile_id: Option<&str>, model: &str) -> bool {
        self.provider == provider
            && self.profile()
                == profile_id.unwrap_or_else(|| Settings::builtin_profile_id(provider))
            && self.model == model
    }
}

crate::serde_types! {
    pub struct CollaborationMember @eq {
        id: String,
        #[serde(flatten)]
        model: ModelRef,
        ? mandate: String,
        ? efforts: Vec<String>,
    }
}

impl CollaborationMember {
    pub fn effort<'a>(&'a self, asked: Option<&'a str>) -> Result<Option<&'a str>, &'a [String]> {
        match (self.efforts.as_slice(), asked) {
            ([], asked) => Ok(asked),
            (allowed, Some(asked)) if allowed.iter().any(|effort| effort == asked) => {
                Ok(Some(asked))
            }
            ([only], None) => Ok(Some(only)),
            (allowed, _) => Err(allowed),
        }
    }
}

crate::serde_types! {
    pub struct Collaboration @eq {
        id: String,
        name: String,
        lead: ModelRef,
        ? lead_mandate: String,
        ? members: Vec<CollaborationMember>,
        ? favorite: bool,
    }

    pub struct ModelGuide @eq {
        #[serde(flatten)]
        model: ModelRef,
        ? text: String,
        ? thread_id: Option<String>,
        ? researched_at: Option<u64>,
    }

    pub struct Templates @eq @camel {
        version: u64,
        updated_at: String,
        lead: String,
        roles: Vec<RoleTemplate>,
    }

    pub struct RoleTemplate @eq {
        name: String,
        mandate: String,
    }
}

const BUNDLED_TEMPLATES: &str = include_str!("../../../assets/collaborations/templates.json");

pub const TEMPLATES_URL: &str =
    "https://raw.githubusercontent.com/Tryanks/tcode/main/assets/collaborations/templates.json";

impl Templates {
    const VERSION: u64 = 1;

    pub fn bundled() -> Self {
        Self::parse(BUNDLED_TEMPLATES).expect("the bundled collaboration templates are valid")
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let templates: Self = serde_json::from_str(text).map_err(|error| error.to_string())?;
        if templates.version != Self::VERSION {
            return Err(format!(
                "templates version {} is not one this build reads",
                templates.version
            ));
        }
        if templates.lead.trim().is_empty() {
            return Err("the templates name no mandate for the decision model".into());
        }
        Ok(templates)
    }
}

const BRIEF: &str = include_str!("../../../assets/collaborations/brief.md");

pub fn brief(
    collaboration: &Collaboration,
    default_mandate: &str,
    names: impl Fn(&ModelRef) -> (String, String),
    guide: impl Fn(&ModelRef) -> Option<String>,
) -> String {
    let members = if collaboration.members.is_empty() {
        "The collaboration names no collaborator yet.".to_owned()
    } else {
        collaboration
            .members
            .iter()
            .map(|member| {
                let (model, account) = names(&member.model);
                let profile = match &member.model.profile_id {
                    Some(profile) => format!(", profile \"{profile}\""),
                    None => String::new(),
                };
                let mandate = if member.mandate.trim().is_empty() {
                    "The user wrote no mandate for it."
                } else {
                    member.mandate.trim()
                };
                let guide = guide(&member.model)
                    .map(|guide| guide.trim().to_owned())
                    .filter(|guide| !guide.is_empty())
                    .map(|guide| format!("\n\nHow to use this model:\n\n{guide}"))
                    .unwrap_or_default();
                let quoted = |efforts: &[String]| {
                    efforts
                        .iter()
                        .map(|effort| format!("\"{effort}\""))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let effort = match member.efforts.as_slice() {
                    [] => String::new(),
                    [only] => format!(", options {{\"{EFFORT_OPTION_ID}\": \"{only}\"}}"),
                    several => format!(
                        ", and options {{\"{EFFORT_OPTION_ID}\": …}} set to one of {}, as much as the \
                         piece of work calls for",
                        quoted(several)
                    ),
                };
                format!(
                    "### {model}\n\n{model} on {account}. Start with provider \"{}\"{profile}, model \"{}\"{effort}.\n\nMandate: {mandate}{guide}",
                    provider_key(member.model.provider),
                    member.model.model,
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    let lead_mandate = if collaboration.lead_mandate.trim().is_empty() {
        default_mandate.trim()
    } else {
        collaboration.lead_mandate.trim()
    };
    BRIEF
        .replacen("{name}", &collaboration.name, 1)
        .replacen("{lead_mandate}", lead_mandate, 1)
        .replacen("{members}", &members, 1)
}

pub fn research_prompt(model: &ModelRef, model_name: &str, account: &str) -> String {
    format!(
        include_str!("../../../assets/collaborations/research.md"),
        model_name = model_name,
        model_id = model.model,
        harness = model.provider.display_name(),
        account = account,
    )
    .trim_end()
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_collaboration_reads_back() {
        let stored = serde_json::json!([{
            "id": "delivery",
            "name": "Delivery",
            "lead": {"provider": "claude_code", "model": "claude-fable-5-2"},
            "lead_mandate": "Understand the task.",
            "members": [{
                "id": "m1",
                "provider": "codex",
                "profile_id": "second",
                "model": "gpt-6.1-sol",
                "mandate": "Implements."
            }]
        }]);
        let collaborations: Vec<Collaboration> = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(serde_json::to_value(&collaborations).unwrap(), stored);
    }

    #[test]
    fn the_bundled_templates_are_read() {
        let templates = Templates::bundled();
        assert!(!templates.roles.is_empty());
        assert!(
            Templates::parse(r#"{"version":2,"updatedAt":"2027-01-01","lead":"x","roles":[]}"#)
                .is_err()
        );
    }
}
