use std::collections::HashMap;
use std::io;
use std::path::Path;

use prost::Message;
use rusqlite::{Connection, OptionalExtension, Row};
use url::Url;

use super::{UsageRecord, UsageTokens, open_database};

#[derive(Message)]
struct Timestamp {
    #[prost(uint64, tag = "1")]
    seconds: u64,
    #[prost(uint32, tag = "2")]
    nanos: u32,
}

impl Timestamp {
    fn millis(self) -> Option<u64> {
        (self.seconds > 0 && self.nanos < 1_000_000_000)
            .then_some(self.seconds)?
            .checked_mul(1000)?
            .checked_add(u64::from(self.nanos / 1_000_000))
    }
}

#[derive(Message)]
struct Trajectory {
    #[prost(message, tag = "2")]
    time: Option<Timestamp>,
    #[prost(string, tag = "7")]
    cwd_uri: String,
}

#[derive(Message)]
struct GenerationMetadata {
    #[prost(message, tag = "1")]
    generation: Option<Generation>,
}

#[derive(Message)]
struct Generation {
    #[prost(uint64, optional, tag = "3")]
    model_id: Option<u64>,
    #[prost(message, tag = "4")]
    usage: Option<Usage>,
    #[prost(message, tag = "9")]
    timing: Option<Timing>,
    #[prost(message, repeated, tag = "17")]
    retries: Vec<Retry>,
    #[prost(string, tag = "19")]
    model: String,
    #[prost(string, tag = "21")]
    display_name: String,
}

#[derive(Message)]
struct Timing {
    #[prost(message, tag = "4")]
    time: Option<Timestamp>,
}

#[derive(Message)]
struct Step {
    #[prost(message, tag = "1")]
    created: Option<Timestamp>,
    #[prost(message, tag = "8")]
    completed: Option<Timestamp>,
    #[prost(message, tag = "9")]
    usage: Option<Usage>,
    #[prost(message, tag = "24")]
    model: Option<Model>,
    #[prost(message, repeated, tag = "28")]
    retries: Vec<Retry>,
}

#[derive(Message)]
struct Model {
    #[prost(uint64, optional, tag = "1")]
    id: Option<u64>,
    #[prost(string, tag = "8")]
    display_name: String,
    #[prost(string, tag = "12")]
    name: String,
}

#[derive(Message)]
struct Retry {
    #[prost(message, tag = "2")]
    usage: Option<Usage>,
}

#[derive(Message)]
struct Usage {
    #[prost(uint64, optional, tag = "1")]
    model_id: Option<u64>,
    #[prost(uint64, optional, tag = "2")]
    input: Option<u64>,
    #[prost(uint64, optional, tag = "3")]
    output: Option<u64>,
    #[prost(uint64, optional, tag = "4")]
    cache_write: Option<u64>,
    #[prost(uint64, optional, tag = "5")]
    cache_read: Option<u64>,
    #[prost(string, tag = "7")]
    message_id: String,
    #[prost(uint64, optional, tag = "9")]
    reasoning: Option<u64>,
    #[prost(uint64, optional, tag = "10")]
    visible: Option<u64>,
    #[prost(string, tag = "11")]
    response_id: String,
    #[prost(string, tag = "12")]
    provider_id: String,
    #[prost(string, optional, tag = "13")]
    service_tier: Option<String>,
}

impl Usage {
    fn tokens(&self) -> UsageTokens {
        let output = match (self.reasoning, self.visible) {
            (Some(a), Some(b)) => Some(a.saturating_add(b)),
            (a, b) => a.or(b),
        };
        UsageTokens {
            uncached_input: self.input,
            cache_read: self.cache_read,
            cache_write: self.cache_write,
            output: self.output.max(output),
            reasoning: self.reasoning,
            ..Default::default()
        }
    }

    fn key(&self, aliases: &mut HashMap<String, String>) -> Option<String> {
        let keys: Vec<_> = [
            ("response", &self.response_id),
            ("provider", &self.provider_id),
            ("message", &self.message_id),
        ]
        .into_iter()
        .filter(|(_, id)| !id.is_empty())
        .map(|(kind, id)| format!("{kind}:{id}"))
        .collect();
        let key = keys
            .iter()
            .find_map(|key| aliases.get(key))
            .or_else(|| keys.first())?
            .clone();
        for alias in keys {
            aliases.insert(alias, key.clone());
        }
        Some(key)
    }
}

fn decode<T: Message + Default>(row: &Row<'_>, column: usize) -> rusqlite::Result<T> {
    T::decode(row.get_ref(column)?.as_blob()?).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Blob,
            Box::new(error),
        )
    })
}

impl Generation {
    fn into_step(self) -> Step {
        Step {
            model: Some(Model {
                id: self.model_id,
                name: self.model,
                display_name: self.display_name,
            }),
            completed: self.timing.and_then(|t| t.time),
            usage: self.usage,
            retries: self.retries,
            ..Default::default()
        }
    }
}

