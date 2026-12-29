// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Duration values: `duration<p>`, an exact length of time (§3.1).
//!
//! A duration is a signed 64-bit count of its precision's units, which is
//! Arrow's `Duration`. It can be negative: the time from a later instant
//! back to an earlier one.
//!
//! It counts seconds and their fractions, never calendar units. A day is
//! not always 86,400 seconds of a clock on the wall, because of
//! daylight saving, and a month has no fixed length at all, so neither is
//! a duration. Calendar periods are deferred (§3.1).
//!
//! ```text
//!   duration<3>    1_500        1.5 seconds
//!                 -60_000       minus one minute
//! ```
//!
//! As for timestamps, every `i64` is a valid count, and arithmetic that
//! leaves the range is a run-time error.

use crate::types::TimePrecision;

/// A `duration<p>` value: a length of time, which can be negative.
///
/// ```
/// use rocoto_ir::types::TimePrecision;
/// use rocoto_ir::values::DurationValue;
///
/// let back = DurationValue::new(TimePrecision::Millis, -60_000);
/// assert_eq!(back.units(), -60_000);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DurationValue {
    precision: TimePrecision,
    units: i64,
}

impl DurationValue {
    /// A duration of `units` of `precision`.
    pub fn new(precision: TimePrecision, units: i64) -> Self {
        DurationValue { precision, units }
    }

    /// Its precision, `p`.
    pub fn precision(self) -> TimePrecision {
        self.precision
    }

    /// Its length, as a count of its precision's units.
    pub fn units(self) -> i64 {
        self.units
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorter_orders_first_and_negatives_before_zero() {
        let of = |n| DurationValue::new(TimePrecision::Seconds, n);
        assert!(of(-60) < of(0) && of(0) < of(1));
        assert_eq!(of(1).precision(), TimePrecision::Seconds);
        assert_eq!(of(-60).units(), -60);
    }
}
