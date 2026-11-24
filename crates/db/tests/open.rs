//! Opens the synthetic seed (parity/build-seed; fails when absent) and checks
//! the connection matches the Reference's: SQLite 3.53.2 with FTS5, sqlite-vec
//! v0.1.9, and the Rails 8 pragmas.

use std::path::PathBuf;

use db::Database;

/// A private copy of the seed's primary database, so opening it read-write
/// never touches parity/.seed/base.
fn seed() -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../parity/.seed/base/production.sqlite3");
    assert!(base.is_file(), "build the seed first: parity/build-seed");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("db-open");
    std::fs::create_dir_all(&dir).unwrap();
    for stale in ["production.sqlite3-wal", "production.sqlite3-shm"] {
        let _ = std::fs::remove_file(dir.join(stale));
    }
    std::fs::copy(base, dir.join("production.sqlite3")).unwrap();
    dir
}

#[test]
fn opens_the_seed_like_the_reference() {
    let db = Database::open(&seed(), 1).unwrap();
    let (sqlite, vec): (String, String) =
        db.read(|c| c.query_row("SELECT sqlite_version(), vec_version()", [], |r| Ok((r.get(0)?, r.get(1)?)))).unwrap();
    assert_eq!((sqlite.as_str(), vec.as_str()), ("3.53.2", "v0.1.9"));

    let matches: i64 = db
        .read(|c| c.query_row("SELECT count(*) FROM notes_search_index WHERE notes_search_index MATCH '\"sourdough\"'", [], |r| r.get(0)))
        .unwrap();
    assert!(matches > 0);

    let pragmas: Vec<String> = db
        .read(|c| {
            ["foreign_keys", "synchronous", "mmap_size", "journal_size_limit", "cache_size", "journal_mode"]
                .iter()
                .map(|p| c.query_row(&format!("PRAGMA {p}"), [], |r| r.get::<_, rusqlite_value::Value>(0)).map(|v| format!("{p}={v:?}")))
                .collect()
        })
        .unwrap();
    assert_eq!(
        pragmas,
        [
            "foreign_keys=Integer(1)",
            "synchronous=Integer(1)",
            "mmap_size=Integer(134217728)",
            "journal_size_limit=Integer(67108864)",
            "cache_size=Integer(2000)",
            "journal_mode=Text(\"wal\")"
        ]
    );
}

mod rusqlite_value {
    pub use db::rusqlite::types::Value;
}

/// A read that panics gives its connection back: with a pool of 2, ten
/// panicking reads are followed by a read that completes rather than waits.
#[test]
fn a_panicking_read_returns_its_connection() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("db-panic");
    std::fs::create_dir_all(&dir).unwrap();
    for stale in ["production.sqlite3-wal", "production.sqlite3-shm"] {
        let _ = std::fs::remove_file(dir.join(stale));
    }
    std::fs::copy(seed().join("production.sqlite3"), dir.join("production.sqlite3")).unwrap();
    let db = std::sync::Arc::new(Database::open(&dir, 2).unwrap());
    for _ in 0..10 {
        let db = db.clone();
        let outcome = std::thread::spawn(move || db.read(|_| -> db::rusqlite::Result<()> { panic!("a bad row") })).join();
        assert!(outcome.is_err());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = db.clone();
    std::thread::spawn(move || tx.send(reader.read(|c| c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)))).unwrap());
    let value = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("the read did not wait for a lost connection");
    assert_eq!(value.unwrap(), 1);
}
