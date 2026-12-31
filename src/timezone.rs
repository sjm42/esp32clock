// SPDX-License-Identifier: MIT
//! Local time from POSIX TZ rules, such as `EET-2EEST,M3.5.0/3,M10.5.0/4` for Helsinki, and a table of zone names.
//!
//! The rule parser comes from hopaganda-relay. A rule cannot express one-off exceptions to a zone's yearly pattern.

#[path = "zones.rs"]
mod zones;

use zones::ZONES;

/// Longest accepted TZ string.
pub const MAX_LEN: usize = 64;

/// A parsed zone: standard time and, when the zone observes it, daylight saving time with its two transitions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Zone {
    /// Standard time offset east of UTC, in seconds.
    standard: i32,
    daylight: Option<Daylight>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Daylight {
    /// Daylight saving offset east of UTC, in seconds.
    offset: i32,
    start: Rule,
    end: Rule,
}

/// A transition: a day of the year and the local time of day, in seconds, at which it happens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Rule {
    day: Day,
    time: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Day {
    /// `Jn`: day 1–365, February 29 never counted.
    Julian(u16),
    /// `n`: day 0–365, February 29 counted in leap years.
    Zero(u16),
    /// `Mm.w.d`: weekday `d` (0 Sunday) of week `w` (1–5, 5 the last) of month `m`.
    Month { month: u8, week: u8, weekday: u8 },
}

impl Zone {
    pub const UTC: Self = Self {
        standard: 0,
        daylight: None,
    };

    /// The zone for a setting that `canonical` accepts.
    pub fn from_setting(text: &str) -> Option<Self> {
        Self::parse(find(text).map_or(text.trim(), |(_, rule)| rule))
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_LEN || !text.is_ascii() {
            return None;
        }
        let mut p = Parser(text.as_bytes());
        p.name()?;
        let standard = -p.offset()?;
        if p.0.is_empty() {
            return Some(Self {
                standard,
                daylight: None,
            });
        }
        p.name()?;
        let offset = if p.0.first().is_some_and(|&b| b != b',') {
            -p.offset()?
        } else {
            standard + 3600
        };
        // Without rules POSIX leaves the dates to the implementation; the US rules are the usual default.
        let (start, end) = if p.0.is_empty() {
            (
                Rule::parse(&mut Parser(b"M3.2.0"))?,
                Rule::parse(&mut Parser(b"M11.1.0"))?,
            )
        } else {
            p.expect(b',')?;
            let start = Rule::parse(&mut p)?;
            p.expect(b',')?;
            let end = Rule::parse(&mut p)?;
            (start, end)
        };
        p.0.is_empty().then_some(Self {
            standard,
            daylight: Some(Daylight { offset, start, end }),
        })
    }

    /// The offset east of UTC in seconds at `utc` seconds since the Unix epoch.
    pub fn offset_s(&self, utc: i64) -> i32 {
        let Some(daylight) = self.daylight else {
            return self.standard;
        };
        let year = civil(utc + i64::from(self.standard)).0;
        // Transitions are given in the local time in force just before them.
        let start = daylight.start.utc(year, self.standard);
        let end = daylight.end.utc(year, daylight.offset);
        let summer = if start <= end {
            (start..end).contains(&utc)
        } else {
            // Southern hemisphere: daylight saving spans the turn of the year.
            !(end..start).contains(&utc)
        };
        if summer { daylight.offset } else { self.standard }
    }
}

/// How to store a zone that a user entered: its name in the table, or a POSIX rule as it is.
pub fn canonical(text: &str) -> Option<&str> {
    let text = text.trim();
    find(text)
        .map(|(name, _)| *name)
        .or_else(|| Zone::parse(text).map(|_| text))
}

/// Case does not matter, and a city alone, such as `tallinn` or `sao paulo`, names the first zone that ends with it.
fn find(text: &str) -> Option<&'static (&'static str, &'static str)> {
    let text = text.trim();
    let same = |a: &str| {
        a.len() == text.len()
            && a.bytes()
                .zip(text.bytes())
                .all(|(a, b)| a.eq_ignore_ascii_case(&b) || (a == b'_' && b == b' '))
    };
    ZONES.iter().find(|(name, _)| same(name)).or_else(|| {
        ZONES
            .iter()
            .find(|(name, _)| same(name.rsplit('/').next().unwrap_or(name)))
    })
}

