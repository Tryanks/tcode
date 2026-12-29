use std::collections::HashMap;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use agent::ProviderKind;
use tcode_core::settings::{provider_from_key, provider_key};
use tcode_core::usage::UsageTokens;
use turso::Connection;

use super::db::{Db, blob, text};
use super::{SessionStore, invalid_data};
use crate::usage::{FileStamp, UsageRecord};

pub(super) fn create_tables(db: &Db, connection: &Connection) -> io::Result<()> {
    for statement in [
        "CREATE TABLE IF NOT EXISTS usage_records (
            provider TEXT NOT NULL, profile_id TEXT NOT NULL, dedupe_key TEXT NOT NULL,
            timestamp_ms INTEGER NOT NULL, session_id TEXT, cwd TEXT, model TEXT,
            model_provider TEXT, speed TEXT, model_calls INTEGER, reported_cost_usd REAL,
            uncached_input INTEGER, cache_read INTEGER, cache_write INTEGER,
            cache_write_1h INTEGER, output INTEGER, reasoning INTEGER,
            PRIMARY KEY (provider, dedupe_key)
        )",
        "CREATE INDEX IF NOT EXISTS usage_time ON usage_records(timestamp_ms)",
        "CREATE TABLE IF NOT EXISTS usage_files (
            provider TEXT NOT NULL, path TEXT NOT NULL, stamp BLOB NOT NULL,
            PRIMARY KEY (provider, path)
        )",
    ] {
        db.execute(connection, statement, ())?;
    }
    Ok(())
}

impl SessionStore {
    pub(crate) fn usage_files(
        &self,
        provider: ProviderKind,
    ) -> io::Result<HashMap<PathBuf, FileStamp>> {
        self.read("load usage file stamps", |st, connection| {
            let mut files = HashMap::new();
            st.query(
                connection,
                "SELECT path, stamp FROM usage_files WHERE provider = ?1",
                [provider_key(provider)],
                |row| {
                    if let Ok(stamp) = serde_json::from_slice(&blob(row, 1)?) {
                        files.insert(PathBuf::from(text(row, 0)?), stamp);
                    }
                    Ok(())
                },
            )?;
            Ok(files)
        })
    }

    pub(crate) fn save_usage(
        &self,
        provider: ProviderKind,
        profile_id: &str,
        path: &Path,
        stamp: &FileStamp,
        records: &[UsageRecord],
    ) -> io::Result<()> {
        let provider = provider_key(provider);
        let path = path
            .to_str()
            .ok_or_else(|| invalid_data("non-UTF-8 log path"))?;
        let stamp = serde_json::to_vec(stamp).map_err(invalid_data)?;
        let count = |value: Option<u64>| value.map(i64::try_from).transpose().map_err(invalid_data);
        let mut remaining = records;
        loop {
            let (batch, rest) = remaining.split_at(remaining.len().min(256));
            self.write("save usage", |st, connection| {
                for record in batch {
                    let t = record.tokens;
                    st.execute(connection, "INSERT INTO usage_records (
                        provider, profile_id, dedupe_key, timestamp_ms, session_id, cwd, model,
                        model_provider, speed, model_calls, reported_cost_usd, uncached_input,
                        cache_read, cache_write, cache_write_1h, output, reasoning
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                    ON CONFLICT (provider, dedupe_key) DO UPDATE SET
                        session_id = coalesce(session_id, excluded.session_id),
                        cwd = coalesce(cwd, excluded.cwd),
                        model = coalesce(model, excluded.model),
                        model_provider = coalesce(model_provider, excluded.model_provider),
                        speed = coalesce(speed, excluded.speed),
                        model_calls = coalesce(max(model_calls, excluded.model_calls), model_calls, excluded.model_calls),
                        reported_cost_usd = coalesce(max(reported_cost_usd, excluded.reported_cost_usd), reported_cost_usd, excluded.reported_cost_usd),
                        uncached_input = coalesce(max(uncached_input, excluded.uncached_input), uncached_input, excluded.uncached_input),
                        cache_read = coalesce(max(cache_read, excluded.cache_read), cache_read, excluded.cache_read),
                        cache_write = coalesce(max(cache_write, excluded.cache_write), cache_write, excluded.cache_write),
                        cache_write_1h = coalesce(max(cache_write_1h, excluded.cache_write_1h), cache_write_1h, excluded.cache_write_1h),
                        output = coalesce(max(output, excluded.output), output, excluded.output),
                        reasoning = coalesce(max(reasoning, excluded.reasoning), reasoning, excluded.reasoning)",
                        turso::params![
                            provider, profile_id, record.dedupe_key.as_str(), record.timestamp_ms,
                            record.session_id.as_deref(), record.cwd.as_deref().and_then(Path::to_str),
                            record.model.as_deref(), record.model_provider.as_deref(), record.speed.as_deref(),
                            count(record.model_calls)?, record.reported_cost_usd, count(t.uncached_input)?,
                            count(t.cache_read)?, count(t.cache_write)?, count(t.cache_write_1h)?,
                            count(t.output)?, count(t.reasoning)?,
                        ])?;
                }
                if rest.is_empty() {
                    st.execute(connection, "INSERT INTO usage_files (provider, path, stamp)
                        VALUES (?1, ?2, ?3) ON CONFLICT(provider, path) DO UPDATE SET stamp = excluded.stamp",
                        (provider, path, stamp.as_slice()))?;
                }
                Ok(())
            })?;
            if rest.is_empty() {
                return Ok(());
            }
            remaining = rest;
        }
    }

    pub(crate) fn visit_usage(
        &self,
        range: Range<u64>,
        mut visit: impl FnMut(ProviderKind, String, UsageRecord),
    ) -> io::Result<()> {
        self.read("read usage", |st, connection| {
            st.query(
                connection,
                "SELECT provider, profile_id, dedupe_key, timestamp_ms,
                session_id, cwd, model, model_provider, speed, model_calls, reported_cost_usd,
                uncached_input, cache_read, cache_write, cache_write_1h, output, reasoning
                FROM usage_records WHERE timestamp_ms >= ?1 AND timestamp_ms < ?2 ORDER BY timestamp_ms",
                (range.start, range.end),
                |row| {
                    let provider = provider_from_key(&text(row, 0)?)
                        .ok_or_else(|| invalid_data("unknown usage provider"))?;
                    visit(
                        provider,
                        text(row, 1)?,
                        UsageRecord {
                            dedupe_key: text(row, 2)?,
                            timestamp_ms: row.get(3).map_err(invalid_data)?,
                            session_id: row.get(4).map_err(invalid_data)?,
                            cwd: row
                                .get::<Option<String>>(5)
                                .map_err(invalid_data)?
                                .map(PathBuf::from),
                            model: row.get(6).map_err(invalid_data)?,
                            model_provider: row.get(7).map_err(invalid_data)?,
                            speed: row.get(8).map_err(invalid_data)?,
                            model_calls: row.get(9).map_err(invalid_data)?,
                            reported_cost_usd: row.get(10).map_err(invalid_data)?,
                            tokens: UsageTokens {
                                uncached_input: row.get(11).map_err(invalid_data)?,
                                cache_read: row.get(12).map_err(invalid_data)?,
                                cache_write: row.get(13).map_err(invalid_data)?,
                                cache_write_1h: row.get(14).map_err(invalid_data)?,
                                output: row.get(15).map_err(invalid_data)?,
                                reasoning: row.get(16).map_err(invalid_data)?,
                            },
                        },
                    );
                    Ok(())
                },
            )
        })
    }
}
