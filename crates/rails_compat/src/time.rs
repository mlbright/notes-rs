//! Times as the Reference reads, writes and prints them: Active Record's
//! SQLite datetime text, ActiveSupport's JSON form, and the ISO 8601 parsing
//! that `Time.zone.iso8601` performs (Ruby's `Date._iso8601`, then
//! `Time.new`). The app's time zone is UTC.

use std::fmt;

/// An instant in UTC with nanosecond precision, in the proleptic Gregorian
/// calendar that Ruby's Time uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp {
    /// Seconds since 1970-01-01T00:00:00Z.
    pub seconds: i64,
    /// 0..1_000_000_000
    pub nanos: u32,
}

/// A broken-down UTC time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub nanos: u32,
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's
/// days_from_civil).
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let month = i64::from(month);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day number from [`days_from_civil`].
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

pub fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

impl Timestamp {
    /// The system clock.
    pub fn now() -> Timestamp {
        let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        Timestamp { seconds: elapsed.as_secs() as i64, nanos: elapsed.subsec_nanos() }
    }

    pub fn from_civil(c: Civil) -> Timestamp {
        let days = days_from_civil(c.year, c.month, c.day);
        Timestamp { seconds: days * 86_400 + i64::from(c.hour) * 3_600 + i64::from(c.minute) * 60 + i64::from(c.second), nanos: c.nanos }
    }

    pub fn civil(self) -> Civil {
        let days = self.seconds.div_euclid(86_400);
        let secs = self.seconds.rem_euclid(86_400) as u32;
        let (year, month, day) = civil_from_days(days);
        Civil { year, month, day, hour: secs / 3_600, minute: secs / 60 % 60, second: secs % 60, nanos: self.nanos }
    }

    /// Microseconds, truncated, as Ruby's `Time#usec`.
    pub fn usec(self) -> u32 {
        self.nanos / 1_000
    }

    /// The text Active Record writes to a SQLite datetime column, and binds
    /// when comparing with one: `2026-01-05 09:00:00`, plus `.%06d` when the
    /// microseconds are not zero.
    pub fn to_db(self) -> String {
        let c = self.civil();
        let mut text = format!("{} {:02}:{:02}:{:02}", format_date(c.year, c.month, c.day), c.hour, c.minute, c.second);
        if self.usec() > 0 {
            text.push_str(&format!(".{:06}", self.usec()));
        }
        text
    }

    /// ActiveSupport's JSON form of a time: ISO 8601 in UTC with milliseconds,
    /// truncated, e.g. `2026-01-05T14:00:00.999Z`.
    pub fn to_json_string(self) -> String {
        let c = self.civil();
        format!("{}T{:02}:{:02}:{:02}.{:03}Z", format_date(c.year, c.month, c.day), c.hour, c.minute, c.second, self.nanos / 1_000_000)
    }

    /// `time.utc.iso8601(9)`.
    pub fn to_iso8601_nanos(self) -> String {
        let c = self.civil();
        format!("{}T{:02}:{:02}:{:02}.{:09}Z", format_date(c.year, c.month, c.day), c.hour, c.minute, c.second, self.nanos)
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_iso8601_nanos())
    }
}

/// `strftime("%Y-%m-%d")`: at least four year digits, with a leading `-` for
/// years before 1 CE.
fn format_date(year: i64, month: u32, day: u32) -> String {
    if year < 0 { format!("-{:04}-{month:02}-{day:02}", -year) } else { format!("{year:04}-{month:02}-{day:02}") }
}

