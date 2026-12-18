//! `note`: makes a note from the command line and prints its address.

mod args;

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use args::Request;
use notes_client::{Client, Credentials, Error, Session, Tag, credentials, terminal, time};
use serde_json::json;

const USAGE: &str = "\
usage: note [-t TITLE] [-T TAG]... [-p] [--] [TEXT...]
       note login

Makes a note and prints its address. The text is TEXT; without it, standard
input when that is not a terminal; else what you write in $VISUAL or $EDITOR
(vi when neither is set).

  -t, --title TITLE  the note's title
  -T, --tag TAG      a tag you have, by name; repeat it for more tags
  -p, --pin          pin the note
  -h, --help         show this help

Options come before the text: the first word that is not one starts it, and
-- ends them. `note login` asks for the server, your email and password, and
keeps the API Token it gets in ~/.config/notes/credentials. When a note cannot
be made, its text is kept in ~/.local/state/note/ with a command that sends it
again.
";

const USER_AGENT: &str = concat!("note/", env!("CARGO_PKG_VERSION"));

fn main() -> ExitCode {
    let args: Result<Vec<String>, _> = std::env::args_os().skip(1).map(|a| a.into_string()).collect();
    let parsed = args.map_err(|_| "an argument is not UTF-8".to_string()).and_then(|args| args::parse(&args));
    match parsed {
        Err(message) => {
            eprintln!("note: {message} (see note --help)");
            ExitCode::from(2)
        }
        Ok(args::Command::Help) => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(args::Command::Login) => match login() {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("note: {message}");
                ExitCode::FAILURE
            }
        },
        Ok(args::Command::Create(request)) => create(&request),
    }
}

// --- Making a note ----------------------------------------------------------

/// The text of the note, and the editor's file it came from, if it did.
struct Draft {
    text: String,
    file: Option<PathBuf>,
}

fn create(request: &Request) -> ExitCode {
    let draft = match draft(request) {
        Ok(draft) => draft,
        Err(message) => {
            eprintln!("note: {message}");
            return ExitCode::FAILURE;
        }
    };
    let titled = request.title.as_deref().is_some_and(|t| !t.trim().is_empty());
    if draft.text.trim().is_empty() && !titled {
        eprintln!("note: nothing to save: the text is blank and there is no title");
        if let Some(file) = &draft.file {
            let _ = fs::remove_file(file);
        }
        return ExitCode::FAILURE;
    }
    match send(request, &draft.text) {
        Ok(url) => {
            println!("{url}");
            // The editor's file goes only once the note exists.
            if let Some(file) = &draft.file {
                let _ = fs::remove_file(file);
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("note: {message}");
            keep(request, &draft);
            ExitCode::FAILURE
        }
    }
}

/// The text: the words, else standard input when it is not a terminal, else
/// the editor. Input loses one line ending at its end.
fn draft(request: &Request) -> Result<Draft, String> {
    if !request.words.is_empty() {
        return Ok(Draft { text: request.words.join(" "), file: None });
    }
    if !io::stdin().is_terminal() {
        let mut bytes = Vec::new();
        io::stdin().read_to_end(&mut bytes).map_err(|e| format!("could not read standard input: {e}"))?;
        let text = String::from_utf8(bytes).map_err(|_| "standard input is not UTF-8 text".to_string())?;
        return Ok(Draft { text: without_line_end(text), file: None });
    }
    edit()
}

fn without_line_end(mut text: String) -> String {
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }
    text
}

/// Opens $VISUAL, else $EDITOR, else vi, on a new Markdown file, as a shell
/// would run it (so `code --wait` works), and reads what was written.
fn edit() -> Result<Draft, String> {
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(|| "vi".to_string());
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let file = std::env::temp_dir().join(format!("note-{}-{nanos}.md", std::process::id()));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .map_err(|e| format!("could not make a file to edit in {}: {e}", file.display()))?;
    let status = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(&file)
        .status()
        .map_err(|e| format!("could not start the editor ({editor}): {e}"))?;
    if !status.success() {
        return Err(format!("the editor ({editor}) failed; anything written is in {}", file.display()));
    }
    let text = fs::read_to_string(&file).map_err(|e| format!("could not read {}: {e}", file.display()))?;
    Ok(Draft { text: without_line_end(text), file: Some(file) })
}

