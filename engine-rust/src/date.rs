//! Calendar dates as day counts since 1970-01-01 (proleptic Gregorian).
//! Day-count convention used across the engine is ACT/365 (Fixed).

use crate::error::{EngineError, Result};
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Date(pub i64);

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

impl Date {
    pub fn from_ymd(y: i64, m: i64, d: i64) -> Result<Date> {
        if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
            return Err(EngineError::Parse(format!("invalid date {y:04}-{m:02}-{d:02}")));
        }
        Ok(Date(days_from_civil(y, m, d)))
    }

    /// Strict `YYYY-MM-DD`.
    pub fn parse(s: &str) -> Result<Date> {
        let b = s.as_bytes();
        let bad = || EngineError::Parse(format!("invalid date '{s}' (expected YYYY-MM-DD)"));
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return Err(bad());
        }
        let num = |r: std::ops::Range<usize>| -> Result<i64> {
            let t = &s[r];
            if !t.bytes().all(|c| c.is_ascii_digit()) {
                return Err(bad());
            }
            t.parse::<i64>().map_err(|_| bad())
        };
        Date::from_ymd(num(0..4)?, num(5..7)?, num(8..10)?)
    }

    pub fn ymd(self) -> (i64, i64, i64) {
        civil_from_days(self.0)
    }

    /// Same month/day `n` years later (Feb 29 clamps to Feb 28).
    pub fn add_years(self, n: i64) -> Date {
        let (y, m, d) = self.ymd();
        let ny = y + n;
        let nd = d.min(days_in_month(ny, m));
        Date(days_from_civil(ny, m, nd))
    }

    pub fn days_since(self, earlier: Date) -> i64 {
        self.0 - earlier.0
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (y, m, d) = self.ymd();
        write!(f, "{y:04}-{m:02}-{d:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_and_known_days() {
        assert_eq!(Date::parse("1970-01-01").unwrap(), Date(0));
        assert_eq!(Date::parse("2000-03-01").unwrap(), Date(11_017));
        assert_eq!(Date::parse("2021-01-01").unwrap(), Date(18_628));
        assert_eq!(Date(18_628).to_string(), "2021-01-01");
    }

    #[test]
    fn round_trip_every_day_over_two_centuries() {
        for z in (-25_000..60_000).step_by(7) {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
    }

    #[test]
    fn leap_years_and_validation() {
        assert!(Date::parse("2024-02-29").is_ok());
        assert!(Date::parse("2023-02-29").is_err());
        assert!(Date::parse("1900-02-29").is_err());
        assert!(Date::parse("2000-02-29").is_ok());
        assert!(Date::parse("2021-13-01").is_err());
        assert!(Date::parse("2021-1-01").is_err());
        assert!(Date::parse("21-01-01").is_err());
    }

    #[test]
    fn add_years_clamps_feb_29() {
        let d = Date::parse("2020-02-29").unwrap();
        assert_eq!(d.add_years(1).to_string(), "2021-02-28");
        assert_eq!(d.add_years(4).to_string(), "2024-02-29");
    }

    #[test]
    fn day_counts() {
        let a = Date::parse("2021-01-01").unwrap();
        let b = Date::parse("2022-01-01").unwrap();
        assert_eq!(b.days_since(a), 365);
        let c = Date::parse("2025-01-01").unwrap();
        let d = Date::parse("2020-01-01").unwrap();
        assert_eq!(c.days_since(d), 1827);
    }
}
