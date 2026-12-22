//! Lambo's timestamp: one instant type, one reader and one set of writers in
//! front of `jiff` (#362).
//!
//! [`Timestamp`] wraps `jiff::Timestamp` and is the only way the rest of the
//! crate holds an instant. The wrapper exists for three reasons:
//!
//! * **Text out is Lambo's, not the library's.** The five published spellings
//!   ([`Timestamp::to_offset_text`], [`Timestamp::to_z_text`],
//!   [`Timestamp::to_secs_z_text`], [`Timestamp::to_millis_z_text`] and
//!   `Display`) are written here, digit for digit as they were under chrono:
//!   a fraction of 0, 3, 6 or 9 digits, never the shortest one.
//! * **Text in is Lambo's too.** jiff's own parser accepts more than Lambo
//!   ever did (a time without seconds, the basic format, a bracketed zone, a
//!   comma for the fraction) and refuses some of what Lambo accepts. This type
//!   has no `FromStr` and does not use jiff's serde, so that parser is not
//!   reachable from user input, stored text, serde or SQL. The two grammars
//!   here are the ones chrono 0.4 had: [`Grammar::Strict`]
//!   (`DateTime::parse_from_rfc3339`) and [`Grammar::Lenient`] (chrono's
//!   `FromStr`, which serde used).
//! * **Arithmetic is checked.** jiff's `+` and `-` panic past the ends of its
//!   range, which is years -9999 to 9999. Outside tests this type has no
//!   operators: callers choose [`Timestamp::checked_add`] /
//!   [`Timestamp::checked_sub`] or the saturating forms, always with a
//!   [`SignedDuration`] and never a `Span`.
//!
//! # The range, and the two ways of reading past it
//!
//! A `Timestamp` holds `-009999-01-02T01:59:59Z` to
//! `9999-12-30T22:00:00.999999999Z` ([`Timestamp::MIN`], [`Timestamp::MAX`]).
//! Text can name an instant outside that. What a reader does then depends on
//! where the text came from:
//!
//! * **Input** (an MCP `event_time`, `--at`): refused, with an error that
//!   names the limit ([`Timestamp::parse_strict`],
//!   [`Timestamp::parse_lenient`], [`input`]).
//! * **Stored text** (a SQLite TEXT column, a stored type's JSON): read as the
//!   nearest end of the range ([`Timestamp::read_stored`], and
//!   `Deserialize`), so a store written before the move still opens. The row
//!   is not rewritten by being read.
//!
//! A second written `:60` is read as `:59` with the same fraction by both.

use std::fmt;

pub use jiff::SignedDuration;

/// An instant in UTC, to the nanosecond. See the [module docs](self).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(jiff::Timestamp);

/// The latest instant, as text: what a range error names.
const MAX_TEXT: &str = "9999-12-30T22:00:00.999999999Z";
/// The earliest instant, as text.
const MIN_TEXT: &str = "-009999-01-02T01:59:59Z";

/// An instant, or the result of arithmetic, outside [`Timestamp`]'s range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutOfRange {
    /// Before [`Timestamp::MIN`].
    Before,
    /// After [`Timestamp::MAX`].
    After,
}

impl fmt::Display for OutOfRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OutOfRange::Before => write!(
                f,
                "timestamp out of range: before the earliest supported instant, {MIN_TEXT}"
            ),
            OutOfRange::After => write!(
                f,
                "timestamp out of range: after the latest supported instant, {MAX_TEXT}"
            ),
        }
    }
}

impl std::error::Error for OutOfRange {}

impl OutOfRange {
    /// The end of the range this error is past.
    fn nearest(self) -> Timestamp {
        match self {
            OutOfRange::Before => Timestamp::MIN,
            OutOfRange::After => Timestamp::MAX,
        }
    }
}

impl Default for Timestamp {
    /// The Unix epoch.
    fn default() -> Self {
        Timestamp::UNIX_EPOCH
    }
}

impl Timestamp {
    /// The earliest instant, `-009999-01-02T01:59:59Z`.
    pub const MIN: Timestamp = Timestamp(jiff::Timestamp::MIN);
    /// The latest instant, `9999-12-30T22:00:00.999999999Z`.
    pub const MAX: Timestamp = Timestamp(jiff::Timestamp::MAX);
    /// `1970-01-01T00:00:00Z`.
    pub const UNIX_EPOCH: Timestamp = Timestamp(jiff::Timestamp::UNIX_EPOCH);

    /// The system clock's reading.
    pub fn now() -> Timestamp {
        Timestamp(jiff::Timestamp::now())
    }

    /// The instant `second` whole seconds and `nanosecond` nanoseconds from the
    /// Unix epoch. The two may differ in sign; the sum is what counts.
    pub fn new(second: i64, nanosecond: i32) -> Result<Timestamp, OutOfRange> {
        jiff::Timestamp::new(second, nanosecond)
            .map(Timestamp)
            .map_err(|_| side_of(second))
    }

    /// The instant `second` whole seconds from the Unix epoch.
    pub fn from_second(second: i64) -> Result<Timestamp, OutOfRange> {
        Timestamp::new(second, 0)
    }

