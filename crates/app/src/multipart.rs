//! Rack 3.2's multipart parser (Rack::Multipart::Parser) as Rails 8.1
//! reads a form, checked against vectors/multipart.json: the boundary from
//! the Content-Type, then each part's headers (Content-Disposition's `name`
//! and `filename` or `filename*`, Content-Type, Content-ID) and body, with
//! Rack's limits. Rack keeps filenames as raw bytes; Rails tags them UTF-8
//! even when they are not.

use std::sync::LazyLock;

use regex::bytes::Regex;

const BUFSIZE: usize = 1_048_576;
const BOUNDARY_START_LIMIT: usize = 16 * 1024;
const MIME_HEADER_BYTESIZE_LIMIT: usize = 64 * 1024;
const BUFFERED_UPLOAD_BYTESIZE_LIMIT: usize = 16 * 1024 * 1024;
const CONTENT_DISPOSITION_MAX_PARAMS: usize = 16;
const CONTENT_DISPOSITION_MAX_BYTES: usize = 1536;
const CONTENT_DISPOSITION_QUOTED_ESCAPES_LIMIT: usize = 8 * 1024;
/// `Rack::Utils.multipart_file_limit` and `multipart_total_part_limit`.
const FILE_LIMIT: usize = 128;
const PART_LIMIT: usize = 4096;

static MULTIPART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i-u)\Amultipart/.*?boundary(\s*)="?([^";,]+)"?"#).expect("valid"));
static BOUNDARY_PARAMS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)boundary(?:\*[0-9]*\*?)?\s*=").expect("valid"));
static CONTENT_TYPE: LazyLock<Regex> = LazyLock::new(|| header_regex("Content-Type"));
static CONTENT_DISPOSITION: LazyLock<Regex> = LazyLock::new(|| header_regex("Content-Disposition"));
static CONTENT_ID: LazyLock<Regex> = LazyLock::new(|| header_regex("Content-ID"));
static OBS_UNFOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u)\r\n([ \t])").expect("valid"));

/// `/^Name:#{FWS}?(#{HEADER_VALUE})/ni`.
fn header_regex(name: &str) -> Regex {
    Regex::new(&format!(r"(?im-u)^{name}:(?:[ \t]+(?:\r\n[ \t]+)?)?((?:[^\r\n]|\r\n[ \t])*)")).expect("valid")
}

/// Why a body does not parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// EOFError (a body that ends early): Rails answers 400, and
    /// Rack::MethodOverride ignores it.
    Eof,
    /// Any other error (Rack::Multipart's limits and boundary errors, and
    /// the NoMethodErrors of a Content-Disposition without parameters or a
    /// text/plain parameter without a value): nothing rescues it.
    Raise,
}

/// A part as Rack's collector hands it on.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: Vec<u8>,
    /// Present for a file part (an empty one means no file was chosen, and
    /// Rack drops the part).
    pub filename: Option<Vec<u8>>,
    pub content_type: Option<Vec<u8>>,
    pub body: Vec<u8>,
}

/// `Rack::Multipart::Parser.parse_boundary`.
fn boundary(content_type: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    let Some(captures) = MULTIPART.captures(content_type) else { return Ok(None) };
    if !captures[1].is_empty() {
        return Err(Error::Raise);
    }
    if BOUNDARY_PARAMS.find_iter(content_type).count() > 1 {
        return Err(Error::Raise);
    }
    Ok(Some(captures[2].to_vec()))
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|i| i + from)
}

/// The body regex `/(?:\r\n|\A)--B(?:\r\n|--)/` from `pos` (StringScanner's
/// `\A` is the scan position): the match's start and end, and whether it
/// is the closing delimiter.
fn scan(body: &[u8], pos: usize, dash_boundary: &[u8]) -> Option<(usize, usize, bool)> {
    let follows = |at: usize| match body.get(at..at + 2) {
        Some(b"\r\n") => Some((at + 2, false)),
        Some(b"--") => Some((at + 2, true)),
        _ => None,
    };
    if body.get(pos..)?.starts_with(dash_boundary)
        && let Some((end, close)) = follows(pos + dash_boundary.len())
    {
        return Some((pos, end, close));
    }
    let needle = [b"\r\n".as_slice(), dash_boundary].concat();
    let mut from = pos;
    while let Some(i) = find(body, &needle, from) {
        if let Some((end, close)) = follows(i + needle.len()) {
            return Some((i, end, close));
        }
        from = i + 1;
    }
    None
}

/// Ruby's whitespace for `strip`.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r' | 0)
}

fn lstrip(s: &[u8]) -> &[u8] {
    let start = s.iter().position(|&b| !is_space(b)).unwrap_or(s.len());
    &s[start..]
}

fn strip(s: &[u8]) -> &[u8] {
    let s = lstrip(s);
    let end = s.iter().rposition(|&b| !is_space(b)).map_or(0, |i| i + 1);
    &s[..end]
}

