//! Request parameters as the Reference builds `params`, behind Thruster:
//!
//! 1. Thruster (Go's reverse proxy) rewrites a query string containing `;` or
//!    an invalid `%` escape: pairs that do not parse are dropped and the rest
//!    re-encoded with sorted keys ([`clean_query`]).
//! 2. Rack 3.2 parses the query string and form bodies
//!    (`QueryParser#_normalize_params`), Rails' JSON parser JSON bodies.
//! 3. ActionDispatch rejects invalid UTF-8 and removes nils from arrays
//!    (deep_munge), then merges: body parameters, overridden by query
//!    parameters, overridden by path parameters.
//!
//! Checked against vectors/params.json.

use std::fmt::Write;

/// A parameter value, as Ruby sees it after Rack or JSON parsing.
#[derive(Clone, Debug, PartialEq)]
pub enum Param {
    Nil,
    Str(String),
    Int(i64),
    /// An Integer too large for i64, as its decimal digits.
    BigInt(String),
    Float(f64),
    Bool(bool),
    Arr(Vec<Param>),
    Hash(Vec<(String, Param)>),
    /// A multipart file part (ActionDispatch::Http::UploadedFile).
    File(std::sync::Arc<Upload>),
}

/// An uploaded file: the part's filename (its last path segment, as raw
/// bytes, which Rails tags UTF-8 whether or not they are), declared type and
/// data.
#[derive(Debug, PartialEq)]
pub struct Upload {
    pub filename: Vec<u8>,
    pub content_type: Option<String>,
    pub data: Vec<u8>,
}

impl Upload {
    /// `ActiveStorage::Filename#sanitized`: invalid UTF-8 replaced, then
    /// stripped and unsafe characters replaced.
    pub fn sanitized_filename(&self) -> String {
        rails_compat::message::sanitize_filename(&String::from_utf8_lossy(&self.filename))
    }
}

impl Param {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Param::Str(s) => Some(s),
            _ => None,
        }
    }

    /// ActiveSupport's `blank?`.
    pub fn is_blank(&self) -> bool {
        match self {
            Param::Nil | Param::Bool(false) => true,
            Param::Str(s) => rails_compat::ruby::is_blank(s),
            Param::Arr(a) => a.is_empty(),
            Param::Hash(h) => h.is_empty(),
            Param::Int(_) | Param::BigInt(_) | Param::Float(_) | Param::Bool(true) | Param::File(_) => false,
        }
    }

    /// Ruby's `to_s`.
    pub fn to_ruby_s(&self) -> String {
        match self {
            Param::Nil => String::new(),
            Param::Str(s) => s.clone(),
            other => other.inspect(),
        }
    }

    /// Ruby's `inspect` (3.4 and later: `{"a" => "b"}`).
    pub fn inspect(&self) -> String {
        match self {
            Param::Nil => "nil".into(),
            Param::Str(s) => inspect_string(s),
            Param::Int(n) => n.to_string(),
            Param::BigInt(digits) => digits.clone(),
            Param::Float(f) => ruby_float(*f),
            Param::Bool(b) => b.to_string(),
            Param::Arr(items) => format!("[{}]", items.iter().map(Param::inspect).collect::<Vec<_>>().join(", ")),
            Param::File(_) => "#<ActionDispatch::Http::UploadedFile>".into(),
            Param::Hash(pairs) if pairs.is_empty() => "{}".into(),
            Param::Hash(pairs) => {
                let inner: Vec<String> = pairs.iter().map(|(k, v)| format!("{} => {}", inspect_string(k), v.inspect())).collect();
                format!("{{{}}}", inner.join(", "))
            }
        }
    }

    fn get(&self, key: &str) -> Option<&Param> {
        match self {
            Param::Hash(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// Ruby's `Float#to_s`: shortest round-trip digits, exponent form outside
/// 1e-4..1e16.
pub fn ruby_float(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    if (1e-4..1e16).contains(&f.abs()) {
        let s = format!("{f}");
        return if s.contains('.') { s } else { format!("{s}.0") };
    }
    let s = format!("{f:e}");
    let (mantissa, exponent) = s.split_once('e').expect("exponent form");
    let mantissa = if mantissa.contains('.') { mantissa.to_string() } else { format!("{mantissa}.0") };
    let exponent: i32 = exponent.parse().expect("integer exponent");
    format!("{mantissa}e{}{:02}", if exponent < 0 { '-' } else { '+' }, exponent.abs())
}

/// Ruby's `String#inspect` for UTF-8 strings.
pub fn inspect_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0C}' => out.push_str("\\f"),
            '\u{0B}' => out.push_str("\\v"),
            '\u{08}' => out.push_str("\\b"),
            '\u{07}' => out.push_str("\\a"),
            '\u{1B}' => out.push_str("\\e"),
            '#' if matches!(chars.peek(), Some('{' | '$' | '@')) => out.push_str("\\#"),
            c if (c as u32) < 0x20 || c == '\u{7F}' => {
                let _ = write!(out, "\\x{:02X}", c as u32);
            }
            c if c.is_control() || matches!(c as u32, 0x2028 | 0x2029 | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0xFEFF) => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Request parameters, in Ruby Hash order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Params(pub Vec<(String, Param)>);

impl Params {
    pub fn get(&self, key: &str) -> Option<&Param> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Param::as_str)
    }

    /// `params[key].blank?`
    pub fn blank(&self, key: &str) -> bool {
        self.get(key).is_none_or(Param::is_blank)
    }

    /// `params[key].presence`
    pub fn presence(&self, key: &str) -> Option<&Param> {
        self.get(key).filter(|p| !p.is_blank())
    }

    /// Ruby's `Hash#merge`: a key already present keeps its position and
    /// takes the new value; new keys are appended.
    pub fn merge(&mut self, other: Params) {
        for (key, value) in other.0 {
            insert(&mut self.0, key, value);
        }
    }
}