pub(super) fn read(path: &Path) -> io::Result<Vec<UsageRecord>> {
    let session = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or(io::ErrorKind::InvalidData)?;
    database(&mut open_database(path)?, session).map_err(io::Error::other)
}

fn database(db: &mut Connection, session: &str) -> rusqlite::Result<Vec<UsageRecord>> {
    let db = db.transaction()?;
    let mut trajectory = Trajectory::default();
    if db.table_exists(None, "trajectory_metadata_blob")? {
        trajectory = db
            .query_row(
                "SELECT data FROM trajectory_metadata_blob WHERE data IS NOT NULL LIMIT 1",
                [],
                |row| decode(row, 0),
            )
            .optional()?
            .unwrap_or_default();
    }
    let cwd = Url::parse(&trajectory.cwd_uri)
        .ok()
        .and_then(|url| url.to_file_path().ok());
    let started = trajectory.time.and_then(Timestamp::millis);
    let mut records = Vec::new();
    let mut models = HashMap::new();
    let mut generations = HashMap::new();
    let mut aliases = HashMap::new();
    let mut found = false;
    for (table, sql) in [
        (
            "gen_metadata",
            "SELECT idx, data FROM gen_metadata WHERE data IS NOT NULL ORDER BY idx",
        ),
        (
            "steps",
            "SELECT idx, metadata FROM steps WHERE metadata IS NOT NULL ORDER BY idx",
        ),
    ] {
        if !db.table_exists(None, table)? {
            continue;
        }
        found = true;
        let mut query = db.prepare(sql)?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let idx: i64 = row.get(0)?;
            let step: Step = if table == "gen_metadata" {
                let Some(g) = decode::<GenerationMetadata>(row, 1)?.generation else {
                    continue;
                };
                g.into_step()
            } else {
                decode(row, 1)?
            };
            let model = step.model.unwrap_or_default();
            let model_id = model.id.or_else(|| step.usage.as_ref()?.model_id);
            let name = [model.name, model.display_name]
                .into_iter()
                .find(|s| !s.is_empty() && !s.starts_with("MODEL_"));
            if let (Some(id), Some(name)) = (model_id, &name) {
                models.insert(id, name.clone());
            }
            if table == "gen_metadata" {
                generations.insert(idx, (model_id, name.clone()));
            }
            let time = step.completed.or(step.created).and_then(Timestamp::millis);
            let attempts =
                std::iter::once(step.usage).chain(step.retries.into_iter().map(|r| r.usage));
            for (attempt, usage) in attempts.enumerate() {
                let Some(usage) = usage else { continue };
                let tokens = usage.tokens();
                if tokens == UsageTokens::default() {
                    continue;
                }
                let id = usage.model_id.or(model_id);
                let model = name
                    .clone()
                    .filter(|_| id == model_id)
                    .or_else(|| models.get(&id?).cloned())
                    .or_else(|| {
                        let (generation_id, model) = generations.get(&idx)?;
                        model
                            .clone()
                            .filter(|_| id.is_none() || *generation_id == id)
                    });
                let dedupe_key = usage
                    .key(&mut aliases)
                    .unwrap_or_else(|| format!("{session}:{table}:{idx}:{attempt}"));
                records.push((
                    time,
                    UsageRecord {
                        dedupe_key,
                        session_id: Some(session.to_owned()),
                        cwd: cwd.clone(),
                        model: model.or_else(|| id.map(|n| n.to_string())),
                        speed: usage.service_tier,
                        tokens,
                        ..Default::default()
                    },
                ));
            }
        }
    }
    if !found {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let mut times = HashMap::new();
    for (time, record) in &records {
        if let Some(time) = time {
            times.entry(record.dedupe_key.clone()).or_insert(*time);
        }
    }
    Ok(records
        .into_iter()
        .filter_map(|(_, mut record)| {
            record.timestamp_ms = times.get(&record.dedupe_key).copied().or(started)?;
            Some(record)
        })
        .collect())
}

#[cfg(test)]
#[test]
fn planner_step_without_generation_keeps_input_separate_from_cached_reads() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("fixtures/antigravity.sql"))
        .unwrap();
    let records = database(&mut db, "session").unwrap();
    let [record] = records.as_slice() else {
        panic!("expected one planner response")
    };
    assert_eq!(record.timestamp_ms, 1_788_221_314_730);
    assert_eq!(record.model.as_deref(), Some("1300"));
    assert_eq!(record.dedupe_key, "response:r");
    assert_eq!(
        record.tokens,
        UsageTokens {
            uncached_input: Some(3247),
            cache_read: Some(16091),
            output: Some(72),
            ..Default::default()
        }
    );
}
