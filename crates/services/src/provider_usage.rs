use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use agent::{JsonValueExt as _, LaunchEnv, ProviderKind};
use chrono::DateTime;
use serde_json::Value;
use tcode_core::usage::{
    ProviderUsage, UsageCredit, UsageCreditKind, UsageResetOutcome, UsageResets, UsageWindow,
    UsageWindowKind,
};

fn error_usage(fetched_at: u64, message: impl Into<String>) -> ProviderUsage {
    ProviderUsage {
        fetched_at,
        error: Some(message.into()),
        ..ProviderUsage::default()
    }
}

fn credit(kind: UsageCreditKind) -> UsageCredit {
    UsageCredit {
        kind,
        scope: None,
        currency: None,
        balance: None,
        used: None,
        limit: None,
        unlimited: false,
        resets_at: None,
    }
}

fn decimal(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .filter(|amount| amount.is_finite())
}

fn sort_windows(windows: &mut [UsageWindow]) {
    windows.sort_by_key(|window| match window.kind {
        UsageWindowKind::FiveHour => 0,
        UsageWindowKind::Weekly => 1,
        UsageWindowKind::Other { .. } => 2,
    });
}

fn codex_window(value: &Value) -> Option<UsageWindow> {
    let minutes = u32::try_from(value.u64_at("windowDurationMins")?).ok()?;
    Some(UsageWindow {
        kind: UsageWindowKind::from_minutes(minutes),
        scope: None,
        used_percent: value.f64_at("usedPercent")? as f32,
        resets_at: value.u64_at("resetsAt"),
    })
}

pub fn parse_codex_rate_limits(value: &Value, fetched_at: u64) -> ProviderUsage {
    let Some(rate_limits) = value.get("rateLimits").filter(|value| !value.is_null()) else {
        return error_usage(fetched_at, "no rate limits reported");
    };
    let plan = rate_limits.str_owned("planType");
    let mut windows: Vec<_> = ["primary", "secondary"]
        .into_iter()
        .filter_map(|key| rate_limits.get(key).filter(|value| !value.is_null()))
        .filter_map(codex_window)
        .collect();
    sort_windows(&mut windows);
    ProviderUsage {
        fetched_at,
        plan,
        windows,
        error: None,
        credits: codex_credits(rate_limits),
        resets: codex_resets(value),
    }
}

fn codex_credits(rate_limits: &Value) -> Vec<UsageCredit> {
    let mut credits = Vec::new();
    if let Some(snapshot) = rate_limits.get("credits").filter(|value| !value.is_null()) {
        let unlimited = snapshot.bool_at("unlimited") == Some(true);
        let balance = snapshot.get("balance").and_then(decimal);
        if unlimited || balance.is_some() {
            credits.push(UsageCredit {
                balance,
                unlimited,
                ..credit(UsageCreditKind::Credits)
            });
        }
    }
    if let Some(limit) = rate_limits
        .get("individualLimit")
        .filter(|value| !value.is_null())
    {
        credits.push(UsageCredit {
            currency: (limit.str_at("unit") == Some("usd")).then(|| "USD".to_owned()),
            used: limit.get("used").and_then(decimal),
            limit: limit.get("limit").and_then(decimal),
            unlimited: limit.str_at("limit") == Some("unlimited"),
            resets_at: limit.u64_at("resetsAt"),
            ..credit(UsageCreditKind::Budget)
        });
    }
    credits
}

fn codex_resets(value: &Value) -> Option<UsageResets> {
    let summary = value
        .get("rateLimitResetCredits")
        .filter(|value| !value.is_null())?;
    let available = summary
        .u64_at("availableCount")
        .filter(|count| *count > 0)?;
    let expires_at = summary
        .arr_slice("credits")
        .iter()
        .filter(|credit| credit.str_at("status") == Some("available"))
        .filter_map(|credit| credit.u64_at("expiresAt"))
        .min();
    Some(UsageResets {
        available,
        expires_at,
        redeemable: true,
    })
}

