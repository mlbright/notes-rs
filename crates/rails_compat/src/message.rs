//! Rails' encrypted cookies (ActionDispatch::Cookies::EncryptedKeyRotatingCookieJar
//! with ActiveSupport::MessageEncryptor, `load_defaults 8.1`), as the
//! `_web_session` cookie uses them (vectors/session.json):
//!
//! - the key: PBKDF2-HMAC-SHA256 of `secret_key_base` with the salt
//!   "authenticated encrypted cookie", 1000 iterations, 32 bytes;
//! - the value: `base64(ciphertext)--base64(iv)--base64(auth_tag)`, strict
//!   Base64, AES-256-GCM with a 12-byte IV and empty associated data;
//! - the plaintext: the legacy metadata envelope (the jar's NullSerializer is
//!   not an envelope serializer), `{"_rails":{"message":base64(json),"exp":null,"pur":"cookie.NAME"}}`.
//!
//! Reading follows the jar: with the purpose, then without it; a value the
//! encryptor rejects reads as nil, while the errors Rails does not rescue
//! (an IV of the wrong length) are reported so the caller answers 500.
//!
//! Known difference: Rails also accepts AES-256-CBC/HMAC-SHA1 cookies, the
//! format of Rails before 5.2. This app was created on Rails 8 and has never
//! issued one, so the Port reads them as no cookie (one vector is labelled).

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;

/// `Rails.application.config.action_dispatch.authenticated_encrypted_cookie_salt`.
pub const COOKIE_SALT: &str = "authenticated encrypted cookie";