    /// The instant `millisecond` milliseconds from the Unix epoch.
    pub fn from_millisecond(millisecond: i64) -> Result<Timestamp, OutOfRange> {
        jiff::Timestamp::from_millisecond(millisecond)
            .map(Timestamp)
            .map_err(|_| side_of(millisecond))
    }

    /// The instant `microsecond` microseconds from the Unix epoch.
    pub fn from_microsecond(microsecond: i64) -> Result<Timestamp, OutOfRange> {
        jiff::Timestamp::from_microsecond(microsecond)
            .map(Timestamp)
            .map_err(|_| side_of(microsecond))
    }

    /// The instant `nanosecond` nanoseconds from the Unix epoch.
    pub fn from_nanosecond(nanosecond: i128) -> Result<Timestamp, OutOfRange> {
        jiff::Timestamp::from_nanosecond(nanosecond)
            .map(Timestamp)
            .map_err(|_| {
                if nanosecond < 0 {
                    OutOfRange::Before
                } else {
                    OutOfRange::After
                }
            })
    }

    /// Midnight-based civil time in UTC, for fixtures and examples: `None` when
    /// the fields name no date or time, or one outside the range.
    pub fn from_ymd_hms(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Option<Timestamp> {
        if !(1..=12).contains(&month)
            || !(1..=days_in_month(year, month)).contains(&day)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return None;
        }
        let secs = days_from_civil(i64::from(year), month, day) * 86_400
            + i64::from(hour) * 3_600
            + i64::from(minute) * 60
            + i64::from(second);
        Timestamp::from_second(secs).ok()
    }

    /// Whole seconds from the Unix epoch, rounded toward the past (as chrono's
    /// `timestamp()` was; jiff's own `as_second` rounds toward zero).
    pub fn as_second(self) -> i64 {
        self.epoch_parts().0
    }

    /// Whole milliseconds from the Unix epoch, rounded toward the past.
    pub fn as_millisecond(self) -> i64 {
        let (secs, nanos) = self.epoch_parts();
        // In range by a wide margin: |secs| is below 4e11.
        secs * 1_000 + i64::from(nanos / 1_000_000)
    }

    /// Whole microseconds from the Unix epoch, rounded toward the past.
    pub fn as_microsecond(self) -> i64 {
        let (secs, nanos) = self.epoch_parts();
        secs * 1_000_000 + i64::from(nanos / 1_000)
    }

    /// Nanoseconds from the Unix epoch.
    pub fn as_nanosecond(self) -> i128 {
        self.0.as_nanosecond()
    }

    /// The nanoseconds after [`Timestamp::as_second`]: 0 to 999 999 999.
    pub fn subsec_nanosecond(self) -> u32 {
        self.epoch_parts().1
    }

    /// Whole seconds from the Unix epoch rounded toward the past, and the
    /// nanoseconds after that second (always below one second).
    pub fn epoch_parts(self) -> (i64, u32) {
        let (secs, nanos) = (self.0.as_second(), self.0.subsec_nanosecond());
        if nanos < 0 {
            (secs - 1, (nanos + 1_000_000_000) as u32)
        } else {
            (secs, nanos as u32)
        }
    }

    /// `self + duration`, or which end of the range the sum is past.
    pub fn checked_add(self, duration: SignedDuration) -> Result<Timestamp, OutOfRange> {
        self.0.checked_add(duration).map(Timestamp).map_err(|_| {
            if duration.is_negative() {
                OutOfRange::Before
            } else {
                OutOfRange::After
            }
        })
    }

    /// `self - duration`, or which end of the range the difference is past.
    pub fn checked_sub(self, duration: SignedDuration) -> Result<Timestamp, OutOfRange> {
        self.0.checked_sub(duration).map(Timestamp).map_err(|_| {
            if duration.is_negative() {
                OutOfRange::After
            } else {
                OutOfRange::Before
            }
        })
    }

    /// `self + duration`, stopping at the end of the range.
    pub fn saturating_add(self, duration: SignedDuration) -> Timestamp {
        self.checked_add(duration)
            .unwrap_or_else(OutOfRange::nearest)
    }

    /// `self - duration`, stopping at the end of the range.
    pub fn saturating_sub(self, duration: SignedDuration) -> Timestamp {
        self.checked_sub(duration)
            .unwrap_or_else(OutOfRange::nearest)
    }

    /// `self - other`, exactly: every difference of two instants fits a
    /// [`SignedDuration`]. Negative when `self` is the earlier.
    pub fn duration_since(self, other: Timestamp) -> SignedDuration {
        self.0.duration_since(other.0)
    }

    /// This instant cut to the whole second, toward the past.
    pub fn trunc_to_second(self) -> Timestamp {
        let (secs, _) = self.epoch_parts();
        // The floor of an instant in range is in range: `MIN` is a whole second.
        Timestamp::from_second(secs).unwrap_or(Timestamp::MIN)
    }

    /// `2026-12-22T10:00:00.500+00:00`: the offset spelled out, and the
    /// fraction at 0, 3, 6 or 9 digits.
    pub fn to_offset_text(self) -> String {
        self.text(Fraction::Auto, "+00:00")
    }

