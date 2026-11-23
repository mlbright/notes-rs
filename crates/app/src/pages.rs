//! ActionDispatch::PublicExceptions: what Rails answers when a request fails
//! outside a controller's own rendering (no route, unknown action, a query or
//! body that does not parse). JSON and XML clients get a small hash; everyone
//! else gets the pinned `public/{status}.html`, embedded at build time.

use crate::web::{Failure, Response};

const PAGE_400: &[u8] = include_bytes!("../../../reference/web/public/400.html");
const PAGE_404: &[u8] = include_bytes!("../../../reference/web/public/404.html");
const PAGE_422: &[u8] = include_bytes!("../../../reference/web/public/422.html");
const PAGE_500: &[u8] = include_bytes!("../../../reference/web/public/500.html");
/// `allow_browser`'s page, rendered by the controller (`render file:`).
pub const UNSUPPORTED_BROWSER: &[u8] = include_bytes!("../../../reference/web/public/406-unsupported-browser.html");

#[derive(Debug, PartialEq, Eq)]
enum Format {
    Json,
    Xml,
    Html,
}

/// Rack::Utils::HTTP_STATUS_CODES for the statuses the app produces.
pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        406 => "Not Acceptable",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        501 => "Not Implemented",
        _ => "Internal Server Error",
    }
}

/// The MIME symbol Rails registers for a type, if any.
fn symbol(media: &str) -> Option<Format> {
    match media.trim().to_ascii_lowercase().as_str() {
        "application/json" | "text/x-json" | "application/jsonrequest" => Some(Format::Json),
        "application/xml" | "text/xml" | "application/x-xml" => Some(Format::Xml),
        "text/html" | "application/xhtml+xml" | "*/*" => Some(Format::Html),
        _ => None,
    }
}

fn by_extension(ext: &str) -> Format {
    match ext {
        "json" => Format::Json,
        "xml" => Format::Xml,
        _ => Format::Html,
    }
}

/// `request.formats.first` for an error page: the route's `format`
/// parameter; else an Accept header Rails negotiates on (present and not
/// browser-like), ordered by q; else the path's extension; else HTML.
fn format(format_param: Option<&str>, accept: Option<&str>, path: &str) -> Format {
    if let Some(f) = format_param.filter(|f| !f.is_empty()) {
        return by_extension(f);
    }
    let accept = accept.filter(|a| !rails_compat::ruby::is_blank(a) && !crate::web::browser_like(a));
    let Some(accept) = accept else {
        // format_from_path_extension: /\.(\w+)\z/
        let ext = path.rsplit_once('.').map(|(_, e)| e).filter(|e| !e.is_empty() && e.chars().all(|c| c.is_alphanumeric() || c == '_'));
        return ext.map_or(Format::Html, by_extension);
    };
    let mut types: Vec<(usize, f64, &str)> = accept
        .split(',')
        .enumerate()
        .map(|(i, part)| {
            let mut pieces = part.split(';');
            let media = pieces.next().unwrap_or("").trim();
            let q = pieces.filter_map(|p| p.trim().strip_prefix("q=")).find_map(|q| q.parse::<f64>().ok()).unwrap_or(1.0);
            (i, q, media)
        })
        .collect();
    types.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    types.into_iter().find_map(|(_, _, media)| symbol(media)).unwrap_or(Format::Html)
}

/// The public error response for a failure.
pub fn error(failure: Failure, format_param: Option<&str>, accept: Option<&str>, path: &str) -> Response {
    let status = match failure {
        Failure::BadRequest => 400,
        Failure::NotFound => 404,
        Failure::Unprocessable => 422,
        Failure::NotAcceptable => 406,
        Failure::NotImplemented => 501,
        Failure::Internal => 500,
    };
    match format(format_param, accept, path) {
        Format::Json => Response::new(
            status,
            "application/json; charset=UTF-8",
            format!("{{\"status\":{status},\"error\":\"{}\"}}", reason(status)).into_bytes(),
        ),
        Format::Xml => Response::new(
            status,
            "application/xml; charset=UTF-8",
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<hash>\n  <status type=\"integer\">{status}</status>\n  <error>{}</error>\n</hash>\n",
                reason(status)
            )
            .into_bytes(),
        ),
        // No public/406.html: an empty page.
        Format::Html if status == 406 => {
            let mut response = Response::new(status, "text/html; charset=UTF-8", vec![]);
            response.set("content-length", "0");
            response
        }
        Format::Html => {
            let page = match status {
                400 => PAGE_400,
                404 => PAGE_404,
                422 => PAGE_422,
                500 => PAGE_500,
                // The Port's own marker for areas not ported yet.
                _ => b"Not ported yet\n",
            };
            Response::new(status, "text/html; charset=UTF-8", page.to_vec())
        }
    }
}
