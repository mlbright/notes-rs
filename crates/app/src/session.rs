//! The Rails session as the HTML controllers use it (decision 5):
//! ActionDispatch::Session::CookieStore under the `_web_session` cookie, the
//! flash (ActionDispatch::Flash), and the CSRF token it holds.
//!
//! Like Rails, the session is loaded on first access, and only a loaded
//! session is written back, with a fresh IV, on every response that completes
//! (an exception page carries no cookie). Keys keep Rails' insertion order:
//! `session_id` first for a new session, the flash where `commit_flash` puts
//! it, and a new `_csrf_token` last, stored when the session is committed.

use rails_compat::csrf;
use rails_compat::message::{CookieCipher, Read};
use rails_compat::time::Timestamp;
use serde_json::{Map, Value};

use crate::web::Failure;

pub const KEY: &str = "_web_session";

/// Fills `buf` from the OS random source.
pub fn random_bytes(buf: &mut [u8]) {
    use std::io::Read as _;
    let mut f = std::fs::File::open("/dev/urandom").expect("the OS random source is available");
    f.read_exact(buf).expect("the OS random source is readable");
}

/// `generate_sid.public_id`: 16 random bytes in hex.
fn generate_sid() -> String {
    let mut bytes = [0_u8; 16];
    random_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// ActionDispatch::Flash::FlashHash.
#[derive(Debug, Default, Clone)]
pub struct Flash {
    flashes: Map<String, Value>,
    discard: Vec<String>,
}

impl Flash {
    /// `from_session_value`: last request's flashes, all marked for discard.
    fn from_session_value(value: Option<&Value>) -> Result<Flash, Failure> {
        let Some(Value::Object(value)) = value else { return Ok(Flash::default()) };
        let Some(Value::Object(flashes)) = value.get("flashes") else { return Err(Failure::Internal) };
        let mut flashes = flashes.clone();
        if let Some(discard) = value.get("discard").filter(|d| !matches!(d, Value::Null | Value::Bool(false))) {
            let Value::Array(discard) = discard else { return Err(Failure::Internal) };
            for key in discard.iter().filter_map(Value::as_str) {
                flashes.shift_remove(key);
            }
        }
        let discard = flashes.keys().cloned().collect();
        Ok(Flash { flashes, discard })
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.flashes.get(key).and_then(Value::as_str)
    }

    /// `flash[key] = value`: shown on the next request.
    pub fn set(&mut self, key: &str, value: &str) {
        self.discard.retain(|k| k != key);
        self.flashes.insert(key.to_string(), Value::String(value.to_string()));
    }

    /// `flash.now[key] = value`: shown on this response only.
    pub fn now(&mut self, key: &str, value: &str) {
        self.flashes.insert(key.to_string(), Value::String(value.to_string()));
        if !self.discard.iter().any(|k| k == key) {
            self.discard.push(key.to_string());
        }
    }

    fn to_session_value(&self) -> Value {
        let keep: Map<String, Value> =
            self.flashes.iter().filter(|(k, _)| !self.discard.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        if keep.is_empty() {
            return Value::Null;
        }
        let mut value = Map::new();
        value.insert("discard".into(), Value::Array(vec![]));
        value.insert("flashes".into(), Value::Object(keep));
        Value::Object(value)
    }
}

/// One request's session.
pub struct Session {
    cipher: CookieCipher,
    cookie_header: Option<Vec<u8>>,
    /// The cookie's data, once read (`unsigned_session_cookie`); replaced
    /// by a reset.
    unpacked: Option<Map<String, Value>>,
    data: Option<Map<String, Value>>,
    /// `request.env[CSRF_TOKEN]`: the stored token this request uses.
    csrf: Option<String>,
    flash: Option<Flash>,
}

impl Session {
    pub fn new(cipher: &CookieCipher, cookie_header: Option<&str>) -> Session {
        Session {
            cipher: cipher.clone(),
            cookie_header: cookie_header.map(|h| h.as_bytes().to_vec()),
            unpacked: None,
            data: None,
            csrf: None,
            flash: None,
        }
    }

    /// `unpacked_cookie_data`, read once.
    fn unpacked(&mut self) -> Result<&Map<String, Value>, Failure> {
        if self.unpacked.is_none() {
            self.unpacked = Some(self.unpacked_cookie_data()?);
        }
        Ok(self.unpacked.as_ref().expect("read above"))
    }

    /// `exists?`: the cookie names a session id. Reading a session that does
    /// not exist gives nil without loading it; writing loads it.
    fn exists(&mut self) -> Result<bool, Failure> {
        Ok(!matches!(self.unpacked()?.get("session_id"), None | Some(Value::Null) | Some(Value::Bool(false))))
    }

    /// `load_session`: the cookie's data with a session id, raising (500)
    /// where Rails does.
    fn load(&mut self) -> Result<&mut Map<String, Value>, Failure> {
        if self.data.is_none() {
            let mut data = self.unpacked()?.clone();
            if matches!(data.get("session_id"), None | Some(Value::Null) | Some(Value::Bool(false))) {
                data.insert("session_id".into(), Value::String(generate_sid()));
            }
            self.data = Some(data);
        }
        Ok(self.data.as_mut().expect("loaded above"))
    }

    fn unpacked_cookie_data(&self) -> Result<Map<String, Value>, Failure> {
        let cookies = rails_compat::message::parse_cookies(self.cookie_header.as_deref());
        let Some((_, value)) = cookies.iter().find(|(name, _)| name == KEY.as_bytes()) else { return Ok(Map::new()) };
        match self.cipher.read(KEY, value.as_deref()) {
            Read::Nil => Ok(Map::new()),
            Read::Value(Value::Object(data)) => Ok(data),
            // `data.stringify_keys!` on anything but a Hash raises.
            Read::Value(_) | Read::Raise => Err(Failure::Internal),
        }
    }

    /// `session[key]` (`load_for_read!`).
    pub fn get(&mut self, key: &str) -> Result<Option<Value>, Failure> {
        if self.data.is_none() && !self.exists()? {
            return Ok(None);
        }
        Ok(self.load()?.get(key).cloned())
    }

    pub fn set(&mut self, key: &str, value: Value) -> Result<(), Failure> {
        self.load()?.insert(key.to_string(), value);
        Ok(())
    }

    /// `reset_session`: a new session id and nothing else, and no CSRF token
    /// for the rest of the request until one is asked for.
    pub fn reset(&mut self) -> Result<(), Failure> {
        self.load()?;
        let mut data = Map::new();
        data.insert("session_id".into(), Value::String(generate_sid()));
        self.unpacked = Some(data);
        self.data = None;
        self.load()?;
        self.csrf = None;
        self.load()?.shift_remove("_csrf_token");
        Ok(())
    }

    /// `real_csrf_token`'s stored form: this request's token, else the
    /// session's, else a new one (stored when the session is committed).
    pub fn csrf_token(&mut self) -> Result<String, Failure> {
        if let Some(token) = &self.csrf {
            return Ok(token.clone());
        }
        let stored = match self.get("_csrf_token")? {
            Some(Value::String(token)) => token,
            Some(Value::Null) | None => {
                let mut random = [0_u8; csrf::TOKEN_LENGTH];
                random_bytes(&mut random);
                csrf::generate(random)
            }
            Some(_) => return Err(Failure::Internal),
        };
        self.csrf = Some(stored.clone());
        Ok(stored)
    }

    pub fn csrf(&mut self) -> Result<csrf::Token, Failure> {
        let stored = self.csrf_token()?;
        csrf::Token::from_stored(&stored).ok_or(Failure::Internal)
    }

    /// A masked token for a form (`(action, method)`) or the meta tag.
    pub fn masked_token(&mut self, form: Option<(&str, &str)>) -> Result<String, Failure> {
        let token = self.csrf()?;
        let mut pad = [0_u8; csrf::TOKEN_LENGTH];
        random_bytes(&mut pad);
        Ok(token.masked(form, pad))
    }

    /// `flash`: loaded from the session on first use.
    pub fn flash(&mut self) -> Result<&mut Flash, Failure> {
        if self.flash.is_none() {
            let value = self.get("flash")?;
            self.flash = Some(Flash::from_session_value(value.as_ref())?);
        }
        Ok(self.flash.as_mut().expect("loaded above"))
    }

    /// The end of the request: `commit_flash`, then `commit_session` (which
    /// first stores the CSRF token). The Set-Cookie header, when the session
    /// was loaded.
    pub fn commit(mut self) -> Result<Option<String>, Failure> {
        if let Some(flash) = self.flash.take() {
            let has_key = self.get("flash")?.is_some() || self.data.as_ref().is_some_and(|d| d.contains_key("flash"));
            if !flash.flashes.is_empty() || has_key {
                let value = flash.to_session_value();
                self.load()?.insert("flash".into(), value);
            }
        }
        if let Some(data) = &mut self.data
            && data.get("flash").is_some_and(Value::is_null)
        {
            data.shift_remove("flash");
        }
        if let Some(token) = self.csrf.take() {
            self.set("_csrf_token", Value::String(token))?;
        }
        let Some(mut data) = self.data.take() else { return Ok(None) };
        data.retain(|_, v| !v.is_null());
        let serialized = rails_compat::json::to_string(&data);
        let mut iv = [0_u8; 12];
        random_bytes(&mut iv);
        let value = rails_compat::message::escape(&self.cipher.seal(KEY, &serialized, iv));
        Ok(Some(format!("{KEY}={value}; path=/; secure; httponly; samesite=lax")))
    }
}

/// `check_session_timeout`'s comparison: the stored `last_seen_at` (a
/// string once it has been through the cookie, compared through
/// `String#to_datetime`) is strictly before `timeout` seconds ago.
pub fn expired(last_seen_at: &Value, timeout_seconds: i64, now: Timestamp) -> Result<bool, Failure> {
    let Value::String(text) = last_seen_at else { return Err(Failure::Internal) };
    let seen = rails_compat::time::parse_iso8601(text).ok_or(Failure::Internal)?;
    let limit = Timestamp { seconds: now.seconds - timeout_seconds, nanos: now.nanos };
    Ok(seen < limit)
}

/// How `Time.current` is stored in the session (ActiveSupport's JSON time).
pub fn time_value(now: Timestamp) -> Value {
    Value::String(now.to_json_string())
}
