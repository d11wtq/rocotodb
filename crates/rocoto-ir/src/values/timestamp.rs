// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Timestamp values: `timestamp<p>`, an instant (§3.1).
//!
//! An instant is held as a signed 64-bit count of its precision's units
//! since the Unix epoch, 1970-01-01T00:00:00Z. That is Arrow's
//! `Timestamp` with the zone `"UTC"`. No zone is stored with a value, so
//! two timestamps of one precision are equal exactly when they are the
//! same instant, wherever they were written. Timestamps of different
//! precisions are of different types, and so different values even at
//! the same instant: `timestamp<3>` 0 is not `timestamp<6>` 0. How, or
//! whether, one converts to the other's precision is still open (§3.1).
//!
//! Every `i64` is a valid count, so the precision sets the range. Only
//! nanoseconds bring the ends near:
//!
//! ```text
//!   timestamp<9>   1677-09-21T00:12:43.145224192Z
//!                   to 2262-04-11T23:47:16.854775807Z
//!   timestamp<6>   about 292,000 years either side of 1970
//!   timestamp<3>   about 292 million years
//!   timestamp<0>   about 292 billion years
//! ```
//!
//! A computed timestamp outside its type's range is a run-time error, as
//! integer overflow is (§3.1). Arithmetic does that check, with checked
//! `i64` operations, so constructing a value has nothing to refuse.

use crate::types::TimePrecision;

/// A `timestamp<p>` value: an instant, as UTC.
///
/// ```
/// use rocoto_ir::types::TimePrecision;
/// use rocoto_ir::values::TimestampValue;
///
/// // 2000-01-01T00:00:00Z, in microseconds.
/// let y2k = TimestampValue::new(TimePrecision::Micros, 946_684_800_000_000);
/// assert_eq!(y2k.units(), 946_684_800_000_000);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimestampValue {
    precision: TimePrecision,
    units: i64,
}

impl TimestampValue {
    /// The instant `units` of `precision` after the epoch, or before it if
    /// negative.
    pub fn new(precision: TimePrecision, units: i64) -> Self {
        TimestampValue { precision, units }
    }

    /// Its precision, `p`.
    pub fn precision(self) -> TimePrecision {
        self.precision
    }

    /// The count of its precision's units since the epoch.
    pub fn units(self) -> i64 {
        self.units
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instants_order_by_time_within_one_precision() {
        let at = |n| TimestampValue::new(TimePrecision::Nanos, n);
        assert!(at(i64::MIN) < at(-1) && at(-1) < at(0) && at(0) < at(i64::MAX));
        assert_eq!(at(5).precision(), TimePrecision::Nanos);
        assert_eq!(at(-5).units(), -5);
    }
}