    /// `2026-12-22T10:00:00.500Z`: `Z`, and the fraction at 0, 3, 6 or 9
    /// digits. What serde writes.
    pub fn to_z_text(self) -> String {
        self.text(Fraction::Auto, "Z")
    }

    /// `2026-12-22T10:00:00Z`: `Z`, the fraction cut off.
    pub fn to_secs_z_text(self) -> String {
        self.text(Fraction::None, "Z")
    }

    /// `2026-12-22T10:00:00.500Z`: `Z` and exactly three fraction digits, the
    /// rest cut off. The SQLite store's fixed-width column text.
    pub fn to_millis_z_text(self) -> String {
        self.text(Fraction::Millis, "Z")
    }

    fn text(self, fraction: Fraction, suffix: &str) -> String {
        let mut out = String::with_capacity(35);
        let (secs, nanos) = self.epoch_parts();
        write_civil(&mut out, secs, nanos, 'T', fraction).expect("writing to a String");
        out.push_str(suffix);
        out
    }

    /// Read input in the strict grammar. An instant outside the range is
    /// refused, and the error names the limit.
    pub fn parse_strict(text: &str) -> Result<Timestamp, ParseError> {
        parse(text, Grammar::Strict)?
            .instant()
            .map_err(ParseError::Range)
    }

    /// Read input in the lenient grammar. An instant outside the range is
    /// refused, and the error names the limit.
    pub fn parse_lenient(text: &str) -> Result<Timestamp, ParseError> {
        parse(text, Grammar::Lenient)?
            .instant()
            .map_err(ParseError::Range)
    }

    /// Read text a store already holds. An instant outside the range is read
    /// as the nearest end of it, so that a store written before the range
    /// narrowed (#362) still opens; only text that is not a timestamp at all
    /// is an error.
    pub fn read_stored(text: &str, grammar: Grammar) -> Result<Timestamp, ParseError> {
        Ok(parse(text, grammar)?
            .instant()
            .unwrap_or_else(OutOfRange::nearest))
    }
}

/// Which end a value past the range is past, from its sign.
fn side_of(value: i64) -> OutOfRange {
    if value < 0 {
        OutOfRange::Before
    } else {
        OutOfRange::After
    }
}

/// `chrono`'s `Debug` for a UTC instant was the `Z` spelling; logs and
/// assertion messages keep it.
impl fmt::Debug for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (secs, nanos) = self.epoch_parts();
        write_civil(f, secs, nanos, 'T', Fraction::Auto)?;
        f.write_str("Z")
    }
}

/// The display form: `2026-12-22 10:00:00.500 UTC`.
impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (secs, nanos) = self.epoch_parts();
        write_civil(f, secs, nanos, ' ', Fraction::Auto)?;
        f.write_str(" UTC")
    }
}

/// Operators for tests only. Outside tests, arithmetic on a [`Timestamp`] is
/// spelled `checked_*` or `saturating_*`, so no input, configuration value or
/// stored instant can reach a panic.
#[cfg(test)]
mod operators {
    use super::{SignedDuration, Timestamp};

    impl std::ops::Add<SignedDuration> for Timestamp {
        type Output = Timestamp;
        fn add(self, rhs: SignedDuration) -> Timestamp {
            self.checked_add(rhs).expect("timestamp addition in range")
        }
    }

    impl std::ops::Sub<SignedDuration> for Timestamp {
        type Output = Timestamp;
        fn sub(self, rhs: SignedDuration) -> Timestamp {
            self.checked_sub(rhs)
                .expect("timestamp subtraction in range")
        }
    }

    impl std::ops::AddAssign<SignedDuration> for Timestamp {
        fn add_assign(&mut self, rhs: SignedDuration) {
            *self = *self + rhs;
        }
    }

    impl std::ops::SubAssign<SignedDuration> for Timestamp {
        fn sub_assign(&mut self, rhs: SignedDuration) {
            *self = *self - rhs;
        }
    }
}

