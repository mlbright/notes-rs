//! The Production State's primary database (`storage/production.sqlite3`),
//! opened the way the Reference's SQLite3 adapter opens it: WAL, the Rails 8
//! pragmas, a 5 second busy timeout, and sqlite-vec registered. The Port never
//! creates or migrates the schema; it reads the one Rails made.
//!
//! One connection writes; a small pool reads. Calls block, so async callers
//! run them on a blocking thread.

pub mod generated;
pub mod rows;

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, Once};
use std::time::Duration;

pub use rusqlite;
use rusqlite::{Connection, OpenFlags};

/// SQLite3Adapter::DEFAULT_PRAGMAS in Rails 8.1, plus database.yml's timeout.
const PRAGMAS: &[(&str, &str)] = &[
    ("foreign_keys", "ON"),
    ("journal_mode", "WAL"),
    ("synchronous", "NORMAL"),
    ("mmap_size", "134217728"),
    ("journal_size_limit", "67108864"),
    ("cache_size", "2000"),
];
const BUSY_TIMEOUT: Duration = Duration::from_millis(5_000);

static REGISTER_VEC: Once = Once::new();

/// Makes sqlite-vec available on every connection opened afterwards.
fn register_sqlite_vec() {
    REGISTER_VEC.call_once(|| {
        // SAFETY: sqlite3_vec_init has the extension entry point signature
        // SQLite expects, and is registered before any connection opens.
        unsafe {
            type Entry = unsafe extern "C" fn(
                *mut rusqlite::ffi::sqlite3,
                *mut *mut std::os::raw::c_char,
                *const rusqlite::ffi::sqlite3_api_routines,
            ) -> std::os::raw::c_int;
            let init: Entry = std::mem::transmute(sqlite_vec::sqlite3_vec_init as *const ());
            rusqlite::ffi::sqlite3_auto_extension(Some(init));
        }
    });
}

fn open_connection(path: &Path, read_only: bool) -> rusqlite::Result<Connection> {
    register_sqlite_vec();
    let access = if read_only { OpenFlags::SQLITE_OPEN_READ_ONLY } else { OpenFlags::SQLITE_OPEN_READ_WRITE };
    let connection = Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI)?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    for (name, value) in PRAGMAS {
        if read_only && *name == "journal_mode" {
            continue;
        }
        connection.pragma_update(None, name, value)?;
    }
    connection.set_prepared_statement_cache_capacity(64);
    Ok(connection)
}

/// The primary database: one writer and a pool of readers.
pub struct Database {
    path: PathBuf,
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
    available: Condvar,
}

impl Database {
    /// Opens `production.sqlite3` in a storage directory (the Reference's
    /// `web/storage`). Fails if the database does not exist: the Port never
    /// creates one.
    pub fn open(storage: &Path, readers: usize) -> rusqlite::Result<Database> {
        let path = storage.join("production.sqlite3");
        if !path.is_file() {
            return Err(rusqlite::Error::InvalidPath(path));
        }
        let writer = open_connection(&path, false)?;
        let readers = (0..readers.max(1)).map(|_| open_connection(&path, true)).collect::<rusqlite::Result<_>>()?;
        Ok(Database { path, writer: Mutex::new(writer), readers: Mutex::new(readers), available: Condvar::new() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Runs `f` on a reader connection. The connection goes back to the pool
    /// even if `f` panics: a leaked one would shrink the pool until every
    /// read waited forever.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
        struct Lease<'a> {
            database: &'a Database,
            connection: Option<Connection>,
        }
        impl Drop for Lease<'_> {
            fn drop(&mut self) {
                if let Some(connection) = self.connection.take() {
                    self.database.readers.lock().unwrap_or_else(|e| e.into_inner()).push(connection);
                    self.database.available.notify_one();
                }
            }
        }
        let connection = {
            let mut pool = self.readers.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(connection) = pool.pop() {
                    break connection;
                }
                pool = self.available.wait(pool).unwrap_or_else(|e| e.into_inner());
            }
        };
        let lease = Lease { database: self, connection: Some(connection) };
        f(lease.connection.as_ref().expect("leased"))
    }

    /// Runs `f` inside `BEGIN IMMEDIATE`, as Rails 8 opens write transactions;
    /// commits if it returns Ok, rolls back otherwise.
    pub fn write<T, E: From<rusqlite::Error>>(&self, f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, E>) -> Result<T, E> {
        let mut connection = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let value = f(&transaction)?;
        transaction.commit()?;
        Ok(value)
    }
}

/// Placeholders for a list bound with `where(column: ids)`: Active Record
/// writes `= ?` for one value and `IN (?, ?, …)` for several. The text matters
/// because the Port issues Rails' own SQL, so SQLite chooses the same plans
/// and returns unordered rows in the same order.
pub fn in_list(column: &str, n: usize) -> String {
    match n {
        0 => "1=0".to_string(),
        1 => format!("{column} = ?"),
        _ => format!("{column} IN ({})", vec!["?"; n].join(", ")),
    }
}