fn insert(pairs: &mut Vec<(String, Param)>, key: String, value: Param) {
    match pairs.iter_mut().find(|(k, _)| *k == key) {
        Some((_, existing)) => *existing = value,
        None => pairs.push((key, value)),
    }
}

/// Why a request's parameters could not be read: Rails answers 400.
#[derive(Debug, PartialEq, Eq)]
pub enum BadRequest {
    /// ActionController::BadRequest (bad escapes, types or encoding).
    Invalid,
    /// ActionDispatch::Http::Parameters::ParseError (a body that does not parse).
    Parse,
    /// An error Rails does not rescue as a bad request (a multipart body
    /// Rack's parser raises on): 500.
    Raise,
}

/// Rack's `param_depth_limit`, which binds form bodies: Rails expands them
/// with Rack's parser before its own (whose limit is 100).
const BODY_DEPTH_LIMIT: usize = 32;
/// ActionDispatch::ParamBuilder's limit, for query strings.
const QUERY_DEPTH_LIMIT: usize = 100;

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// Bytes of a form-encoded component: `+` is a space, `%XX` a byte; `None`
/// for an invalid escape.
fn form_bytes(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                out.push(hex(*bytes.get(i + 1)?)? * 16 + hex(*bytes.get(i + 2)?)?);
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    Some(out)
}

/// Rack's unescape, then ActionDispatch's UTF-8 check.
fn unescape(s: &str) -> Result<String, BadRequest> {
    String::from_utf8(form_bytes(s).ok_or(BadRequest::Invalid)?).map_err(|_| BadRequest::Invalid)
}

/// Thruster's query cleaning (Go's httputil.ReverseProxy cleanQueryParams):
/// a query with `;` or an invalid escape is parsed by url.ParseQuery, which
/// drops pairs it cannot read, and re-encoded by url.Values.Encode.
pub fn clean_query(query: &str) -> String {
    let b = query.as_bytes();
    let mut i = 0;
    let mut dirty = false;
    while i < b.len() {
        match b[i] {
            b';' => {
                dirty = true;
                break;
            }
            b'%' if i + 2 >= b.len() || hex(b[i + 1]).is_none() || hex(b[i + 2]).is_none() => {
                dirty = true;
                break;
            }
            b'%' => i += 3,
            _ => i += 1,
        }
    }
    if !dirty {
        return query.to_string();
    }
    let mut values: Vec<(Vec<u8>, Vec<Vec<u8>>)> = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() || pair.contains(';') {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let (Some(key), Some(value)) = (form_bytes(key), form_bytes(value)) else { continue };
        match values.iter_mut().find(|(k, _)| *k == key) {
            Some((_, list)) => list.push(value),
            None => values.push((key, vec![value])),
        }
    }
    values.sort_by(|a, b| a.0.cmp(&b.0));
    let escape = |bytes: &[u8]| -> String {
        let mut out = String::new();
        for &c in bytes {
            match c {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(c as char),
                b' ' => out.push('+'),
                _ => {
                    let _ = write!(out, "%{c:02X}");
                }
            }
        }
        out
    };
    let mut parts = Vec::new();
    for (key, list) in &values {
        for value in list {
            parts.push(format!("{}={}", escape(key), escape(value)));
        }
    }
    parts.join("&")
}

