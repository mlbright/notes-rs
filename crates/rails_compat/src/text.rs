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

/// `distance_of_time_in_words(from, to)` (include_seconds: false, en
/// locale), as `time_ago_in_words` prints it.
pub fn distance_of_time_in_words(from: crate::time::Timestamp, to: crate::time::Timestamp) -> String {
    let (from, to) = if from > to { (to, from) } else { (from, to) };
    let nanos = |t: crate::time::Timestamp| i128::from(t.seconds) * 1_000_000_000 + i128::from(t.nanos);
    // Time - Time: the exact difference in nanoseconds, as a Float of seconds.
    let seconds = (nanos(to) - nanos(from)) as f64 / 1e9;
    let minutes = (seconds / 60.0).round() as i64;
    let plural =
        |count: i64, one: &str, other: &str| if count == 1 { one.to_string() } else { other.replace("%{count}", &count.to_string()) };
    let rounded = |divisor: f64| (minutes as f64 / divisor).round() as i64;
    match minutes {
        0 => "less than a minute".into(),
        1 => "1 minute".into(),
        2..45 => format!("{minutes} minutes"),
        45..90 => "about 1 hour".into(),
        90..1440 => plural(rounded(60.0), "about 1 hour", "about %{count} hours"),
        1440..2520 => "1 day".into(),
        2520..43200 => plural(rounded(1440.0), "1 day", "%{count} days"),
        43200..86400 => plural(rounded(43200.0), "about 1 month", "about %{count} months"),
        86400..525600 => plural(rounded(43200.0), "1 month", "%{count} months"),
        _ => {
            let (from_civil, to_civil) = (from.civil(), to.civil());
            let from_year = from_civil.year + i64::from(from_civil.month >= 3);
            let to_year = to_civil.year - i64::from(to_civil.month < 3);
            let leaps = |y: i64| y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400);
            let leap_years = if from_year > to_year { 0 } else { leaps(to_year) - leaps(from_year - 1) };
            let with_offset = minutes - leap_years * 1440;
            let remainder = with_offset.rem_euclid(525_600);
            let years = with_offset.div_euclid(525_600);
            if remainder < 131_400 {
                plural(years, "about 1 year", "about %{count} years")
            } else if remainder < 394_200 {
                plural(years, "over 1 year", "over %{count} years")
            } else {
                plural(years + 1, "almost 1 year", "almost %{count} years")
            }
        }
    }
}

/// `number_with_delimiter(n)`: thousands separated by commas.
pub fn number_with_delimiter(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}
