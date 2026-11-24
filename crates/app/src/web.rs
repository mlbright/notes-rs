//! The request pipeline, mirroring what clients of the Reference see at
//! :3002 (Thruster in front of the Rails middleware stack), outermost first:
//!
//! Thruster: query cleaning, `x-cache`, `vary: accept-encoding`
//!   HostAuthorization (403, before SSL so no HSTS)
//!   SSL: HSTS (assume_ssl, so every request is https)
//!   Runtime (`x-runtime`), MethodOverride, RequestId (`x-request-id`)
//!   ShowExceptions: public error pages, or JSON/XML by Accept
//!   Head, ConditionalGet, ETag
//!   Rack::Attack (in-memory counters: decision 6)
//!   routes, then the controller
//!
//! Header names are written in lower case; HTTP treats them case-insensitively
//! (Thruster canonicalizes them).

use std::time::Instant;

use sha2::{Digest, Sha256};

use crate::params::{self, BadRequest, Params};
use crate::state::State;

/// A request as the pipeline sees it.
pub struct Request {
    pub method: String,
    /// The path, without the query string.
    pub path: String,
    pub query: String,
    /// Header names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub remote_ip: String,
    /// The method before Rack::MethodOverride changed it (Rack's
    /// `RACK_METHODOVERRIDE_ORIGINAL_METHOD`), which `form_data?` reads.
    pub original_method: Option<String>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: Vec<u8>) -> Response {
        Response { status, headers: vec![("content-type".into(), content_type.into())], body }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        match self.headers.iter_mut().find(|(k, _)| k == name) {
            Some((_, existing)) => *existing = value,
            None => self.headers.push((name.to_string(), value)),
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.headers.retain(|(k, _)| k != name);
    }
}

/// ActionDispatch's default headers for controller responses
/// (`load_defaults 8.1`).
pub const DEFAULT_HEADERS: &[(&str, &str)] = &[
    ("x-frame-options", "SAMEORIGIN"),
    ("x-xss-protection", "0"),
    ("x-content-type-options", "nosniff"),
    ("x-permitted-cross-domain-policies", "none"),
    ("referrer-policy", "strict-origin-when-cross-origin"),
];

const HSTS: &str = "max-age=63072000; includeSubDomains";

/// `BROWSER_LIKE_ACCEPTS = /,\s*\*\/\*|\*\/\*\s*,/`: an Accept header listing
/// `*/*` among other types, which Rails takes to mean a browser wanting HTML.
pub fn browser_like(accept: &str) -> bool {
    let b = accept.as_bytes();
    let space = |c: u8| c.is_ascii_whitespace() || c == 0x0b;
    (0..b.len()).any(|i| {
        let after_comma = b[i] == b',' && {
            let mut j = i + 1;
            while j < b.len() && space(b[j]) {
                j += 1;
            }
            b[j..].starts_with(b"*/*")
        };
        let before_comma = b[i..].starts_with(b"*/*") && {
            let mut j = i + 3;
            while j < b.len() && space(b[j]) {
                j += 1;
            }
            b.get(j) == Some(&b',')
        };
        after_comma || before_comma
    })
}

/// What the controller layer needs from a request: the recognized route,
/// parameters and headers.
pub struct Context<'a> {
    pub request: &'a Request,
    pub route: routes::Recognized,
    /// Query and path parameters (read before the action runs).
    pub query: Params,
    /// The request's host as Rails sees it (X-Forwarded-Host, else Host),
    /// without the port.
    pub host: String,
    pub host_with_port: String,
    /// The Rails session, loaded on first use.
    pub session: std::cell::RefCell<crate::session::Session>,
    body: std::cell::OnceCell<Result<Params, BadRequest>>,
}

