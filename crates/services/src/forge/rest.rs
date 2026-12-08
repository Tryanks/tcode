use super::{
    Anchoring, Checkout, CliFailure, Forge, ForgeError, ForgeErrorKind, Held, Moved, RateLimits,
    Repository, Summary, Tails, ViewedMarks, account, held, http, media, same_origin, unparsed,
};
use crate::settings::SettingsStore;
use std::{
    collections::{BTreeMap, HashMap},
    hash::Hash,
    io::Read as _,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tcode_core::{
    pull_request::{
        ChecksState, HostKind, HostTerms, Mergeability, PullRequestKey,
        PullRequestReviewDraftComment,
    },
    pull_request_watch::{CheckStatus, PullRequestCheck, PullRequestRemark, PullRequestWatchRead},
    session::ReviewSide,
    settings::{CredentialSource, HostProblem, HostSettings, HostStatus, TokenCheck},
};
use tcode_protocol::{
    PullRequestAction, PullRequestActionResult as Outcome, PullRequestActionState,
    PullRequestCapabilities, PullRequestComment, PullRequestConversation, PullRequestFileText,
    PullRequestFiles, PullRequestLabelCandidates, PullRequestMedia, PullRequestMergeState,
    PullRequestReaction, PullRequestReactionContent, PullRequestRead, PullRequestReadResponse,
    PullRequestRejection as Rejection, PullRequestReviewThread, PullRequestReviewVerdict,
    PullRequestReviewerCandidate, PullRequestReviewerCandidates, PullRequestThreadReplies,
    PullRequestViewedFiles,
};

const REDIRECTS: usize = 3;
pub(crate) const READ_TTL: Duration = Duration::from_secs(60);
pub(crate) const TEXT_TTL: Duration = Duration::from_secs(600);
pub(crate) const FILE_BYTES: usize = 1024 * 1024;
pub(crate) const ANONYMOUS: &str = "anonymous";

pub(crate) fn error(kind: ForgeErrorKind, description: impl Into<String>) -> ForgeError {
    ForgeError {
        kind,
        description: description.into(),
    }
}

pub(crate) fn nonempty(value: impl AsRef<str>) -> Option<String> {
    let value = value.as_ref().trim();
    (!value.is_empty()).then(|| value.to_owned())
}

pub(crate) fn find_program(
    environment: &BTreeMap<String, String>,
    names: &[&str],
) -> Option<PathBuf> {
    let path = environment.get("PATH")?;
    std::env::split_paths(path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|program| program.is_file())
}

pub(crate) fn git_credential_password(
    program: PathBuf,
    args: &[&str],
    input: &str,
    environment: &BTreeMap<String, String>,
    scrub: &[&str],
    tool: &'static str,
    absent: impl Fn(&http::CliFailure) -> bool,
) -> Result<Option<String>, ForgeError> {
    let output = match http::run_cli(program, args, Some(input), environment, scrub, true) {
        Ok(output) => output,
        Err(failure) if absent(&failure) => return Ok(None),
        Err(failure) => return Err(failure.error(tool)),
    };
    Ok(output
        .lines()
        .find_map(|line| line.strip_prefix("password="))
        .and_then(nonempty))
}

#[derive(Clone)]
pub(crate) struct Cached<V> {
    pub(crate) value: V,
    pub(crate) expires: Instant,
}

#[derive(Clone)]
pub(crate) struct RestCredential {
    pub(crate) authorization: String,
    pub(crate) verification: String,
    pub(crate) source: CredentialSource,
}

impl RestCredential {
    pub(crate) fn prefixed(prefix: &'static str, token: &str, source: CredentialSource) -> Self {
        Self {
            verification: crate::settings::credential_fingerprint(token, None),
            authorization: format!("{prefix}{token}"),
            source,
        }
    }

    pub(crate) fn basic(
        user: &str,
        token: &str,
        fingerprint_user: Option<&str>,
        source: CredentialSource,
    ) -> Self {
        use base64::Engine as _;
        Self {
            verification: crate::settings::credential_fingerprint(token, fingerprint_user),
            authorization: format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("{user}:{token}"))
            ),
            source,
        }
    }

    pub(crate) fn auth(&self, record_unauthorized: bool) -> Auth<'_> {
        Auth {
            authorization: &self.authorization,
            verification: &self.verification,
            source: &self.source,
            record_unauthorized,
        }
    }

    pub(crate) fn bearer(&self) -> bool {
        self.authorization.starts_with("Bearer ")
    }

    pub(crate) fn fingerprint(&self) -> String {
        use sha2::Digest as _;
        let digest = sha2::Sha256::digest(self.authorization.as_bytes());
        digest[..8].iter().map(|b| format!("{b:02x}")).collect()
    }
}

pub(crate) type TokenCache<C = RestCredential> =
    Mutex<HashMap<String, Cached<Result<Option<C>, ForgeError>>>>;

pub(crate) fn cached_lookup<K, V>(
    cache: &Mutex<HashMap<K, Cached<V>>>,
    key: K,
    ttl_secs: impl FnOnce(&V) -> u64,
    compute: impl FnOnce() -> V,
) -> V
where
    K: Eq + Hash,
    V: Clone,
{
    if let Some(cached) = cache
        .lock()
        .unwrap()
        .get(&key)
        .filter(|cached| cached.expires > Instant::now())
    {
        return cached.value.clone();
    }
    let value = compute();
    let ttl = ttl_secs(&value);
    let mut locked = cache.lock().unwrap();
    locked.retain(|_, cached| cached.expires > Instant::now());
    locked.insert(
        key,
        Cached {
            value: value.clone(),
            expires: Instant::now() + Duration::from_secs(ttl),
        },
    );
    value
}

pub(crate) type ViewerCache<V = serde_json::Value> = Mutex<HashMap<String, Cached<V>>>;

pub(crate) fn cached_result<K, V, E>(
    cache: &Mutex<HashMap<K, Cached<V>>>,
    key: K,
    ttl_secs: u64,
    compute: impl FnOnce() -> Result<V, E>,
) -> Result<V, E>
where
    K: Eq + Hash,
    V: Clone,
{
    if let Some(cached) = cache
        .lock()
        .unwrap()
        .get(&key)
        .filter(|cached| cached.expires > Instant::now())
    {
        return Ok(cached.value.clone());
    }
    let value = compute()?;
    let mut locked = cache.lock().unwrap();
    locked.retain(|_, cached| cached.expires > Instant::now());
    locked.insert(
        key,
        Cached {
            value: value.clone(),
            expires: Instant::now() + Duration::from_secs(ttl_secs),
        },
    );
    Ok(value)
}

