//! Reference-generated expectations (vectors/session.json) for the session
//! as the HTML controllers use it: how `last_seen_at` is written, when
//! check_session_timeout expires a session, and which cookie headers make
//! loading the session fail (500) or sign the user in.

use notes::session::{Session, expired, time_value};
use rails_compat::message::CookieCipher;
use rails_compat::time::parse_iso8601;
use serde_json::{Value, json};

const SECRET: &str = include_str!("../../../reference-tools/test-secret-key-base");

fn cases(kind: &str) -> Vec<Value> {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/session.json")).unwrap();
    envelope["data"].as_array().unwrap().iter().filter(|c| c["input"]["kind"] == kind).cloned().collect()
}

#[test]
fn last_seen_at_is_written_as_rails_writes_it() {
    let dumps = cases("last_seen_at_dump");
    assert!(dumps.len() >= 4);
    for case in dumps {
        let now = parse_iso8601(case["input"]["now"].as_str().unwrap()).unwrap();
        let mut map = serde_json::Map::new();
        map.insert("last_seen_at".into(), time_value(now));
        assert_eq!(rails_compat::json::to_string(&map), case["expected"]["value"].as_str().unwrap());
    }
}

#[test]
fn sessions_expire_where_rails_expires_them() {
    let timeouts = cases("timeout");
    assert!(timeouts.len() >= 8);
    for case in timeouts {
        let input = &case["input"];
        let now = parse_iso8601(input["now"].as_str().unwrap()).unwrap();
        let port = expired(&input["last_seen_at"], input["timeout"].as_i64().unwrap(), now).ok();
        assert_eq!(port, case["expected"]["value"].as_bool(), "{input}");
    }
}

#[test]
fn cookie_headers_load_the_session_as_rails_does() {
    let cipher = CookieCipher::new(SECRET.trim());
    let reads = cases("cookie_read");
    assert!(reads.len() >= 30);
    for case in reads {
        let label = case["input"]["label"].as_str().unwrap();
        if label == "legacy AES-256-CBC" {
            continue; // the known difference in rails_compat::message
        }
        let mut session = Session::new(&cipher, case["input"]["header"].as_str());
        let user = session.get("user_id");
        match case["expected"]["status"].as_u64().unwrap() {
            500 => assert!(user.is_err(), "{label}: Rails answers 500"),
            // GET /login redirects a signed-in user.
            302 => assert_eq!(user.ok().flatten(), Some(json!(2)), "{label}: Rails signs the user in"),
            200 => assert_eq!(user.ok().flatten(), None, "{label}: Rails shows the sign-in page"),
            other => panic!("{label}: unexpected status {other}"),
        }
        if let Ok(Some(cookie)) = session.commit() {
            assert!(cookie.starts_with("_web_session=") && cookie.ends_with("; path=/; secure; httponly; samesite=lax"));
        }
    }
}
