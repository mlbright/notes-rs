//! Rack::Attack's place in the Reference's stack (config/initializers/
//! rack_attack.rb; below ETag and ConditionalGet, above the router): every
//! /api/ request counts against the IP and token throttles before routing
//! or the query are looked at, so requests the router or the query parser
//! rejects still count, and once over the limit even those are answered
//! 429. Found when the local tier's run left the two sides' counts apart.
//! Runs on a private copy of the synthetic seed (parity/build-seed).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use notes::state::{Config, State};
use notes::web::{self, Request, Response};

fn state() -> State {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../parity/.seed/base/production.sqlite3");
    assert!(base.is_file(), "build the seed first: parity/build-seed");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("throttle");
    std::fs::create_dir_all(&dir).unwrap();
    for stale in ["production.sqlite3-wal", "production.sqlite3-shm"] {
        let _ = std::fs::remove_file(dir.join(stale));
    }
    std::fs::copy(base, dir.join("production.sqlite3")).unwrap();
    State::new(Config {
        storage: dir,
        // No embedding happens here; the model is loaded only on demand.
        models: PathBuf::from("/nonexistent"),
        onnxruntime: PathBuf::from("/nonexistent"),
        public: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../reference/web/public"),
        app_host: Some("notes.test".into()),
        secret_key_base: include_str!("../../../reference-tools/test-secret-key-base").trim().into(),
        bind: "127.0.0.1".into(),
        port: 0,
    })
    .unwrap()
}

fn get(state: &State, path: &str) -> Response {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    web::handle(
        state,
        Request {
            method: "GET".into(),
            path: path.into(),
            query: query.into(),
            headers: vec![("host".into(), "notes.test".into()), ("authorization".into(), "Bearer throttle-test".into())],
            body: vec![],
            remote_ip: "127.0.0.1".into(),
            original_method: None,
        },
    )
}

fn window() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 300
}

#[test]
fn every_api_request_counts_before_routing_and_query_parsing() {
    // The counts are per 5-minute window; start again if one ends mid-fill.
    for _ in 0..2 {
        let state = state();
        let started = window();
        for i in 0..3000 {
            let response = match i % 3 {
                0 => get(&state, "/api/v1/nope"),
                1 => get(&state, "/api/v1/notes?q=%FF"),
                _ => get(&state, "/api/v1/notes"),
            };
            assert_eq!(response.status, [404, 400, 401][i % 3], "request {i} under the limit");
        }
        let throttled = [get(&state, "/api/v1/nope"), get(&state, "/api/v1/notes?q=%FF"), get(&state, "/api/v1/notes")];
        let outside = get(&state, "/up");
        if window() != started {
            continue;
        }
        for response in &throttled {
            assert_eq!(response.status, 429);
            assert_eq!(response.body, br#"{"error":"Rate limit exceeded. Retry later."}"#);
            assert_eq!(response.headers.iter().find(|(k, _)| k == "content-type").map(|(_, v)| v.as_str()), Some("application/json"));
        }
        assert_eq!(outside.status, 200, "/up is not under /api/");
        return;
    }
    panic!("two 5-minute windows ended mid-fill");
}
