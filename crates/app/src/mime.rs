//! Format negotiation as ActionDispatch performs it for the HTML
//! controllers (Http::MimeNegotiation, Mime::Type.parse, AcceptList):
//! `request.formats`, and the format a `respond_to` picks (vectors/formats.json).

use crate::params::Params;

/// A registered type: Mime::SET, in registration order (turbo-rails adds
/// turbo_stream last).
pub struct Mime {
    pub symbol: &'static str,
    pub string: &'static str,
    pub synonyms: &'static [&'static str],
    pub extensions: &'static [&'static str],
}

macro_rules! mime {
    ($symbol:literal, $string:literal, [$($syn:literal),*], [$($ext:literal),*]) => {
        Mime { symbol: $symbol, string: $string, synonyms: &[$($syn),*], extensions: &[$($ext),*] }
    };
}

pub const SET: &[Mime] = &[
    mime!("html", "text/html", ["application/xhtml+xml"], ["html", "xhtml"]),
    mime!("text", "text/plain", [], ["text", "txt"]),
    mime!("js", "text/javascript", ["application/javascript", "application/x-javascript"], ["js"]),
    mime!("css", "text/css", [], ["css"]),
    mime!("ics", "text/calendar", [], ["ics"]),
    mime!("csv", "text/csv", [], ["csv"]),
    mime!("vcf", "text/vcard", [], ["vcf"]),
    mime!("vtt", "text/vtt", ["vtt"], ["vtt"]),
    mime!("md", "text/markdown", [], ["md", "markdown"]),
    mime!("png", "image/png", [], ["png"]),
    mime!("jpeg", "image/jpeg", [], ["jpeg", "jpg", "jpe", "pjpeg"]),
    mime!("gif", "image/gif", [], ["gif"]),
    mime!("bmp", "image/bmp", [], ["bmp"]),
    mime!("tiff", "image/tiff", [], ["tiff", "tif"]),
    mime!("svg", "image/svg+xml", [], ["svg"]),
    mime!("webp", "image/webp", [], ["webp"]),
    mime!("mpeg", "video/mpeg", [], ["mpeg", "mpg", "mpe"]),
    mime!("mp3", "audio/mpeg", [], ["mp3", "mp1", "mp2"]),
    mime!("ogg", "audio/ogg", [], ["ogg", "oga", "spx", "opus"]),
    mime!("m4a", "audio/aac", ["audio/mp4"], ["m4a", "mpg4", "aac"]),
    mime!("webm", "video/webm", [], ["webm"]),
    mime!("mp4", "video/mp4", [], ["mp4", "m4v"]),
    mime!("otf", "font/otf", [], ["otf"]),
    mime!("ttf", "font/ttf", [], ["ttf"]),
    mime!("woff", "font/woff", [], ["woff"]),
    mime!("woff2", "font/woff2", [], ["woff2"]),
    mime!("xml", "application/xml", ["text/xml", "application/x-xml"], ["xml"]),
    mime!("rss", "application/rss+xml", [], ["rss"]),
    mime!("atom", "application/atom+xml", [], ["atom"]),
    mime!("yaml", "application/x-yaml", ["text/yaml"], ["yaml", "yml"]),
    mime!("multipart_form", "multipart/form-data", [], ["multipart_form"]),
    mime!("url_encoded_form", "application/x-www-form-urlencoded", [], ["url_encoded_form"]),
    mime!("json", "application/json", ["text/x-json", "application/jsonrequest", "application/problem+json"], ["json"]),
    mime!("pdf", "application/pdf", [], ["pdf"]),
    mime!("zip", "application/zip", [], ["zip"]),
    mime!("gzip", "application/gzip", ["application/x-gzip"], ["gzip", "gz"]),
    mime!("turbo_stream", "text/vnd.turbo-stream.html", [], ["turbo_stream"]),
];

/// An entry of `request.formats`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Type(&'static str),
    /// `*/*`.
    All,
}

impl Format {
    pub fn string(self) -> &'static str {
        match self {
            Format::All => "*/*",
            Format::Type(symbol) => by_symbol(symbol).map_or("", |m| m.string),
        }
    }
}

