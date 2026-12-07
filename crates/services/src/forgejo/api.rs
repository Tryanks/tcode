//! Forgejo and Gitea REST, each server reached directly with its own token. Reads of a public
//! repository need none; writes do.

pub(super) use crate::forge::rest::{
    Auth, Cached, Redirects, Request, Response, RestCore, TokenCache, cached_lookup, error,
    find_program, git_credential_password, message_field, nonempty,
};
use crate::{
    forge::{ForgeError, ForgeErrorKind, account},
    settings::SettingsStore,
};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tcode_core::{
    pull_request::HostKind,
    settings::{CredentialSource, HostProblem, HostSettings, TokenCheck},
};

pub(super) const ENV_TOKEN: &str = "GITEA_TOKEN";
const ENV_URL: &str = "GITEA_INSTANCE_URL";
const KIND: HostKind = HostKind::Forgejo;
pub(super) const PAGE_LIMIT: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Server {
    /// `false` for Forgejo, which reports its own numbering with a `+gitea-` suffix, and for a
    /// server whose version could not be read.
    pub(super) gitea: bool,
}

impl Server {
    pub(super) fn parse(version: &str) -> Self {
        Self {
            gitea: !version.contains("+gitea-"),
        }
    }
}

#[derive(Clone)]
pub(super) struct Credential {
    token: String,
    verification: String,
    pub(super) source: CredentialSource,
}

impl Credential {
    fn new(token: String, source: CredentialSource) -> Self {
        Self {
            verification: crate::settings::credential_fingerprint(&token, None),
            token,
            source,
        }
    }
}

pub(super) struct Api {
    core: RestCore,
    tokens: TokenCache<Credential>,
    servers: Mutex<HashMap<String, Cached<(Server, u64)>>>,
}

impl Api {
    pub(super) fn new(
        store: SettingsStore,
        environment: impl IntoIterator<Item = (String, String)>,
    ) -> Arc<Self> {
        Arc::new(Self {
            core: RestCore::new(KIND, "Forgejo", "forgejo", store, environment),
            tokens: Mutex::default(),
            servers: Mutex::default(),
        })
    }

    pub(super) fn configure(&self, hosts: BTreeMap<String, HostSettings>) {
        self.core.configure(hosts);
    }

    pub(super) fn configured(&self) -> BTreeMap<String, HostSettings> {
        self.core.configured()
    }

    pub(super) fn enabled(&self, authority: &str) -> bool {
        self.core.enabled(authority)
    }

    /// The token saved for the server, then `GITEA_TOKEN` when `GITEA_INSTANCE_URL` names it,
    /// then the one tea stored for it. `None` reads anonymously.
    pub(super) fn credential(&self, authority: &str) -> Result<Option<Credential>, ForgeError> {
        if !self.enabled(authority) {
            return Err(error(
                ForgeErrorKind::HostDisabled,
                "Forgejo host turned off",
            ));
        }
        let kind = self
            .core
            .hosts
            .read()
            .unwrap()
            .get(authority)
            .map(|choice| choice.kind)
            .unwrap_or(KIND);
        if let Some(token) = self
            .core
            .store
            .token(kind, authority)
            .map_err(ForgeError::credentials_unreadable)?
            .and_then(nonempty)
        {
            return Ok(Some(Credential::new(token, CredentialSource::Saved)));
        }
        if let Some(token) = self.environment_token(authority) {
            return Ok(Some(Credential::new(
                token,
                CredentialSource::Env {
                    name: ENV_TOKEN.into(),
                },
            )));
        }
        cached_lookup(
            &self.tokens,
            authority.to_owned(),
            |value| {
                if matches!(value, Ok(Some(_))) {
                    300
                } else {
                    10
                }
            },
            || {
                self.tea_token(authority).map(|found| {
                    found.map(|token| {
                        Credential::new(token, CredentialSource::Cli { tool: "tea".into() })
                    })
                })
            },
        )
    }

    pub(super) fn forget(&self, authority: &str) {
        self.tokens.lock().unwrap().remove(authority);
    }

    pub(super) fn token_saved(&self, kind: HostKind, authority: &str) -> bool {
        self.core.token_saved(kind, authority)
    }

    pub(super) fn assessed(
        &self,
        authority: &str,
        credential: &Credential,
    ) -> (Option<HostProblem>, Option<String>) {
        self.core
            .assessed(authority, &credential.source, &credential.verification)
    }

