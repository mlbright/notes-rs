//! ActionController::RequestForgeryProtection (`load_defaults 8.1`: masked
//! tokens, per-form tokens, origin check), as vectors/session.json records
//! it. The session stores `_csrf_token`, 32 random bytes in URL-safe Base64;
//! forms and the meta tag carry a one-time pad followed by the pad XOR an
//! HMAC-SHA256 of that token (per form: of "path#method"; otherwise of
//! "!real_csrf_token").

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

pub const TOKEN_LENGTH: usize = 32;

const GLOBAL_IDENTIFIER: &str = "!real_csrf_token";

/// `Base64.urlsafe_decode64`: either alphabet's `+/` or `-_`, padding
/// optional when the length is not a multiple of four, strict otherwise.
pub fn urlsafe_decode(s: &str) -> Option<Vec<u8>> {
    let mut text: String = s
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    if !s.ends_with('=') && !s.len().is_multiple_of(4) {
        while !text.len().is_multiple_of(4) {
            text.push('=');
        }
    }
    STANDARD.decode(text).ok()
}

/// `Base64.urlsafe_encode64(bytes, padding: false)`.
pub fn urlsafe_encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// `SecureRandom.urlsafe_base64(32)`: a new stored token.
pub fn generate(random: [u8; TOKEN_LENGTH]) -> String {
    urlsafe_encode(&random)
}

fn hmac(key: &[u8], message: &str) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(message.as_bytes());
    mac.finalize().into_bytes().into()
}

/// The session's token, decoded (`real_csrf_token`).
pub struct Token {
    real: Vec<u8>,
}

impl Token {
    /// None where Rails' decoding raises (a stored token only Rails or the
    /// Port writes, so never in practice).
    pub fn from_stored(stored: &str) -> Option<Token> {
        urlsafe_decode(stored).map(|real| Token { real })
    }

    /// `global_csrf_token`.
    pub fn global(&self) -> [u8; 32] {
        hmac(&self.real, GLOBAL_IDENTIFIER)
    }

    /// `per_form_csrf_token(nil, action_path, method)`.
    pub fn per_form(&self, action_path: &str, method: &str) -> [u8; 32] {
        hmac(&self.real, &format!("{action_path}#{}", method.to_ascii_lowercase()))
    }

    /// `masked_authenticity_token(form_options:)`: per-form when the form
    /// has an action and a method, else global.
    pub fn masked(&self, form: Option<(&str, &str)>, pad: [u8; TOKEN_LENGTH]) -> String {
        let raw = match form {
            Some((action, method)) => self.per_form(&normalize_action_path(action), method),
            None => self.global(),
        };
        mask(&raw, pad)
    }

    /// `valid_authenticity_token?(session, token)` for a request's path and
    /// (overridden) method.
    pub fn valid(&self, submitted: &str, request_path: &str, request_method: &str) -> bool {
        if submitted.is_empty() {
            return false;
        }
        let Some(masked) = urlsafe_decode(submitted) else { return false };
        // fixed_length_secure_compare raises on a length mismatch; generated
        // tokens are 32 bytes, as every unmasked token compared here is.
        let same = |a: &[u8], b: &[u8]| a.len() == b.len() && a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0;
        if masked.len() == TOKEN_LENGTH {
            same(&masked, &self.real)
        } else if masked.len() == TOKEN_LENGTH * 2 {
            let token: Vec<u8> = masked[..TOKEN_LENGTH].iter().zip(&masked[TOKEN_LENGTH..]).map(|(p, e)| p ^ e).collect();
            same(&token, &self.global())
                || same(&token, &self.real)
                || same(&token, &self.per_form(request_path.strip_suffix('/').unwrap_or(request_path), request_method))
        } else {
            false
        }
    }
}

/// `mask_token(raw_token)` with a given one-time pad.
pub fn mask(raw: &[u8; 32], pad: [u8; TOKEN_LENGTH]) -> String {
    let mut masked = pad.to_vec();
    masked.extend(pad.iter().zip(raw).map(|(p, r)| p ^ r));
    urlsafe_encode(&masked)
}

/// `normalize_action_path` for the absolute paths and URLs the app's forms
/// use: the path, without one trailing slash.
pub fn normalize_action_path(action: &str) -> String {
    let path = match action.find("://") {
        Some(i) => {
            let rest = &action[i + 3..];
            rest.find('/').map_or("", |j| &rest[j..])
        }
        None => action,
    };
    let path = path.split(['?', '#']).next().unwrap_or("");
    path.strip_suffix('/').unwrap_or(path).to_string()
}

/// Rails raises InvalidAuthenticityToken for a "null" Origin: the same 422
/// as a failed check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NullOrigin;

/// `valid_request_origin?` with the origin check on: no Origin header, or
/// the request's base URL.
pub fn valid_origin(origin: Option<&str>, base_url: &str) -> Result<bool, NullOrigin> {
    match origin {
        None => Ok(true),
        Some("null") => Err(NullOrigin),
        Some(origin) => Ok(origin == base_url),
    }
}
