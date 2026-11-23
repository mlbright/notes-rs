//! `Retrieval#fts_query` (app/models/retrieval.rb): the query as a bag of
//! words for FTS5, each quoted so nothing a user types is read as FTS5 syntax.

use std::sync::LazyLock;

use rails_compat::ruby::downcase;
use regex::Regex;

/// `Retrieval::STOPWORDS`: ignored unless the query is made of nothing else.
pub const STOPWORDS: &[&str] = &[
    "a", "about", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can", "could", "did", "do", "does", "for", "from", "had",
    "has", "have", "how", "i", "if", "in", "into", "is", "it", "its", "me", "my", "no", "not", "of", "on", "or", "our", "should", "so",
    "that", "the", "their", "them", "then", "there", "these", "they", "this", "those", "to", "was", "we", "were", "what", "when", "where",
    "which", "who", "why", "will", "with", "would", "you", "your",
];

/// At most this many words reach FTS5.
pub const MAX_WORDS: usize = 32;

static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]+").expect("valid pattern"));

/// The FTS5 MATCH expression, or `None` when the query has no words.
pub fn fts_query(query: &str) -> Option<String> {
    let lowered = downcase(query);
    let mut words: Vec<&str> = vec![];
    for word in WORD.find_iter(&lowered).map(|m| m.as_str()) {
        if !words.contains(&word) {
            words.push(word);
        }
    }
    let content: Vec<&str> = words.iter().copied().filter(|w| !STOPWORDS.contains(w)).collect();
    if !content.is_empty() {
        words = content;
    }
    let quoted: Vec<String> = words.iter().take(MAX_WORDS).map(|w| format!("\"{w}\"")).collect();
    (!quoted.is_empty()).then(|| quoted.join(" OR "))
}
