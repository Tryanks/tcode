//! Azure DevOps Services' REST API, each organization reached at dev.azure.com with its own
//! credential: a personal access token, or the Entra token of az's signed-in account. Reads of
//! a public project need neither for the pull request and its threads; writes do.

pub(super) use crate::forge::rest::{
    Auth, Cached, Redirects, Request as RestRequest, Response, RestCore, error, find_program,
    message_field,
};
use crate::{
    forge::{ForgeError, ForgeErrorKind, account},
    settings::SettingsStore,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tcode_core::{
    pull_request::HostKind,
    settings::{CredentialSource, HostProblem, HostSettings, TokenCheck},
};

pub(super) const VERSION: &str = "7.1";
pub(super) const PREVIEW: &str = "7.1-preview.1";
pub(super) const ENV_TOKEN: &str = "AZURE_DEVOPS_EXT_PAT";
pub(super) const ENV_ORGANIZATION: &str = "AZURE_DEVOPS_ORG";
const RESOURCE: &str = "499b84ac-1321-427f-aa17-267ca6975798";
pub(super) const PAGE_LIMIT: usize = 100;

#[derive(Clone)]
pub(super) struct Credential {
    authorization: String,
    verification: String,
    pub(super) source: CredentialSource,
}

impl Credential {
    fn new(token: &str, bearer: bool, source: CredentialSource) -> Option<Self> {
        use base64::Engine as _;
        let token = token.trim();
        if token.is_empty() {
            return None;
        }
        let authorization = if bearer {
            format!("Bearer {token}")
        } else {
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!(":{token}"))
            )
        };
        Some(Self {
            verification: crate::settings::credential_fingerprint(token, None),
            authorization,
            source,
        })
    }
}

pub(super) struct Request<'a> {
    pub(super) method: &'a str,
    pub(super) path: String,
    pub(super) body: Option<Value>,
    pub(super) accept: &'a str,
    pub(super) version: &'a str,
    pub(super) operation: &'static str,
    pub(super) write: bool,
    pub(super) limit: Option<usize>,
}

impl<'a> Request<'a> {
    pub(super) fn get(path: impl Into<String>, operation: &'static str) -> Self {
        Self {
            method: "GET",
            path: path.into(),
            body: None,
            accept: "application/json",
            version: VERSION,
            operation,
            write: false,
            limit: None,
        }
    }

