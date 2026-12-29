// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Time-of-day values: `time<p>` (§3.1).
//!
//! A time of day is held as a count of its precision's units since
//! midnight, which is what Arrow's `Time32` and `Time64` hold. A day has
//! 86,400 seconds, with no leap seconds, so the count runs from 0 up to
//! but not including `86_400 * 10^p`:
//!
//! ```text
//!   time<3>     0             midnight
//!               45_005_123    12:30:05.123
//!               86_399_999    23:59:59.999, the last
//!               86_400_000    the next midnight: refused
//! ```
//!
//! Even in nanoseconds that is under 2^47, so an `i64` holds every count,
//! and in seconds or milliseconds an `i32` does, which is why Arrow uses
//! `Time32` for those.

use crate::types::TimePrecision;

/// The seconds in a day. There are no leap seconds (§3.1).
pub const SECONDS_PER_DAY: i64 = 86_400;

/// A `time<p>` value: a time of day, with no zone.
///
/// ```
/// use rocoto_ir::types::TimePrecision;
/// use rocoto_ir::values::TimeValue;
///
/// let noon = TimeValue::new(TimePrecision::Seconds, 12 * 3600).unwrap();
/// assert_eq!(noon.units(), 43_200);
/// assert_eq!(TimeValue::new(TimePrecision::Seconds, 86_400), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimeValue {
    precision: TimePrecision,
    units: i64,
}

impl TimeValue {
    /// The time `units` of `precision` after midnight, or `None` if that
    /// is negative or not before the next midnight.
    pub fn new(precision: TimePrecision, units: i64) -> Option<Self> {
        let per_day = SECONDS_PER_DAY * precision.units_per_second();
        (0..per_day)
            .contains(&units)
            .then_some(TimeValue { precision, units })
    }

    /// Its precision, `p`.
    pub fn precision(self) -> TimePrecision {
        self.precision
    }

    /// The count of its precision's units since midnight.
    pub fn units(self) -> i64 {
        self.units
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_precision_runs_from_midnight_to_just_before_the_next() {
        for p in TimePrecision::ALL {
            let per_day = SECONDS_PER_DAY * p.units_per_second();
            assert_eq!(TimeValue::new(p, 0).unwrap().precision(), p);
            assert_eq!(TimeValue::new(p, per_day - 1).unwrap().units(), per_day - 1);
            assert_eq!(TimeValue::new(p, per_day), None, "{p:?}");
            assert_eq!(TimeValue::new(p, -1), None, "{p:?}");
        }
    }

    #[test]
    fn the_same_count_in_two_precisions_is_two_values() {
        let a = TimeValue::new(TimePrecision::Millis, 1).unwrap();
        let b = TimeValue::new(TimePrecision::Micros, 1).unwrap();
        assert_ne!(a, b);
    }
}
