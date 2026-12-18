//! `note` against the app itself: each test serves a private copy of the
//! synthetic seed (recordings/seed) on an ephemeral port and runs the built
//! program with its own home, config, state and temporary directories.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

use notes::state::{Config, State};
use serde_json::Value;

const ADA: (&str, &str) = ("ada@example.com", "fixture-ada-password");
const ADA_TOKEN: &str = "fixture-token-ada-0000000000000000000000000000000000000000000000000000000001";

/// The app on its own copy of the seed, and a home for `note`.
struct World {
    url: String,
    root: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("note-{name}"));
        let _ = fs::remove_dir_all(&root);
        for dir in ["storage", "home", "config", "state", "tmp"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        fs::copy(repository.join("recordings/seed/production.sqlite3"), root.join("storage/production.sqlite3")).unwrap();
        let state = State::new(Config {
            storage: root.join("storage"),
            // Embedding is not needed: its worker reports the missing model
            // and the notes are saved all the same.
            models: PathBuf::from("/nonexistent"),
            onnxruntime: PathBuf::from("/nonexistent"),
            public: repository.join("public"),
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

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_note"));
        command
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("TMPDIR", self.root.join("tmp"));
        command
    }

    /// `note ARGS` with `input` as standard input.
    fn note(&self, args: &[&str], input: &str) -> Output {
        let mut child = self.command(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }

    fn login(&self, (email, password): (&str, &str)) -> Output {
        self.note(&["login"], &format!("{}\n{email}\n{password}\n", self.url))
    }

    fn credentials_path(&self) -> PathBuf {
        self.root.join("config/notes/credentials")
    }

    fn credentials(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.credentials_path()).unwrap()).unwrap()
    }

    fn write_credentials(&self, token: &str, expires_at: &str) {
        fs::create_dir_all(self.root.join("config/notes")).unwrap();
        let credentials = serde_json::json!({ "server": self.url, "email": ADA.0, "token": token, "expires_at": expires_at });
        fs::write(self.credentials_path(), credentials.to_string()).unwrap();
    }

    /// The files kept in the state directory.
    fn kept(&self) -> Vec<PathBuf> {
        let dir = self.root.join("state/note");
        let mut files: Vec<PathBuf> = fs::read_dir(&dir).map(|d| d.map(|e| e.unwrap().path()).collect()).unwrap_or_default();
        files.sort();
        files
    }

    /// (title, body, pinned, tag names) of a note, from the database.
    fn stored(&self, id: i64) -> (Option<String>, Option<String>, bool, Vec<String>) {
        let db = db::Database::open(&self.root.join("storage"), 1).unwrap();
        db.read(|c| {
            let (title, body, pinned) =
                c.query_row("SELECT title, body, pinned FROM notes WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            let mut tags: Vec<String> = c
                .prepare("SELECT tags.name FROM tags JOIN note_tags ON note_tags.tag_id = tags.id WHERE note_tags.note_id = ?")?
                .query_map([id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            tags.sort();
            Ok::<_, db::rusqlite::Error>((title, body, pinned, tags))
        })
        .unwrap()
    }

    fn note_count(&self) -> i64 {
        let db = db::Database::open(&self.root.join("storage"), 1).unwrap();
        db.read(|c| c.query_row("SELECT count(*) FROM notes", [], |r| r.get(0))).unwrap()
    }

    /// The id in the address `note` printed, which is on this server.
    fn created(&self, output: &Output) -> i64 {
        assert!(output.status.success(), "note failed: {}", String::from_utf8_lossy(&output.stderr));
        let printed = String::from_utf8(output.stdout.clone()).unwrap();
        let id = printed
            .strip_prefix(&format!("{}/notes/", self.url))
            .and_then(|rest| rest.strip_suffix('\n'))
            .unwrap_or_else(|| panic!("printed {printed:?}"));
        id.parse().unwrap()
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// An ISO 8601 UTC time this many seconds from now, as the API writes it.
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

#[test]
fn login_then_a_note_with_a_title_tags_and_a_pin() {
    let world = World::new("basic");
    let login = world.login(ADA);
    assert!(login.status.success(), "{}", stderr(&login));
    assert!(login.stdout.is_empty());

    let credentials = world.credentials();
    assert_eq!(credentials["server"], world.url.as_str());
    assert_eq!(credentials["email"], ADA.0);
    // Ada's token was valid, so signing in returned it (ADR 0007).
    assert_eq!(credentials["token"], ADA_TOKEN);
    assert!(credentials["expires_at"].as_str().unwrap().ends_with('Z'));
    let mode = fs::metadata(world.credentials_path()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(!fs::read_to_string(world.credentials_path()).unwrap().contains(ADA.1), "the password is never kept");

    let output = world.note(&["-t", "Groceries", "-T", "WORK", "--tag", " ÉCRITURE ", "-p", "buy", "milk"], "ignored: arguments win");
    let id = world.created(&output);
    assert_eq!(world.stored(id), (Some("Groceries".into()), Some("buy milk".into()), true, vec!["work".into(), "écriture".into()]));
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
}

#[test]
fn text_from_standard_input_loses_one_line_ending() {
    let world = World::new("stdin");
    world.login(ADA);
    let id = world.created(&world.note(&[], "line one\nline two\n\n"));
    assert_eq!(world.stored(id), (None, Some("line one\nline two\n".into()), false, vec![]));
}

#[test]
fn text_from_the_editor() {
    let world = World::new("editor");
    world.login(ADA);
    let editor = world.root.join("editor.sh");
    fs::write(&editor, "#!/bin/sh\ncase \"$1\" in *.md) ;; *) exit 1 ;; esac\nprintf '# From the editor\\n\\nhello\\n' > \"$1\"\n")
        .unwrap();
    fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();

    // The editor opens only when standard input is a terminal.
    let (_master, slave) = pty();
    let output = world
        .command(&["-t", "Edited"])
        .env("EDITOR", &editor)
        .stdin(Stdio::from(slave))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    let id = world.created(&output);
    assert_eq!(world.stored(id), (Some("Edited".into()), Some("# From the editor\n\nhello".into()), false, vec![]));
    assert_eq!(fs::read_dir(world.root.join("tmp")).unwrap().count(), 0, "the editor's file is removed once the note exists");
}

#[test]
fn blank_text_without_a_title_is_refused() {
    let world = World::new("blank");
    world.login(ADA);
    let before = world.note_count();
    let output = world.note(&[], " \n\n");
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("nothing to save"), "{}", stderr(&output));
    assert_eq!(world.note_count(), before);
    assert!(world.kept().is_empty());
    // A title alone is a note.
    let id = world.created(&world.note(&["-t", "Just a title"], ""));
    assert_eq!(world.stored(id).0.as_deref(), Some("Just a title"));
}

#[test]
fn a_failure_keeps_the_text_with_a_command_that_sends_it_again() {
    let world = World::new("keep");
    world.write_credentials("not-a-token", &iso(20 * 86_400));
    let output = world.note(&["-t", "It's mine", "-T", "home", "-p", "hello", "$HOME"], "");
    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(message.contains("run `note login`"), "{message}");

    let kept = world.kept();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let name = kept[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.len() == "2026-12-18T134502.md".len() && name.ends_with(".md") && name.as_bytes()[10] == b'T', "{name}");
    assert_eq!(fs::read_to_string(&kept[0]).unwrap(), "hello $HOME\n");
    assert_eq!(fs::metadata(&kept[0]).unwrap().permissions().mode() & 0o777, 0o600);
    let command = message.lines().last().unwrap().trim().to_string();
    assert_eq!(command, format!("note -t 'It'\\''s mine' -T home -p < {}", kept[0].display()));

    // Once signed in, the command as printed sends it.
    world.login(ADA);
    let bin = Path::new(env!("CARGO_BIN_EXE_note")).parent().unwrap();
    let output = Command::new("/bin/sh")
        .args(["-c", &command])
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("HOME", world.root.join("home"))
        .env("XDG_CONFIG_HOME", world.root.join("config"))
        .env("XDG_STATE_HOME", world.root.join("state"))
        .output()
        .unwrap();
    let id = world.created(&output);
    assert_eq!(world.stored(id), (Some("It's mine".into()), Some("hello $HOME".into()), true, vec!["home".into()]));
}

#[test]
fn an_unknown_tag_makes_nothing() {
    let world = World::new("unknown-tag");
    world.login(ADA);
    let before = world.note_count();
    let output = world.note(&["-T", "work", "-T", "travel", "x"], "");
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("no tag is named \"travel\" (yours are: home, recipes, work, écriture)"), "{}", stderr(&output));
    assert_eq!(world.note_count(), before);
    assert_eq!(world.kept().len(), 1);
}

#[test]
fn the_servers_refusal_is_shown() {
    let world = World::new("too-long");
    world.login(ADA);
    let output = world.note(&[], &"x".repeat(32_769));
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("note: Body is too long (maximum is 32768 characters)"), "{}", stderr(&output));
    assert_eq!(world.kept().len(), 1);
}

#[test]
fn a_token_near_its_expiry_is_renewed() {
    let world = World::new("renew");
    world.write_credentials(ADA_TOKEN, &iso(86_400));
    world.created(&world.note(&["renewed"], ""));
    let credentials = world.credentials();
    assert_eq!(credentials["token"], ADA_TOKEN);
    let expires = credentials["expires_at"].as_str().unwrap().to_string();
    assert!(expires > iso(29 * 86_400), "{expires}");
    assert_eq!(fs::metadata(world.credentials_path()).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn an_expired_token_needs_a_login_when_no_one_is_at_the_terminal() {
    let world = World::new("expired");
    world.write_credentials("a-token-that-has-expired", &iso(-60));
    let output = world.note(&["too late"], "");
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("expired or was refused: run `note login`"), "{}", stderr(&output));
    assert_eq!(world.kept().len(), 1);
}

#[test]
fn an_expired_token_asks_for_the_password_at_a_terminal() {
    let world = World::new("relogin");
    world.write_credentials("a-token-that-has-expired", &iso(-60));
    let (mut master, slave) = pty();
    let child = world
        .command(&["signed", "in", "again"])
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let shown = Arc::new(Mutex::new(String::new()));
    let reader = {
        let shown = shown.clone();
        let mut master = master.try_clone().unwrap();
        std::thread::spawn(move || {
            let mut chunk = [0_u8; 256];
            while let Ok(n) = master.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                shown.lock().unwrap().push_str(&String::from_utf8_lossy(&chunk[..n]));
            }
        })
    };
    let prompt = format!("Password for {} at {}: ", ADA.0, world.url);
    for _ in 0..200 {
        if shown.lock().unwrap().contains(&prompt) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(shown.lock().unwrap().contains(&prompt), "{:?}", shown.lock().unwrap());
    master.write_all(format!("{}\n", ADA.1).as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    drop(master);
    // The reader stops once the program's side of the terminal is closed.
    reader.join().unwrap();
    let id = world.created(&output);
    assert_eq!(world.stored(id).1.as_deref(), Some("signed in again"));
    assert_eq!(world.credentials()["token"], ADA_TOKEN, "the account's valid token, saved");
    assert!(!shown.lock().unwrap().contains(ADA.1), "the password was shown");
}

#[test]
fn not_signed_in() {
    let world = World::new("signed-out");
    let output = world.note(&["hello"], "");
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("not signed in: run `note login`"), "{}", stderr(&output));
    assert_eq!(world.kept().len(), 1);
}

#[test]
fn a_wrong_password_saves_nothing() {
    let world = World::new("wrong-password");
    let output = world.login((ADA.0, "wrong"));
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("refused that email and password"), "{}", stderr(&output));
    assert!(!world.credentials_path().exists());
}

#[test]
fn help_and_usage_mistakes() {
    let world = World::new("usage");
    let help = world.note(&["--help"], "");
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).starts_with("usage: note [-t TITLE]"));
    let wrong = world.note(&["-x", "text"], "");
    assert_eq!(wrong.status.code(), Some(2));
    assert_eq!(stderr(&wrong), "note: unknown option -x (see note --help)\n");
    assert!(world.kept().is_empty());
}

/// (the side a terminal emulator holds, the side a program reads)
fn pty() -> (File, File) {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: openpty writes two descriptors when it returns 0; each is
    // owned by exactly one File below.
    unsafe {
        assert_eq!(libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()), 0);
        (File::from_raw_fd(master), File::from_raw_fd(slave))
    }
}