#[derive(Default)]
pub(crate) struct KnownHosts {
    inner: RwLock<BTreeMap<String, HostKind>>,
}

impl KnownHosts {
    pub(crate) fn names(&self) -> Vec<String> {
        self.inner.read().unwrap().keys().cloned().collect()
    }

    pub(crate) fn kind(&self, host: &str) -> Option<HostKind> {
        self.inner.read().unwrap().get(host).copied()
    }

    pub(crate) fn insert_configured(&self, hosts: &BTreeMap<String, HostSettings>) {
        let mut known = self.inner.write().unwrap();
        known.retain(|host, _| !hosts.contains_key(host));
        known.extend(hosts.iter().map(|(h, c)| (h.clone(), c.kind)));
    }

    pub(crate) fn ensure(&self, hosts: impl IntoIterator<Item = (String, HostKind)>) {
        let mut known = self.inner.write().unwrap();
        for (host, kind) in hosts {
            known.entry(host).or_insert(kind);
        }
    }
}

pub(crate) struct RestHostSpec {
    pub(crate) env_token: &'static str,
    pub(crate) cli_tool: Option<&'static str>,
    pub(crate) cli_login: fn(&str) -> String,
    pub(crate) token_url: fn(&str) -> String,
    pub(crate) access_token_url: Option<&'static str>,
    pub(crate) token_scopes: &'static [&'static str],
}

pub(crate) fn parse_cli_json<T: serde::de::DeserializeOwned>(
    tool: &str,
    subcommand: &str,
    output: &str,
) -> Result<T, ForgeError> {
    serde_json::from_str(output).map_err(|error| {
        CliFailure {
            exited: false,
            said: format!("{tool} {subcommand} answered with what is not its JSON: {error}"),
        }
        .error(tool)
    })
}

#[derive(Debug)]
pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
    pub(crate) truncated: bool,
    pub(crate) next_page: Option<u32>,
    pub(crate) label: &'static str,
}

impl Response {
    pub(crate) fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, ForgeError> {
        if self.truncated {
            return Err(error(
                ForgeErrorKind::TooLarge,
                format!("{} response too large", self.label),
            ));
        }
        serde_json::from_slice(&self.body).map_err(|_| {
            error(
                ForgeErrorKind::Uncertain,
                format!("{} response unreadable", self.label),
            )
        })
    }
}

pub(crate) struct Request<'a> {
    pub(crate) method: &'a str,
    pub(crate) path: String,
    pub(crate) body: Option<serde_json::Value>,
    pub(crate) accept: &'a str,
    pub(crate) operation: &'static str,
    pub(crate) write: bool,
    pub(crate) limit: Option<usize>,
}

impl<'a> Request<'a> {
    pub(crate) fn get(path: impl Into<String>, operation: &'static str) -> Self {
        Self {
            method: "GET",
            path: path.into(),
            body: None,
            accept: "application/json",
            operation,
            write: false,
            limit: None,
        }
    }

    pub(crate) fn write(
        method: &'a str,
        path: impl Into<String>,
        body: Option<serde_json::Value>,
        operation: &'static str,
    ) -> Self {
        Self {
            method,
            body,
            write: true,
            ..Self::get(path, operation)
        }
    }

