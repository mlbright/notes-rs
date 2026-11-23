//! Ruby core string and number semantics used by the app.

/// Ruby's `ISSPACE`: the ASCII whitespace that `split(" ")`, `Integer()` and
/// `strip` recognise. Unlike `char::is_ascii_whitespace` it includes `\v`.
pub fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r')
}

/// Ruby's `String#split(" ")` (awk-style): fields separated by runs of
/// [`is_space`] characters, ignoring leading and trailing whitespace.
pub fn split_whitespace(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_space).filter(|field| !field.is_empty())
}

/// `value&.split(" ")&.last`, as Api::BaseController reads a bearer token.
pub fn last_field(value: Option<&str>) -> Option<&str> {
    split_whitespace(value?).last()
}

/// A Ruby Integer: exact when it fits in an `i64`, otherwise only its sign
/// is kept, which is all the app needs (it clamps).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Integer {
    Small(i64),
    Huge { negative: bool },
}

impl Integer {
    /// `integer.clamp(min, max)`.
    pub fn clamp(self, min: i64, max: i64) -> i64 {
        match self {
            Integer::Small(n) => n.clamp(min, max),
            Integer::Huge { negative: true } => min,
            Integer::Huge { negative: false } => max,
        }
    }
}

/// Ruby's `Integer(s, 10)`: optional surrounding whitespace, an optional sign,
/// an optional `0d` prefix, then decimal digits with single underscores
/// between them. `None` where Ruby raises ArgumentError.
pub fn parse_integer(s: &str) -> Option<Integer> {
    let s = s.trim_matches(is_space);
    let (negative, rest) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let digits = rest.strip_prefix("0d").or_else(|| rest.strip_prefix("0D")).unwrap_or(rest);
    let bytes = digits.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() || !bytes[bytes.len() - 1].is_ascii_digit() {
        return None;
    }
    let mut value: i128 = 0;
    let mut huge = false;
    let mut previous_underscore = false;
    for &b in bytes {
        match b {
            b'_' if !previous_underscore => previous_underscore = true,
            b'0'..=b'9' => {
                previous_underscore = false;
                if !huge {
                    value = value * 10 + i128::from(b - b'0');
                    huge = value > i128::from(i64::MAX) + 1;
                }
            }
            _ => return None,
        }
    }
    let value = if negative { -value } else { value };
    Some(match i64::try_from(value) {
        Ok(n) if !huge => Integer::Small(n),
        _ => Integer::Huge { negative },
    })
}

/// Ruby's `String#to_i`: like [`parse_integer`] but lenient. Leading
/// whitespace, a sign and an `0d` prefix are skipped, then digits (single
/// underscores between them allowed) are read up to the first other
/// character; no digits gives 0.
pub fn to_i(s: &str) -> Integer {
    let s = s.trim_start_matches(is_space);
    let (negative, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let digits = match rest.strip_prefix("0d").or_else(|| rest.strip_prefix("0D")) {
        Some(after) if after.starts_with(|c: char| c.is_ascii_digit()) => after,
        _ => rest,
    };
    let mut value: i128 = 0;
    let mut huge = false;
    let mut previous_underscore = false;
    for (i, b) in digits.bytes().enumerate() {
        match b {
            b'0'..=b'9' => {
                previous_underscore = false;
                if !huge {
                    value = value * 10 + i128::from(b - b'0');
                    huge = value > i128::from(i64::MAX) + 1;
                }
            }
            b'_' if i > 0 && !previous_underscore => previous_underscore = true,
            _ => break,
        }
    }
    let value = if negative { -value } else { value };
    match i64::try_from(value) {
        Ok(n) if !huge => Integer::Small(n),
        _ => Integer::Huge { negative },
    }
}

/// ActiveModel::Type::Integer#cast for a String, as `find(params[:id])`
/// applies it: `None` for a blank value, otherwise [`to_i`].
pub fn cast_integer(s: &str) -> Option<Integer> {
    if is_blank(s) { None } else { Some(to_i(s)) }
}

/// Ruby's `String#downcase`: full Unicode case mapping applied one character
/// at a time. Unlike `str::to_lowercase` there is no final-sigma rule, so
/// "ΣΑΣ" becomes "σασ".
pub fn downcase(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// Ruby's `String#strip`: removes leading and trailing whitespace and NUL.
pub fn strip(s: &str) -> &str {
    s.trim_matches(|c| is_space(c) || c == '\0')
}

/// ActiveSupport's `blank?` for strings: empty or only Unicode whitespace
/// (`/\A[[:space:]]*\z/`).
pub fn is_blank(s: &str) -> bool {
    s.chars().all(char::is_whitespace)
}

/// The number of characters, as Ruby's `String#length` counts them.
pub fn length(s: &str) -> usize {
    s.chars().count()
}

/// Ruby's `Array#sum` over Floats: Kahan-Babuska compensated summation,
/// starting from the integer 0.
pub fn float_sum(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut sum = 0.0_f64;
    let mut compensation = 0.0_f64;
    for x in values {
        let t = sum + x;
        if sum.abs() >= x.abs() {
            compensation += (sum - t) + x;
        } else {
            compensation += (x - t) + sum;
        }
        sum = t;
    }
    sum + compensation
}
