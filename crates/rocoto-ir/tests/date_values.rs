// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Property tests for date values (§3.1).
//!
//! The day count and the calendar date are two ways of naming one day,
//! and the conversion between them is arithmetic that is easy to get
//! subtly wrong. These check, for any day an `i32` can count, that the
//! two directions agree, and that the day after any date is the calendar's
//! next day: the next day of the month, the 1st of the next month, or
//! 1 January. That second check knows nothing of eras or the March trick,
//! only of month lengths, so it is an independent account of the
//! calendar.

use proptest::prelude::*;
use rocoto_ir::values::DateValue;
use rocoto_ir::values::date::days_in_month;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn a_date_s_parts_name_the_same_day(days: i32) {
        let (y, m, d) = DateValue::from_days(days).ymd();
        prop_assert!((1..=12).contains(&m));
        prop_assert!(1 <= d && d <= days_in_month(y, m));
        prop_assert_eq!(DateValue::from_ymd(y, m, d).map(DateValue::days), Some(days));
    }

    #[test]
    fn the_next_day_count_is_the_next_calendar_day(
        days in prop_oneof![
            i32::MIN..i32::MAX,
            // Days either side of a month's start, where the mistakes
            // are: month ends, leap days and new years.
            (-10_000i32..10_000, 1u32..=12, -2i32..2).prop_map(|(y, m, offset)| {
                DateValue::from_ymd(y, m, 1).unwrap().days() + offset
            }),
        ],
    ) {
        let (y, m, d) = DateValue::from_days(days).ymd();
        let next = DateValue::from_days(days + 1).ymd();
        let expected = if d < days_in_month(y, m) {
            (y, m, d + 1)
        } else if m < 12 {
            (y, m + 1, 1)
        } else {
            (y + 1, 1, 1)
        };
        prop_assert_eq!(next, expected);
    }

    #[test]
    fn from_ymd_accepts_exactly_the_days_that_exist(
        y in -10_000i32..10_000,
        m in 0u32..14,
        d in 0u32..33,
    ) {
        let exists = (1..=12).contains(&m) && 1 <= d && d <= days_in_month(y, m);
        prop_assert_eq!(DateValue::from_ymd(y, m, d).is_some(), exists);
    }
}
