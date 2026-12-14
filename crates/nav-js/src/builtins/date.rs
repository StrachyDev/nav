// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Date`, as V8 has it.
//!
//! A date is an internal object whose first element holds its time value:
//! milliseconds since 1970-01-01T00:00:00Z, an integer within ±8.64e15, or
//! NaN for an invalid date. The arithmetic follows V8's `MakeDay`,
//! `MakeTime`, `MakeDate` and `TimeClip` in the same floating-point order,
//! the year and month bounds of its `MakeDay` included, and its setters
//! read the time value and convert their arguments in the order V8 does,
//! which is not always the standard's.
//!
//! Local time depends on a [`TimeZone`], a setting of the run; the engine
//! has no time zone database, so the only zone is UTC, in which local time
//! is UTC time, as in Node.js run with `TZ=UTC`.
//!
//! `Date.parse` and the constructor read V8's ISO format exactly (its
//! extensions included: `+hhmm` offsets, any number of digits of
//! milliseconds, `24:00`), and the formats `toString`, `toUTCString` and
//! `toDateString` produce. Any other string falls, in V8, to a legacy parser
//! that accepts a great deal; rather than guess it, the engine refuses such a
//! string, except one without any digit, which no parser can read.
//!
//! The conversions of a date go through its methods (`toString` first by
//! default, as `Date.prototype[Symbol.toPrimitive]` asks): `heap` counts a
//! date among the objects whose conversion runs the script, and
//! `convert::to_primitive` turns the default hint into the string hint.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::convert::{self, Hint};
use super::{Args, Builtin, Global, Invoke, Member, range_error, type_error};
use crate::heap::{self, Internal, ObjectRef, PropertyKey};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// The time zone in which `Date` computes local time.
///
/// The engine has no time zone database: the only zone is UTC, in which
/// the local-time methods equal the UTC ones and `toString` ends with
/// `GMT+0000 (Coordinated Universal Time)`, as in V8 run with `TZ=UTC`.
/// Other zones will be other variants; no offset is ever guessed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TimeZone {
    /// Coordinated Universal Time.
    #[default]
    Utc,
}

impl TimeZone {
    /// Local time minus UTC time, in milliseconds, at UTC time `t`.
    fn offset(self, _t: f64) -> f64 {
        match self {
            Self::Utc => 0.0,
        }
    }

    /// Local time minus UTC time, in milliseconds, at local time `t`: what
    /// `UTC(t)` subtracts.
    fn offset_of_local(self, _t: f64) -> f64 {
        match self {
            Self::Utc => 0.0,
        }
    }

    /// The name V8 shows between parentheses in `toString`, at UTC time `t`.
    fn name(self, _t: f64) -> &'static str {
        match self {
            Self::Utc => "Coordinated Universal Time",
        }
    }
}

thread_local! {
    /// The time zone of the run of this thread: UTC unless the realm of
    /// the thread was given another.
    static ZONE: Cell<TimeZone> = const { Cell::new(TimeZone::Utc) };
}

/// Sets the time zone of the run of this thread.
pub(crate) fn set_time_zone(zone: TimeZone) {
    ZONE.with(|cell| cell.set(zone));
}

fn zone() -> TimeZone {
    ZONE.with(Cell::get)
}

const MS_PER_SECOND: f64 = 1_000.0;
const MS_PER_MINUTE: f64 = 60_000.0;
const MS_PER_HOUR: f64 = 3_600_000.0;
const MS_PER_DAY: f64 = 86_400_000.0;
/// The largest time value, in milliseconds either side of the epoch.
const MAX_TIME: f64 = 8.64e15;
/// V8's bound on a local time before its conversion to UTC
/// (`kMaxTimeBeforeUTCInMs`): a month past [`MAX_TIME`]. Beyond it a
/// local time is NaN; within it, `TimeClip` decides after the conversion.
const MAX_LOCAL_TIME: f64 = MAX_TIME + 30.0 * MS_PER_DAY;
/// The bounds V8's `MakeDay` puts on the year and the month, before
/// truncating them.
const MAX_YEAR: f64 = 1_000_000.0;
const MAX_MONTH: f64 = 10_000_000.0;

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The own names of `Date.prototype`, in V8's order.
pub(super) const PROTOTYPE_NAMES: &[&str] = &[
    "constructor",
    "toString",
    "toDateString",
    "toTimeString",
    "toISOString",
    "toUTCString",
    "toGMTString",
    "getDate",
    "setDate",
    "getDay",
    "getFullYear",
    "setFullYear",
    "getHours",
    "setHours",
    "getMilliseconds",
    "setMilliseconds",
    "getMinutes",
    "setMinutes",
    "getMonth",
    "setMonth",
    "getSeconds",
    "setSeconds",
    "getTime",
    "setTime",
    "getTimezoneOffset",
    "getUTCDate",
    "setUTCDate",
    "getUTCDay",
    "getUTCFullYear",
    "setUTCFullYear",
    "getUTCHours",
    "setUTCHours",
    "getUTCMilliseconds",
    "setUTCMilliseconds",
    "getUTCMinutes",
    "setUTCMinutes",
    "getUTCMonth",
    "setUTCMonth",
    "getUTCSeconds",
    "setUTCSeconds",
    "valueOf",
    "getYear",
    "setYear",
    "toJSON",
    "toLocaleString",
    "toLocaleDateString",
    "toLocaleTimeString",
];

/// The members of `Date.prototype` that depend on a locale, which the
/// engine does not have: reading one is refused.
pub(super) const UNPROVIDED: &[&str] =
    &["toLocaleString", "toLocaleDateString", "toLocaleTimeString"];

