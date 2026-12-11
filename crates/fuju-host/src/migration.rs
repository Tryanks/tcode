use std::io::{self, BufRead, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tcode_services::store::{Migration, MigrationPhase, SessionStore};

fn notify(content: Value) -> io::Result<()> {
    crate::print_json(&json!({"type":"startup","content":content}))
}

pub(super) fn prepare(store: &SessionStore, gui: bool) -> io::Result<bool> {
    if !store.needs_migration()? {
        if gui {
            notify(json!({"state":"ready"}))?;
        }
        return Ok(true);
    }
    if !gui {
        eprintln!(
            "Migrating the Tcode session store in {}",
            store.root().display()
        );
        return store
            .migrate(|_| {}, &AtomicBool::new(false))
            .map(|outcome| outcome == Migration::Completed);
    }
    let stopping = Arc::new(AtomicBool::new(false));
    let input = std::thread::Builder::new()
        .name("fuju-migration-input".into())
        .spawn({
            let stopping = stopping.clone();
            move || {
                let mut line = String::new();
                let proceed = io::stdin().lock().take(16).read_line(&mut line).is_ok()
                    && line.trim_end() == "continue";
                if !proceed {
                    stopping.store(true, Ordering::Release);
                }
                proceed
            }
        })?;
    notify(json!({"state":"migrating", "root":store.root().display().to_string()}))?;
    let mut previous = None;
    let mut last = Instant::now();
    let outcome = store.migrate(|value| {
        if previous == Some(value.phase) && last.elapsed() < Duration::from_millis(75) { return; }
        previous = Some(value.phase);
        last = Instant::now();
        let phase = match value.phase {
            MigrationPhase::Relocating => "relocating",
            MigrationPhase::Scanning => "scanning",
            MigrationPhase::Importing => "importing",
            MigrationPhase::Publishing => "publishing",
            MigrationPhase::Archiving => "archiving",
        };
        if notify(json!({"state":"progress","phase":phase, "done":value.threads_done, "total":value.threads_total,
            "bytes":value.bytes_done, "total_bytes":value.bytes_total})).is_err() { stopping.store(true, Ordering::Release); }
    }, &stopping);
    match outcome {
        Ok(Migration::Completed) => {
            // Hand the same open store to the runtime. Stop reading startup controls before
            // the relay starts reading its first ordinary protocol request from stdin.
            notify(json!({"state":"ready","continue":true}))?;
            Ok(input.join().unwrap_or(false))
        }
        Ok(Migration::Cancelled) => {
            notify(json!({"state":"cancelled"}))?;
            Ok(false)
        }
        Err(error) => {
            notify(json!({"state":"failed","reason":error.to_string()}))?;
            Err(error)
        }
    }
}
