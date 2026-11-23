//! `Passage::Cutter` (app/models/passage/cutter.rb): splits a note along
//! markdown headings, then paragraphs, packing consecutive paragraphs of one
//! section into Passages of up to [`MAX_LENGTH`] characters. A paragraph too
//! long on its own is split by lines, then sentences, then words. Checklist
//! notes are split by line instead of by paragraph.
//!
//! Lengths are in characters, as Ruby counts them. Ruby's `strip` (ASCII
//! whitespace and NUL) and ActiveSupport's `blank?` (Unicode whitespace)
//! differ, and both are kept where the Reference uses each.

use rails_compat::ruby::{is_blank, is_space, length, strip};

/// `Passage::Cutter::VERSION`, stored in `notes.passages_version`.
pub const CUTTER_VERSION: i64 = 1;

/// `Passage::Cutter::MAX_LENGTH`.
pub const MAX_LENGTH: usize = 1_500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    pub heading_trail: Vec<String>,
    pub body: String,
}

/// `Passage::Cutter.new(title:, body:, checklist:).cuts`.
pub fn cuts(title: Option<&str>, body: Option<&str>, checklist: bool) -> Vec<Cut> {
    let title = title.map(strip).filter(|t| !is_blank(t));
    let body = body.unwrap_or("").replace("\r\n", "\n");
    let cuts: Vec<Cut> = sections(&body)
        .into_iter()
        .flat_map(|(trail, lines)| pieces(&lines, checklist).into_iter().map(move |body| Cut { heading_trail: trail.clone(), body }))
        .collect();
    if !cuts.is_empty() {
        return cuts;
    }
    // A note with nothing but a title (or only headings) still gets one Passage.
    let stripped = strip(&body);
    let text = title.or((!is_blank(stripped)).then_some(stripped));
    text.map(|t| fit(t).into_iter().map(|body| Cut { heading_trail: vec![], body }).collect()).unwrap_or_default()
}

/// `each_line(chomp: true)`: lines without their `\n` (and a `\r` right
/// before it); no empty line after a final newline.
fn each_line_chomp(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') || text.is_empty() {
        lines.pop();
    }
    let last = lines.len().saturating_sub(1);
    let ends_with_newline = text.ends_with('\n');
    for (i, line) in lines.iter_mut().enumerate() {
        if i < last || ends_with_newline {
            *line = line.strip_suffix('\r').unwrap_or(line);
        }
    }
    lines
}

/// `FENCE = /\A {0,3}(```|~~~)/`
fn is_fence(line: &str) -> bool {
    let rest = line.trim_start_matches(' ');
    line.len() - rest.len() <= 3 && (rest.starts_with("```") || rest.starts_with("~~~"))
}

/// `HEADING = /\A {0,3}(#+)[ \t]+(.+?)(?:[ \t]+#+)?[ \t]*\z/`: the level and
/// the captured text (before `strip`).
fn heading(line: &str) -> Option<(usize, &str)> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let after_hashes = rest.trim_start_matches('#');
    let level = rest.len() - after_hashes.len();
    if level == 0 {
        return None;
    }
    let content = after_hashes.trim_start_matches([' ', '\t']);
    let run = after_hashes.len() - content.len();
    if run == 0 {
        return None;
    }
    // `[ \t]+` is greedy, so it takes the whole run unless that leaves nothing
    // for `.+?`; then it gives back one character (the text is all spaces/tabs).
    let text = if content.is_empty() {
        if run < 2 {
            return None;
        }
        &after_hashes[run - 1..]
    } else {
        content
    };
    Some((level, shortest_heading_text(text)))
}

/// The lazy `(.+?)`: the shortest non-empty prefix whose remainder matches
/// `(?:[ \t]+#+)?[ \t]*\z`.
fn shortest_heading_text(text: &str) -> &str {
    for (end, _) in text.char_indices().skip(1).chain(std::iter::once((text.len(), ' '))) {
        if closes_heading(&text[end..]) {
            return &text[..end];
        }
    }
    text
}

fn closes_heading(rest: &str) -> bool {
    let tabs = |s: &str| s.chars().all(|c| c == ' ' || c == '\t');
    if tabs(rest) {
        return true;
    }
    let after_space = rest.trim_start_matches([' ', '\t']);
    if after_space.len() == rest.len() {
        return false;
    }
    let after_hashes = after_space.trim_start_matches('#');
    after_hashes.len() < after_space.len() && tabs(after_hashes)
}

type Section<'a> = (Vec<String>, Vec<&'a str>);

