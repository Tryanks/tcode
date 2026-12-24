use super::{ForgeError, ForgeErrorKind};
use std::{
    collections::BTreeMap,
    io::Read as _,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};
use tcode_protocol::{
    PullRequestActionResult as Outcome, PullRequestMedia, max_pull_request_media_bytes,
};

const DEADLINE: Duration = Duration::from_secs(60);

pub(crate) fn answered<T>(result: Result<T, ForgeError>) -> Outcome {
    match result {
        Ok(_) => Outcome::Applied,
        Err(ForgeError {
            kind: ForgeErrorKind::Uncertain | ForgeErrorKind::Deadline | ForgeErrorKind::TooLarge,
            ..
        }) => Outcome::Uncertain,
        Err(error) => Outcome::Rejected(error.rejection()),
    }
}

pub(crate) type Step<'a> = (Vec<String>, Box<dyn FnOnce() -> Outcome + 'a>);

pub(crate) fn in_order(steps: Vec<Step<'_>>) -> Outcome {
    let mut applied = Vec::new();
    let mut steps = steps.into_iter();
    while let Some((names, send)) = steps.next() {
        let outcome = send();
        if outcome == Outcome::Applied {
            applied.extend(names);
            continue;
        }
        if applied.is_empty() {
            return outcome;
        }
        return Outcome::Partial {
            applied,
            unapplied: names
                .into_iter()
                .chain(steps.flat_map(|(names, _)| names))
                .collect(),
            failure: Box::new(outcome),
        };
    }
    Outcome::Applied
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build()
        .new_agent()
}

pub(crate) fn send(
    agent: &ureq::Agent,
    request: ureq::http::request::Builder,
    body: Option<&[u8]>,
    deadline: Duration,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    fn run(
        agent: &ureq::Agent,
        request: ureq::http::Request<impl ureq::AsSendBody>,
        deadline: Duration,
    ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        let mut config = agent
            .configure_request(request)
            .timeout_global(Some(deadline));
        if let Some(proxy) = crate::proxy::proxy().map_err(|_| ureq::Error::InvalidProxyUrl)? {
            config = config.proxy(Some(proxy));
        }
        agent.run(config.build())
    }
    let carries = matches!(
        request.method_ref().map(ureq::http::Method::as_str),
        Some("POST" | "PUT" | "PATCH")
    );
    if body.is_some() || carries {
        run(agent, request.body(body.unwrap_or_default())?, deadline)
    } else {
        run(agent, request.body(())?, deadline)
    }
}

pub(crate) fn headers<Map: FromIterator<(String, String)>>(
    answer: &ureq::http::Response<ureq::Body>,
) -> Map {
    answer
        .headers()
        .keys()
        .filter_map(|name| {
            Some((
                name.as_str().to_owned(),
                text(answer, name.as_str())?.to_owned(),
            ))
        })
        .collect()
}

pub(crate) fn text<'a>(
    answer: &'a ureq::http::Response<ureq::Body>,
    name: &str,
) -> Option<&'a str> {
    answer.headers().get(name)?.to_str().ok()
}

pub(crate) fn same_origin(left: &url::Url, right: &url::Url) -> bool {
    left.scheme() == right.scheme()
        && left.host_str() == right.host_str()
        && left.port_or_known_default() == right.port_or_known_default()
}

pub(crate) enum MediaError {
    NotFound,
    TooLarge,
    UnsupportedMedia,
    Deadline,
    Status(u16),
    Unreadable,
    Redirect,
}

pub(crate) fn media_type(value: &str) -> Option<String> {
    let value = value.split(';').next()?.trim().to_ascii_lowercase();
    let (kind, subtype) = value.split_once('/')?;
    (matches!(kind, "image" | "video" | "audio")
        && !subtype.is_empty()
        && subtype
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$&^.+-_".contains(&byte)))
    .then_some(value)
}

pub(crate) fn type_from_name(url: &url::Url) -> Option<&'static str> {
    let name = url.path_segments()?.next_back()?.to_ascii_lowercase();
    Some(match name.rsplit_once('.')?.1 {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        _ => return None,
    })
}