/// The members of `Date.prototype`.
pub(super) fn prototype_member(name: &str) -> Option<Member> {
    Some(Member::Function(match name {
        "toString" => Builtin::DateToString,
        "toDateString" => Builtin::DateToDateString,
        "toTimeString" => Builtin::DateToTimeString,
        "toISOString" => Builtin::DateToIsoString,
        // The same function object, named `toUTCString`.
        "toUTCString" | "toGMTString" => Builtin::DateToUtcString,
        "toJSON" => Builtin::DateToJson,
        "valueOf" => Builtin::DateValueOf,
        "getTime" => Builtin::DateGetTime,
        "setTime" => Builtin::DateSetTime,
        "getTimezoneOffset" => Builtin::DateGetTimezoneOffset,
        "getYear" => Builtin::DateGetYear,
        "setYear" => Builtin::DateSetYear,
        "getFullYear" => Builtin::DateGetFullYear,
        "getMonth" => Builtin::DateGetMonth,
        "getDate" => Builtin::DateGetDate,
        "getDay" => Builtin::DateGetDay,
        "getHours" => Builtin::DateGetHours,
        "getMinutes" => Builtin::DateGetMinutes,
        "getSeconds" => Builtin::DateGetSeconds,
        "getMilliseconds" => Builtin::DateGetMilliseconds,
        "getUTCFullYear" => Builtin::DateGetUtcFullYear,
        "getUTCMonth" => Builtin::DateGetUtcMonth,
        "getUTCDate" => Builtin::DateGetUtcDate,
        "getUTCDay" => Builtin::DateGetUtcDay,
        "getUTCHours" => Builtin::DateGetUtcHours,
        "getUTCMinutes" => Builtin::DateGetUtcMinutes,
        "getUTCSeconds" => Builtin::DateGetUtcSeconds,
        "getUTCMilliseconds" => Builtin::DateGetUtcMilliseconds,
        "setFullYear" => Builtin::DateSetFullYear,
        "setMonth" => Builtin::DateSetMonth,
        "setDate" => Builtin::DateSetDate,
        "setHours" => Builtin::DateSetHours,
        "setMinutes" => Builtin::DateSetMinutes,
        "setSeconds" => Builtin::DateSetSeconds,
        "setMilliseconds" => Builtin::DateSetMilliseconds,
        "setUTCFullYear" => Builtin::DateSetUtcFullYear,
        "setUTCMonth" => Builtin::DateSetUtcMonth,
        "setUTCDate" => Builtin::DateSetUtcDate,
        "setUTCHours" => Builtin::DateSetUtcHours,
        "setUTCMinutes" => Builtin::DateSetUtcMinutes,
        "setUTCSeconds" => Builtin::DateSetUtcSeconds,
        "setUTCMilliseconds" => Builtin::DateSetUtcMilliseconds,
        _ => return None,
    }))
}

/// The static members of `Date`.
pub(super) fn static_member(name: &str) -> Option<Member> {
    Some(Member::Function(match name {
        "now" => Builtin::DateNow,
        "parse" => Builtin::DateParse,
        "UTC" => Builtin::DateUtc,
        _ => return None,
    }))
}

// The arithmetic of time values.

/// V8's `DoubleToInteger`: `ToIntegerOrInfinity` of a number, without -0.
fn integer(x: f64) -> f64 {
    if x.is_nan() {
        return 0.0;
    }
    x.trunc() + 0.0
}

/// The number of days from 1970-01-01 to `year`-`month`-`day` (proleptic
/// Gregorian calendar, `month` from 1 to 12).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The year, month (1 to 12) and day of the month of a day number.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// V8's `MakeDay`: the day number of `date` (counted from 1) in `month`
/// (from 0, any integer) of `year`. The year and the month must lie
/// within V8's bounds before they are truncated.
fn make_day(year: f64, month: f64, date: f64) -> f64 {
    if !((-MAX_YEAR..=MAX_YEAR).contains(&year)
        && (-MAX_MONTH..=MAX_MONTH).contains(&month)
        && date.is_finite())
    {
        return f64::NAN;
    }
    // Both are within the bounds, so the truncation is exact.
    let year = year.trunc() as i64;
    let month = month.trunc() as i64;
    let first = days_from_civil(year + month.div_euclid(12), month.rem_euclid(12) + 1, 1);
    (first - 1) as f64 + integer(date)
}

/// V8's `MakeTime`, in the standard's order of operations.
fn make_time(hour: f64, minute: f64, second: f64, ms: f64) -> f64 {
    if !(hour.is_finite() && minute.is_finite() && second.is_finite() && ms.is_finite()) {
        return f64::NAN;
    }
    integer(hour) * MS_PER_HOUR
        + integer(minute) * MS_PER_MINUTE
        + integer(second) * MS_PER_SECOND
        + integer(ms)
}

/// V8's `MakeDate`.
fn make_date(day: f64, time: f64) -> f64 {
    if !(day.is_finite() && time.is_finite()) {
        return f64::NAN;
    }
    if time == 0.0 && day != 0.0 {
        return day * MS_PER_DAY;
    }
    time + day * MS_PER_DAY
}

/// `TimeClip`.
fn time_clip(time: f64) -> f64 {
    if (-MAX_TIME..=MAX_TIME).contains(&time) {
        integer(time)
    } else {
        f64::NAN
    }
}

/// `MakeFullYear`: a year from 0 to 99 is one of the 1900s.
fn make_full_year(year: f64) -> f64 {
    if year.is_nan() {
        return year;
    }
    let truncated = integer(year);
    if (0.0..=99.0).contains(&truncated) {
        1900.0 + truncated
    } else {
        year
    }
}