/// Mime::Type::InvalidMimeType, which Rails answers with 406.
#[derive(Debug, PartialEq, Eq)]
pub struct InvalidType;

fn by_symbol(symbol: &str) -> Option<&'static Mime> {
    SET.iter().find(|m| m.symbol == symbol)
}

/// What Mime::Type.lookup gives: a registered type, `*/*`, or an anonymous
/// type (dropped from `formats` later); raises for an invalid string.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Looked {
    Known(Format),
    Anonymous(String),
}

fn registered(string: &str) -> Option<Format> {
    if string == "*/*" {
        return Some(Format::All);
    }
    SET.iter().find(|m| m.string == string || m.synonyms.contains(&string)).map(|m| Format::Type(m.symbol))
}

fn mime_name(s: &[u8]) -> usize {
    if s.first().is_none_or(|b| !b.is_ascii_alphanumeric()) {
        return 0;
    }
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b);
    1 + s[1..].iter().take(126).take_while(|&&b| allowed(b)).count()
}

/// MIME_REGEXP: `*/*`, or `name/(*|name)` with ` *; *name(=value)?`
/// parameters and trailing whitespace.
fn valid(string: &str) -> bool {
    let s = string.as_bytes();
    if s == b"*/*" {
        return true;
    }
    let mut i = mime_name(s);
    if i == 0 || s.get(i) != Some(&b'/') {
        return false;
    }
    i += 1;
    if s.get(i) == Some(&b'*') {
        i += 1;
    } else {
        let n = mime_name(&s[i..]);
        if n == 0 {
            return false;
        }
        i += n;
    }
    // (?>parameter)*: atomic, so each parameter is taken greedily.
    loop {
        let mut j = i;
        while s.get(j) == Some(&b' ') {
            j += 1;
        }
        if s.get(j) != Some(&b';') {
            break;
        }
        j += 1;
        while s.get(j) == Some(&b' ') {
            j += 1;
        }
        let n = mime_name(&s[j..]);
        if n == 0 {
            break;
        }
        j += n;
        if s.get(j) == Some(&b'=') {
            let v = &s[j + 1..];
            let value = if v.first() == Some(&b'"') {
                v[1..].iter().position(|&b| b == b'"' || b == b'\r' || b == b'\\').filter(|&k| v[1 + k] == b'"').map(|k| k + 2)
            } else {
                Some(mime_name(v)).filter(|&n| n > 0)
            };
            if let Some(n) = value {
                j += 1 + n;
            }
        }
        i = j;
    }
    s[i..].iter().all(|b| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
}

fn lookup(string: &str) -> Result<Looked, InvalidType> {
    if let Some(f) = registered(string) {
        return Ok(Looked::Known(f));
    }
    let string = string.split(';').next().unwrap_or("").trim_end_matches(|c: char| c.is_ascii_whitespace() || c == '\0');
    if let Some(f) = registered(string) {
        return Ok(Looked::Known(f));
    }
    if valid(string) { Ok(Looked::Anonymous(string.to_string())) } else { Err(InvalidType) }
}

/// `/^(text|application)\/\*/` then `Mime::SET.select { |m| m.match?(type) }`.
fn trailing_star(accept: &str) -> Option<Vec<Looked>> {
    let family = ["text", "application"].into_iter().find(|f| accept.starts_with(&format!("{f}/*")))?;
    Some(
        SET.iter()
            .filter(|m| m.synonyms.iter().any(|s| s.contains(family)) || m.string.contains(family))
            .map(|m| Looked::Known(Format::Type(m.symbol)))
            .collect(),
    )
}

/// Ruby's `String#to_f` for a q value.
fn ruby_to_f(s: &str) -> f64 {
    let s = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let b = s.as_bytes();
    let mut i = 0;
    let mut text = String::new();
    if matches!(b.first(), Some(b'+' | b'-')) {
        text.push(b[0] as char);
        i += 1;
    }
    let digits = |i: &mut usize, text: &mut String| {
        let start = *i;
        while *i < b.len() && (b[*i].is_ascii_digit() || (b[*i] == b'_' && *i > start && b.get(*i + 1).is_some_and(u8::is_ascii_digit))) {
            if b[*i] != b'_' {
                text.push(b[*i] as char);
            }
            *i += 1;
        }
        *i > start
    };
    if !digits(&mut i, &mut text) {
        return 0.0;
    }
    if b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
        text.push('.');
        i += 1;
        digits(&mut i, &mut text);
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut exp = String::from("e");
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            exp.push(b[j] as char);
            j += 1;
        }
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            while b.get(j).is_some_and(u8::is_ascii_digit) {
                exp.push(b[j] as char);
                j += 1;
            }
            text.push_str(&exp);
        }
    }
    text.parse().unwrap_or(0.0)
}

