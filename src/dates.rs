//! Days and moments, on `jiff`: the few shapes FinStats reads and writes them in, in one place. A moment is unix seconds
//! everywhere else, a day `YYYY-MM-DD` as SQLite's `date()` writes it.

pub use jiff::civil::Date;
use jiff::{Timestamp, ToSpan, tz::TimeZone};

/// 1970-01-01, the day a day number counts from.
pub const EPOCH: Date = jiff::civil::date(1970, 1, 1);

/// `YYYY-MM-DD` as a day.
pub fn day(s: &str) -> Option<Date> {
    Date::strptime("%Y-%m-%d", s).ok()
}

/// A day as `YYYY-MM`.
pub fn month_key(d: Date) -> String {
    d.strftime("%Y-%m").to_string()
}

/// The Monday of a day's week.
pub fn monday(d: Date) -> Date {
    d - i64::from(d.weekday().to_monday_zero_offset()).days()
}

/// Whole days from `a` to `b`.
pub fn days_between(a: Date, b: Date) -> i64 {
    a.duration_until(b).as_secs() / 86_400
}

/// `2026-12-14T08:00:00Z`.
pub fn iso(ts: i64) -> Option<String> {
    Timestamp::from_second(ts).ok().map(|t| t.to_string())
}

/// A moment in UTC, in `format`'s words.
pub fn utc(ts: i64, format: &str) -> Option<String> {
    Timestamp::from_second(ts).ok().map(|t| t.strftime(format).to_string())
}

/// A moment in `tz`, in `format`'s words.
pub fn said(ts: i64, tz: &TimeZone, format: &str) -> Option<String> {
    Some(Timestamp::from_second(ts).ok()?.to_zoned_datetime(tz.clone()).strftime(format).to_string())
}

/// Today, in UTC.
pub fn today_utc() -> Date {
    TimeZone::UTC.to_datetime(Timestamp::now()).date()
}

/// FinStats' own zone: the process's `TZ`, else the system's.
pub fn zone() -> TimeZone {
    TimeZone::system()
}

/// The local day a moment falls in.
pub fn local_date(ts: i64, tz: &TimeZone) -> Option<Date> {
    Some(tz.to_datetime(Timestamp::from_second(ts).ok()?).date())
}

/// `min` minutes into a local day as a moment. A time the clocks skip in spring is taken an hour later, and one they pass
/// twice in autumn the first time.
pub fn local_moment(date: Date, min: i64, tz: &TimeZone) -> Option<i64> {
    let first = |at: jiff::civil::DateTime| {
        let found = tz.to_ambiguous_timestamp(at);
        (!matches!(found.offset(), jiff::tz::AmbiguousOffset::Gap { .. })).then(|| found.earlier().ok()).flatten()
    };
    let at = date.to_datetime(jiff::civil::Time::midnight()).checked_add(min.minutes()).ok().filter(|_| (0..1440).contains(&min))?;
    first(at).or_else(|| first(at.checked_add(1.hour()).ok()?)).map(|t| t.as_second())
}