/// Content-Disposition's parameters as Rack reads them: `name`, `filename`
/// and `filename*`, quoted values with backslash escapes (kept with the
/// character after them in a filename, for IE's paths), at most 16.
type Disposition = (Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>);

fn disposition_params(disposition: &[u8], escapes: &mut usize) -> Result<Disposition, Error> {
    // `disposition.slice!(0, i + 1)` with no `;` is a NoMethodError.
    let i = disposition.iter().position(|&b| b == b';').ok_or(Error::Raise)?;
    let mut d = &disposition[i + 1..];
    let (mut name, mut filename, mut star) = (None, None, None);
    let mut count = 0;
    while let Some(i) = d.iter().position(|&b| b == b'=') {
        count += 1;
        if count > CONTENT_DISPOSITION_MAX_PARAMS {
            break;
        }
        let param = lstrip(&d[..i]).to_vec();
        d = &d[i + 1..];
        let value = if d.first() == Some(&b'"') {
            d = &d[1..];
            let mut value = Vec::new();
            while let Some(j) = d.iter().position(|&b| b == b'"' || b == b'\\') {
                let c = d[j];
                value.extend_from_slice(&d[..j]);
                d = &d[j + 1..];
                if c == b'"' {
                    break;
                }
                *escapes += 1;
                if *escapes > CONTENT_DISPOSITION_QUOTED_ESCAPES_LIMIT {
                    return Err(Error::Raise);
                }
                let escaped = &d[..d.len().min(1)];
                d = &d[escaped.len()..];
                if param == b"filename" && escaped != b"\"" {
                    value.push(c);
                }
                value.extend_from_slice(escaped);
            }
            value
        } else if let Some(j) = d.iter().position(|&b| b == b';') {
            let value = d[..j].to_vec();
            d = &d[j..];
            value
        } else {
            let value = strip(d).to_vec();
            d = &[];
            value
        };
        match param.as_slice() {
            b"name" => name = Some(value),
            b"filename" => filename = Some(value),
            b"filename*" => star = Some(value),
            _ => {}
        }
        if let Some(j) = d.iter().position(|&b| b == b';') {
            d = &d[j + 1..];
        }
    }
    Ok((name, filename, star))
}

/// `normalize_filename`: percent-escapes undone when every `%` starts one,
/// then the last path segment.
fn normalize_filename(filename: &[u8]) -> Vec<u8> {
    let decodable = filename
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b'%')
        .all(|(i, _)| filename.get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)));
    let decoded = if decodable {
        let mut out = Vec::with_capacity(filename.len());
        let mut i = 0;
        while i < filename.len() {
            if filename[i] == b'%' {
                let hex = std::str::from_utf8(&filename[i + 1..i + 3]).unwrap_or("00");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
                i += 3;
            } else {
                out.push(filename[i]);
                i += 1;
            }
        }
        out
    } else {
        filename.to_vec()
    };
    decoded.split(|&b| b == b'/' || b == b'\\').rfind(|s| !s.is_empty()).map(<[u8]>::to_vec).unwrap_or_default()
}

/// `head[regex, 1]`, unfolded.
fn header(head: &[u8], regex: &Regex) -> Option<Vec<u8>> {
    regex.captures(head).map(|c| c[1].to_vec())
}

fn unfold(value: &[u8]) -> Vec<u8> {
    OBS_UNFOLD.replace_all(value, &b"$1"[..]).into_owned()
}

