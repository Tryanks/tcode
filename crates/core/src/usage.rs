crate::serde_types! {
    pub struct UsageTokens @default @copy @eq {
        ? uncached_input: Option<u64>, ? cache_read: Option<u64>, ? cache_write: Option<u64>,
        ? cache_write_1h: Option<u64>, ? output: Option<u64>, ? reasoning: Option<u64>,
    }
    pub struct UsageCost @default @copy {
        input_usd: f64, cache_read_usd: f64, cache_write_usd: f64, output_usd: f64,
        unsplit_usd: f64, unpriced_records: u64, unpriced_tokens: u64,
    }
    pub enum UsageWindowKind @copy @eq @hash @snake { FiveHour, Weekly, Other { minutes: u32 } }
    pub struct UsageWindow { kind: UsageWindowKind, scope: Option<String>, used_percent: f32, resets_at: Option<u64> }
    pub enum UsageCreditKind @copy @eq @hash @snake { Credits, Prepaid, ExtraUsage, OnDemand, Budget }
    pub struct UsageCredit {
        kind: UsageCreditKind, ? scope: Option<String>, ? currency: Option<String>,
        ? balance: Option<f64>, ? used: Option<f64>, ? limit: Option<f64>,
        ? unlimited: bool, ? resets_at: Option<u64>,
    }
    pub struct UsageResets @eq @default { available: u64, ? expires_at: Option<u64>, ? redeemable: bool }
    pub enum UsageResetOutcome @copy @eq @snake { Reset, NothingToReset, NoCredit, AlreadyRedeemed }
    pub struct ProviderUsage @default {
        fetched_at: u64, plan: Option<String>, windows: Vec<UsageWindow>, error: Option<String>,
        ? credits: Vec<UsageCredit>, ? resets: Option<UsageResets>,
    }
}

impl UsageCost {
    pub fn total_usd(self) -> f64 {
        self.input_usd
            + self.cache_read_usd
            + self.cache_write_usd
            + self.output_usd
            + self.unsplit_usd
    }

    pub fn accumulate(&mut self, other: Self) {
        self.input_usd += other.input_usd;
        self.cache_read_usd += other.cache_read_usd;
        self.cache_write_usd += other.cache_write_usd;
        self.output_usd += other.output_usd;
        self.unsplit_usd += other.unsplit_usd;
        self.unpriced_records += other.unpriced_records;
        self.unpriced_tokens = self.unpriced_tokens.saturating_add(other.unpriced_tokens);
    }
}

impl UsageTokens {
    pub fn total(self) -> u64 {
        [
            self.uncached_input,
            self.cache_read,
            self.cache_write,
            self.output,
        ]
        .into_iter()
        .flatten()
        .fold(0, u64::saturating_add)
    }

    pub fn accumulate(&mut self, other: Self) {
        fn add(total: &mut Option<u64>, amount: Option<u64>) {
            if let Some(amount) = amount {
                *total = Some(total.unwrap_or_default().saturating_add(amount));
            }
        }
        add(&mut self.uncached_input, other.uncached_input);
        add(&mut self.cache_read, other.cache_read);
        add(&mut self.cache_write, other.cache_write);
        add(&mut self.cache_write_1h, other.cache_write_1h);
        add(&mut self.output, other.output);
        add(&mut self.reasoning, other.reasoning);
    }
}

impl UsageWindowKind {
    pub fn from_minutes(minutes: u32) -> Self {
        match minutes {
            300 => Self::FiveHour,
            10_080 => Self::Weekly,
            other => Self::Other { minutes: other },
        }
    }

    pub fn minutes(self) -> u32 {
        match self {
            Self::FiveHour => 300,
            Self::Weekly => 10_080,
            Self::Other { minutes } => minutes,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsagePace {
    Ahead,
    Even,
    Under,
}

impl UsageWindow {
    fn length_secs(&self) -> u64 {
        u64::from(self.kind.minutes()) * 60
    }

    fn elapsed_secs(&self, now: u64) -> Option<u64> {
        let left = self.resets_at?.checked_sub(now).filter(|left| *left > 0)?;
        Some(self.length_secs().saturating_sub(left))
    }

    pub fn target_percent(&self, now: u64, spent_before_reset: u64) -> Option<f32> {
        let elapsed = self.elapsed_secs(now)?;
        let spent_after = self
            .length_secs()
            .checked_sub(spent_before_reset)
            .filter(|secs| *secs > 0)?;
        Some((elapsed as f32 / spent_after as f32 * 100.0).min(100.0))
    }

    pub fn pace(&self, now: u64, spent_before_reset: u64) -> Option<UsagePace> {
        let target = self.target_percent(now, spent_before_reset)?;
        if self.used_percent >= 100.0 {
            return None;
        }
        let lead = self.used_percent - target;
        Some(if lead > 5.0 {
            UsagePace::Ahead
        } else if lead < -5.0 {
            UsagePace::Under
        } else {
            UsagePace::Even
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_paced_to_be_spent_ahead_of_its_reset() {
        let reading = |used_percent, resets_at, now| {
            let window = UsageWindow {
                kind: UsageWindowKind::FiveHour,
                scope: None,
                used_percent,
                resets_at,
            };
            (window.target_percent(now, 3_600), window.pace(now, 3_600))
        };
        let resets_at = Some(118_000);
        assert_eq!(
            reading(60.0, resets_at, 107_200),
            (Some(50.0), Some(UsagePace::Ahead))
        );
        assert_eq!(
            reading(52.0, resets_at, 107_200),
            (Some(50.0), Some(UsagePace::Even))
        );
        assert_eq!(reading(100.0, resets_at, 107_200), (Some(50.0), None));
        assert_eq!(
            reading(90.0, resets_at, 114_400),
            (Some(100.0), Some(UsagePace::Under))
        );
        assert_eq!(
            reading(90.0, resets_at, 116_200),
            (Some(100.0), Some(UsagePace::Under))
        );
        assert_eq!(reading(90.0, resets_at, 118_000), (None, None));
        assert_eq!(reading(90.0, None, 107_200), (None, None));
    }
}
