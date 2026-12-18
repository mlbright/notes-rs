//! notes-mcp against the app itself: each test serves a private copy of the
//! synthetic seed (recordings/seed) on an ephemeral port, signs in through
//! the credentials file `note login` writes, and talks to the built program.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use notes::state::{Config, State};
use serde_json::{Value, json};

const ADA_TOKEN: &str = "fixture-token-ada-0000000000000000000000000000000000000000000000000000000001";
const NOT_SIGNED_IN: &str = "not signed in: run `note login`";
const REFUSED: &str = "your API Token has expired or was refused: run `note login`";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The app on its own copy of the seed, and a home for notes-mcp.
struct World {
    url: String,
    root: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("notes-mcp-{name}"));
        let _ = fs::remove_dir_all(&root);
        for dir in ["storage", "home", "config"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::copy(repository().join("recordings/seed/production.sqlite3"), root.join("storage/production.sqlite3")).unwrap();
        let state = State::new(Config {
            storage: root.join("storage"),
            // Without the embedding model, passages match on wording only,
            // as they did when the answers were recorded.
            models: PathBuf::from("/nonexistent"),
            onnxruntime: PathBuf::from("/nonexistent"),
            public: repository().join("public"),
            app_host: None,
            secret_key_base: include_str!("../../../parity/test-secret-key-base").trim().into(),
            bind: "127.0.0.1".into(),
            port: 0,
        })
        .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                notes::server::serve(listener, Arc::new(state), std::future::pending()).await.unwrap();
            });
        });
        World { url, root }
    }

    fn credentials_path(&self) -> PathBuf {
        self.root.join("config/notes/credentials")
    }

    /// Signs Ada in as `note login` would have.
    fn sign_in(&self, token: &str, expires_at: &str) {
        fs::create_dir_all(self.root.join("config/notes")).unwrap();
        let credentials = json!({ "server": self.url, "email": "ada@example.com", "token": token, "expires_at": expires_at });
        fs::write(self.credentials_path(), credentials.to_string()).unwrap();
    }

    fn start(&self) -> Mcp {
        let mut child = Command::new(env!("CARGO_BIN_EXE_notes-mcp"))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (sender, lines) = channel();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        std::thread::spawn(move || {
            for line in stdout.lines() {
                if sender.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let input = child.stdin.take();
        Mcp { child, input, lines, next_id: 1000 }
    }
}

/// A running notes-mcp.
struct Mcp {
    child: Child,
    input: Option<ChildStdin>,
    lines: Receiver<String>,
    next_id: i64,
}

impl Mcp {
    fn send(&mut self, line: &str) {
        let input = self.input.as_mut().unwrap();
        input.write_all(format!("{line}\n").as_bytes()).unwrap();
        input.flush().unwrap();
    }

    fn answer(&self) -> Value {
        let line = self.lines.recv_timeout(Duration::from_secs(60)).expect("an answer within a minute");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}"))
    }

    /// The result of one tool call.
    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(
            &json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } }).to_string(),
        );
        let answer = self.answer();
        assert_eq!(answer["id"], id);
        answer["result"].clone()
    }

    /// Ends the input; what it wrote that no one read, and its errors.
    fn finish(mut self) -> (String, String) {
        drop(self.input.take());
        let status = self.child.wait().unwrap();
        assert!(status.success(), "notes-mcp ended with {status}");
        let mut unread = String::new();
        loop {
            match self.lines.recv_timeout(Duration::from_secs(5)) {
                Ok(line) => unread.push_str(&format!("{line}\n")),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("standard output stayed open"),
            }
        }
        let mut errors = String::new();
        self.child.stderr.take().unwrap().read_to_string(&mut errors).unwrap();
        (unread, errors)
    }
}

/// The text of a tool's result, asserting whether it is an error.
fn text(result: &Value, error: bool) -> String {
    assert_eq!(result["isError"].as_bool().unwrap_or(false), error, "{result}");
    result["content"][0]["text"].as_str().unwrap().to_string()
}

/// An ISO 8601 UTC time this many seconds from now, as the API writes it,
/// to the second.
fn iso(seconds_from_now: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let t = now + seconds_from_now;
    // Howard Hinnant's civil_from_days.
    let z = t.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let s = t.rem_euclid(86_400);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z", s / 3600, s / 60 % 60, s % 60)
}

