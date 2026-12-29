use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tcode_core::project::now_secs;
use tcode_protocol::UsagePricing;

use super::pricing::Table;
use crate::fs_tree::{read_json, write_json_atomic};

const URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";

#[derive(Serialize, Deserialize)]
struct Saved {
    fetched_at: u64,
    document: Value,
}

#[derive(Clone, Default)]
pub struct UsagePrices {
    pub(super) table: Arc<Table>,
    pub(super) status: UsagePricing,
}

#[derive(Default)]
struct State {
    prices: UsagePrices,
    failed_at: Option<u64>,
}

#[derive(Clone, Default)]
pub struct PriceCache(Arc<Mutex<State>>);

impl PriceCache {
    pub fn current(&self, data_dir: &Path) -> UsagePrices {
        let mut state = self.0.lock().unwrap();
        let path = data_dir.join("usage-prices.json");
        let now = now_secs();
        if state.prices.status.fetched_at.is_none()
            && state.failed_at.is_none()
            && let Ok(saved) = read_json::<Saved>(&path)
            && let Some(table) = Table::parse(&saved.document)
        {
            state.prices.table = Arc::new(table);
            state.prices.status.fetched_at = Some(saved.fetched_at);
        }
        let recent = |time: Option<u64>, age| time.is_some_and(|t| t <= now && now - t < age);
        if !recent(state.prices.status.fetched_at, 24 * 3600) && !recent(state.failed_at, 60) {
            match fetch() {
                Ok((saved, table)) => {
                    if let Err(error) = write_json_atomic(&path, &saved, false) {
                        log::warn!("could not save usage prices: {error}");
                    }
                    state.prices.table = Arc::new(table);
                    state.prices.status.fetched_at = Some(saved.fetched_at);
                    state.failed_at = None;
                }
                Err(error) => {
                    log::warn!("could not fetch usage prices: {error}");
                    state.failed_at = Some(now_secs());
                }
            }
            state.prices.status.failed = state.failed_at.is_some();
        }
        state.prices.clone()
    }
}

fn fetch() -> io::Result<(Saved, Table)> {
    let mut config = ureq::get(URL)
        .config()
        .timeout_global(Some(Duration::from_secs(10)));
    if let Some(proxy) = crate::proxy::proxy().map_err(io::Error::other)? {
        config = config.proxy(Some(proxy));
    }
    let bytes = config
        .build()
        .call()
        .map_err(io::Error::other)?
        .into_body()
        .into_with_config()
        .limit(32 * 1024 * 1024)
        .read_to_vec()
        .map_err(io::Error::other)?;
    let document = serde_json::from_slice(&bytes)?;
    let table = Table::parse(&document).ok_or(io::ErrorKind::InvalidData)?;
    Ok((
        Saved {
            fetched_at: now_secs(),
            document,
        },
        table,
    ))
}
