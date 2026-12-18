use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::github::{GitHubApi, GitHubError, RequestOptions, RestRequest, api::Authentication};
use serde::Deserialize;

pub mod apply;
pub mod install;
pub mod provider_updates;
pub mod release;

pub struct ReleaseFeed {
    api: Arc<GitHubApi>,
    cached: Mutex<Option<(String, Vec<u8>)>>,
}
impl ReleaseFeed {
    pub fn new(api: Arc<GitHubApi>) -> Self {
        Self {
            api,
            cached: Mutex::new(None),
        }
    }

    pub fn latest_json(&self) -> Result<Vec<u8>, String> {
        let mut cached = self.cached.lock().unwrap();
        let mut request = RestRequest::get("/repos/Tryanks/tcode/releases/latest");
        request.if_none_match = cached.as_ref().map(|(etag, _)| etag.as_str());
        let response = self
            .api
            .rest(
                "github.com",
                request,
                &RequestOptions {
                    authentication: Authentication::Anonymous,
                    operation: "LatestRelease",
                    timeout: Duration::from_secs(10),
                    ..Default::default()
                },
            )
            .map_err(|error: GitHubError| error.to_string())?;
        if response.status == 304 {
            return cached
                .as_ref()
                .map(|(_, body)| body.clone())
                .ok_or_else(|| "GitHub answered 304 for a release Tcode had not read".into());
        }
        if response.truncated {
            return Err(GitHubError::BodyTooLarge.to_string());
        }
        *cached = response
            .headers
            .get("etag")
            .map(|etag| (etag.clone(), response.body.clone()));
        Ok(response.body)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Assessment {
    pub latest: Option<String>,
    pub release_url: Option<String>,
    pub update_available: bool,
    pub failure: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    prerelease: bool,
}

use tcode_protocol::{AppVersion, is_newer};

pub fn check(current: &str, fetched_release_json: Result<&[u8], &str>) -> Assessment {
    let release = fetched_release_json
        .map_err(str::to_owned)
        .and_then(|bytes| {
            serde_json::from_slice::<Release>(bytes)
                .map_err(|error| format!("could not read GitHub's latest release: {error}"))
        });
    let release = match release {
        Ok(release) => release,
        Err(failure) => {
            return Assessment {
                failure: Some(failure),
                ..Assessment::default()
            };
        }
    };
    let mut assessment = Assessment {
        latest: Some(release.tag_name.trim_start_matches('v').to_string()),
        release_url: Some(release.html_url),
        update_available: false,
        failure: None,
    };
    let Some(current_version) = AppVersion::parse(current) else {
        return assessment;
    };
    let Some(latest_version) = AppVersion::parse(&release.tag_name) else {
        return assessment;
    };
    assessment.update_available = (!release.prerelease || current.contains('-'))
        && !(latest_version.prerelease && !current_version.prerelease)
        && is_newer(&release.tag_name, current);

    assessment
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE_URL: &str = "https://github.com/Tryanks/tcode/releases/tag/v0.4.1";

    fn release(tag: &str, prerelease: bool) -> Vec<u8> {
        format!(
            r#"{{"tag_name":"{tag}","html_url":"{RELEASE_URL}","prerelease":{prerelease},"assets":[{{"name":"SHA256SUMS.txt"}}]}}"#
        )
        .into_bytes()
    }

    #[test]
    fn assesses_release_comparisons_and_prerelease_policy() {
        for (current, latest, prerelease, available) in [
            ("0.4.0", "v0.4.0", false, false),
            ("0.4.0", "v0.4.1", false, true),
            ("0.4.1", "v0.4.0", false, false),
            ("0.4.0", "v0.5.0-beta.1", true, false),
            ("0.5.0-beta.1", "v0.5.0", false, true),
            ("0.5.0-beta.1", "v0.6.0-beta.1", true, true),
            ("0.4", "v0.4.1", false, false),
            ("0.4.0", "latest", false, false),
        ] {
            let assessment = check(current, Ok(&release(latest, prerelease)));
            assert_eq!(
                assessment.update_available, available,
                "{current} -> {latest}"
            );
            assert_eq!(
                assessment.latest.as_deref(),
                Some(latest.trim_start_matches('v'))
            );
            assert_eq!(assessment.release_url.as_deref(), Some(RELEASE_URL));
        }
    }
}
