//! Active Storage's download routes on the Disk service ("local", the Rails
//! app's storage directory): blobs/redirect (a signed blob id to a disk URL
//! that expires in five minutes), blobs/proxy (the file through the app) and
//! disk (a signed key to the file, as Rack::Files serves it).
//!
//! Representations need a variation key signed by the app, and the views
//! never ask for one, so every request to them carries a signature the
//! Port, like Rails, rejects.

use db::rusqlite::OptionalExtension;
use rails_compat::message::{content_disposition, escape_path_segment, sanitize_filename};
use rails_compat::time::Timestamp;
use serde_json::Value;

use crate::state::State;
use crate::web::{Context, DEFAULT_HEADERS, Failure, Response};

/// `http_cache_forever`'s Last-Modified, `Time.new(2011, 1, 1).utc`: midnight
/// on 2011-01-01 in the process's local zone (TZ, else /etc/localtime), as
/// Ruby resolves it. Production's unit sets no TZ, so it follows the host
/// (America/Toronto: 05:00 GMT); a UTC host gives 00:00 GMT.
fn forever_last_modified() -> &'static str {
    static VALUE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VALUE.get_or_init(|| {
        // SAFETY: `tm` is a zeroed broken-down time with the date set and
        // tm_isdst = -1 (let the zone decide); mktime reads and normalizes it.
        let secs = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            tm.tm_year = 2011 - 1900;
            tm.tm_mday = 1;
            tm.tm_isdst = -1;
            libc::mktime(&mut tm)
        };
        // mktime gives -1 only for a time it cannot represent; 2011 always is.
        let secs = u64::try_from(secs).unwrap_or(1_293_840_000);
        crate::static_files::http_date(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
    })
}

/// `ActiveStorage.content_types_allowed_inline` (vectors/storage.json).
pub const ALLOWED_INLINE: &[&str] = &[
    "image/webp",
    "image/avif",
    "image/png",
    "image/gif",
    "image/jpeg",
    "image/tiff",
    "image/bmp",
    "image/vnd.adobe.photoshop",
    "image/vnd.microsoft.icon",
    "application/pdf",
];

/// `ActiveStorage.content_types_to_serve_as_binary`.
pub const SERVE_AS_BINARY: &[&str] = &[
    "text/html",
    "image/svg+xml",
    "application/postscript",
    "application/x-shockwave-flash",
    "text/xml",
    "application/xml",
    "application/xhtml+xml",
    "application/mathml+xml",
    "text/cache-manifest",
];

pub const SERVICE_NAME: &str = "local";
pub const URLS_EXPIRE_IN: i64 = 300;

pub struct Blob {
    pub id: i64,
    pub key: String,
    pub filename: String,
    pub content_type: Option<String>,
    pub byte_size: i64,
}

