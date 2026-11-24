//! ActionView's text helpers the views use, as ActiveSupport implements them.

/// `String#truncate(length, omission:)` without a separator: the text when
/// it has at most `length` characters, else its first `length -
/// omission.length` characters and the omission.
pub fn truncate(text: &str, length: usize, omission: &str) -> String {
    if text.chars().count() <= length {
        return text.to_string();
    }
    let keep = length.saturating_sub(omission.chars().count());
    let mut out: String = text.chars().take(keep).collect();
    out.push_str(omission);
    out
}