/// `n` days of 86 400 seconds. Saturates; for constants and fixtures.
pub const fn days(n: i64) -> SignedDuration {
    SignedDuration::from_secs(n.saturating_mul(86_400))
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(crate) enum Fraction {
    /// 0, 3, 6 or 9 digits: the fewest of those that lose nothing.
    Auto,
    /// Exactly three digits, the rest cut.
    Millis,
    /// No fraction.
    None,
}

/// `YYYY-MM-DD<sep>HH:MM:SS[.fraction]` for the instant `secs` (floored) and
/// `nanos` after it. Works on plain integers, so it can also spell an instant
/// no [`Timestamp`] holds (the erasure tombstone's expiry).
pub(crate) fn write_civil(
    out: &mut impl fmt::Write,
    secs: i64,
    nanos: u32,
    separator: char,
    fraction: Fraction,
) -> fmt::Result {
    let (days, of_day) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    // A year outside 0000 to 9999 carries its sign, as ISO 8601 requires.
    if (0..=9999).contains(&year) {
        write!(out, "{year:04}")?;
    } else {
        write!(out, "{year:+05}")?;
    }
    write!(
        out,
        "-{month:02}-{day:02}{separator}{:02}:{:02}:{:02}",
        of_day / 3_600,
        of_day / 60 % 60,
        of_day % 60
    )?;
    match fraction {
        Fraction::None => Ok(()),
        Fraction::Millis => write!(out, ".{:03}", nanos / 1_000_000),
        Fraction::Auto if nanos == 0 => Ok(()),
        Fraction::Auto if nanos % 1_000_000 == 0 => write!(out, ".{:03}", nanos / 1_000_000),
        Fraction::Auto if nanos % 1_000 == 0 => write!(out, ".{:06}", nanos / 1_000),
        Fraction::Auto => write!(out, ".{nanos:09}"),
    }
}

/// Days from 1970-01-01 to the proleptic Gregorian date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The proleptic Gregorian date `days` days from 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn is_leap_year(year: i32) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Which of Lambo's two grammars to read text in. Both are chrono 0.4's, kept
/// case for case (`crate::test_util::timestamps::READ_PINS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grammar {
    /// RFC 3339 as `DateTime::parse_from_rfc3339` read it: `canon --at`,
    /// `session verify --at`, and the SQLite store's TEXT columns.
    ///
    /// Four-digit year, two digits for every other field, `T`, `t` or a space
    /// between date and time, an optional fraction of one or more digits
    /// (those after the ninth are dropped), then `Z`, `z` or `±HH:MM` (U+2212
    /// also stands for the minus). Nothing before or after.
    Strict,
    /// What chrono's `FromStr` read, and so what every serde field read: the
    /// strict grammar, plus whitespace around the fields, one-digit fields, a
    /// signed year of any length, an offset without its colon, and ` UTC` (the
    /// display form) for the offset.
    Lenient,
}

/// Why text was not read as a timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The text is not a timestamp in the grammar.
    Syntax(SyntaxError),
    /// The text names an instant outside [`Timestamp`]'s range.
    Range(OutOfRange),
}

/// How text fails a grammar. The messages are chrono 0.4's, which errors
/// already published quote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxError {
    /// A field's value is impossible: month 13, 30 February, hour 24, an
    /// offset of a day or more.
    OutOfRange,
    /// A character that cannot be where it is.
    Invalid,
    /// The text ends too soon.
    TooShort,
    /// Something follows the timestamp.
    TooLong,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SyntaxError::OutOfRange => "input is out of range",
            SyntaxError::Invalid => "input contains invalid characters",
            SyntaxError::TooShort => "premature end of input",
            SyntaxError::TooLong => "trailing input",
        })
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Syntax(e) => e.fmt(f),
            ParseError::Range(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ParseError {}

impl From<SyntaxError> for ParseError {
    fn from(e: SyntaxError) -> Self {
        ParseError::Syntax(e)
    }
}

use SyntaxError::{Invalid, TooLong, TooShort};
/// A field value that names no date, time or offset.
const BAD_VALUE: SyntaxError = SyntaxError::OutOfRange;

/// A timestamp as its text gave it: valid fields, not yet checked against the
/// range.
#[derive(Clone, Copy, Debug)]
struct Fields {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    /// 0 to 59: a written `:60` is already `:59`.
    second: u32,
    nanos: u32,
    /// Seconds east of UTC.
    offset: i32,
}

impl Fields {
    /// Check the values chrono checked, in the order it checked them. A second
    /// of 60 becomes 59 (jiff has no leap second; chrono kept the extra
    /// second, #362 decided to drop it).
    fn checked(mut self) -> Result<Fields, SyntaxError> {
        if !(1..=12).contains(&self.month)
            || !(1..=days_in_month(self.year, self.month)).contains(&self.day)
            || self.hour > 23
            || self.minute > 59
            || self.second > 60
            || self.offset.abs() >= 86_400
        {
            return Err(BAD_VALUE);
        }
        self.second = self.second.min(59);
        Ok(self)
    }

    /// The instant, or which end of the range it is past.
    fn instant(self) -> Result<Timestamp, OutOfRange> {
        let secs = days_from_civil(i64::from(self.year), self.month, self.day) * 86_400
            + i64::from(self.hour) * 3_600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
            - i64::from(self.offset);
        Timestamp::new(secs, self.nanos as i32)
    }
}

fn parse(text: &str, grammar: Grammar) -> Result<Fields, SyntaxError> {
    match grammar {
        Grammar::Strict => parse_strict(text),
        Grammar::Lenient => parse_lenient(text),
    }
}

/// `chrono::format::parse::parse_rfc3339`, step for step.
fn parse_strict(text: &str) -> Result<Fields, SyntaxError> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 {
        return Err(TooShort);
    }
    let digit = |at: usize| match bytes[at] {
        b @ b'0'..=b'9' => Ok(u32::from(b - b'0')),
        _ => Err(Invalid),
    };
    let two = |at: usize| Ok::<u32, SyntaxError>(digit(at)? * 10 + digit(at + 1)?);
    let literal = |at: usize, want: u8| {
        if bytes[at] == want {
            Ok(())
        } else {
            Err(Invalid)
        }
    };
    let year = two(0)? * 100 + two(2)?;
    literal(4, b'-')?;
    let month = two(5)?;
    literal(7, b'-')?;
    let day = two(8)?;
    if !(1..=12).contains(&month) || !(1..=days_in_month(year as i32, month)).contains(&day) {
        return Err(BAD_VALUE);
    }
    if !matches!(bytes[10], b't' | b'T' | b' ') {
        return Err(Invalid);
    }
    let hour = two(11)?;
    literal(13, b':')?;
    let minute = two(14)?;
    literal(16, b':')?;
    let second = two(17)?;
    // The first 19 bytes are ASCII, so byte 19 and 20 are character boundaries.
    let (rest, nanos) = if bytes.get(19) == Some(&b'.') {
        fraction(&text[20..])?
    } else {
        (&text[19..], 0)
    };
    if hour > 23 || minute > 59 || second > 60 {
        return Err(BAD_VALUE);
    }
    let (rest, offset) = offset(rest, |s| match s.as_bytes().first() {
        Some(b':') => Ok(&s[1..]),
        Some(_) => Err(Invalid),
        None => Err(TooShort),
    })?;
    if !rest.is_empty() {
        return Err(TooLong);
    }
    Fields {
        year: year as i32,
        month,
        day,
        hour,
        minute,
        second,
        nanos,
        offset,
    }
    .checked()
}