/// `LocalTime(t)`.
fn local_time(t: f64) -> f64 {
    t + zone().offset(t)
}

/// A local time made into a time value, as V8's `SetLocalDateValue` and
/// constructor do: NaN far outside the range, then `UTC` and `TimeClip`.
fn local_to_time_value(local: f64) -> f64 {
    if !(-MAX_LOCAL_TIME..=MAX_LOCAL_TIME).contains(&local) {
        return f64::NAN;
    }
    time_clip(local - zone().offset_of_local(local))
}

/// The fields of a finite time value.
struct Parts {
    year: i64,
    /// From 0.
    month: i64,
    /// From 1.
    date: i64,
    /// From 0 for Sunday.
    weekday: i64,
    hour: i64,
    minute: i64,
    second: i64,
    ms: i64,
    /// Days since the epoch.
    day: i64,
    /// Milliseconds since midnight.
    within: i64,
}

impl Parts {
    fn of(t: f64) -> Self {
        // A finite time value, local or not, is an integer far below 2^63.
        let t = t as i64;
        let day = t.div_euclid(86_400_000);
        let within = t.rem_euclid(86_400_000);
        let (year, month, date) = civil_from_days(day);
        Self {
            year,
            month: month - 1,
            date,
            weekday: (day + 4).rem_euclid(7),
            hour: within / 3_600_000,
            minute: within / 60_000 % 60,
            second: within / 1_000 % 60,
            ms: within % 1_000,
            day,
            within,
        }
    }
}

// Formatting.

/// A year as C's `%04d`, or `%05d` when negative.
fn year_text(year: i64) -> String {
    if year < 0 {
        format!("{year:05}")
    } else {
        format!("{year:04}")
    }
}

/// `Thu Jan 01 1970`, of local time.
fn date_text(parts: &Parts) -> String {
    format!(
        "{} {} {:02} {}",
        WEEKDAYS[parts.weekday as usize],
        MONTHS[parts.month as usize],
        parts.date,
        year_text(parts.year)
    )
}

/// `00:00:00 GMT+0000 (Coordinated Universal Time)`, of local time
/// `parts` at UTC time `t`.
fn time_text(parts: &Parts, t: f64) -> String {
    let zone = zone();
    let offset = (zone.offset(t) / MS_PER_MINUTE) as i64;
    format!(
        "{:02}:{:02}:{:02} GMT{}{:02}{:02} ({})",
        parts.hour,
        parts.minute,
        parts.second,
        if offset < 0 { '-' } else { '+' },
        offset.abs() / 60,
        offset.abs() % 60,
        zone.name(t)
    )
}

/// `Date.prototype.toString` of a time value.
pub(super) fn to_string_text(t: f64) -> String {
    if t.is_nan() {
        return "Invalid Date".to_owned();
    }
    let parts = Parts::of(local_time(t));
    format!("{} {}", date_text(&parts), time_text(&parts, t))
}

/// `Date.prototype.toUTCString` of a time value.
fn utc_text(t: f64) -> String {
    if t.is_nan() {
        return "Invalid Date".to_owned();
    }
    let parts = Parts::of(t);
    format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} GMT",
        WEEKDAYS[parts.weekday as usize],
        parts.date,
        MONTHS[parts.month as usize],
        year_text(parts.year),
        parts.hour,
        parts.minute,
        parts.second
    )
}

/// `Date.prototype.toISOString` of a finite time value.
pub(super) fn iso_text(t: f64) -> String {
    let parts = Parts::of(t);
    let year = if (0..=9999).contains(&parts.year) {
        format!("{:04}", parts.year)
    } else if parts.year < 0 {
        format!("-{:06}", -parts.year)
    } else {
        format!("+{:06}", parts.year)
    };
    format!(
        "{year}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        parts.month + 1,
        parts.date,
        parts.hour,
        parts.minute,
        parts.second,
        parts.ms
    )
}

// The clock.

/// The system's clock, in whole milliseconds since the epoch.
pub(crate) fn system_time() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_millis() as f64,
        Err(before) => -(before.duration().as_secs_f64() * MS_PER_SECOND).ceil(),
    }
}

/// The current time value: in a realm, the time the realm started plus its
/// virtual clock, so that dates and timers agree; elsewhere, the system's.
fn now() -> f64 {
    time_clip(
        crate::realm::wall_clock()
            .unwrap_or_else(system_time)
            .floor(),
    )
}

// Parsing.

/// A token of V8's `DateStringTokenizer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    /// A run of ASCII digits: the value of its first nine significant
    /// digits, and its length, leading zeros included.
    Number {
        value: i64,
        length: usize,
    },
    /// `:`, `-`, `+`, `.` or `)`.
    Symbol(char),
    /// A run of characters from `A` up that are not white space: its first
    /// three characters with the ASCII lower-case bit set, and its length.
    Word {
        prefix: [u32; 3],
        length: usize,
    },
    WhiteSpace,
    /// Anything else, a parenthesized text included.
    Unknown,
    End,
}

impl Token {
    fn is_number(self, length: usize) -> Option<i64> {
        match self {
            Self::Number {
                value,
                length: actual,
            } if actual == length => Some(value),
            _ => None,
        }
    }

    /// The keyword `T` (or `t`), alone.
    fn is_time_separator(self) -> bool {
        self == Self::Word {
            prefix: [u32::from('t'), 0, 0],
            length: 1,
        }
    }

    /// The keyword `Z` (or `z`), alone.
    fn is_z(self) -> bool {
        self == Self::Word {
            prefix: [u32::from('z'), 0, 0],
            length: 1,
        }
    }