fn claude_window(
    value: &Value,
    kind: UsageWindowKind,
    scope: Option<String>,
) -> Option<UsageWindow> {
    let used_percent = value
        .f64_at("percent")
        .or_else(|| value.f64_at("utilization"))? as f32;
    Some(UsageWindow {
        kind,
        scope,
        used_percent,
        resets_at: value.get("resets_at").and_then(rfc3339_seconds),
    })
}

fn rfc3339_seconds(value: &Value) -> Option<u64> {
    u64::try_from(
        DateTime::parse_from_rfc3339(value.as_str()?)
            .ok()?
            .timestamp(),
    )
    .ok()
}

pub fn parse_claude_usage(value: &Value, fetched_at: u64) -> ProviderUsage {
    let plan = value.str_at("subscription_type").map(str::to_owned);
    if value.bool_at("rate_limits_available") == Some(false) {
        return ProviderUsage {
            plan,
            ..error_usage(fetched_at, "usage not available")
        };
    }
    let Some(rate_limits) = value.get("rate_limits").filter(|value| !value.is_null()) else {
        return ProviderUsage {
            plan,
            ..error_usage(fetched_at, "usage not available")
        };
    };

    let mut five_hour = Vec::new();
    let mut weekly = Vec::new();
    let mut scoped = Vec::new();
    if let Some(limits) = rate_limits.array_at("limits") {
        for limit in limits {
            let scope = limit
                .str_ptr("/scope/model/display_name")
                .map(str::to_owned);
            if limit.str_at("kind") == Some("session") {
                if let Some(window) = claude_window(limit, UsageWindowKind::FiveHour, scope) {
                    five_hour.push(window);
                }
            } else if limit.str_at("group") == Some("weekly")
                && let Some(window) = claude_window(limit, UsageWindowKind::Weekly, scope.clone())
            {
                if scope.is_some() {
                    scoped.push(window);
                } else {
                    weekly.push(window);
                }
            }
        }
    } else {
        if let Some(window) = rate_limits
            .get("five_hour")
            .filter(|value| !value.is_null())
            .and_then(|value| claude_window(value, UsageWindowKind::FiveHour, None))
        {
            five_hour.push(window);
        }
        if let Some(window) = rate_limits
            .get("seven_day")
            .filter(|value| !value.is_null())
            .and_then(|value| claude_window(value, UsageWindowKind::Weekly, None))
        {
            weekly.push(window);
        }
        for (key, label) in [("seven_day_opus", "Opus"), ("seven_day_sonnet", "Sonnet")] {
            if let Some(window) = rate_limits
                .get(key)
                .filter(|value| !value.is_null())
                .and_then(|value| {
                    claude_window(value, UsageWindowKind::Weekly, Some(label.to_owned()))
                })
            {
                scoped.push(window);
            }
        }
    }
    five_hour.extend(weekly);
    five_hour.extend(scoped);
    ProviderUsage {
        fetched_at,
        plan,
        windows: five_hour,
        error: None,
        credits: claude_credits(rate_limits),
        resets: None,
    }
}

fn claude_money(value: &Value) -> Option<(f64, Option<String>)> {
    let minor = value.i64_at("amount_minor")?;
    let exponent = i32::try_from(value.u64_at("exponent")?).ok()?;
    Some((
        minor as f64 / 10f64.powi(exponent),
        value.str_owned("currency"),
    ))
}

fn claude_credits(rate_limits: &Value) -> Vec<UsageCredit> {
    let Some(spend) = rate_limits.get("spend").filter(|value| !value.is_null()) else {
        return Vec::new();
    };
    let mut credits = Vec::new();
    if spend.bool_at("enabled") == Some(true) {
        let used = spend.get("used").and_then(claude_money);
        let limit = spend.get("limit").and_then(claude_money);
        credits.push(UsageCredit {
            currency: used
                .as_ref()
                .or(limit.as_ref())
                .and_then(|(_, currency)| currency.clone()),
            used: used.map(|(amount, _)| amount),
            limit: limit.map(|(amount, _)| amount),
            ..credit(UsageCreditKind::ExtraUsage)
        });
    }
    if let Some((balance, currency)) = spend.get("balance").and_then(claude_money) {
        credits.push(UsageCredit {
            currency,
            balance: Some(balance),
            ..credit(UsageCreditKind::Prepaid)
        });
    }
    credits
}