/// `chrono`'s `impl FromStr for DateTime<FixedOffset>` (`parse_rfc3339_relaxed`
/// and `Parsed::to_datetime`), step for step.
fn parse_lenient(text: &str) -> Result<Fields, SyntaxError> {
    // A field: leading whitespace, then one to `width` digits.
    fn field(s: &str, width: usize, range: std::ops::RangeInclusive<i64>) -> Scan<'_, u32> {
        let (rest, value) = number(s.trim_start(), width)?;
        if !range.contains(&value) {
            return Err(BAD_VALUE);
        }
        Ok((rest, value as u32))
    }
    // Leading whitespace, then the literal.
    fn literal<'a>(s: &'a str, want: &str) -> Result<&'a str, SyntaxError> {
        let s = s.trim_start();
        if s.len() < want.len() {
            return Err(TooShort);
        }
        s.strip_prefix(want).ok_or(Invalid)
    }

    // The year: a sign lifts the four-digit limit.
    let s = text.trim_start();
    let (s, year) = if let Some(digits) = s.strip_prefix('-') {
        let (s, v) = number(digits, usize::MAX)?;
        (s, -v)
    } else if let Some(digits) = s.strip_prefix('+') {
        number(digits, usize::MAX)?
    } else {
        number(s, 4)?
    };
    let year = i32::try_from(year).map_err(|_| BAD_VALUE)?;
    let s = literal(s, "-")?;
    let (s, month) = field(s, 2, 1..=12)?;
    let s = literal(s, "-")?;
    let (s, day) = field(s, 2, 1..=31)?;
    let s = match s.as_bytes().first() {
        Some(b't' | b'T' | b' ') => &s[1..],
        Some(_) => return Err(Invalid),
        None => return Err(TooShort),
    };
    let (s, hour) = field(s, 2, 0..=23)?;
    let s = literal(s, ":")?;
    let (s, minute) = field(s, 2, 0..=59)?;
    let s = literal(s, ":")?;
    let (s, second) = field(s, 2, 0..=60)?;
    let (s, nanos) = match s.strip_prefix('.') {
        Some(digits) => fraction(digits)?,
        None => (s, 0),
    };
    let s = s.trim_start();
    let (s, offset) = if s.len() >= 3 && s.as_bytes()[..3].eq_ignore_ascii_case(b"UTC") {
        (&s[3..], 0)
    } else {
        offset(s, |s| {
            Ok(s.trim_start_matches(|c: char| c == ':' || c.is_whitespace()))
        })?
    };
    if !s.trim_start().is_empty() {
        return Err(TooLong);
    }
    Fields {
        year,
        month,
        day,
        hour,
        minute,
        second,
        nanos,
        offset,
    }
    .checked()
}

type Scan<'a, T> = Result<(&'a str, T), SyntaxError>;

/// One to `max` ASCII digits (`chrono::format::scan::number` with `min` 1).
fn number(s: &str, max: usize) -> Scan<'_, i64> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return Err(TooShort);
    }
    let mut n = 0i64;
    for (i, &c) in bytes.iter().take(max).enumerate() {
        if !c.is_ascii_digit() {
            if i == 0 {
                return Err(Invalid);
            }
            // A digit run ends on a character boundary.
            return Ok((&s[i..], n));
        }
        n = n
            .checked_mul(10)
            .and_then(|n| n.checked_add(i64::from(c - b'0')))
            .ok_or(BAD_VALUE)?;
    }
    Ok((&s[max.min(bytes.len())..], n))
}

/// The digits after the `.`: one or more, of which the first nine count and
/// the rest are dropped (`chrono::format::scan::nanosecond`).
fn fraction(s: &str) -> Scan<'_, u32> {
    let (rest, value) = number(s, 9)?;
    let consumed = s.len() - rest.len();
    let nanos = value as u32 * 10u32.pow(9 - consumed as u32);
    Ok((rest.trim_start_matches(|c: char| c.is_ascii_digit()), nanos))
}