/// `sections`: `[heading_trail, lines]` in note order, one per section.
fn sections(body: &str) -> Vec<Section<'_>> {
    let mut sections: Vec<Section<'_>> = vec![(vec![], vec![])];
    let mut trail: Vec<(usize, String)> = vec![];
    let mut in_fence = false;
    for line in each_line_chomp(body) {
        if is_fence(line) {
            in_fence = !in_fence;
        }
        match heading(line).filter(|(level, _)| !in_fence && *level <= 6) {
            Some((level, text)) => {
                // take_while in Ruby; the trail's levels always increase, so retain is the same.
                trail.retain(|(other, _)| *other < level);
                trail.push((level, strip(text).to_string()));
                sections.push((trail.iter().map(|(_, t)| t.clone()).collect(), vec![]));
            }
            None => sections.last_mut().expect("at least one section").1.push(line),
        }
    }
    sections
}

fn pieces(lines: &[&str], checklist: bool) -> Vec<String> {
    if checklist {
        let fitted = lines.iter().filter(|l| !is_blank(l)).flat_map(|l| fit(strip(l))).collect();
        pack(fitted, "\n")
    } else {
        pack(paragraphs(lines).iter().flat_map(|p| fit(p)).collect(), "\n\n")
    }
}

/// Lines grouped into paragraphs at blank lines; a fenced code block stays
/// one paragraph even when it contains blank lines.
fn paragraphs(lines: &[&str]) -> Vec<String> {
    let mut paragraphs: Vec<Vec<&str>> = vec![vec![]];
    let mut in_fence = false;
    for &line in lines {
        if is_fence(line) {
            in_fence = !in_fence;
        }
        if is_blank(line) && !in_fence {
            if !paragraphs.last().expect("nonempty").is_empty() {
                paragraphs.push(vec![]);
            }
        } else {
            paragraphs.last_mut().expect("nonempty").push(line);
        }
    }
    paragraphs.into_iter().filter(|p| !p.is_empty()).map(|p| strip(&p.join("\n")).to_string()).filter(|p| !is_blank(p)).collect()
}

/// Splits text into pieces of at most MAX_LENGTH, preferring line, then
/// sentence, then word boundaries.
fn fit(text: &str) -> Vec<String> {
    if length(text) <= MAX_LENGTH {
        return vec![text.to_string()];
    }
    let lines: Vec<&str> = ruby_split(text, |s| s.find('\n').map(|i| (i, i + 1))).into_iter().filter(|l| !is_blank(l)).collect();
    if lines.len() > 1 {
        return pack(lines.iter().flat_map(|l| fit(l)).collect(), "\n");
    }
    let sentences = ruby_split(text, sentence_break);
    if sentences.len() > 1 {
        return pack(sentences.iter().flat_map(|s| fit(s)).collect(), " ");
    }
    wrap(text)
}

/// `/(?<=[.!?])\s+/`: the next run of ASCII whitespace that follows `.`, `!`
/// or `?`, as (start, end) byte offsets.
fn sentence_break(s: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = 1;
    while i < bytes.len() {
        if is_space(bytes[i] as char) && matches!(bytes[i - 1], b'.' | b'!' | b'?') {
            let end = bytes[i..].iter().position(|&b| !is_space(b as char)).map_or(bytes.len(), |n| i + n);
            return Some((i, end));
        }
        i += 1;
    }
    None
}

/// Ruby's `String#split` with a separator found by `next`: fields between
/// separators, with trailing empty fields removed.
fn ruby_split(text: &str, next: impl Fn(&str) -> Option<(usize, usize)>) -> Vec<&str> {
    let mut fields = vec![];
    let mut offset = 0;
    while let Some((start, end)) = next(&text[offset..]) {
        fields.push(&text[offset..offset + start]);
        offset += end;
    }
    fields.push(&text[offset..]);
    while fields.last().is_some_and(|f| f.is_empty()) {
        fields.pop();
    }
    fields
}

/// Hard wraps at whitespace (or at MAX_LENGTH characters when there is none).
fn wrap(text: &str) -> Vec<String> {
    let mut pieces = vec![];
    let mut rest: String = text.to_string();
    while length(&rest) > MAX_LENGTH {
        let chars: Vec<char> = rest.chars().collect();
        // rindex(/\s/, MAX_LENGTH): the last ASCII whitespace at or before it.
        let split_at = (0..=MAX_LENGTH).rev().find(|&i| is_space(chars[i])).filter(|&i| i != 0).unwrap_or(MAX_LENGTH);
        let head: String = chars[..split_at].iter().collect();
        let tail: String = chars[split_at..].iter().collect();
        pieces.push(strip(&head).to_string());
        rest = strip(&tail).to_string();
    }
    pieces.push(rest);
    pieces.into_iter().filter(|p| !is_blank(p)).collect()
}

/// Joins consecutive pieces while they fit in one Passage.
fn pack(pieces: Vec<String>, separator: &str) -> Vec<String> {
    let mut packed: Vec<String> = vec![];
    for piece in pieces {
        match packed.last_mut() {
            Some(last) if length(last) + length(separator) + length(&piece) <= MAX_LENGTH => {
                last.push_str(separator);
                last.push_str(&piece);
            }
            _ => packed.push(piece),
        }
    }
    packed
}
