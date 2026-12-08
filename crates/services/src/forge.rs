pub(crate) mod account;
pub(crate) mod anchors;
pub(crate) mod checkout;
pub use checkout::Checkout;
pub(crate) mod http;
pub(crate) mod rate_limit;
pub(crate) mod rest;
mod viewed;

use crate::settings::SettingsStore;
use agent::FileChangeKind;
pub(crate) use http::{CliFailure, Step, answered, in_order, media, run_cli, same_origin};
pub(crate) use rate_limit::RateLimits;
use std::{
    collections::{BTreeMap, HashMap},
    hash::Hash,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tcode_core::{
    pull_request::{
        HostKind, HostTerms, PullRequestKey, PullRequestMergeMethod, PullRequestReviewDraftComment,
        PullRequestSnapshot, PullRequestStackState, StackRebaseStep,
    },
    pull_request_watch::{PullRequestRemark, PullRequestWatchRead},
    session::ReviewSide,
    settings::{HostProblem, HostSettings, HostStatus, TokenCheck},
};
use tcode_protocol::{
    PullRequestAction, PullRequestActionResult as Outcome, PullRequestCapabilities,
    PullRequestFile, PullRequestPatch, PullRequestRead, PullRequestReadResponse,
    PullRequestRejection as Rejection, PullRequestReviewVerdict, PullRequestStackHead,
};
pub(crate) use viewed::{ViewedMarks, revisions};

pub fn connect(
    store: SettingsStore,
    environment: impl IntoIterator<Item = (String, String)>,
) -> Arc<dyn Forge> {
    let environment: Vec<_> = environment.into_iter().collect();
    let github = crate::github::GitHub::new(crate::github::GitHubApi::host(
        crate::github::Credentials::new(store.clone(), environment.clone()),
    ));
    let viewed = Arc::new(ViewedMarks::new(store.data_file("viewed-marks.json")));
    let forgejo = crate::forgejo::Forgejo::new(store.clone(), environment.clone(), viewed.clone());
    let gitlab = crate::gitlab::GitLab::new(store.clone(), environment.clone(), viewed.clone());
    let bitbucket =
        crate::bitbucket::Bitbucket::new(store.clone(), environment.clone(), viewed.clone());
    let azure = crate::azure::Azure::new(store.clone(), environment, viewed);
    Hosts::new(store, github, forgejo, gitlab, bitbucket, azure)
}

pub trait Forge: Send + Sync {
    fn terms(&self, key: &PullRequestKey) -> &'static HostTerms;
    fn capabilities(&self, key: &PullRequestKey) -> PullRequestCapabilities;

    fn configure(&self, _hosts: BTreeMap<String, HostSettings>) {}
    fn credential_status(&self) -> BTreeMap<String, HostStatus> {
        BTreeMap::new()
    }
    fn forget_credential(&self, _host: &str) {}
    fn check_token(&self, _host: &str, _token: &str, _email: Option<&str>) -> TokenCheck {
        TokenCheck::Unreachable { status: None }
    }
    fn identify(&self, _host: &str) {}

    fn pull_request_url(&self, _url: &str) -> Option<(PullRequestKey, String)> {
        None
    }
    fn checkout_repository(&self, _checkout: &Checkout<'_>) -> Option<Repository> {
        None
    }
    fn repository(&self, _name: &str, _host: &str) -> Option<Repository> {
        None
    }
    fn url(&self, _key: &PullRequestKey) -> Option<String> {
        None
    }
    fn file_url(&self, _key: &PullRequestKey, _revision: &str, _path: &str) -> Option<String> {
        None
    }
    fn summary(&self, key: &PullRequestKey) -> Result<Summary, ForgeError>;
    fn stack(&self, _key: &PullRequestKey) -> Result<PullRequestStackState, ForgeError> {
        Ok(PullRequestStackState::None)
    }

    fn read(
        &self,
        key: &PullRequestKey,
        read: PullRequestRead,
    ) -> Result<(PullRequestReadResponse, SystemTime), ForgeError>;
    fn invalidate(&self, _key: &PullRequestKey) {}
    fn account(&self, key: &PullRequestKey) -> Result<String, ForgeError>;
    fn set_viewed(
        &self,
        key: &PullRequestKey,
        paths: &[String],
        viewed: bool,
    ) -> Result<(), ForgeError>;

    fn act(&self, key: &PullRequestKey, action: &PullRequestAction) -> Outcome;
    fn submit_review(
        &self,
        key: &PullRequestKey,
        verdict: PullRequestReviewVerdict,
        head: &str,
        body: &str,
        comments: &[PullRequestReviewDraftComment],
    ) -> Outcome;
    fn commentable(
        &self,
        key: &PullRequestKey,
        head: &str,
        path: &str,
        side: ReviewSide,
        lines: (u32, u32),
    ) -> Result<Anchoring, ForgeError>;
    fn reanchor(
        &self,
        key: &PullRequestKey,
        comments: &[PullRequestReviewDraftComment],
    ) -> Result<(String, Vec<Moved>), ForgeError>;

    fn merge_stack(
        &self,
        _key: &PullRequestKey,
        _stack: u64,
        _heads: &[PullRequestStackHead],
        _method: PullRequestMergeMethod,
    ) -> MergeSubmission {
        MergeSubmission::Done(Outcome::Rejected(Rejection::Invalid))
    }
    fn merge_status(
        &self,
        _key: &PullRequestKey,
        _id: &str,
    ) -> Result<Option<Outcome>, ForgeError> {
        Err(ForgeError {
            kind: ForgeErrorKind::NotFound,
            description: "no native stacks on this host".into(),
        })
    }
    fn plan_stack_rebase(
        &self,
        _key: &PullRequestKey,
        _stack: u64,
        _heads: &[PullRequestStackHead],
    ) -> Result<StackRebase, Rejection> {
        Err(Rejection::Invalid)
    }

    fn fingerprints(
        &self,
        keys: &[PullRequestKey],
    ) -> Vec<Result<Option<Fingerprint>, ForgeError>> {
        keys.iter().map(|_| Ok(None)).collect()
    }
    fn watch_detail(&self, key: &PullRequestKey) -> Result<PullRequestWatchRead, ForgeError>;
    fn activity(
        &self,
        key: &PullRequestKey,
        tails: &mut Tails,
    ) -> Result<Option<Vec<PullRequestRemark>>, ForgeError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeError {
    pub kind: ForgeErrorKind,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeErrorKind {
    HostDisabled,
    NoCredential,
    Unauthorized,
    Paused { retry_at: SystemTime },
    RateLimited { retry_at: SystemTime },
    NotFound,
    Refused { messages: Vec<String> },
    Uncertain,
    Deadline,
    TooLarge,
    UnknownKind,
    InvalidInput,
    UnsupportedMedia,
    CredentialsUnreadable,
    CliFailed { tool: String },
}

impl std::fmt::Display for ForgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.description)
    }
}
impl std::error::Error for ForgeError {}

