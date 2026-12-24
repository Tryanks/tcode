use agent::{DualRole, EFFORT_OPTION_ID, ProviderKind};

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
    pub enum CollaborationKind @copy @eq @snake {
        Team,
        Dual,
    }

    pub struct Collaboration @eq {
        id: String,
        name: String,
        ? kind: Option<CollaborationKind>,
        lead: ModelRef,
        ? lead_effort: Option<String>,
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

impl Collaboration {
    pub fn is_dual(&self) -> bool {
        self.kind == Some(CollaborationKind::Dual)
    }

    pub fn dual_models(&self) -> Option<(&ModelRef, &ModelRef)> {
        let [executor] = self.members.as_slice() else {
            return None;
        };
        self.is_dual().then_some((&self.lead, &executor.model))
    }

    pub fn dual_effort(&self, role: DualRole) -> Option<&str> {
        match role {
            DualRole::Lead => self.lead_effort.as_deref(),
            DualRole::Executor => self.members.first()?.efforts.first().map(String::as_str),
        }
    }

    pub(crate) fn saved_over(mut self, held: Option<&Self>) -> Result<Self, &'static str> {
        if self.kind.is_none()
            && let Some(held) = held
        {
            self.kind = held.kind;
            self.lead_effort.clone_from(&held.lead_effort);
        }
        if self.is_dual() && self.members.len() != 1 {
            return Err("A Dual scheme has exactly one executing model.");
        }
        Ok(self)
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
        "Research how the model {model_name} (id `{model_id}`, run through {harness} on the account {account}) is best used, and write its guide for Tcode.\n\n\
         The guide is read by another model, which hands this one work as a subagent and has to know how to get the best out of it.\n\n\
         1. Find what the model's maker publishes about it: its model card, its release notes, its prompting or usage guide, its pricing. Use primary sources (the maker's own site and documentation), search for them, and read them. If the maker published nothing about this exact model, say so and write only what the sources you did find support.\n\
         2. Write the guide in English, as a few short paragraphs or a short list, covering: what kinds of work to give the model and what to keep from it; how to brief it; which reasoning effort or other option to start it with, where the maker gives guidance; and its speed and cost next to its maker's other models, where the sources say. End it with a \"Sources:\" list of the pages it rests on. State only what the sources support; no marketing language.\n\
         3. Store it with the tcode_control tool `set_model_guide`, which this thread was given for this model.\n\
         4. Reply with the guide you stored.",
        model_id = model.model,
        harness = model.provider.display_name(),
    )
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
    fn a_save_that_names_no_kind_keeps_a_dual_scheme() {
        let scheme = |value: serde_json::Value| serde_json::from_value::<Collaboration>(value);
        let held = scheme(serde_json::json!({
            "id": "pair", "name": "Pair", "kind": "dual", "lead_effort": "high",
            "lead": {"provider": "claude_code", "model": "strong"},
            "members": [{"id": "m1", "provider": "codex", "model": "fast"}],
        }))
        .unwrap();
        let renamed = scheme(serde_json::json!({
            "id": "pair", "name": "Renamed",
            "lead": {"provider": "claude_code", "model": "strong"},
            "members": [{"id": "m1", "provider": "codex", "model": "fast"}],
        }))
        .unwrap()
        .saved_over(Some(&held))
        .unwrap();
        assert!(renamed.is_dual());
        assert_eq!(renamed.dual_effort(DualRole::Lead), Some("high"));

        let alone = Collaboration {
            members: Vec::new(),
            ..held
        };
        assert!(alone.saved_over(None).is_err());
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
