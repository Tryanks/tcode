use std::io;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};

use futures_lite::future::block_on;
use turso::{Builder, Connection, Database, Row, Value};

pub(super) const SCHEMA_VERSION: i64 = 3;

pub(super) const SCHEMA: &str = "
CREATE TABLE projects (id TEXT PRIMARY KEY, body BLOB NOT NULL);
CREATE TABLE sessions (id TEXT PRIMARY KEY, body BLOB NOT NULL);
CREATE TABLE kept_worktrees (path TEXT PRIMARY KEY);
CREATE TABLE threads (
    key INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    revision BLOB NOT NULL,
    compacted INTEGER NOT NULL,
    old_id TEXT,
    old_end INTEGER NOT NULL DEFAULT 0,
    moved INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE events (key INTEGER PRIMARY KEY, line BLOB NOT NULL);
CREATE TABLE event_refs (key INTEGER PRIMARY KEY, hashes BLOB NOT NULL);
CREATE TABLE codec_dicts (id INTEGER PRIMARY KEY, dict BLOB NOT NULL);
";

pub(super) const V1_VERSION: i64 = 1;

pub(super) const V1_SCHEMA: &str = "
CREATE TABLE projects (id TEXT PRIMARY KEY, body BLOB NOT NULL);
CREATE TABLE sessions (id TEXT PRIMARY KEY, body BLOB NOT NULL);
CREATE TABLE events (
    session_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    line BLOB NOT NULL,
    PRIMARY KEY (session_id, position)
);
";

#[derive(Debug)]
pub(super) struct Broken(pub(super) String);

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Broken {}

pub(super) fn is_broken(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Broken>())
}

pub(super) struct Db {
    path: PathBuf,
    cancelled: AtomicBool,
    pinned: Mutex<Vec<Weak<Mutex<Option<Connection>>>>>,
    database: Database,
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
}

fn connect(path: &Path, database: &Database) -> io::Result<Connection> {
    const TEMP_TABLES_IN_MEMORY: &str = "PRAGMA temp_store = MEMORY";
    let connection = database
        .connect()
        .map_err(|error| sql_error(path, "connect", error))?;
    block_on(connection.execute_batch(TEMP_TABLES_IN_MEMORY))
        .map_err(|error| sql_error(path, TEMP_TABLES_IN_MEMORY, error))?;
    Ok(connection)
}