    fn sign(self) -> Option<i64> {
        match self {
            Self::Symbol('+') => Some(1),
            Self::Symbol('-') => Some(-1),
            _ => None,
        }
    }
}

/// The tokens of `text`, as V8 scans them, ending with [`Token::End`].
fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        let start = at;
        if ch.is_ascii_digit() {
            while at < chars.len() && chars[at] == '0' {
                at += 1;
            }
            let mut value = 0;
            let mut significant = 0;
            while at < chars.len() && chars[at].is_ascii_digit() {
                if significant < 9 {
                    value = value * 10 + i64::from(chars[at] as u8 - b'0');
                }
                significant += 1;
                at += 1;
            }
            tokens.push(Token::Number {
                value,
                length: at - start,
            });
        } else if matches!(ch, ':' | '-' | '+' | '.' | ')') {
            at += 1;
            tokens.push(Token::Symbol(ch));
        } else if ch >= 'A' && !crate::number::is_js_whitespace(ch) {
            let mut prefix = [0; 3];
            while at < chars.len()
                && chars[at] >= 'A'
                && !crate::number::is_js_whitespace(chars[at])
            {
                if at - start < 3 {
                    prefix[at - start] = u32::from(chars[at]) | 0x20;
                }
                at += 1;
            }
            tokens.push(Token::Word {
                prefix,
                length: at - start,
            });
        } else if crate::number::is_js_whitespace(ch) {
            while at < chars.len() && crate::number::is_js_whitespace(chars[at]) {
                at += 1;
            }
            tokens.push(Token::WhiteSpace);
        } else if ch == '(' {
            let mut balance = 0;
            loop {
                match chars[at] {
                    ')' => balance -= 1,
                    '(' => balance += 1,
                    _ => {}
                }
                at += 1;
                if balance <= 0 || at >= chars.len() || chars[at] == '\0' {
                    break;
                }
            }
            tokens.push(Token::Unknown);
        } else {
            at += 1;
            tokens.push(Token::Unknown);
        }
    }
    tokens.push(Token::End);
    tokens
}

/// What V8's `ParseES5DateTime` makes of a string.
enum Iso {
    /// It read the whole string: the time value.
    Parsed(f64),
    /// It rejected the string: `Date.parse` gives NaN.
    Invalid,
    /// It stopped early: V8 goes on with its legacy parser.
    Legacy,
}

/// V8's `ReadMilliseconds`: the first three digits of a fraction, from the
/// value and the length of its numeral.
fn read_milliseconds(value: i64, length: usize) -> i64 {
    match length {
        1 => value * 100,
        2 => value * 10,
        3 => value,
        _ => value / 10_i64.pow(length.min(9) as u32 - 3),
    }
}

/// The ISO format, as V8's `ParseES5DateTime` reads it.
fn parse_iso(tokens: &[Token]) -> Iso {
    let token = |at: usize| tokens.get(at).copied().unwrap_or(Token::End);
    let mut at = 0;
    let year = if let Some(sign) = token(at).sign() {
        let Some(year) = token(at + 1).is_number(6) else {
            return Iso::Legacy;
        };
        if sign < 0 && year == 0 {
            return Iso::Legacy;
        }
        at += 2;
        sign * year
    } else if let Some(year) = token(at).is_number(4) {
        at += 1;
        year
    } else {
        return Iso::Legacy;
    };
    let (mut month, mut day) = (1, 1);
    if token(at) == Token::Symbol('-') {
        match token(at + 1).is_number(2) {
            Some(value) if (1..=12).contains(&value) => month = value,
            _ => return Iso::Legacy,
        }
        at += 2;
        if token(at) == Token::Symbol('-') {
            match token(at + 1).is_number(2) {
                Some(value) if (1..=31).contains(&value) => day = value,
                _ => return Iso::Legacy,
            }
            at += 2;
        }
    }
    let mut time = [0; 4];
    let mut offset = None;
    if !token(at).is_time_separator() {
        if token(at) != Token::End {
            return Iso::Legacy;
        }
        // A date alone is UTC.
        offset = Some(0);
    } else {
        at += 1;
        let Some(hour) = token(at)
            .is_number(2)
            .filter(|hour| (0..=24).contains(hour))
        else {
            return Iso::Invalid;
        };
        let is_24 = hour == 24;
        time[0] = hour;
        if token(at + 1) != Token::Symbol(':') {
            return Iso::Invalid;
        }
        at += 2;
        let field = |token: Token, max: i64| {
            token
                .is_number(2)
                .filter(|value| (0..=max).contains(value) && !(is_24 && *value > 0))
        };
        let Some(minute) = field(token(at), 59) else {
            return Iso::Invalid;
        };
        time[1] = minute;
        at += 1;
        if token(at) == Token::Symbol(':') {
            let Some(second) = field(token(at + 1), 59) else {
                return Iso::Invalid;
            };
            time[2] = second;
            at += 2;
            if token(at) == Token::Symbol('.') {
                match token(at + 1) {
                    Token::Number { value, length } if !(is_24 && value > 0) => {
                        time[3] = read_milliseconds(value, length);
                    }
                    _ => return Iso::Invalid,
                }
                at += 2;
            }
        }
        if token(at).is_z() {
            offset = Some(0);
            at += 1;
        } else if let Some(sign) = token(at).sign() {
            at += 1;
            let (hour, minute) = if let Some(both) = token(at).is_number(4) {
                at += 1;
                (both / 100, both % 100)
            } else {
                let Some(hour) = token(at).is_number(2) else {
                    return Iso::Invalid;
                };
                if token(at + 1) != Token::Symbol(':') {
                    return Iso::Invalid;
                }
                let Some(minute) = token(at + 2).is_number(2) else {
                    return Iso::Invalid;
                };
                at += 3;
                (hour, minute)
            };
            if !((0..=23).contains(&hour) && (0..=59).contains(&minute)) {
                return Iso::Invalid;
            }
            offset = Some(sign * (hour * 3_600 + minute * 60));
        }
        if token(at) != Token::End {
            return Iso::Invalid;
        }
    }
    Iso::Parsed(finish(year, month - 1, day, time, offset))
}