impl Context<'_> {
    /// `params`: body parameters, overridden by query parameters, overridden
    /// by path parameters. Parsed when first read, like Rails, so a body that
    /// does not parse fails only actions that read parameters.
    pub fn params(&self) -> Result<Params, BadRequest> {
        let body = self
            .body
            .get_or_init(|| {
                // Rack parses a body without a Content-Type as a form only
                // for a POST (`form_data?`).
                let content_type = self.request.header("content-type");
                let method = self.request.original_method.as_deref().unwrap_or(&self.request.method);
                if content_type.is_none() && method != "POST" {
                    return Ok(Params::default());
                }
                params::parse_body(content_type, &self.request.body)
            })
            .as_ref()
            .map_err(|e| match e {
                BadRequest::Invalid => BadRequest::Invalid,
                BadRequest::Parse => BadRequest::Parse,
                BadRequest::Raise => BadRequest::Raise,
            })?;
        let mut all = body.clone();
        all.merge(self.query.clone());
        Ok(all)
    }

    /// `request.should_apply_vary_header?`: no `format` parameter, and an
    /// Accept header Rails negotiates on (present and not browser-like, or
    /// any Accept or Content-Type on an XHR).
    pub fn varies_on_accept(&self) -> bool {
        let format_given = !self.query.blank("format") || self.params().is_ok_and(|p| !p.blank("format"));
        if format_given {
            return false;
        }
        let accept = self.request.header("accept").filter(|a| !rails_compat::ruby::is_blank(a));
        let xhr = self.request.header("x-requested-with").is_some_and(|v| v.to_ascii_lowercase().contains("xmlhttprequest"));
        (xhr && (accept.is_some() || self.request.header("content-type").is_some())) || accept.is_some_and(|a| !browser_like(a))
    }

    /// `note_url(id)`: the request's protocol (always https: assume_ssl) and
    /// host with port.
    pub fn url(&self, path: &str) -> String {
        format!("https://{}{path}", self.host_with_port)
    }
}

/// Thruster's response cache (its defaults: 64 MB, 1 MB per item): GET and
/// HEAD responses that are public with a max-age, keyed by method, host,
/// path and query. A stored response answers every request with its key,
/// Range and conditional headers included.
/// Stored responses by key, with their expiry, and their total size.
type CacheEntries = (std::collections::HashMap<String, (Response, Instant)>, usize);

#[derive(Default)]
pub struct ThrusterCache {
    entries: std::sync::Mutex<CacheEntries>,
}

const CACHE_SIZE: usize = 64 * 1024 * 1024;
const CACHE_ITEM_SIZE: usize = 1024 * 1024;

/// Go's `url.Values.Encode()` of the parsed query: keys sorted, values in
/// order, pairs Go cannot parse dropped.
fn go_query_key(query: &str) -> String {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for part in query.split('&').filter(|p| !p.is_empty()) {
        if part.contains(';') {
            continue;
        }
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let un = |s: &str| rails_compat::message::unescape(s.as_bytes()).and_then(|b| String::from_utf8(b).ok());
        if let (Some(k), Some(v)) = (un(k), un(v)) {
            pairs.push((k, v));
        }
    }
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", rails_compat::message::escape(k), rails_compat::message::escape(v)))
        .collect::<Vec<_>>()
        .join("&")
}

impl ThrusterCache {
    fn key(request: &Request) -> String {
        format!("{}\0{}\0{}\0{}", request.method, request.header("host").unwrap_or(""), request.path, go_query_key(&request.query))
    }