fn find_blob(state: &State, id: i64) -> Result<Option<Blob>, Failure> {
    Ok(state.db.read(|c| {
        c.prepare_cached(r#"SELECT "active_storage_blobs".* FROM "active_storage_blobs" WHERE "active_storage_blobs"."id" = ? LIMIT ?"#)?
            .query_row((id, 1), |r| {
                Ok(Blob {
                    id: r.get("id")?,
                    key: r.get("key")?,
                    filename: r.get("filename")?,
                    content_type: r.get("content_type")?,
                    byte_size: r.get("byte_size")?,
                })
            })
            .optional()
    })?)
}

fn headers(response: &mut Response) {
    for (name, value) in DEFAULT_HEADERS {
        response.set(name, *value);
    }
}

/// A controller's default headers, for a response nothing rendered.
pub(crate) fn default_headers(response: &mut Response) {
    headers(response);
}

/// `head`'s content type: the request's first format, else HTML.
pub(crate) fn head_type(ctx: &Context<'_>) -> String {
    match crate::mime::request_formats(ctx).ok().and_then(|f| f.first().copied()) {
        Some(crate::mime::Format::Type(symbol)) => crate::mime::Format::Type(symbol).string().to_string(),
        _ => "text/html".into(),
    }
}

/// `head :not_found` from an Active Storage controller.
fn head_not_found() -> Response {
    let mut response = Response::new(404, "text/html", vec![]);
    headers(&mut response);
    response
}

/// `ActiveStorage::SetBlob`: the blob a signed id names. An invalid
/// signature answers `head :not_found`; a missing record raises (404 page).
fn set_blob(state: &State, ctx: &Context<'_>) -> Result<Result<Blob, Response>, Failure> {
    let signed = ctx.route.param("signed_id").or(ctx.route.param("signed_blob_id")).unwrap_or("");
    let Some(id) = state.blobs.verified(signed, "blob_id").and_then(|v| v.as_i64()) else { return Ok(Err(head_not_found())) };
    match find_blob(state, id)? {
        Some(blob) => Ok(Ok(blob)),
        None => Err(Failure::NotFound),
    }
}

/// `blob.url(disposition:)` on the Disk service: a signed key with the
/// serving content type and disposition, expiring in five minutes.
pub fn disk_url(state: &State, ctx: &Context<'_>, blob: &Blob, disposition: Option<&str>) -> String {
    let content_type = blob.content_type.clone().unwrap_or_default();
    let binary = SERVE_AS_BINARY.contains(&content_type.as_str());
    let serving_type = if binary { "application/octet-stream".to_string() } else { content_type.clone() };
    let forced = binary || !ALLOWED_INLINE.contains(&content_type.as_str());
    let disposition = if forced { "attachment" } else { disposition.filter(|d| matches!(*d, "attachment" | "inline")).unwrap_or("inline") };
    let filename = sanitize_filename(&blob.filename);
    let data = serde_json::json!({
        "key": blob.key,
        "disposition": content_disposition(disposition, &filename),
        "content_type": serving_type,
        "service_name": SERVICE_NAME,
    });
    let now = Timestamp::now();
    let expires = Timestamp { seconds: now.seconds + URLS_EXPIRE_IN, nanos: now.nanos };
    let token = state.blobs.generate(&rails_compat::json::to_string(&data), expires, "blob_key");
    ctx.url(&format!("/rails/active_storage/disk/{token}/{}", escape_path_segment(&filename)))
}

/// ActiveStorage::Blobs::RedirectController#show.
pub fn redirect(state: &State, ctx: &Context<'_>) -> Result<Response, Failure> {
    let blob = match set_blob(state, ctx)? {
        Ok(blob) => blob,
        Err(response) => return Ok(response),
    };
    let disposition = ctx.params()?.str("disposition").map(str::to_string);
    let mut response = Response::new(302, "text/html; charset=utf-8", vec![]);
    headers(&mut response);
    response.set("cache-control", format!("max-age={URLS_EXPIRE_IN}, private"));
    response.set("location", disk_url(state, ctx, &blob, disposition.as_deref()));
    Ok(response)
}

/// The blob's file on disk: `storage/ke/y_/key`, refusing keys that could
/// leave the storage root.
fn path_for(state: &State, key: &str) -> Option<std::path::PathBuf> {
    if key.is_empty() || key.split('/').any(|s| s == "." || s == "..") || key.contains('\0') || key.len() < 4 {
        return None;
    }
    Some(state.config.storage.join(&key[..2]).join(&key[2..4]).join(key))
}

/// ActiveStorage::FileServer#serve_file: Rack::Files#serving (keys have no
/// extension, so Rack's type is its default), then the signed content type
/// and disposition, in a controller's response.
fn serve_file(ctx: &Context<'_>, path: &std::path::Path, content_type: &str, disposition: &str) -> Response {
    let Some(mut response) = crate::static_files::rack_files(ctx.request, path, "text/plain", &[]) else { return head_not_found() };
    if response.status == 416 {
        response.remove("x-cascade");
    }
    headers(&mut response);
    if response.header("last-modified").is_some() {
        // Rails marks a response with Last-Modified private.
        response.set("cache-control", "max-age=0, private, must-revalidate");
    }
    response.set("content-type", content_type);
    response.set("content-disposition", disposition);
    response
}

/// ActiveStorage::DiskController#show.
pub fn disk(state: &State, ctx: &Context<'_>) -> Result<Response, Failure> {
    let token = ctx.route.param("encoded_key").unwrap_or("");
    // `head :not_found` here takes its type from the request's format.
    let not_found = || {
        let mut response = head_not_found();
        response.set("content-type", head_type(ctx));
        response
    };
    let Some(Value::Object(key)) = state.blobs.verified(token, "blob_key") else { return Ok(not_found()) };
    let get = |k: &str| key.get(k).and_then(Value::as_str);
    let Some(path) = get("key").and_then(|k| path_for(state, k)) else { return Ok(not_found()) };
    if !path.is_file() {
        return Ok(not_found());
    }
    Ok(serve_file(ctx, &path, get("content_type").unwrap_or("application/octet-stream"), get("disposition").unwrap_or("inline")))
}

/// The serving type and disposition (`content_type_for_serving`,
/// `forced_disposition_for_serving || disposition || "inline"`).
fn serving(blob: &Blob, disposition: Option<&str>) -> (String, String) {
    let content_type = blob.content_type.clone().unwrap_or_default();
    let binary = SERVE_AS_BINARY.contains(&content_type.as_str());
    let forced = binary || !ALLOWED_INLINE.contains(&content_type.as_str());
    let disposition = if forced { "attachment".to_string() } else { disposition.unwrap_or("inline").to_string() };
    (if binary { "application/octet-stream".into() } else { content_type }, disposition)
}

/// ActiveStorage::Blobs::ProxyController#show.
pub fn proxy(state: &State, ctx: &Context<'_>) -> Result<Response, Failure> {
    let blob = match set_blob(state, ctx)? {
        Ok(blob) => blob,
        Err(mut response) => {
            response.headers.retain(|(k, _)| k == "content-type");
            response.set("transfer-encoding", "chunked");
            return Ok(response);
        }
    };
    let disposition = ctx.params()?.str("disposition").map(str::to_string);
    let (content_type, disposition) = serving(&blob, disposition.as_deref());
    let filename = sanitize_filename(&blob.filename);
    let path = path_for(state, &blob.key);
    let range = ctx.request.header("range").filter(|r| !rails_compat::ruby::is_blank(r));
    if let Some(range) = range {
        let size = blob.byte_size.max(0) as u64;
        let ranges = crate::static_files::byte_ranges(Some(range), size);
        let valid = ranges.as_ref().is_some_and(|r| !r.is_empty() && r.iter().map(|(a, b)| b - a).sum::<u64>() < 100 * 1024 * 1024);
        let Some(ranges) = ranges.filter(|r| valid && r.len() <= 1) else {
            let mut response = Response::new(416, &head_type(ctx), vec![]);
            response.set("transfer-encoding", "chunked");
            return Ok(response);
        };
        let (a, b) = ranges[0];
        let data = path.and_then(|p| std::fs::read(p).ok()).ok_or(Failure::Internal)?;
        let chunk = data.get(a as usize..=b as usize).ok_or(Failure::Internal)?.to_vec();
        let mut response = Response::new(206, &content_type, chunk);
        response.set("transfer-encoding", "chunked");
        response.set("content-range", format!("bytes {a}-{b}/{}", blob.byte_size));
        response.set("accept-ranges", "bytes");
        response.set("content-disposition", content_disposition(&disposition, &filename));
        response.set("content-transfer-encoding", "binary");
        return Ok(response);
    }
    // http_cache_forever(public: true): a weak ETag of the full path, a
    // fixed Last-Modified, and 304 for a fresh request.
    let fullpath =
        if ctx.request.query.is_empty() { ctx.request.path.clone() } else { format!("{}?{}", ctx.request.path, ctx.request.query) };
    use sha2::Digest;
    let hex: String = sha2::Sha256::digest(fullpath.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let etag = format!("W/\"{}\"", &hex[..32]);
    let last_modified = forever_last_modified();
    let fresh = match ctx.request.header("if-none-match") {
        Some(tags) => {
            tags == "*" || tags.split(',').map(str::trim).any(|t| t == etag || t.strip_prefix("W/") == Some(etag.trim_start_matches("W/")))
        }
        None => ctx.request.header("if-modified-since").is_some_and(|since| since == last_modified),
    };
    let mut response = if fresh {
        let mut response = Response::new(304, "", vec![]);
        response.headers.clear();
        response
    } else {
        let data = path.and_then(|p| std::fs::read(p).ok()).ok_or(Failure::Internal)?;
        let mut response = Response::new(200, &content_type, data);
        response.set("accept-ranges", "bytes");
        response.set("content-disposition", content_disposition(&disposition, &filename));
        response
    };
    // ActionController::Live: no default headers, streamed.
    if response.status != 304 {
        response.set("transfer-encoding", "chunked");
    }
    response.set("cache-control", "max-age=3155695200, public, immutable");
    response.set("etag", etag);
    response.set("last-modified", last_modified);
    Ok(response)
}

pub fn dispatch(state: &State, ctx: &Context<'_>) -> Result<Response, Failure> {
    match (ctx.route.controller.as_str(), ctx.route.action.as_str()) {
        ("active_storage/blobs/redirect", "show") => redirect(state, ctx),
        ("active_storage/blobs/proxy", "show") => proxy(state, ctx),
        ("active_storage/disk", "show") => disk(state, ctx),
        ("active_storage/disk", "update") => crate::direct_uploads::update(state, ctx),
        ("active_storage/direct_uploads", "create") => crate::direct_uploads::create(state, ctx),
        ("active_storage/representations/redirect" | "active_storage/representations/proxy", "show") => match set_blob(state, ctx)? {
            Ok(_) => Err(Failure::NotImplemented),
            Err(response) => Ok(response),
        },
        _ => Err(Failure::NotImplemented),
    }
}
