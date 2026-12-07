//! Bitbucket Cloud's REST 2.0 API at api.bitbucket.org, reached with the bitbucket.org
//! credential: an API token sent with its Atlassian account's email, or an access token alone.
//! Reads of a public repository need neither; writes do.

pub(super) use crate::forge::rest::{Auth, Redirects, Request, Response, RestCore, error};
use crate::{
    forge::{ForgeError, ForgeErrorKind, account, unparsed},
    settings::SettingsStore,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tcode_core::{
    pull_request::HostKind,
    settings::{CredentialSource, HostProblem, HostSettings, TokenCheck},
};

pub(super) const HOST: &str = "bitbucket.org";
const API: &str = "https://api.bitbucket.org/2.0";
pub(super) const ENV_TOKEN: &str = "BITBUCKET_TOKEN";
pub(super) const ENV_EMAIL: &str = "BITBUCKET_EMAIL";
pub(super) const PAGE_LIMIT: usize = 50;

#[derive(Clone)]
pub(super) struct Credential {
    authorization: String,
    verification: String,
    pub(super) source: CredentialSource,
}

impl Credential {
    fn new(token: &str, email: Option<&str>, source: CredentialSource) -> Option<Self> {
        use base64::Engine as _;
        let token = token.trim();
        let valid = !token.is_empty() && token.bytes().all(|b| b > 0x20 && b != 0x7f);
        if !valid {
            return None;
        }
        let email = email.map(str::trim).filter(|e| !e.is_empty());
        let authorization = match email {
            Some(email) => format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("{email}:{token}"))
            ),
            None => format!("Bearer {token}"),
        };
        Some(Self {
            verification: crate::settings::credential_fingerprint(token, email),
            authorization,
            source,
        })
    }

    pub(super) fn fingerprint(&self) -> String {
        use sha2::Digest as _;
        let digest = sha2::Sha256::digest(self.authorization.as_bytes());
        digest[..8].iter().map(|b| format!("{b:02x}")).collect()
    }

    pub(super) fn bearer(&self) -> bool {
        self.authorization.starts_with("Bearer ")
    }
}

pub(super) struct Api {
    core: RestCore,
    viewers: Mutex<HashMap<String, (Instant, Option<Value>)>>,
}

impl Api {
    pub(super) fn new(
        store: SettingsStore,
        environment: impl IntoIterator<Item = (String, String)>,
    ) -> Arc<Self> {
        Arc::new(Self {
            core: RestCore::new(
                HostKind::Bitbucket,
                "Bitbucket",
                "bitbucket",
                store,
                environment,
            ),
            viewers: Mutex::default(),
        })
    }

    pub(super) fn configure(&self, hosts: BTreeMap<String, HostSettings>) {
        self.core.configure(hosts);
    }

    pub(super) fn configured(&self) -> BTreeMap<String, HostSettings> {
        self.core.configured()
    }

    fn enabled(&self) -> bool {
        self.core.enabled(HOST)
    }

    pub(super) fn credential(&self, authority: &str) -> Result<Option<Credential>, ForgeError> {
        if authority != HOST {
            return Ok(None);
        }
        if !self.enabled() {
            return Err(error(
                ForgeErrorKind::HostDisabled,
                "Bitbucket host turned off",
            ));
        }
        if let Some((token, email)) = self
            .core
            .store
            .saved_credential(HostKind::Bitbucket, HOST)
            .map_err(ForgeError::credentials_unreadable)?
        {
            let source = match &email {
                Some(email) => CredentialSource::SavedBasic {
                    email: email.clone(),
                },
                None => CredentialSource::SavedBearer,
            };
            return Ok(Credential::new(&token, email.as_deref(), source));
        }
        Ok(self.core.environment.get(ENV_TOKEN).and_then(|token| {
            Credential::new(
                token,
                self.core.environment.get(ENV_EMAIL).map(String::as_str),
                CredentialSource::Env {
                    name: ENV_TOKEN.into(),
                },
            )
        }))
    }

    pub(super) fn token_saved(&self) -> bool {
        matches!(
            self.core.store.token(HostKind::Bitbucket, HOST),
            Ok(Some(_))
        )
    }

    pub(super) fn assessed(
        &self,
        credential: &Credential,
    ) -> (Option<HostProblem>, Option<String>) {
        self.core
            .assessed(HOST, &credential.source, &credential.verification)
    }

