use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use agent::ProviderKind;
use serde_json::Value;
use tcode_core::settings::UsagePrice;
use tcode_core::usage::UsageCost;

use super::{UsageRecord, UsageTokens};

#[derive(Clone, Copy, PartialEq)]
struct Rates {
    input: f64,
    output: f64,
    read: f64,
    write: f64,
    write_1h: f64,
}

fn rate(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
}

impl Rates {
    fn manual(price: UsagePrice) -> Self {
        let write = price.cache_write.unwrap_or(price.input) / 1e6;
        Self {
            input: price.input / 1e6,
            output: price.output / 1e6,
            read: price.cache_read.unwrap_or(price.input) / 1e6,
            write,
            write_1h: write,
        }
    }

    fn parse(entry: &Value, suffix: &str, base: Option<Self>) -> Option<Self> {
        let field = |key: &str| rate(&entry[format!("{key}{suffix}")]);
        let input = field("input_cost_per_token")?;
        let output = field("output_cost_per_token")
            .or_else(|| suffix.ends_with("k_tokens").then_some(base?.output))?;
        let scaled = base
            .filter(|r| r.input > 0.0)
            .map(|r| r.scale(input / r.input));
        let read = field("cache_read_input_token_cost")
            .or(scaled.map(|r| r.read))
            .unwrap_or(input);
        let write = field("cache_creation_input_token_cost")
            .or(scaled.map(|r| r.write))
            .unwrap_or(input);
        let write_1h = field("cache_creation_input_token_cost_above_1hr")
            .or(scaled.map(|r| r.write_1h))
            .unwrap_or(write);
        Some(Self {
            input,
            output,
            read,
            write,
            write_1h,
        })
    }

    fn scale(self, factor: f64) -> Self {
        Self {
            input: self.input * factor,
            output: self.output * factor,
            read: self.read * factor,
            write: self.write * factor,
            write_1h: self.write_1h * factor,
        }
    }

    fn cost(self, tokens: UsageTokens) -> UsageCost {
        let writes = tokens.cache_write.unwrap_or_default();
        let hour = tokens.cache_write_1h.unwrap_or_default().min(writes);
        UsageCost {
            input_usd: tokens.uncached_input.unwrap_or_default() as f64 * self.input,
            cache_read_usd: tokens.cache_read.unwrap_or_default() as f64 * self.read,
            cache_write_usd: (writes - hour) as f64 * self.write + hour as f64 * self.write_1h,
            output_usd: tokens.output.unwrap_or_default() as f64 * self.output,
            ..Default::default()
        }
    }
}

#[derive(PartialEq)]
struct Tier {
    standard: Rates,
    fast: Option<Rates>,
    ultrafast: Option<Rates>,
}

impl Tier {
    fn parse(entry: &Value, suffix: &str, standard: Rates) -> Self {
        let speed = |name| Rates::parse(entry, &format!("{suffix}_{name}"), Some(standard));
        Self {
            standard,
            fast: rate(&entry["provider_specific_entry"]["fast"])
                .filter(|n| *n > 0.0)
                .map(|factor| standard.scale(factor))
                .or_else(|| speed("priority")),
            ultrafast: speed("ultrafast"),
        }
    }
}

#[derive(PartialEq)]
struct Model {
    base: Tier,
    tiers: BTreeMap<u64, Tier>,
}

impl Model {
    fn parse(entry: &Value) -> Option<Self> {
        let standard = Rates::parse(entry, "", None)?;
        let mut tiers = BTreeMap::new();
        for key in entry.as_object()?.keys() {
            let Some((k, speed)) = key
                .strip_prefix("input_cost_per_token_above_")
                .and_then(|rest| rest.split_once("k_tokens"))
            else {
                continue;
            };
            let Ok(threshold) = k.parse::<u32>() else {
                continue;
            };
            if matches!(speed, "" | "_priority" | "_ultrafast") {
                tiers.entry(u64::from(threshold) * 1000).or_insert_with(|| {
                    let suffix = format!("_above_{k}k_tokens");
                    let rates = Rates::parse(entry, &suffix, Some(standard)).unwrap_or(standard);
                    Tier::parse(entry, &suffix, rates)
                });
            }
        }
        Some(Self {
            base: Tier::parse(entry, "", standard),
            tiers,
        })
    }

    fn rates(&self, record: &UsageRecord) -> Rates {
        let t = record.tokens;
        let prompt = t
            .uncached_input
            .unwrap_or_default()
            .saturating_add(t.cache_read.unwrap_or_default())
            .saturating_add(t.cache_write.unwrap_or_default());
        let calls = record.model_calls.unwrap_or(1).max(1);
        let tier = self
            .tiers
            .range(..prompt.div_ceil(calls))
            .next_back()
            .map_or(&self.base, |(_, tier)| tier);
        match record.speed.as_deref() {
            Some("fast" | "priority") => tier.fast.or(self.base.fast),
            Some("ultrafast") => tier.ultrafast.or(self.base.ultrafast),
            _ => None,
        }
        .unwrap_or(tier.standard)
    }
}

