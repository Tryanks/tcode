use super::{
    ForgeError, ForgeErrorKind, Held, RateLimits, account, held, http, media, same_origin, unparsed,
};
use crate::settings::SettingsStore;
use std::{
    collections::{BTreeMap, HashMap},
    hash::Hash,
    io::Read as _,
    path::PathBuf,
    sync::{Mutex, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tcode_core::{
    pull_request::{HostKind, PullRequestKey},
    settings::{CredentialSource, HostProblem, HostSettings, HostStatus},
};
use tcode_protocol::{
    PullRequestConversation, PullRequestFileText, PullRequestMedia, PullRequestReadResponse,
    PullRequestThreadReplies,
};

const REDIRECTS: usize = 3;
pub(crate) const READ_TTL: Duration = Duration::from_secs(60);
/// Text at a commit never changes; the bound is only on how long it holds memory.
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

pub(crate) type TokenCache<C> = Mutex<HashMap<String, Cached<Result<Option<C>, ForgeError>>>>;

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

    pub(crate) fn configure(&self, hosts: BTreeMap<String, HostSettings>) {
        *self.hosts.write().unwrap() = hosts;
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
            let named = retry_after
                .as_deref()
                .and_then(parse_retry_after)
                .or_else(|| {
                    reset
                        .and_then(|value| value.trim().parse().ok())
                        .map(|at| UNIX_EPOCH + Duration::from_secs(at))
                });
            let retry_at =
                self.rate_limits
                    .lock()
                    .unwrap()
                    .refused(authority, fingerprint, lease, named);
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

pub(crate) fn text(raw: &serde_json::Value, field: &str) -> Option<String> {
    raw[field].as_str().map(str::to_owned)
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

/// `Retry-After` as seconds or as an HTTP date (RFC 9110, 10.2.3).
fn parse_retry_after(value: &str) -> Option<SystemTime> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(SystemTime::now() + Duration::from_secs(seconds));
    }
    let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
    Some(UNIX_EPOCH + Duration::from_secs(u64::try_from(at.timestamp()).ok()?))
}
