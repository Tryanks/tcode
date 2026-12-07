//! GitLab REST v4 and GraphQL, each server reached directly with its own token. Reads of a
//! public project need none; writes do.

pub(super) use crate::forge::rest::{
    Auth, Redirects, Request, Response, RestCore, TokenCache, cached_lookup, error, find_program,
    git_credential_password, nonempty,
};
use crate::{
    forge::{ForgeError, ForgeErrorKind, account, unparsed},
    settings::SettingsStore,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tcode_core::{
    pull_request::HostKind,
    settings::{CredentialSource, HostProblem, HostSettings},
};

pub(super) const ENV_TOKEN: &str = "GITLAB_TOKEN";
const ENV_HOSTS: [&str; 3] = ["GITLAB_HOST", "GITLAB_URI", "GL_HOST"];
const GLAB_ENVIRONMENT: &[&str] = &[
    ENV_TOKEN,
    "GITLAB_ACCESS_TOKEN",
    "OAUTH_TOKEN",
    "GITLAB_HOST",
    "GITLAB_URI",
    "GL_HOST",
];
pub(super) const PAGE_LIMIT: usize = 100;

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
}

impl Api {
    pub(super) fn new(
        store: SettingsStore,
        environment: impl IntoIterator<Item = (String, String)>,
    ) -> Arc<Self> {
        Arc::new(Self {
            core: RestCore::new(HostKind::Gitlab, "GitLab", "gitlab", store, environment),
            tokens: Mutex::default(),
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

    pub(super) fn credential(&self, authority: &str) -> Result<Option<Credential>, ForgeError> {
        if !self.enabled(authority) {
            return Err(error(
                ForgeErrorKind::HostDisabled,
                "GitLab host turned off",
            ));
        }
        if let Some(token) = self
            .core
            .store
            .token(HostKind::Gitlab, authority)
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
                self.glab_token(authority).map(|found| {
                    found.map(|token| {
                        Credential::new(
                            token,
                            CredentialSource::Cli {
                                tool: "glab".into(),
                            },
                        )
                    })
                })
            },
        )
    }

    pub(super) fn forget(&self, authority: &str) {
        self.tokens.lock().unwrap().remove(authority);
    }

    pub(super) fn token_saved(&self, authority: &str) -> bool {
        self.core.token_saved(HostKind::Gitlab, authority)
    }

    pub(super) fn assessed(
        &self,
        authority: &str,
        credential: &Credential,
    ) -> (Option<HostProblem>, Option<String>) {
        self.core
            .assessed(authority, &credential.source, &credential.verification)
    }

    pub(super) fn whose(&self, authority: &str, token: &str) -> account::Whose {
        let authorization = format!("Bearer {token}");
        let body = account::ask(
            &self.core.agent,
            &format!("https://{authority}/api/v4/user"),
            &authorization,
            &[],
        )?
        .accepted()?;
        let scopes = account::ask(
            &self.core.agent,
            &format!("https://{authority}/api/v4/personal_access_tokens/self"),
            &authorization,
            &[],
        )
        .ok()
        .and_then(|answer| answer.accepted().ok())
        .and_then(|body| body["scopes"].as_array().cloned());
        let missing = match scopes {
            Some(scopes) if !scopes.iter().any(|scope| scope == "api") => vec!["api".to_owned()],
            _ => Vec::new(),
        };
        Ok((account::account(&body, "username", "name"), missing))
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
        (self.environment_host()? == authority)
            .then(|| self.core.environment.get(ENV_TOKEN).and_then(nonempty))?
    }

    pub(super) fn environment_host(&self) -> Option<String> {
        self.core.environment.get(ENV_TOKEN)?;
        match ENV_HOSTS
            .iter()
            .find_map(|name| self.core.environment.get(*name))
        {
            Some(named) => HostKind::Gitlab.authority(named).ok(),
            None => Some(HostKind::Gitlab.public_host().to_owned()),
        }
    }

    pub(super) fn glab_program(&self) -> Option<PathBuf> {
        find_program(
            &self.core.environment,
            &[if cfg!(windows) { "glab.exe" } else { "glab" }],
        )
    }

    fn glab_token(&self, authority: &str) -> Result<Option<String>, ForgeError> {
        let Some(program) = self.glab_program() else {
            return Ok(None);
        };
        let input = format!("protocol=https\nhost={authority}\n\n");
        git_credential_password(
            program,
            &["auth", "git-credential", "get"],
            &input,
            &self.core.environment,
            GLAB_ENVIRONMENT,
            "glab",
            |failure| failure.exited && failure.said.is_empty(),
        )
    }

    pub(super) fn glab_logins(&self) -> Result<Vec<String>, ForgeError> {
        let Some(program) = self.glab_program() else {
            return Ok(Vec::new());
        };
        let output = crate::forge::run_cli(
            program,
            &["auth", "status", "--all", "--output", "json"],
            None,
            &self.core.environment,
            GLAB_ENVIRONMENT,
            false,
        )
        .map_err(|failure| failure.error("glab"))?;
        if output.trim().is_empty() {
            return Ok(Vec::new());
        }
        logins(&output).map_err(|error| {
            crate::forge::CliFailure {
                exited: false,
                said: format!("glab auth status answered with what is not its JSON: {error}"),
            }
            .error("glab")
        })
    }

    pub(super) fn send(
        &self,
        authority: &str,
        request: Request<'_>,
    ) -> Result<Response, ForgeError> {
        self.call(authority, &format!("/api/v4{}", request.path), request)
    }

    pub(super) fn graphql(
        &self,
        authority: &str,
        query: &str,
        variables: Value,
        operation: &'static str,
    ) -> Result<Value, ForgeError> {
        self.graphql_request(authority, query, variables, operation, false)
    }

    pub(super) fn graphql_write(
        &self,
        authority: &str,
        query: &str,
        variables: Value,
        operation: &'static str,
    ) -> Result<Value, ForgeError> {
        self.graphql_request(authority, query, variables, operation, true)
    }

    fn graphql_request(
        &self,
        authority: &str,
        query: &str,
        variables: Value,
        operation: &'static str,
        write: bool,
    ) -> Result<Value, ForgeError> {
        let response: Value = self
            .call(
                authority,
                "/api/graphql",
                Request {
                    method: "POST",
                    body: Some(json!({ "query": query, "variables": variables })),
                    write,
                    ..Request::get("/graphql", operation)
                },
            )?
            .json()?;
        if let Some(errors) = response["errors"]
            .as_array()
            .filter(|errors| !errors.is_empty())
        {
            let messages: Vec<_> = errors
                .iter()
                .filter_map(|error| error["message"].as_str().map(str::to_owned))
                .collect();
            return Err(error(
                ForgeErrorKind::Refused { messages },
                "GitLab query failed",
            ));
        }
        Ok(response["data"].clone())
    }

    fn call(
        &self,
        authority: &str,
        path: &str,
        request: Request<'_>,
    ) -> Result<Response, ForgeError> {
        let credential = self.credential(authority)?;
        let header = credential.as_ref().map(|c| format!("Bearer {}", c.token));
        let auth = credential
            .as_ref()
            .zip(header.as_deref())
            .map(|(c, authorization)| Auth {
                authorization,
                verification: &c.verification,
                source: &c.source,
                record_unauthorized: true,
            });
        let url = self.core.api_url(authority, path)?;
        self.core.call(
            authority,
            url,
            &request,
            auth,
            Redirects::None,
            &[],
            None,
            || self.forget(authority),
            messages,
        )
    }

    pub(super) fn list(
        &self,
        authority: &str,
        path: &str,
        operation: &'static str,
        pages: usize,
    ) -> Result<(Vec<Value>, bool), ForgeError> {
        let separator = if path.contains('?') { '&' } else { '?' };
        let mut rows = Vec::new();
        let mut page = 1;
        for _ in 0..pages {
            let response = self.send(
                authority,
                Request::get(
                    format!("{path}{separator}per_page={PAGE_LIMIT}&page={page}"),
                    operation,
                ),
            )?;
            let batch: Vec<Value> = response.json()?;
            rows.extend(batch);
            match response.next_page {
                Some(next) if next > page => page = next,
                _ => return Ok((rows, true)),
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
            .map(|credential| format!("Bearer {}", credential.token));
        self.core.media(url, authorization.as_deref(), validator)
    }
}

pub(super) fn messages(body: &[u8]) -> Vec<String> {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return unparsed(body);
    };
    let said = |field: &str, item: &str| {
        if field == "error" {
            item.to_owned()
        } else {
            format!("{field} {item}")
        }
    };
    match &value["message"] {
        Value::String(message) => vec![message.clone()],
        Value::Object(fields) => fields
            .iter()
            .flat_map(|(field, items)| match items {
                Value::Array(items) => items
                    .iter()
                    .filter_map(|item| item.as_str())
                    .map(|item| said(field, item))
                    .collect(),
                Value::String(item) => vec![said(field, item)],
                _ => Vec::new(),
            })
            .collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => value["error"]
            .as_str()
            .map(str::to_owned)
            .into_iter()
            .collect(),
    }
}

/// The servers `glab auth status --all --output json` lists.
fn logins(output: &str) -> serde_json::Result<Vec<String>> {
    let status: Value = serde_json::from_str(output)?;
    Ok(status["hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|host| host["host"].as_str())
        .filter_map(|host| HostKind::Gitlab.authority(host).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_environment_token_goes_only_to_the_server_it_is_for() {
        use super::Api;
        use tcode_core::settings::CredentialSource;
        let root =
            std::env::temp_dir().join(format!("tcode-gitlab-token-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let token = ("GITLAB_TOKEN".to_owned(), "env-secret".to_owned());
        let source = |api: &Api, authority: &str| {
            api.credential(authority)
                .unwrap()
                .map(|credential| (credential.source, credential.token))
        };
        let env = Some((
            CredentialSource::Env {
                name: "GITLAB_TOKEN".into(),
            },
            "env-secret".to_owned(),
        ));
        let store = || crate::settings::SettingsStore::new(root.clone());
        let public = Api::new(store(), [token.clone()]);
        assert_eq!(source(&public, "gitlab.com"), env);
        assert_eq!(source(&public, "gitlab.acme.test"), None);
        let gl_host = (
            "GL_HOST".to_owned(),
            "https://gitlab.corp.example".to_owned(),
        );
        let corp = Api::new(store(), [token.clone(), gl_host.clone()]);
        assert_eq!(source(&corp, "gitlab.corp.example"), env);
        assert_eq!(source(&corp, "gitlab.com"), None);
        let named = Api::new(
            store(),
            [
                token,
                gl_host,
                (
                    "GITLAB_HOST".to_owned(),
                    "https://gitlab.acme.test/".to_owned(),
                ),
            ],
        );
        assert_eq!(source(&named, "gitlab.acme.test"), env);
        assert_eq!(source(&named, "gitlab.com"), None);
        assert_eq!(source(&named, "gitlab.corp.example"), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_refusal_carries_gitlabs_words() {
        use super::messages;
        assert_eq!(
            messages(br#"{"message":"400 (Bad request) \"title\" not given"}"#),
            ["400 (Bad request) \"title\" not given"]
        );
        assert_eq!(
            messages(br#"{"message":{"title":["is too long","is invalid"]}}"#),
            ["title is too long", "title is invalid"]
        );
        assert_eq!(
            messages(br#"{"message":{"error":"The request took too long"}}"#),
            ["The request took too long"]
        );
    }

    #[test]
    fn glabs_logins_name_their_servers() {
        let output = r#"{"hosts":[
            {"host":"gitlab.com","state":"success","user":"ada",
             "api_endpoint":"https://gitlab.com/api/v4/","graphql_endpoint":"https://gitlab.com/api/graphql/"},
            {"host":"code.acme.test:8443","state":"error","error":"401 Unauthorized",
             "api_endpoint":"https://code.acme.test:8443/api/v4/","graphql_endpoint":"https://code.acme.test:8443/api/graphql/"}
        ]}"#;
        assert_eq!(
            super::logins(output).unwrap(),
            ["gitlab.com", "code.acme.test:8443"]
        );
    }
}