/// `Z`, `z` or a signed `HH<colon>MM`, as seconds east of UTC
/// (`chrono::format::scan::timezone_offset`). `colon` consumes what stands
/// between the hours and the minutes. The hours run to 99 here; a day or more
/// is refused by [`Fields::checked`].
fn offset<'a>(
    s: &'a str,
    colon: impl Fn(&'a str) -> Result<&'a str, SyntaxError>,
) -> Scan<'a, i32> {
    if let Some(b'Z' | b'z') = s.as_bytes().first() {
        return Ok((&s[1..], 0));
    }
    let (s, negative) = match s.chars().next() {
        Some('+') => (&s[1..], false),
        Some('-') => (&s[1..], true),
        // U+2212 MINUS SIGN.
        Some('\u{2212}') => (&s['\u{2212}'.len_utf8()..], true),
        Some(_) => return Err(Invalid),
        None => return Err(TooShort),
    };
    let pair = |s: &str| match s.as_bytes() {
        [a, b, ..] => Ok((*a, *b)),
        _ => Err(TooShort),
    };
    let hours = match pair(s)? {
        (h1 @ b'0'..=b'9', h2 @ b'0'..=b'9') => i32::from((h1 - b'0') * 10 + (h2 - b'0')),
        _ => return Err(Invalid),
    };
    let s = colon(&s[2..])?;
    let minutes = match pair(s)? {
        (m1 @ b'0'..=b'5', m2 @ b'0'..=b'9') => i32::from((m1 - b'0') * 10 + (m2 - b'0')),
        (b'6'..=b'9', b'0'..=b'9') => return Err(BAD_VALUE),
        _ => return Err(Invalid),
    };
    let seconds = hours * 3_600 + minutes * 60;
    Ok((&s[2..], if negative { -seconds } else { seconds }))
}

// ---------------------------------------------------------------------------
// serde and JSON Schema
// ---------------------------------------------------------------------------

/// The `Z` spelling ([`Timestamp::to_z_text`]).
impl serde::Serialize for Timestamp {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&ZText(*self))
    }
}

struct ZText(Timestamp);

impl fmt::Display for ZText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

/// The reader of **stored** JSON: the lenient grammar, and an instant outside
/// the range read as the nearest end of it ([`Timestamp::read_stored`]). A
/// field that takes input must say so with [`input`], which refuses such an
/// instant.
impl<'de> serde::Deserialize<'de> for Timestamp {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(TextVisitor { stored: true })
    }
}

struct TextVisitor {
    stored: bool,
}

impl serde::de::Visitor<'_> for TextVisitor {
    type Value = Timestamp;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an RFC 3339 formatted date and time string")
    }

    fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Timestamp, E> {
        if self.stored {
            Timestamp::read_stored(text, Grammar::Lenient)
        } else {
            Timestamp::parse_lenient(text)
        }
        .map_err(E::custom)
    }
}

/// serde readers for fields that take **input** (an MCP tool's `event_time`):
/// the lenient grammar, with an instant outside the range refused by an error
/// that names the limit. Use as `#[serde(default, deserialize_with =
/// "crate::time::input::option")]`.
pub mod input {
    use super::{TextVisitor, Timestamp};

    /// A required timestamp.
    pub fn required<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Timestamp, D::Error> {
        deserializer.deserialize_str(TextVisitor { stored: false })
    }

    /// An optional timestamp: absent and `null` are `None`.
    pub fn option<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Timestamp>, D::Error> {
        struct Optional;
        impl<'de> serde::de::Visitor<'de> for Optional {
            type Value = Option<Timestamp>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an RFC 3339 formatted date and time string or null")
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_some<D: serde::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                required(deserializer).map(Some)
            }
        }
        deserializer.deserialize_option(Optional)
    }
}

/// `{"type": "string", "format": "date-time"}`, inline: the schema the tool
/// definitions have always published for a timestamp.
impl schemars::JsonSchema for Timestamp {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        "DateTime".into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        "lambo::time::Timestamp".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "format": "date-time"
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strict(text: &str) -> Result<(i64, u32), ParseError> {
        Timestamp::parse_strict(text).map(Timestamp::epoch_parts)
    }

    fn lenient(text: &str) -> Result<(i64, u32), ParseError> {
        Timestamp::parse_lenient(text).map(Timestamp::epoch_parts)
    }

    const BASE: i64 = 1_797_933_600;

    #[test]
    fn the_ends_of_the_range_are_jiffs() {
        assert_eq!(Timestamp::MIN.epoch_parts(), (-377_705_023_201, 0));
        assert_eq!(Timestamp::MAX.epoch_parts(), (253_402_207_200, 999_999_999));
        assert_eq!(Timestamp::MIN.to_z_text(), "-9999-01-02T01:59:59Z");
        assert_eq!(Timestamp::MAX.to_z_text(), MAX_TEXT);
        assert_eq!(Timestamp::new(253_402_207_201, 0), Err(OutOfRange::After));
        assert_eq!(Timestamp::new(-377_705_023_202, 0), Err(OutOfRange::Before));
    }

