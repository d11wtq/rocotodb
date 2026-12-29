// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Date values: a calendar day, held as a count of days (§3.1).
//!
//! A date is stored as the number of days since 1970-01-01, which is
//! Arrow's `Date32`. Counting days makes comparing and subtracting
//! dates plain integer work. Years, months and days are only for reading
//! and writing dates, and converting between the two is the one piece of
//! calendar arithmetic here:
//!
//! ```text
//!   days   -719162      -1           0           11016       20817
//!   date   0001-01-01   1969-12-31   1970-01-01  2000-02-29  2026-12-30
//! ```
//!
//! The calendar is the *proleptic* Gregorian one: today's leap-year
//! rules, used for every year, even before 1582 when they began. Years
//! are counted astronomically, as ISO 8601 does: the year before 1 is 0,
//! and before that -1. This is what Arrow, Postgres and most libraries
//! do.
//!
//! The conversion is Howard Hinnant's `days_from_civil` and
//! `civil_from_days`. The trick is to start each year on 1 March, so the
//! leap day, when there is one, is the year's last day and no month
//! after it moves. Then 400 years, an *era*, always have exactly 146,097
//! days, and a date is: which era, which year of the era, which day of
//! that year.

/// A `date` value: a day of the proleptic Gregorian calendar.
///
/// ```
/// use rocoto_ir::values::DateValue;
///
/// let leap_day = DateValue::from_ymd(2000, 2, 29).unwrap();
/// assert_eq!(leap_day.days(), 11016);
/// assert_eq!(leap_day.ymd(), (2000, 2, 29));
/// assert_eq!(DateValue::from_ymd(1900, 2, 29), None);   // not a leap year
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DateValue {
    days: i32,
}

/// The days from 0000-03-01, the start of the era containing the epoch,
/// to 1970-01-01.
const EPOCH_IN_ERA: i64 = 719_468;

/// The days in 400 Gregorian years.
const DAYS_PER_ERA: i64 = 146_097;

impl DateValue {
    /// The date `days` days after 1970-01-01, or before it if negative.
    pub fn from_days(days: i32) -> Self {
        DateValue { days }
    }

    /// The date with this year, month (1 to 12) and day of the month, or
    /// `None` if there is no such day, or it is too far from 1970 for a
    /// 32-bit count of days, about 5.8 million years.
    pub fn from_ymd(year: i32, month: u32, day: u32) -> Option<Self> {
        if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
            return None;
        }
        // Count years from March, so January and February belong to the
        // year before. All in i64, which no year in i32 can overflow.
        let y = i64::from(year) - i64::from(month <= 2);
        let era = y.div_euclid(400);
        let year_of_era = y - era * 400; // 0 to 399
        let march_month = i64::from((month + 9) % 12); // March is 0
        let day_of_year = (153 * march_month + 2) / 5 + i64::from(day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let days = era * DAYS_PER_ERA + day_of_era - EPOCH_IN_ERA;
        Some(DateValue::from_days(days.try_into().ok()?))
    }

    /// The count of days since 1970-01-01.
    pub fn days(self) -> i32 {
        self.days
    }

    /// Its year, month (1 to 12) and day of the month.
    pub fn ymd(self) -> (i32, u32, u32) {
        let z = i64::from(self.days) + EPOCH_IN_ERA;
        let era = z.div_euclid(DAYS_PER_ERA);
        let day_of_era = z - era * DAYS_PER_ERA; // 0 to 146096
        // Each correction removes one leap day: every 4 years, except
        // every 100, except every 400.
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let march_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * march_month + 2) / 5 + 1;
        let month = if march_month < 10 {
            march_month + 3
        } else {
            march_month - 9
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        // An i32 count of days spans far fewer than 2^31 years, and the
        // month and day are small, so these narrowings cannot fail.
        (year as i32, month as u32, day as u32)
    }
}

/// Whether `year` has a 29 February.
pub fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// How many days `month` (1 to 12) of `year` has, or 0 for any other
/// month.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_dates_have_known_day_counts() {
        // Day counts from Python's `datetime.date`, an independent calendar.
        let cases = [
            ((1970, 1, 1), 0),
            ((1969, 12, 31), -1),
            ((2000, 2, 29), 11016),
            ((2000, 3, 1), 11017),
            ((1900, 3, 1), -25508),
            ((2026, 12, 30), 20817),
            ((1, 1, 1), -719162),
        ];
        for ((y, m, d), days) in cases {
            let date = DateValue::from_ymd(y, m, d).unwrap();
            assert_eq!(date.days(), days, "{y}-{m}-{d}");
            assert_eq!(DateValue::from_days(days).ymd(), (y, m, d));
        }
    }

    #[test]
    fn the_century_rule_and_its_exception() {
        assert!(is_leap_year(2000) && is_leap_year(2024) && is_leap_year(0));
        assert!(!is_leap_year(1900) && !is_leap_year(2023));
        assert!(is_leap_year(-4) && !is_leap_year(-100));
    }

    #[test]
    fn refuses_days_that_do_not_exist() {
        assert_eq!(DateValue::from_ymd(2023, 2, 29), None);
        assert_eq!(DateValue::from_ymd(2024, 4, 31), None);
        assert_eq!(DateValue::from_ymd(2024, 0, 1), None);
        assert_eq!(DateValue::from_ymd(2024, 13, 1), None);
        assert_eq!(DateValue::from_ymd(2024, 1, 0), None);
        assert_eq!(days_in_month(2024, 13), 0);
    }

    #[test]
    fn the_ends_of_the_day_count_round_trip_and_no_further() {
        for days in [i32::MIN, i32::MAX] {
            let (y, m, d) = DateValue::from_days(days).ymd();
            assert_eq!(DateValue::from_ymd(y, m, d).unwrap().days(), days);
        }
        let (y, m, d) = DateValue::from_days(i32::MAX).ymd();
        assert_eq!(DateValue::from_ymd(y + 1, m, d), None);
        assert_eq!(DateValue::from_ymd(i32::MIN, 1, 1), None);
    }
}