/// Makes the note, signing in again first if need be: its address.
fn send(request: &Request, text: &str) -> Result<String, String> {
    let path = credentials::path().ok_or("HOME is not set, so there are no credentials")?;
    let mut session = Session::open(&path, USER_AGENT)
        .map_err(|e| format!("could not read {}: {e}", path.display()))?
        .ok_or("not signed in: run `note login`")?;
    let describe = |e: Error| match e {
        Error::Unauthorized => "the server refused your API Token: run `note login`".to_string(),
        e => e.to_string(),
    };
    match session.renew_if_due() {
        Err(Error::Unauthorized) => sign_in_again(&mut session)?,
        other => other.map_err(describe)?,
    }
    let mut note = json!({ "body": text });
    if let Some(title) = &request.title {
        note["title"] = json!(title);
    }
    if request.pin {
        note["pinned"] = json!(true);
    }
    if !request.tags.is_empty() {
        let tags = authorized(&mut session, |client, token| client.tags(token)).map_err(describe)?;
        note["tag_ids"] = json!(tag_ids(&request.tags, &tags)?);
    }
    let id = authorized(&mut session, |client, token| client.create_note(token, &note)).map_err(describe)?;
    Ok(session.client.note_url(id))
}

/// A request, made once more after signing in again if the token is refused.
fn authorized<T>(session: &mut Session, call: impl Fn(&Client, &str) -> Result<T, Error>) -> Result<T, Error> {
    match call(&session.client, &session.credentials.token) {
        Err(Error::Unauthorized) => {
            sign_in_again(session).map_err(Error::Transport)?;
            call(&session.client, &session.credentials.token)
        }
        other => other,
    }
}

/// Asks for the password when someone is at the terminal; otherwise the
/// token's refusal stands.
fn sign_in_again(session: &mut Session) -> Result<(), String> {
    if !terminal::interactive() {
        return Err("your API Token has expired or was refused: run `note login`".into());
    }
    let Credentials { email, server, .. } = session.credentials.clone();
    let password = terminal::read_hidden(&mut io::stdin().lock(), &mut io::stderr(), &format!("Password for {email} at {server}: "))
        .map_err(|e| format!("could not read the password: {e}"))?;
    session.sign_in(&password).map_err(|e| match e {
        Error::Unauthorized => "the server refused that password".to_string(),
        e => e.to_string(),
    })
}

/// The ids of the tags named, matched without regard to case or the spaces
/// around them. A name that matches none is an error: tags are not made here.
fn tag_ids(names: &[String], tags: &[Tag]) -> Result<Vec<i64>, String> {
    let key = |name: &str| name.trim().to_lowercase();
    let mut ids = Vec::new();
    let mut unknown = Vec::new();
    for name in names {
        match tags.iter().find(|tag| key(&tag.name) == key(name)) {
            Some(tag) if !ids.contains(&tag.id) => ids.push(tag.id),
            Some(_) => {}
            None => unknown.push(format!("\"{}\"", name.trim())),
        }
    }
    if unknown.is_empty() {
        return Ok(ids);
    }
    // In the server's order, which is by name.
    let yours: Vec<&str> = tags.iter().map(|t| t.name.trim()).collect();
    let yours = if yours.is_empty() { "you have none".to_string() } else { format!("yours are: {}", yours.join(", ")) };
    Err(format!("no tag is named {} ({yours})", unknown.join(" or ")))
}

// --- Keeping a note that could not be made ----------------------------------

/// Saves the text in the state directory and says how to send it again; if
/// that fails too, the text goes to standard error.
fn keep(request: &Request, draft: &Draft) {
    match save(&draft.text) {
        Ok(path) => {
            let mut command = String::from("note");
            if let Some(title) = &request.title {
                command += &format!(" -t {}", args::quote(title));
            }
            for tag in &request.tags {
                command += &format!(" -T {}", args::quote(tag));
            }
            if request.pin {
                command += " -p";
            }
            command += &format!(" < {}", args::quote(&path.to_string_lossy()));
            eprintln!("note: the text is kept in {}; to send it again:\n  {command}", path.display());
            if let Some(file) = &draft.file {
                let _ = fs::remove_file(file);
            }
        }
        Err(e) => {
            let also = draft.file.as_ref().map(|f| format!(" (it is also in {})", f.display())).unwrap_or_default();
            eprintln!("note: could not keep the text: {e}{also}. Here it is:\n{}", draft.text);
        }
    }
}

/// `$XDG_STATE_HOME/note/`, else `~/.local/state/note/`.
fn state_dir() -> Option<PathBuf> {
    match std::env::var_os("XDG_STATE_HOME").map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => Some(dir.join("note")),
        _ => std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".local/state/note")),
    }
}