    fn whose_credential(&self, credential: &Credential) -> account::Whose {
        let answer = account::ask(
            &self.core.agent,
            &format!("{API}/user"),
            &credential.authorization,
            &[],
        )?;
        if credential.bearer() && matches!(answer.status, 401 | 403) {
            return Err(TokenCheck::Unconfirmed);
        }
        let body = answer.accepted()?;
        Ok((
            account::account(&body, "nickname", "display_name"),
            Vec::new(),
        ))
    }

    pub(super) fn whose(&self, token: &str, email: Option<&str>) -> account::Whose {
        let credential = Credential::new(token, email, CredentialSource::SavedBearer)
            .ok_or(TokenCheck::Rejected { status: 401 })?;
        self.whose_credential(&credential)
    }

    pub(super) fn identify(&self) {
        if let Ok(Some(credential)) = self.credential(HOST) {
            self.core
                .identify(HOST, &credential.source, &credential.verification, || {
                    self.whose_credential(&credential)
                });
        }
    }

    pub(super) fn forget(&self) {
        self.viewers.lock().unwrap().clear();
    }

    pub(super) fn environment_names_host(&self) -> bool {
        self.core.environment.contains_key(ENV_TOKEN)
    }

    pub(super) fn viewer(&self) -> Result<Option<Value>, ForgeError> {
        let Some(credential) = self.credential(HOST)? else {
            return Ok(None);
        };
        let fingerprint = credential.verification.clone();
        if let Some((at, viewer)) = self.viewers.lock().unwrap().get(&fingerprint)
            && at.elapsed() < Duration::from_secs(300)
        {
            return Ok(viewer.clone());
        }
        let viewer = match self.send(Request::get(
            "/user?fields=uuid,nickname,display_name",
            "Viewer",
        )) {
            Ok(response) => Some(response.json::<Value>()?),
            Err(ForgeError {
                kind: ForgeErrorKind::Refused { .. },
                ..
            }) => None,
            Err(ForgeError {
                kind: ForgeErrorKind::Unauthorized,
                ..
            }) if credential.bearer() => None,
            Err(failure) => return Err(failure),
        };
        let mut viewers = self.viewers.lock().unwrap();
        viewers.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(300));
        viewers.insert(fingerprint, (Instant::now(), viewer.clone()));
        Ok(viewer)
    }

    /// The URL a request path names: below the API, or a `next` page on the API's origin.
    fn url(path: &str) -> Result<url::Url, ForgeError> {
        let invalid = || error(ForgeErrorKind::InvalidInput, "Bitbucket URL off the API");
        let api = url::Url::parse(API).map_err(|_| invalid())?;
        if path.starts_with('/') {
            return url::Url::parse(&format!("{API}{path}")).map_err(|_| invalid());
        }
        let url = url::Url::parse(path).map_err(|_| invalid())?;
        (crate::forge::same_origin(&url, &api) && url.path().starts_with("/2.0/"))
            .then_some(url)
            .ok_or_else(invalid)
    }

    pub(super) fn send(&self, request: Request<'_>) -> Result<Response, ForgeError> {
        let credential = self.credential(HOST)?;
        let url = Self::url(&request.path)?;
        let auth = credential.as_ref().map(|c| Auth {
            authorization: &c.authorization,
            verification: &c.verification,
            source: &c.source,
            record_unauthorized: !(c.bearer() && request.path.starts_with("/user")),
        });
        self.core.call(
            HOST,
            url,
            &request,
            auth,
            Redirects::SameOrigin,
            &[],
            None,
            || self.forget(),
            messages,
        )
    }

    pub(super) fn list(
        &self,
        path: &str,
        operation: &'static str,
        pages: usize,
    ) -> Result<(Vec<Value>, Option<String>), ForgeError> {
        let mut rows = Vec::new();
        let mut next = Some(path.to_owned());
        for _ in 0..pages {
            let Some(at) = next.take() else {
                break;
            };
            let page: Value = self.send(Request::get(at, operation))?.json()?;
            rows.extend(page["values"].as_array().into_iter().flatten().cloned());
            next = page["next"].as_str().map(str::to_owned);
        }
        Ok((rows, next))
    }

    pub(super) fn media(
        &self,
        url: &url::Url,
        validator: Option<&str>,
    ) -> Result<tcode_protocol::PullRequestMedia, ForgeError> {
        let authorization = self
            .credential(HOST)
            .ok()
            .flatten()
            .map(|credential| credential.authorization);
        self.core.media(url, authorization.as_deref(), validator)
    }
}