/// Reads a datetime column's text as Active Record does for the formats it
/// writes: `YYYY-MM-DD HH:MM[:SS[.fraction]]`, with `T` or a space between
/// date and time. Fractions beyond microseconds are dropped.
pub fn parse_db(text: &str) -> Option<Timestamp> {
    let b = text.as_bytes();
    let digits = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = b.get(range)?;
        if part.iter().all(u8::is_ascii_digit) { std::str::from_utf8(part).ok()?.parse().ok() } else { None }
    };
    if b.len() < 16 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b' ' | b'T') || b[13] != b':' {
        return None;
    }
    let year = i64::from(digits(0..4)?);
    let (month, day, hour, minute) = (digits(5..7)?, digits(8..10)?, digits(11..13)?, digits(14..16)?);
    let mut second = 0;
    let mut nanos = 0;
    let mut rest = &b[16..];
    if let [b':', ..] = rest {
        second = digits(17..19)?;
        rest = &b[19..];
        if let [b'.', fraction @ ..] = rest {
            if fraction.is_empty() || !fraction.iter().all(u8::is_ascii_digit) {
                return None;
            }
            let micros = fraction.iter().take(6).fold(0_u32, |n, d| n * 10 + u32::from(d - b'0'));
            nanos = micros * 10_u32.pow(6 - fraction.len().min(6) as u32) * 1_000;
            rest = &[];
        }
    }
    if !rest.is_empty() || !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    Some(Timestamp::from_civil(Civil { year, month, day, hour, minute, second, nanos }))
}

pub fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        _ => 28,
    }
}

/// `Time.zone.iso8601(text)` with the zone UTC: `None` where it raises
/// ArgumentError.
pub fn parse_iso8601(text: &str) -> Option<Timestamp> {
    let parts = iso8601_parts(text)?;
    let year = parts.year?;
    let (month, day) = match parts.yday {
        Some(yday) => {
            let length = if is_leap_year(year) { 366 } else { 365 };
            if yday == 0 || yday > length {
                return None;
            }
            let (_, month, day) = civil_from_days(days_from_civil(year, 1, 1) + i64::from(yday) - 1);
            (month, day)
        }
        None => (parts.month?, parts.day?),
    };
    time_new(year, month, day, parts.hour, parts.minute, parts.second, parts.nanos, parts.offset)
}

/// Ruby's `Time.new(year, mon, mday, hour, min, sec, utc_offset)` validation
/// and normalization: a day past the month's end rolls into the next month,
/// hour 24 (with zero minutes and seconds) and second 60 roll forward.
#[allow(clippy::too_many_arguments)]
fn time_new(year: i64, month: u32, day: u32, hour: u32, minute: u32, second: u32, nanos: u32, offset: i64) -> Option<Timestamp> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || minute > 59 || second > 60 || hour > 24 {
        return None;
    }
    if hour == 24 && (minute != 0 || second != 0 || nanos != 0) {
        return None;
    }
    if offset <= -86_400 || offset >= 86_400 {
        return None;
    }
    let days = days_from_civil(year, month, 1) + i64::from(day) - 1;
    let seconds = days * 86_400 + i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second) - offset;
    Some(Timestamp { seconds, nanos })
}

#[derive(Default)]
struct Parts {
    year: Option<i64>,
    month: Option<u32>,
    day: Option<u32>,
    yday: Option<u32>,
    hour: u32,
    minute: u32,
    second: u32,
    nanos: u32,
    offset: i64,
}

/// `Date._iso8601`'s extended then basic date-time patterns (date 3.5.1,
/// ext/date/date_parse.c). Only the fields TimeZone#iso8601 reads are kept;
/// week dates and time-only forms yield no year, which it rejects.
fn iso8601_parts(text: &str) -> Option<Parts> {
    if text.len() > 128 {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let s = lower.trim_matches(super::ruby::is_space);
    extended(s).or_else(|| basic(s))
}

/// A cursor over ASCII text, for hand-written matching of the patterns.
#[derive(Clone, Copy)]
struct Cursor<'a> {
    s: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(s: &'a str) -> Self {
        Cursor { s: s.as_bytes(), at: 0 }
    }
    fn done(&self) -> bool {
        self.at == self.s.len()
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    /// Exactly n digits.
    fn digits(&mut self, n: usize) -> Option<&'a str> {
        let part = self.s.get(self.at..self.at + n)?;
        if part.iter().all(u8::is_ascii_digit) {
            self.at += n;
            std::str::from_utf8(part).ok()
        } else {
            None
        }
    }
    /// At least min digits, greedily.
    fn digits_min(&mut self, min: usize) -> Option<&'a str> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        if self.at - start >= min {
            std::str::from_utf8(&self.s[start..self.at]).ok()
        } else {
            self.at = start;
            None
        }
    }
    fn sign(&mut self) -> &'a str {
        let start = self.at;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.at += 1;
        }
        std::str::from_utf8(&self.s[start..self.at]).unwrap_or("")
    }
}

