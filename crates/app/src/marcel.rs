//! Marcel::MimeType.for, as Active Storage identifies an upload: the type
//! from the file's magic, the declared type, the type from the filename,
//! and application/octet-stream, narrowed to the most specific
//! (vectors/marcel.json; tables in marcel_tables.rs).

use std::sync::LazyLock;

pub const BINARY: &str = "application/octet-stream";

pub enum Offset {
    At(usize),
    Range(usize, usize),
}

pub enum Value {
    Bytes(&'static [u8]),
    Regex(&'static str),
    /// A rule with no value never matches.
    None,
}

pub struct Rule {
    pub offset: Offset,
    pub value: Value,
    pub children: &'static [Rule],
}

static REGEXES: LazyLock<Vec<(&'static str, regex::bytes::Regex)>> = LazyLock::new(|| {
    let mut out = Vec::new();
    fn collect(rules: &'static [Rule], out: &mut Vec<(&'static str, regex::bytes::Regex)>) {
        for rule in rules {
            if let Value::Regex(src) = rule.value
                && !out.iter().any(|(s, _)| *s == src)
            {
                out.push((src, regex::bytes::Regex::new(src).expect("Marcel's regexes translate")));
            }
            collect(rule.children, out);
        }
    }
    for (_, rules) in crate::marcel_tables::MAGIC {
        collect(rules, &mut out);
    }
    out
});

fn matches(data: &[u8], rules: &[Rule]) -> bool {
    rules.iter().any(|rule| {
        let start = match rule.offset {
            Offset::At(o) => o,
            Offset::Range(a, _) => a,
        };
        let hit = match (&rule.value, &rule.offset) {
            (Value::None, _) => false,
            (Value::Bytes(v), Offset::At(o)) => data.get(*o..o + v.len()) == Some(*v),
            (Value::Bytes(v), Offset::Range(a, b)) => match data.get(*a..) {
                Some(window) if !window.is_empty() => {
                    let window = &window[..window.len().min(b - a + v.len())];
                    window.windows(v.len()).any(|w| w == *v)
                }
                _ => false,
            },
            (Value::Regex(src), _) => match data.get(start..) {
                Some(window) if !window.is_empty() => {
                    let window = &window[..window.len().min(256)];
                    REGEXES.iter().find(|(s, _)| s == src).is_some_and(|(_, r)| r.is_match(window))
                }
                _ => false,
            },
        };
        hit && (rule.children.is_empty() || matches(data, rule.children))
    })
}

fn by_magic(data: &[u8]) -> Option<String> {
    crate::marcel_tables::MAGIC.iter().find(|(_, rules)| matches(data, rules)).map(|(t, _)| t.to_ascii_lowercase())
}

/// `File.extname`.
fn extname(name: &str) -> &str {
    let base = name.rsplit('/').next().unwrap_or("");
    let trimmed = base.trim_start_matches('.');
    match trimmed.rfind('.') {
        Some(i) => &trimmed[i..],
        None => "",
    }
}

fn by_extension(ext: &str) -> Option<String> {
    let ext = ext.to_lowercase();
    let ext = ext.strip_prefix('.').unwrap_or(&ext);
    crate::marcel_tables::EXTENSIONS
        .binary_search_by(|(k, _)| k.cmp(&ext))
        .ok()
        .map(|i| crate::marcel_tables::EXTENSIONS[i].1.to_ascii_lowercase())
}

fn parse_media_type(declared: &str) -> Option<String> {
    let lower = declared.to_lowercase();
    let first = lower.split([';', ',', ' ', '\t', '\n', '\x0b', '\x0c', '\r']).next().unwrap_or("");
    first.contains('/').then(|| first.to_string())
}

fn parents(t: &str) -> &'static [&'static str] {
    crate::marcel_tables::PARENTS.binary_search_by(|(k, _)| k.cmp(&t)).ok().map_or(&[], |i| crate::marcel_tables::PARENTS[i].1)
}

/// `Marcel::Magic.child?`.
pub fn child(child_type: &str, parent: &str) -> bool {
    child_type == parent || parents(child_type).iter().any(|p| child(p, parent))
}

/// `Marcel::MimeType.for(io, name:, declared_type:)`.
pub fn for_(data: Option<&[u8]>, name: Option<&str>, declared: Option<&str>) -> String {
    let from_data = data.and_then(by_magic);
    let from_declared = declared.and_then(parse_media_type).filter(|t| t != BINARY);
    let from_name = name.and_then(|n| by_extension(extname(n)));
    let mut candidates: Vec<String> = Vec::new();
    for c in [from_data, from_declared, from_name, Some(BINARY.to_string())].into_iter().flatten() {
        if !candidates.contains(&c) {
            candidates.push(c);
        }
    }
    let mut it = candidates.into_iter();
    let first = it.next().unwrap_or_else(|| BINARY.to_string());
    it.fold(first, |current, candidate| if child(&candidate, &current) { candidate } else { current })
}