    fn get(&self, key: &str) -> Option<Response> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let (map, size) = &mut *entries;
        match map.get(key) {
            Some((response, expires)) if *expires > Instant::now() => Some(response.clone()),
            Some(_) => {
                if let Some((old, _)) = map.remove(key) {
                    *size -= old.body.len();
                }
                None
            }
            None => None,
        }
    }

    /// Stores a response when Thruster would: 200, public with a max-age,
    /// no Set-Cookie, small enough.
    fn put(&self, key: String, response: &Response) {
        if response.status != 200 || response.body.len() > CACHE_ITEM_SIZE || response.header("set-cookie").is_some() {
            return;
        }
        let Some(cc) = response.header("cache-control").map(str::to_ascii_lowercase) else { return };
        let directives: Vec<&str> = cc.split(',').map(str::trim).collect();
        if !directives.contains(&"public") || directives.iter().any(|d| matches!(*d, "private" | "no-store" | "no-cache")) {
            return;
        }
        let max_age = directives
            .iter()
            .find_map(|d| d.strip_prefix("s-maxage=").or_else(|| d.strip_prefix("max-age=")))
            .and_then(|n| n.parse::<u64>().ok());
        let Some(max_age) = max_age.filter(|n| *n > 0) else { return };
        let mut stored = response.clone();
        stored.remove("transfer-encoding");
        stored.set("content-length", stored.body.len().to_string());
        let expires = Instant::now() + std::time::Duration::from_secs(max_age.min(10 * 365 * 86_400));
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let (map, size) = &mut *entries;
        if *size + stored.body.len() > CACHE_SIZE {
            map.clear();
            *size = 0;
        }
        *size += stored.body.len();
        map.insert(key, (stored, expires));
    }
}

/// Handles one request through the whole pipeline.
pub fn handle(state: &State, request: Request) -> Response {
    let started = Instant::now();
    let (method, path) = (request.method.clone(), request.path.clone());
    // Thruster's gzip stage wraps the rest, its cache included.
    let head = request.method == "HEAD";
    let accepts = crate::gzip::accepts_gzip(request.header("accept-encoding"));
    let mut response = thruster(state, request);
    crate::gzip::apply(head, accepts, &mut response);
    crate::log::request(&method, &path, response.status, started.elapsed(), response.header("x-request-id"));
    crate::log::set_request_id(None);
    response
}

fn thruster(state: &State, mut request: Request) -> Response {
    let started = Instant::now();

    // Thruster: its cache first, then query cleaning, then Rails.
    let cache_key = ThrusterCache::key(&request);
    if let Some(mut hit) = state.thruster_cache.get(&cache_key) {
        hit.set("x-cache", "hit");
        return hit;
    }
    request.query = params::clean_query(&request.query);
    let method = request.method.clone();
    let ranged = request.header("range").is_some();
    let mut response = rails(state, &mut request, started);
    // Thruster's cache takes GET and HEAD requests without a Range.
    let cached = matches!(method.as_str(), "GET" | "HEAD") && !ranged;
    response.set("x-cache", if cached { "miss" } else { "bypass" });
    // Thruster's gzip layer adds `Vary: Accept-Encoding`. On a GET its cache
    // copies Rails' headers over it, so a Vary from Rails replaces it; on
    // other methods both reach the client, Thruster's first.
    let rails_vary: Vec<String> = response.headers.iter().filter(|(k, _)| k == "vary").map(|(_, v)| v.clone()).collect();
    if rails_vary.is_empty() {
        response.set("vary", "Accept-Encoding");
    } else if !cached {
        response.headers.retain(|(k, _)| k != "vary");
        response.headers.push(("vary".into(), "Accept-Encoding".into()));
        response.headers.extend(rails_vary.into_iter().map(|v| ("vary".to_string(), v)));
    }
    if cached {
        state.thruster_cache.put(cache_key, &response);
    }
    response
}

fn rails(state: &State, request: &mut Request, started: Instant) -> Response {
    let (host, host_with_port) = request_host(request);

    // HostAuthorization: the configured host only, except for /up.
    if let Some(allowed) = &state.config.app_host
        && request.path != "/up"
        && !host.eq_ignore_ascii_case(allowed)
    {
        return Response::new(403, "text/html; charset=UTF-8", vec![]);
    }

    // ActionDispatch::Static sits inside SSL and before the request id.
    let mut response = match crate::static_files::serve(&state.config.public, request) {
        Some(response) => response,
        None => match inside_ssl(state, request, started, host, host_with_port) {
            Ok(response) => response,
            Err(lowlevel) => return lowlevel,
        },
    };
    response.set("strict-transport-security", HSTS);
    response
}

/// Puma's answer to an error that escapes the Rails app (its
/// lowlevel_error, without a handler or leaked stack): an empty 500.
fn lowlevel_error() -> Response {
    let mut response = Response::new(500, "", vec![]);
    response.headers.clear();
    response.set("content-length", "0");
    response
}