/// The time value of parsed fields, as V8's `ParseDateTimeString` makes
/// it: an offset in seconds, or local time without one.
fn finish(year: i64, month: i64, day: i64, time: [i64; 4], offset: Option<i64>) -> f64 {
    let date = make_date(
        make_day(year as f64, month as f64, day as f64),
        make_time(
            time[0] as f64,
            time[1] as f64,
            time[2] as f64,
            time[3] as f64,
        ),
    );
    match offset {
        None => local_to_time_value(date),
        Some(offset) => {
            let date = date - offset as f64 * MS_PER_SECOND;
            if (-MAX_TIME..=MAX_TIME).contains(&date) {
                time_clip(date)
            } else {
                f64::NAN
            }
        }
    }
}

/// A cursor over the formats `toString`, `toUTCString` and `toDateString`
/// produce.
struct Shape<'a> {
    rest: &'a str,
}

impl<'a> Shape<'a> {
    fn literal(&mut self, text: &str) -> Option<()> {
        self.rest = self.rest.strip_prefix(text)?;
        Some(())
    }

    fn name(&mut self, names: &[&str]) -> Option<usize> {
        let index = names.iter().position(|name| self.rest.starts_with(name))?;
        self.rest = &self.rest[3..];
        Some(index)
    }

    /// Exactly `count` ASCII digits.
    fn digits(&mut self, count: usize) -> Option<i64> {
        let digits = self.rest.get(..count)?;
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        self.rest = &self.rest[count..];
        digits.parse().ok()
    }

    /// A year as `%04d` writes it, at least four digits, or with a minus
    /// sign: `None` for the year, whose value is that of its first nine
    /// significant digits, as V8 reads a numeral.
    fn year(&mut self) -> Option<Option<i64>> {
        let negative = self.rest.starts_with('-');
        let digits = if negative { &self.rest[1..] } else { self.rest };
        let length = digits.bytes().take_while(u8::is_ascii_digit).count();
        if length < 4 {
            return None;
        }
        let numeral = &digits[..length];
        self.rest = &digits[length..];
        if negative {
            return Some(None);
        }
        let significant = numeral.trim_start_matches('0');
        let kept = &significant[..significant.len().min(9)];
        Some(Some(kept.parse().unwrap_or(0)))
    }

    fn end(&self) -> Option<()> {
        self.rest.is_empty().then_some(())
    }
}

/// What V8's legacy parser makes of a string in the shape of what
/// `toString`, `toUTCString` or `toDateString` produce; `None` for any
/// other string, and for the fields of those shapes that the engine does
/// not follow V8 through (a second from 60 up, a day out of 1 to 31).
fn parse_shapes(text: &str) -> Option<f64> {
    let mut shape = Shape { rest: text };
    shape.name(&WEEKDAYS)?;
    let utc = shape.rest.starts_with(',');
    let (date, month, year) = if utc {
        shape.literal(", ")?;
        let date = shape.digits(2)?;
        shape.literal(" ")?;
        let month = shape.name(&MONTHS)?;
        shape.literal(" ")?;
        (date, month, shape.year()?)
    } else {
        shape.literal(" ")?;
        let month = shape.name(&MONTHS)?;
        shape.literal(" ")?;
        let date = shape.digits(2)?;
        shape.literal(" ")?;
        (date, month, shape.year()?)
    };
    if !(1..=31).contains(&date) {
        return None;
    }
    let mut time = [0; 4];
    let offset = if !utc && shape.end().is_some() {
        // `toDateString`: local midnight.
        None
    } else {
        shape.literal(" ")?;
        time[0] = shape.digits(2)?;
        shape.literal(":")?;
        time[1] = shape.digits(2)?;
        shape.literal(":")?;
        time[2] = shape.digits(2)?;
        shape.literal(" GMT")?;
        if time[2] > 59 {
            return None;
        }
        if utc {
            shape.end()?;
            Some(0)
        } else {
            let sign = if shape.literal("+").is_some() {
                1
            } else {
                shape.literal("-")?;
                -1
            };
            let both = shape.digits(4)?;
            // The name of the zone, which V8 skips.
            if shape.literal(" (").is_some() {
                let close = shape.rest.find(')')?;
                if shape.rest[..close].contains('(') || close + 1 != shape.rest.len() {
                    return None;
                }
            } else {
                shape.end()?;
            }
            Some(sign * (both / 100 * 3_600 + both % 100 * 60))
        }
    };
    // A minus sign after a number has been read fails the legacy parser.
    let Some(year) = year else {
        return Some(f64::NAN);
    };
    let year = match year {
        0..=49 => year + 2000,
        50..=99 => year + 1900,
        other => other,
    };
    let [hour, minute, second, _] = time;
    if hour > 24 || minute > 59 || (hour == 24 && (minute, second) != (0, 0)) {
        return Some(f64::NAN);
    }
    Some(finish(year, month as i64, date, time, offset))
}