impl Rule {
    fn parse(p: &mut Parser<'_>) -> Option<Self> {
        let day = match p.0.first()? {
            b'J' => {
                p.0 = &p.0[1..];
                Day::Julian(u16::try_from(p.number()?).ok().filter(|n| (1..=365).contains(n))?)
            }
            b'M' => {
                p.0 = &p.0[1..];
                let month = p.number()?;
                p.expect(b'.')?;
                let week = p.number()?;
                p.expect(b'.')?;
                let weekday = p.number()?;
                if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
                    return None;
                }
                Day::Month {
                    month: month as u8,
                    week: week as u8,
                    weekday: weekday as u8,
                }
            }
            _ => Day::Zero(u16::try_from(p.number()?).ok().filter(|n| *n <= 365)?),
        };
        let time = if p.0.first() == Some(&b'/') {
            p.0 = &p.0[1..];
            // Extended POSIX allows −167 to +167 hours, for transitions defined past midnight.
            p.offset().filter(|t| t.abs() <= 167 * 3600)?
        } else {
            2 * 3600
        };
        Some(Self { day, time })
    }

    /// The UTC second of this transition in `year`, for local time `offset` seconds east of UTC.
    fn utc(&self, year: i64, offset: i32) -> i64 {
        let leap = is_leap(year);
        let jan1 = days_from_civil(year, 1, 1);
        let day = match self.day {
            Day::Julian(n) => {
                let n = i64::from(n) - 1;
                jan1 + n + i64::from(leap && n >= 59)
            }
            Day::Zero(n) => jan1 + i64::from(n),
            Day::Month { month, week, weekday } => {
                let first = days_from_civil(year, month.into(), 1);
                // 1970-01-01 was a Thursday, weekday 4.
                let first_weekday = (first + 4).rem_euclid(7);
                let mut day = first + (i64::from(weekday) - first_weekday).rem_euclid(7) + 7 * (i64::from(week) - 1);
                let next = if month == 12 {
                    days_from_civil(year + 1, 1, 1)
                } else {
                    days_from_civil(year, i64::from(month) + 1, 1)
                };
                while day >= next {
                    day -= 7;
                }
                day
            }
        };
        day * 86_400 + i64::from(self.time) - i64::from(offset)
    }
}

struct Parser<'a>(&'a [u8]);