/// ShowExceptions' failsafe, for an error page that itself raises.
fn failsafe() -> Response {
    let body = "500 Internal Server Error\nIf you are the administrator of this website, then please read this web application's log file and/or the web server's log file to find out what went wrong.";
    let mut response = Response::new(500, "text/plain; charset=utf-8", body.as_bytes().to_vec());
    response.headers.retain(|(k, _)| k == "content-type");
    response
}

/// ShowExceptions' error page. PublicExceptions reads `request.formats`, so
/// the parameters: a body Rack's parser raises on (one Rails does not
/// rescue as a bad request) raises again there, and the failsafe answers.
fn error_page(request: &Request, failure: Failure, format: Option<&str>) -> Response {
    if matches!(params::parse_body(request.header("content-type"), &request.body), Err(BadRequest::Raise)) {
        return failsafe();
    }
    crate::pages::error(failure, format, request.header("accept"), &request.path)
}

/// Inside ActionDispatch::SSL; Err for an error that escapes the app.
fn inside_ssl(state: &State, request: &mut Request, started: Instant, host: String, host_with_port: String) -> Result<Response, Response> {
    method_override(request)?;
    let request_id = request_id(request);
    crate::log::set_request_id(Some(&request_id));
    let mut response = show_exceptions(state, request, host, host_with_port);
    response.set("x-request-id", request_id);
    response.set("x-runtime", format!("{:.6}", started.elapsed().as_secs_f64()));
    if request.method == "HEAD" {
        response.body.clear();
    }
    // A streamed (ActionController::Live) response goes out chunked.
    if response.header("transfer-encoding") != Some("chunked") {
        response.set("content-length", response.body.len().to_string());
    }
    Ok(response)
}

/// `request.host` and `host_with_port`: the last X-Forwarded-Host if given,
/// else Host. The port stays in host_with_port unless it is https's 443.
fn request_host(request: &Request) -> (String, String) {
    let raw = request
        .header("x-forwarded-host")
        .and_then(|h| h.split(',').map(str::trim).next_back().filter(|h| !h.is_empty()))
        .or(request.header("host"))
        .unwrap_or("");
    let (host, port) = if raw.starts_with('[') {
        match raw.find(']') {
            Some(end) => (&raw[..=end], raw[end + 1..].strip_prefix(':')),
            None => (raw, None),
        }
    } else {
        match raw.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, Some(p)),
            _ => (raw, None),
        }
    };
    let with_port = match port {
        None | Some("443") => host.to_string(),
        Some(p) => format!("{host}:{p}"),
    };
    (host.to_string(), with_port)
}

/// Rack::MethodOverride: a POST form may ask for another method in `_method`.
/// It reads the body before the request id and outside ShowExceptions, and
/// rescues only bad parameters and an early end: any other error Rack's
/// multipart parser raises escapes the app (Err).
fn method_override(request: &mut Request) -> Result<(), Response> {
    if request.method != "POST" || !params::rack_form(request.header("content-type")) {
        return Ok(());
    }
    let body = match params::parse_body(request.header("content-type"), &request.body) {
        Err(BadRequest::Raise) => return Err(lowlevel_error()),
        other => other.ok(),
    };
    let overridden = body
        .and_then(|p| p.str("_method").map(str::to_ascii_uppercase))
        .or_else(|| request.header("x-http-method-override").map(str::to_ascii_uppercase));
    if let Some(method) = overridden
        && matches!(method.as_str(), "GET" | "HEAD" | "PUT" | "POST" | "DELETE" | "OPTIONS" | "PATCH" | "LINK" | "UNLINK")
    {
        request.original_method = Some(std::mem::replace(&mut request.method, method));
    }
    Ok(())
}

/// ActionDispatch::RequestId: the client's X-Request-Id with characters
/// outside `[\w\-@]` removed (at most 255), else a new UUID.
fn request_id(request: &Request) -> String {
    let given: String = request
        .header("x-request-id")
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-' || *c == '@')
        .take(255)
        .collect();
    if given.is_empty() { uuid_v4() } else { given }
}