pub fn parse_antigravity_usage(value: &Value, fetched_at: u64) -> ProviderUsage {
    if value.str_at("status") != Some("SUCCESS") {
        let message = value
            .str_at("error")
            .filter(|text| !text.trim().is_empty())
            .unwrap_or("usage not available");
        return error_usage(fetched_at, message);
    }
    let Some(groups) = value.arr_ptr("/command/data/groups") else {
        return error_usage(fetched_at, "usage not available");
    };
    let mut windows = Vec::new();
    for group in groups {
        let scope = group
            .str_at("name")
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        let mut group_windows = Vec::new();
        for bucket in group.arr_slice("buckets") {
            let kind = match bucket.str_at("window") {
                Some("5h") => UsageWindowKind::FiveHour,
                Some("weekly") => UsageWindowKind::Weekly,
                _ => continue,
            };
            let Some(remaining) = bucket.f64_at("remaining_fraction") else {
                continue;
            };
            let used_percent = ((1.0 - remaining) * 100.0).clamp(0.0, 100.0) as f32;
            group_windows.push(UsageWindow {
                kind,
                scope: scope.clone(),
                used_percent,
                resets_at: bucket
                    .get("reset_time")
                    .and_then(rfc3339_seconds)
                    .filter(|&at| at > 0),
            });
        }
        sort_windows(&mut group_windows);
        windows.extend(group_windows);
    }
    if windows.is_empty() {
        return error_usage(fetched_at, "no usage windows reported");
    }
    let overage = value.flag_ptr("/command/data/overage_enabled");
    ProviderUsage {
        fetched_at,
        plan: None,
        windows,
        error: None,
        credits: overage
            .then(|| credit(UsageCreditKind::ExtraUsage))
            .into_iter()
            .collect(),
        resets: None,
    }
}

pub fn parse_grok_billing(value: &Value, fetched_at: u64) -> ProviderUsage {
    let Some(config) = value.get("config").filter(|value| !value.is_null()) else {
        return error_usage(fetched_at, "no billing reported");
    };
    let usd = |key: &str| {
        let amount = config.get(key).filter(|value| value.is_object())?;
        match amount.get("val") {
            Some(cents) => decimal(cents).map(|cents| cents / 100.0),
            None => Some(0.0),
        }
    };
    let period = |key: &str| {
        config
            .pointer(&format!("/currentPeriod/{key}"))
            .and_then(rfc3339_seconds)
    };
    let (start, end) = (period("start"), period("end"));
    let kind = match (start, end) {
        (Some(start), Some(end)) if end > start => u32::try_from((end - start) / 60)
            .ok()
            .map(UsageWindowKind::from_minutes),
        _ => (config.str_ptr("/currentPeriod/type") == Some("USAGE_PERIOD_TYPE_WEEKLY"))
            .then_some(UsageWindowKind::Weekly),
    };
    let windows: Vec<_> = kind
        .zip(config.f64_at("creditUsagePercent"))
        .map(|(kind, used_percent)| UsageWindow {
            kind,
            scope: None,
            used_percent: used_percent.clamp(0.0, 100.0) as f32,
            resets_at: end,
        })
        .into_iter()
        .collect();
    let mut credits = Vec::new();
    if let Some(balance) = usd("prepaidBalance") {
        credits.push(UsageCredit {
            currency: Some("USD".to_owned()),
            balance: Some(balance),
            ..credit(UsageCreditKind::Prepaid)
        });
    }
    if let Some(cap) = usd("onDemandCap").filter(|cap| *cap > 0.0) {
        credits.push(UsageCredit {
            currency: Some("USD".to_owned()),
            used: Some(usd("onDemandUsed").unwrap_or(0.0)),
            limit: Some(cap),
            resets_at: end,
            ..credit(UsageCreditKind::OnDemand)
        });
    }
    if windows.is_empty() && credits.is_empty() {
        return error_usage(fetched_at, "no billing reported");
    }
    ProviderUsage {
        fetched_at,
        plan: value.str_owned("subscription_tier"),
        windows,
        error: None,
        credits,
        resets: None,
    }
}

