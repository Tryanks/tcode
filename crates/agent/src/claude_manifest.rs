#![cfg_attr(not(feature = "process"), allow(dead_code))]

use crate::JsonValueExt as _;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::Value;

use crate::{ModelSpec, OptionDescriptor, OptionSelection, SelectOption};

const BUNDLED: &str = include_str!("claude_model_manifest.json");

const SUPPORTED_VERSION: u64 = 1;

fn option_id(id: &str) -> &str {
    match id {
        "effort" => crate::EFFORT_OPTION_ID,
        other => other,
    }
}

fn option_role(id: &str) -> crate::OptionRole {
    match id {
        "effort" => crate::OptionRole::Effort,
        crate::context_window::OPTION_ID => crate::OptionRole::ContextWindow,
        "fastMode" => crate::OptionRole::Speed,
        "thinking" => crate::OptionRole::Thinking,
        _ => crate::OptionRole::Model,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestFile {
    version: u64,
    updated_at: Option<String>,
    #[serde(default)]
    providers: ProvidersFile,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProvidersFile {
    claude_agent: Option<CatalogFile>,
}

#[derive(Deserialize)]
struct CatalogFile {
    #[serde(default)]
    defaults: Value,
    #[serde(default)]
    profiles: HashMap<String, Value>,
    models: Vec<Value>,
}

#[derive(Deserialize, Default)]
struct ProfileFile {
    #[serde(default)]
    capabilities: CapabilitiesFile,
    #[serde(default)]
    adapter: ProfileAdapterFile,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct CapabilitiesFile {
    #[serde(default)]
    option_descriptors: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum OptionFile {
    Select {
        id: String,
        label: String,
        options: Vec<SelectOptionFile>,
        #[serde(default, rename = "promptInjectedValues")]
        prompt_injected_values: Vec<String>,
    },
    Boolean {
        id: String,
        label: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelectOptionFile {
    id: String,
    label: String,
    description: Option<String>,
    #[serde(default)]
    is_default: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProfileAdapterFile {
    claude_code: Option<ClaudeCodeProfile>,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClaudeCodeProfile {
    #[serde(default)]
    effort_map: HashMap<String, Option<String>>,
    #[serde(default)]
    model_suffixes: HashMap<String, HashMap<String, String>>,
    #[serde(default)]
    context_window_tokens: HashMap<String, u64>,
    fixed_context_window_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct ModelFile {
    slug: String,
    name: String,
    #[serde(default)]
    aliases: Vec<String>,
    profile: Option<String>,
    #[serde(default)]
    adapter: ModelAdapterFile,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ModelAdapterFile {
    claude_code: Option<CompatFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompatFile {
    min_version: Option<String>,
    max_version_exclusive: Option<String>,
}

type Version = (u32, u32, u32);

#[derive(Debug, Clone)]
pub(crate) struct CatalogModel {
    pub(crate) spec: ModelSpec,
    aliases: Vec<String>,
    runtime: ClaudeCodeProfile,
    min_version: Option<Version>,
    max_version_exclusive: Option<Version>,
}

impl CatalogModel {
    fn available(&self, version: Option<Version>) -> bool {
        let Some(version) = version else {
            return true;
        };
        self.min_version.is_none_or(|min| version >= min)
            && self.max_version_exclusive.is_none_or(|max| version < max)
    }

    pub(crate) fn cli_effort(&self, effort: &str) -> Option<String> {
        match self.runtime.effort_map.get(effort) {
            Some(mapped) => mapped.clone(),
            None => Some(effort.to_owned()),
        }
    }

    fn default_select(&self, id: &str) -> Option<&str> {
        self.spec.options.iter().find_map(|option| match option {
            OptionDescriptor::Select {
                id: option_id,
                default_value,
                ..
            } if option_id == id => default_value.as_deref(),
            _ => None,
        })
    }

    pub(crate) fn default_context_window(&self) -> Option<u64> {
        self.runtime.fixed_context_window_tokens.or_else(|| {
            match self.default_select("contextWindow")? {
                AUTO_WINDOW => self.largest_context_window(),
                default => self.runtime.context_window_tokens.get(default).copied(),
            }
        })
    }

    pub(crate) fn largest_context_window(&self) -> Option<u64> {
        self.runtime
            .fixed_context_window_tokens
            .or_else(|| self.runtime.context_window_tokens.values().copied().max())
    }

    pub(crate) fn context_window_suffix(&self, window: u64) -> &str {
        if self
            .default_context_window()
            .is_some_and(|default| window <= default)
        {
            return "";
        }
        let Some(suffixes) = self.runtime.model_suffixes.get("contextWindow") else {
            return "";
        };
        self.runtime
            .context_window_tokens
            .iter()
            .filter(|(_, tokens)| **tokens >= window)
            .min_by_key(|(_, tokens)| **tokens)
            .and_then(|(id, _)| suffixes.get(id))
            .map_or("", String::as_str)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ClaudeCatalog {
    updated_at: Option<String>,
    pub(crate) models: Vec<CatalogModel>,
    skipped: Vec<String>,
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn skip(skipped: &mut Vec<String>, note: String) {
    if !skipped.contains(&note) {
        skipped.push(note);
    }
}

fn descriptor(option: &Value, skipped: &mut Vec<String>) -> Option<OptionDescriptor> {
    let option = serde_json::from_value::<OptionFile>(option.clone())
        .inspect_err(|error| skip(skipped, format!("Left out a model option: {error}")))
        .ok()?;
    Some(match option {
        OptionFile::Select {
            id,
            label,
            options,
            prompt_injected_values,
        } => {
            let id = non_empty(&id)?;
            let mut default_value = None;
            let mut mapped = Vec::with_capacity(options.len());
            for option in options
                .iter()
                .filter(|option| !prompt_injected_values.contains(&option.id))
            {
                let (Some(value), Some(label)) = (non_empty(&option.id), non_empty(&option.label))
                else {
                    skip(
                        skipped,
                        format!(
                            "Left out a choice of model option {id:?} without a value or label"
                        ),
                    );
                    continue;
                };
                if option.is_default && default_value.is_none() {
                    default_value = Some(value.clone());
                }
                mapped.push(SelectOption {
                    value,
                    label,
                    description: option.description.clone(),
                    unavailable: None,
                    speed: None,
                    summary: None,
                    approval: None,
                    apply: None,
                });
            }
            let role = option_role(&id);
            OptionDescriptor::Select {
                id: option_id(&id).to_owned(),
                label: non_empty(&label)?,
                options: mapped,
                default_value,
                role,
                apply: crate::ApplyTiming::Live,
                recommended: None,
                permissive: None,
                minimum: (role == crate::OptionRole::ContextWindow).then_some(AUTO_COMPACT_MINIMUM),
            }
        }
        OptionFile::Boolean { id, label } => OptionDescriptor::Boolean {
            role: option_role(&id),
            id: option_id(&non_empty(&id)?).to_owned(),
            label: non_empty(&label)?,
            default_value: false,
            apply: crate::ApplyTiming::Live,
            recommended: None,
            permissive: None,
        },
        OptionFile::Unknown => return None,
    })
}

const AUTO_COMPACT_MINIMUM: u64 = 100_000;

pub(crate) const AUTO_WINDOW: &str = "auto";

fn offer_auto_window(options: &mut [OptionDescriptor], runtime: &ClaudeCodeProfile) {
    let Some(OptionDescriptor::Select {
        options,
        default_value,
        ..
    }) = options.iter_mut().find(|option| {
        matches!(option, OptionDescriptor::Select { id, .. } if id == crate::context_window::OPTION_ID)
    })
    else {
        return;
    };
    let tokens = |value: &str| {
        runtime
            .fixed_context_window_tokens
            .or_else(|| runtime.context_window_tokens.get(value).copied())
    };
    let largest = runtime
        .fixed_context_window_tokens
        .or_else(|| runtime.context_window_tokens.values().copied().max());
    let default = default_value.as_deref().and_then(tokens);
    if default.is_none() || default != largest {
        return;
    }
    options.insert(
        0,
        SelectOption {
            value: AUTO_WINDOW.into(),
            label: "Auto".into(),
            description: Some(
                "Claude Code's own window: its auto setting, or the size /autocompact saved".into(),
            ),
            unavailable: None,
            speed: None,
            summary: None,
            approval: None,
            apply: None,
        },
    );
    *default_value = Some(AUTO_WINDOW.into());
}

fn fixed_context_window_descriptor(tokens: u64) -> OptionDescriptor {
    let label = crate::context_window::format(tokens);
    let value = label.to_ascii_lowercase();
    OptionDescriptor::Select {
        id: crate::context_window::OPTION_ID.into(),
        label: "Context Window".into(),
        options: vec![SelectOption {
            value: value.clone(),
            label,
            description: None,
            unavailable: None,
            speed: None,
            summary: None,
            approval: None,
            apply: None,
        }],
        default_value: Some(value),
        role: crate::OptionRole::ContextWindow,
        apply: crate::ApplyTiming::Live,
        recommended: None,
        permissive: None,
        minimum: Some(AUTO_COMPACT_MINIMUM),
    }
}

fn catalog_model(
    model: &Value,
    profiles: &HashMap<&str, ProfileFile>,
    defaults: &Value,
    skipped: &mut Vec<String>,
) -> Result<CatalogModel, String> {
    let model: ModelFile =
        serde_json::from_value(model.clone()).map_err(|error| error.to_string())?;
    let slug = non_empty(&model.slug).ok_or("empty model slug")?;
    let no_profile = ProfileFile::default();
    let profile = match &model.profile {
        Some(name) => profiles
            .get(name.as_str())
            .ok_or_else(|| format!("model {slug:?} references unknown profile {name:?}"))?,
        None => &no_profile,
    };
    let mut runtime = profile.adapter.claude_code.clone().unwrap_or_default();
    runtime.effort_map.retain(|effort, mapped| {
        non_empty(effort).is_some()
            && mapped
                .as_deref()
                .is_none_or(|flag| non_empty(flag).is_some())
    });
    let version = |value: Option<&str>| {
        value
            .map(|value| {
                crate::parse_semver(value)
                    .ok_or_else(|| format!("model {slug:?} has invalid version {value:?}"))
            })
            .transpose()
    };
    let compat = model.adapter.claude_code.as_ref();
    let min_version = version(compat.and_then(|compat| compat.min_version.as_deref()))?;
    let max_version_exclusive =
        version(compat.and_then(|compat| compat.max_version_exclusive.as_deref()))?;
    if let (Some(min), Some(max)) = (min_version, max_version_exclusive)
        && min >= max
    {
        return Err(format!(
            "model {slug:?} minVersion is not below maxVersionExclusive"
        ));
    }
    let mut options: Vec<_> = profile
        .capabilities
        .option_descriptors
        .iter()
        .filter_map(|option| descriptor(option, skipped))
        .collect();
    if let Some(tokens) = runtime.fixed_context_window_tokens
        && !options.iter().any(
            |option| matches!(option, OptionDescriptor::Select { id, .. } if id == "contextWindow"),
        )
    {
        options.push(fixed_context_window_descriptor(tokens));
    }
    offer_auto_window(&mut options, &runtime);
    Ok(CatalogModel {
        spec: ModelSpec {
            is_default: defaults.str_at("chat") == Some(slug.as_str()),
            display_name: non_empty(&model.name)
                .ok_or_else(|| format!("model {slug:?} has no name"))?,
            id: slug,
            options,
        },
        aliases: model
            .aliases
            .iter()
            .filter_map(|alias| non_empty(alias))
            .collect(),
        runtime,
        min_version,
        max_version_exclusive,
    })
}

impl ClaudeCatalog {
    pub(crate) fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text)
            .map_err(|error| error.to_string())
            .and_then(Self::from_value)
    }

    pub(crate) fn from_value(value: Value) -> Result<Self, String> {
        serde_json::from_value(value)
            .map_err(|error| error.to_string())
            .and_then(Self::from_file)
    }

    fn from_file(file: ManifestFile) -> Result<Self, String> {
        if file.version != SUPPORTED_VERSION {
            return Err(format!("unsupported manifest version {}", file.version));
        }
        let catalog = file
            .providers
            .claude_agent
            .ok_or("manifest has no claudeAgent catalog")?;
        let mut skipped = Vec::new();
        let mut profiles: HashMap<&str, ProfileFile> = HashMap::new();
        for (name, profile) in &catalog.profiles {
            match serde_json::from_value(profile.clone()) {
                Ok(profile) => {
                    profiles.insert(name.as_str(), profile);
                }
                Err(error) => skip(
                    &mut skipped,
                    format!("Left out model profile {name:?}: {error}"),
                ),
            }
        }
        let mut seen = HashSet::new();
        let mut models = Vec::with_capacity(catalog.models.len());
        for model in &catalog.models {
            match catalog_model(model, &profiles, &catalog.defaults, &mut skipped) {
                Ok(model) if seen.insert(model.spec.id.clone()) => models.push(model),
                Ok(model) => skip(
                    &mut skipped,
                    format!("Left out a second model {:?}", model.spec.id),
                ),
                Err(error) => skip(&mut skipped, format!("Left out a model: {error}")),
            }
        }
        if models.is_empty() {
            return Err("manifest has no model tcode can read".into());
        }
        Ok(Self {
            updated_at: file.updated_at,
            models,
            skipped,
        })
    }

    pub(crate) fn model(&self, id: &str) -> Option<&CatalogModel> {
        let id = id.trim().split('[').next().unwrap_or_default();
        self.models
            .iter()
            .find(|model| model.spec.id == id)
            .or_else(|| {
                self.models.iter().find(|model| {
                    model
                        .aliases
                        .iter()
                        .any(|alias| alias.eq_ignore_ascii_case(id))
                })
            })
    }

    pub(crate) fn models_for_version(&self, version: Option<Version>) -> Vec<ModelSpec> {
        self.models
            .iter()
            .filter(|model| model.available(version))
            .map(|model| model.spec.clone())
            .collect()
    }

    pub(crate) fn resolved_context_window(
        &self,
        model_id: &str,
        selections: &[OptionSelection],
    ) -> u64 {
        selections
            .iter()
            .find(|selection| selection.id == "contextWindow")
            .and_then(|selection| crate::context_window::parse_tokens(&selection.value))
            .or_else(|| self.model(model_id)?.default_context_window())
            .unwrap_or(200_000)
    }
}

fn bundled() -> ClaudeCatalog {
    ClaudeCatalog::from_json(BUNDLED).expect("bundled Claude model manifest is valid")
}

pub(crate) struct ManifestState {
    catalog: Arc<ClaudeCatalog>,
    fetched_at_ms: Option<u64>,
    cache_error: Option<String>,
    #[cfg(feature = "process")]
    source_responses: HashMap<String, (String, Vec<u8>)>,
}

static STATE: Mutex<Option<ManifestState>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut ManifestState) -> R) -> R {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(guard.get_or_insert_with(|| ManifestState::new(bundled())))
}

pub(crate) fn current() -> Arc<ClaudeCatalog> {
    with_state(|state| state.catalog.clone())
}

pub(crate) fn problems() -> Vec<String> {
    with_state(|state| {
        let mut problems = state.catalog.skipped.clone();
        problems.extend(state.cache_error.clone());
        problems
    })
}

impl ManifestState {
    pub(crate) fn new(catalog: ClaudeCatalog) -> Self {
        Self {
            catalog: Arc::new(catalog),
            fetched_at_ms: None,
            cache_error: None,
            #[cfg(feature = "process")]
            source_responses: HashMap::new(),
        }
    }
}

#[cfg(feature = "process")]
pub(crate) use refresh::refresh;

#[cfg(feature = "process")]
mod refresh {
    use std::io::Read as _;
    use std::path::Path;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use serde::{Deserialize, Serialize};
    use serde_json::Value;

    use super::{ClaudeCatalog, ManifestState, with_state};

    const MANIFEST_SOURCES: [(&str, &str); 2] = [
        (
            "t3code",
            "https://raw.githubusercontent.com/pingdotgg/t3code/main/apps/server/src/provider/model-manifest.json",
        ),
        (
            "tcode",
            "https://raw.githubusercontent.com/Tryanks/tcode/main/crates/agent/src/claude_model_manifest.json",
        ),
    ];
    pub(super) const CACHE_FILE: &str = "claude-model-manifest.json";
    const TTL_MS: u64 = 60 * 60 * 1000;
    const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
    const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub(super) struct CacheFile {
        pub(super) fetched_at_ms: u64,
        pub(super) manifest: Value,
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64)
    }

    impl ManifestState {
        pub(crate) fn load_cache(&mut self, path: &Path) {
            let unreadable = |error: &dyn std::fmt::Display| {
                Some(format!(
                    "Could not read the cached catalog {}: {error}",
                    path.display()
                ))
            };
            let text = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) => {
                    self.cache_error = unreadable(&error);
                    return;
                }
            };
            let catalog = serde_json::from_str::<CacheFile>(&text)
                .map_err(|error| error.to_string())
                .and_then(|cache| {
                    ClaudeCatalog::from_value(cache.manifest)
                        .map(|catalog| (catalog, cache.fetched_at_ms))
                });
            match catalog {
                Ok((catalog, fetched_at_ms)) if catalog.updated_at >= self.catalog.updated_at => {
                    self.catalog = catalog.into();
                    self.fetched_at_ms = Some(fetched_at_ms);
                    self.cache_error = None;
                }
                Ok(_) => {
                    self.cache_error = None;
                    log::info!("bundled Claude model manifest is newer than the cache");
                }
                Err(error) => self.cache_error = unreadable(&error),
            }
        }

        fn fetch_due(&self, now_ms: u64) -> bool {
            self.fetched_at_ms
                .is_none_or(|at| now_ms.abs_diff(at) >= TTL_MS)
        }

        pub(crate) fn install(
            &mut self,
            now_ms: u64,
            body: &[u8],
        ) -> Result<Option<Value>, String> {
            let value: Value = serde_json::from_slice(body).map_err(|error| error.to_string())?;
            let catalog = ClaudeCatalog::from_value(value.clone())?;
            self.fetched_at_ms = Some(now_ms);
            if catalog.updated_at < self.catalog.updated_at {
                return Ok(None);
            }
            self.catalog = catalog.into();
            Ok(Some(value))
        }
    }

    fn fetch(url: &str, now: u64) -> Result<Option<Value>, String> {
        let cached = with_state(|state| state.source_responses.get(url).cloned());
        let mut request = ureq::get(url)
            .header("User-Agent", "tcode")
            .config()
            .timeout_global(Some(FETCH_TIMEOUT))
            .build();
        if let Some((etag, _)) = &cached {
            request = request.header("If-None-Match", etag);
        }
        let response = request.call().map_err(|error| format!("{url}: {error}"))?;
        if response.status() == 304 {
            let (_, body) = cached.ok_or("304 without a cached manifest")?;
            return with_state(|state| state.install(now, &body));
        }
        let etag = response
            .headers()
            .get("ETag")
            .and_then(|etag| etag.to_str().ok())
            .map(str::to_owned);
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut body)
            .map_err(|error| error.to_string())?;
        if body.len() as u64 > MAX_RESPONSE_BYTES {
            return Err("response exceeds 1 MiB".into());
        }
        with_state(|state| {
            let adopted = state.install(now, &body)?;
            if let Some(etag) = etag {
                state.source_responses.insert(url.to_owned(), (etag, body));
            } else {
                state.source_responses.remove(url);
            }
            Ok(adopted)
        })
    }

    pub(crate) fn refresh(cache_dir: Option<&Path>, network: bool) {
        let cache_path = cache_dir.map(|dir| dir.join(CACHE_FILE));
        let now = now_ms();
        let due = with_state(|state| {
            if state.fetched_at_ms.is_none()
                && let Some(path) = &cache_path
            {
                state.load_cache(path);
            }
            network && state.fetch_due(now)
        });
        if !due {
            return;
        }
        let mut newest = None;
        for (name, url) in MANIFEST_SOURCES {
            match fetch(url, now) {
                Ok(Some(manifest)) => newest = Some(manifest),
                Ok(None) => {
                    log::info!("{name} Claude model manifest is older than the current one")
                }
                Err(error) => log::warn!("{name} Claude model manifest refresh failed: {error}"),
            }
        }
        let (Some(manifest), Some(path)) = (newest, cache_path) else {
            return;
        };
        let cache = CacheFile {
            fetched_at_ms: now,
            manifest,
        };
        let written = serde_json::to_vec(&cache)
            .map_err(std::io::Error::other)
            .and_then(|bytes| std::fs::write(&path, bytes));
        with_state(|state| {
            state.cache_error = written.err().map(|error| {
                format!(
                    "Could not write the cached catalog {}: {error}",
                    path.display()
                )
            });
        });
    }
}

#[cfg(test)]
pub(crate) const TEST_MANIFEST: &str = r#"{
  "version": 1,
  "updatedAt": "2030-01-01T00:00:00Z",
  "providers": {
    "claudeAgent": {
      "defaults": { "chat": "test-wide" },
      "profiles": {
        "wide": {
          "capabilities": { "optionDescriptors": [
            { "id": "effort", "label": "Reasoning", "type": "select", "options": [
              { "id": "low", "label": "Low" },
              { "id": "medium", "label": "Medium", "isDefault": true },
              { "id": "max", "label": "Max" },
              { "id": "ultracode", "label": "Ultracode", "description": "xhigh plus orchestration" },
              { "id": "ultrathink", "label": "Ultrathink" }
            ], "promptInjectedValues": ["ultrathink"] },
            { "id": "contextWindow", "label": "Context Window", "type": "select", "options": [
              { "id": "200k", "label": "200k" },
              { "id": "1m", "label": "1M", "isDefault": true }
            ] },
            { "id": "tone", "label": "Tone", "type": "slider" }
          ] },
          "adapter": { "claudeCode": {
            "effortMap": { "ultracode": "xhigh", "ultrathink": null },
            "modelSuffixes": { "contextWindow": { "1m": "[1m]" } },
            "contextWindowTokens": { "200k": 200000, "1m": 1000000 }
          } }
        },
        "narrow": {
          "capabilities": { "optionDescriptors": [
            { "id": "effort", "label": "Reasoning", "type": "select", "options": [
              { "id": "high", "label": "High", "isDefault": true },
              { "id": "max", "label": "Max" }
            ] },
            { "id": "contextWindow", "label": "Context Window", "type": "select", "options": [
              { "id": "200k", "label": "200k", "isDefault": true },
              { "id": "1m", "label": "1M" }
            ] }
          ] },
          "adapter": { "claudeCode": {
            "effortMap": { "max": "high" },
            "modelSuffixes": { "contextWindow": { "1m": "[1m]" } },
            "contextWindowTokens": { "200k": 200000, "1m": 1000000 }
          } }
        },
        "fixed": {
          "capabilities": { "optionDescriptors": [
            { "id": "effort", "label": "Reasoning", "type": "select", "options": [
              { "id": "high", "label": "High", "isDefault": true },
              { "id": "xhigh", "label": "Extra High" }
            ] },
            { "id": "fastMode", "label": "Fast Mode", "type": "boolean" }
          ] },
          "adapter": { "claudeCode": { "effortMap": { "xhigh": "max" }, "fixedContextWindowTokens": 1000000 } }
        },
        "plain": {
          "capabilities": { "optionDescriptors": [
            { "id": "thinking", "label": "Thinking", "type": "boolean" }
          ] },
          "adapter": { "claudeCode": {} }
        }
      },
      "models": [
        { "slug": "test-wide", "name": "Test Wide", "aliases": ["wide", "test-wide.0"], "status": "current", "badge": "new", "profile": "wide",
          "adapter": { "claudeCode": { "minVersion": "2.1.257" } } },
        { "slug": "test-fixed", "name": "Test Fixed", "status": "legacy", "profile": "fixed",
          "adapter": { "claudeCode": { "minVersion": "2.1.111", "maxVersionExclusive": "3.0.0" } } },
        { "slug": "test-narrow", "name": "Test Narrow", "status": "legacy", "profile": "narrow" },
        { "slug": "test-plain", "name": "Test Plain", "status": "legacy", "profile": "plain" }
      ]
    }
  }
}"#;

#[cfg(test)]
pub(crate) fn test_catalog() -> ClaudeCatalog {
    ClaudeCatalog::from_json(TEST_MANIFEST).expect("test manifest is valid")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn bundled_manifest_decodes_into_a_usable_catalog() {
        let catalog = bundled();
        assert!(!catalog.models.is_empty());
        assert_eq!(
            catalog
                .models
                .iter()
                .filter(|model| model.spec.is_default)
                .count(),
            1
        );
        let default = catalog.models.iter().find(|m| m.spec.is_default).unwrap();
        let ids: Vec<&str> = default
            .spec
            .options
            .iter()
            .map(|option| match option {
                OptionDescriptor::Select { id, .. } | OptionDescriptor::Boolean { id, .. } => {
                    id.as_str()
                }
            })
            .collect();
        assert!(ids.contains(&"reasoningEffort"), "{ids:?}");
        assert!(ids.contains(&"contextWindow"), "{ids:?}");
        assert!(!ids.contains(&"effort"), "manifest id must be translated");
    }

    fn select_opt(value: &str, label: &str, description: Option<&str>) -> SelectOption {
        SelectOption {
            value: value.into(),
            label: label.into(),
            description: description.map(str::to_owned),
            unavailable: None,
            speed: None,
            summary: None,
            approval: None,
            apply: None,
        }
    }

    #[test]
    fn manifest_descriptors_map_onto_tcode_options() {
        let catalog = test_catalog();
        let wide = catalog.model("test-wide").unwrap();
        assert_eq!(wide.spec.display_name, "Test Wide");
        assert!(wide.spec.is_default);
        let auto_desc =
            Some("Claude Code's own window: its auto setting, or the size /autocompact saved");
        let window_opts = vec![
            select_opt(AUTO_WINDOW, "Auto", auto_desc),
            select_opt("200k", "200k", None),
            select_opt("1m", "1M", None),
        ];
        assert_eq!(
            wide.spec.options,
            vec![
                OptionDescriptor::Select {
                    id: "reasoningEffort".into(),
                    label: "Reasoning".into(),
                    options: vec![
                        select_opt("low", "Low", None),
                        select_opt("medium", "Medium", None),
                        select_opt("max", "Max", None),
                        select_opt("ultracode", "Ultracode", Some("xhigh plus orchestration")),
                    ],
                    default_value: Some("medium".into()),
                    role: crate::OptionRole::Effort,
                    apply: crate::ApplyTiming::Live,
                    recommended: None,
                    permissive: None,
                    minimum: None,
                },
                OptionDescriptor::Select {
                    id: "contextWindow".into(),
                    label: "Context Window".into(),
                    options: window_opts.clone(),
                    default_value: Some(AUTO_WINDOW.into()),
                    role: crate::OptionRole::ContextWindow,
                    apply: crate::ApplyTiming::Live,
                    recommended: None,
                    permissive: None,
                    minimum: Some(AUTO_COMPACT_MINIMUM),
                },
            ],
            "unknown descriptor types and prompt-injected values are dropped"
        );
        assert!(!catalog.model("test-fixed").unwrap().spec.is_default);
        assert_eq!(
            catalog.model("test-fixed").unwrap().spec.options[1],
            OptionDescriptor::Boolean {
                id: "fastMode".into(),
                label: "Fast Mode".into(),
                default_value: false,
                role: crate::OptionRole::Speed,
                apply: crate::ApplyTiming::Live,
                recommended: None,
                permissive: None,
            }
        );
        assert_eq!(
            catalog.model("test-fixed").unwrap().spec.options[2],
            OptionDescriptor::Select {
                id: "contextWindow".into(),
                label: "Context Window".into(),
                options: vec![window_opts[0].clone(), select_opt("1m", "1M", None)],
                default_value: Some(AUTO_WINDOW.into()),
                role: crate::OptionRole::ContextWindow,
                apply: crate::ApplyTiming::Live,
                recommended: None,
                permissive: None,
                minimum: Some(AUTO_COMPACT_MINIMUM),
            }
        );
        assert_eq!(catalog.model("test-plain").unwrap().spec.options.len(), 1);
        assert!(catalog.model(" test-plain ").is_some());
        assert!(catalog.model("test-narrow[1m]").is_some());
        assert!(catalog.model("test-missing").is_none());
        assert_eq!(catalog.model("WIDE").unwrap().spec.id, "test-wide");
        assert_eq!(
            catalog.model("test-wide.0[1m]").unwrap().spec.id,
            "test-wide"
        );
        assert!(catalog.model("wid").is_none());
    }

    #[test]
    fn version_gating_follows_manifest_bounds() {
        let catalog = test_catalog();
        let ids = |version: Option<(u32, u32, u32)>| -> Vec<String> {
            catalog
                .models_for_version(version)
                .into_iter()
                .map(|model| model.id)
                .collect()
        };
        assert_eq!(
            ids(Some((2, 1, 256))),
            ["test-fixed", "test-narrow", "test-plain"]
        );
        assert_eq!(
            ids(Some((2, 1, 257))),
            ["test-wide", "test-fixed", "test-narrow", "test-plain"]
        );
        assert_eq!(ids(Some((2, 1, 110))), ["test-narrow", "test-plain"]);
        assert_eq!(
            ids(Some((3, 0, 0))),
            ["test-wide", "test-narrow", "test-plain"]
        );
    }

    #[test]
    fn invalid_manifests_are_rejected() {
        let mutate = |edit: fn(&mut Value)| {
            let mut value: Value = serde_json::from_str(TEST_MANIFEST).unwrap();
            edit(&mut value);
            ClaudeCatalog::from_value(value).expect_err("must be rejected")
        };
        assert!(mutate(|v| v["version"] = json!(2)).contains("version"));
        assert!(mutate(|v| v["providers"] = json!({})).contains("claudeAgent"));
        assert!(
            mutate(|v| {
                for model in v["providers"]["claudeAgent"]["models"]
                    .as_array_mut()
                    .unwrap()
                {
                    model["slug"] = json!("");
                }
            })
            .contains("no model")
        );
        assert!(ClaudeCatalog::from_json("not json").is_err());
    }

    #[test]
    fn a_bad_entry_is_skipped_and_the_rest_of_the_manifest_stands() {
        let mut value: Value = serde_json::from_str(TEST_MANIFEST).unwrap();
        let catalog = &mut value["providers"]["claudeAgent"];
        catalog["models"][1]["adapter"]["claudeCode"]["minVersion"] = json!("latest");
        catalog["models"][2]["profile"] = json!("missing");
        catalog["models"][3]["name"] = json!(7);
        catalog["defaults"]["chat"] = json!("missing");
        let wide = &mut catalog["profiles"]["wide"];
        wide["capabilities"]["optionDescriptors"][0]["options"][0]["id"] = json!("");
        wide["capabilities"]["optionDescriptors"][1]["label"] = json!(" ");
        wide["adapter"]["claudeCode"]["effortMap"][""] = json!("low");
        let catalog = ClaudeCatalog::from_value(value).unwrap();
        assert_eq!(
            catalog
                .models
                .iter()
                .map(|model| model.spec.id.as_str())
                .collect::<Vec<_>>(),
            ["test-wide"]
        );
        let wide = &catalog.models[0];
        assert!(!wide.spec.is_default);
        let [OptionDescriptor::Select { id, options, .. }] = &wide.spec.options[..] else {
            panic!("{:?}", wide.spec.options);
        };
        assert_eq!(id, "reasoningEffort");
        assert_eq!(
            options
                .iter()
                .map(|option| option.value.as_str())
                .collect::<Vec<_>>(),
            ["medium", "max", "ultracode"]
        );
        assert_eq!(wide.cli_effort("ultracode").as_deref(), Some("xhigh"));
        assert!(!wide.runtime.effort_map.contains_key(""));
    }

    #[cfg(feature = "process")]
    mod refresh {
        use super::super::refresh::{CACHE_FILE, CacheFile};
        use super::*;

        fn fresh_state() -> ManifestState {
            ManifestState::new(test_catalog())
        }

        fn model_ids(state: &ManifestState) -> Vec<String> {
            state
                .catalog
                .models
                .iter()
                .map(|model| model.spec.id.clone())
                .collect()
        }

        fn manifest_with(updated_at: &str, slug: &str) -> Value {
            let mut value: Value = serde_json::from_str(TEST_MANIFEST).unwrap();
            value["updatedAt"] = json!(updated_at);
            value["providers"]["claudeAgent"]["defaults"]["chat"] = json!(slug);
            value["providers"]["claudeAgent"]["models"][0]["slug"] = json!(slug);
            value
        }

        #[test]
        fn invalid_fetch_keeps_the_previous_catalog() {
            let mut state = fresh_state();
            let before = model_ids(&state);
            assert!(state.install(1_000, b"{ not json").is_err());
            assert_eq!(model_ids(&state), before);
            assert_eq!(state.fetched_at_ms, None);

            let fresh = manifest_with("2031-01-01T00:00:00Z", "test-remote");
            let adopted = state.install(2_000, fresh.to_string().as_bytes()).unwrap();
            assert_eq!(adopted, Some(fresh));
            assert_eq!(model_ids(&state)[0], "test-remote");
            assert_eq!(state.fetched_at_ms, Some(2_000));
        }

        #[test]
        fn the_newest_manifest_wins_whatever_its_source() {
            let mut state = fresh_state();
            let stale = manifest_with("2029-12-31T23:59:59Z", "test-stale");
            let adopted = state.install(3_000, stale.to_string().as_bytes()).unwrap();
            assert_eq!(adopted, None);
            assert_eq!(model_ids(&state)[0], "test-wide");
            assert_eq!(state.fetched_at_ms, Some(3_000), "still paced by the TTL");

            let same = manifest_with("2030-01-01T00:00:00Z", "test-same");
            assert!(
                state
                    .install(4_000, same.to_string().as_bytes())
                    .unwrap()
                    .is_some()
            );
            assert_eq!(model_ids(&state)[0], "test-same");

            let newer = manifest_with("2032-01-01T00:00:00Z", "test-newer");
            let older = manifest_with("2031-01-01T00:00:00Z", "test-older");
            assert!(
                state
                    .install(5_000, newer.to_string().as_bytes())
                    .unwrap()
                    .is_some()
            );
            assert!(
                state
                    .install(5_000, older.to_string().as_bytes())
                    .unwrap()
                    .is_none()
            );
            assert_eq!(model_ids(&state)[0], "test-newer");

            let mut state = fresh_state();
            assert!(
                state
                    .install(6_000, older.to_string().as_bytes())
                    .unwrap()
                    .is_some()
            );
            assert!(
                state
                    .install(6_000, newer.to_string().as_bytes())
                    .unwrap()
                    .is_some()
            );
            assert_eq!(model_ids(&state)[0], "test-newer");
        }

        #[test]
        fn disk_cache_is_adopted_unless_the_bundle_is_newer() {
            let dir = std::env::temp_dir().join(format!(
                "tcode-manifest-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(CACHE_FILE);
            let write = |updated_at: &str| {
                let cache = CacheFile {
                    fetched_at_ms: 42,
                    manifest: manifest_with(updated_at, "test-cached"),
                };
                std::fs::write(&path, serde_json::to_vec(&cache).unwrap()).unwrap();
            };

            write("2029-12-31T23:59:59Z");
            let mut state = fresh_state();
            state.load_cache(&path);
            assert_eq!(model_ids(&state)[0], "test-wide");
            assert_eq!(state.fetched_at_ms, None);

            write("2030-01-01T00:00:00Z");
            let mut state = fresh_state();
            state.load_cache(&path);
            assert_eq!(model_ids(&state)[0], "test-cached");
            assert_eq!(state.fetched_at_ms, Some(42));

            std::fs::write(&path, b"{}").unwrap();
            let mut state = fresh_state();
            state.load_cache(&path);
            assert_eq!(model_ids(&state)[0], "test-wide");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