fn uuid_v4() -> String {
    let mut bytes = [0_u8; 16];
    crate::session::random_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

/// An error Rails turns into a public error page (ShowExceptions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    BadRequest,
    NotFound,
    /// ActiveRecord::RecordInvalid from a `save!`/`update!`, or
    /// ActionController::InvalidAuthenticityToken.
    Unprocessable,
    /// ActionController::UnknownFormat, MissingExactTemplate, or an Accept
    /// header Rails cannot parse.
    NotAcceptable,
    NotImplemented,
    Internal,
}

fn show_exceptions(state: &State, request: &mut Request, host: String, host_with_port: String) -> Response {
    // Rack::Attack sits below ETag and ConditionalGet and above the router,
    // and reads only the path, the IP and Authorization: every /api/
    // request counts, and a throttled one is answered 429 whatever its
    // route or query.
    if let Some(throttled) = state.limiter.check(request) {
        return conditional_get(request, etag(Ok(throttled))).unwrap_or_else(|failure| error_page(request, failure, None));
    }
    let Some(route) = routes::recognize(&request.method, &request.path) else {
        return error_page(request, Failure::NotFound, None);
    };
    let mut query = match params::parse_query(&request.query) {
        Ok(query) => query,
        Err(_) => return error_page(request, Failure::BadRequest, None),
    };
    let path_params = Params(route.params.iter().map(|(k, v)| (k.clone(), params::Param::Str(v.clone()))).collect());
    query.merge(path_params);
    let request: &Request = request;
    let session = std::cell::RefCell::new(crate::session::Session::new(&state.cookies, request.header("cookie")));
    let context = Context { request, route, query, host, host_with_port, session, body: std::cell::OnceCell::new() };
    let format = context.route.param("format").map(str::to_string);
    // The session middleware sits outside ConditionalGet and ETag, and
    // commits only when the request completes: an error page has no cookie.
    let response = conditional_get(request, etag(crate::controllers::dispatch(state, &context)));
    let Context { session, .. } = context;
    match response.and_then(|mut response| {
        if let Some(cookie) = session.into_inner().commit()? {
            response.headers.push(("set-cookie".into(), cookie));
        }
        Ok(response)
    }) {
        Ok(response) => response,
        Err(failure) => error_page(request, failure, format.as_deref()),
    }
}

/// Rack::ETag: a weak ETag (SHA-256, 32 hex digits) and private caching for
/// 200/201 responses with a body; `no-cache` for others without a
/// Cache-Control.
fn etag(response: Result<Response, Failure>) -> Result<Response, Failure> {
    let mut response = response?;
    let mut digest = None;
    if matches!(response.status, 200 | 201)
        && response.header("etag").is_none()
        && response.header("last-modified").is_none()
        && !response.body.is_empty()
    {
        let hash = Sha256::digest(&response.body);
        let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        digest = Some(format!("W/\"{}\"", &hex[..32]));
    }
    if let Some(tag) = &digest {
        response.set("etag", tag.clone());
    }
    if response.header("cache-control").is_none() {
        response.set("cache-control", if digest.is_some() { "max-age=0, private, must-revalidate" } else { "no-cache" });
    }
    Ok(response)
}

/// Rack::ConditionalGet: a GET/HEAD whose If-None-Match matches the ETag
/// gets 304 without a body or content headers.
fn conditional_get(request: &Request, response: Result<Response, Failure>) -> Result<Response, Failure> {
    let mut response = response?;
    if !matches!(request.method.as_str(), "GET" | "HEAD") || response.status != 200 {
        return Ok(response);
    }
    let (Some(tag), Some(wanted)) = (response.header("etag"), request.header("if-none-match")) else { return Ok(response) };
    let fresh = wanted == "*" || wanted.split(',').map(str::trim).any(|t| t == tag);
    if fresh {
        response.status = 304;
        response.body.clear();
        response.remove("content-type");
        response.remove("content-length");
    }
    Ok(response)
}