impl Db {
    pub(super) fn open(path: &Path, schema: Option<&str>) -> io::Result<Self> {
        if schema.is_none() && !path.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} does not exist", path.display()),
            ));
        }
        let location = path.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a UTF-8 path", path.display()),
            )
        })?;
        let database = block_on(Builder::new_local(location).build())
            .map_err(|error| open_error(path, error))?;
        let writer = connect(path, &database)?;
        let db = Self {
            path: path.to_path_buf(),
            cancelled: AtomicBool::new(false),
            pinned: Mutex::default(),
            database,
            writer: Mutex::new(writer),
            readers: Mutex::new(Vec::new()),
        };
        if let Some(schema) = schema {
            block_on(db.writer()?.execute_batch(schema))
                .map_err(|error| sql_error(path, "create schema", error))?;
        }
        Ok(db)
    }

    pub(super) fn connect_reader(&self) -> io::Result<Connection> {
        connect(&self.path, &self.database)
    }

    pub(super) fn pin_reader(&self, connection: Connection) -> Arc<Mutex<Option<Connection>>> {
        let reader = Arc::new(Mutex::new(Some(connection)));
        let mut pinned = self.pinned.lock().unwrap();
        pinned.retain(|reader| reader.strong_count() > 0);
        pinned.push(Arc::downgrade(&reader));
        reader
    }

    pub(super) fn cancel_reads(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub(super) fn close_readers(&self) {
        for reader in self
            .pinned
            .lock()
            .unwrap()
            .drain(..)
            .filter_map(|reader| reader.upgrade())
        {
            if let Some(connection) = reader.lock().unwrap().take() {
                let _ = self.execute(&connection, "ROLLBACK", ());
            }
        }
        self.readers.lock().unwrap().clear();
    }

    fn writer(&self) -> io::Result<std::sync::MutexGuard<'_, Connection>> {
        self.writer
            .lock()
            .map_err(|_| io::Error::other(Broken("the store writer panicked".into())))
    }

    pub(super) fn write<R>(
        &self,
        body: impl FnOnce(&Self, &Connection) -> io::Result<R>,
    ) -> io::Result<R> {
        let writer = self.writer()?;
        self.execute(&writer, "BEGIN IMMEDIATE", ())?;
        let result = body(self, &writer)
            .and_then(|value| self.execute(&writer, "COMMIT", ()).map(|_| value));
        if let Err(error) = result {
            self.roll_back(&writer)?;
            return Err(error);
        }
        result
    }

    fn roll_back(&self, writer: &Connection) -> io::Result<()> {
        let autocommit = |connection: &Connection| {
            connection
                .is_autocommit()
                .map_err(|error| sql_error(&self.path, "inspect transaction", error))
        };
        if !autocommit(writer)? {
            block_on(writer.execute("ROLLBACK", ())).map_err(|error| {
                io::Error::other(Broken(format!(
                    "{}: rollback failed: {error}",
                    self.path.display()
                )))
            })?;
        }
        if !autocommit(writer)? {
            return Err(io::Error::other(Broken(format!(
                "{}: a transaction is still open after rollback",
                self.path.display()
            ))));
        }
        Ok(())
    }

    pub(super) fn read<R>(
        &self,
        body: impl FnOnce(&Self, &Connection) -> io::Result<R>,
    ) -> io::Result<R> {
        let pooled = self
            .readers
            .lock()
            .ok()
            .and_then(|mut readers| readers.pop());
        let connection = match pooled {
            Some(connection) => connection,
            None => self.connect_reader()?,
        };
        let result = body(self, &connection);
        if result.is_ok()
            && let Ok(mut readers) = self.readers.lock()
        {
            readers.push(connection);
        }
        result
    }

    pub(super) fn execute(
        &self,
        connection: &Connection,
        sql: &str,
        params: impl turso::IntoParams,
    ) -> io::Result<u64> {
        block_on(async {
            let mut statement = connection.prepare_cached(sql).await?;
            statement.execute(params).await
        })
        .map_err(|error| sql_error(&self.path, sql, error))
    }

    pub(super) fn query(
        &self,
        connection: &Connection,
        sql: &str,
        params: impl turso::IntoParams,
        mut each: impl FnMut(&Row) -> io::Result<()>,
    ) -> io::Result<()> {
        self.query_while(connection, sql, params, |row| each(row).map(|()| true))
    }

    pub(super) fn query_while(
        &self,
        connection: &Connection,
        sql: &str,
        params: impl turso::IntoParams,
        mut each: impl FnMut(&Row) -> io::Result<bool>,
    ) -> io::Result<()> {
        block_on(async {
            let mut statement = connection
                .prepare_cached(sql)
                .await
                .map_err(|error| sql_error(&self.path, sql, error))?;
            let mut rows = statement
                .query(params)
                .await
                .map_err(|error| sql_error(&self.path, sql, error))?;
            while let Some(row) = rows
                .next()
                .await
                .map_err(|error| sql_error(&self.path, sql, error))?
            {
                if self.cancelled.load(Ordering::Acquire) && sql.starts_with("SELECT") {
                    drop(rows);
                    statement
                        .reset()
                        .map_err(|error| sql_error(&self.path, sql, error))?;
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "store read cancelled",
                    ));
                }
                if !each(&row)? {
                    drop(rows);
                    statement
                        .reset()
                        .map_err(|error| sql_error(&self.path, sql, error))?;
                    break;
                }
            }
            Ok(())
        })
    }

    pub(super) fn query_one<T>(
        &self,
        connection: &Connection,
        sql: &str,
        params: impl turso::IntoParams,
        mut map: impl FnMut(&Row) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let mut out = None;
        self.query(connection, sql, params, |row| {
            out = Some(map(row)?);
            Ok(())
        })?;
        Ok(out)
    }

    pub(super) fn query_vec<T>(
        &self,
        connection: &Connection,
        sql: &str,
        params: impl turso::IntoParams,
        mut map: impl FnMut(&Row) -> io::Result<T>,
    ) -> io::Result<Vec<T>> {
        let mut out = Vec::new();
        self.query(connection, sql, params, |row| {
            out.push(map(row)?);
            Ok(())
        })?;
        Ok(out)
    }

    pub(super) fn user_version(&self) -> io::Result<i64> {
        let writer = self.writer()?;
        Ok(self
            .query_one(&writer, "PRAGMA user_version", (), |row| integer(row, 0))?
            .unwrap_or(0))
    }

    pub(super) fn checkpoint(&self) -> io::Result<()> {
        let writer = self.writer()?;
        let busy = self.query_one(&writer, "PRAGMA wal_checkpoint(TRUNCATE)", (), |row| {
            integer(row, 0)
        })?;
        if busy != Some(0) {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                format!(
                    "{}: checkpoint did not complete (busy = {busy:?})",
                    self.path.display()
                ),
            ));
        }
        Ok(())
    }
}

pub(super) fn wal_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}

pub(super) trait FromSql: Sized {
    const KIND: &'static str;
    fn extract(value: Value) -> Result<Self, Value>;
}

macro_rules! from_sql {
    ($($ty:ty => $pat:ident : $kind:literal),* $(,)?) => {$(
        impl FromSql for $ty {
            const KIND: &'static str = $kind;
            fn extract(value: Value) -> Result<Self, Value> {
                match value {
                    Value::$pat(v) => Ok(v),
                    other => Err(other),
                }
            }
        }
    )*};
}

from_sql!(
    i64 => Integer: "an integer",
    Vec<u8> => Blob: "a blob",
    String => Text: "a text",
);

pub(super) fn col<T: FromSql>(row: &Row, index: usize) -> io::Result<T> {
    let value = row
        .get_value(index)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    T::extract(value).map_err(|other| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("expected {} column, found {other:?}", T::KIND),
        )
    })
}

pub(super) fn integer(row: &Row, index: usize) -> io::Result<i64> {
    col(row, index)
}

pub(super) fn blob(row: &Row, index: usize) -> io::Result<Vec<u8>> {
    col(row, index)
}

pub(super) fn text(row: &Row, index: usize) -> io::Result<String> {
    col(row, index)
}

fn open_error(path: &Path, error: turso::Error) -> io::Error {
    let message = error.to_string();
    match error {
        turso::Error::IoError(kind, operation) => io::Error::new(
            kind,
            format!("could not open {} ({operation}): {message}", path.display()),
        ),
        _ => io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "could not open the session database {}: {message}. The file is kept as it \
                 is; it can be examined with the sqlite3 command-line tool.",
                path.display()
            ),
        ),
    }
}

pub(super) fn sql_error(path: &Path, operation: &str, error: turso::Error) -> io::Error {
    let kind = match &error {
        turso::Error::IoError(kind, _) => *kind,
        turso::Error::DatabaseFull(_) => io::ErrorKind::StorageFull,
        turso::Error::Busy(_) | turso::Error::BusySnapshot(_) => io::ErrorKind::ResourceBusy,
        turso::Error::Corrupt(_) | turso::Error::NotAdb(_) => io::ErrorKind::InvalidData,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, format!("{}: {operation}: {error}", path.display()))
}
