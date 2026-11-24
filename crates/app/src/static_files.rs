//! ActionDispatch::Static over the Rails app's `public` directory (with
//! `public_file_server.headers`: public, one year), and Rack::Files'
//! serving, which Active Storage's disk controller shares: Last-Modified,
//! byte ranges, If-Modified-Since.

use std::path::Path;

use rails_compat::time::Timestamp;

use crate::web::{Request, Response};

/// `1.year.to_i`.
const ONE_YEAR: i64 = 31_556_952;

/// `Rack::Mime.mime_type(ext, nil)`.
pub fn mime_type(ext: &str) -> Option<&'static str> {
    let ext = ext.to_ascii_lowercase();
    crate::rack_mime::MIME_TYPES.binary_search_by(|(k, _)| k.cmp(&ext.as_str())).ok().map(|i| crate::rack_mime::MIME_TYPES[i].1)
}

/// `File.extname`: the last extension of the last segment, unless the name
/// starts with its only dot.
fn extname(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or("");
    match name.rfind('.') {
        Some(0) | None => "",
        Some(i) if i == name.len() - 1 => "",
        Some(i) => &name[i..],
    }
}

/// An HTTP date (`Time#httpdate`).
pub fn http_date(t: std::time::SystemTime) -> String {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let c = Timestamp { seconds: secs, nanos: 0 }.civil();
    let days = rails_compat::time::days_from_civil(c.year, c.month, c.day);
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize];
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][c.month as usize - 1];
    format!("{weekday}, {:02} {month} {} {:02}:{:02}:{:02} GMT", c.day, c.year, c.hour, c.minute, c.second)
}

/// Rack::Utils.get_byte_ranges: None to ignore the header, an empty list
/// when unsatisfiable.
pub fn byte_ranges(header: Option<&str>, size: u64) -> Option<Vec<(u64, u64)>> {
    if size == 0 {
        return None;
    }
    let header = header?;
    let start = header.find("bytes=")? + 6;
    let spec = &header[start..];
    let spec = &spec[..spec.find(';').unwrap_or(spec.len())];
    if spec.is_empty() || spec.matches(',').count() >= 100 {
        return None;
    }
    let to_i = |s: &str| -> u64 {
        let digits: String = s.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() { 0 } else { digits.parse().unwrap_or(u64::MAX) }
    };
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = spec;
    while let Some(i) = rest.find(',') {
        parts.push(&rest[..i]);
        rest = rest[i + 1..].trim_start_matches([' ', '\t']);
    }
    parts.push(rest);
    while parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    let mut ranges = Vec::new();
    for part in parts {
        if !part.contains('-') {
            return None;
        }
        let mut pieces: Vec<&str> = part.split('-').collect();
        while pieces.last().is_some_and(|x| x.is_empty()) {
            pieces.pop();
        }
        let (r0, r1) = (pieces.first().copied(), pieces.get(1).copied());
        let (a, b) = match r0 {
            None | Some("") => {
                let r1 = r1?;
                (size.saturating_sub(to_i(r1)), size - 1)
            }
            Some(r0) => {
                let a = to_i(r0);
                match r1 {
                    None => (a, size - 1),
                    Some(r1) => {
                        let b = to_i(r1);
                        if b < a {
                            return None;
                        }
                        (a, b.min(size - 1))
                    }
                }
            }
        };
        if a <= b {
            ranges.push((a, b));
        }
    }
    let total: u64 = ranges.iter().map(|(a, b)| b - a + 1).sum();
    if total > size {
        return Some(vec![]);
    }
    Some(ranges)
}