/// Rack::QueryParser#parse_nested_query with `&` separators.
pub fn parse_query(query: &str) -> Result<Params, BadRequest> {
    parse_pairs(query, QUERY_DEPTH_LIMIT)
}

/// A URL-encoded form body: Rack drops one trailing NUL (for Safari).
fn parse_form(body: &[u8]) -> Result<Params, BadRequest> {
    let body = body.strip_suffix(b"\0").unwrap_or(body);
    let text = std::str::from_utf8(body).map_err(|_| BadRequest::Invalid)?;
    parse_pairs(text, BODY_DEPTH_LIMIT)
}

fn parse_pairs(query: &str, limit: usize) -> Result<Params, BadRequest> {
    let mut params: Vec<(String, Param)> = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = match pair.split_once('=') {
            Some((k, v)) => (unescape(k)?, Param::Str(unescape(v)?)),
            None => (unescape(pair)?, Param::Nil),
        };
        normalize(&mut params, Some(&key), value, 0, limit)?;
    }
    Ok(Params(params.into_iter().map(|(k, v)| (k, munge(v))).collect()))
}

/// Rack 3.2's `_normalize_params`.
fn normalize(
    params: &mut Vec<(String, Param)>,
    name: Option<&str>,
    value: Param,
    depth: usize,
    limit: usize,
) -> Result<Option<Param>, BadRequest> {
    if depth >= limit {
        return Err(BadRequest::Invalid);
    }
    let name = name.unwrap_or("");
    let (k, after): (String, String) = if depth == 0 {
        match name.get(1..).and_then(|rest| rest.find('[')).map(|i| i + 1) {
            Some(start) => (name[..start].to_string(), name[start..].to_string()),
            None => (name.to_string(), String::new()),
        }
    } else if let Some(rest) = name.strip_prefix("[]") {
        ("[]".into(), rest.to_string())
    } else if let (true, Some(end)) = (name.starts_with('['), name.get(1..).and_then(|r| r.find(']')).map(|i| i + 1)) {
        (name[1..end].to_string(), name[end + 1..].to_string())
    } else {
        (name.to_string(), String::new())
    };
    if k.is_empty() {
        return Ok(None);
    }
    if after.is_empty() {
        if k == "[]" && depth != 0 {
            return Ok(Some(Param::Arr(vec![value])));
        }
        insert(params, k, value);
    } else if after == "[" {
        insert(params, name.to_string(), value);
    } else if after == "[]" {
        let slot = slot(params, &k, Param::Arr(vec![]));
        match slot {
            Param::Arr(items) => items.push(value),
            _ => return Err(BadRequest::Invalid),
        }
    } else if let Some(rest) = after.strip_prefix("[]") {
        let inner = (rest.starts_with('[') && rest.ends_with(']') && rest.len() > 2)
            .then(|| &rest[1..rest.len() - 1])
            .filter(|c| !c.contains('[') && !c.contains(']'));
        let child_key = inner.unwrap_or(rest).to_string();
        let slot = slot(params, &k, Param::Arr(vec![]));
        let Param::Arr(items) = slot else { return Err(BadRequest::Invalid) };
        let reuse = matches!(items.last(), Some(Param::Hash(_))) && !has_key(items.last().expect("checked"), &child_key);
        if reuse {
            let Some(Param::Hash(last)) = items.last_mut() else { unreachable!() };
            normalize(last, Some(&child_key), value, depth + 1, limit)?;
        } else {
            let mut fresh = Vec::new();
            let made = normalize(&mut fresh, Some(&child_key), value, depth + 1, limit)?;
            items.push(made.unwrap_or(Param::Hash(fresh)));
        }
    } else {
        let slot = slot(params, &k, Param::Hash(vec![]));
        let Param::Hash(inner) = slot else { return Err(BadRequest::Invalid) };
        normalize(inner, Some(&after), value, depth + 1, limit)?;
    }
    Ok(None)
}

fn slot<'a>(params: &'a mut Vec<(String, Param)>, key: &str, default: Param) -> &'a mut Param {
    let i = match params.iter().position(|(k, _)| k == key) {
        Some(i) => i,
        None => {
            params.push((key.to_string(), default));
            params.len() - 1
        }
    };
    &mut params[i].1
}

/// Rack's params_hash_has_key?
fn has_key(hash: &Param, key: &str) -> bool {
    if key.contains("[]") {
        return false;
    }
    let mut current = hash;
    for part in key.split(['[', ']']).filter(|p| !p.is_empty()) {
        match current.get(part) {
            Some(next) => current = next,
            None => return false,
        }
    }
    true
}

