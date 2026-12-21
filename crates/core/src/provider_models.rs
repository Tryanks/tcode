use agent::{ModelSpec, OptionDescriptor, OptionRole, OptionSelection, Speed};
use serde_json::Value;

use crate::settings::ProviderSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelCapability {
    FastMode,
    Thinking,
    Reasoning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModel {
    pub id: String,
    pub name: String,
    pub favorite: bool,
    pub hidden: bool,
    pub custom: bool,
    pub capabilities: Vec<ModelCapability>,
}

fn capabilities(spec: &ModelSpec) -> Vec<ModelCapability> {
    let mut out = Vec::new();
    for option in &spec.options {
        let (OptionDescriptor::Select { role, .. } | OptionDescriptor::Boolean { role, .. }) =
            option;
        let capability = match role {
            OptionRole::Speed => ModelCapability::FastMode,
            OptionRole::Thinking => ModelCapability::Thinking,
            OptionRole::Effort => ModelCapability::Reasoning,
            _ => continue,
        };
        if !out.contains(&capability) {
            out.push(capability);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastMode {
    pub option_id: String,
    off: Value,
    fast: Value,
    ultra: Option<Value>,
    default_level: FastLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastLevel {
    Off,
    Fast,
    Ultra,
}

impl FastMode {
    pub fn of(spec: &ModelSpec) -> Option<Self> {
        spec.options.iter().find_map(|option| match option {
            OptionDescriptor::Boolean {
                id,
                default_value,
                role: OptionRole::Speed,
                ..
            } => Some(Self {
                option_id: id.clone(),
                off: Value::Bool(false),
                fast: Value::Bool(true),
                ultra: None,
                default_level: if *default_value {
                    FastLevel::Fast
                } else {
                    FastLevel::Off
                },
            }),
            OptionDescriptor::Select {
                id,
                options,
                default_value,
                role: OptionRole::Speed,
                ..
            } => {
                let fast = options
                    .iter()
                    .find(|choice| choice.speed == Some(Speed::Fast))?;
                let ultra = options
                    .iter()
                    .find(|choice| choice.speed == Some(Speed::Ultrafast));
                let off = options.iter().find(|choice| choice.speed.is_none())?;
                let default = default_value.as_deref();
                let default_level = if default == Some(fast.value.as_str()) {
                    FastLevel::Fast
                } else if ultra.is_some_and(|ultra| default == Some(ultra.value.as_str())) {
                    FastLevel::Ultra
                } else {
                    FastLevel::Off
                };
                let off = match (default_level, default) {
                    (FastLevel::Off, Some(tier)) => tier.to_owned(),
                    _ => off.value.clone(),
                };
                Some(Self {
                    option_id: id.clone(),
                    off: Value::String(off),
                    fast: Value::String(fast.value.clone()),
                    ultra: ultra.map(|ultra| Value::String(ultra.value.clone())),
                    default_level,
                })
            }
            _ => None,
        })
    }

    pub fn level(&self, selections: &[OptionSelection]) -> FastLevel {
        let Some(selection) = selections
            .iter()
            .find(|selection| selection.id == self.option_id)
        else {
            return self.default_level;
        };
        if selection.value == self.fast {
            FastLevel::Fast
        } else if self.ultra.as_ref() == Some(&selection.value) {
            FastLevel::Ultra
        } else {
            FastLevel::Off
        }
    }

    pub fn next(&self, level: FastLevel) -> FastLevel {
        match level {
            FastLevel::Off => FastLevel::Fast,
            FastLevel::Fast if self.ultra.is_some() => FastLevel::Ultra,
            FastLevel::Fast | FastLevel::Ultra => FastLevel::Off,
        }
    }

    pub fn value(&self, level: FastLevel) -> Value {
        match level {
            FastLevel::Off => self.off.clone(),
            FastLevel::Fast => self.fast.clone(),
            FastLevel::Ultra => self.ultra.clone().unwrap_or_else(|| self.fast.clone()),
        }
    }
}

pub fn resolve_models(
    catalog: &[ModelSpec],
    settings: &ProviderSettings,
    favorites: &[String],
) -> Vec<ResolvedModel> {
    let is_favorite = |id: &str| favorites.iter().any(|f| f == id);
    let is_hidden = |id: &str| settings.hidden_models.iter().any(|h| h == id);
    let mut rows: Vec<_> = catalog
        .iter()
        .map(|spec| ResolvedModel {
            id: spec.id.clone(),
            name: spec.display_name.clone(),
            favorite: is_favorite(&spec.id),
            hidden: is_hidden(&spec.id),
            custom: false,
            capabilities: capabilities(spec),
        })
        .collect();
    for slug in &settings.custom_models {
        if rows.iter().any(|row| &row.id == slug) {
            continue;
        }
        rows.push(ResolvedModel {
            id: slug.clone(),
            name: slug.clone(),
            favorite: is_favorite(slug),
            hidden: is_hidden(slug),
            custom: true,
            capabilities: Vec::new(),
        });
    }
    rows.sort_by_key(|row| !row.favorite);
    rows
}

pub fn set_model_shown(hidden_models: &mut Vec<String>, model: String, shown: bool) {
    hidden_models.retain(|hidden| *hidden != model);
    if !shown {
        hidden_models.push(model);
    }
}

pub fn picker_models(
    catalog: &[ModelSpec],
    settings: &ProviderSettings,
    favorites: &[String],
) -> Vec<ResolvedModel> {
    resolve_models(catalog, settings, favorites)
        .into_iter()
        .filter(|row| !row.hidden)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlugError {
    Empty,
    AlreadyBuiltIn,
    AlreadySaved,
}

pub fn validate_slug(
    raw: &str,
    catalog: &[ModelSpec],
    settings: &ProviderSettings,
) -> Result<String, SlugError> {
    let slug = raw.trim();
    if slug.is_empty() {
        return Err(SlugError::Empty);
    }
    if catalog.iter().any(|spec| spec.id == slug) {
        return Err(SlugError::AlreadyBuiltIn);
    }
    if settings.custom_models.iter().any(|model| model == slug) {
        return Err(SlugError::AlreadySaved);
    }
    Ok(slug.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent::{OptionDescriptor, SelectOption};

    fn spec(id: &str, name: &str) -> ModelSpec {
        ModelSpec {
            id: id.into(),
            display_name: name.into(),
            is_default: false,
            options: Vec::new(),
            hears: false,
        }
    }
    fn catalog() -> Vec<ModelSpec> {
        vec![
            spec("opus", "Opus"),
            spec("sonnet", "Sonnet"),
            spec("haiku", "Haiku"),
        ]
    }
    fn bool_opt(role: OptionRole, id: &str, label: &str) -> OptionDescriptor {
        OptionDescriptor::Boolean {
            role,
            apply: Default::default(),
            recommended: None,
            permissive: None,
            id: id.into(),
            label: label.into(),
            default_value: false,
        }
    }
    fn sel_choice(value: &str, label: &str, speed: Option<Speed>) -> SelectOption {
        SelectOption {
            unavailable: None,
            value: value.into(),
            label: label.into(),
            description: None,
            speed,
            summary: None,
            approval: None,
            apply: None,
        }
    }
    fn sel_opt(
        role: OptionRole,
        id: &str,
        label: &str,
        opts: Vec<SelectOption>,
        default: Option<&str>,
    ) -> OptionDescriptor {
        OptionDescriptor::Select {
            role,
            apply: Default::default(),
            recommended: None,
            permissive: None,
            id: id.into(),
            label: label.into(),
            options: opts,
            default_value: default.map(str::to_owned),
            minimum: None,
        }
    }

    #[test]
    fn model_preferences_keep_catalog_order_and_hidden_rows_out_of_the_picker() {
        let mut models = catalog();
        models[1].options = vec![
            bool_opt(OptionRole::Thinking, "thinking", "Thinking"),
            sel_opt(
                OptionRole::Effort,
                "reasoningEffort",
                "Reasoning",
                vec![sel_choice("high", "High", None)],
                None,
            ),
        ];
        let settings = ProviderSettings {
            custom_models: vec!["custom".into(), "hidden-custom".into()],
            hidden_models: vec!["opus".into(), "hidden-custom".into()],
            ..Default::default()
        };
        for (favorites, expected) in [
            (vec![], vec!["sonnet", "haiku", "custom"]),
            (
                vec!["haiku".into(), "sonnet".into()],
                vec!["sonnet", "haiku", "custom"],
            ),
            (
                vec![
                    "custom".into(),
                    "haiku".into(),
                    "opus".into(),
                    "missing".into(),
                ],
                vec!["haiku", "custom", "sonnet"],
            ),
        ] {
            let all = resolve_models(&models, &settings, &favorites);
            assert_eq!(all.len(), 5);
            for row in &all {
                assert_eq!(row.hidden, settings.hidden_models.contains(&row.id));
                assert_eq!(row.favorite, favorites.contains(&row.id));
                assert_eq!(
                    row.custom,
                    matches!(row.id.as_str(), "custom" | "hidden-custom")
                );
                if row.custom {
                    assert_eq!(row.name, row.id);
                }
            }
            let picker = picker_models(&models, &settings, &favorites);
            assert_eq!(
                picker.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
                expected
            );
            for rows in [&all, &picker] {
                assert_eq!(
                    rows.iter().find(|r| r.id == "sonnet").unwrap().capabilities,
                    [ModelCapability::Thinking, ModelCapability::Reasoning]
                );
            }
        }
    }

    #[test]
    fn validates_custom_slugs() {
        let settings = ProviderSettings {
            custom_models: vec!["already".into()],
            ..Default::default()
        };
        assert_eq!(
            validate_slug("  ", &catalog(), &settings),
            Err(SlugError::Empty)
        );
        assert_eq!(
            validate_slug("opus", &catalog(), &settings),
            Err(SlugError::AlreadyBuiltIn)
        );
        assert_eq!(
            validate_slug("already", &catalog(), &settings),
            Err(SlugError::AlreadySaved)
        );
        assert_eq!(
            validate_slug("  claude-sonnet-5 ", &catalog(), &settings),
            Ok("claude-sonnet-5".into())
        );
    }

    #[test]
    fn fast_mode_keys_on_a_speed_boolean_or_a_speed_selects_fast_choices() {
        let claude = ModelSpec {
            options: vec![bool_opt(OptionRole::Speed, "fastMode", "Fast Mode")],
            ..spec("opus", "Opus")
        };
        let fast = FastMode::of(&claude).unwrap();
        assert_eq!(fast.level(&[]), FastLevel::Off);
        let on = OptionSelection {
            id: "fastMode".into(),
            value: fast.value(fast.next(FastLevel::Off)),
        };
        assert_eq!(on.value, serde_json::json!(true));
        assert_eq!(fast.level(std::slice::from_ref(&on)), FastLevel::Fast);
        assert_eq!(fast.next(FastLevel::Fast), FastLevel::Off);
        assert_eq!(fast.value(FastLevel::Off), serde_json::json!(false));

        let choices = vec![
            sel_choice("default", "Standard", None),
            sel_choice("priority", "Fast", Some(Speed::Fast)),
            sel_choice("ultrafast", "Ultrafast", Some(Speed::Ultrafast)),
        ];
        let codex = ModelSpec {
            options: vec![sel_opt(
                OptionRole::Speed,
                "serviceTier",
                "Service Tier",
                choices,
                Some("default"),
            )],
            ..spec("gpt-6-astra", "GPT-6 Astra")
        };
        let fast = FastMode::of(&codex).unwrap();
        let select = |v: &str| {
            [OptionSelection {
                id: "serviceTier".into(),
                value: serde_json::json!(v),
            }]
        };
        assert_eq!(fast.level(&[]), FastLevel::Off);
        assert_eq!(fast.value(FastLevel::Fast), serde_json::json!("priority"));
        assert_eq!(fast.level(&select("priority")), FastLevel::Fast);
        assert_eq!(fast.next(FastLevel::Fast), FastLevel::Ultra);
        assert_eq!(fast.value(FastLevel::Ultra), serde_json::json!("ultrafast"));
        assert_eq!(fast.level(&select("ultrafast")), FastLevel::Ultra);
        assert_eq!(fast.next(FastLevel::Ultra), FastLevel::Off);
        assert_eq!(fast.value(FastLevel::Off), serde_json::json!("default"));

        let plain = ModelSpec {
            options: vec![sel_opt(
                OptionRole::Effort,
                "reasoningEffort",
                "Reasoning",
                vec![sel_choice("high", "High", None)],
                None,
            )],
            ..spec("fable", "Fable")
        };
        assert_eq!(FastMode::of(&plain), None);
    }
}