/// `Date.parse` of a string: its time value, NaN where V8 gives NaN, and
/// a refusal for the strings only V8's legacy parser would read.
fn parse(text: &str) -> Result<f64, Error> {
    let tokens = tokenize(text);
    match parse_iso(&tokens) {
        Iso::Parsed(time) => return Ok(time),
        Iso::Invalid => return Ok(f64::NAN),
        Iso::Legacy => {}
    }
    // Every parser needs a number for the day: a string without digits,
    // but between parentheses, which V8 skips, gives NaN.
    if !tokens
        .iter()
        .any(|token| matches!(token, Token::Number { .. }))
    {
        return Ok(f64::NAN);
    }
    if let Some(time) = parse_shapes(text) {
        return Ok(time);
    }
    let shown: String = text.chars().take(40).collect();
    Err(Error::new(
        ErrorKind::Unsupported,
        format!(
            "parsing the date {shown:?} is not supported yet: only the ISO format and those of toString and toUTCString are read"
        ),
    ))
}

// Dates as objects.

/// `Date.prototype`.
fn prototype() -> Result<ObjectRef, Error> {
    match heap::global(Global::DatePrototype)? {
        JsValue::Object(object) => Ok(object),
        _ => Err(Error::new(
            ErrorKind::Internal,
            "Date.prototype is no object",
        )),
    }
}

/// A new date of time value `t`.
fn new_date(t: f64) -> Result<JsValue, Error> {
    let object = heap::new_internal_object(Internal::Date, &prototype()?)?;
    heap::set_internal_slot(&object, 0, JsValue::Number(t));
    Ok(JsValue::Object(object))
}

/// The time value of a date.
fn time_of(object: &ObjectRef) -> f64 {
    match heap::internal_slot(object, 0) {
        JsValue::Number(t) => t,
        _ => f64::NAN,
    }
}

/// The object and time value of a date, `None` for any other value.
pub(super) fn date_value(value: &JsValue) -> Option<(ObjectRef, f64)> {
    let JsValue::Object(object) = value else {
        return None;
    };
    (heap::internal_kind(object) == Some(Internal::Date)).then(|| (object.clone(), time_of(object)))
}

/// Whether `value` is, or inherits from, `Date.prototype`, which has
/// `Symbol.toPrimitive`: the default hint is then the string hint.
pub(super) fn has_to_primitive(value: &JsValue) -> bool {
    let mut current = value.clone();
    for _ in 0..10_000 {
        let (JsValue::Object(object) | JsValue::Function(object)) = &current else {
            return false;
        };
        if heap::namespace_of(object) == Some(Global::DatePrototype) {
            return true;
        }
        current = match heap::prototype_of(&current) {
            Ok(next) => next,
            Err(_) => return false,
        };
    }
    false
}

/// What `console.log` shows of a date before its own properties: its ISO
/// string or `Invalid Date`, after its constructor when that is not
/// `Date`; `None` when the constructor is `Object`, which `util.inspect`
/// shows as a plain object.
pub(super) fn inspect_base(object: &ObjectRef) -> Result<Option<String>, Error> {
    let t = time_of(object);
    let text = if t.is_nan() {
        "Invalid Date".to_owned()
    } else {
        iso_text(t)
    };
    Ok(match heap::constructor_name(object)?.as_deref() {
        Some("Object") => None,
        Some("Date") => Some(text),
        Some(name) => Some(format!("{name} {text}")),
        None => Some(format!("[Date: null prototype] {text}")),
    })
}

/// The `TypeError` of the methods V8 writes in C++ for a receiver that is
/// not a date.
fn incompatible(builtin: Builtin, value: &JsValue) -> Result<Error, Error> {
    Ok(type_error(format!(
        "Method Date.prototype.{} called on incompatible receiver {}",
        builtin.name(),
        super::receiver_text(value)?
    )))
}

/// The `TypeError` of the getters, which V8 writes in its own code
/// generator.
fn not_a_date() -> Error {
    type_error("this is not a Date object.")
}

/// A field of a date.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Year,
    Month,
    Date,
    Day,
    Hours,
    Minutes,
    Seconds,
    Milliseconds,
}

/// What a method of `Date.prototype` does: read a field of local time or
/// of UTC time, or set fields from one on.
enum Method {
    Get(bool, Field),
    Set(bool, Field),
}

fn method(builtin: Builtin) -> Option<Method> {
    use Field::*;
    Some(match builtin {
        Builtin::DateGetFullYear => Method::Get(true, Year),
        Builtin::DateGetMonth => Method::Get(true, Month),
        Builtin::DateGetDate => Method::Get(true, Date),
        Builtin::DateGetDay => Method::Get(true, Day),
        Builtin::DateGetHours => Method::Get(true, Hours),
        Builtin::DateGetMinutes => Method::Get(true, Minutes),
        Builtin::DateGetSeconds => Method::Get(true, Seconds),
        Builtin::DateGetMilliseconds => Method::Get(true, Milliseconds),
        Builtin::DateGetUtcFullYear => Method::Get(false, Year),
        Builtin::DateGetUtcMonth => Method::Get(false, Month),
        Builtin::DateGetUtcDate => Method::Get(false, Date),
        Builtin::DateGetUtcDay => Method::Get(false, Day),
        Builtin::DateGetUtcHours => Method::Get(false, Hours),
        Builtin::DateGetUtcMinutes => Method::Get(false, Minutes),
        Builtin::DateGetUtcSeconds => Method::Get(false, Seconds),
        Builtin::DateGetUtcMilliseconds => Method::Get(false, Milliseconds),
        Builtin::DateSetFullYear => Method::Set(true, Year),
        Builtin::DateSetMonth => Method::Set(true, Month),
        Builtin::DateSetDate => Method::Set(true, Date),
        Builtin::DateSetHours => Method::Set(true, Hours),
        Builtin::DateSetMinutes => Method::Set(true, Minutes),
        Builtin::DateSetSeconds => Method::Set(true, Seconds),
        Builtin::DateSetMilliseconds => Method::Set(true, Milliseconds),
        Builtin::DateSetUtcFullYear => Method::Set(false, Year),
        Builtin::DateSetUtcMonth => Method::Set(false, Month),
        Builtin::DateSetUtcDate => Method::Set(false, Date),
        Builtin::DateSetUtcHours => Method::Set(false, Hours),
        Builtin::DateSetUtcMinutes => Method::Set(false, Minutes),
        Builtin::DateSetUtcSeconds => Method::Set(false, Seconds),
        Builtin::DateSetUtcMilliseconds => Method::Set(false, Milliseconds),
        _ => return None,
    })
}

