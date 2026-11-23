//! `Passage.embedding_input` and `Passage.digest_for` (app/models/passage.rb).

use rails_compat::ruby::is_blank;
use sha2::{Digest, Sha256};

/// `Passage::HEADING_SEPARATOR`.
pub const HEADING_SEPARATOR: &str = " › ";

/// The text the model embeds: the note's title and the Heading Trail give the
/// excerpt its context. A title-only note's Passage is its title, so that is
/// not repeated. `title` is the note's stored title, unstripped.
pub fn embedding_input(title: Option<&str>, heading_trail: &[String], body: &str) -> String {
    let trail = heading_trail.join(HEADING_SEPARATOR);
    let mut parts: Vec<&str> = [title, Some(trail.as_str())].into_iter().flatten().filter(|s| !is_blank(s)).collect();
    if heading_trail.is_empty() && title == Some(body) {
        parts.clear();
    }
    parts.push(body);
    parts.join("\n\n")
}

/// Identifies the embedding input, so an unchanged Passage keeps its
/// embedding when its note is recut: lowercase hex SHA-256.
pub fn digest(title: Option<&str>, heading_trail: &[String], body: &str) -> String {
    let hash = Sha256::digest(embedding_input(title, heading_trail, body).as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect()
}
