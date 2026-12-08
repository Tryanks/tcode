use super::{Credential, CredentialError, Credentials, graphql::Document, normalize_host};
use crate::forge::rate_limit::{RateLimits, header_u64};
use agent::JsonValueExt as _;
use std::{
    collections::BTreeMap,
    io::Read as _,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant, SystemTime},
};

pub type Headers = BTreeMap<String, String>;
pub const DEADLINE_CAP: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitHubError {
    Credential(CredentialError),
    Paused { retry_at: SystemTime },
    RateLimited { status: u16, retry_at: SystemTime },
    Unauthorized,
    NotFound,
    Response { status: u16, messages: Vec<String> },
    Request,
    Deadline,
    BodyTooLarge,
    InvalidResponse,
    InvalidInput,
    UnsupportedMedia,
}
impl std::fmt::Display for GitHubError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = match self {
            Self::Credential(error) => return error.fmt(f),
            Self::Response { status, .. } => return write!(f, "GitHub response failed ({status})"),
            Self::Paused { .. } => "paused",
            Self::RateLimited { .. } => "rate limited",
            Self::Unauthorized => "unauthorized",
            Self::NotFound => "not found",
            Self::Request => "network",
            Self::Deadline => "deadline",
            Self::BodyTooLarge => "body too large",
            Self::InvalidResponse => "invalid response",
            Self::InvalidInput => "invalid input",
            Self::UnsupportedMedia => "unsupported media",
        };
        write!(f, "GitHub request failed ({reason})")
    }
}
impl std::error::Error for GitHubError {}
impl From<CredentialError> for GitHubError {
    fn from(value: CredentialError) -> Self {
        Self::Credential(value)
    }
}

#[derive(Debug, Clone, Default)]
pub enum Authentication {
    #[default]
    Automatic,
    Pinned(Credential),
    Anonymous,
}

#[derive(Debug, Clone)]
pub struct RequestOptions {
    pub authentication: Authentication,
    pub interactive: bool,
    pub operation: &'static str,
    pub timeout: Duration,
    pub body_limit: Option<usize>,
}
impl Default for RequestOptions {
    fn default() -> Self {
        Self {
            authentication: Authentication::Automatic,
            interactive: false,
            operation: "GitHub",
            timeout: Duration::from_secs(30),
            body_limit: None,
        }
    }
}

pub struct RestRequest<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub body: Option<&'a serde_json::Value>,
    pub if_none_match: Option<&'a str>,
    pub accept: Option<&'a str>,
    pub answers: &'a [u16],
}
impl<'a> RestRequest<'a> {
    pub fn get(path: &'a str) -> Self {
        Self {
            method: "GET",
            path,
            body: None,
            if_none_match: None,
            accept: None,
            answers: &[],
        }
    }
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
    pub truncated: bool,
}
impl Response {
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, GitHubError> {
        if self.truncated {
            return Err(GitHubError::BodyTooLarge);
        }
        serde_json::from_slice(&self.body).map_err(|_| GitHubError::InvalidResponse)
    }
}

#[derive(Default)]
pub(super) struct Gate {
    active: Mutex<usize>,
    ready: Condvar,
}
pub(super) struct Permit<'a>(&'a Gate);
impl Gate {
    pub(super) fn acquire(&self) -> Permit<'_> {
        let mut active = self.active.lock().unwrap();
        while *active >= 8 {
            active = self.ready.wait(active).unwrap();
        }
        *active += 1;
        Permit(self)
    }
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.0.active.lock().unwrap() -= 1;
        self.0.ready.notify_one();
    }
}

pub struct GitHubApi {
    credentials: Arc<Credentials>,
    pub(super) agent: ureq::Agent,
    pub(super) gate: Gate,
    ledger: Mutex<RateLimits>,
}

impl GitHubApi {
    pub fn host(credentials: Arc<Credentials>) -> Arc<Self> {
        Arc::new(Self {
            credentials,
            agent: crate::forge::http::agent(),
            gate: Gate::default(),
            ledger: Mutex::default(),
        })
    }

    pub fn credentials(&self) -> &Arc<Credentials> {
        &self.credentials
    }

    pub fn rest(
        &self,
        host: &str,
        request: RestRequest<'_>,
        options: &RequestOptions,
    ) -> Result<Response, GitHubError> {
        self.execute(host, request, None, false, options)
    }

    pub fn graphql(
        &self,
        host: &str,
        document: &Document,
        options: &RequestOptions,
    ) -> Result<Response, GitHubError> {
        self.graphql_answer(host, document, false, options)
    }