pub(crate) fn check_image_bounds(mime: &str, bytes: &[u8]) -> Result<(), MediaError> {
    if mime != "image/svg+xml" {
        image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.into_dimensions().ok())
            .ok_or(MediaError::UnsupportedMedia)?;
    }
    Ok(())
}

pub(crate) fn fetch_media<'a>(
    agent: &ureq::Agent,
    url: &url::Url,
    timeout: Duration,
    max_content_length: Option<u64>,
    authorize: impl Fn(&url::Url) -> Option<&'a str>,
    validator: Option<&str>,
) -> Result<PullRequestMedia, MediaError> {
    let started = Instant::now();
    let mut target = url.clone();
    let mut response = None;
    for hop in 0..=3 {
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(MediaError::Deadline);
        }
        let mut request = ureq::http::Request::get(target.as_str())
            .header("User-Agent", "tcode")
            .header("Accept-Encoding", "identity");
        if let Some(authorization) = authorize(&target) {
            request = request.header("Authorization", authorization);
        }
        if let Some(validator) = validator {
            let header = if validator.starts_with('"') || validator.starts_with("W/") {
                "If-None-Match"
            } else {
                "If-Modified-Since"
            };
            request = request.header(header, validator);
        }
        let answer = send(agent, request, None, remaining).map_err(|_| {
            if started.elapsed() >= timeout {
                MediaError::Deadline
            } else {
                MediaError::Unreadable
            }
        })?;
        match answer.status().as_u16() {
            404 => return Err(MediaError::NotFound),
            status @ 400.. => return Err(MediaError::Status(status)),
            300..=303 | 305..=399 => {
                target = text(&answer, "location")
                    .and_then(|location| target.join(location).ok())
                    .filter(|next| next.scheme() == "https" && hop < 3)
                    .ok_or(MediaError::Redirect)?;
            }
            _ => {
                response = Some(answer);
                break;
            }
        }
    }
    let response = response.ok_or(MediaError::Redirect)?;
    let expires_at = (SystemTime::now() + Duration::from_secs(3600))
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if response.status() == 304 {
        return Ok(PullRequestMedia::NotModified { expires_at });
    }
    let mime = text(&response, "content-type")
        .and_then(media_type)
        .or_else(|| type_from_name(&target).map(str::to_owned))
        .or_else(|| type_from_name(url).map(str::to_owned))
        .ok_or(MediaError::UnsupportedMedia)?;
    if !mime.starts_with("image/") {
        return Ok(PullRequestMedia::External { mime });
    }
    if let Some(max_len) = max_content_length {
        let declared =
            text(&response, "content-length").and_then(|value| value.parse::<u64>().ok());
        if declared.is_some_and(|length| length > max_len) {
            return Err(MediaError::TooLarge);
        }
    }
    let validator = text(&response, "etag")
        .or_else(|| text(&response, "last-modified"))
        .map(str::to_owned);
    let limit = max_pull_request_media_bytes(&mime, validator.as_deref());
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| {
            if started.elapsed() >= timeout {
                MediaError::Deadline
            } else {
                MediaError::Unreadable
            }
        })?;
    if bytes.len() > limit {
        return Err(MediaError::TooLarge);
    }
    check_image_bounds(&mime, &bytes)?;
    Ok(PullRequestMedia::Image {
        bytes,
        mime,
        validator,
        expires_at,
    })
}

