// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The precision of `time<p>`, `timestamp<p>` and `duration<p>` (§3.1).
//!
//! A time value is held as a whole number of some unit: seconds,
//! milliseconds, microseconds or nanoseconds. The precision `p` names the
//! unit by how many digits it keeps after the second:
//!
//! ```text
//!   p   unit           one second is    12:30:05.123456789 kept as
//!   0   seconds                    1    12:30:05
//!   3   milliseconds           1_000    12:30:05.123
//!   6   microseconds       1_000_000    12:30:05.123456      (the default)
//!   9   nanoseconds    1_000_000_000    12:30:05.123456789
//! ```
//!
//! These four are the units Arrow stores, so a column of `timestamp<3>`
//! is an Arrow array of milliseconds, with nothing to convert. Any other
//! `p` is a type error: `timestamp<4>` would need a unit Arrow lacks.
//!
//! The precision is part of the type, as a decimal's scale is:
//! `timestamp<3>` and `timestamp<6>` are different types. Leaving it out
//! means `p = 6`, as in Postgres (§3.5).
//!
//! A finer unit costs range, because the count is always an `i64`. Only
//! nanoseconds come near a limit: a `timestamp<9>` reaches only from 1677
//! to 2262. Checking a value's range belongs to values, not to this type.

use std::error::Error;
use std::fmt;

/// How finely a `time`, `timestamp` or `duration` keeps the time: its
/// const parameter `p`.
///
/// ```
/// use rocoto_ir::types::TimePrecision;
///
/// let millis = TimePrecision::new(3).unwrap();
/// assert_eq!(millis, TimePrecision::Millis);
/// assert_eq!(millis.units_per_second(), 1_000);
/// assert_eq!(TimePrecision::default().digits(), 6);
/// assert!(TimePrecision::new(4).is_err());
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TimePrecision {
    /// `p = 0`: whole seconds.
    Seconds,
    /// `p = 3`: milliseconds.
    Millis,
    /// `p = 6`: microseconds. The default.
    #[default]
    Micros,
    /// `p = 9`: nanoseconds.
    Nanos,
}

impl TimePrecision {
    /// Every precision, coarsest first.
    pub const ALL: [TimePrecision; 4] = [
        TimePrecision::Seconds,
        TimePrecision::Millis,
        TimePrecision::Micros,
        TimePrecision::Nanos,
    ];

    /// The precision with `digits` digits after the second, which must
    /// be 0, 3, 6 or 9.
    pub fn new(digits: u32) -> Result<Self, TimePrecisionError> {
        match digits {
            0 => Ok(TimePrecision::Seconds),
            3 => Ok(TimePrecision::Millis),
            6 => Ok(TimePrecision::Micros),
            9 => Ok(TimePrecision::Nanos),
            _ => Err(TimePrecisionError { digits }),
        }
    }

    /// How many digits after the second it keeps: `p`.
    pub fn digits(self) -> u32 {
        match self {
            TimePrecision::Seconds => 0,
            TimePrecision::Millis => 3,
            TimePrecision::Micros => 6,
            TimePrecision::Nanos => 9,
        }
    }

    /// How many of its units make one second: `10^p`.
    pub fn units_per_second(self) -> i64 {
        10_i64.pow(self.digits())
    }
}

/// A precision other than 0, 3, 6 or 9.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimePrecisionError {
    /// The precision that was asked for.
    pub digits: u32,
}

impl fmt::Display for TimePrecisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a time precision must be 0, 3, 6 or 9 digits, not {}",
            self.digits
        )
    }
}

impl Error for TimePrecisionError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_exactly_0_3_6_and_9() {
        for digits in 0..=20 {
            let ok = matches!(digits, 0 | 3 | 6 | 9);
            assert_eq!(TimePrecision::new(digits).is_ok(), ok, "p = {digits}");
        }
    }

    #[test]
    fn digits_round_trip() {
        for p in TimePrecision::ALL {
            assert_eq!(TimePrecision::new(p.digits()), Ok(p));
        }
    }

    #[test]
    fn the_default_is_microseconds() {
        // §3.1: `p` defaults to 6.
        assert_eq!(TimePrecision::default(), TimePrecision::Micros);
    }

    #[test]
    fn units_per_second_is_ten_to_the_p() {
        let units = TimePrecision::ALL.map(TimePrecision::units_per_second);
        assert_eq!(units, [1, 1_000, 1_000_000, 1_000_000_000]);
    }

    #[test]
    fn coarser_orders_first() {
        assert!(TimePrecision::ALL.is_sorted());
    }

    #[test]
    fn the_error_names_the_bad_precision() {
        let msg = TimePrecision::new(4).unwrap_err().to_string();
        assert_eq!(msg, "a time precision must be 0, 3, 6 or 9 digits, not 4");
    }
}