    pub fn graphql_partial(
        &self,
        host: &str,
        document: &Document,
        options: &RequestOptions,
    ) -> Result<Response, GitHubError> {
        self.graphql_answer(host, document, true, options)
    }

    fn graphql_answer(
        &self,
        host: &str,
        document: &Document,
        partial: bool,
        options: &RequestOptions,
    ) -> Result<Response, GitHubError> {
        let body = serde_json::json!({"query": document.query, "variables": document.variables});
        self.execute(
            host,
            RestRequest {
                method: "POST",
                path: "/graphql",
                body: Some(&body),
                if_none_match: None,
                accept: None,
                answers: &[],
            },
            Some(&document.query),
            partial,
            options,
        )
    }

    pub fn whose(&self, host: &str, token: &str) -> crate::forge::account::Whose {
        use tcode_core::settings::TokenCheck;
        let host = normalize_host(host).map_err(|_| TokenCheck::Unreachable { status: None })?;
        let answer = crate::forge::account::ask(
            &self.agent,
            &format!("{}/user", api_root(&host)),
            &format!("Bearer {}", token.trim()),
            &[("X-GitHub-Api-Version", "2022-11-28")],
        )?;
        let scopes = answer.header("x-oauth-scopes").map(|scopes| {
            scopes
                .split(',')
                .map(str::trim)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
        let body = answer.accepted()?;
        let missing = scopes
            .map(|scopes| {
                let has = |scope: &str| scopes.iter().any(|held| held == scope);
                let mut missing = Vec::new();
                if !has("repo") {
                    missing.push("repo".to_owned());
                }
                if !has("read:org") && !has("write:org") && !has("admin:org") {
                    missing.push("read:org".to_owned());
                }
                missing
            })
            .unwrap_or_default();
        Ok((
            crate::forge::account::account(&body, "login", "name"),
            missing,
        ))
    }

    pub fn identify(&self, host: &str) {
        if let Ok(credential) = self.credentials.get(host) {
            self.credentials
                .identify(&credential, || self.whose(host, &credential.token));
        }
    }

    fn execute(
        &self,
        raw_host: &str,
        input: RestRequest<'_>,
        graphql: Option<&str>,
        partial: bool,
        options: &RequestOptions,
    ) -> Result<Response, GitHubError> {
        let host = normalize_host(raw_host)?;
        let credential = match &options.authentication {
            Authentication::Automatic => Some(self.credentials.get(&host)?),
            Authentication::Pinned(credential) => {
                if credential.host != host {
                    return Err(CredentialError::HostMismatch.into());
                }
                self.credentials.check_enabled(&host)?;
                Some(credential.clone())
            }
            Authentication::Anonymous => None,
        };
        let scope = credential
            .as_ref()
            .map_or("anonymous", |credential| &credential.fingerprint);
        let _permit = self.gate.acquire();
        let lease = self
            .ledger
            .lock()
            .unwrap()
            .admit_resource(
                &host,
                scope,
                if graphql.is_some() { "graphql" } else { "core" },
                options.interactive,
            )
            .map_err(|retry_at| GitHubError::Paused { retry_at })?;
        let host = host.as_str();
        let public = host == "github.com";
        let residency = host.ends_with(".ghe.com");
        let root = api_root(host);
        let url = if graphql.is_some() && !public && !residency {
            format!("https://{host}/api/graphql")
        } else {
            format!("{root}{}", input.path)
        };
        let timeout = options.timeout.min(DEADLINE_CAP);
        let started = Instant::now();
        let mut request = ureq::http::Request::builder()
            .method(input.method)
            .uri(&url)
            .header(
                "Accept",
                if graphql.is_some() {
                    "application/json"
                } else {
                    input.accept.unwrap_or("application/vnd.github+json")
                },
            )
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", "tcode");
        if let Some(credential) = &credential {
            request = request.header("Authorization", format!("Bearer {}", credential.token));
        }
        if let Some(etag) = input.if_none_match {
            request = request.header("If-None-Match", etag);
        }
        if input.body.is_some() {
            request = request.header("Content-Type", "application/json");
        }
        let sent = input
            .body
            .map(|body| serde_json::to_vec(body).map_err(|_| GitHubError::InvalidResponse))
            .transpose()?;
        let failed = |error: ureq::Error| {
            if matches!(error, ureq::Error::Timeout(_)) || started.elapsed() >= timeout {
                GitHubError::Deadline
            } else {
                GitHubError::Request
            }
        };
        let response = crate::forge::http::send(&self.agent, request, sent.as_deref(), timeout)
            .map_err(failed)?;
        let status = response.status().as_u16();
        let headers: Headers = crate::forge::http::headers(&response);
        self.ledger.lock().unwrap().observe(host, scope, &headers);
        log::debug!(
            "github host={} path={} operation={} status={} limit={:?} remaining={:?} reset={:?} document={}",
            host,
            input.path.split('?').next().unwrap_or("/"),
            options.operation,
            status,
            header_u64(&headers, "x-ratelimit-limit"),
            header_u64(&headers, "x-ratelimit-remaining"),
            header_u64(&headers, "x-ratelimit-reset"),
            graphql.map(super::digest).unwrap_or_default()
        );
        let mut body = Vec::new();
        if status != 304 {
            response
                .into_body()
                .into_reader()
                .take(options.body_limit.map_or(u64::MAX, |cap| cap as u64 + 1))
                .read_to_end(&mut body)
                .map_err(|error| failed(error.into()))?;
        }
        let truncated = options.body_limit.is_some_and(|cap| body.len() > cap);
        if let Some(cap) = options.body_limit {
            body.truncate(cap);
        }
        let parsed: Option<serde_json::Value> = serde_json::from_slice(&body).ok();
        let unparsed = parsed.is_none();
        let parsed = parsed.unwrap_or_default();
        let errors = graphql
            .and_then(|_| parsed.array_at("errors"))
            .filter(|errors| !errors.is_empty());
        let types: Vec<_> = errors
            .into_iter()
            .flatten()
            .filter_map(|error| error.str_at("type"))
            .collect();
        let messages: Vec<String> = errors
            .into_iter()
            .flatten()
            .filter_map(|error| error.str_owned("message"))
            .collect();
        let exhausted = headers
            .get("x-ratelimit-remaining")
            .is_some_and(|value| value == "0");
        let limited = status == 429
            || types.contains(&"RATE_LIMITED")
            || (errors.is_some() && exhausted)
            || messages.iter().any(|message| {
                let message = message.to_ascii_lowercase();
                message.contains("rate limit exceeded")
                    || message.contains("rate limit already exceeded")
            })
            || (status == 403
                && (exhausted
                    || headers.contains_key("retry-after")
                    || String::from_utf8_lossy(&body)
                        .to_ascii_lowercase()
                        .contains("rate limit")));
        if limited {
            let retry_at = self.ledger.lock().unwrap().refused_from_headers(
                host,
                scope,
                lease,
                headers.get("retry-after").map(String::as_str),
                headers.get("x-ratelimit-reset").map(String::as_str),
            );
            return Err(GitHubError::RateLimited { status, retry_at });
        }
        if status == 401 {
            if let Some(credential) = &credential {
                self.credentials.record(credential, false);
            }
            self.credentials.invalidate(host);
            return Err(GitHubError::Unauthorized);
        }
        let partial = partial && parsed["data"].is_object();
        if status == 404
            || (!partial
                && errors.is_some()
                && !types.is_empty()
                && types.iter().all(|kind| *kind == "NOT_FOUND")
                && types.len() == errors.map_or(0, Vec::len))
        {
            return Err(GitHubError::NotFound);
        }
        if errors.is_some() && !partial {
            return Err(GitHubError::Response { status, messages });
        }
        if (200..300).contains(&status)
            || (status == 304 && input.if_none_match.is_some())
            || input.answers.contains(&status)
        {
            self.ledger.lock().unwrap().succeeded(host, scope, lease);
            if let Some(credential) = &credential {
                self.credentials.record(credential, true);
            }
            if graphql.is_some() && truncated {
                return Err(GitHubError::BodyTooLarge);
            }
            if graphql.is_some() && !parsed.is_object() {
                return Err(GitHubError::InvalidResponse);
            }
            return Ok(Response {
                status,
                headers,
                body,
                truncated,
            });
        }
        let messages = if unparsed {
            crate::forge::unparsed(&body)
        } else {
            let mut out: Vec<String> = parsed.str_owned("message").into_iter().collect();
            for error in parsed.arr_slice("errors") {
                if let Some(msg) = error.as_str().or_else(|| error.str_at("message")) {
                    out.push(msg.to_owned());
                } else if let (Some(field), Some(code)) =
                    (error.str_at("field"), error.str_at("code"))
                {
                    out.push(format!("{field} {code}"));
                }
            }
            out
        };
        Err(GitHubError::Response { status, messages })
    }
}

fn api_root(host: &str) -> String {
    if host == "github.com" {
        "https://api.github.com".to_owned()
    } else if host.ends_with(".ghe.com") {
        format!("https://api.{host}")
    } else {
        format!("https://{host}/api/v3")
    }
}