/// A field of a finite time value.
fn field(t: f64, field: Field) -> f64 {
    let parts = Parts::of(t);
    (match field {
        Field::Year => parts.year,
        Field::Month => parts.month,
        Field::Date => parts.date,
        Field::Day => parts.weekday,
        Field::Hours => parts.hour,
        Field::Minutes => parts.minute,
        Field::Seconds => parts.second,
        Field::Milliseconds => parts.ms,
    }) as f64
}

/// A setter: its first argument converted, then the time value read, then
/// its other arguments converted (all of them before the read for
/// `setUTCHours`), as V8 does; every argument present is converted, even
/// for an invalid date.
fn set_fields(
    cx: &mut Args<'_>,
    builtin: Builtin,
    local: bool,
    first: Field,
) -> Result<JsValue, Error> {
    let this = cx.this.clone();
    let Some((object, _)) = date_value(&this) else {
        return Err(incompatible(builtin, &this)?);
    };
    let count = (builtin.length() as usize).min(cx.args.len()).max(1);
    let mut values = Vec::with_capacity(count);
    let first_argument = cx.arg(0);
    values.push(convert::to_number(cx.invoke, &first_argument)?);
    let late = builtin == Builtin::DateSetUtcHours;
    let mut t = time_of(&object);
    for index in 1..count {
        let argument = cx.args[index].clone();
        values.push(convert::to_number(cx.invoke, &argument)?);
    }
    if late {
        t = time_of(&object);
    }
    let t = if t.is_nan() {
        if first != Field::Year {
            heap::set_internal_slot(&object, 0, JsValue::Number(f64::NAN));
            return Ok(JsValue::Number(f64::NAN));
        }
        0.0
    } else if local {
        local_time(t)
    } else {
        t
    };
    let parts = Parts::of(t);
    let day = parts.day as f64;
    let within = parts.within as f64;
    let given = |index: usize, default: i64| values.get(index).copied().unwrap_or(default as f64);
    let new = match first {
        Field::Milliseconds => make_date(
            day,
            make_time(
                parts.hour as f64,
                parts.minute as f64,
                parts.second as f64,
                values[0],
            ),
        ),
        Field::Seconds => make_date(
            day,
            make_time(
                parts.hour as f64,
                parts.minute as f64,
                values[0],
                given(1, parts.ms),
            ),
        ),
        Field::Minutes => make_date(
            day,
            make_time(
                parts.hour as f64,
                values[0],
                given(1, parts.second),
                given(2, parts.ms),
            ),
        ),
        Field::Hours => make_date(
            day,
            make_time(
                values[0],
                given(1, parts.minute),
                given(2, parts.second),
                given(3, parts.ms),
            ),
        ),
        Field::Date => make_date(
            make_day(parts.year as f64, parts.month as f64, values[0]),
            within,
        ),
        Field::Month => make_date(
            make_day(parts.year as f64, values[0], given(1, parts.date)),
            within,
        ),
        Field::Year => make_date(
            make_day(values[0], given(1, parts.month), given(2, parts.date)),
            within,
        ),
        Field::Day => f64::NAN,
    };
    let u = if local {
        local_to_time_value(new)
    } else {
        time_clip(new)
    };
    heap::set_internal_slot(&object, 0, JsValue::Number(u));
    Ok(JsValue::Number(u))
}

/// The time value of the year, month, date… arguments of `new Date` or
/// `Date.UTC`, already converted to numbers: local time or UTC time.
fn from_fields(numbers: &[f64], local: bool) -> f64 {
    let given = |index: usize, default: f64| numbers.get(index).copied().unwrap_or(default);
    let year = make_full_year(given(0, f64::NAN));
    let date = make_date(
        make_day(year, given(1, 0.0), given(2, 1.0)),
        make_time(given(3, 0.0), given(4, 0.0), given(5, 0.0), given(6, 0.0)),
    );
    if local {
        local_to_time_value(date)
    } else {
        time_clip(date)
    }
}

/// The first seven arguments, converted to numbers in order.
fn numbers(invoke: &mut dyn Invoke, args: &[JsValue]) -> Result<Vec<f64>, Error> {
    let mut numbers = Vec::with_capacity(args.len().min(7));
    for argument in args.iter().take(7) {
        numbers.push(convert::to_number(invoke, argument)?);
    }
    Ok(numbers)
}

/// `new Date(...)`.
pub(super) fn construct(invoke: &mut dyn Invoke, args: Vec<JsValue>) -> Result<JsValue, Error> {
    let t = match args.as_slice() {
        [] => now(),
        [value] => match date_value(value) {
            Some((_, t)) => t,
            None => {
                let primitive =
                    value::to_primitive(&convert::to_primitive(invoke, value, Hint::Default)?)?;
                match primitive {
                    JsValue::String(text) => parse(&text)?,
                    other => time_clip(value::to_number(&other)?),
                }
            }
        },
        _ => from_fields(&numbers(invoke, &args)?, true),
    };
    new_date(t)
}