/// Rack::Files#serving for a file and its type, with `extra` headers merged
/// (Rack::Files' own `@headers`). None when the file cannot be read.
pub fn rack_files(request: &Request, path: &Path, mime: &str, extra: &[(&str, String)]) -> Option<Response> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let last_modified = http_date(meta.modified().unwrap_or(std::time::UNIX_EPOCH));
    if request.header("if-modified-since") == Some(last_modified.as_str()) {
        let mut response = Response::new(304, "", vec![]);
        response.headers.clear();
        return Some(response);
    }
    let size = meta.len();
    let head = request.method == "HEAD";
    let ranges = byte_ranges(request.header("range"), size);
    let mut response = match ranges {
        Some(r) if r.is_empty() => {
            let mut response = Response::new(416, "text/plain", b"Byte range unsatisfiable\n".to_vec());
            response.set("x-cascade", "pass");
            response.set("content-range", format!("bytes */{size}"));
            response.set("content-length", "25");
            return Some(response);
        }
        Some(r) => {
            let data = std::fs::read(path).ok()?;
            let mut body = Vec::new();
            let multipart = r.len() > 1;
            for (a, b) in &r {
                if multipart {
                    body.extend_from_slice(
                        format!("\r\n--AaB03x\r\ncontent-type: {mime}\r\ncontent-range: bytes {a}-{b}/{size}\r\n\r\n").as_bytes(),
                    );
                }
                body.extend_from_slice(&data[*a as usize..=*b as usize]);
            }
            if multipart {
                body.extend_from_slice(b"\r\n--AaB03x--\r\n");
            }
            let mut response = Response::new(206, if multipart { "multipart/byteranges; boundary=AaB03x" } else { mime }, vec![]);
            if !multipart {
                response.set("content-range", format!("bytes {}-{}/{size}", r[0].0, r[0].1));
            }
            response.set("content-length", body.len().to_string());
            if !head {
                response.body = body;
            }
            response
        }
        None => {
            let mut response = Response::new(200, mime, if head { vec![] } else { std::fs::read(path).ok()? });
            response.set("content-length", size.to_string());
            response
        }
    };
    response.set("last-modified", last_modified);
    for (k, v) in extra {
        response.set(k, v.clone());
    }
    Some(response)
}

/// `Rack::Utils.clean_path_info` after unescaping, None for an invalid path.
fn clean_path(path_info: &str) -> Option<String> {
    let trimmed = path_info.strip_suffix('/').unwrap_or(path_info);
    let bytes = unescape_path(trimmed);
    let path = String::from_utf8(bytes).ok()?;
    if path.contains('\0') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let leading = if path.starts_with('/') { "/" } else { "" };
    Some(format!("{leading}{}", parts.join("/")))
}

/// `URI::DEFAULT_PARSER.unescape`: %XX only, `+` stays.
fn unescape_path(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
            && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
        {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'%'));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

fn compressible(content_type: &str) -> bool {
    content_type.starts_with("text/") || content_type.starts_with("application/javascript") || content_type.starts_with("image/svg+xml")
}

/// ActionDispatch::Static: a GET or HEAD for a file in `public`.
pub fn serve(public: &Path, request: &Request) -> Option<Response> {
    if !matches!(request.method.as_str(), "GET" | "HEAD") {
        return None;
    }
    let path = clean_path(&request.path)?;
    let ext = extname(&path);
    let content_type = mime_type(ext);
    let mut candidates = vec![(path.clone(), content_type.unwrap_or("text/plain"))];
    if content_type.is_none() && ext != ".html" {
        candidates.push((format!("{path}.html"), "text/html"));
        candidates.push((format!("{path}/index.html"), "text/html"));
    }
    let accepts = |encoding: &str| {
        request
            .header("accept-encoding")
            .is_some_and(|h| h.split(',').any(|e| e.split(';').next().unwrap_or("").trim().to_ascii_lowercase().contains(encoding)))
    };
    for (candidate, ctype) in candidates {
        let file = |p: &str| -> Option<std::path::PathBuf> {
            let full = public.join(p.trim_start_matches('/'));
            full.is_file().then_some(full)
        };
        let mut content_headers: Vec<(&str, String)> = vec![("content-type", ctype.to_string())];
        let found = if compressible(ctype) {
            let mut found = None;
            for (encoding, suffix) in [("br", ".br"), ("gzip", ".gz")] {
                if let Some(f) = file(&format!("{candidate}{suffix}")) {
                    if !content_headers.iter().any(|(k, _)| *k == "vary") {
                        content_headers.push(("vary", "accept-encoding".into()));
                    }
                    if accepts(encoding) {
                        content_headers.push(("content-encoding", encoding.into()));
                        found = Some(f);
                        break;
                    }
                }
            }
            found.or_else(|| file(&candidate))
        } else {
            file(&candidate)
        };
        let Some(found) = found else { continue };
        let rack_type = mime_type(extname(&found.to_string_lossy())).unwrap_or("text/plain");
        let mut response = rack_files(request, &found, rack_type, &[("cache-control", format!("public, max-age={ONE_YEAR}"))])?;
        if response.status != 304 {
            for (k, v) in content_headers {
                response.set(k, v);
            }
        }
        return Some(response);
    }
    None
}