    /// The civil arithmetic here agrees with jiff's over the whole range.
    #[test]
    fn the_civil_conversion_agrees_with_jiff() {
        let (lo, hi) = (Timestamp::MIN.as_second(), Timestamp::MAX.as_second());
        // A coprime stride walks every month length and leap rule many times.
        let mut secs = lo;
        while secs <= hi {
            let at = Timestamp::from_second(secs).unwrap();
            let civil = jiff::tz::Offset::UTC.to_datetime(at.0);
            let expected = format!(
                "{}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
                if civil.year() < 0 {
                    format!("{:+05}", civil.year())
                } else {
                    format!("{:04}", civil.year())
                },
                civil.month(),
                civil.day(),
                civil.hour(),
                civil.minute(),
                civil.second()
            );
            assert_eq!(at.to_secs_z_text(), expected);
            // And back, through each reader that takes the spelling.
            if civil.year() >= 0 {
                assert_eq!(strict(&expected), Ok((secs, 0)), "{expected}");
            }
            assert_eq!(lenient(&expected), Ok((secs, 0)), "{expected}");
            secs += 86_400 * 997 + 3_601;
        }
    }

    #[test]
    fn the_five_spellings() {
        let at = Timestamp::new(BASE, 123_456_000).unwrap();
        assert_eq!(at.to_offset_text(), "2026-12-22T10:00:00.123456+00:00");
        assert_eq!(at.to_z_text(), "2026-12-22T10:00:00.123456Z");
        assert_eq!(at.to_secs_z_text(), "2026-12-22T10:00:00Z");
        assert_eq!(at.to_millis_z_text(), "2026-12-22T10:00:00.123Z");
        assert_eq!(at.to_string(), "2026-12-22 10:00:00.123456 UTC");
        assert_eq!(format!("{at:?}"), "2026-12-22T10:00:00.123456Z");
        // Half a second is `.500`, and a cut before 1970 moves to the past.
        let half = Timestamp::new(BASE, 500_000_000).unwrap();
        assert_eq!(half.to_z_text(), "2026-12-22T10:00:00.500Z");
        let before = Timestamp::new(-1, 999_500_000).unwrap();
        assert_eq!(before.epoch_parts(), (-1, 999_500_000));
        assert_eq!(before.to_z_text(), "1969-12-31T23:59:59.999500Z");
        assert_eq!(before.to_millis_z_text(), "1969-12-31T23:59:59.999Z");
        assert_eq!(before.to_secs_z_text(), "1969-12-31T23:59:59Z");
        assert_eq!(
            serde_json::to_value(at).unwrap(),
            "2026-12-22T10:00:00.123456Z"
        );
    }

    #[test]
    fn both_grammars_keep_chronos_answers() {
        for (text, nanos) in [
            ("2026-12-22T10:00:00Z", 0),
            ("2026-12-22T10:00:00.5Z", 500_000_000),
            ("2026-12-22T10:00:00.1234567891Z", 123_456_789),
            ("2026-12-22T10:00:00+00:00", 0),
            ("2026-12-22T15:30:00+05:30", 0),
            ("2026-12-22t10:00:00z", 0),
            ("2026-12-22 10:00:00Z", 0),
            ("2026-12-22T10:00:00\u{2212}00:00", 0),
        ] {
            assert_eq!(strict(text), Ok((BASE, nanos)), "{text}");
            assert_eq!(lenient(text), Ok((BASE, nanos)), "{text}");
        }
        // What jiff's own parser takes and Lambo never did.
        for text in [
            "2026-12-22T10:00Z",
            "20261222T100000Z",
            "2026-12-22T10:00:00Z[UTC]",
            "2026-12-22T10:00:00,5Z",
            "2026-12-22T10:00:00+24:00",
            "2026-12-22T10:00:00+05",
            "2026-12-22T10:00:00+00:00:00",
            "2026-12-22T10:00:00",
            "2026-02-30T10:00:00Z",
            "2026-12-22T24:00:00Z",
            "10000-01-01T00:00:00Z",
            "",
        ] {
            assert!(matches!(strict(text), Err(ParseError::Syntax(_))), "{text}");
            assert!(
                matches!(lenient(text), Err(ParseError::Syntax(_))),
                "{text}"
            );
        }
        // What only the lenient grammar takes.
        for (text, secs) in [
            ("2026-12-22T10:00:00+0530", BASE - 19_800),
            (" 2026-12-22T10:00:00Z ", BASE),
            ("2026-12-22T10:00:00 Z", BASE),
            ("2026-12-22T1:00:00Z", BASE - 32_400),
            ("26-12-22T10:00:00Z", -61_315_970_400),
            ("2026-12-22 10:00:00 UTC", BASE),
            ("-0001-01-01T00:00:00Z", -62_198_755_200),
            ("-000001-01-01T00:00:00Z", -62_198_755_200),
        ] {
            assert!(strict(text).is_err(), "{text}");
            assert_eq!(lenient(text), Ok((secs, 0)), "{text}");
        }
        assert_eq!(
            strict("2026-12-22T10:00:00Z x"),
            Err(SyntaxError::TooLong.into())
        );
        assert_eq!(
            strict("2026-12-22T10:00:0"),
            Err(SyntaxError::TooShort.into())
        );
        assert_eq!(
            strict("2026-12-22T10:00:0xZ"),
            Err(SyntaxError::Invalid.into())
        );
        assert_eq!(
            strict("2026-13-22T10:00:00Z").unwrap_err().to_string(),
            "input is out of range"
        );
    }

