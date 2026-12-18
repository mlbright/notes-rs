//! `notes user add|password` on a private copy of the synthetic seed.

use std::path::PathBuf;

use db::Database;
use notes::{accounts, operator};

fn seed(name: &str) -> Database {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../recordings/seed/production.sqlite3");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("operator-{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    for stale in ["production.sqlite3-wal", "production.sqlite3-shm"] {
        let _ = std::fs::remove_file(dir.join(stale));
    }
    std::fs::copy(base, dir.join("production.sqlite3")).unwrap();
    Database::open(&dir, 1).unwrap()
}

/// (name, role, session_timeout, whether the password matches)
fn account(db: &Database, email: &str, password: &str) -> (String, i64, i64, bool) {
    let (name, role, timeout, digest): (String, i64, i64, String) = db
        .read(|c| {
            c.query_row("SELECT name, role, session_timeout, password_digest FROM users WHERE email = ?", [email], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
        })
        .unwrap();
    assert!(digest.starts_with("$2a$12$"), "the app's own digests look like this: {digest}");
    (name, role, timeout, accounts::bcrypt_matches(&digest, password.as_bytes()).unwrap_or(false))
}

#[test]
fn replaces_only_the_named_accounts_password() {
    let db = seed("password");
    operator::set_password(&db, "bo@example.com", "a new password").unwrap();
    assert!(account(&db, "bo@example.com", "a new password").3);
    assert!(!account(&db, "bo@example.com", "fixture-bo-password").3);
    assert!(account(&db, "ada@example.com", "fixture-ada-password").3);
    assert!(operator::set_password(&db, "nobody@example.com", "a new password").is_err());
    for bad in ["abc", "nul\0inside", &"x".repeat(73)] {
        assert!(operator::set_password(&db, "bo@example.com", bad).is_err());
    }
    assert!(account(&db, "bo@example.com", "a new password").3);
}

/// (api_token, token_expires_at)
fn token(db: &Database, email: &str) -> (Option<String>, Option<String>) {
    db.read(|c| c.query_row("SELECT api_token, token_expires_at FROM users WHERE email = ?", [email], |r| Ok((r.get(0)?, r.get(1)?))))
        .unwrap()
}

#[test]
fn a_new_password_revokes_the_accounts_api_token() {
    let db = seed("revoke");
    assert!(token(&db, "bo@example.com").0.is_some(), "the seed gives Bo a token");
    let ada = token(&db, "ada@example.com");
    operator::set_password(&db, "bo@example.com", "a new password").unwrap();
    assert_eq!(token(&db, "bo@example.com"), (None, None));
    assert_eq!(token(&db, "ada@example.com"), ada);
}

#[test]
fn adds_an_account_that_can_sign_in() {
    let db = seed("add");
    operator::add(&db, "eve@example.com", "Eve Example", false, "eves password").unwrap();
    assert_eq!(account(&db, "eve@example.com", "eves password"), ("Eve Example".into(), 0, 604_800, true));
    operator::add(&db, "fay@example.com", "Fay", true, "fays password").unwrap();
    assert_eq!(account(&db, "fay@example.com", "fays password").1, 1);

    let taken = operator::add(&db, "ada@example.com", "Ada Again", true, "some password").unwrap_err();
    assert_eq!(taken.to_string(), "an account already has the email ada@example.com");
    for (email, name) in [("no-at-sign", "X"), ("@example.com", "X"), ("a b@example.com", "X"), ("gus@example.com", " ")] {
        assert!(operator::add(&db, email, name, false, "some password").is_err(), "{email} {name:?}");
    }
    let users: i64 = db.read(|c| c.query_row("SELECT count(*) FROM users", [], |r| r.get(0))).unwrap();
    assert_eq!(users, 6);
}