/// `/;\s*q="?/`: the byte range of the first separator.
fn q_separator(s: &str) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    (0..b.len()).find_map(|i| {
        if b[i] != b';' {
            return None;
        }
        let mut j = i + 1;
        while b.get(j).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')) {
            j += 1;
        }
        if b.get(j) != Some(&b'q') || b.get(j + 1) != Some(&b'=') {
            return None;
        }
        j += 2;
        if b.get(j) == Some(&b'"') {
            j += 1;
        }
        Some((i, j))
    })
}

/// `String#split(/;\s*q="?/)`: the parts, trailing empty ones dropped.
fn split_q(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = s;
    while let Some((a, b)) = q_separator(rest) {
        parts.push(&rest[..a]);
        rest = &rest[b..];
    }
    parts.push(rest);
    while parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    parts
}

/// ACCEPT_HEADER_REGEXP's matches: `[^,\s"](?:[^,"]|"[^"]*")*`.
fn accept_items(header: &str) -> Vec<&str> {
    let b = header.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b',' || b[i] == b'"' || matches!(b[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        loop {
            match b.get(i) {
                Some(b',') | None => break,
                Some(b'"') => match b[i + 1..].iter().position(|&c| c == b'"') {
                    Some(close) => i += close + 2,
                    None => break,
                },
                Some(_) => i += 1,
            }
        }
        out.push(&header[start..i]);
    }
    out
}

struct Item {
    index: usize,
    name: String,
    q: i64,
}

/// Mime::Type.parse.
fn parse(accept: &str) -> Result<Vec<Looked>, InvalidType> {
    if !accept.contains(',') {
        let accept = match q_separator(accept) {
            Some((i, _)) => accept[..i].trim(),
            None => accept,
        };
        if rails_compat::ruby::is_blank(accept) {
            return Ok(vec![]);
        }
        if let Some(types) = trailing_star(accept) {
            return Ok(types);
        }
        return Ok(vec![lookup(accept)?]);
    }
    let mut list = Vec::new();
    let mut index = 0;
    for header in accept_items(accept) {
        let parts = split_q(header);
        let Some(params) = parts.first() else { continue };
        let params = params.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\0');
        if params.is_empty() {
            continue;
        }
        let q = parts.get(1).copied();
        let names: Vec<String> = match trailing_star(params) {
            Some(types) => types
                .into_iter()
                .map(|t| match t {
                    Looked::Known(f) => f.string().to_string(),
                    Looked::Anonymous(s) => s,
                })
                .collect(),
            None => vec![params.to_string()],
        };
        for name in names {
            let q = match q {
                Some(q) => (ruby_to_f(q) * 100.0) as i64,
                None if name == "*/*" => 0,
                None => 100,
            };
            list.push(Item { index, name, q });
            index += 1;
        }
    }
    sort(&mut list);
    let mut out: Vec<Looked> = Vec::new();
    for item in list {
        let looked = lookup(&item.name)?;
        if !out.contains(&looked) {
            out.push(looked);
        }
    }
    Ok(out)
}

/// AcceptList.sort!.
fn sort(list: &mut Vec<Item>) {
    list.sort_by(|a, b| b.q.cmp(&a.q).then(a.index.cmp(&b.index)));
    let find = |list: &Vec<Item>, name: &str| list.iter().position(|i| i.name == name);
    let text_xml = find(list, "text/xml");
    let mut app_xml = find(list, "application/xml");
    match (text_xml, app_xml) {
        (Some(mut t), Some(mut a)) => {
            list[a].q = list[t].q.max(list[a].q);
            if a > t {
                list.swap(a, t);
                std::mem::swap(&mut a, &mut t);
            }
            list.remove(t);
            app_xml = Some(a);
        }
        (Some(t), None) => list[t].name = "application/xml".into(),
        _ => {}
    }
    if let Some(mut a) = app_xml {
        let q = list[a].q;
        let mut idx = a;
        while idx < list.len() {
            if list[idx].q < q {
                break;
            }
            if list[idx].name.ends_with("+xml") {
                list.swap(a, idx);
                a = idx;
            }
            idx += 1;
        }
    }
}

/// What `request.formats` reads from a request.
pub struct Request<'a> {
    /// `parameters[:format]`: path, query and body parameters.
    pub format: Option<&'a str>,
    pub accept: Option<&'a str>,
    pub xhr: bool,
    pub content_type: Option<&'a str>,
    pub path: &'a str,
}

