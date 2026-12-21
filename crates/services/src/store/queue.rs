use std::collections::HashMap;
use std::io;

use tcode_core::session::StoredQueuedMessage;
use turso::Connection;

use super::db::{Db, blob, text};
use super::rows::Storage;
use super::{SessionStore, State, invalid_data, lock_recover};

pub(super) fn has_table(db: &Db, connection: &Connection) -> io::Result<bool> {
    Ok(db
        .query_one(
            connection,
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'queued_messages'",
            (),
            |_| Ok(()),
        )?
        .is_some())
}

pub(super) fn create_table(db: &Db, connection: &Connection) -> io::Result<()> {
    db.execute(
        connection,
        "CREATE TABLE IF NOT EXISTS queued_messages (\
         thread_id TEXT NOT NULL, position INTEGER NOT NULL, body BLOB NOT NULL, \
         PRIMARY KEY (thread_id, position))",
        (),
    )?;
    Ok(())
}

pub(super) fn replace(
    st: &Storage,
    connection: &Connection,
    thread_id: &str,
    messages: &[StoredQueuedMessage],
) -> io::Result<()> {
    forget(st, connection, thread_id)?;
    for (position, message) in messages.iter().enumerate() {
        st.execute(
            connection,
            "INSERT INTO queued_messages (thread_id, position, body) VALUES (?1, ?2, ?3)",
            (
                thread_id,
                position as i64,
                serde_json::to_vec(message).map_err(invalid_data)?,
            ),
        )?;
    }
    Ok(())
}

pub(super) fn forget(st: &Storage, connection: &Connection, thread_id: &str) -> io::Result<()> {
    st.execute(
        connection,
        "DELETE FROM queued_messages WHERE thread_id = ?1",
        (thread_id,),
    )?;
    Ok(())
}

impl SessionStore {
    pub fn last_run_kept_queues(&self) -> bool {
        matches!(&*lock_recover(&self.shared.state), State::Open(live) if live.kept_queues)
    }

    pub fn load_queued_messages(&self) -> io::Result<HashMap<String, Vec<StoredQueuedMessage>>> {
        self.read("read queued messages", |st, connection| {
            let mut queues: HashMap<String, Vec<StoredQueuedMessage>> = HashMap::new();
            st.query(
                connection,
                "SELECT thread_id, body FROM queued_messages ORDER BY thread_id, position",
                (),
                |row| {
                    let id = text(row, 0)?;
                    match serde_json::from_slice(&blob(row, 1)?) {
                        Ok(message) => queues.entry(id).or_default().push(message),
                        Err(error) => log::warn!(
                            "skipping a queued message of {id} this build cannot read: {error}"
                        ),
                    }
                    Ok(())
                },
            )?;
            Ok(queues)
        })
    }
}
