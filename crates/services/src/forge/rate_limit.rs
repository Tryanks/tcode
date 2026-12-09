use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
struct Snapshot {
    remaining: u64,
    reset: SystemTime,
}

#[derive(Default)]
pub(crate) struct RateLimits {
    pauses: HashMap<(String, String), Pause>,
    quotas: HashMap<(String, String, String), Snapshot>,
}

#[derive(Default)]
struct Pause {
    attempt: u32,
    generation: u64,
    retry_at: Option<SystemTime>,
}

pub(crate) fn header_u64(headers: &BTreeMap<String, String>, name: &str) -> Option<u64> {
    headers.get(name)?.trim().parse().ok()
}

fn reset_time(value: Option<&str>) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(value?.trim().parse().ok()?))
}

fn parse_retry_after(value: &str) -> Option<SystemTime> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return SystemTime::now().checked_add(Duration::from_secs(seconds));
    }
    let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
    UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(at.timestamp()).ok()?))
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

    pub(crate) fn admit_resource(
        &self,
        host: &str,
        credential: &str,
        resource: &str,
        interactive: bool,
    ) -> Result<u64, SystemTime> {
        let lease = self.admit(host, credential, interactive)?;
        if let Some(snapshot) =
            self.quotas
                .get(&(host.to_owned(), resource.to_owned(), credential.to_owned()))
            && snapshot.reset > SystemTime::now()
            && snapshot.remaining == 0
        {
            return Err(snapshot.reset);
        }
        Ok(lease)
    }

    pub(crate) fn observe(&mut self, host: &str, scope: &str, headers: &BTreeMap<String, String>) {
        let Some(resource) = headers
            .get("x-ratelimit-resource")
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
        else {
            return;
        };
        let (Some(remaining), Some(reset)) = (
            header_u64(headers, "x-ratelimit-remaining"),
            reset_time(headers.get("x-ratelimit-reset").map(String::as_str)),
        ) else {
            return;
        };
        let key = (host.to_owned(), resource.to_owned(), scope.to_owned());
        if self.quotas.get(&key).is_some_and(|old| old.reset > reset) {
            return;
        }
        self.quotas.insert(key, Snapshot { remaining, reset });
    }

    pub(crate) fn refused_from_headers(
        &mut self,
        host: &str,
        credential: &str,
        lease: u64,
        retry_after: Option<&str>,
        reset: Option<&str>,
    ) -> SystemTime {
        let now = SystemTime::now();
        let explicit = retry_after
            .and_then(parse_retry_after)
            .filter(|time| *time > now)
            .or_else(|| reset_time(reset).filter(|time| *time > now));
        self.refused(host, credential, lease, explicit)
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
