//! Reciprocal rank fusion and the per-note cap, as `Retrieval#call` and
//! `Retrieval#best` do them (app/models/retrieval.rb). Pure: the SQL that
//! finds candidates lives with the HTTP handler.

/// `Retrieval::DEFAULT_LIMIT`, `MAX_LIMIT`, `MAX_PER_NOTE`, `CANDIDATES`,
/// `MIN_SIMILARITY` and `RRF_K`.
pub const DEFAULT_LIMIT: i64 = 8;
pub const MAX_LIMIT: i64 = 50;
pub const MAX_PER_NOTE: usize = 3;
pub const CANDIDATES: i64 = 50;
pub const MIN_SIMILARITY: f64 = 0.5;
pub const RRF_K: f64 = 60.0;

/// Merged scores in the order Ruby's Hash holds them (keyword matches first,
/// then semantic-only ones), so sums happen in the same order.
pub fn fuse(keyword: &[i64], semantic: &[(i64, f64)]) -> Vec<(i64, f64)> {
    let mut scores: Vec<(i64, f64)> = Vec::new();
    let add = |scores: &mut Vec<(i64, f64)>, id: i64, value: f64| match scores.iter_mut().find(|(other, _)| *other == id) {
        Some((_, score)) => *score += value,
        None => scores.push((id, 0.0 + value)),
    };
    for (rank, &id) in keyword.iter().enumerate() {
        add(&mut scores, id, 1.0 / (RRF_K + rank as f64 + 1.0));
    }
    for (rank, &(id, distance)) in semantic.iter().enumerate() {
        if 1.0 - distance < MIN_SIMILARITY && !scores.iter().any(|(other, _)| *other == id) {
            continue;
        }
        add(&mut scores, id, 1.0 / (RRF_K + rank as f64 + 1.0));
    }
    scores
}

/// The best Passages: by score, then id; at most MAX_PER_NOTE per note;
/// `limit` in all. `note_of` gives a Passage's note, or None if it is gone.
pub fn best(scores: &[(i64, f64)], limit: usize, note_of: impl Fn(i64) -> Option<i64>) -> Vec<i64> {
    let mut ordered = scores.to_vec();
    ordered.sort_by(|(a_id, a), (b_id, b)| (-a).total_cmp(&-b).then(a_id.cmp(b_id)));
    let mut per_note: Vec<(i64, usize)> = Vec::new();
    let mut chosen = Vec::new();
    for (id, _) in ordered {
        let Some(note) = note_of(id) else { continue };
        let count = match per_note.iter_mut().find(|(n, _)| *n == note) {
            Some((_, count)) => {
                *count += 1;
                *count
            }
            None => {
                per_note.push((note, 1));
                1
            }
        };
        if count <= MAX_PER_NOTE {
            chosen.push(id);
        }
    }
    chosen.truncate(limit);
    chosen
}
