//! `notes user add|password`: the operator's way to create an account or
//! replace a forgotten password, on the machine that holds the database.
//! The web app has neither (accounts sign in only with a password, and
//! changing one asks for the current one).

use std::io::{BufRead, IsTerminal, Write};

use db::Database;
use db::rusqlite::{self, params};
use rails_compat::time::Timestamp;

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

/// bcrypt reads 72 bytes of a password, and stops at a NUL.
fn digest(password: &str) -> Outcome<String> {
    if password.chars().count() < 4 {
        return Err("the password is too short (minimum is 4 characters)".into());
    }
    if password.len() > 72 || password.contains('\0') {
        return Err("the password is over 72 bytes or holds a NUL".into());
    }
    Ok(bcrypt::hash_with_result(password, 12)?.format_for_version(bcrypt::Version::TwoA))
}

/// Replaces the password of the account with this email, which revokes its
/// API Token (ADR 0007).
pub fn set_password(db: &Database, email: &str, password: &str) -> Outcome<()> {
    let digest = digest(password)?;
    let changed = db.write(|tx| {
        tx.execute(
            "UPDATE users SET password_digest = ?, api_token = NULL, token_expires_at = NULL, updated_at = ? WHERE email = ?",
            params![digest, Timestamp::now().to_db(), email],
        )
    })?;
    if changed == 0 {
        return Err(format!("no account has the email {email}").into());
    }
    Ok(())
}

/// Creates an account that can sign in with this password.
pub fn add(db: &Database, email: &str, name: &str, admin: bool, password: &str) -> Outcome<i64> {
    let valid = email.split_once('@').is_some_and(|(user, host)| !user.is_empty() && !host.is_empty() && !host.contains('@'));
    if !valid || email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{email:?} is not an email address").into());
    }
    if name.trim().is_empty() {
        return Err("the name is blank".into());
    }
    let digest = digest(password)?;
    let now = Timestamp::now().to_db();
    let inserted = db.write(|tx| {
        // session_timeout takes the schema's default (7 days).
        tx.execute(
            "INSERT INTO users (name, email, role, password_digest, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
            params![name, email, i64::from(admin), digest, now, now],
        )?;
        Ok::<_, rusqlite::Error>(tx.last_insert_rowid())
    });
    match inserted {
        Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation => {
            Err(format!("an account already has the email {email}").into())
        }
        other => Ok(other?),
    }
}

/// Reads a new password: typed twice without echo at a terminal, else one
/// line of standard input.
pub fn read_password() -> Outcome<String> {
    let line = || -> Outcome<String> {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        Ok(line.trim_end_matches(['\r', '\n']).to_string())
    };
    if !std::io::stdin().is_terminal() {
        return line();
    }
    let ask = |prompt: &str| -> Outcome<String> {
        eprint!("{prompt}: ");
        std::io::stderr().flush()?;
        let typed = without_echo(line);
        eprintln!();
        typed
    };
    let password = ask("New password")?;
    if password != ask("The same again")? {
        return Err("the two passwords differ".into());
    }
    Ok(password)
}

fn without_echo<T>(read: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
    let mut terminal = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: tcgetattr fills the struct when it returns 0, and it is only
    // read after that.
    let before = unsafe {
        if libc::tcgetattr(libc::STDIN_FILENO, terminal.as_mut_ptr()) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        terminal.assume_init()
    };
    let set = |state: &libc::termios| {
        // SAFETY: a termios obtained from tcgetattr, with only ECHO cleared.
        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, state) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    };
    let mut quiet = before;
    quiet.c_lflag &= !libc::ECHO;
    set(&quiet)?;
    let result = read();
    set(&before)?;
    result
}