impl Parser<'_> {
    /// A zone abbreviation: three or more letters, or anything but `>` between `<` and `>`, as in `<+0530>`.
    fn name(&mut self) -> Option<()> {
        let length = if self.0.first() == Some(&b'<') {
            let close = self.0.iter().position(|&b| b == b'>')?;
            self.0 = &self.0[close + 1..];
            close - 1
        } else {
            let letters = self.0.iter().take_while(|b| b.is_ascii_alphabetic()).count();
            self.0 = &self.0[letters..];
            letters
        };
        (length >= 3).then_some(())
    }

    /// `[+-]hh[:mm[:ss]]` in seconds, positive west of Greenwich as POSIX writes it.
    fn offset(&mut self) -> Option<i32> {
        let sign = match self.0.first() {
            Some(b'-') => -1,
            Some(b'+') => 1,
            _ => 0,
        };
        if sign != 0 {
            self.0 = &self.0[1..];
        }
        let mut seconds = self.number()?.checked_mul(3600)?;
        for scale in [60, 1] {
            if self.0.first() != Some(&b':') {
                break;
            }
            self.0 = &self.0[1..];
            let part = self.number()?;
            if part > 59 {
                return None;
            }
            seconds += part * scale;
        }
        Some(if sign < 0 { -seconds } else { seconds })
    }

    fn number(&mut self) -> Option<i32> {
        let digits = self.0.iter().take(4).take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        let (number, rest) = self.0.split_at(digits);
        self.0 = rest;
        std::str::from_utf8(number).ok()?.parse().ok()
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        (first == byte).then_some(())
    }
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil year, month and day of `seconds` since the Unix epoch.
fn civil(seconds: i64) -> (i64, i64, i64) {
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Seconds since the epoch for a UTC date and time.
    fn at(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
        days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60
    }

    // Expected transition instants are from the IANA time zone database (zdump), not from this code.

    #[test]
    fn helsinki_switches_at_the_eu_instants() {
        let zone = Zone::parse("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
        // 2026: summer time from 29 March 01:00 UTC to 25 October 01:00 UTC.
        assert_eq!(zone.offset_s(at(2026, 3, 29, 0, 59)), 7200);
        assert_eq!(zone.offset_s(at(2026, 3, 29, 1, 0)), 10800);
        assert_eq!(zone.offset_s(at(2026, 10, 25, 0, 59)), 10800);
        assert_eq!(zone.offset_s(at(2026, 10, 25, 1, 0)), 7200);
        assert_eq!(zone.offset_s(at(2026, 12, 19, 12, 0)), 7200);
    }

    #[test]
    fn new_york_uses_the_us_rules_and_the_default_offset() {
        let zone = Zone::parse("EST5EDT,M3.2.0,M11.1.0").unwrap();
        // 2026: daylight time from 8 March 07:00 UTC to 1 November 06:00 UTC.
        assert_eq!(zone.offset_s(at(2026, 3, 8, 6, 59)), -18000);
        assert_eq!(zone.offset_s(at(2026, 3, 8, 7, 0)), -14400);
        assert_eq!(zone.offset_s(at(2026, 11, 1, 5, 59)), -14400);
        assert_eq!(zone.offset_s(at(2026, 11, 1, 6, 0)), -18000);
        assert_eq!(Zone::parse("EST5EDT"), Some(zone));
    }

    #[test]
    fn sydney_summer_spans_the_new_year() {
        let zone = Zone::parse("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        // Daylight time ends 4 April 2026 16:00 UTC and starts 3 October 2026 16:00 UTC.
        assert_eq!(zone.offset_s(at(2026, 1, 15, 0, 0)), 39600);
        assert_eq!(zone.offset_s(at(2026, 4, 4, 15, 59)), 39600);
        assert_eq!(zone.offset_s(at(2026, 4, 4, 16, 0)), 36000);
        assert_eq!(zone.offset_s(at(2026, 10, 3, 15, 59)), 36000);
        assert_eq!(zone.offset_s(at(2026, 10, 3, 16, 0)), 39600);
    }

    #[test]
    fn fixed_zones_and_minutes() {
        assert_eq!(Zone::parse("UTC0").unwrap().offset_s(0), 0);
        assert_eq!(Zone::parse("IST-5:30").unwrap().offset_s(0), 19800);
        assert_eq!(Zone::parse("<-03>3").unwrap().offset_s(0), -10800);
        assert_eq!(Zone::parse("<+0545>-5:45").unwrap().offset_s(0), 20700);
    }

    #[test]
    fn malformed_zones_are_refused() {
        for text in [
            "",
            "EET",
            "E-2",
            "EET-2EEST,M3.5.0",
            "EET-2EEST,M13.5.0,M10.5.0",
            "EET-2EEST,M3.6.0,M10.5.0",
            "EET-2EEST,M3.5.7,M10.5.0",
            "EET-2EEST,J0,J100",
            "EET-2:60",
            "EET-2 ",
            "Europe/Helsinki",
        ] {
            assert_eq!(Zone::parse(text), None, "{text}");
        }
        assert_eq!(Zone::parse(&"A".repeat(MAX_LEN + 1)), None);
    }

    #[test]
    fn every_name_in_the_table_is_usable() {
        assert!(ZONES.len() > 400);
        for (name, rule) in ZONES {
            assert!(Zone::parse(rule).is_some(), "{name}: {rule}");
            assert_eq!(canonical(name), Some(*name));
            assert_eq!(Zone::from_setting(name), Zone::parse(rule), "{name}");
        }
    }

    #[test]
    fn settings_from_firmware_2_still_work() {
        // Names outside Europe/ that chrono-tz offered with its Europe filter.
        for name in [
            "EET",
            "Eire",
            "Etc/GMT-2",
            "GB",
            "W-SU",
            "Arctic/Longyearbyen",
            "Zulu",
            "Europe/Kyiv",
        ] {
            assert_eq!(canonical(name), Some(name));
        }
        assert_eq!(Zone::from_setting("Etc/GMT-2").unwrap().offset_s(0), 7200);
        assert_eq!(Zone::from_setting("UTC"), Some(Zone::UTC));
    }

    #[test]
    fn entered_zones_are_stored_by_name() {
        assert_eq!(canonical(" europe/helsinki "), Some("Europe/Helsinki"));
        assert_eq!(canonical("sao paulo"), Some("America/Sao_Paulo"));
        assert_eq!(canonical("IST-5:30"), Some("IST-5:30"));
        assert_eq!(canonical("Atlantis"), None);
        assert_eq!(canonical(""), None);
    }

    #[test]
    fn civil_dates_round_trip() {
        for (y, m, d) in [(1970, 1, 1), (2000, 2, 29), (2026, 12, 19), (2100, 3, 1)] {
            assert_eq!(civil(days_from_civil(y, m, d) * 86_400), (y, m, d));
        }
    }
}
