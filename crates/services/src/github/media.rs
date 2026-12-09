use super::{GitHubApi, GitHubError};
use crate::forge::http::{MediaError, fetch_media};
use std::time::Duration;
use tcode_protocol::{MAX_PULL_REQUEST_MEDIA_BYTES, PullRequestMedia};
use url::Url;

const CREDENTIALED_HOSTS: [&str; 4] = [
    "github.com",
    "www.github.com",
    "raw.githubusercontent.com",
    "media.githubusercontent.com",
];
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaSource {
    Credentialed(Url),
    Public(Url),
    Avatar(Url),
}

impl MediaSource {
    pub fn url(&self) -> &Url {
        match self {
            Self::Credentialed(url) | Self::Public(url) | Self::Avatar(url) => url,
        }
    }
}

pub fn classify(source: &str) -> Option<MediaSource> {
    let url = Url::parse(source).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let path = url.path();
    let canonical = || {
        let mut canonical = Url::parse(&format!("https://{host}{path}")).ok()?;
        canonical.set_query(url.query());
        Some(canonical)
    };
    match host.as_str() {
        "raw.githubusercontent.com" | "media.githubusercontent.com" => {
            return canonical().map(MediaSource::Credentialed);
        }
        "user-images.githubusercontent.com"
        | "private-user-images.githubusercontent.com"
        | "camo.githubusercontent.com" => return canonical().map(MediaSource::Public),
        "avatars.githubusercontent.com" => return canonical().map(MediaSource::Avatar),
        "github.com" | "www.github.com" => {}
        _ => return None,
    }
    let segments: Vec<_> = path.trim_start_matches('/').split('/').collect();
    let token = |value: &str| {
        !value.is_empty()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    };
    let upload = matches!(segments.as_slice(), ["user-attachments", "assets", id] if token(id));
    let legacy = matches!(
        segments.as_slice(),
        [owner, repository, "assets", number, id]
            if !owner.is_empty() && !repository.is_empty()
                && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) && token(id)
    );
    if upload || legacy {
        return Url::parse(&format!("https://github.com{path}"))
            .ok()
            .map(MediaSource::Credentialed);
    }
    match segments.as_slice() {
        [owner, repository, "raw" | "blob", rest @ ..]
            if !owner.is_empty()
                && !repository.is_empty()
                && rest.iter().any(|s| !s.is_empty()) =>
        {
            Url::parse(&format!(
                "https://raw.githubusercontent.com/{owner}/{repository}/{}",
                rest.join("/")
            ))
            .ok()
            .map(MediaSource::Credentialed)
        }
        _ => None,
    }
}

pub(super) fn fetch(
    api: &GitHubApi,
    source: &MediaSource,
    validator: Option<&str>,
) -> Result<PullRequestMedia, GitHubError> {
    let authorization = matches!(source, MediaSource::Credentialed(_))
        .then(|| api.credentials().get("github.com").ok())
        .flatten()
        .map(|credential| format!("Bearer {}", credential.token));
    let _permit = api.gate.acquire();
    fetch_media(
        &api.agent,
        source.url(),
        TIMEOUT,
        Some(MAX_PULL_REQUEST_MEDIA_BYTES as u64),
        |target| {
            let credentialed = target.host_str().is_some_and(|host| {
                CREDENTIALED_HOSTS.contains(&host.to_ascii_lowercase().as_str())
            });
            credentialed.then_some(authorization.as_deref()).flatten()
        },
        validator,
    )
    .map_err(|failure| match failure {
        MediaError::NotFound => GitHubError::NotFound,
        MediaError::TooLarge => GitHubError::BodyTooLarge,
        MediaError::UnsupportedMedia => GitHubError::UnsupportedMedia,
        MediaError::Deadline => GitHubError::Deadline,
        MediaError::Status(status) => GitHubError::Response {
            status,
            messages: Vec::new(),
        },
        MediaError::Redirect => GitHubError::InvalidResponse,
        MediaError::Unreadable => GitHubError::Request,
    })
}
