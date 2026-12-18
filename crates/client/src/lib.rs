//! The notes API as the command-line clients use it (`note` and `notes-mcp`):
//! the credentials file they share, signing in, keeping the API Token
//! renewed, and the requests.

pub mod credentials;
pub mod terminal;
pub mod time;

use std::fmt;
use std::time::Duration;

use serde_json::{Value, json};

pub use credentials::Credentials;

/// How long a request may take, connecting included.
const TIMEOUT: Duration = Duration::from_secs(30);

/// A token this close to expiring is renewed before it is used.
pub const RENEW_WITHIN: i64 = 7 * 86_400;

/// Why a request failed.
#[derive(Debug, PartialEq)]
pub enum Error {
    /// 401: the server refused the API Token, or the email and password.
    Unauthorized,
    /// 422: what the server found wrong with the request.
    Invalid(Vec<String>),
    /// Any other status that is not a success, with the server's message.
    Status(u16, String),
    /// No usable answer: the server could not be reached or read.
    Transport(String),
    /// The credentials file could not be written.
    File(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unauthorized => write!(f, "the server refused the credentials"),
            Error::Invalid(messages) => write!(f, "{}", messages.join("; ")),
            Error::Status(status, message) => write!(f, "the server answered {status}: {message}"),
            Error::Transport(message) | Error::File(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for Error {}

/// An API Token and when it expires (ISO 8601, UTC).
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub token: String,
    pub expires_at: String,
}

/// A tag of the signed-in user.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

/// The API of one server.
pub struct Client {
    agent: ureq::Agent,
    server: String,
}

impl Client {
    /// `server` is the base address, such as `https://notes.example.com`;
    /// `user_agent` names the program, such as `note/0.1.0`.
    pub fn new(server: &str, user_agent: &str) -> Client {
        let agent =
            ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).user_agent(user_agent).http_status_as_error(false).build().into();
        Client { agent, server: server.trim_end_matches('/').to_string() }
    }

    pub fn server(&self) -> &str {
        &self.server
    }

    /// The address of a note's page.
    pub fn note_url(&self, id: i64) -> String {
        format!("{}/notes/{id}", self.server)
    }

    /// One request to the API, `path` starting at `/api/v1/`: the JSON of a
    /// success, or the error the answer describes.
    pub fn call(&self, method: &str, path: &str, token: Option<&str>, body: Option<&Value>) -> Result<Value, Error> {
        let (status, text) = self.request(method, path, token, body)?;
        answer(status, &text)
    }

    /// One request to the API, `path` starting at `/api/v1/` (its query
    /// included): the status and the body as the server sent them. Every
    /// request asks for JSON, which the server's errors follow too.
    pub fn request(&self, method: &str, path: &str, token: Option<&str>, body: Option<&Value>) -> Result<(u16, String), Error> {
        let url = format!("{}{path}", self.server);
        let bearer = token.map(|t| format!("Bearer {t}"));
        macro_rules! prepare {
            ($builder:expr) => {{
                let builder = $builder.header("Accept", "application/json");
                match &bearer {
                    Some(value) => builder.header("Authorization", value),
                    None => builder,
                }
            }};
        }
        let response = match (method, body) {
            ("GET", None) => prepare!(self.agent.get(&url)).call(),
            ("DELETE", None) => prepare!(self.agent.delete(&url)).call(),
            ("POST", Some(body)) => prepare!(self.agent.post(&url)).send_json(body),
            ("POST", None) => prepare!(self.agent.post(&url)).send_empty(),
            ("PATCH", Some(body)) => prepare!(self.agent.patch(&url)).send_json(body),
            ("PATCH", None) => prepare!(self.agent.patch(&url)).send_empty(),
            _ => return Err(Error::Transport(format!("{method} {path}: not a request this client makes"))),
        };
        let mut response = response.map_err(|e| Error::Transport(format!("could not reach {}: {e}", self.server)))?;
        let text = response.body_mut().read_to_string().map_err(|e| Error::Transport(format!("could not read the answer: {e}")))?;
        Ok((response.status().as_u16(), text))
    }

    /// `POST /api/v1/auth/token`: the user's API Token, renewed (ADR 0007).
    pub fn sign_in(&self, email: &str, password: &str) -> Result<Token, Error> {
        token(self.call("POST", "/api/v1/auth/token", None, Some(&json!({ "email": email, "password": password })))?)
    }

    /// `POST /api/v1/auth/refresh`: the same token with a new expiry.
    pub fn refresh(&self, token: &str) -> Result<Token, Error> {
        self::token(self.call("POST", "/api/v1/auth/refresh", Some(token), None)?)
    }

    pub fn tags(&self, token: &str) -> Result<Vec<Tag>, Error> {
        let value = self.call("GET", "/api/v1/tags", Some(token), None)?;
        let tags = value.as_array().ok_or_else(|| unexpected("the tags are not a list"))?;
        tags.iter()
            .map(|tag| match (tag["id"].as_i64(), tag["name"].as_str()) {
                (Some(id), Some(name)) => Ok(Tag { id, name: name.to_string() }),
                _ => Err(unexpected("a tag has no id or name")),
            })
            .collect()
    }

    /// `POST /api/v1/notes`: the new note's id.
    pub fn create_note(&self, token: &str, note: &Value) -> Result<i64, Error> {
        let created = self.call("POST", "/api/v1/notes", Some(token), Some(note))?;
        created["id"].as_i64().ok_or_else(|| unexpected("the new note has no id"))
    }
}

fn unexpected(what: &str) -> Error {
    Error::Transport(format!("unexpected answer: {what}"))
}

fn token(value: Value) -> Result<Token, Error> {
    match (value["token"].as_str(), value["expires_at"].as_str()) {
        (Some(token), Some(expires_at)) => Ok(Token { token: token.to_string(), expires_at: expires_at.to_string() }),
        _ => Err(unexpected("no token")),
    }
}

/// The JSON of a success, or the error the status and body describe.
fn answer(status: u16, text: &str) -> Result<Value, Error> {
    let value: Option<Value> = serde_json::from_str(text).ok();
    match status {
        200..=299 => value.ok_or_else(|| unexpected("not JSON")),
        401 => Err(Error::Unauthorized),
        422 => Err(Error::Invalid(match value.as_ref().and_then(|v| v["errors"].as_array()) {
            Some(errors) => errors.iter().map(|e| e.as_str().map_or_else(|| e.to_string(), str::to_string)).collect(),
            None => vec![message(value.as_ref(), text)],
        })),
        _ => Err(Error::Status(status, message(value.as_ref(), text))),
    }
}

/// The server's `{"error": ...}`, else the start of the body.
fn message(value: Option<&Value>, text: &str) -> String {
    match value.and_then(|v| v["error"].as_str()) {
        Some(error) => error.to_string(),
        None => text.chars().take(200).collect::<String>().trim().to_string(),
    }
}

/// The signed-in client of one machine: the credentials file and the client
/// for its server.
pub struct Session {
    pub client: Client,
    pub credentials: Credentials,
    pub path: std::path::PathBuf,
}

impl Session {
    /// The session in the credentials file at `path`; `None` when there is
    /// no file (no one has signed in).
    pub fn open(path: &std::path::Path, user_agent: &str) -> std::io::Result<Option<Session>> {
        Ok(credentials::load(path)?.map(|credentials| Session {
            client: Client::new(&credentials.server, user_agent),
            credentials,
            path: path.to_path_buf(),
        }))
    }

    /// Renews the token when it expires within [`RENEW_WITHIN`], and saves
    /// it. An expired or refused token is [`Error::Unauthorized`].
    pub fn renew_if_due(&mut self) -> Result<(), Error> {
        let due = time::parse_utc(&self.credentials.expires_at).is_none_or(|expires| expires - time::now() < RENEW_WITHIN);
        if due {
            let renewed = self.client.refresh(&self.credentials.token)?;
            self.use_token(renewed)?;
        }
        Ok(())
    }

    /// Signs in again with the saved email, and saves the token.
    pub fn sign_in(&mut self, password: &str) -> Result<(), Error> {
        let token = self.client.sign_in(&self.credentials.email, password)?;
        self.use_token(token)
    }

    fn use_token(&mut self, token: Token) -> Result<(), Error> {
        self.credentials.token = token.token;
        self.credentials.expires_at = token.expires_at;
        credentials::save(&self.path, &self.credentials).map_err(|e| Error::File(format!("could not save {}: {e}", self.path.display())))
    }
}