#[derive(Default)]
pub(super) struct Table(HashMap<String, Arc<Model>>);

impl Table {
    pub(super) fn parse(document: &Value) -> Option<Self> {
        let mut models = HashMap::new();
        let mut aliases = HashMap::new();
        for (key, entry) in document.as_object()? {
            let key = key.trim().to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            if let Some(model) = Model::parse(entry) {
                models.insert(key, Arc::new(model));
            } else if let Some(alias) = entry["alias_of"].as_str() {
                aliases.insert(key, alias.trim().to_ascii_lowercase());
            }
        }
        if models.is_empty() {
            return None;
        }
        for (key, target) in &aliases {
            let mut name = target;
            for _ in 0..aliases.len() {
                if let Some(model) = models.get(name) {
                    models.insert(key.clone(), model.clone());
                    break;
                }
                let Some(next) = aliases.get(name) else { break };
                name = next;
            }
        }
        let mut bare = HashMap::new();
        for (key, model) in &models {
            let (provider, name) = if let Some((prefix, _)) = key.split_once('/') {
                (prefix, key.rsplit('/').next().unwrap())
            } else if let Some(name) = key.strip_prefix("anthropic.") {
                ("bedrock", name)
            } else {
                continue;
            };
            if models.contains_key(name) {
                continue;
            }
            let maker = matches!(
                provider,
                "anthropic"
                    | "deepseek"
                    | "gemini"
                    | "meta"
                    | "minimax"
                    | "mistral"
                    | "moonshot"
                    | "openai"
                    | "xai"
                    | "zai"
            );
            let (first_party, candidate) = bare
                .entry(name.to_owned())
                .or_insert((maker, Some(model.clone())));
            if maker && !*first_party {
                *first_party = true;
                *candidate = Some(model.clone());
            } else if maker == *first_party && candidate.as_ref() != Some(model) {
                *candidate = None;
            }
        }
        models.extend(
            bare.into_iter()
                .filter_map(|(key, (_, model))| Some((key, model?))),
        );
        Some(Self(models))
    }

    fn lookup(&self, record: &UsageRecord) -> Option<Rates> {
        let model = record
            .model
            .as_ref()?
            .trim()
            .split('[')
            .next()?
            .to_ascii_lowercase();
        if matches!(
            model.rsplit('/').next()?,
            "" | "<synthetic>" | "synthetic" | "opus" | "sonnet" | "haiku" | "fable"
        ) {
            return None;
        }
        let qualified = record.model_provider.as_deref().and_then(|provider| {
            let prefix = match provider {
                "opencode-go" => "opencode_go",
                "google" => "gemini",
                other => other,
            };
            self.0.get(&format!("{prefix}/{model}"))
        });
        Some(qualified.or_else(|| self.0.get(&model))?.rates(record))
    }