/// `Date.prototype.toJSON`, which works on any object with a
/// `toISOString`.
fn to_json(cx: &mut Args<'_>) -> Result<JsValue, Error> {
    let this = cx.this.clone();
    if matches!(this, JsValue::Undefined | JsValue::Null) {
        return Err(type_error("Cannot convert undefined or null to object"));
    }
    let primitive = value::to_primitive(&convert::to_primitive(cx.invoke, &this, Hint::Number)?)?;
    if let JsValue::Number(number) = primitive
        && !number.is_finite()
    {
        return Ok(JsValue::Null);
    }
    let method = cx.get(&this, &PropertyKey::Name(Arc::from("toISOString")))?;
    cx.invoke.invoke(&method, this, Vec::new(), "toISOString")
}

/// Calls a built-in of this module.
pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    let this = cx.this.clone();
    let string = |text: String| Ok(JsValue::String(Arc::from(text)));
    match builtin {
        // Called as a function, `Date` ignores its arguments.
        Builtin::DateConstructor => string(to_string_text(now())),
        Builtin::DateNow => Ok(JsValue::Number(now())),
        Builtin::DateParse => {
            let argument = cx.arg(0);
            let text = convert::to_string(cx.invoke, &argument)?;
            Ok(JsValue::Number(parse(&text)?))
        }
        Builtin::DateUtc => {
            let args = std::mem::take(&mut cx.args);
            Ok(JsValue::Number(from_fields(
                &numbers(cx.invoke, &args)?,
                false,
            )))
        }
        Builtin::DateToJson => to_json(&mut cx),
        Builtin::DateValueOf | Builtin::DateGetTime => match date_value(&this) {
            Some((_, t)) => Ok(JsValue::Number(t)),
            None => Err(not_a_date()),
        },
        Builtin::DateGetTimezoneOffset => match date_value(&this) {
            Some((_, t)) => Ok(JsValue::Number((t - local_time(t)) / MS_PER_MINUTE)),
            None => Err(not_a_date()),
        },
        Builtin::DateSetTime => {
            let Some((object, _)) = date_value(&this) else {
                return Err(incompatible(builtin, &this)?);
            };
            let argument = cx.arg(0);
            let t = time_clip(convert::to_number(cx.invoke, &argument)?);
            heap::set_internal_slot(&object, 0, JsValue::Number(t));
            Ok(JsValue::Number(t))
        }
        Builtin::DateGetYear => match date_value(&this) {
            Some((_, t)) if t.is_nan() => Ok(JsValue::Number(t)),
            Some((_, t)) => Ok(JsValue::Number(field(local_time(t), Field::Year) - 1900.0)),
            None => Err(incompatible(builtin, &this)?),
        },
        Builtin::DateSetYear => {
            let Some((object, _)) = date_value(&this) else {
                return Err(incompatible(builtin, &this)?);
            };
            let argument = cx.arg(0);
            let year = make_full_year(convert::to_number(cx.invoke, &argument)?);
            let t = time_of(&object);
            let parts = Parts::of(if t.is_nan() { 0.0 } else { local_time(t) });
            let date = make_date(
                make_day(year, parts.month as f64, parts.date as f64),
                parts.within as f64,
            );
            let u = local_to_time_value(date);
            heap::set_internal_slot(&object, 0, JsValue::Number(u));
            Ok(JsValue::Number(u))
        }
        Builtin::DateToString
        | Builtin::DateToDateString
        | Builtin::DateToTimeString
        | Builtin::DateToUtcString
        | Builtin::DateToIsoString => {
            let Some((_, t)) = date_value(&this) else {
                return Err(incompatible(builtin, &this)?);
            };
            match builtin {
                Builtin::DateToString => string(to_string_text(t)),
                Builtin::DateToUtcString => string(utc_text(t)),
                Builtin::DateToIsoString if t.is_nan() => Err(range_error("Invalid time value")),
                Builtin::DateToIsoString => string(iso_text(t)),
                _ if t.is_nan() => string("Invalid Date".to_owned()),
                Builtin::DateToDateString => string(date_text(&Parts::of(local_time(t)))),
                _ => string(time_text(&Parts::of(local_time(t)), t)),
            }
        }
        other => match method(other) {
            Some(Method::Get(local, which)) => match date_value(&this) {
                Some((_, t)) if t.is_nan() => Ok(JsValue::Number(t)),
                Some((_, t)) => Ok(JsValue::Number(field(
                    if local { local_time(t) } else { t },
                    which,
                ))),
                None => Err(not_a_date()),
            },
            Some(Method::Set(local, first)) => set_fields(&mut cx, other, local, first),
            None => Err(Error::new(ErrorKind::Internal, "not a Date function")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_round_trip_over_the_whole_range() {
        for day in (-100_000_001..=100_000_001).step_by(9_973) {
            let (year, month, date) = civil_from_days(day);
            assert_eq!(days_from_civil(year, month, date), day);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    #[test]
    fn extreme_time_values_format_like_v8() {
        assert_eq!(iso_text(8.64e15), "+275760-09-13T00:00:00.000Z");
        assert_eq!(iso_text(-8.64e15), "-271821-04-20T00:00:00.000Z");
        assert_eq!(
            iso_text(-62_198_755_200_000.0),
            "-000001-01-01T00:00:00.000Z"
        );
        assert_eq!(utc_text(-8.64e15), "Tue, 20 Apr -271821 00:00:00 GMT");
    }
}