pub(super) fn messages(body: &[u8]) -> Vec<String> {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return unparsed(body);
    };
    let error = &value["error"];
    error["message"]
        .as_str()
        .map(str::to_owned)
        .into_iter()
        .chain(
            error["fields"].as_object().into_iter().flatten().flat_map(
                |(field, said)| match said {
                    Value::Array(items) => items
                        .iter()
                        .filter_map(|item| item.as_str())
                        .map(|item| format!("{field}: {item}"))
                        .collect(),
                    Value::String(item) => vec![format!("{field}: {item}")],
                    _ => Vec::new(),
                },
            ),
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_is_only_a_page_of_the_api() {
        let next = "https://api.bitbucket.org/2.0/repositories/a/b/diffstat/a/b:1%0D2?page=2";
        assert_eq!(Api::url(next).unwrap().as_str(), next);
        assert_eq!(
            Api::url("/repositories/a/b/pullrequests/1")
                .unwrap()
                .as_str(),
            "https://api.bitbucket.org/2.0/repositories/a/b/pullrequests/1"
        );
        for elsewhere in [
            "https://evil.test/2.0/repositories/a/b",
            "http://api.bitbucket.org/2.0/repositories/a/b",
            "https://api.bitbucket.org:8443/2.0/repositories/a/b",
            "https://api.bitbucket.org/internal/a",
            "repositories/a/b",
        ] {
            assert_eq!(
                Api::url(elsewhere).map_err(|error| error.kind),
                Err(ForgeErrorKind::InvalidInput),
                "{elsewhere}"
            );
        }
    }

    #[test]
    fn a_credential_is_the_saved_method_then_the_environment() {
        use base64::Engine as _;
        let root =
            std::env::temp_dir().join(format!("tcode-bitbucket-token-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let store = SettingsStore::new(root.clone());
        let env = [
            (ENV_TOKEN.to_owned(), "env-secret".to_owned()),
            (ENV_EMAIL.to_owned(), "ci@acme.test".to_owned()),
        ];
        let api = Api::new(store.clone(), env.clone());
        let read = |api: &Api, authority: &str| {
            api.credential(authority)
                .unwrap()
                .map(|credential| (credential.source, credential.authorization))
        };
        let basic = |email: &str, token: &str| {
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("{email}:{token}"))
            )
        };
        let from_env = Some((
            CredentialSource::Env {
                name: ENV_TOKEN.into(),
            },
            basic("ci@acme.test", "env-secret"),
        ));
        assert_eq!(read(&api, HOST), from_env);
        assert_eq!(read(&api, "bitbucket.acme.test"), None);
        let bearer_env = Api::new(store.clone(), [env[0].clone()]);
        assert_eq!(
            read(&bearer_env, HOST).map(|(_, authorization)| authorization),
            Some("Bearer env-secret".to_owned())
        );

        store
            .set_credential(
                HostKind::Bitbucket,
                HOST,
                Some("api-secret"),
                Some("me@acme.test"),
            )
            .unwrap();
        assert_eq!(
            read(&api, HOST),
            Some((
                CredentialSource::SavedBasic {
                    email: "me@acme.test".into()
                },
                basic("me@acme.test", "api-secret"),
            ))
        );
        store
            .set_credential(HostKind::Bitbucket, HOST, None, Some("you@acme.test"))
            .unwrap();
        assert_eq!(
            read(&api, HOST).map(|(_, authorization)| authorization),
            Some(basic("you@acme.test", "api-secret"))
        );
        store
            .set_token(HostKind::Bitbucket, HOST, Some("access-secret"))
            .unwrap();
        assert_eq!(
            read(&api, HOST),
            Some((CredentialSource::SavedBearer, "Bearer access-secret".into()))
        );
        assert!(
            store
                .set_credential(HostKind::Bitbucket, HOST, None, Some("me@acme.test"))
                .is_err()
        );
        store
            .set_token(HostKind::Bitbucket, HOST, Some("two words"))
            .unwrap();
        assert_eq!(read(&api, HOST), None);
        store.set_token(HostKind::Bitbucket, HOST, None).unwrap();
        assert_eq!(read(&api, HOST), from_env);
        let _ = std::fs::remove_dir_all(root);
    }
}