    pub(super) fn cost(
        &self,
        provider: ProviderKind,
        record: &UsageRecord,
        manual: Option<UsagePrice>,
    ) -> UsageCost {
        let reported = record.reported_cost_usd.filter(|n| {
            n.is_finite()
                && (*n > 0.0
                    || (*n == 0.0
                        && match provider {
                            ProviderKind::Pi => false,
                            ProviderKind::OpenCode => super::opencode::free_model(record),
                            _ => true,
                        }))
        });
        let tokens = record.tokens;
        let estimate = manual
            .map(Rates::manual)
            .or_else(|| self.lookup(record))
            .map(|rates| rates.cost(tokens))
            .filter(|c| c.total_usd().is_finite());
        if manual.is_none()
            && let Some(usd) = reported
        {
            if let Some(cost) = estimate
                && cost.total_usd() > 0.0
            {
                let share = |part| part / cost.total_usd() * usd;
                return UsageCost {
                    input_usd: share(cost.input_usd),
                    cache_read_usd: share(cost.cache_read_usd),
                    cache_write_usd: share(cost.cache_write_usd),
                    output_usd: share(cost.output_usd),
                    ..Default::default()
                };
            }
            return UsageCost {
                unsplit_usd: usd,
                ..Default::default()
            };
        }
        estimate.unwrap_or_else(|| UsageCost {
            unpriced_records: 1,
            unpriced_tokens: tokens.total(),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SessionStore;
    use crate::usage::{FileStamp, UsagePrices, UsageWindow, grok};
    use agent::test_support::TempDir;

    fn table() -> Table {
        Table::parse(&serde_json::from_str(include_str!("fixtures/litellm.json")).unwrap()).unwrap()
    }

    fn dollars(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-12, "{actual} vs {expected}");
    }

    #[test]
    fn overrides_replace_cli_charges_and_cli_charges_use_the_list_split_when_known() {
        let table = table();
        let record = UsageRecord {
            model: Some("Claude-Opus-5-5[1m]".into()),
            speed: Some("fast".into()),
            tokens: UsageTokens {
                uncached_input: Some(1000),
                cache_read: Some(10000),
                cache_write: Some(3000),
                cache_write_1h: Some(2000),
                output: Some(500),
                reasoning: Some(400),
            },
            ..Default::default()
        };
        let provider = ProviderKind::ClaudeCode;
        let listed = table.cost(provider, &record, None);
        dollars(listed.input_usd, 0.008);
        dollars(listed.cache_read_usd, 0.004);
        dollars(listed.cache_write_usd, 0.042);
        dollars(listed.output_usd, 0.020);
        let paid = UsageRecord {
            reported_cost_usd: Some(0.037),
            ..record
        };
        let billed = table.cost(provider, &paid, None);
        dollars(billed.total_usd(), 0.037);
        dollars(billed.cache_write_usd, 0.021);
        let offline = Table::default().cost(provider, &paid, None);
        dollars(offline.unsplit_usd, 0.037);
        assert_eq!(offline.unpriced_tokens, 0);
        let manual = UsagePrice {
            input: 1.0,
            output: 4.0,
            cache_read: Some(0.0),
            cache_write: None,
        };
        dollars(table.cost(provider, &paid, Some(manual)).total_usd(), 0.006);
    }

    #[test]
    fn long_context_is_decided_per_call_including_cache_and_priority_can_use_base_speed_rates() {
        let table = table();
        let mut record = UsageRecord {
            model: Some("gpt-5.4".into()),
            tokens: UsageTokens {
                uncached_input: Some(500000),
                cache_read: Some(44000),
                output: Some(1000),
                ..Default::default()
            },
            model_calls: Some(2),
            ..Default::default()
        };
        let provider = ProviderKind::Codex;
        dollars(table.cost(provider, &record, None).total_usd(), 1.276);
        record.tokens.cache_read = Some(44001);
        dollars(table.cost(provider, &record, None).total_usd(), 2.5445005);
        record.speed = Some("fast".into());
        dollars(table.cost(provider, &record, None).total_usd(), 2.5520005);
        record.model = Some("gpt-mini-latest".into());
        record.reported_cost_usd = Some(0.0);
        dollars(
            table.cost(ProviderKind::Pi, &record, None).output_usd,
            0.009,
        );
    }

    #[test]
    fn a_grok_turn_total_covers_every_model_until_any_price_is_overridden() {
        let dir = TempDir::new("grok-report");
        let store = SessionStore::open_at(dir.join("tcode")).unwrap();
        let path = dir.join("updates.jsonl");
        std::fs::write(&path, r#"{"params":{"sessionId":"session","_meta":{"agentTimestampMs":20},"update":{"sessionUpdate":"turn_completed","prompt_id":"turn","usage":{"costUsdTicks":10000000000,"modelUsage":{"grok-4.6":{"inputTokens":1000},"other":{"inputTokens":2000},"unknown":{"outputTokens":50}}}}}}"#).unwrap();
        store
            .save_usage(
                ProviderKind::Grok,
                "work",
                &path,
                &FileStamp::read(&path).unwrap(),
                &grok::read(&path).unwrap(),
            )
            .unwrap();
        let prices = UsagePrices {
            table: Arc::new(table()),
            ..Default::default()
        };
        let window = UsageWindow::new(vec![0, 30]).unwrap();
        let report = |overrides| {
            window
                .report(&store, HashMap::new(), &prices, &overrides)
                .unwrap()
        };
        let original = report(BTreeMap::new());
        let cost = original.total.cost.unwrap();
        dollars(cost.total_usd(), 1.0);
        assert_eq!(cost.unpriced_tokens, 0);
        assert_eq!(original.total.tokens.total(), 3050);
        let price = UsagePrice {
            input: 3.0,
            output: 4.0,
            cache_read: None,
            cache_write: None,
        };
        let changed = report(BTreeMap::from([("other".into(), price)]));
        let cost = changed.total.cost.unwrap();
        dollars(cost.total_usd(), 0.008);
        assert_eq!((cost.unpriced_records, cost.unpriced_tokens), (1, 50));
        assert_eq!(changed.total.tokens, original.total.tokens);
        assert!(changed.models.iter().all(|m| m.model.is_some()));
    }
}