/// `str2num` on a signed year, completed by `comp_year69` when its text
/// (sign included) is shorter than four characters.
fn year(sign: &str, digits: &str) -> Option<i64> {
    let magnitude: i64 = digits.parse().ok()?;
    let year = if sign == "-" { -magnitude } else { magnitude };
    Some(if sign.len() + digits.len() < 4 { if year >= 69 { year + 1_900 } else { year + 2_000 } } else { year })
}

fn number(digits: &str) -> Option<u32> {
    digits.parse().ok()
}

/// `sec_fraction`: digits after the separator as a fraction, kept to
/// nanoseconds (Ruby keeps a Rational; nothing here needs more).
fn fraction(digits: &str) -> u32 {
    let mut nanos = 0_u32;
    for (i, d) in digits.bytes().take(9).enumerate() {
        nanos += u32::from(d - b'0') * 10_u32.pow(8 - i as u32);
    }
    nanos
}

/// `date_zone_to_diff` for what may follow the time: nothing, `z`, `±hh`,
/// `±hhmm`, or (extended only) `±hh:mm`. `None` if the text is not a zone.
///
/// With a colon, an hour over 23 or a minute over 59 makes Ruby's offset nil;
/// TimeZone#iso8601 then reads the wall-clock time in the app's zone (UTC),
/// so that is offset 0. Without a colon there is no range check here, and
/// Time.new rejects offsets of a day or more.
fn zone(rest: &[u8], extended: bool) -> Option<i64> {
    let two = |a: u8, b: u8| -> Option<i64> { (a.is_ascii_digit() && b.is_ascii_digit()).then(|| i64::from((a - b'0') * 10 + (b - b'0'))) };
    let (sign, hours, tail) = match rest {
        [] | [b'z'] => return Some(0),
        [s @ (b'+' | b'-'), h1, h2, tail @ ..] => (if *s == b'-' { -1 } else { 1 }, two(*h1, *h2)?, tail),
        _ => return None,
    };
    let minutes = match tail {
        [] => 0,
        [m1, m2] => two(*m1, *m2)?,
        [b':', m1, m2] if extended => {
            let minutes = two(*m1, *m2)?;
            if hours > 23 || minutes > 59 {
                return Some(0);
            }
            minutes
        }
        _ => return None,
    };
    Some(sign * (hours * 3_600 + minutes * 60))
}

/// The optional time after a date: `t(\d{2}):(\d{2})(?::(\d{2})(?:[,.](\d+))?)?`
/// then `(z|[-+]\d{2}(?::?\d{2})?)?` (extended), or the same without colons and
/// with an optional `t` (basic). Trailing whitespace was already trimmed.
fn time_part(mut c: Cursor<'_>, extended: bool, parts: &mut Parts) -> bool {
    if c.done() {
        return true;
    }
    if !c.eat(b't') && extended {
        return false;
    }
    let Some(hour) = c.digits(2) else { return false };
    if extended && !c.eat(b':') {
        return false;
    }
    let Some(minute) = c.digits(2) else { return false };
    parts.hour = number(hour).unwrap_or(0);
    parts.minute = number(minute).unwrap_or(0);
    let save = c;
    if (!extended || c.eat(b':'))
        && let Some(second) = c.digits(2)
    {
        parts.second = number(second).unwrap_or(0);
        let save = c;
        if (c.eat(b',') || c.eat(b'.'))
            && let Some(f) = c.digits_min(1)
        {
            parts.nanos = fraction(f);
        } else {
            c = save;
        }
    } else {
        c = save;
    }
    // The zone is the last optional group, so whatever is left must be one.
    match zone(&c.s[c.at..], extended) {
        Some(offset) => {
            parts.offset = offset;
            true
        }
        None => false,
    }
}

