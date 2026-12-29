mod antigravity;
mod claude;
mod codex;
mod grok;
mod opencode;
mod pi;
mod price_cache;
mod pricing;
mod report;

use std::collections::HashSet;
use std::fs;
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use agent::{LaunchEnv, ProviderKind};
use serde::{Deserialize, Serialize};
use tcode_core::usage::UsageTokens;
use tcode_protocol::{UsageScan, UsageSourceStatus, UsageUnavailable};

use crate::import::{is_read_rollout, open_rollout, parse_timestamp_ms as timestamp_ms};
use crate::store::SessionStore;
pub use price_cache::{PriceCache, UsagePrices};
pub use report::UsageWindow;

#[derive(Default, Debug, Clone, PartialEq)]
pub(crate) struct UsageRecord {
    pub timestamp_ms: u64,
    pub dedupe_key: String,
    pub session_id: Option<String>,
    pub cwd: Option<PathBuf>,
    pub model: Option<String>,
    pub model_provider: Option<String>,
    pub speed: Option<String>,
    pub model_calls: Option<u64>,
    pub reported_cost_usd: Option<f64>,
    pub tokens: UsageTokens,
}

#[derive(Serialize, Deserialize, PartialEq)]
pub(crate) struct FileStamp {
    file: (u64, SystemTime),
    companion: Option<(u64, SystemTime)>,
}

impl FileStamp {
    fn read(path: &Path) -> io::Result<Self> {
        let stamp = |file: &Path| -> io::Result<_> {
            let metadata = fs::metadata(file)?;
            Ok((metadata.len(), metadata.modified()?))
        };
        let companion = if path.extension().is_some_and(|ext| ext == "db") {
            Some(path.with_extension("db-wal"))
        } else if path.ends_with("updates.jsonl") {
            Some(path.with_file_name("summary.json"))
        } else {
            None
        };
        Ok(Self {
            file: stamp(path)?,
            companion: match companion.as_deref().map(stamp).transpose() {
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                result => result?,
            },
        })
    }
}

fn lines(path: &Path, mut visit: impl FnMut(&[u8])) -> io::Result<()> {
    let mut reader = open_rollout(path)?;
    let mut buffer = Vec::new();
    while reader.read_until(b'\n', &mut buffer)? != 0 {
        visit(&buffer);
        buffer.clear();
    }
    Ok(())
}

fn open_database(path: &Path) -> io::Result<rusqlite::Connection> {
    use rusqlite::OpenFlags;
    let mut url = url::Url::from_file_path(path).map_err(|_| io::ErrorKind::InvalidInput)?;
    if !path.with_extension("db-wal").try_exists()? {
        url.set_query(Some("immutable=1"));
    }
    rusqlite::Connection::open_with_flags(
        url.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(io::Error::other)
}

pub fn scan(
    store: &SessionStore,
    mut state: UsageScan,
    env: impl Fn(ProviderKind, &str) -> io::Result<LaunchEnv> + Send,
    mut changed: impl FnMut(UsageScan) + Send,
) -> UsageScan {
    crate::disk_usage::background("usage", move || {
        let mut seen = HashSet::new();
        for i in 0..state.sources.len() {
            let source = &mut state.sources[i];
            if source.status != UsageSourceStatus::Scanning {
                continue;
            }
            let provider = source.provider;
            let Some(profile) = source.profile_id.as_deref() else {
                continue;
            };
            let result = env(provider, profile)
                .map_err(|_| UsageUnavailable::Unreadable)
                .and_then(|env| scan_account(store, provider, profile, &env, &mut seen));
            source.status = match result {
                Ok(()) => UsageSourceStatus::Ready,
                Err(reason) => UsageSourceStatus::Unavailable(reason),
            };
            if state.sources[i + 1..]
                .iter()
                .any(|s| s.status == UsageSourceStatus::Scanning)
            {
                changed(state.clone());
            }
        }
        state.completed_at = Some(tcode_core::project::now_secs());
        state
    })
}

fn scan_account(
    store: &SessionStore,
    provider: ProviderKind,
    profile: &str,
    env: &LaunchEnv,
    seen: &mut HashSet<(ProviderKind, PathBuf)>,
) -> Result<(), UsageUnavailable> {
    use ProviderKind::*;
    use UsageUnavailable::*;
    let home = if provider == Pi {
        agent::pi::session_dir(env)
    } else {
        crate::disk_usage::state_dirs(provider, env)
            .into_iter()
            .next()
    }
    .ok_or(NoLogLocation)?;
    let home = fs::canonicalize(home).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => NoLogs,
        _ => Unreadable,
    })?;
    if !seen.insert((provider, home.clone())) {
        return Err(SharedDirectory);
    }
    let mut files = Vec::new();
    let mut failed = false;
    let mut walk = |dir: PathBuf, recursive: bool, matches: fn(&Path) -> bool| {
        if !dir.try_exists().unwrap_or(true) {
            return;
        }
        let entries = ignore::WalkBuilder::new(dir)
            .standard_filters(false)
            .max_depth((!recursive).then_some(1))
            .build();
        for entry in entries {
            match entry {
                Ok(e) if e.file_type().is_some_and(|ty| ty.is_file()) && matches(e.path()) => {
                    files.push(e.into_path())
                }
                Ok(_) => {}
                Err(_) => failed = true,
            }
        }
    };
    let jsonl = |path: &Path| path.extension().is_some_and(|ext| ext == "jsonl");
    let read: fn(&Path) -> io::Result<Vec<UsageRecord>> = match provider {
        ClaudeCode => {
            walk(home.join("projects"), true, jsonl);
            claude::read
        }
        Codex => {
            for root in ["sessions", "archived_sessions"] {
                walk(home.join(root), true, is_read_rollout);
            }
            codex::read
        }
        Pi => {
            walk(home, true, jsonl);
            pi::read
        }
        OpenCode => {
            walk(home.clone(), false, |path| {
                path.extension().is_some_and(|ext| ext == "db")
                    && path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|name| name == "opencode" || name.starts_with("opencode-"))
            });
            walk(home.join("storage/message"), true, |path| {
                path.extension().is_some_and(|ext| ext == "json")
            });
            opencode::read
        }
        Grok => {
            walk(home.join("sessions"), true, |p| {
                p.ends_with("updates.jsonl")
            });
            grok::read
        }
        Antigravity => {
            walk(home.join("conversations"), true, |p| {
                p.extension().is_some_and(|ext| ext == "db")
            });
            antigravity::read
        }
        Cursor => return Err(AccountApiOnly),
        Acp => return Err(NoLogLocation),
    };
    if files.is_empty() {
        return Err(if failed { Unreadable } else { NoLogs });
    }
    files.sort_unstable();
    if provider == Codex {
        files.reverse();
    }
    let stamps = store.usage_files(provider).map_err(|_| Storage)?;
    for path in files {
        let Ok(stamp) = FileStamp::read(&path) else {
            failed = true;
            continue;
        };
        if stamps.get(&path) == Some(&stamp) {
            continue;
        }
        let Ok(mut records) = read(&path) else {
            failed = true;
            continue;
        };
        records.retain(|r| {
            r.tokens.total() > 0
                || r.tokens.reasoning > Some(0)
                || r.tokens.cache_write_1h > Some(0)
                || r.reported_cost_usd > Some(0.0)
                || (provider == Grok && r.reported_cost_usd == Some(0.0))
        });
        store
            .save_usage(provider, profile, &path, &stamp, &records)
            .map_err(|error| {
                log::warn!("could not persist usage: {error}");
                Storage
            })?;
    }
    if failed { Err(Unreadable) } else { Ok(()) }
}