    pub(super) fn write(
        method: &'a str,
        path: impl Into<String>,
        body: Option<Value>,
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

type AzCache = Mutex<Option<Cached<Result<Option<String>, ForgeError>>>>;

pub(super) struct Api {
    core: RestCore,
    az: AzCache,
    viewers: Mutex<HashMap<String, Cached<Value>>>,
}

impl Api {
    pub(super) fn new(
        store: SettingsStore,
        environment: impl IntoIterator<Item = (String, String)>,
    ) -> Arc<Self> {
        Arc::new(Self {
            core: RestCore::new(HostKind::Azure, "Azure DevOps", "azure", store, environment),
            az: Mutex::default(),
            viewers: Mutex::default(),
        })
    }

    pub(super) fn configure(&self, hosts: BTreeMap<String, HostSettings>) {
        self.core.configure(hosts);
    }

    pub(super) fn configured(&self) -> BTreeMap<String, HostSettings> {
        self.core.configured()
    }

    pub(super) fn credential(&self, authority: &str) -> Result<Option<Credential>, ForgeError> {
        if HostKind::Azure.authority(authority).as_deref() != Ok(authority) {
            return Err(error(
                ForgeErrorKind::InvalidInput,
                "not an Azure DevOps organization",
            ));
        }
        if !self.core.enabled(authority) {
            return Err(error(
                ForgeErrorKind::HostDisabled,
                "Azure DevOps host turned off",
            ));
        }
        if let Some(token) = self
            .core
            .store
            .token(HostKind::Azure, authority)
            .map_err(ForgeError::credentials_unreadable)?
        {
            return Ok(Credential::new(&token, false, CredentialSource::Saved));
        }
        if self.environment_host().as_deref() == Some(authority) {
            return Ok(self.core.environment.get(ENV_TOKEN).and_then(|token| {
                Credential::new(
                    token,
                    false,
                    CredentialSource::Env {
                        name: ENV_TOKEN.into(),
                    },
                )
            }));
        }
        Ok(self.az_token()?.and_then(|token| {
            Credential::new(&token, true, CredentialSource::Cli { tool: "az".into() })
        }))
    }

    pub(super) fn forget(&self, _: &str) {
        *self.az.lock().unwrap() = None;
    }

    pub(super) fn token_saved(&self, authority: &str) -> bool {
        self.core.token_saved(HostKind::Azure, authority)
    }

    pub(super) fn assessed(
        &self,
        authority: &str,
        credential: &Credential,
    ) -> (Option<HostProblem>, Option<String>) {
        self.core
            .assessed(authority, &credential.source, &credential.verification)
    }

    fn whose_credential(&self, authority: &str, credential: &Credential) -> account::Whose {
        let answer = account::ask(
            &self.core.agent,
            &format!("https://{authority}/_apis/connectionData?api-version={VERSION}"),
            &credential.authorization,
            &[("X-TFS-FedAuthRedirect", "Suppress")],
        )?;
        if answer.status == 203 || (300..400).contains(&answer.status) {
            return Err(TokenCheck::Rejected { status: 401 });
        }
        let user = answer.accepted()?["authenticatedUser"].clone();
        if user["id"].as_str().is_none() {
            return Err(TokenCheck::Unreachable { status: None });
        }
        let login = user["properties"]["Account"]["$value"].clone();
        Ok((
            account::account(
                &serde_json::json!({ "login": login, "name": user["providerDisplayName"] }),
                "login",
                "name",
            ),
            Vec::new(),
        ))
    }

    pub(super) fn whose(&self, authority: &str, token: &str) -> account::Whose {
        let credential = Credential::new(token, false, CredentialSource::Saved)
            .ok_or(TokenCheck::Rejected { status: 401 })?;
        self.whose_credential(authority, &credential)
    }

    pub(super) fn identify(&self, authority: &str) {
        if let Ok(Some(credential)) = self.credential(authority) {
            self.core.identify(
                authority,
                &credential.source,
                &credential.verification,
                || self.whose_credential(authority, &credential),
            );
        }
    }

    pub(super) fn environment_host(&self) -> Option<String> {
        self.core.environment.get(ENV_TOKEN)?;
        HostKind::Azure
            .authority(self.core.environment.get(ENV_ORGANIZATION)?)
            .ok()
    }

    pub(super) fn az_program(&self) -> Option<PathBuf> {
        let names: &[&str] = if cfg!(windows) {
            &["az.cmd", "az.exe"]
        } else {
            &["az"]
        };
        find_program(&self.core.environment, names)
    }

    fn az_token(&self) -> Result<Option<String>, ForgeError> {
        if let Some(cached) = self
            .az
            .lock()
            .unwrap()
            .as_ref()
            .filter(|cached| cached.expires > Instant::now())
        {
            return cached.value.clone();
        }
        let token = self.az_program().map(|program| {
            crate::forge::run_cli(
                program,
                &[
                    "account",
                    "get-access-token",
                    "--resource",
                    RESOURCE,
                    "--query",
                    "accessToken",
                    "--output",
                    "tsv",
                ],
                None,
                &self.core.environment,
                &[],
                true,
            )
        });
        let token = match token {
            None => Ok(None),
            Some(Ok(token)) => Ok(Some(token.trim().to_owned()).filter(|t| !t.is_empty())),
            Some(Err(failure))
                if failure.exited
                    && failure
                        .said
                        .contains("Please run 'az login' to setup account.") =>
            {
                Ok(None)
            }
            Some(Err(failure)) => Err(failure.error("az")),
        };
        let ttl = if matches!(token, Ok(Some(_))) {
            300
        } else {
            10
        };
        *self.az.lock().unwrap() = Some(Cached {
            value: token.clone(),
            expires: Instant::now() + Duration::from_secs(ttl),
        });
        token
    }

    pub(super) fn viewer(&self, authority: &str) -> Result<Option<Value>, ForgeError> {
        let Some(credential) = self.credential(authority)? else {
            return Ok(None);
        };
        let slot = format!("{authority} {}", credential.verification);
        if let Some(cached) = self
            .viewers
            .lock()
            .unwrap()
            .get(&slot)
            .filter(|cached| cached.expires > Instant::now())
        {
            return Ok(Some(cached.value.clone()));
        }
        let data: Value = self
            .send(authority, Request::get("/_apis/connectionData", "Viewer"))?
            .json()?;
        let user = data["authenticatedUser"].clone();
        if user["id"].as_str().is_none() {
            return Err(error(
                ForgeErrorKind::Uncertain,
                "Azure DevOps account unreadable",
            ));
        }
        let mut viewers = self.viewers.lock().unwrap();
        viewers.retain(|_, cached| cached.expires > Instant::now());
        viewers.insert(
            slot,
            Cached {
                value: user.clone(),
                expires: Instant::now() + Duration::from_secs(300),
            },
        );
        Ok(Some(user))
    }

    pub(super) fn send(
        &self,
        authority: &str,
        request: Request<'_>,
    ) -> Result<Response, ForgeError> {
        let credential = self.credential(authority)?;
        let separator = if request.path.contains('?') { '&' } else { '?' };
        let url = self.core.api_url(
            authority,
            &format!("{}{separator}api-version={}", request.path, request.version),
        )?;
        let auth = credential.as_ref().map(|c| Auth {
            authorization: &c.authorization,
            verification: &c.verification,
            source: &c.source,
            record_unauthorized: true,
        });
        let content_type = (request.method == "PATCH"
            && request.body.as_ref().is_some_and(Value::is_array))
        .then_some("application/json-patch+json");
        let rest = RestRequest {
            method: request.method,
            path: request.path,
            body: request.body,
            accept: request.accept,
            operation: request.operation,
            write: request.write,
            limit: request.limit,
        };
        self.core.call(
            authority,
            url,
            &rest,
            auth,
            Redirects::SignIn,
            &[("X-TFS-FedAuthRedirect", "Suppress")],
            content_type,
            || self.forget(authority),
            message_field,
        )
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
            .map(|credential| credential.authorization);
        self.core.media(url, authorization.as_deref(), validator)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_token_goes_only_to_the_organization_it_is_for() {
        use super::*;
        use base64::Engine as _;
        let root = std::env::temp_dir().join(format!("tcode-azure-token-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let store = SettingsStore::new(root.clone());
        let read = |api: &Api, authority: &str| {
            api.credential(authority)
                .unwrap()
                .map(|credential| (credential.source, credential.authorization))
        };
        let basic = |token: &str| {
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!(":{token}"))
            )
        };
        let pat = (ENV_TOKEN.to_owned(), "env-secret".to_owned());
        let env = Some((
            CredentialSource::Env {
                name: ENV_TOKEN.into(),
            },
            basic("env-secret"),
        ));
        let unnamed = Api::new(store.clone(), [pat.clone()]);
        assert_eq!(read(&unnamed, "dev.azure.com/fabrikam"), None);
        let named = Api::new(
            store.clone(),
            [
                pat,
                (
                    ENV_ORGANIZATION.to_owned(),
                    "https://dev.azure.com/Fabrikam/".to_owned(),
                ),
            ],
        );
        assert_eq!(read(&named, "dev.azure.com/fabrikam"), env);
        assert_eq!(read(&named, "dev.azure.com/contoso"), None);
        store
            .set_token(
                HostKind::Azure,
                "dev.azure.com/contoso",
                Some("contoso-secret"),
            )
            .unwrap();
        assert_eq!(
            read(&named, "dev.azure.com/contoso"),
            Some((CredentialSource::Saved, basic("contoso-secret")))
        );
        assert_eq!(read(&named, "dev.azure.com/fabrikam"), env);
        assert_eq!(read(&named, "dev.azure.com/tailspin"), None);
        store
            .set_token(
                HostKind::Azure,
                "dev.azure.com/tailspin",
                Some("tailspin\u{200b}secret"),
            )
            .unwrap();
        assert_eq!(
            read(&named, "dev.azure.com/tailspin"),
            Some((CredentialSource::Saved, basic("tailspin\u{200b}secret")))
        );
        for elsewhere in [
            "dev.azure.com:x@evil.test",
            "evil.test",
            "dev.azure.com/Contoso",
        ] {
            assert_eq!(
                named
                    .credential(elsewhere)
                    .map(|_| ())
                    .map_err(|error| error.kind),
                Err(ForgeErrorKind::InvalidInput),
                "{elsewhere}"
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