impl ForgeError {
    pub(crate) fn cli_problem(&self) -> Option<HostProblem> {
        match &self.kind {
            ForgeErrorKind::CliFailed { tool } => Some(HostProblem::CliFailed {
                tool: tool.clone(),
                error: self.description.clone(),
            }),
            _ => None,
        }
    }

    pub(crate) fn credentials_unreadable(error: std::io::Error) -> Self {
        Self {
            kind: ForgeErrorKind::CredentialsUnreadable,
            description: error.to_string(),
        }
    }

    pub fn retry_at(&self) -> Option<SystemTime> {
        match self.kind {
            ForgeErrorKind::Paused { retry_at } | ForgeErrorKind::RateLimited { retry_at } => {
                Some(retry_at)
            }
            _ => None,
        }
    }

    pub fn rejection(self) -> Rejection {
        match self.kind {
            ForgeErrorKind::HostDisabled => Rejection::HostDisabled,
            ForgeErrorKind::NoCredential | ForgeErrorKind::Unauthorized => Rejection::NoCredential,
            ForgeErrorKind::Paused { retry_at } | ForgeErrorKind::RateLimited { retry_at } => {
                Rejection::RateLimited {
                    retry_at: retry_at
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs(),
                }
            }
            ForgeErrorKind::NotFound => Rejection::NotFound,
            ForgeErrorKind::Refused { messages } => Rejection::Refused { messages },
            ForgeErrorKind::InvalidInput => Rejection::Invalid,
            _ => Rejection::Failed,
        }
    }
}

