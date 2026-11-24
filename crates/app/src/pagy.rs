//! Pagy 43's offset pagination as the HTML views use it: `pagy(collection)`
//! with the default limit of 20, and `@pagy.series_nav` (vectors/helpers.json).

use crate::params::{Param, Params};
use rails_compat::message::escape;

pub const LIMIT: i64 = 20;
const SLOTS: i64 = 7;

/// Pagy::Offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pagy {
    pub count: i64,
    pub page: i64,
    pub last: i64,
    pub offset: i64,
    pub previous: Option<i64>,
    pub next: Option<i64>,
}

impl Pagy {
    pub fn new(count: i64, page: i64) -> Pagy {
        let last = ((count as f64 / LIMIT as f64).ceil() as i64).max(1);
        let offset = LIMIT * (page - 1);
        let (previous, next) = if page <= last {
            (Some(page - 1).filter(|&p| p > 0), Some(page + 1).filter(|&p| p <= last))
        } else {
            // An out-of-range page: nothing on it, and "previous" is the last.
            (Some(last), None)
        };
        Pagy { count, page, last, offset, previous, next }
    }

    pub fn pages(&self) -> i64 {
        self.last
    }

    /// Pagy::Request#resolve_page: `[params[:page].to_s.to_i, 1].max` over
    /// the query and form parameters.
    pub fn resolve_page(params: &Params) -> i64 {
        let text = params.get("page").map(Param::to_ruby_s).unwrap_or_default();
        match rails_compat::ruby::to_i(&text) {
            rails_compat::ruby::Integer::Small(n) => n.max(1),
            rails_compat::ruby::Integer::Huge { negative: true } => 1,
            rails_compat::ruby::Integer::Huge { negative: false } => i64::MAX / LIMIT,
        }
    }

    /// `series`: page numbers, the current one as text, gaps.
    fn series(&self) -> Vec<Item> {
        let mut series: Vec<Item> = if SLOTS >= self.last {
            (1..=self.last).map(Item::Page).collect()
        } else {
            let half = (SLOTS - 1) / 2;
            let start = if self.page <= half {
                1
            } else if self.page > self.last - SLOTS + half {
                self.last - SLOTS + 1
            } else {
                self.page - half
            };
            let mut s: Vec<Item> = (start..start + SLOTS).map(Item::Page).collect();
            let n = s.len();
            s[0] = Item::Page(1);
            if s[1] != Item::Page(2) {
                s[1] = Item::Gap;
            }
            if s[n - 2] != Item::Page(self.last - 1) {
                s[n - 2] = Item::Gap;
            }
            s[n - 1] = Item::Page(self.last);
            s
        };
        if let Some(i) = series.iter().position(|item| *item == Item::Page(self.page)) {
            series[i] = Item::Current(self.page);
        }
        series
    }

    /// `series_nav` for the request's path and query parameters.
    pub fn series_nav(&self, path: &str, query: &Params) -> String {
        let link = |page: i64, text: &str, aria: Option<&str>| {
            let rel = if Some(page) == self.previous {
                " rel=\"prev\""
            } else if Some(page) == self.next {
                " rel=\"next\""
            } else {
                ""
            };
            let aria = aria.map(|a| format!(" aria-label=\"{a}\"")).unwrap_or_default();
            format!("<a href=\"{}\"{rel}{aria}>{text}</a>", page_url(path, query, page))
        };
        let mut html = match self.previous {
            Some(p) => link(p, "&lt;", Some("Previous")),
            None => "<a role=\"link\" aria-disabled=\"true\" aria-label=\"Previous\">&lt;</a>".into(),
        };
        for item in self.series() {
            html.push_str(&match item {
                Item::Page(p) => link(p, &p.to_string(), None),
                Item::Current(p) => format!("<a role=\"link\" aria-disabled=\"true\" aria-current=\"page\">{p}</a>"),
                Item::Gap => "<a role=\"separator\" aria-disabled=\"true\">&hellip;</a>".into(),
            });
        }
        html.push_str(&match self.next {
            Some(p) => link(p, "&gt;", Some("Next")),
            None => "<a role=\"link\" aria-disabled=\"true\" aria-label=\"Next\">&gt;</a>".into(),
        });
        let label = if self.last == 1 { "Page" } else { "Pages" };
        format!("<nav class=\"pagy series-nav\" aria-label=\"{label}\">{html}</nav>")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Page(i64),
    Current(i64),
    Gap,
}

/// `compose_page_url`: the query with `page` set (appended when new) and
/// `limit` removed, built as Pagy's `build_nested_query` builds it.
fn page_url(path: &str, query: &Params, page: i64) -> String {
    let mut pairs: Vec<(String, Param)> = query.0.clone();
    match pairs.iter_mut().find(|(k, _)| k == "page") {
        Some((_, v)) => *v = Param::Int(page),
        None => pairs.push(("page".into(), Param::Int(page))),
    }
    pairs.retain(|(k, _)| k != "limit");
    let query = build(&Param::Hash(pairs), None);
    if query.is_empty() { path.to_string() } else { format!("{path}?{query}") }
}

fn build(value: &Param, prefix: Option<&str>) -> String {
    match value {
        Param::Arr(items) => items.iter().map(|v| build(v, Some(&format!("{}[]", prefix.unwrap_or(""))))).collect::<Vec<_>>().join("&"),
        Param::Hash(pairs) => pairs
            .iter()
            .map(|(k, v)| build(v, Some(&prefix.map_or_else(|| k.clone(), |p| format!("{p}[{k}]")))))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("&"),
        Param::Nil => escape(prefix.unwrap_or("")),
        other => format!("{}={}", escape(prefix.unwrap_or("")), escape(&other.to_ruby_s())),
    }
}