/// `request.formats`.
pub fn formats(r: &Request<'_>) -> Result<Vec<Format>, InvalidType> {
    let known =
        |looked: Vec<Looked>| looked.into_iter().filter_map(|l| if let Looked::Known(f) = l { Some(f) } else { None }).collect::<Vec<_>>();
    if let Some(format) = r.format {
        return Ok(SET.iter().find(|m| m.extensions.contains(&format)).map(|m| vec![Format::Type(m.symbol)]).unwrap_or_default());
    }
    let accept = r.accept.map(str::trim).filter(|a| !a.is_empty());
    let accept_present = r.accept.is_some_and(|a| !rails_compat::ruby::is_blank(a));
    let content_type = r.content_type.filter(|c| !c.is_empty());
    let valid_accept =
        (r.xhr && (accept_present || content_type.is_some())) || (accept_present && !crate::web::browser_like(r.accept.unwrap_or("")));
    if valid_accept {
        return match accept {
            Some(accept) => Ok(known(parse(accept)?)),
            None => {
                // content_mime_type: up to the first `,` or `;`, stripped and
                // down-cased.
                let looked =
                    content_type.map(|c| lookup(&c.split([',', ';']).next().unwrap_or("").trim().to_ascii_lowercase())).transpose()?;
                Ok(known(looked.into_iter().collect()))
            }
        };
    }
    // format_from_path_extension: /\.(\w+)\z/ on the path.
    let ext = r.path.rsplit_once('.').map(|(_, e)| e).filter(|e| !e.is_empty() && e.chars().all(|c| c.is_alphanumeric() || c == '_'));
    if let Some(m) = ext.and_then(|e| SET.iter().find(|m| m.extensions.contains(&e))) {
        return Ok(vec![Format::Type(m.symbol)]);
    }
    Ok(vec![Format::Type(if r.xhr { "js" } else { "html" })])
}

/// `request.negotiate_mime(order)`: the first acceptable of `order`.
pub fn negotiate(formats: &[Format], order: &[&'static str]) -> Option<&'static str> {
    for f in formats {
        match f {
            Format::All => return order.first().copied(),
            Format::Type(symbol) if order.contains(symbol) => return Some(symbol),
            _ => {}
        }
    }
    None
}

/// The request's `formats`, from its parameters and headers. A body that
/// does not parse makes the `format` parameter unreadable
/// (`params_readable?` rescues the error), so Accept decides.
pub fn request_formats(ctx: &crate::web::Context<'_>) -> Result<Vec<Format>, InvalidType> {
    let format = ctx.params().ok().and_then(|p: Params| match p.get("format") {
        None | Some(crate::params::Param::Nil) => None,
        Some(f) => Some(f.to_ruby_s()),
    });
    let xhr = ctx.request.header("x-requested-with").is_some_and(|v| v.to_ascii_lowercase().contains("xmlhttprequest"));
    formats(&Request {
        format: format.as_deref(),
        accept: ctx.request.header("accept"),
        xhr,
        content_type: ctx.request.header("content-type"),
        path: &ctx.request.path,
    })
}