pub(crate) fn unparsed(body: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(body);
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    vec![match text.char_indices().nth(1000) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_owned(),
    }]
}

pub(crate) type Held<K, T> = Mutex<HashMap<K, (Instant, T)>>;

pub(crate) fn held<K: Eq + Hash, T: Clone>(
    held: &Held<K, T>,
    slot: K,
    ttl: Duration,
    keep: Duration,
    read: impl FnOnce() -> Result<T, ForgeError>,
) -> Result<(T, SystemTime), ForgeError> {
    if let Some((at, answer)) = held.lock().unwrap().get(&slot)
        && at.elapsed() < ttl
    {
        return Ok((answer.clone(), SystemTime::now() + (ttl - at.elapsed())));
    }
    let answer = read()?;
    let mut held = held.lock().unwrap();
    held.retain(|_, (at, _)| at.elapsed() < keep);
    held.insert(slot, (Instant::now(), answer.clone()));
    Ok((answer, SystemTime::now() + ttl))
}

pub(crate) fn percent_encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

pub(crate) fn url_path(path: &str) -> String {
    path.split('/')
        .map(percent_encode)
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn diff_files(diff: &str) -> Option<Vec<PullRequestFile>> {
    let read = agent::file_changes_from_unified_diff(diff);
    if !read.unread.is_empty() {
        return None;
    }
    read.changes
        .into_iter()
        .map(|change| {
            let section = change.diff.unwrap_or_default();
            let mut previous_path = None;
            let mut binary = false;
            let mut hunks_at = None;
            let mut offset = 0;
            for raw in section.split_inclusive('\n') {
                if raw.starts_with("@@") {
                    hunks_at = Some(offset);
                    break;
                }
                offset += raw.len();
                let line = raw.trim_end_matches('\n');
                if let Some(path) = line.strip_prefix("rename from ") {
                    previous_path = Some(path.to_owned());
                }
                binary |= line.starts_with("Binary files ") || line == "GIT binary patch";
            }
            let hunks = hunks_at.map_or("", |at| &section[at..]);
            let count = |sign: char| {
                (!binary).then(|| {
                    hunks
                        .lines()
                        .filter(|line| line.starts_with(sign) && !line.starts_with("@@"))
                        .count() as u64
                })
            };
            Some(PullRequestFile {
                previous_path: previous_path.filter(|_| change.kind == FileChangeKind::Rename),
                path: change.path,
                kind: change.kind,
                additions: count('+'),
                deletions: count('-'),
                patch: if binary {
                    PullRequestPatch::Binary
                } else {
                    PullRequestPatch::Hunks(hunks.to_owned())
                },
                url: None,
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub host: String,
    pub locator: String,
}
impl Repository {
    pub fn key(&self, number: u64) -> PullRequestKey {
        PullRequestKey::new(&self.host, &self.locator, number)
    }
}

#[derive(Debug, Clone)]
pub struct Summary {
    pub snapshot: PullRequestSnapshot,
    pub stack_number: Option<Option<u64>>,
}

pub type Moved = (u64, Option<String>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchoring {
    InDiff,
    OutsideDiff,
    Moved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeSubmission {
    Done(Outcome),
    Following {
        id: String,
        adopted: bool,
        layers: Vec<u64>,
    },
}

pub struct StackRebase {
    pub layers: Vec<(u64, String)>,
    run: Run,
}
type Run = Box<dyn FnOnce(&RebaseStop, &mut dyn FnMut(usize, StackRebaseStep)) -> Outcome + Send>;
pub use crate::github::stack_rebase::Stop as RebaseStop;
impl StackRebase {
    pub fn new(
        layers: Vec<(u64, String)>,
        run: impl FnOnce(&RebaseStop, &mut dyn FnMut(usize, StackRebaseStep)) -> Outcome
        + Send
        + 'static,
    ) -> Self {
        Self {
            layers,
            run: Box::new(run),
        }
    }

    pub fn run(
        self,
        stop: &RebaseStop,
        mut progress: impl FnMut(usize, StackRebaseStep),
    ) -> Outcome {
        (self.run)(stop, &mut progress)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub status: String,
    pub remarks: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tail {
    pub(crate) count: u64,
    pub(crate) comments: Vec<PullRequestRemark>,
}
pub type Tails = HashMap<String, Tail>;

fn offered(capabilities: &PullRequestCapabilities, action: &PullRequestAction) -> bool {
    match action {
        PullRequestAction::ReplyToThread { .. } => capabilities.reply,
        PullRequestAction::ResolveThread { .. } => capabilities.resolve,
        PullRequestAction::React { .. } => capabilities.reactions,
        PullRequestAction::SetLabels { .. } => capabilities.labels,
        PullRequestAction::ReadyForReview | PullRequestAction::ConvertToDraft => capabilities.draft,
        PullRequestAction::Reopen => capabilities.reopen,
        PullRequestAction::Revert => capabilities.revert,
        PullRequestAction::UpdateBranch { rebase, .. } => {
            capabilities.update_branch && (*rebase || capabilities.update_merge)
        }
        PullRequestAction::DisableAutoMerge | PullRequestAction::Merge { auto: true, .. } => {
            capabilities.auto_merge
        }
        _ => true,
    }
}

struct Unknown;

impl Unknown {
    fn error(host: &str) -> ForgeError {
        ForgeError {
            kind: ForgeErrorKind::UnknownKind,
            description: format!(
                "Tcode does not know what kind of host {host} is; choose its kind in Source Control settings."
            ),
        }
    }
}

impl Forge for Unknown {
    fn terms(&self, _: &PullRequestKey) -> &'static HostTerms {
        &tcode_core::pull_request::UNKNOWN
    }
    fn capabilities(&self, _: &PullRequestKey) -> PullRequestCapabilities {
        PullRequestCapabilities::NONE
    }
    fn summary(&self, key: &PullRequestKey) -> Result<Summary, ForgeError> {
        Err(Self::error(&key.host))
    }
    fn stack(&self, key: &PullRequestKey) -> Result<PullRequestStackState, ForgeError> {
        Err(Self::error(&key.host))
    }
    fn read(
        &self,
        key: &PullRequestKey,
        _: PullRequestRead,
    ) -> Result<(PullRequestReadResponse, SystemTime), ForgeError> {
        Err(Self::error(&key.host))
    }
    fn account(&self, key: &PullRequestKey) -> Result<String, ForgeError> {
        Err(Self::error(&key.host))
    }
    fn set_viewed(&self, key: &PullRequestKey, _: &[String], _: bool) -> Result<(), ForgeError> {
        Err(Self::error(&key.host))
    }
    fn act(&self, key: &PullRequestKey, _: &PullRequestAction) -> Outcome {
        Outcome::Rejected(Self::error(&key.host).rejection())
    }
    fn submit_review(
        &self,
        key: &PullRequestKey,
        _: PullRequestReviewVerdict,
        _: &str,
        _: &str,
        _: &[PullRequestReviewDraftComment],
    ) -> Outcome {
        Outcome::Rejected(Self::error(&key.host).rejection())
    }
    fn commentable(
        &self,
        key: &PullRequestKey,
        _: &str,
        _: &str,
        _: ReviewSide,
        _: (u32, u32),
    ) -> Result<Anchoring, ForgeError> {
        Err(Self::error(&key.host))
    }
    fn reanchor(
        &self,
        key: &PullRequestKey,
        _: &[PullRequestReviewDraftComment],
    ) -> Result<(String, Vec<Moved>), ForgeError> {
        Err(Self::error(&key.host))
    }
    fn watch_detail(&self, key: &PullRequestKey) -> Result<PullRequestWatchRead, ForgeError> {
        Err(Self::error(&key.host))
    }
    fn activity(
        &self,
        key: &PullRequestKey,
        _: &mut Tails,
    ) -> Result<Option<Vec<PullRequestRemark>>, ForgeError> {
        Err(Self::error(&key.host))
    }
}

macro_rules! delegate_by_key {
    ($(fn $name:ident(&self, $key:ident: &PullRequestKey $(, $arg:ident: $ty:ty)*) -> $ret:ty;)*) => {
        $(
            fn $name(&self, $key: &PullRequestKey $(, $arg: $ty)*) -> $ret {
                self.host(&$key.host).$name($key $(, $arg)*)
            }
        )*
    };
}

struct Hosts {
    store: SettingsStore,
    github: Arc<dyn Forge>,
    forgejo: Arc<dyn Forge>,
    gitlab: Arc<dyn Forge>,
    bitbucket: Arc<dyn Forge>,
    azure: Arc<dyn Forge>,
    kinds: RwLock<BTreeMap<String, HostKind>>,
}

impl Hosts {
    fn new(
        store: SettingsStore,
        github: Arc<dyn Forge>,
        forgejo: Arc<dyn Forge>,
        gitlab: Arc<dyn Forge>,
        bitbucket: Arc<dyn Forge>,
        azure: Arc<dyn Forge>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            github,
            forgejo,
            gitlab,
            bitbucket,
            azure,
            kinds: RwLock::default(),
        })
    }

    fn all(&self) -> [&dyn Forge; 5] {
        [
            self.github.as_ref(),
            self.forgejo.as_ref(),
            self.gitlab.as_ref(),
            self.bitbucket.as_ref(),
            self.azure.as_ref(),
        ]
    }

    fn kind(&self, host: &str) -> Option<HostKind> {
        HostKind::of(self.kinds.read().unwrap().get(host).copied(), host)
    }

    fn of(&self, kind: HostKind) -> &dyn Forge {
        match kind {
            HostKind::Github => self.github.as_ref(),
            HostKind::Forgejo | HostKind::Gitea => self.forgejo.as_ref(),
            HostKind::Gitlab => self.gitlab.as_ref(),
            HostKind::Bitbucket => self.bitbucket.as_ref(),
            HostKind::Azure => self.azure.as_ref(),
        }
    }

    fn host(&self, host: &str) -> &dyn Forge {
        match self.kind(host) {
            Some(kind) => self.of(kind),
            None => &Unknown,
        }
    }

    fn serves(&self, forge: &dyn Forge, host: &str) -> bool {
        self.kind(host)
            .is_some_and(|kind| std::ptr::addr_eq(self.of(kind), forge))
    }
}

impl Forge for Hosts {
    delegate_by_key! {
        fn terms(&self, key: &PullRequestKey) -> &'static HostTerms;
        fn capabilities(&self, key: &PullRequestKey) -> PullRequestCapabilities;
        fn url(&self, key: &PullRequestKey) -> Option<String>;
        fn file_url(&self, key: &PullRequestKey, revision: &str, path: &str) -> Option<String>;
        fn summary(&self, key: &PullRequestKey) -> Result<Summary, ForgeError>;
        fn stack(&self, key: &PullRequestKey) -> Result<PullRequestStackState, ForgeError>;
        fn invalidate(&self, key: &PullRequestKey) -> ();
        fn account(&self, key: &PullRequestKey) -> Result<String, ForgeError>;
        fn set_viewed(&self, key: &PullRequestKey, paths: &[String], viewed: bool) -> Result<(), ForgeError>;
        fn commentable(&self, key: &PullRequestKey, head: &str, path: &str, side: ReviewSide, lines: (u32, u32)) -> Result<Anchoring, ForgeError>;
        fn reanchor(&self, key: &PullRequestKey, comments: &[PullRequestReviewDraftComment]) -> Result<(String, Vec<Moved>), ForgeError>;
        fn merge_stack(&self, key: &PullRequestKey, stack: u64, heads: &[PullRequestStackHead], method: PullRequestMergeMethod) -> MergeSubmission;
        fn merge_status(&self, key: &PullRequestKey, id: &str) -> Result<Option<Outcome>, ForgeError>;
        fn plan_stack_rebase(&self, key: &PullRequestKey, stack: u64, heads: &[PullRequestStackHead]) -> Result<StackRebase, Rejection>;
        fn watch_detail(&self, key: &PullRequestKey) -> Result<PullRequestWatchRead, ForgeError>;
        fn activity(&self, key: &PullRequestKey, tails: &mut Tails) -> Result<Option<Vec<PullRequestRemark>>, ForgeError>;
    }

    fn configure(&self, hosts: BTreeMap<String, HostSettings>) {
        {
            let mut kinds = self.kinds.write().unwrap();
            kinds.retain(|host, _| !hosts.contains_key(host));
            kinds.extend(
                hosts
                    .iter()
                    .map(|(host, choice)| (host.clone(), choice.kind)),
            );
        }
        self.github.configure(hosts.clone());
        self.forgejo.configure(hosts.clone());
        self.gitlab.configure(hosts.clone());
        self.bitbucket.configure(hosts.clone());
        self.azure.configure(hosts);
    }

    fn credential_status(&self) -> BTreeMap<String, HostStatus> {
        let mut status = self.forgejo.credential_status();
        for (forge, kind) in [
            (&self.gitlab, HostKind::Gitlab),
            (&self.bitbucket, HostKind::Bitbucket),
            (&self.azure, HostKind::Azure),
        ] {
            for (host, entry) in forge.credential_status() {
                if !status.contains_key(&host) || self.kind(&host) == Some(kind) {
                    status.insert(host, entry);
                }
            }
        }
        for (host, github) in self.github.credential_status() {
            if matches!(self.kind(&host), None | Some(HostKind::Github)) {
                status.insert(host, github);
            }
        }
        if let Some(error) = self.store.secrets_unreadable() {
            for found in status.values_mut() {
                found.problem = Some(HostProblem::CredentialsUnreadable {
                    error: error.clone(),
                });
            }
        }
        let mut kinds = self.kinds.write().unwrap();
        for (host, found) in &status {
            kinds.entry(host.clone()).or_insert(found.kind);
        }
        status
    }

    fn forget_credential(&self, host: &str) {
        self.host(host).forget_credential(host);
    }

    fn check_token(&self, host: &str, token: &str, email: Option<&str>) -> TokenCheck {
        self.host(host).check_token(host, token, email)
    }

    fn identify(&self, host: &str) {
        self.host(host).identify(host);
    }

    fn pull_request_url(&self, url: &str) -> Option<(PullRequestKey, String)> {
        self.all().into_iter().find_map(|forge| {
            forge
                .pull_request_url(url)
                .filter(|(key, _)| self.serves(forge, &key.host))
        })
    }

    fn checkout_repository(&self, checkout: &Checkout<'_>) -> Option<Repository> {
        self.all().into_iter().find_map(|forge| {
            forge
                .checkout_repository(checkout)
                .filter(|repository| self.serves(forge, &repository.host))
        })
    }

    fn repository(&self, name: &str, host: &str) -> Option<Repository> {
        self.host(host.trim()).repository(name, host)
    }

    fn read(
        &self,
        key: &PullRequestKey,
        read: PullRequestRead,
    ) -> Result<(PullRequestReadResponse, SystemTime), ForgeError> {
        let host = self.host(&key.host);
        let (mut response, expires_at) = host.read(key, read)?;
        if let PullRequestReadResponse::Files(files) = &mut response {
            for file in &mut files.files {
                let revision = if file.kind == agent::FileChangeKind::Delete {
                    &files.base
                } else {
                    &files.head
                };
                file.url = host.file_url(key, revision, &file.path);
            }
        }
        Ok((response, expires_at))
    }

    fn act(&self, key: &PullRequestKey, action: &PullRequestAction) -> Outcome {
        let host = self.host(&key.host);
        if !offered(&host.capabilities(key), action) {
            return Outcome::Rejected(Rejection::Unsupported);
        }
        host.act(key, action)
    }

    fn submit_review(
        &self,
        key: &PullRequestKey,
        verdict: PullRequestReviewVerdict,
        head: &str,
        body: &str,
        comments: &[PullRequestReviewDraftComment],
    ) -> Outcome {
        let host = self.host(&key.host);
        if verdict == PullRequestReviewVerdict::RequestChanges
            && !host.capabilities(key).request_changes
        {
            return Outcome::Rejected(Rejection::Unsupported);
        }
        host.submit_review(key, verdict, head, body, comments)
    }

    fn fingerprints(
        &self,
        keys: &[PullRequestKey],
    ) -> Vec<Result<Option<Fingerprint>, ForgeError>> {
        let mut answers: Vec<_> = keys.iter().map(|_| Ok(None)).collect();
        for forge in self.all() {
            let (indices, own): (Vec<_>, Vec<_>) = keys
                .iter()
                .enumerate()
                .filter(|(_, key)| self.serves(forge, &key.host))
                .map(|(index, key)| (index, key.clone()))
                .unzip();
            if own.is_empty() {
                continue;
            }
            for (index, answer) in indices.into_iter().zip(forge.fingerprints(&own)) {
                answers[index] = answer;
            }
        }
        answers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkout_routing_follows_git_init_and_remote_changes() {
        let root = std::env::temp_dir().join(format!("tcode-checkout-{}", uuid::Uuid::new_v4()));
        let cwd = root.join("checkout");
        std::fs::create_dir_all(&cwd).unwrap();
        let forge = connect(SettingsStore::new(root.clone()), []);
        let git = |args: &[&str]| crate::git::run_git(&cwd, args).unwrap();
        let repository = || forge.checkout_repository(&Checkout::new(&cwd));
        assert!(repository().is_none());
        git(&["init", "-b", "main"]);
        assert!(repository().is_none());
        git(&["remote", "add", "origin", "https://github.com/team/app.git"]);
        for (url, host, name) in [
            ("https://github.com/team/app.git", "github.com", "team/app"),
            (
                "https://codeberg.org/team/app.git",
                "codeberg.org",
                "team/app",
            ),
            ("https://gitlab.com/team/app.git", "gitlab.com", "team/app"),
            (
                "https://bitbucket.org/team/app.git",
                "bitbucket.org",
                "team/app",
            ),
            (
                "https://dev.azure.com/team/project/_git/app",
                "dev.azure.com/team",
                "project/app",
            ),
        ] {
            git(&["remote", "set-url", "origin", url]);
            assert_eq!(
                repository().map(|repository| repository.key(1)),
                Some(PullRequestKey::new(host, name, 1)),
                "{url}"
            );
        }
        git(&["remote", "remove", "origin"]);
        assert!(repository().is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn each_host_goes_to_its_kinds_implementation() {
        let root = std::env::temp_dir().join(format!("tcode-hosts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let forge = connect(SettingsStore::new(root.clone()), []);
        forge.configure(BTreeMap::from([
            (
                "gitea.acme.test".to_owned(),
                HostSettings::new(HostKind::Github),
            ),
            (
                "gitlab.acme.test".to_owned(),
                HostSettings::new(HostKind::Forgejo),
            ),
            (
                "code.acme.test:8443".to_owned(),
                HostSettings::new(HostKind::Gitlab),
            ),
        ]));
        let name = |host: &str| forge.terms(&PullRequestKey::new(host, "a/b", 1)).name;
        assert_eq!(name("gitea.acme.test"), "GitHub");
        assert_eq!(name("codeberg.org"), "Forgejo");
        assert_eq!(name("gitea.com"), "Gitea");
        assert_eq!(name("git.example.com"), "");
        assert_eq!(name("gitlab.com"), "GitLab");
        assert_eq!(name("gitlab.example.com"), "GitLab");
        assert_eq!(name("gitlab.acme.test"), "Forgejo");
        assert_eq!(name("code.acme.test:8443"), "GitLab");
        assert_eq!(name("bitbucket.org"), "Bitbucket");
        assert_eq!(name("bitbucket.acme.test"), "");
        assert_eq!(name("dev.azure.com/fabrikam"), "Azure DevOps");
        for url in [
            "https://dev.azure.com/Fabrikam/Web/_git/Web/pullrequest/7",
            "https://fabrikam.visualstudio.com/Web/_git/Web/pullrequest/7",
        ] {
            assert_eq!(
                forge.pull_request_url(url).map(|(key, _)| key),
                Some(PullRequestKey::new("dev.azure.com/fabrikam", "web/web", 7)),
                "{url}"
            );
        }
        assert_eq!(
            forge
                .pull_request_url("https://bitbucket.org/team/web/pull-requests/8/diff")
                .map(|(key, _)| key),
            Some(PullRequestKey::new("bitbucket.org", "team/web", 8))
        );
        assert_eq!(
            forge
                .pull_request_url("https://code.acme.test:8443/team/apps/web/-/merge_requests/5")
                .map(|(key, _)| key),
            Some(PullRequestKey::new(
                "code.acme.test:8443",
                "team/apps/web",
                5
            ))
        );
        assert_eq!(
            forge.pull_request_url("https://gitlab.acme.test/team/web/-/merge_requests/5"),
            None
        );
        assert_eq!(
            forge
                .pull_request_url("https://codeberg.org/a/b/pulls/2")
                .map(|(key, _)| key),
            Some(PullRequestKey::new("codeberg.org", "a/b", 2))
        );
        for url in [
            "https://git.example.com/a/b/pull/3",
            "https://git.example.com/a/b/pulls/3",
        ] {
            assert_eq!(forge.pull_request_url(url), None);
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