pub fn parse_opencode_usage_limits(value: &Value, fetched_at: u64) -> ProviderUsage {
    if value.is_null() {
        return error_usage(fetched_at, "not signed in to OpenCode Console");
    }
    let go = value.get("go").filter(|value| !value.is_null());
    let windows = go
        .into_iter()
        .flat_map(|go| {
            [
                ("rolling", UsageWindowKind::FiveHour),
                ("weekly", UsageWindowKind::Weekly),
                ("monthly", UsageWindowKind::Other { minutes: 43_200 }),
            ]
            .into_iter()
            .filter_map(|(key, kind)| {
                let meter = go.get(key)?;
                Some(UsageWindow {
                    kind,
                    scope: None,
                    used_percent: meter.f64_at("percent")?.clamp(0.0, 100.0) as f32,
                    resets_at: meter.u64_at("resetsAt").map(|ms| ms / 1000),
                })
            })
        })
        .collect();
    let credits = value
        .arr_slice("budgets")
        .iter()
        .map(|budget| {
            let models: Vec<&str> = budget
                .arr_slice("models")
                .iter()
                .filter_map(|model| model.str_at("name"))
                .collect();
            UsageCredit {
                scope: (budget.str_at("coverage") == Some("models") && !models.is_empty())
                    .then(|| models.join(", ")),
                currency: Some("USD".to_owned()),
                used: budget.get("spent").and_then(decimal),
                limit: budget.get("limit").and_then(decimal),
                resets_at: budget.u64_at("resetsAt").map(|ms| ms / 1000),
                ..credit(UsageCreditKind::Budget)
            }
        })
        .collect();
    ProviderUsage {
        fetched_at,
        plan: go.map(|_| "go".to_owned()),
        windows,
        error: None,
        credits,
        resets: None,
    }
}

