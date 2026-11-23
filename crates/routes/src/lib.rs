//! Route recognition as the Reference's router (Journey) performs it, over
//! the ordered route table exported from the running app (generated.rs).
//! First match wins, in declaration order. Checked against
//! vectors/routing.json.
//!
//! Journey's rules that matter here: the path is normalized (repeated slashes
//! squeezed, a trailing slash dropped, percent-escapes upper-cased) before
//! matching; `:param` matches `[^/.?]+`; `*glob` matches one or more
//! characters across slashes; `(.:format)` is optional; values are
//! percent-decoded after matching; HEAD is recognized as GET.

pub mod generated;

use std::sync::LazyLock;

/// A recognized route: its table position, controller, action and path
/// parameters (decoded), `format` included when given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recognized {
    pub ordinal: usize,
    pub controller: String,
    pub action: String,
    pub params: Vec<(String, String)>,
}

impl Recognized {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

#[derive(Debug)]
enum Token {
    Slash,
    Literal(String),
    Param(String),
    Glob(String),
    Optional(Vec<Token>),
    Dot,
}

#[derive(Debug)]
struct Route {
    ordinal: usize,
    verb: String,
    controller: String,
    action: String,
    tokens: Vec<Token>,
}

fn parse(pattern: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' => tokens.push(Token::Slash),
            '.' => tokens.push(Token::Dot),
            ':' | '*' => {
                let mut name = String::new();
                while let Some(&n) = chars.peek() {
                    if n.is_alphanumeric() || n == '_' {
                        name.push(n);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(if c == ':' { Token::Param(name) } else { Token::Glob(name) });
            }
            '(' => {
                let mut depth = 1;
                let mut inner = String::new();
                for n in chars.by_ref() {
                    match n {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    inner.push(n);
                }
                tokens.push(Token::Optional(parse(&inner)));
            }
            _ => match tokens.last_mut() {
                Some(Token::Literal(text)) => text.push(c),
                _ => tokens.push(Token::Literal(c.to_string())),
            },
        }
    }
    tokens
}

static ROUTES: LazyLock<Vec<Route>> = LazyLock::new(|| {
    generated::ROUTES
        .iter()
        .filter_map(|contract| {
            let json: serde_json::Value = serde_json::from_str(contract.contract_json).ok()?;
            let verb = json["verb"].as_str()?.to_string();
            let controller = json["defaults"]["controller"].as_str()?.to_string();
            let action = json["defaults"]["action"].as_str()?.to_string();
            Some(Route { ordinal: contract.ordinal, verb, controller, action, tokens: parse(contract.path) })
        })
        .collect()
});

/// Journey::Router::Utils.normalize_path.
pub fn normalize_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 1);
    out.push('/');
    for c in path.chars() {
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.push(c);
    }
    if out != "/" {
        if out.ends_with('/') {
            out.pop();
        }
        let bytes = out.as_bytes();
        let mut fixed = String::with_capacity(out.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%'
                && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
            {
                fixed.push('%');
                fixed.push((bytes[i + 1] as char).to_ascii_uppercase());
                fixed.push((bytes[i + 2] as char).to_ascii_uppercase());
                i += 3;
            } else {
                let c = out[i..].chars().next().expect("char boundary");
                fixed.push(c);
                i += c.len_utf8();
            }
        }
        out = fixed;
    }
    out
}

/// Percent-decoding as Journey's `unescape_uri` does it (`+` stays `+`).
pub fn unescape(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (bytes.get(i + 1).and_then(hex), bytes.get(i + 2).and_then(hex))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: &u8) -> Option<u8> {
    (*b as char).to_digit(16).map(|d| d as u8)
}

/// Matches tokens against `path[at..]`, recording raw parameter values;
/// true only if the whole path is consumed. Optional groups are tried
/// present first, then absent.
fn matches(tokens: &[&Token], path: &str, at: usize, params: &mut Vec<(String, String)>) -> bool {
    let Some((first, rest)) = tokens.split_first() else { return at == path.len() };
    let try_split = |range: &mut dyn Iterator<Item = usize>, name: &str, params: &mut Vec<(String, String)>| {
        for end in range {
            if !path.is_char_boundary(end) {
                continue;
            }
            params.push((name.to_string(), path[at..end].to_string()));
            if matches(rest, path, end, params) {
                return true;
            }
            params.pop();
        }
        false
    };
    match first {
        Token::Slash => path[at..].starts_with('/') && matches(rest, path, at + 1, params),
        Token::Dot => path[at..].starts_with('.') && matches(rest, path, at + 1, params),
        Token::Literal(text) => path[at..].starts_with(text.as_str()) && matches(rest, path, at + text.len(), params),
        // [^/.?]+, greedy, backtracking to shorter matches.
        Token::Param(name) => {
            let len = path[at..].find(['/', '.', '?']).unwrap_or(path.len() - at);
            try_split(&mut (at + 1..=at + len).rev(), name, params)
        }
        // .+? : the shortest match that lets the rest succeed.
        Token::Glob(name) => try_split(&mut (at + 1..=path.len()), name, params),
        Token::Optional(inner) => {
            let mark = params.len();
            let joined: Vec<&Token> = inner.iter().chain(rest.iter().copied()).collect();
            if matches(&joined, path, at, params) {
                return true;
            }
            params.truncate(mark);
            matches(rest, path, at, params)
        }
    }
}

/// The first route matching `method` and `path` (the request path, without
/// the query string), or None where Rails raises RoutingError.
pub fn recognize(method: &str, path: &str) -> Option<Recognized> {
    let path = normalize_path(path);
    let method = if method == "HEAD" { "GET" } else { method };
    for route in ROUTES.iter() {
        if route.verb != method {
            continue;
        }
        let mut params = Vec::new();
        let tokens: Vec<&Token> = route.tokens.iter().collect();
        if matches(&tokens, &path, 0, &mut params) {
            let params = params.into_iter().map(|(k, v)| (k, unescape(&v))).collect();
            return Some(Recognized { ordinal: route.ordinal, controller: route.controller.clone(), action: route.action.clone(), params });
        }
    }
    None
}