    /// #362: second `:60` is read as `:59`, with its fraction.
    #[test]
    fn a_leap_second_is_read_as_second_59() {
        for read in [strict, lenient] {
            assert_eq!(read("2026-12-31T23:59:60Z"), Ok((1_798_761_599, 0)));
            assert_eq!(
                read("2026-12-31T23:59:60.25Z"),
                Ok((1_798_761_599, 250_000_000))
            );
            assert!(read("2026-12-31T23:59:61Z").is_err());
        }
    }

    /// #362: input past either end is refused and the error names the limit;
    /// stored text past it reads as that end.
    #[test]
    fn an_instant_outside_the_range_is_refused_as_input_and_clamped_as_stored() {
        let after = [
            "9999-12-30T22:00:01Z",
            "9999-12-31T23:59:59Z",
            "9999-12-31T23:59:59.999999999Z",
        ];
        for text in after {
            for read in [strict, lenient] {
                let err = read(text).unwrap_err();
                assert_eq!(err, ParseError::Range(OutOfRange::After), "{text}");
                assert_eq!(
                    err.to_string(),
                    "timestamp out of range: after the latest supported instant, \
                     9999-12-30T22:00:00.999999999Z"
                );
            }
            for grammar in [Grammar::Strict, Grammar::Lenient] {
                assert_eq!(Timestamp::read_stored(text, grammar), Ok(Timestamp::MAX));
            }
            let stored: Timestamp = serde_json::from_value(serde_json::json!(text)).unwrap();
            assert_eq!(stored, Timestamp::MAX);
        }
        assert_eq!(
            strict("9999-12-30T22:00:00.999999999Z"),
            Ok((253_402_207_200, 999_999_999))
        );
        for (text, end) in [
            ("+010000-01-01T00:00:00Z", OutOfRange::After),
            ("+262142-12-31T23:59:59Z", OutOfRange::After),
            ("-9999-01-01T00:00:00Z", OutOfRange::Before),
            ("-262143-01-01T00:00:00Z", OutOfRange::Before),
        ] {
            assert_eq!(lenient(text), Err(ParseError::Range(end)), "{text}");
            assert_eq!(
                Timestamp::read_stored(text, Grammar::Lenient),
                Ok(end.nearest())
            );
        }
        assert_eq!(
            lenient("-9999-01-01T00:00:00Z").unwrap_err().to_string(),
            "timestamp out of range: before the earliest supported instant, \
             -009999-01-02T01:59:59Z"
        );
        // The input reader for serde refuses what the stored one clamps.
        #[derive(serde::Deserialize)]
        struct Args {
            #[serde(default, deserialize_with = "input::option")]
            event_time: Option<Timestamp>,
        }
        let read = |v: serde_json::Value| serde_json::from_value::<Args>(v).map(|a| a.event_time);
        assert_eq!(read(serde_json::json!({})).unwrap(), None);
        assert_eq!(read(serde_json::json!({"event_time": null})).unwrap(), None);
        assert_eq!(
            read(serde_json::json!({"event_time": "2026-12-22T10:00:00Z"})).unwrap(),
            Some(Timestamp::from_second(BASE).unwrap())
        );
        let err = read(serde_json::json!({"event_time": "9999-12-31T23:59:59Z"})).unwrap_err();
        assert!(
            err.to_string()
                .contains("after the latest supported instant"),
            "{err}"
        );
        assert!(read(serde_json::json!({"event_time": 5})).is_err());
    }

    #[test]
    fn arithmetic_is_checked_at_both_ends() {
        let hour = SignedDuration::from_hours(1);
        assert_eq!(Timestamp::MAX.checked_add(hour), Err(OutOfRange::After));
        assert_eq!(Timestamp::MIN.checked_sub(hour), Err(OutOfRange::Before));
        assert_eq!(Timestamp::MAX.checked_sub(-hour), Err(OutOfRange::After));
        assert_eq!(Timestamp::MIN.checked_add(-hour), Err(OutOfRange::Before));
        assert_eq!(
            Timestamp::MAX.saturating_add(SignedDuration::MAX),
            Timestamp::MAX
        );
        assert_eq!(
            Timestamp::MIN.saturating_sub(SignedDuration::MAX),
            Timestamp::MIN
        );
        assert_eq!(
            Timestamp::UNIX_EPOCH.checked_sub(SignedDuration::MAX),
            Err(OutOfRange::Before)
        );
        // Every difference fits.
        let span = Timestamp::MAX.duration_since(Timestamp::MIN);
        assert_eq!(Timestamp::MIN.checked_add(span), Ok(Timestamp::MAX));
        assert_eq!(days(2), SignedDuration::from_hours(48));
        assert_eq!(
            Timestamp::from_ymd_hms(2026, 12, 22, 10, 0, 0)
                .unwrap()
                .as_second(),
            BASE
        );
        assert_eq!(Timestamp::from_ymd_hms(2026, 2, 30, 0, 0, 0), None);
        assert_eq!(Timestamp::from_ymd_hms(9999, 12, 31, 23, 59, 59), None);
    }
}