/// ActionDispatch's deep_munge: nils removed from arrays, recursively.
fn munge(value: Param) -> Param {
    match value {
        Param::Arr(items) => Param::Arr(items.into_iter().filter(|v| *v != Param::Nil).map(munge).collect()),
        Param::Hash(pairs) => Param::Hash(pairs.into_iter().map(|(k, v)| (k, munge(v))).collect()),
        other => other,
    }
}

/// Body parameters for a request's media type: form bodies (and bodies with
/// no type) through Rack, JSON through Rails' JSON parser, anything else none.
pub fn parse_body(content_type: Option<&str>, body: &[u8]) -> Result<Params, BadRequest> {
    let media = content_type.map(|t| t.split(';').next().unwrap_or("").trim().to_ascii_lowercase());
    if media.as_deref() == Some("application/json") {
        return parse_json(body);
    }
    if !rack_form(content_type) {
        return Ok(Params::default());
    }
    match crate::multipart::parse(content_type, body) {
        Ok(Some(parts)) => multipart_params(parts),
        Ok(None) => parse_form(body),
        Err(crate::multipart::Error::Eof) => Err(BadRequest::Invalid),
        Err(crate::multipart::Error::Raise) => Err(BadRequest::Raise),
    }
}

/// Rack's `media_type`: the type before the first `;` or `,`, lowercased.
pub fn rack_media_type(content_type: &str) -> String {
    match content_type.find([';', ',']) {
        Some(i) => content_type[..i].trim_end_matches([' ', '\t', '\r', '\n', '\x0b', '\x0c']).to_ascii_lowercase(),
        None => content_type.to_ascii_lowercase(),
    }
}

/// Rack's `form_data? || parseable_data?` for a body Rack parses (the
/// method is checked by the caller): no type, a form type, or
/// multipart/related or mixed.
pub fn rack_form(content_type: Option<&str>) -> bool {
    content_type.is_none_or(|t| {
        matches!(
            rack_media_type(t).as_str(),
            "application/x-www-form-urlencoded" | "multipart/form-data" | "multipart/related" | "multipart/mixed"
        )
    })
}

/// Rack's parts as Rails' parameters: a file part (with a filename) is an
/// upload, a text part a string in its charset, which must be valid there.
fn multipart_params(parts: Vec<crate::multipart::Part>) -> Result<Params, BadRequest> {
    use crate::multipart::{Charset, charset, decode};
    let mut params: Vec<(String, Param)> = Vec::new();
    for part in parts {
        let (name, value) = match part.filename {
            Some(filename) if filename.is_empty() => continue,
            Some(filename) => {
                let upload =
                    Upload { filename, content_type: part.content_type.map(|t| String::from_utf8_lossy(&t).into_owned()), data: part.body };
                (decode(&part.name, Charset::Utf8), Param::File(std::sync::Arc::new(upload)))
            }
            None => {
                let charset = charset(part.content_type.as_deref()).map_err(|_| BadRequest::Raise)?;
                let value = decode(&part.body, charset).ok_or(BadRequest::Invalid)?;
                (decode(&part.name, charset), Param::Str(value))
            }
        };
        normalize(&mut params, Some(&name.ok_or(BadRequest::Invalid)?), value, 0, BODY_DEPTH_LIMIT)?;
    }
    Ok(Params(params.into_iter().map(|(k, v)| (k, munge(v))).collect()))
}

/// Rails' JSON parameter parser: an object's keys become parameters, any
/// other value goes under `_json`; an empty body gives none.
pub fn parse_json(body: &[u8]) -> Result<Params, BadRequest> {
    if body.is_empty() {
        return Ok(Params::default());
    }
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|_| BadRequest::Parse)?;
    Ok(match munge(from_json(value)) {
        Param::Hash(pairs) => Params(pairs),
        other => Params(vec![("_json".into(), other)]),
    })
}

fn from_json(value: serde_json::Value) -> Param {
    match value {
        serde_json::Value::Null => Param::Nil,
        serde_json::Value::Bool(b) => Param::Bool(b),
        serde_json::Value::Number(n) => {
            let text = n.to_string();
            if text.contains(['.', 'e', 'E']) {
                Param::Float(text.parse().unwrap_or(f64::NAN))
            } else {
                text.parse().map(Param::Int).unwrap_or(Param::BigInt(text))
            }
        }
        serde_json::Value::String(s) => Param::Str(s),
        serde_json::Value::Array(items) => Param::Arr(items.into_iter().map(from_json).collect()),
        serde_json::Value::Object(map) => Param::Hash(map.into_iter().map(|(k, v)| (k, from_json(v))).collect()),
    }
}
