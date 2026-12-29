use super::*;
use agent::{ACP_MODEL_OPTION_ID, ModelSpec, OptionDescriptor, OptionDescriptors, OptionIds};
use std::collections::BTreeMap;

const ACP_CONFIG_PREFIX: &str = "acp:cfg:";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub(super) enum OptionValues {
    OneOf(Vec<String>),
    Type(&'static str),
}

const BOOLEAN: OptionValues = OptionValues::Type("boolean");
const STRING: OptionValues = OptionValues::Type("string");

pub(super) type StartOptions = BTreeMap<String, OptionValues>;

control_dtos! {
    pub(super) struct ModelOptions @debug { models: Vec<String>, options: StartOptions }
}

fn described<'a>(
    provider: ProviderKind,
    descriptors: impl IntoIterator<Item = &'a OptionDescriptor>,
) -> StartOptions {
    let mut options = StartOptions::new();
    for descriptor in descriptors {
        let id = descriptor.id();
        if agent::option_governs_approvals(provider, id) {
            continue;
        }
        match descriptor {
            OptionDescriptor::Boolean { .. } => {
                options.insert(id.to_owned(), BOOLEAN);
            }
            OptionDescriptor::Select {
                options: offered, ..
            } => {
                let values = options
                    .entry(id.to_owned())
                    .or_insert_with(|| OptionValues::OneOf(Vec::new()));
                if let OptionValues::OneOf(values) = values {
                    for option in offered.iter().filter(|o| o.unavailable.is_none()) {
                        if !values.contains(&option.value) {
                            values.push(option.value.clone());
                        }
                    }
                }
            }
        }
    }
    options
}

fn unlisted(provider: ProviderKind, options: &mut StartOptions) {
    let caps = provider.caps();
    for ids in [caps.live_option_push, caps.confirmed_options] {
        let OptionIds::Only(ids) = ids else { continue };
        for id in ids {
            if !agent::option_governs_approvals(provider, id) {
                options.entry((*id).to_owned()).or_insert(STRING);
            }
        }
    }
}

impl AppState {
    pub(super) fn options_by_model(
        &self,
        provider: ProviderKind,
    ) -> (StartOptions, Vec<ModelOptions>) {
        let mut groups: Vec<ModelOptions> = Vec::new();
        for spec in self.models_for(provider) {
            let options = described(provider, &spec.options);
            match groups.iter_mut().find(|group| group.options == options) {
                Some(group) => group.models.push(spec.id.clone()),
                None => groups.push(ModelOptions {
                    models: vec![spec.id.clone()],
                    options,
                }),
            }
        }
        let common = (0..groups.len())
            .rev()
            .max_by_key(|index| groups[*index].models.len())
            .map(|index| groups.remove(index).options)
            .unwrap_or_default();
        (common, groups)
    }

    pub(super) fn acp_start_options(&self, agent_id: &str) -> StartOptions {
        let Some(catalog) = self.providers.acp_catalogs.get(agent_id) else {
            return StartOptions::new();
        };
        let mut options = described(ProviderKind::Acp, &catalog.options);
        if !catalog.models.is_empty() {
            let models = catalog.models.iter().map(|model| model.id.clone());
            options.insert(
                ACP_MODEL_OPTION_ID.to_owned(),
                OptionValues::OneOf(models.collect()),
            );
        }
        options
    }

    fn start_options(
        &self,
        provider: ProviderKind,
        acp_agent: Option<&str>,
        model: Option<&str>,
    ) -> StartOptions {
        if let Some(agent_id) = acp_agent {
            return self.acp_start_options(agent_id);
        }
        let specs = self.models_for(provider);
        let own = |spec: &&ModelSpec| Some(spec.id.as_str()) == model && !spec.options.is_empty();
        let mut options = match specs.iter().find(own) {
            Some(spec) if provider.caps().option_descriptors == OptionDescriptors::Catalog => {
                described(provider, &spec.options)
            }
            _ => described(provider, specs.iter().flat_map(|spec| &spec.options)),
        };
        if !options.is_empty() {
            unlisted(provider, &mut options);
        }
        options
    }

    pub(super) fn check_start_options(
        &self,
        provider: ProviderKind,
        acp_agent: Option<&str>,
        model: Option<&str>,
        given: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        let known = self.start_options(provider, acp_agent, model);
        if known.is_empty() {
            return Ok(());
        }
        let wire = provider.caps().option_descriptors == OptionDescriptors::Wire;
        for (id, value) in given {
            let problem = match known.get(id) {
                None if wire && id.starts_with(ACP_CONFIG_PREFIX) => continue,
                None => format!("unknown option {id}"),
                Some(OptionValues::Type("boolean")) if !value.is_boolean() => {
                    format!("option {id} takes true or false, not {value}")
                }
                Some(OptionValues::Type("boolean")) => continue,
                Some(_) if value.is_string() => continue,
                Some(_) if id == agent::context_window::OPTION_ID && value.is_u64() => continue,
                Some(_) => format!("option {id} takes a string, not {value}"),
            };
            return Err(format!(
                "invalid options: {problem}; the options are {}",
                serde_json::to_string(&known).unwrap_or_default()
            ));
        }
        Ok(())
    }
}