/// Writes the text to a new file named for the local time, such as
/// `2026-12-18T134502.md`, ending in the line ending that reading it back
/// takes off.
fn save(text: &str) -> io::Result<PathBuf> {
    let dir = state_dir().ok_or_else(|| io::Error::other("HOME is not set"))?;
    DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let stamp = local_stamp(time::now());
    for n in 1.. {
        let path = dir.join(if n == 1 { format!("{stamp}.md") } else { format!("{stamp}-{n}.md") });
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
            Ok(mut file) => {
                file.write_all(format!("{text}\n").as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("the loop returns")
}

/// `2026-12-18T134502`, in the local time zone.
fn local_stamp(seconds: i64) -> String {
    let t = seconds as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: localtime_r writes the struct when it returns non-null, and it
    // is only read after that.
    let tm = unsafe {
        if libc::localtime_r(&t, tm.as_mut_ptr()).is_null() {
            return format!("{seconds}");
        }
        tm.assume_init()
    };
    format!("{:04}-{:02}-{:02}T{:02}{:02}{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

// --- Signing in -------------------------------------------------------------

/// Asks for the server, email and password, signs in, and saves the
/// credentials. At a terminal the password is not shown; otherwise the three
/// come as lines of standard input.
fn login() -> Result<(), String> {
    let path = credentials::path().ok_or("HOME is not set, so the credentials have nowhere to go")?;
    let current = credentials::load(&path).ok().flatten();
    let interactive = terminal::interactive();
    let mut input = io::stdin().lock();
    let mut ask = |question: &str, default: Option<&str>| -> Result<String, String> {
        if interactive {
            match default {
                Some(default) => eprint!("{question} [{default}]: "),
                None => eprint!("{question}: "),
            }
        }
        let answer = terminal::read_line(&mut input).map_err(|e| format!("could not read the answer: {e}"))?.unwrap_or_default();
        match (answer.trim(), default) {
            ("", Some(default)) => Ok(default.to_string()),
            ("", None) => Err(format!("no {} given", question.to_lowercase())),
            (answer, _) => Ok(answer.to_string()),
        }
    };
    let server = server_address(&ask("Server", current.as_ref().map(|c| c.server.as_str()))?)?;
    let email = ask("Email", current.as_ref().filter(|c| c.server == server).map(|c| c.email.as_str()))?;
    let password = if interactive {
        terminal::read_hidden(&mut input, &mut io::stderr(), "Password: ").map_err(|e| format!("could not read the password: {e}"))?
    } else {
        terminal::read_line(&mut input).map_err(|e| format!("could not read the password: {e}"))?.unwrap_or_default()
    };
    let token = Client::new(&server, USER_AGENT).sign_in(&email, &password).map_err(|e| match e {
        Error::Unauthorized => "the server refused that email and password".to_string(),
        e => e.to_string(),
    })?;
    let credentials = Credentials { server: server.clone(), email: email.clone(), token: token.token, expires_at: token.expires_at };
    credentials::save(&path, &credentials).map_err(|e| format!("could not save {}: {e}", path.display()))?;
    eprintln!("note: signed in to {server} as {email}");
    Ok(())
}

/// `notes.example.com` as `https://notes.example.com`; http:// is kept for a
/// server on this machine.
fn server_address(answer: &str) -> Result<String, String> {
    let answer = answer.trim();
    let (scheme, rest) = answer.split_once("://").unwrap_or(("https", answer));
    let rest = rest.trim_end_matches('/');
    if !matches!(scheme, "https" | "http") || rest.is_empty() || rest.contains(char::is_whitespace) {
        return Err(format!("{answer} is not a server address (such as notes.example.com)"));
    }
    Ok(format!("{scheme}://{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_addresses() {
        assert_eq!(server_address("notes.example.com"), Ok("https://notes.example.com".into()));
        assert_eq!(server_address(" https://notes.example.com/ "), Ok("https://notes.example.com".into()));
        assert_eq!(server_address("http://127.0.0.1:3002"), Ok("http://127.0.0.1:3002".into()));
        assert!(server_address("ftp://notes.example.com").is_err());
        assert!(server_address("https://").is_err());
    }

    #[test]
    fn input_loses_one_line_ending() {
        assert_eq!(without_line_end("a\n\n".into()), "a\n");
        assert_eq!(without_line_end("a\r\n".into()), "a");
        assert_eq!(without_line_end("a".into()), "a");
    }

    #[test]
    fn tags_match_by_name_without_case_or_spaces() {
        let tags = [Tag { id: 1, name: "Work".into() }, Tag { id: 5, name: "home ".into() }];
        let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(tag_ids(&names(&["work", " HOME", "Work"]), &tags), Ok(vec![1, 5]));
        assert_eq!(
            tag_ids(&names(&["work", "travel", "x"]), &tags),
            Err("no tag is named \"travel\" or \"x\" (yours are: Work, home)".into())
        );
        assert_eq!(tag_ids(&names(&["x"]), &[]), Err("no tag is named \"x\" (you have none)".into()));
    }
}