pub(crate) fn media(
    agent: &ureq::Agent,
    url: &url::Url,
    authorization: Option<&str>,
    validator: Option<&str>,
    host: &str,
) -> Result<PullRequestMedia, ForgeError> {
    let error = |kind, what: &str| ForgeError {
        kind,
        description: format!("{host} media {what}"),
    };
    fetch_media(
        agent,
        url,
        DEADLINE,
        None,
        |target| authorization.filter(|_| same_origin(target, url)),
        validator,
    )
    .map_err(|failure| match failure {
        MediaError::NotFound => error(ForgeErrorKind::NotFound, "not found"),
        MediaError::TooLarge => error(ForgeErrorKind::TooLarge, "too large"),
        MediaError::UnsupportedMedia => error(ForgeErrorKind::UnsupportedMedia, "is not media"),
        MediaError::Deadline
        | MediaError::Status(_)
        | MediaError::Unreadable
        | MediaError::Redirect => error(ForgeErrorKind::Uncertain, "unreadable"),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CliFailure {
    pub(crate) exited: bool,
    pub(crate) said: String,
}

impl CliFailure {
    fn run(said: impl std::fmt::Display) -> Self {
        Self {
            exited: false,
            said: said.to_string(),
        }
    }

    pub(crate) fn error(self, tool: &str) -> ForgeError {
        ForgeError {
            kind: ForgeErrorKind::CliFailed { tool: tool.into() },
            description: if self.said.is_empty() {
                format!("{tool} exited unsuccessfully without saying why")
            } else {
                self.said
            },
        }
    }
}

pub(crate) fn run_cli(
    program: PathBuf,
    args: &[&str],
    input: Option<&str>,
    environment: &BTreeMap<String, String>,
    remove: &[&str],
    success: bool,
) -> Result<String, CliFailure> {
    use smol::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let name = program.file_name().map_or_else(
        || program.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut command = crate::process::async_command(program);
    command.args(args).env_clear().envs(environment);
    for (key, value) in tcode_core::proxy::configured_environment() {
        command.env(key, value);
    }
    for name in remove {
        command.env_remove(name);
    }
    command
        .stdin(if input.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|error| CliFailure::run(format!("{name}: {error}")))?;
    let stdin = child.stdin.take();
    let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(CliFailure::run(format!("{name}: no output pipe")));
    };
    futures_lite::future::block_on(smol::future::race(
        async {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                stdin
                    .write_all(input.as_bytes())
                    .await
                    .map_err(|error| CliFailure::run(format!("{name}: {error}")))?;
                drop(stdin);
            }
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let (read_out, read_err) = futures_lite::future::zip(
                stdout.read_to_end(&mut out),
                stderr.read_to_end(&mut err),
            )
            .await;
            read_out
                .and(read_err)
                .map_err(|error| CliFailure::run(format!("{name}: {error}")))?;
            let status = child
                .status()
                .await
                .map_err(|error| CliFailure::run(format!("{name}: {error}")))?;
            if success && !status.success() {
                return Err(CliFailure {
                    exited: true,
                    said: String::from_utf8_lossy(&err).trim().to_owned(),
                });
            }
            String::from_utf8(out).map_err(|_| {
                CliFailure::run(format!("{name} answered with text that is not UTF-8"))
            })
        },
        async {
            smol::Timer::after(Duration::from_secs(10)).await;
            Err(CliFailure::run(format!(
                "{name} did not answer within ten seconds"
            )))
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::same_origin;

    #[cfg(unix)]
    #[test]
    fn a_failing_cli_is_what_it_said() {
        let environment = std::env::vars().collect();
        let failure = super::run_cli(
            "/bin/sh".into(),
            &["-c", "echo partial; echo 'config is torn' >&2; exit 3"],
            None,
            &environment,
            &[],
            true,
        )
        .unwrap_err();
        assert_eq!(
            failure,
            super::CliFailure {
                exited: true,
                said: "config is torn".into(),
            }
        );
    }

    #[test]
    fn a_redirect_off_the_servers_origin_drops_the_token() {
        let url = |value: &str| url::Url::parse(value).unwrap();
        let upload = url("https://git.acme.test/attachments/1");
        assert!(same_origin(
            &upload,
            &url("https://git.acme.test:443/attachments/2")
        ));
        assert!(!same_origin(
            &upload,
            &url("https://git.acme.test:8443/attachments/1")
        ));
        assert!(!same_origin(
            &upload,
            &url("http://git.acme.test/attachments/1")
        ));
        assert!(!same_origin(
            &upload,
            &url("https://storage.acme.test/attachments/1")
        ));
    }
}