pub async fn fetch_provider_usage(
    provider: ProviderKind,
    binary: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Option<ProviderUsage> {
    let payload = match provider {
        ProviderKind::Codex => agent::codex::read_rate_limits(binary, launch_env).await,
        ProviderKind::ClaudeCode => agent::claude::read_usage(binary, launch_env).await,
        ProviderKind::Antigravity => agent::antigravity::read_usage(binary, launch_env).await,
        ProviderKind::Grok => agent::grok::read_billing(binary, launch_env).await,
        ProviderKind::OpenCode => agent::opencode::read_usage_limits(binary, launch_env).await,
        ProviderKind::Pi | ProviderKind::Cursor | ProviderKind::Acp => return None,
    };
    usage_from_payload(provider, payload.map_err(|error| error.to_string()))
}

pub async fn redeem_usage_reset(
    provider: ProviderKind,
    binary: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Result<UsageResetOutcome, String> {
    let idempotency_key = uuid::Uuid::new_v4().to_string();
    let answer = match provider {
        ProviderKind::Codex => {
            agent::codex::redeem_reset_credit(binary, launch_env, idempotency_key).await
        }
        ProviderKind::ClaudeCode
        | ProviderKind::Antigravity
        | ProviderKind::Grok
        | ProviderKind::OpenCode
        | ProviderKind::Pi
        | ProviderKind::Cursor
        | ProviderKind::Acp => {
            return Err(format!(
                "{} has no usage reset to redeem",
                provider.display_name()
            ));
        }
    }
    .map_err(|error| error.to_string())?;
    match answer.str_at("outcome") {
        Some("reset") => Ok(UsageResetOutcome::Reset),
        Some("nothingToReset") => Ok(UsageResetOutcome::NothingToReset),
        Some("noCredit") => Ok(UsageResetOutcome::NoCredit),
        Some("alreadyRedeemed") => Ok(UsageResetOutcome::AlreadyRedeemed),
        other => Err(format!("unexpected reset outcome: {other:?}")),
    }
}

pub fn usage_from_payload(
    provider: ProviderKind,
    payload: Result<Value, String>,
) -> Option<ProviderUsage> {
    let fetched_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let parse = match provider {
        ProviderKind::Codex => parse_codex_rate_limits,
        ProviderKind::ClaudeCode => parse_claude_usage,
        ProviderKind::Antigravity => parse_antigravity_usage,
        ProviderKind::Grok => parse_grok_billing,
        ProviderKind::OpenCode => parse_opencode_usage_limits,
        ProviderKind::Pi | ProviderKind::Cursor | ProviderKind::Acp => return None,
    };
    Some(match payload {
        Ok(value) => parse(&value, fetched_at),
        Err(error) => error_usage(fetched_at, error),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(
        kind: UsageWindowKind,
        scope: Option<&str>,
        used_percent: f32,
        resets_at: Option<u64>,
    ) -> UsageWindow {
        UsageWindow {
            kind,
            scope: scope.map(str::to_owned),
            used_percent,
            resets_at,
        }
    }

    #[test]
    fn claude_usage_lists_the_session_week_and_model_weeks() {
        let usage = parse_claude_usage(
            &serde_json::json!({
                "subscription_type": "max",
                "rate_limits_available": true,
                "rate_limits": {
                    "five_hour": {"utilization": 12.0, "resets_at": "2026-01-02T03:00:00.000Z"},
                    "seven_day": {"utilization": 40.0, "resets_at": "2026-01-08T00:00:00.000Z"},
                    "seven_day_oauth_apps": null,
                    "seven_day_opus": null,
                    "seven_day_sonnet": {"utilization": 5.0, "resets_at": null},
                    "spend": {
                        "used": {"amount_minor": 0, "currency": "USD", "exponent": 2},
                        "limit": null, "percent": 0, "severity": "normal", "enabled": false,
                        "disabled_reason": null, "cap": null, "balance": null, "auto_reload": null
                    }
                }
            }),
            7,
        );
        assert!(usage.credits.is_empty());
        let extra = parse_claude_usage(
            &serde_json::json!({
                "subscription_type": "max",
                "rate_limits_available": true,
                "rate_limits": {"spend": {
                    "used": {"amount_minor": 1234, "currency": "USD", "exponent": 2},
                    "limit": {"amount_minor": 5000, "currency": "USD", "exponent": 2},
                    "enabled": true,
                    "balance": {"amount_minor": 2500, "currency": "USD", "exponent": 2}
                }}
            }),
            7,
        );
        assert_eq!(
            extra.credits,
            [
                UsageCredit {
                    currency: Some("USD".into()),
                    used: Some(12.34),
                    limit: Some(50.0),
                    ..credit(UsageCreditKind::ExtraUsage)
                },
                UsageCredit {
                    currency: Some("USD".into()),
                    balance: Some(25.0),
                    ..credit(UsageCreditKind::Prepaid)
                }
            ]
        );
        assert_eq!(
            (usage.plan.as_deref(), usage.error.as_deref()),
            (Some("max"), None)
        );
        assert_eq!(
            usage.windows,
            [
                win(UsageWindowKind::FiveHour, None, 12.0, Some(1_767_322_800)),
                win(UsageWindowKind::Weekly, None, 40.0, Some(1_767_830_400)),
                win(UsageWindowKind::Weekly, Some("Sonnet"), 5.0, None),
            ]
        );

        let api_key = parse_claude_usage(
            &serde_json::json!({"subscription_type": null, "rate_limits_available": false, "rate_limits": null}),
            7,
        );
        assert!(api_key.error.is_some() && api_key.windows.is_empty());
    }

    #[test]
    fn codex_rate_limits_list_the_five_hour_window_before_the_week() {
        let usage = parse_codex_rate_limits(
            &serde_json::json!({
                "rateLimits": {
                    "limitId": "codex", "planType": "plus",
                    "primary": {"usedPercent": 30, "windowDurationMins": 10080, "resetsAt": 1_767_830_400},
                    "secondary": {"usedPercent": 4, "windowDurationMins": 300, "resetsAt": null},
                    "credits": {"hasCredits": true, "unlimited": false, "balance": "4179.64"},
                    "individualLimit": null
                },
                "rateLimitResetCredits": {"availableCount": 2, "credits": [
                    {"id": "rc_1", "resetType": "codexRateLimits", "status": "available", "grantedAt": 1_767_000_000, "expiresAt": 1_768_000_000, "title": null, "description": null},
                    {"id": "rc_2", "resetType": "codexRateLimits", "status": "available", "grantedAt": 1_767_000_000, "expiresAt": 1_769_000_000, "title": null, "description": null}
                ]}
            }),
            7,
        );
        assert_eq!(usage.plan.as_deref(), Some("plus"));
        assert_eq!(
            usage.windows,
            [
                win(UsageWindowKind::FiveHour, None, 4.0, None),
                win(UsageWindowKind::Weekly, None, 30.0, Some(1_767_830_400))
            ]
        );
        assert_eq!(
            usage.credits,
            [UsageCredit {
                balance: Some(4179.64),
                ..credit(UsageCreditKind::Credits)
            }]
        );
        assert_eq!(
            usage.resets,
            Some(UsageResets {
                available: 2,
                expires_at: Some(1_768_000_000),
                redeemable: true
            })
        );

        let spent = parse_codex_rate_limits(
            &serde_json::json!({
                "rateLimits": {
                    "limitId": "codex", "planType": "prolite",
                    "primary": {"usedPercent": 100, "windowDurationMins": 10080, "resetsAt": 1_799_108_334},
                    "secondary": null,
                    "credits": {"hasCredits": false, "unlimited": false, "balance": "0"},
                    "individualLimit": null
                },
                "rateLimitResetCredits": {"availableCount": 0, "credits": []}
            }),
            7,
        );
        assert_eq!((spent.credits[0].balance, spent.resets), (Some(0.0), None));
    }

    #[test]
    fn antigravity_usage_lists_five_hour_before_weekly_for_each_group() {
        let usage = parse_antigravity_usage(
            &serde_json::json!({
                "status": "SUCCESS",
                "command": {"name": "usage", "data": {"overage_enabled": true, "groups": [
                    {"name": "Gemini Models", "buckets": [
                        {"id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.75, "reset_time": "2026-01-08T00:00:00Z"},
                        {"id": "gemini-5h", "window": "5h", "remaining_fraction": 0.6, "reset_time": "2026-01-02T03:00:00Z"}
                    ]},
                    {"name": "Claude and GPT models", "buckets": [
                        {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.5, "reset_time": "2026-01-08T00:00:00Z"},
                        {"id": "3p-5h", "window": "5h", "remaining_fraction": 1.0, "reset_time": "1970-01-01T00:00:00Z"}
                    ]}
                ]}}
            }),
            7,
        );
        assert_eq!(usage.error, None);
        assert_eq!(
            usage.windows,
            [
                win(
                    UsageWindowKind::FiveHour,
                    Some("Gemini Models"),
                    40.0,
                    Some(1_767_322_800)
                ),
                win(
                    UsageWindowKind::Weekly,
                    Some("Gemini Models"),
                    25.0,
                    Some(1_767_830_400)
                ),
                win(
                    UsageWindowKind::FiveHour,
                    Some("Claude and GPT models"),
                    0.0,
                    None
                ),
                win(
                    UsageWindowKind::Weekly,
                    Some("Claude and GPT models"),
                    50.0,
                    Some(1_767_830_400)
                ),
            ]
        );
        assert_eq!(usage.credits, [credit(UsageCreditKind::ExtraUsage)]);
        let failed = parse_antigravity_usage(
            &serde_json::json!({"status": "ERROR", "error": "authentication required"}),
            7,
        );
        assert_eq!(failed.error.as_deref(), Some("authentication required"));
        assert!(failed.windows.is_empty());
    }

    /// Shape: `BillingConfigResponse` in xai-org/grok-build, amounts in USD cents.
    #[test]
    fn grok_billing_is_the_period_window_the_prepaid_balance_and_on_demand_spend() {
        let usage = parse_grok_billing(
            &serde_json::json!({"config": {
                "creditUsagePercent": 62.5,
                "currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY", "start": "2026-01-01T00:00:00Z", "end": "2026-01-08T00:00:00Z"},
                "prepaidBalance": {"val": "1250"},
                "onDemandCap": {"val": 2000},
                "onDemandUsed": {}
            }}),
            7,
        );
        assert_eq!(usage.error, None);
        assert_eq!(
            usage.windows,
            [win(
                UsageWindowKind::Weekly,
                None,
                62.5,
                Some(1_767_830_400)
            )]
        );
        assert_eq!(
            usage.credits,
            [
                UsageCredit {
                    currency: Some("USD".into()),
                    balance: Some(12.5),
                    ..credit(UsageCreditKind::Prepaid)
                },
                UsageCredit {
                    currency: Some("USD".into()),
                    used: Some(0.0),
                    limit: Some(20.0),
                    resets_at: Some(1_767_830_400),
                    ..credit(UsageCreditKind::OnDemand)
                }
            ]
        );
        assert!(
            parse_grok_billing(&serde_json::json!({}), 7)
                .error
                .is_some()
        );
    }

    /// Shape: `UsageLimits.Info` of OpenCode's `/api/experimental/usage/limits`.
    #[test]
    fn opencode_limits_are_the_go_meters_and_the_console_budgets() {
        let usage = parse_opencode_usage_limits(
            &serde_json::json!({
                "workspace": {"id": "wrk_1", "name": "Personal", "usageURL": "https://opencode.ai/workspace/wrk_1/usage"},
                "go": {
                    "rolling": {"percent": 20, "limited": false, "resetsAt": 1_767_322_800_000_u64},
                    "weekly": {"percent": 45, "limited": false, "resetsAt": 1_767_830_400_000_u64},
                    "monthly": {"percent": 100, "limited": true, "resetsAt": 1_769_904_000_000_u64}
                },
                "budgets": [{
                    "id": "rule_1", "limit": 50, "spent": 12.5, "scope": "each", "per": "set",
                    "coverage": "models", "models": [{"providerID": "anthropic", "modelID": "claude-opus", "name": "Claude Opus", "spent": 12.5}],
                    "vendors": [], "picked": true, "shared": false, "resetsAt": 1_769_904_000_000_u64
                }]
            }),
            7,
        );
        assert_eq!(usage.plan.as_deref(), Some("go"));
        assert_eq!(
            usage.windows,
            [
                win(UsageWindowKind::FiveHour, None, 20.0, Some(1_767_322_800)),
                win(UsageWindowKind::Weekly, None, 45.0, Some(1_767_830_400)),
                win(
                    UsageWindowKind::Other { minutes: 43_200 },
                    None,
                    100.0,
                    Some(1_769_904_000)
                ),
            ]
        );
        assert_eq!(
            usage.credits,
            [UsageCredit {
                scope: Some("Claude Opus".into()),
                currency: Some("USD".into()),
                used: Some(12.5),
                limit: Some(50.0),
                resets_at: Some(1_769_904_000),
                ..credit(UsageCreditKind::Budget)
            }]
        );
        let signed_out = parse_opencode_usage_limits(&serde_json::Value::Null, 7);
        assert!(signed_out.error.is_some() && signed_out.windows.is_empty());
    }

    #[test]
    #[ignore = "requires installed and signed-in Codex and Claude Code CLIs"]
    fn live_provider_usage() {
        smol::block_on(async {
            for provider in [ProviderKind::Codex, ProviderKind::ClaudeCode] {
                let usage = fetch_provider_usage(provider, None, LaunchEnv::default())
                    .await
                    .expect("supported provider");
                println!("{provider:?}: {usage:#?}");
                assert!(usage.error.is_none() && !usage.windows.is_empty());
            }
        });
    }
}