/// An ISO-8601 timestamp (as Jellyfin, Jellystat and the arr services write them) as unix seconds; one without an offset,
/// which Jellyfin sometimes sends, is UTC. .NET's `DateTime.MaxValue` (the last second of 9999) is a moment too.
pub fn parse_ts(s: &str) -> Option<i64> {
    // `jiff` also reads a zone in brackets and other shapes none of them write; a date and a time, or nothing.
    if s.contains('[') || !s.as_bytes().get(10).is_some_and(|b| matches!(b, b'T' | b't' | b' ')) {
        return None;
    }
    // Whole seconds are kept, so a fraction goes unread, however long it is.
    let s = match s.split_once('.') {
        Some((head, rest)) => format!("{head}{}", rest.trim_start_matches(|c: char| c.is_ascii_digit())),
        None => s.to_string(),
    };
    if let Ok(t) = s.parse::<Timestamp>() {
        return Some(t.as_second());
    }
    let at: jiff::civil::DateTime = s.trim_end_matches('Z').parse().ok()?;
    Some(days_between(EPOCH, at.date()) * 86_400 + i64::from(at.hour()) * 3600 + i64::from(at.minute()) * 60 + i64::from(at.second()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_read_as_their_senders_write_them() {
        for (s, want) in [
            ("2026-12-14T08:00:00Z", Some(1_797_235_200)),
            ("2026-12-14T08:00:00.1234567Z", Some(1_797_235_200)),
            ("2026-12-14T08:00:00.1234567", Some(1_797_235_200)),
            ("2026-12-14T09:00:00.1234567+01:00", Some(1_797_235_200)),
            ("2026-12-14 08:00:00Z", Some(1_797_235_200)),
            ("0001-01-01T00:00:00.0000000Z", Some(-62_135_596_800)),
            ("9999-12-31T23:59:59.9999999Z", Some(253_402_300_799)),
            ("2026-12-14T08:00:00.123456789012Z", Some(1_797_235_200)),
            ("2026-12-14", None),
            ("2026-13-14T08:00:00Z", None),
            ("2026-12-14T08:00:00+01:00[Europe/Oslo]", None),
            ("", None),
            ("yesterday", None),
        ] {
            assert_eq!(parse_ts(s), want, "{s}");
        }
    }

    #[test]
    fn a_minute_the_clocks_skip_is_an_hour_later_and_one_they_pass_twice_the_first() {
        let oslo = TimeZone::get("Europe/Oslo").unwrap();
        let at = |d: &str, min| local_moment(day(d).unwrap(), min, &oslo).and_then(iso).unwrap();
        assert_eq!(at("2026-03-29", 150), "2026-03-29T01:30:00Z", "02:30 is 03:30 that night");
        assert_eq!(at("2026-10-25", 150), "2026-10-25T00:30:00Z", "02:30 the first time, still summer time");
        assert_eq!(at("2026-12-14", 0), "2026-12-13T23:00:00Z");
        assert_eq!(local_moment(day("2026-12-14").unwrap(), 1440, &oslo), None, "a day has 1440 minutes");
        assert_eq!(local_date(1_797_202_800, &oslo), day("2026-12-14"));
    }

    /// In Chile the clocks go forward at midnight, so one day a year has no 00:00: it begins at 01:00, which is where a
    /// daily job at midnight runs and where Capacity's local day starts.
    #[test]
    fn a_day_whose_midnight_is_skipped_begins_at_one() {
        let santiago = TimeZone::get("America/Santiago").unwrap();
        let at = |d: &str, min| local_moment(day(d).unwrap(), min, &santiago).unwrap();
        let start = at("2026-09-06", 0);
        assert_eq!(iso(start).as_deref(), Some("2026-09-06T04:00:00Z"));
        assert_eq!(said(start, &santiago, "%Y-%m-%d %H:%M").as_deref(), Some("2026-09-06 01:00"));
        assert_eq!(at("2026-09-06", 30), start + 1800, "00:30 is 01:30 that night");
        assert_eq!(at("2026-09-06", 60), start, "and 01:00 is itself");
        assert_eq!(local_date(start, &santiago), day("2026-09-06"));
        assert_eq!(local_date(start - 1, &santiago), day("2026-09-05"), "the second before is still the day before");
        assert_eq!(start - at("2026-09-05", 0), 24 * 3600);
        assert_eq!(at("2026-09-07", 0) - start, 23 * 3600, "that day has 23 hours");
        // In autumn 23:00 to midnight comes twice, and the day after still begins once.
        assert_eq!(at("2026-04-05", 0) - at("2026-04-04", 0), 25 * 3600);
        assert_eq!(at("2026-04-04", 23 * 60 + 30) + 90 * 60, at("2026-04-05", 0), "23:30 the first time");
    }

    #[test]
    fn weeks_begin_on_monday_and_days_are_counted_over_a_leap_day() {
        assert_eq!(monday(day("2026-12-14").unwrap()), day("2026-12-14").unwrap());
        assert_eq!(monday(day("2027-01-03").unwrap()), day("2026-12-28").unwrap());
        assert_eq!(days_between(day("2028-02-28").unwrap(), day("2028-03-01").unwrap()), 2);
        assert_eq!(month_key(day("2026-02-03").unwrap()), "2026-02");
        assert_eq!(iso(0).as_deref(), Some("1970-01-01T00:00:00Z"));
    }
}
