//! The Port's journal lines, as the operator chose them (2026-11-24): one
//! per request (method, path without its query string, status, duration,
//! request id) and the cause of every error behind a 500, tagged with the
//! request id. No parameters, query strings or search terms are logged.
//! Lines go to stderr, which systemd sends to the journal.

use std::cell::RefCell;
use std::fmt::Display;
use std::time::Duration;

use crate::web::Failure;

thread_local! {
    /// The request this thread is serving (each request runs on one
    /// blocking thread from start to end).
    static REQUEST_ID: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn set_request_id(id: Option<&str>) {
    REQUEST_ID.with(|r| *r.borrow_mut() = id.map(str::to_string));
}

fn current() -> String {
    REQUEST_ID.with(|r| r.borrow().clone()).unwrap_or_else(|| "-".into())
}

/// An error's cause, logged where it is turned into a 500.
pub fn error(cause: impl Display) {
    eprintln!("notes: error [{}] {cause}", current());
}

/// `map_err(log::internal)`: logs the cause, answers a 500.
pub fn internal(cause: impl Display) -> Failure {
    error(cause);
    Failure::Internal
}

pub fn request(method: &str, path: &str, status: u16, elapsed: Duration, request_id: Option<&str>) {
    eprintln!("notes: {method} {path} {status} {:.1}ms [{}]", elapsed.as_secs_f64() * 1000.0, request_id.unwrap_or("-"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_carry_the_request_id_of_their_thread() {
        set_request_id(Some("abc"));
        assert_eq!(current(), "abc");
        set_request_id(None);
        assert_eq!(current(), "-");
    }
}