/// The answer as recordings/mcp.json keeps it: the app's host and port as
/// `<host>`, and the times of what the run made, from `started` on, as `<now>`.
fn normalize(value: Value, host: &str, started: &str) -> Value {
    let stamp = regex::Regex::new(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z").unwrap();
    match value {
        Value::String(s) => {
            let s = s.replace(host, "<host>");
            Value::String(
                stamp
                    .replace_all(&s, |c: &regex::Captures| if &c[0] >= started { "<now>".to_string() } else { c[0].to_string() })
                    .into_owned(),
            )
        }
        Value::Array(items) => items.into_iter().map(|v| normalize(v, host, started)).collect(),
        Value::Object(fields) => Value::Object(fields.into_iter().map(|(k, v)| (k, normalize(v, host, started))).collect()),
        other => other,
    }
}

/// Where two answers part: the first line of their texts that differs.
fn difference(expected: &Value, actual: &Value) -> String {
    let texts = |v: &Value| {
        v["result"]["content"].as_array().map(|items| items.iter().filter_map(|i| i["text"].as_str()).collect::<Vec<_>>().join("\n"))
    };
    if let (Some(expected), Some(actual)) = (texts(expected), texts(actual))
        && let Some((n, (e, a))) = expected.lines().zip(actual.lines()).enumerate().find(|(_, (e, a))| e != a)
    {
        return format!("text line {}:\n    recorded: {e}\n    answered: {a}", n + 1);
    }
    format!("recorded: {expected}\n    answered: {actual}")
}

#[test]
fn it_answers_as_the_typescript_server_did() {
    let recording: Value = serde_json::from_str(&fs::read_to_string(repository().join("recordings/mcp.json")).unwrap()).unwrap();
    let world = World::new("recorded");
    world.sign_in(ADA_TOKEN, "2099-01-01T00:00:00.000Z");
    let host = world.url.trim_start_matches("http://").to_string();
    let started = iso(0);
    let mut mcp = world.start();
    let exchanges = recording["exchanges"].as_array().unwrap();
    let mut differences = Vec::new();
    for (n, exchange) in exchanges.iter().enumerate() {
        let line = match &exchange["line"] {
            Value::String(line) => line.clone(),
            _ => exchange["send"].to_string(),
        };
        mcp.send(&line);
        if exchange["answer"].is_null() {
            continue;
        }
        let answer = normalize(mcp.answer(), &host, &started);
        if answer != exchange["answer"] {
            let sent: String = line.chars().take(200).collect();
            differences.push(format!("exchange {n}, {sent}\n    {}", difference(&exchange["answer"], &answer)));
        }
    }
    let (unread, _) = mcp.finish();
    assert_eq!(unread, "", "answers to messages that have none");
    assert!(
        differences.is_empty(),
        "{} of {} answers differ from recordings/mcp.json:\n{}",
        differences.len(),
        exchanges.len(),
        differences.join("\n")
    );
}

#[test]
fn not_signed_in_until_note_login_and_then_at_once() {
    let world = World::new("not-signed-in");
    let mut mcp = world.start();
    assert_eq!(text(&mcp.call("list_tags", json!({})), true), NOT_SIGNED_IN);
    world.sign_in(ADA_TOKEN, "2099-01-01T00:00:00.000Z");
    assert!(text(&mcp.call("list_tags", json!({})), false).contains("\"name\": \"recipes\""));
    mcp.finish();
}

#[test]
fn a_refused_token_asks_for_note_login_and_its_new_token_counts_at_once() {
    let world = World::new("refused");
    world.sign_in("not-a-token", "2099-01-01T00:00:00.000Z");
    let mut mcp = world.start();
    assert_eq!(text(&mcp.call("get_note", json!({ "id": 1 })), true), REFUSED);
    // Expired by its own date: the renewal is refused.
    world.sign_in("not-a-token", &iso(-60));
    assert_eq!(text(&mcp.call("get_note", json!({ "id": 1 })), true), REFUSED);
    world.sign_in(ADA_TOKEN, "2099-01-01T00:00:00.000Z");
    assert!(text(&mcp.call("get_note", json!({ "id": 1 })), false).contains("\"title\": \"Sourdough starter schedule\""));
    mcp.finish();
}

#[test]
fn a_token_near_its_expiry_is_renewed() {
    let world = World::new("renewal");
    let soon = iso(86_400);
    world.sign_in(ADA_TOKEN, &soon);
    let mut mcp = world.start();
    text(&mcp.call("list_tags", json!({})), false);
    let credentials: Value = serde_json::from_str(&fs::read_to_string(world.credentials_path()).unwrap()).unwrap();
    assert_eq!(credentials["token"], ADA_TOKEN);
    let renewed = credentials["expires_at"].as_str().unwrap();
    assert!(renewed > iso(29 * 86_400).as_str(), "renewed to {renewed}");
    mcp.finish();
}
