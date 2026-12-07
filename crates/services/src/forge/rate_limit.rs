use std::{
    collections::HashMap,
    time::{Duration, SystemTime},
};

#[derive(Default)]
pub(crate) struct RateLimits {
    pauses: HashMap<(String, String), Pause>,
}

#[derive(Default)]
struct Pause {
    attempt: u32,
    generation: u64,
    retry_at: Option<SystemTime>,
}

impl RateLimits {
    pub(crate) fn admit(
        &self,
        host: &str,
        credential: &str,
        interactive: bool,
    ) -> Result<u64, SystemTime> {
        let pause = self.pauses.get(&(host.to_owned(), credential.to_owned()));
        if !interactive
            && let Some(retry_at) = pause
                .and_then(|pause| pause.retry_at)
                .filter(|retry_at| *retry_at > SystemTime::now())
        {
            return Err(retry_at);
        }
        Ok(pause.map_or(0, |pause| pause.generation))
    }

    pub(crate) fn refused(
        &mut self,
        host: &str,
        credential: &str,
        lease: u64,
        explicit: Option<SystemTime>,
    ) -> SystemTime {
        let now = SystemTime::now();
        let explicit = explicit.filter(|time| *time > now);
        let pause = self
            .pauses
            .entry((host.to_owned(), credential.to_owned()))
            .or_default();
        if pause.generation > lease {
            if let Some(explicit) = explicit
                && pause.retry_at.is_none_or(|old| explicit > old)
            {
                pause.retry_at = Some(explicit);
            }
            return pause.retry_at.unwrap_or(now);
        }
        pause.attempt = pause.attempt.saturating_add(1);
        let cooldown = 60_u64
            .saturating_mul(2_u64.saturating_pow(pause.attempt - 1))
            .min(900);
        let proposed = explicit.unwrap_or(now + Duration::from_secs(cooldown));
        let retry_at = pause
            .retry_at
            .filter(|time| *time > now)
            .map_or(proposed, |old| old.max(proposed));
        pause.retry_at = Some(retry_at);
        pause.generation = pause.generation.max(lease) + 1;
        retry_at
    }

    pub(crate) fn succeeded(&mut self, host: &str, credential: &str, lease: u64) {
        if let Some(pause) = self
            .pauses
            .get_mut(&(host.to_owned(), credential.to_owned()))
            && pause.generation == lease
            && pause.retry_at.is_none_or(|time| time <= SystemTime::now())
        {
            pause.attempt = 0;
            pause.retry_at = None;
        }
    }
}