    /// Whose `token` is on the server. Gitea refuses a token without `read:user` the account
    /// with a 403 naming the scopes it lacks.
    pub(super) fn whose(&self, authority: &str, token: &str) -> account::Whose {
        let answer = account::ask(
            &self.core.agent,
            &format!("https://{authority}/api/v1/user"),
            &format!("token {token}"),
            &[],
        )?;
        if answer.status == 403
            && let Some(scopes) = answer
                .body()
                .and_then(|body| body["message"].as_str())
                .filter(|message| message.contains("scope"))
                .and_then(|message| message.split_once('[')?.1.split_once(']'))
                .map(|(scopes, _)| {
                    scopes
                        .split([',', ' '])
                        .filter(|scope| !scope.is_empty())
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .filter(|scopes| !scopes.is_empty())
        {
            return Err(TokenCheck::MissingScopes { scopes });
        }
        let body = answer.accepted()?;
        Ok((account::account(&body, "login", "full_name"), Vec::new()))
    }

    pub(super) fn identify(&self, authority: &str) {
        if let Ok(Some(credential)) = self.credential(authority) {
            self.core.identify(
                authority,
                &credential.source,
                &credential.verification,
                || self.whose(authority, &credential.token),
            );
        }
    }

    fn environment_token(&self, authority: &str) -> Option<String> {
        let named = self.core.environment.get(ENV_URL)?;
        (HostKind::Gitea.authority(named).ok()? == authority)
            .then(|| self.core.environment.get(ENV_TOKEN).and_then(nonempty))?
    }

    pub(super) fn environment_host(&self) -> Option<String> {
        HostKind::Gitea
            .authority(self.core.environment.get(ENV_URL)?)
            .ok()
    }

    pub(super) fn tea_program(&self) -> Option<PathBuf> {
        find_program(
            &self.core.environment,
            &[if cfg!(windows) { "tea.exe" } else { "tea" }],
        )
    }

    fn tea_token(&self, authority: &str) -> Result<Option<String>, ForgeError> {
        let Some(program) = self.tea_program() else {
            return Ok(None);
        };
        let (host, path) = authority.split_once('/').unwrap_or((authority, ""));
        let mut input = format!("protocol=https\nhost={host}\n");
        if !path.is_empty() {
            input.push_str(&format!("path={path}\n"));
        }
        input.push('\n');
        git_credential_password(
            program,
            &["login", "helper", "get"],
            &input,
            &self.core.environment,
            &[ENV_TOKEN, ENV_URL],
            "tea",
            |failure| failure.exited && failure.said.contains("no login found for host"),
        )
    }

    pub(super) fn tea_logins(&self) -> Result<Vec<String>, ForgeError> {
        let Some(program) = self.tea_program() else {
            return Ok(Vec::new());
        };
        let output = crate::forge::run_cli(
            program,
            &["logins", "list", "--output", "json"],
            None,
            &self.core.environment,
            &[ENV_TOKEN, ENV_URL],
            true,
        )
        .map_err(|failure| failure.error("tea"))?;
        let logins: Vec<serde_json::Value> = serde_json::from_str(&output).map_err(|error| {
            crate::forge::CliFailure {
                exited: false,
                said: format!("tea logins list answered with what is not its JSON: {error}"),
            }
            .error("tea")
        })?;
        Ok(logins
            .iter()
            .filter_map(|login| login["url"].as_str())
            .filter_map(|url| HostKind::Gitea.authority(url).ok())
            .collect())
    }

    pub(super) fn server(&self, authority: &str) -> Server {
        cached_lookup(
            &self.servers,
            authority.to_owned(),
            |&(_, ttl)| ttl,
            || match self
                .send(authority, Request::get("/version", "Version"))
                .and_then(|response| response.json::<serde_json::Value>())
            {
                Ok(version) => (
                    Server::parse(version["version"].as_str().unwrap_or_default()),
                    3600,
                ),
                Err(_) => (Server { gitea: false }, 60),
            },
        )
        .0
    }

    pub(super) fn send(
        &self,
        authority: &str,
        request: Request<'_>,
    ) -> Result<Response, ForgeError> {
        let credential = self.credential(authority)?;
        let header = credential.as_ref().map(|c| format!("token {}", c.token));
        let auth = credential
            .as_ref()
            .zip(header.as_deref())
            .map(|(c, authorization)| Auth {
                authorization,
                verification: &c.verification,
                source: &c.source,
                record_unauthorized: true,
            });
        let url = self
            .core
            .api_url(authority, &format!("/api/v1{}", request.path))?;
        self.core.call(
            authority,
            url,
            &request,
            auth,
            Redirects::None,
            &[],
            None,
            || self.forget(authority),
            message_field,
        )
    }

    pub(super) fn list(
        &self,
        authority: &str,
        path: &str,
        operation: &'static str,
        pages: usize,
    ) -> Result<(Vec<serde_json::Value>, bool), ForgeError> {
        let separator = if path.contains('?') { '&' } else { '?' };
        let mut rows = Vec::new();
        let mut size = None;
        for page in 1..=pages {
            let batch: Vec<serde_json::Value> = self
                .send(
                    authority,
                    Request::get(
                        format!("{path}{separator}limit={PAGE_LIMIT}&page={page}"),
                        operation,
                    ),
                )?
                .json()?;
            let n = batch.len();
            let first = *size.get_or_insert(n);
            let full = n > 0 && n >= first;
            rows.extend(batch);
            if !full {
                return Ok((rows, true));
            }
        }
        Ok((rows, false))
    }

    pub(super) fn media(
        &self,
        authority: &str,
        url: &url::Url,
        validator: Option<&str>,
    ) -> Result<tcode_protocol::PullRequestMedia, ForgeError> {
        let authorization = self
            .credential(authority)
            .ok()
            .flatten()
            .map(|credential| format!("token {}", credential.token));
        self.core.media(url, authorization.as_deref(), validator)
    }
}

#[cfg(test)]
mod tests {
    /// `GITEA_TOKEN` goes only to the server `GITEA_INSTANCE_URL` names.
    #[test]
    fn the_environment_token_goes_only_to_the_server_it_is_for() {
        use super::Api;
        use tcode_core::settings::CredentialSource;
        let root =
            std::env::temp_dir().join(format!("tcode-forgejo-token-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let api = Api::new(
            crate::settings::SettingsStore::new(root.clone()),
            [
                (
                    "GITEA_INSTANCE_URL".to_owned(),
                    "https://env.test/".to_owned(),
                ),
                ("GITEA_TOKEN".to_owned(), "env-secret".to_owned()),
            ],
        );
        let source = |authority: &str| {
            api.credential(authority)
                .unwrap()
                .map(|credential| (credential.source, credential.token))
        };
        assert_eq!(
            source("env.test"),
            Some((
                CredentialSource::Env {
                    name: "GITEA_TOKEN".into()
                },
                "env-secret".into()
            ))
        );
        assert_eq!(source("other.test"), None);
        assert_eq!(source("env.test.evil"), None);
        let _ = std::fs::remove_dir_all(root);
    }
}