/// `Rack::Multipart.parse_multipart`: the parts, or None when Rack does not
/// treat the body as multipart (no body, or no boundary in the type), so
/// that it reads the body as a URL-encoded form instead.
pub fn parse(content_type: Option<&str>, body: &[u8]) -> Result<Option<Vec<Part>>, Error> {
    if body.is_empty() {
        return Ok(None);
    }
    let Some(boundary) = content_type.map(|t| boundary(t.as_bytes())).transpose()?.flatten() else { return Ok(None) };
    if boundary.len() > 70 {
        return Err(Error::Raise);
    }
    let dash_boundary = [b"--".as_slice(), &boundary].concat();
    let mut parts: Vec<Part> = Vec::new();
    let mut open_files = 0;
    let mut retained = 0;
    let mut escapes = 0;

    // FAST_FORWARD: the first delimiter within the first read, skipping a
    // closing one unless the body is only that.
    let first_read = &body[..body.len().min(BUFSIZE)];
    let mut pos = 0;
    loop {
        match scan(first_read, pos, &dash_boundary) {
            Some((_, end, false)) => {
                pos = end;
                break;
            }
            Some((_, end, true)) => {
                pos = end;
                if pos == boundary.len() + 4 && &body[pos..] == b"\r\n" {
                    return Ok(Some(parts));
                }
            }
            None if body.len() > BOUNDARY_START_LIMIT => return Err(Error::Raise),
            None => return Err(Error::Eof),
        }
    }
    loop {
        // MIME_HEAD
        let Some(end) = find(body, b"\r\n\r\n", pos) else {
            return Err(if body.len() - pos > MIME_HEADER_BYTESIZE_LIMIT { Error::Raise } else { Error::Eof });
        };
        let head = &body[pos..end + 2];
        pos = end + 4;
        let content_type = header(head, &CONTENT_TYPE).map(|v| unfold(&v));
        let (mut name, filename) = match header(head, &CONTENT_DISPOSITION).filter(|d| d.len() <= CONTENT_DISPOSITION_MAX_BYTES) {
            Some(disposition) => {
                let (name, filename, star) = disposition_params(&unfold(&disposition), &mut escapes)?;
                let filename = match star {
                    Some(star) => Some(normalize_filename(star.splitn(3, |&b| b == b'\'').nth(2).unwrap_or(b""))),
                    None => filename.map(|f| normalize_filename(&f)),
                };
                (name, filename)
            }
            None => (header(head, &CONTENT_ID), None),
        };
        if name.as_ref().is_none_or(Vec::is_empty) {
            name = Some(match &filename {
                Some(f) => f.clone(),
                None => [content_type.as_deref().unwrap_or(b"text/plain"), b"[]"].concat(),
            });
        }
        retained += head.len();
        if retained > BUFFERED_UPLOAD_BYTESIZE_LIMIT {
            return Err(Error::Raise);
        }
        if filename.is_some() {
            open_files += 1;
        }
        parts.push(Part { name: name.unwrap_or_default(), filename, content_type, body: Vec::new() });
        if open_files >= FILE_LIMIT || parts.len() >= PART_LIMIT {
            return Err(Error::Raise);
        }
        let is_file = parts.last().is_some_and(|p| p.filename.is_some());

        // MIME_BODY
        let Some((start, _, _)) = scan(body, pos, &dash_boundary) else {
            if !is_file && retained + (body.len() - pos) > BUFFERED_UPLOAD_BYTESIZE_LIMIT {
                return Err(Error::Raise);
            }
            return Err(Error::Eof);
        };
        let data = body[pos..start].to_vec();
        if !is_file {
            retained += data.len();
            if retained > BUFFERED_UPLOAD_BYTESIZE_LIMIT {
                return Err(Error::Raise);
            }
        }
        if let Some(part) = parts.last_mut() {
            part.body = data;
        }
        pos = start + 2;

        // CONSUME_TOKEN
        match scan(body, pos, &dash_boundary) {
            Some((_, _, true)) | None => return Ok(Some(parts)),
            Some((_, end, false)) => pos = end,
        }
    }
}

/// How Rack tags a text part's name and value: UTF-8, unless its type is
/// exactly `text/plain` with a charset parameter (Encoding.find, else
/// binary). Err for a `text/plain` parameter without `=` (a NoMethodError).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    Utf8,
    UsAscii,
    /// ISO-8859-1, binary, or an encoding the Port does not transcode
    /// (read as ISO-8859-1).
    Latin1,
}

pub fn charset(content_type: Option<&[u8]>) -> Result<Charset, Error> {
    let Some(content_type) = content_type else { return Ok(Charset::Utf8) };
    // Ruby's split drops trailing empty fields.
    let mut list: Vec<&[u8]> = content_type.split(|&b| b == b';').collect();
    while list.len() > 1 && list.last().is_some_and(|l| l.is_empty()) {
        list.pop();
    }
    if strip(list[0]) != b"text/plain" {
        return Ok(Charset::Utf8);
    }
    let mut charset = Charset::Utf8;
    for param in &list[1..] {
        // `"".split("=", 2)` is empty: `k.strip!` on nil.
        if param.is_empty() {
            return Err(Error::Raise);
        }
        let mut kv = param.splitn(2, |&b| b == b'=');
        let k = kv.next().unwrap_or_default();
        let v = strip(kv.next().ok_or(Error::Raise)?);
        let v = if v.len() >= 2 && v.starts_with(b"\"") && v.ends_with(b"\"") {
            &v[1..v.len() - 1]
        } else if v == b"\"" {
            &v[..0]
        } else {
            v
        };
        if strip(k) == b"charset" {
            charset = match v.to_ascii_lowercase().as_slice() {
                b"utf-8" | b"utf8" | b"cp65001" => Charset::Utf8,
                b"us-ascii" | b"ascii" | b"ansi_x3.4-1968" | b"646" => Charset::UsAscii,
                _ => Charset::Latin1,
            };
        }
    }
    Ok(charset)
}

/// A name or value in its charset, as Rails keeps it; None when it is not
/// valid there (Rails' InvalidParameterError).
pub fn decode(bytes: &[u8], charset: Charset) -> Option<String> {
    match charset {
        Charset::Utf8 => String::from_utf8(bytes.to_vec()).ok(),
        Charset::UsAscii => bytes.is_ascii().then(|| String::from_utf8_lossy(bytes).into_owned()),
        Charset::Latin1 => Some(bytes.iter().map(|&b| b as char).collect()),
    }
}