/// Extended calendar date: `([-+]?\d{2,}|-)-(\d{2})?(?:-(\d{2}))?`.
fn extended_calendar<'a>(mut c: Cursor<'a>, parts: &mut Parts) -> Option<Cursor<'a>> {
    let sign = c.sign();
    let year_digits = if sign == "-" && c.peek() == Some(b'-') { None } else { Some(c.digits_min(2)?) };
    if !c.eat(b'-') {
        return None;
    }
    let month = c.digits(2);
    let save = c;
    let day = if c.eat(b'-') { c.digits(2) } else { None };
    if day.is_none() {
        c = save;
    }
    match year_digits {
        Some(digits) => {
            parts.year = Some(year(sign, digits)?);
            parts.month = Some(number(month?)?);
        }
        None => parts.month = month.and_then(number),
    }
    parts.day = day.and_then(number);
    Some(c)
}

/// Extended ordinal date: `([-+]?\d{2,})?-(\d{3})`.
fn extended_ordinal<'a>(mut c: Cursor<'a>, parts: &mut Parts) -> Option<Cursor<'a>> {
    let save = c;
    let sign = c.sign();
    match c.digits_min(2) {
        Some(digits) => parts.year = Some(year(sign, digits)?),
        None => c = save,
    }
    if !c.eat(b'-') {
        return None;
    }
    parts.yday = Some(number(c.digits(3)?)?);
    Some(c)
}

/// Basic calendar date with a year of `year_len` digits:
/// `([-+]?(?:\d{4}|\d{2})|--)(\d{2}|-)(\d{2})`.
fn basic_calendar<'a>(mut c: Cursor<'a>, parts: &mut Parts, year_len: usize) -> Option<Cursor<'a>> {
    let sign = c.sign();
    if sign == "-" && c.eat(b'-') {
        return None; // "--mmdd" has no year
    }
    let digits = c.digits(year_len)?;
    parts.year = Some(year(sign, digits)?);
    parts.month = Some(number(c.digits(2)?)?);
    parts.day = Some(number(c.digits(2)?)?);
    Some(c)
}

/// Basic ordinal date: `([-+]?(?:\d{4}|\d{2}))(\d{3})`.
fn basic_ordinal<'a>(mut c: Cursor<'a>, parts: &mut Parts, year_len: usize) -> Option<Cursor<'a>> {
    let sign = c.sign();
    let digits = c.digits(year_len)?;
    parts.year = Some(year(sign, digits)?);
    parts.yday = Some(number(c.digits(3)?)?);
    Some(c)
}

fn extended(s: &str) -> Option<Parts> {
    let c = Cursor::new(s);
    for date in [extended_calendar, extended_ordinal] {
        let mut parts = Parts::default();
        if let Some(rest) = date(c, &mut parts)
            && time_part(rest, true, &mut parts)
        {
            return Some(parts);
        }
    }
    None
}

/// A basic-format date matcher, given the number of year digits to try.
type BasicDate = for<'a> fn(Cursor<'a>, &mut Parts, usize) -> Option<Cursor<'a>>;

fn basic(s: &str) -> Option<Parts> {
    let c = Cursor::new(s);
    let dates: [(BasicDate, usize); 4] = [(basic_calendar, 4), (basic_calendar, 2), (basic_ordinal, 4), (basic_ordinal, 2)];
    for (date, year_len) in dates {
        let mut parts = Parts::default();
        if let Some(rest) = date(c, &mut parts, year_len)
            && time_part(rest, false, &mut parts)
        {
            return Some(parts);
        }
    }
    None
}