/// ActiveSupport::KeyGenerator: PBKDF2-HMAC-SHA256.
pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    for (block, chunk) in out.chunks_mut(32).enumerate() {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(password).expect("HMAC takes any key length");
        mac.update(salt);
        mac.update(&(block as u32 + 1).to_be_bytes());
        let mut u = mac.finalize().into_bytes();
        let mut t = u;
        for _ in 1..iterations {
            let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(password).expect("HMAC takes any key length");
            mac.update(&u);
            u = mac.finalize().into_bytes();
            for (t, u) in t.iter_mut().zip(u.iter()) {
                *t ^= u;
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
}

/// What reading a cookie gives.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// The deserialized value (JSON `null` reads as `Nil`).
    Value(Value),
    Nil,
    /// Rails raises: the request fails with 500.
    Raise,
}

/// `throw :invalid_message_*`: the encryptor rejects the message.
struct Invalid;

/// An exception Rails does not rescue.
struct Raised;

#[derive(Clone)]
pub struct CookieCipher {
    cipher: Aes256Gcm,
}

/// Ruby's `str[start, len]` on bytes: a negative start counts from the end;
/// nil when the start falls outside the string.
fn ruby_slice(s: &[u8], start: isize, len: isize) -> Option<&[u8]> {
    let n = s.len() as isize;
    let start = if start < 0 { start + n } else { start };
    if start < 0 || start > n || len < 0 {
        return None;
    }
    let end = (start + len).min(n);
    Some(&s[start as usize..end as usize])
}

/// `Base64.strict_decode64`.
fn strict_decode(s: Option<&[u8]>) -> Result<Vec<u8>, Invalid> {
    STANDARD.decode(s.ok_or(Invalid)?).map_err(|_| Invalid)
}

impl CookieCipher {
    pub fn new(secret_key_base: &str) -> CookieCipher {
        let mut key = [0_u8; 32];
        pbkdf2_sha256(secret_key_base.as_bytes(), COOKIE_SALT.as_bytes(), 1000, &mut key);
        CookieCipher::from_key(&key)
    }

    pub fn from_key(key: &[u8; 32]) -> CookieCipher {
        CookieCipher { cipher: Aes256Gcm::new(key.into()) }
    }

    /// MessageEncryptor#decrypt: the plaintext of `ct--iv--tag`.
    fn decrypt(&self, message: &[u8]) -> Result<Result<Vec<u8>, Invalid>, Raised> {
        // extract_parts, from the right: the tag (24 characters), then the IV
        // (16), each after a "--"; what is left is the ciphertext.
        let n = message.len() as isize;
        let tag_at = n - 24;
        if ruby_slice(message, tag_at - 2, 2) != Some(b"--") {
            return Ok(Err(Invalid));
        }
        let tag = ruby_slice(message, tag_at, 24);
        let rindex = n - 26;
        let iv_at = rindex - 16;
        if ruby_slice(message, iv_at - 2, 2) != Some(b"--") {
            return Ok(Err(Invalid));
        }
        let iv = ruby_slice(message, iv_at, 16);
        let ct = ruby_slice(message, 0, n - 44);
        let (ct, iv, tag) = match (strict_decode(ct), strict_decode(iv), strict_decode(tag)) {
            (Ok(ct), Ok(iv), Ok(tag)) => (ct, iv, tag),
            _ => return Ok(Err(Invalid)),
        };
        if tag.len() != 16 {
            return Ok(Err(Invalid));
        }
        // OpenSSL's `iv=` raises ArgumentError for any other length.
        let Ok(iv) = <[u8; 12]>::try_from(iv) else {
            return Err(Raised);
        };
        let mut sealed = ct;
        sealed.extend_from_slice(&tag);
        Ok(self.cipher.decrypt(&Nonce::from(iv), Payload { msg: &sealed, aad: b"" }).map_err(|_| Invalid))
    }

    /// `deserialize_with_metadata` with the NullSerializer: the serialized
    /// value inside the envelope, checked against the purpose.
    fn unwrap(plaintext: &[u8], purpose: Option<&str>) -> Result<Result<Vec<u8>, Invalid>, Raised> {
        if !plaintext.starts_with(br#"{"_rails":{"message":"#) {
            return Ok(if purpose.is_some() { Err(Invalid) } else { Ok(plaintext.to_vec()) });
        }
        let Ok(envelope) = serde_json::from_slice::<Value>(plaintext) else { return Ok(Err(Invalid)) };
        let Some(hash) = envelope.get("_rails").and_then(Value::as_object) else { return Err(Raised) };
        match hash.get("exp") {
            None | Some(Value::Null) | Some(Value::Bool(false)) => {}
            Some(Value::String(exp)) => {
                let expiry = crate::time::parse_iso8601(exp).ok_or(Raised)?;
                if crate::time::Timestamp::now() >= expiry {
                    return Ok(Err(Invalid));
                }
            }
            Some(_) => return Err(Raised),
        }
        let pur = match hash.get("pur") {
            None | Some(Value::Null) => "",
            Some(Value::String(p)) => p.as_str(),
            Some(_) => return Ok(Err(Invalid)),
        };
        if pur != purpose.unwrap_or("") {
            return Ok(Err(Invalid));
        }
        let message = hash.get("message").and_then(Value::as_str).map(str::as_bytes);
        Ok(strict_decode(message))
    }

    /// One `parse(name, data, purpose:)` of the encrypted jar, then the
    /// JSON serializer's load.
    fn parse(&self, value: &[u8], purpose: Option<&str>) -> Result<Option<Value>, Raised> {
        let plaintext = match self.decrypt(value)? {
            Ok(p) => p,
            Err(Invalid) => return Ok(None),
        };
        let serialized = match Self::unwrap(&plaintext, purpose)? {
            Ok(s) => s,
            Err(Invalid) => return Ok(None),
        };
        // Ruby's JSON parser accepts invalid UTF-8 inside strings; the value
        // then fails when the session is written back.
        match std::str::from_utf8(&serialized) {
            Ok(text) => Ok(serde_json::from_str::<Value>(text).ok().filter(|v| !v.is_null())),
            Err(_) => {
                let lossy = String::from_utf8_lossy(&serialized);
                if serde_json::from_str::<Value>(&lossy).is_ok() { Err(Raised) } else { Ok(None) }
            }
        }
    }

    /// `cookies.encrypted[name]` for the value Rack unescaped from the
    /// Cookie header (None when the cookie has no `=`).
    pub fn read(&self, name: &str, value: Option<&[u8]>) -> Read {
        let Some(value) = value else { return Read::Nil };
        let purpose = format!("cookie.{name}");
        let first = match self.parse(value, Some(&purpose)) {
            Err(Raised) => return Read::Raise,
            Ok(v) => v,
        };
        let result = match first {
            Some(v) => Some(v),
            None => match self.parse(value, None) {
                Err(Raised) => return Read::Raise,
                Ok(v) => v,
            },
        };
        match result {
            Some(v) => Read::Value(v),
            None => Read::Nil,
        }
    }

    /// `cookies.encrypted[name] = json`: the cookie value before escaping,
    /// for a serialized (JSON) value and a fresh 12-byte IV.
    pub fn seal(&self, name: &str, serialized: &str, iv: [u8; 12]) -> String {
        let message = STANDARD.encode(serialized.as_bytes());
        let envelope = format!(r#"{{"_rails":{{"message":"{message}","exp":null,"pur":"cookie.{name}"}}}}"#);
        let sealed = self
            .cipher
            .encrypt(&Nonce::from(iv), Payload { msg: envelope.as_bytes(), aad: b"" })
            .expect("AES-GCM encryption does not fail");
        let (ct, tag) = sealed.split_at(sealed.len() - 16);
        format!("{}--{}--{}", STANDARD.encode(ct), STANDARD.encode(iv), STANDARD.encode(tag))
    }
}

/// `Rack::Utils.escape` (URI.encode_www_form_component): the cookie value as
/// written in Set-Cookie.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3 / 2);
    for &b in s.as_bytes() {
        match b {
            b'*' | b'-' | b'.' | b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `URI.decode_www_form_component`: None when a `%` is not followed by two
/// hex digits (Rack then keeps the raw value).
pub fn unescape(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'%' => {
                let hex = s.get(i + 1..i + 3)?;
                let text = std::str::from_utf8(hex).ok()?;
                if !hex.iter().all(u8::is_ascii_hexdigit) {
                    return None;
                }
                out.push(u8::from_str_radix(text, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    Some(out)
}

/// `Rack::Utils.parse_cookies_header`: split on `;` and following spaces,
/// first occurrence of a name wins, values unescaped (raw when the escape is
/// invalid); a pair without `=` has no value.
pub fn parse_cookies(header: Option<&[u8]>) -> Vec<(Vec<u8>, Option<Vec<u8>>)> {
    let mut cookies: Vec<(Vec<u8>, Option<Vec<u8>>)> = Vec::new();
    let Some(header) = header else { return cookies };
    let mut pieces = Vec::new();
    let mut rest = header;
    while let Some(i) = rest.iter().position(|&b| b == b';') {
        pieces.push(&rest[..i]);
        rest = &rest[i + 1..];
        let spaces = rest.iter().take_while(|&&b| b == b' ').count();
        rest = &rest[spaces..];
    }
    pieces.push(rest);
    while pieces.last().is_some_and(|p| p.is_empty()) {
        pieces.pop();
    }
    for piece in pieces {
        if piece.is_empty() {
            continue;
        }
        let (name, value) = match piece.iter().position(|&b| b == b'=') {
            Some(i) => (&piece[..i], Some(&piece[i + 1..])),
            None => (piece, None),
        };
        if cookies.iter().any(|(n, _)| n == name) {
            continue;
        }
        let value = value.map(|v| unescape(v).unwrap_or_else(|| v.to_vec()));
        cookies.push((name.to_vec(), value));
    }
    cookies
}

/// `ActiveStorage.verifier` (MessageVerifier, HMAC-SHA1, strict Base64,
/// JSON envelope with metadata) for signed blob ids and keys.
#[derive(Clone)]
pub struct ActiveStorageVerifier {
    key: [u8; 64],
}

impl ActiveStorageVerifier {
    pub fn new(secret_key_base: &str) -> ActiveStorageVerifier {
        let mut key = [0_u8; 64];
        pbkdf2_sha256(secret_key_base.as_bytes(), b"ActiveStorage", 1000, &mut key);
        ActiveStorageVerifier { key }
    }

    fn digest(&self, data: &str) -> String {
        let mut mac = <Hmac<sha1::Sha1> as KeyInit>::new_from_slice(&self.key).expect("HMAC takes any key length");
        mac.update(data.as_bytes());
        mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// `blob.signed_id`: the id with purpose "blob_id" and no expiry.
    pub fn signed_blob_id(&self, id: i64) -> String {
        let data = STANDARD.encode(format!(r#"{{"_rails":{{"data":{id},"pur":"blob_id"}}}}"#));
        let digest = self.digest(&data);
        format!("{data}--{digest}")
    }
}

/// `ActiveStorage::Filename#sanitized`: stripped, with characters unsafe in
/// file names replaced by "-".
pub fn sanitize_filename(name: &str) -> String {
    let stripped = name.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r' | '\0'));
    stripped
        .chars()
        .map(|c| {
            if matches!(c, '\u{202E}' | '%' | '$' | '|' | ':' | ';' | '/' | '<' | '>' | '?' | '*' | '"' | '\t' | '\r' | '\n' | '\\') {
                '-'
            } else {
                c
            }
        })
        .collect()
}

/// Journey's path escaping for a route segment: everything but unreserved
/// characters, sub-delimiters, ":" and "@" as %XX.
pub fn escape_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for &b in segment.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `rails_blob_path(attachment, disposition: :attachment)`.
pub fn blob_path(verifier: &ActiveStorageVerifier, blob_id: i64, filename: &str) -> String {
    format!(
        "/rails/active_storage/blobs/redirect/{}/{}?disposition=attachment",
        verifier.signed_blob_id(blob_id),
        escape_path_segment(&sanitize_filename(filename))
    )
}

impl ActiveStorageVerifier {
    /// `verifier.verified(message, purpose:)`: the data inside a valid,
    /// unexpired message for the purpose, else None.
    pub fn verified(&self, message: &str, purpose: &str) -> Option<Value> {
        let i = message.rfind("--")?;
        let (data, digest) = (&message[..i], &message[i + 2..]);
        let expected = self.digest(data);
        if expected.len() != digest.len() || expected.bytes().zip(digest.bytes()).fold(0_u8, |acc, (a, b)| acc | (a ^ b)) != 0 {
            return None;
        }
        let json = STANDARD.decode(data).ok()?;
        let envelope: Value = serde_json::from_slice(&json).ok()?;
        let rails = envelope.get("_rails")?.as_object()?;
        if let Some(exp) = rails.get("exp").and_then(Value::as_str) {
            let expiry = crate::time::parse_iso8601(exp)?;
            if crate::time::Timestamp::now() >= expiry {
                return None;
            }
        }
        if rails.get("pur").and_then(Value::as_str).unwrap_or("") != purpose {
            return None;
        }
        rails.get("data").cloned()
    }

    /// `verifier.generate(data, expires_at:, purpose:)` for JSON data
    /// already encoded as ActiveSupport encodes it.
    pub fn generate(&self, data_json: &str, expires_at: crate::time::Timestamp, purpose: &str) -> String {
        let envelope = format!(r#"{{"_rails":{{"data":{data_json},"exp":"{}","pur":"{purpose}"}}}}"#, expires_at.to_json_string());
        let data = STANDARD.encode(envelope);
        let digest = self.digest(&data);
        format!("{data}--{digest}")
    }
}

/// `I18n.transliterate`: non-ASCII characters by I18n's approximations,
/// else "?".
pub fn transliterate(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            match crate::transliterate::APPROXIMATIONS.binary_search_by_key(&c, |(k, _)| *k) {
                Ok(i) => out.push_str(crate::transliterate::APPROXIMATIONS[i].1),
                Err(_) => out.push('?'),
            }
        }
    }
    out
}

fn percent_escape(s: &str, keep: impl Fn(u8) -> bool) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        let mut buf = [0_u8; 4];
        let bytes = ch.encode_utf8(&mut buf).as_bytes();
        if bytes.len() == 1 && keep(bytes[0]) {
            out.push(ch);
        } else {
            for b in bytes {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// ActionDispatch::Http::ContentDisposition.format.
pub fn content_disposition(disposition: &str, filename: &str) -> String {
    let traditional = |b: u8| b == b' ' || b.is_ascii_alphanumeric() || b"!#$+.^_`|~-".contains(&b);
    let rfc5987 = |b: u8| b.is_ascii_alphanumeric() || b"!#$&+.^_`|~-".contains(&b);
    format!(
        "{disposition}; filename=\"{}\"; filename*=UTF-8''{}",
        percent_escape(&transliterate(filename), traditional),
        percent_escape(filename, rfc5987)
    )
}