    pub(crate) fn file_text(path: impl Into<String>) -> Self {
        Self {
            accept: "application/octet-stream",
            limit: Some(FILE_BYTES),
            ..Self::get(path, "FileText")
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Redirects {
    None,
    SameOrigin,
    SignIn,
}

pub(crate) struct Auth<'a> {
    pub(crate) authorization: &'a str,
    pub(crate) verification: &'a str,
    pub(crate) source: &'a CredentialSource,
    pub(crate) record_unauthorized: bool,
}

pub(crate) struct RestCore {
    pub(crate) kind: HostKind,
    pub(crate) label: &'static str,
    pub(crate) tag: &'static str,
    pub(crate) deadline: Duration,
    pub(crate) store: SettingsStore,
    pub(crate) environment: BTreeMap<String, String>,
    pub(crate) hosts: RwLock<BTreeMap<String, HostSettings>>,
    pub(crate) agent: ureq::Agent,
    pub(crate) rate_limits: Mutex<RateLimits>,
}

impl RestCore {
    pub(crate) fn new(
        kind: HostKind,
        label: &'static str,
        tag: &'static str,
        store: SettingsStore,
        environment: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        Self {
            kind,
            label,
            tag,
            deadline: Duration::from_secs(60),
            store,
            environment: environment.into_iter().collect(),
            hosts: RwLock::default(),
            agent: http::agent(),
            rate_limits: Mutex::default(),
        }
    }

    pub(crate) fn account_id(host: &str, viewer: Option<&str>) -> String {
        format!("{host}:{}", viewer.unwrap_or(ANONYMOUS))
    }

    pub(crate) fn configure(&self, hosts: BTreeMap<String, HostSettings>) {
        *self.hosts.write().unwrap() = hosts;
    }

    pub(crate) fn configure_kind(
        &self,
        hosts: BTreeMap<String, HostSettings>,
        accept: impl Fn(HostKind) -> bool,
        known: Option<&KnownHosts>,
    ) {
        let own: BTreeMap<_, _> = hosts
            .into_iter()
            .filter(|(_, choice)| accept(choice.kind))
            .collect();
        if let Some(known) = known {
            known.insert_configured(&own);
        }
        self.configure(own);
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn collect_statuses(
        &self,
        spec: &RestHostSpec,
        detected: impl IntoIterator<Item = String>,
        listing_problem: Option<HostProblem>,
        cli_available: bool,
        kind_for: impl Fn(&str) -> HostKind,
        credential: impl Fn(&str) -> Result<Option<RestCredential>, ForgeError>,
        known: Option<&KnownHosts>,
    ) -> BTreeMap<String, HostStatus> {
        let configured = self.configured();
        let mut hosts: BTreeMap<String, (HostKind, bool)> = configured
            .iter()
            .map(|(host, choice)| (host.clone(), (choice.kind, true)))
            .collect();
        for host in detected {
            let kind = kind_for(&host);
            hosts
                .entry(host)
                .and_modify(|(_, added)| *added = false)
                .or_insert((kind, false));
        }
        if let Some(known) = known {
            known.ensure(hosts.iter().map(|(h, (k, _))| (h.clone(), *k)));
        }
        hosts
            .into_iter()
            .map(|(host, (kind, added))| {
                let enabled = configured.get(&host).is_none_or(|choice| choice.enabled);
                let cli = spec
                    .cli_tool
                    .map(|tool| (tool, cli_available.then(|| (spec.cli_login)(&host))));
                let status = self.status_entry(
                    &host,
                    kind,
                    added,
                    enabled,
                    credential(&host),
                    listing_problem.clone(),
                    cli,
                    spec.env_token,
                    spec.cli_tool,
                    Some((spec.token_url)(&host)),
                    spec.access_token_url.map(str::to_owned),
                    spec.token_scopes.iter().map(|s| (*s).to_owned()).collect(),
                );
                (host, status)
            })
            .collect()
    }

    pub(crate) fn configured(&self) -> BTreeMap<String, HostSettings> {
        self.hosts.read().unwrap().clone()
    }

    pub(crate) fn enabled(&self, authority: &str) -> bool {
        self.hosts
            .read()
            .unwrap()
            .get(authority)
            .is_none_or(|choice| choice.enabled)
    }

    pub(crate) fn token_saved(&self, kind: HostKind, authority: &str) -> bool {
        self.store
            .token(kind, authority)
            .is_ok_and(|token| token.and_then(nonempty).is_some())
    }

    pub(crate) fn assessed_of(
        &self,
        authority: &str,
        credential: &RestCredential,
    ) -> (Option<HostProblem>, Option<String>) {
        self.assessed(authority, &credential.source, &credential.verification)
    }

    pub(crate) fn identify_credential(
        &self,
        authority: &str,
        credential: Result<Option<RestCredential>, ForgeError>,
        whose: impl FnOnce(&RestCredential) -> account::Whose,
    ) {
        if let Ok(Some(credential)) = credential {
            self.identify(
                authority,
                &credential.source,
                &credential.verification,
                || whose(&credential),
            );
        }
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn resolve_token_credential(
        &self,
        authority: &str,
        store_kind: HostKind,
        prefix: &'static str,
        env_name: &'static str,
        env_token: Option<String>,
        cli_tool: &'static str,
        tokens: &TokenCache,
        cli_lookup: impl FnOnce() -> Result<Option<String>, ForgeError>,
    ) -> Result<Option<RestCredential>, ForgeError> {
        if !self.enabled(authority) {
            return Err(error(
                ForgeErrorKind::HostDisabled,
                format!("{} host turned off", self.label),
            ));
        }
        if let Some(token) = self
            .store
            .token(store_kind, authority)
            .map_err(ForgeError::credentials_unreadable)?
            .and_then(nonempty)
        {
            return Ok(Some(RestCredential::prefixed(
                prefix,
                &token,
                CredentialSource::Saved,
            )));
        }
        if let Some(token) = env_token {
            return Ok(Some(RestCredential::prefixed(
                prefix,
                &token,
                CredentialSource::Env {
                    name: env_name.into(),
                },
            )));
        }
        cached_lookup(
            tokens,
            authority.to_owned(),
            |value| {
                if matches!(value, Ok(Some(_))) {
                    300
                } else {
                    10
                }
            },
            || {
                cli_lookup().map(|found| {
                    found.map(|token| {
                        RestCredential::prefixed(
                            prefix,
                            &token,
                            CredentialSource::Cli {
                                tool: cli_tool.into(),
                            },
                        )
                    })
                })
            },
        )
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn status_entry(
        &self,
        host: &str,
        kind: HostKind,
        added: bool,
        enabled: bool,
        read: Result<Option<RestCredential>, ForgeError>,
        extra_failed: Option<HostProblem>,
        cli: Option<(&'static str, Option<String>)>,
        env_token: &'static str,
        cli_tool_name: Option<&'static str>,
        token_url: Option<String>,
        access_token_url: Option<String>,
        token_scopes: Vec<String>,
    ) -> HostStatus {
        let failed = read
            .as_ref()
            .err()
            .and_then(ForgeError::cli_problem)
            .or(extra_failed);
        let credential = read.ok().flatten();
        let (assessed, login) = credential
            .as_ref()
            .map(|c| self.assessed_of(host, c))
            .unwrap_or_default();
        let source = credential.map(|c| c.source);
        build_host_status(
            kind,
            added,
            enabled,
            self.token_saved(kind, host),
            source,
            failed,
            cli,
            assessed,
            login,
            env_token,
            cli_tool_name,
            token_url,
            access_token_url,
            token_scopes,
        )
    }

    pub(crate) fn media_credential(
        &self,
        credential: Result<Option<RestCredential>, ForgeError>,
        url: &url::Url,
        validator: Option<&str>,
    ) -> Result<PullRequestMedia, ForgeError> {
        let auth = credential.ok().flatten().map(|c| c.authorization);
        self.media(url, auth.as_deref(), validator)
    }

    pub(crate) fn assessed(
        &self,
        authority: &str,
        source: &CredentialSource,
        verification: &str,
    ) -> (Option<HostProblem>, Option<String>) {
        account::assessed(&self.store, self.kind, authority, source, verification)
    }

    pub(crate) fn identify(
        &self,
        authority: &str,
        source: &CredentialSource,
        verification: &str,
        whose: impl FnOnce() -> account::Whose,
    ) {
        account::identify(
            &self.store,
            self.kind,
            authority,
            source,
            verification,
            whose,
        );
    }

    pub(crate) fn media(
        &self,
        url: &url::Url,
        authorization: Option<&str>,
        validator: Option<&str>,
    ) -> Result<PullRequestMedia, ForgeError> {
        media(&self.agent, url, authorization, validator, self.label)
    }

    pub(crate) fn api_url(&self, authority: &str, path: &str) -> Result<url::Url, ForgeError> {
        url::Url::parse(&format!("https://{authority}{path}")).map_err(|_| {
            error(
                ForgeErrorKind::InvalidInput,
                format!("invalid {} URL", self.label),
            )
        })
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn call(
        &self,
        authority: &str,
        initial_url: url::Url,
        request: &Request<'_>,
        auth: Option<Auth<'_>>,
        redirects: Redirects,
        extra_headers: &[(&str, &str)],
        content_type: Option<&str>,
        on_unauthorized: impl FnOnce(),
        parse_messages: fn(&[u8]) -> Vec<String>,
    ) -> Result<Response, ForgeError> {
        let fingerprint = auth.as_ref().map_or("anonymous", |a| a.verification);
        let lease = self
            .rate_limits
            .lock()
            .unwrap()
            .admit(authority, fingerprint, false)
            .map_err(|retry_at| {
                error(
                    ForgeErrorKind::Paused { retry_at },
                    format!("{} request paused", self.label),
                )
            })?;
        if request.write && auth.is_none() {
            return Err(error(
                ForgeErrorKind::NoCredential,
                format!("{} credential unavailable", self.label),
            ));
        }
        let body_bytes = request
            .body
            .as_ref()
            .map(|body| serde_json::to_vec(body).unwrap_or_default());
        let mut url = initial_url;
        let started = Instant::now();
        let mut redirect_count = 0usize;
        let response = loop {
            let mut call = ureq::http::Request::builder()
                .method(request.method)
                .uri(url.as_str())
                .header("Accept", request.accept)
                .header("User-Agent", "tcode");
            for &(name, value) in extra_headers {
                call = call.header(name, value);
            }
            if let Some(auth) = &auth {
                call = call.header("Authorization", auth.authorization);
            }
            if request.body.is_some() {
                call = call.header("Content-Type", content_type.unwrap_or("application/json"));
            }
            let remaining = self.deadline.saturating_sub(started.elapsed());
            let response = match http::send(&self.agent, call, body_bytes.as_deref(), remaining) {
                Ok(response) => response,
                Err(failure) => {
                    let header = matches!(
                        &failure,
                        ureq::Error::Http(http) if http.is::<ureq::http::header::InvalidHeaderValue>()
                    );
                    return Err(if header {
                        error(
                            ForgeErrorKind::InvalidInput,
                            format!("{} request not sent (ureq: invalid header)", self.label),
                        )
                    } else if started.elapsed() >= self.deadline {
                        error(
                            ForgeErrorKind::Deadline,
                            format!("{} request deadline", self.label),
                        )
                    } else {
                        error(
                            ForgeErrorKind::Uncertain,
                            format!("{} request failed (network)", self.label),
                        )
                    });
                }
            };
            let status = response.status().as_u16();
            log::debug!(
                "{} host={} path={} operation={} status={}",
                self.tag,
                authority,
                request.path.split('?').next().unwrap_or("/"),
                request.operation,
                status
            );
            if matches!(redirects, Redirects::SameOrigin)
                && response.status().is_redirection()
                && request.method == "GET"
            {
                let next = http::text(&response, "location")
                    .and_then(|location| url.join(location).ok())
                    .filter(|next| same_origin(next, &url))
                    .ok_or_else(|| {
                        error(
                            ForgeErrorKind::Uncertain,
                            format!("{} redirect off the API", self.label),
                        )
                    })?;
                redirect_count += 1;
                if redirect_count > REDIRECTS {
                    return Err(error(
                        ForgeErrorKind::Uncertain,
                        format!("{} redirects without end", self.label),
                    ));
                }
                url = next;
                continue;
            }
            break response;
        };
        let status = response.status().as_u16();
        let next_page =
            http::text(&response, "x-next-page").and_then(|page| page.trim().parse().ok());
        let retry_after = http::text(&response, "retry-after").map(str::to_owned);
        let reset = http::text(&response, "ratelimit-reset")
            .or_else(|| http::text(&response, "x-ratelimit-reset"))
            .map(str::to_owned);
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(request.limit.map_or(u64::MAX, |limit| limit as u64 + 1))
            .read_to_end(&mut body)
            .map_err(|_| {
                error(
                    ForgeErrorKind::Uncertain,
                    format!("{} response cut off", self.label),
                )
            })?;
        let truncated = request.limit.is_some_and(|limit| body.len() > limit);
        if let Some(limit) = request.limit {
            body.truncate(limit);
        }
        if status == 429 {
            let retry_at = self.rate_limits.lock().unwrap().refused_from_headers(
                authority,
                fingerprint,
                lease,
                retry_after.as_deref(),
                reset.as_deref(),
            );
            return Err(error(
                ForgeErrorKind::RateLimited { retry_at },
                format!("{} request failed (rate limited)", self.label),
            ));
        }
        let ok = (200..300).contains(&status)
            && !(matches!(redirects, Redirects::SignIn) && status == 203);
        if ok {
            self.rate_limits
                .lock()
                .unwrap()
                .succeeded(authority, fingerprint, lease);
            if let Some(auth) = &auth {
                account::record(
                    &self.store,
                    self.kind,
                    authority,
                    auth.source,
                    auth.verification,
                    true,
                );
            }
            return Ok(Response {
                status,
                body,
                truncated,
                next_page,
                label: self.label,
            });
        }
        let unauthorized = status == 401
            || (matches!(redirects, Redirects::SignIn)
                && (status == 203 || (300..400).contains(&status)));
        if unauthorized {
            if matches!(redirects, Redirects::SignIn) && auth.is_none() {
                return Err(error(
                    ForgeErrorKind::NoCredential,
                    format!("{} request needs a sign-in", self.label),
                ));
            }
            if let Some(auth) = auth.as_ref().filter(|auth| auth.record_unauthorized) {
                account::record(
                    &self.store,
                    self.kind,
                    authority,
                    auth.source,
                    auth.verification,
                    false,
                );
            }
            on_unauthorized();
            return Err(error(
                ForgeErrorKind::Unauthorized,
                format!("{} request failed (unauthorized)", self.label),
            ));
        }
        Err(match status {
            404 => error(
                ForgeErrorKind::NotFound,
                format!("{} request failed (not found)", self.label),
            ),
            500.. => error(
                ForgeErrorKind::Uncertain,
                format!("{} response failed ({status})", self.label),
            ),
            _ => error(
                ForgeErrorKind::Refused {
                    messages: parse_messages(&body),
                },
                format!("{} response failed ({status})", self.label),
            ),
        })
    }
}

pub(crate) fn message_field(body: &[u8]) -> Vec<String> {
    match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(value) => value["message"]
            .as_str()
            .map(str::to_owned)
            .into_iter()
            .collect(),
        Err(_) => unparsed(body),
    }
}

pub(crate) fn field_messages(
    fields: &serde_json::Map<String, serde_json::Value>,
    format_item: impl Fn(&str, &str) -> String,
) -> Vec<String> {
    fields
        .iter()
        .flat_map(|(field, items)| match items {
            serde_json::Value::Array(items) => items
                .iter()
                .filter_map(|item| item.as_str())
                .map(|item| format_item(field, item))
                .collect(),
            serde_json::Value::String(item) => vec![format_item(field, item)],
            _ => Vec::new(),
        })
        .collect()
}

pub(crate) fn text(raw: &serde_json::Value, field: &str) -> Option<String> {
    raw[field].as_str().map(str::to_owned)
}

pub(crate) fn require_non_blank(text: &str) -> Result<(), Rejection> {
    (!blank(text)).then_some(()).ok_or(Rejection::Invalid)
}

pub(crate) fn parse_u64_id(id: &str) -> Result<u64, Rejection> {
    id.parse().map_err(|_| Rejection::Invalid)
}

pub(crate) fn check_head_with(
    read: Result<serde_json::Value, ForgeError>,
    extract: impl FnOnce(&serde_json::Value) -> Option<String>,
    expected: &str,
) -> Result<serde_json::Value, Rejection> {
    let value = read.map_err(ForgeError::rejection)?;
    let current = extract(&value).ok_or(Rejection::Failed)?;
    if current != expected {
        return Err(Rejection::StaleHead { head: current });
    }
    Ok(value)
}

pub(crate) fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

#[derive(Default)]
pub(crate) struct ReadCache {
    reads: Held<(PullRequestKey, String), PullRequestReadResponse>,
    conversations: Held<PullRequestKey, PullRequestConversation>,
}

impl ReadCache {
    pub(crate) fn cached(
        &self,
        key: &PullRequestKey,
        name: String,
        ttl: Duration,
        read: impl FnOnce() -> Result<PullRequestReadResponse, ForgeError>,
    ) -> Result<(PullRequestReadResponse, SystemTime), ForgeError> {
        held(&self.reads, (key.clone(), name), ttl, TEXT_TTL, read)
    }

    pub(crate) fn conversation(
        &self,
        key: &PullRequestKey,
        read: impl FnOnce() -> Result<PullRequestConversation, ForgeError>,
    ) -> Result<(PullRequestConversation, SystemTime), ForgeError> {
        held(&self.conversations, key.clone(), READ_TTL, TEXT_TTL, read)
    }

    pub(crate) fn drop(&self, key: &PullRequestKey) {
        self.reads
            .lock()
            .unwrap()
            .retain(|(held, name), _| held != key || name.starts_with("text:"));
        self.conversations.lock().unwrap().remove(key);
    }
}

pub(crate) fn validate_revision_path(revision: &str, path: &str) -> Result<(), ForgeError> {
    if !revision.bytes().all(|b| b.is_ascii_hexdigit())
        || revision.is_empty()
        || path.split('/').any(|part| part.is_empty() || part == "..")
    {
        return Err(error(
            ForgeErrorKind::InvalidInput,
            "invalid revision or path",
        ));
    }
    Ok(())
}

pub(crate) fn file_text_response(
    answer: Result<Response, ForgeError>,
) -> Result<PullRequestFileText, ForgeError> {
    match answer {
        Ok(response) if response.truncated => Ok(PullRequestFileText::Oversized),
        Ok(response) if response.body.contains(&0) => Ok(PullRequestFileText::Binary),
        Ok(response) => Ok(String::from_utf8(response.body)
            .map_or(PullRequestFileText::Binary, PullRequestFileText::Text)),
        Err(ForgeError {
            kind: ForgeErrorKind::NotFound,
            ..
        }) => Ok(PullRequestFileText::Missing),
        Err(error) => Err(error),
    }
}

pub(crate) fn conversation_names_url(
    conversation: &PullRequestConversation,
    url: &str,
    comment_avatars: bool,
) -> Result<(), ForgeError> {
    let named = std::iter::once(&conversation.description)
        .chain(&conversation.comments)
        .chain(
            conversation
                .threads
                .iter()
                .flat_map(|thread| &thread.comments),
        )
        .any(|comment| {
            comment.body.contains(url)
                || (comment_avatars
                    && comment
                        .author
                        .as_ref()
                        .and_then(|author| author.avatar_url.as_deref())
                        == Some(url))
        });
    if !named {
        return Err(error(
            ForgeErrorKind::InvalidInput,
            "media not in the conversation",
        ));
    }
    Ok(())
}

pub(crate) fn media_expiry(media: &PullRequestMedia) -> SystemTime {
    match media {
        PullRequestMedia::Image { expires_at, .. }
        | PullRequestMedia::NotModified { expires_at } => {
            UNIX_EPOCH + Duration::from_secs(*expires_at)
        }
        _ => SystemTime::now(),
    }
}

pub(crate) fn empty_thread_replies() -> Result<(PullRequestReadResponse, SystemTime), ForgeError> {
    Ok((
        PullRequestReadResponse::ThreadReplies(PullRequestThreadReplies {
            comments: Vec::new(),
            after: None,
        }),
        SystemTime::now(),
    ))
}

pub(crate) fn no_native_stacks() -> Result<(PullRequestReadResponse, SystemTime), ForgeError> {
    Err(error(
        ForgeErrorKind::NotFound,
        "no native stacks on this host",
    ))
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn build_host_status(
    kind: HostKind,
    added: bool,
    enabled: bool,
    token_set: bool,
    source: Option<CredentialSource>,
    failed: Option<HostProblem>,
    cli: Option<(&'static str, Option<String>)>,
    assessed: Option<HostProblem>,
    login: Option<String>,
    env_token: &'static str,
    cli_tool_name: Option<&'static str>,
    token_url: Option<String>,
    access_token_url: Option<String>,
    token_scopes: Vec<String>,
) -> HostStatus {
    let problem = match (&source, enabled) {
        (_, false) => None,
        (Some(_), true) => assessed,
        (None, true) if failed.is_some() => failed,
        (None, true) => Some(match cli {
            Some((tool, Some(command))) => HostProblem::NotSignedIn {
                tool: tool.into(),
                command: Some(command),
            },
            Some((tool, None)) => HostProblem::NoCredential {
                tools_missing: vec![tool.into()],
            },
            None => HostProblem::NoCredential {
                tools_missing: Vec::new(),
            },
        }),
    };
    let mut order = vec![
        CredentialSource::Saved,
        CredentialSource::Env {
            name: env_token.into(),
        },
    ];
    if let Some(tool) = cli_tool_name {
        order.push(CredentialSource::Cli { tool: tool.into() });
    }
    HostStatus {
        kind,
        added,
        token_set,
        source,
        accounts: Vec::new(),
        env_overrides_account: false,
        order,
        problem,
        token_url,
        access_token_url,
        token_scopes,
        login,
    }
}

pub(crate) fn reject_cursor(cursor: Option<String>) -> Result<(), ForgeError> {
    if cursor.is_some() {
        return Err(error(ForgeErrorKind::InvalidInput, "invalid cursor"));
    }
    Ok(())
}

pub(crate) fn checks_state(checks: &[PullRequestCheck], skip_skipped: bool) -> Option<ChecksState> {
    let mut any = false;
    let mut failed = false;
    let mut pending = false;
    for check in checks {
        if skip_skipped && check.status == CheckStatus::Skipped {
            continue;
        }
        any = true;
        failed |= check.status.failed();
        pending |= check.status == CheckStatus::Pending;
    }
    if !any {
        None
    } else if failed {
        Some(ChecksState::Failing)
    } else if pending {
        Some(ChecksState::Pending)
    } else {
        Some(ChecksState::Passing)
    }
}

pub(crate) fn checks_summary(checks: &[PullRequestCheck]) -> (Vec<String>, u32) {
    let failing = checks
        .iter()
        .filter(|check| check.status.failed())
        .map(|check| check.name.clone())
        .collect();
    let pending = checks
        .iter()
        .filter(|check| check.status == CheckStatus::Pending)
        .count() as u32;
    (failing, pending)
}

pub(crate) fn edit_body(
    title: &Option<String>,
    body: &Option<String>,
    body_key: &'static str,
) -> Result<serde_json::Map<String, serde_json::Value>, Rejection> {
    let mut fields = serde_json::Map::new();
    if let Some(title) = title {
        if blank(title) {
            return Err(Rejection::Invalid);
        }
        fields.insert("title".into(), serde_json::json!(title));
    }
    if let Some(body) = body {
        fields.insert(body_key.into(), serde_json::json!(body));
    }
    if fields.is_empty() {
        return Err(Rejection::Invalid);
    }
    Ok(fields)
}

pub(crate) fn host_port_of(parsed: &url::Url) -> Option<String> {
    Some(match (parsed.host_str()?, parsed.port()) {
        (host, Some(port)) => format!("{host}:{port}"),
        (host, None) => host.to_owned(),
    })
}

pub(crate) fn merge_reviewers(
    requested: impl IntoIterator<Item = PullRequestReviewerCandidate>,
    others: impl IntoIterator<Item = PullRequestReviewerCandidate>,
    author_id: Option<&str>,
    complete: bool,
) -> PullRequestReviewerCandidates {
    let mut reviewers: Vec<_> = requested.into_iter().collect();
    for candidate in others {
        let id = candidate.reviewer.id.as_str();
        if Some(id) != author_id && !reviewers.iter().any(|known| known.reviewer.id == id) {
            reviewers.push(candidate);
        }
    }
    PullRequestReviewerCandidates {
        reviewers,
        complete,
    }
}

pub(crate) fn simple_merge_state(
    draft: bool,
    open: bool,
    mergeability: Mergeability,
    blocked: bool,
    unstable: bool,
) -> PullRequestMergeState {
    if draft {
        return PullRequestMergeState::Draft;
    }
    if !open {
        return PullRequestMergeState::Unknown;
    }
    match mergeability {
        Mergeability::Conflicting => PullRequestMergeState::Dirty,
        Mergeability::Pending | Mergeability::Unknown => PullRequestMergeState::Unknown,
        Mergeability::Clean if blocked => PullRequestMergeState::Blocked,
        Mergeability::Clean if unstable => PullRequestMergeState::Unstable,
        Mergeability::Clean => PullRequestMergeState::Clean,
    }
}

pub(crate) fn review_verdicts(
    can_review: bool,
    comment_only: bool,
) -> Vec<PullRequestReviewVerdict> {
    match (can_review, comment_only) {
        (false, _) => Vec::new(),
        (true, true) => vec![PullRequestReviewVerdict::Comment],
        (true, false) => vec![
            PullRequestReviewVerdict::Comment,
            PullRequestReviewVerdict::Approve,
            PullRequestReviewVerdict::RequestChanges,
        ],
    }
}

pub(crate) fn aggregate_reactions<'a>(
    rows: impl Iterator<Item = &'a serde_json::Value>,
    name_of: fn(PullRequestReactionContent) -> &'static str,
    field: &str,
    is_viewer: impl Fn(&serde_json::Value) -> bool,
) -> Vec<PullRequestReaction> {
    let rows: Vec<_> = rows.collect();
    PullRequestReactionContent::ALL
        .into_iter()
        .filter_map(|content| {
            let given: Vec<_> = rows
                .iter()
                .copied()
                .filter(|row| row[field].as_str() == Some(name_of(content)))
                .collect();
            (!given.is_empty()).then(|| PullRequestReaction {
                content,
                count: given.len() as u64,
                viewer_reacted: given.iter().any(|row| is_viewer(row)),
            })
        })
        .collect()
}

pub(crate) fn positive_u32(raw: &serde_json::Value, field: &str) -> Option<u32> {
    raw[field]
        .as_u64()
        .filter(|line| *line > 0)
        .and_then(|line| u32::try_from(line).ok())
}

pub(crate) fn trim_diff_hunk(hunk: &str) -> String {
    let lines: Vec<_> = hunk
        .lines()
        .filter(|line| !line.starts_with("@@"))
        .collect();
    lines[lines.len().saturating_sub(4)..].join("\n")
}

pub(crate) fn sort_timeline(
    comments: &mut [PullRequestComment],
    threads: &mut [PullRequestReviewThread],
) {
    comments.sort_by(|left, right| left.created_at.cmp(&right.created_at));
    for thread in threads {
        thread
            .comments
            .sort_by(|left, right| left.created_at.cmp(&right.created_at));
    }
}

pub(crate) fn run_action(run: impl FnOnce() -> Result<Outcome, Rejection>) -> Outcome {
    run().unwrap_or_else(Outcome::Rejected)
}

pub(crate) fn check_edit_comment(
    comment_id: &str,
    pull_request: &str,
    body: &str,
) -> Result<(), Rejection> {
    if blank(body) || comment_id == pull_request {
        Err(Rejection::Invalid)
    } else {
        Ok(())
    }
}

pub(crate) fn check_non_empty<A, R>(add: &[A], remove: &[R]) -> Result<(), Rejection> {
    if add.is_empty() && remove.is_empty() {
        Err(Rejection::Invalid)
    } else {
        Ok(())
    }
}

pub(crate) fn step_one<'a>(
    label: impl Into<String>,
    run: impl FnOnce() -> Outcome + 'a,
) -> super::Step<'a> {
    (vec![label.into()], Box::new(run))
}

pub(crate) trait RestBackend: Send + Sync {
    const COMMENT_AVATARS: bool = false;

    fn terms(&self, key: &PullRequestKey) -> &'static HostTerms;
    fn capabilities(&self, key: &PullRequestKey) -> PullRequestCapabilities;
    fn configure(&self, hosts: BTreeMap<String, HostSettings>);
    fn credential_status(&self) -> BTreeMap<String, HostStatus>;
    fn forget_credential(&self, host: &str);
    fn check_token(&self, host: &str, token: &str, email: Option<&str>) -> TokenCheck;
    fn identify(&self, host: &str);
    fn pull_request_url(&self, url: &str) -> Option<(PullRequestKey, String)>;
    fn checkout_repository(&self, checkout: &Checkout<'_>) -> Option<Repository>;
    fn repository(&self, name: &str, host: &str) -> Option<Repository>;
    fn url(&self, key: &PullRequestKey) -> String;
    fn file_url(&self, key: &PullRequestKey, revision: &str, path: &str) -> String;
    fn summary(&self, key: &PullRequestKey) -> Result<Summary, ForgeError>;
    fn read_files(
        &self,
        cache: &ReadCache,
        key: &PullRequestKey,
        cursor: Option<String>,
    ) -> Result<(PullRequestReadResponse, SystemTime), ForgeError> {
        reject_cursor(cursor)?;
        cache.cached(key, "files".into(), READ_TTL, || {
            self.anchor_files(key, &[])
                .map(PullRequestReadResponse::Files)
        })
    }
    fn anchor_files(
        &self,
        key: &PullRequestKey,
        paths: &[&str],
    ) -> Result<PullRequestFiles, ForgeError>;
    fn file_text(
        &self,
        key: &PullRequestKey,
        revision: &str,
        path: &str,
    ) -> Result<PullRequestFileText, ForgeError>;
    fn conversation(&self, key: &PullRequestKey) -> Result<PullRequestConversation, ForgeError>;
    fn viewed_revisions(
        &self,
        key: &PullRequestKey,
    ) -> Result<(BTreeMap<String, String>, bool), ForgeError>;
    fn label_candidates(
        &self,
        _key: &PullRequestKey,
    ) -> Result<PullRequestLabelCandidates, ForgeError> {
        Err(error(ForgeErrorKind::NotFound, "no labels on this host"))
    }
    fn reviewer_candidates(
        &self,
        key: &PullRequestKey,
    ) -> Result<PullRequestReviewerCandidates, ForgeError>;
    fn action_state(&self, key: &PullRequestKey) -> Result<PullRequestActionState, ForgeError>;
    fn is_media_url(&self, key: &PullRequestKey, parsed: &url::Url) -> bool;
    fn check_media_url(
        &self,
        conversation: &PullRequestConversation,
        url: &str,
    ) -> Result<(), ForgeError> {
        conversation_names_url(conversation, url, Self::COMMENT_AVATARS)
    }
    fn fetch_media(
        &self,
        key: &PullRequestKey,
        parsed: &url::Url,
        validator: Option<&str>,
    ) -> Result<PullRequestMedia, ForgeError>;
    fn account(&self, key: &PullRequestKey) -> Result<String, ForgeError>;
    fn act(&self, key: &PullRequestKey, action: &PullRequestAction) -> Outcome;
    fn submit_review(
        &self,
        key: &PullRequestKey,
        verdict: PullRequestReviewVerdict,
        head: &str,
        body: &str,
        comments: &[PullRequestReviewDraftComment],
    ) -> Outcome;
    fn watch_detail(&self, key: &PullRequestKey) -> Result<PullRequestWatchRead, ForgeError>;
    fn activity(
        &self,
        key: &PullRequestKey,
        tails: &mut Tails,
    ) -> Result<Option<Vec<PullRequestRemark>>, ForgeError>;
    fn drop_extra(&self, _key: &PullRequestKey) {}
}

pub(crate) struct RestForge<B> {
    pub(crate) backend: B,
    pub(crate) viewed: Arc<ViewedMarks>,
    pub(crate) cache: ReadCache,
}

impl<B> RestForge<B> {
    pub(crate) fn connect(backend: B, viewed: Arc<ViewedMarks>) -> Arc<Self> {
        Arc::new(Self {
            backend,
            viewed,
            cache: ReadCache::default(),
        })
    }
}

macro_rules! delegate_backend {
    ($(fn $name:ident(&self $(, $arg:ident: $ty:ty)*) -> $ret:ty;)*) => {
        $(
            fn $name(&self $(, $arg: $ty)*) -> $ret {
                self.backend.$name($($arg),*)
            }
        )*
    };
}

macro_rules! rest_host_methods {
    (known, $accept:expr) => {
        fn configure(&self, hosts: BTreeMap<String, HostSettings>) {
            self.api.configure_kind(hosts, $accept, Some(&self.known));
        }
        rest_host_methods!(common);
        fn pull_request_url(&self, url: &str) -> Option<(PullRequestKey, String)> {
            repository::pull_request_url(&self.known.names(), url)
        }
        fn checkout_repository(&self, checkout: &crate::forge::Checkout<'_>) -> Option<Repository> {
            repository::resolve(&self.known.names(), checkout)
        }
        fn repository(&self, name: &str, host: &str) -> Option<Repository> {
            repository::selector(&self.known.names(), name, host)
        }
    };
    (direct, $accept:expr) => {
        fn configure(&self, hosts: BTreeMap<String, HostSettings>) {
            self.api.configure_kind(hosts, $accept, None);
        }
        rest_host_methods!(common);
        fn pull_request_url(&self, url: &str) -> Option<(PullRequestKey, String)> {
            repository::pull_request_url(url)
        }
        fn checkout_repository(&self, checkout: &crate::forge::Checkout<'_>) -> Option<Repository> {
            repository::resolve(checkout)
        }
        fn repository(&self, name: &str, host: &str) -> Option<Repository> {
            repository::selector(name, host)
        }
    };
    (common) => {
        fn forget_credential(&self, host: &str) {
            self.api.forget(host);
        }
        fn check_token(&self, host: &str, token: &str, _: Option<&str>) -> TokenCheck {
            crate::forge::account::check(self.api.whose(host, token.trim()))
        }
        fn identify(&self, host: &str) {
            self.api.identify(host);
        }
        fn url(&self, key: &PullRequestKey) -> String {
            repository::url(key)
        }
        fn file_url(&self, key: &PullRequestKey, revision: &str, path: &str) -> String {
            repository::file_url(key, revision, path)
        }
    };
}
pub(crate) use rest_host_methods;

impl<B: RestBackend> Forge for RestForge<B> {
    delegate_backend! {
        fn terms(&self, key: &PullRequestKey) -> &'static HostTerms;
        fn capabilities(&self, key: &PullRequestKey) -> PullRequestCapabilities;
        fn configure(&self, hosts: BTreeMap<String, HostSettings>) -> ();
        fn credential_status(&self) -> BTreeMap<String, HostStatus>;
        fn forget_credential(&self, host: &str) -> ();
        fn check_token(&self, host: &str, token: &str, email: Option<&str>) -> TokenCheck;
        fn identify(&self, host: &str) -> ();
        fn pull_request_url(&self, url: &str) -> Option<(PullRequestKey, String)>;
        fn checkout_repository(&self, checkout: &Checkout<'_>) -> Option<Repository>;
        fn repository(&self, name: &str, host: &str) -> Option<Repository>;
        fn summary(&self, key: &PullRequestKey) -> Result<Summary, ForgeError>;
        fn account(&self, key: &PullRequestKey) -> Result<String, ForgeError>;
        fn watch_detail(&self, key: &PullRequestKey) -> Result<PullRequestWatchRead, ForgeError>;
        fn activity(&self, key: &PullRequestKey, tails: &mut Tails) -> Result<Option<Vec<PullRequestRemark>>, ForgeError>;
    }

    fn url(&self, key: &PullRequestKey) -> Option<String> {
        Some(self.backend.url(key))
    }

    fn file_url(&self, key: &PullRequestKey, revision: &str, path: &str) -> Option<String> {
        Some(self.backend.file_url(key, revision, path))
    }

    fn read(
        &self,
        key: &PullRequestKey,
        read: PullRequestRead,
    ) -> Result<(PullRequestReadResponse, SystemTime), ForgeError> {
        match read {
            PullRequestRead::Files { cursor } => self.backend.read_files(&self.cache, key, cursor),
            PullRequestRead::FileText { revision, path } => {
                self.cache
                    .cached(key, format!("text:{revision}:{path}"), TEXT_TTL, || {
                        self.backend
                            .file_text(key, &revision, &path)
                            .map(PullRequestReadResponse::FileText)
                    })
            }
            PullRequestRead::Conversation => self
                .cache
                .conversation(key, || self.backend.conversation(key))
                .map(|(conversation, fresh)| {
                    (
                        PullRequestReadResponse::Conversation(Box::new(conversation)),
                        fresh,
                    )
                }),
            PullRequestRead::ThreadReplies { .. } => empty_thread_replies(),
            PullRequestRead::ViewedFiles => {
                let account = self.backend.account(key)?;
                let (revisions, complete) = self.backend.viewed_revisions(key)?;
                Ok((
                    PullRequestReadResponse::ViewedFiles(PullRequestViewedFiles {
                        files: self.viewed.states(&account, key, &revisions),
                        complete,
                    }),
                    SystemTime::now(),
                ))
            }
            PullRequestRead::LabelCandidates => {
                self.cache.cached(key, "labels".into(), READ_TTL, || {
                    self.backend
                        .label_candidates(key)
                        .map(PullRequestReadResponse::LabelCandidates)
                })
            }
            PullRequestRead::ReviewerCandidates => {
                self.cache.cached(key, "reviewers".into(), READ_TTL, || {
                    self.backend
                        .reviewer_candidates(key)
                        .map(PullRequestReadResponse::ReviewerCandidates)
                })
            }
            PullRequestRead::ActionState => Ok((
                PullRequestReadResponse::ActionState(self.backend.action_state(key)?),
                SystemTime::now(),
            )),
            PullRequestRead::StackState { .. } => no_native_stacks(),
            PullRequestRead::Media { url, validator } => {
                let Ok(parsed) = url::Url::parse(&url) else {
                    return Ok((
                        PullRequestReadResponse::Media(PullRequestMedia::Unsupported),
                        SystemTime::now(),
                    ));
                };
                if !self.backend.is_media_url(key, &parsed) {
                    return Ok((
                        PullRequestReadResponse::Media(PullRequestMedia::Unsupported),
                        SystemTime::now(),
                    ));
                }
                let (conversation, _) = self
                    .cache
                    .conversation(key, || self.backend.conversation(key))?;
                self.backend.check_media_url(&conversation, &url)?;
                let media = self
                    .backend
                    .fetch_media(key, &parsed, validator.as_deref())?;
                let expires_at = media_expiry(&media);
                Ok((PullRequestReadResponse::Media(media), expires_at))
            }
        }
    }

    fn invalidate(&self, key: &PullRequestKey) {
        self.cache.drop(key);
        self.backend.drop_extra(key);
    }

    fn set_viewed(
        &self,
        key: &PullRequestKey,
        paths: &[String],
        viewed: bool,
    ) -> Result<(), ForgeError> {
        let account = self.backend.account(key)?;
        let (revisions, _) = self.backend.viewed_revisions(key)?;
        self.viewed
            .set(&account, key, &revisions, paths, viewed)
            .map_err(|_| error(ForgeErrorKind::Uncertain, "viewed marks not saved"))
    }

    fn act(&self, key: &PullRequestKey, action: &PullRequestAction) -> Outcome {
        self.invalidate(key);
        let outcome = self.backend.act(key, action);
        self.invalidate(key);
        outcome
    }

    fn submit_review(
        &self,
        key: &PullRequestKey,
        verdict: PullRequestReviewVerdict,
        head: &str,
        body: &str,
        comments: &[PullRequestReviewDraftComment],
    ) -> Outcome {
        if verdict == PullRequestReviewVerdict::Comment && blank(body) && comments.is_empty() {
            return Outcome::Rejected(Rejection::Invalid);
        }
        self.invalidate(key);
        let outcome = self
            .backend
            .submit_review(key, verdict, head, body, comments);
        self.invalidate(key);
        outcome
    }

    fn commentable(
        &self,
        key: &PullRequestKey,
        head: &str,
        path: &str,
        side: ReviewSide,
        lines: (u32, u32),
    ) -> Result<Anchoring, ForgeError> {
        Ok(crate::forge::anchors::anchoring(
            &self.backend.anchor_files(key, &[path])?,
            head,
            path,
            side,
            lines,
        ))
    }

    fn reanchor(
        &self,
        key: &PullRequestKey,
        comments: &[PullRequestReviewDraftComment],
    ) -> Result<(String, Vec<Moved>), ForgeError> {
        let paths: Vec<_> = comments
            .iter()
            .map(|comment| comment.path.as_str())
            .collect();
        let files = self.backend.anchor_files(key, &paths)?;
        crate::forge::anchors::reanchor(
            &files.base,
            files.head,
            &files.files,
            comments,
            |revision, path| self.backend.file_text(key, revision, path),
        )
    }
}
