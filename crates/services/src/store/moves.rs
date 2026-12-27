use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead as _, BufReader, Write};
use std::path::Path;

use turso::Connection;

use super::codec::{Encoder, Mode};
use super::db::{Db, blob, text};
use super::rows::{self, Storage};
use super::{SessionStore, activity, canonical_decoded, turn_index};

/// A project that arrived from another machine: the project it became here, and where it came
/// from when the move named it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveIn {
    pub project_id: String,
    pub from: Option<MovedFrom>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedFrom {
    pub machine: String,
    pub project_id: String,
}

pub(super) fn create_tables(db: &Db, connection: &Connection) -> io::Result<()> {
    for table in [
        "CREATE TABLE IF NOT EXISTS project_moves (id TEXT PRIMARY KEY, body BLOB NOT NULL)",
        "CREATE TABLE IF NOT EXISTS moves_in (id TEXT PRIMARY KEY, project_id TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS moved_threads (id TEXT PRIMARY KEY, machine TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS moves_in_from (id TEXT PRIMARY KEY, machine TEXT NOT NULL, project_id TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS owed (id TEXT PRIMARY KEY, body BLOB NOT NULL)",
    ] {
        db.execute(connection, table, ())?;
    }
    Ok(())
}

pub(super) fn import_event_log(
    st: &Storage,
    connection: &Connection,
    encoder: &mut Encoder<'_>,
    session_id: &str,
    path: &Path,
) -> io::Result<()> {
    let thread = rows::reset_thread(st, connection, session_id)?;
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    let mut position = 0_u64;
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        rows::put(st, connection, encoder, &thread, position, &line)?;
        position += 1;
    }
    activity::recompute(st, connection, &thread)?;
    rows::needs_compaction(st, connection, thread.key)?;
    turn_index::forget(st, connection, &thread)
}

impl SessionStore {
    pub fn export_event_log(&self, id: &str, out: &mut dyn Write) -> io::Result<()> {
        self.read("export event log", |st, connection| {
            let Some(thread) = rows::thread(st, connection, id)? else {
                return Ok(());
            };
            rows::visit_decoded(
                st,
                connection,
                &thread,
                0..u64::MAX,
                Mode::Full,
                |position, decoded| {
                    out.write_all(&canonical_decoded(decoded, id, position))?;
                    Ok(true)
                },
            )
        })
    }

    pub fn project_moves(&self) -> io::Result<Vec<Vec<u8>>> {
        self.read("read project moves", |st, connection| {
            st.query_vec(
                connection,
                "SELECT body FROM project_moves ORDER BY rowid",
                (),
                |row| blob(row, 0),
            )
        })
    }

    pub fn moves_in(&self) -> io::Result<HashMap<String, MoveIn>> {
        self.read("read arrived moves", |st, connection| {
            let mut moves = HashMap::new();
            st.query(
                connection,
                "SELECT moves_in.id, moves_in.project_id, moves_in_from.machine, \
                 moves_in_from.project_id FROM moves_in \
                 LEFT JOIN moves_in_from ON moves_in_from.id = moves_in.id",
                (),
                |row| {
                    let from = match (text(row, 2), text(row, 3)) {
                        (Ok(machine), Ok(project_id)) => Some(MovedFrom {
                            machine,
                            project_id,
                        }),
                        _ => None,
                    };
                    moves.insert(
                        text(row, 0)?,
                        MoveIn {
                            project_id: text(row, 1)?,
                            from,
                        },
                    );
                    Ok(())
                },
            )?;
            Ok(moves)
        })
    }

    pub fn owed(&self) -> io::Result<Vec<Vec<u8>>> {
        self.read("read what is owed to other machines", |st, connection| {
            st.query_vec(
                connection,
                "SELECT body FROM owed ORDER BY rowid",
                (),
                |row| blob(row, 0),
            )
        })
    }

    pub fn moved_threads(&self) -> io::Result<HashMap<String, String>> {
        self.pairs(
            "read moved threads",
            "SELECT id, machine FROM moved_threads",
        )
    }

    fn pairs(&self, operation: &str, sql: &str) -> io::Result<HashMap<String, String>> {
        self.read(operation, |st, connection| {
            let mut pairs = HashMap::new();
            st.query(connection, sql, (), |row| {
                pairs.insert(text(row, 0)?, text(row, 1)?);
                Ok(())
            })?;
            Ok(pairs)
        })
    }
}

pub(super) fn apply(st: &Storage, connection: &Connection, op: &super::MoveOp) -> io::Result<()> {
    use super::MoveOp;
    match op {
        MoveOp::PutRecord { id, body } => st.execute(
            connection,
            "INSERT INTO project_moves (id, body) VALUES (?1, ?2) \
             ON CONFLICT (id) DO UPDATE SET body = excluded.body",
            (id.as_str(), body.as_slice()),
        )?,
        MoveOp::RemoveRecord(id) => st.execute(
            connection,
            "DELETE FROM project_moves WHERE id = ?1",
            (id.as_str(),),
        )?,
        MoveOp::Arrived {
            id,
            project_id,
            from,
        } => {
            st.execute(
                connection,
                "INSERT INTO moves_in (id, project_id) VALUES (?1, ?2)",
                (id.as_str(), project_id.as_str()),
            )?;
            match from {
                Some(from) => st.execute(
                    connection,
                    "INSERT INTO moves_in_from (id, machine, project_id) VALUES (?1, ?2, ?3)",
                    (id.as_str(), from.machine.as_str(), from.project_id.as_str()),
                )?,
                None => Default::default(),
            }
        }
        MoveOp::PutOwed { id, body } => st.execute(
            connection,
            "INSERT INTO owed (id, body) VALUES (?1, ?2) \
             ON CONFLICT (id) DO UPDATE SET body = excluded.body",
            (id.as_str(), body.as_slice()),
        )?,
        MoveOp::RemoveOwed(id) => {
            st.execute(connection, "DELETE FROM owed WHERE id = ?1", (id.as_str(),))?
        }
        MoveOp::Redirect { id, machine } => st.execute(
            connection,
            "INSERT INTO moved_threads (id, machine) VALUES (?1, ?2) \
             ON CONFLICT (id) DO UPDATE SET machine = excluded.machine",
            (id.as_str(), machine.as_str()),
        )?,
        MoveOp::ClearRedirect(id) => st.execute(
            connection,
            "DELETE FROM moved_threads WHERE id = ?1",
            (id.as_str(),),
        )?,
    };
    Ok(())
}
