// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Exact decimal types: `decimal<p, s>` (§3.1).
//!
//! Binary floats can't hold most decimal fractions exactly: `0.1` in an
//! `f64` is really 0.1000000000000000055511151231257827..., so adding up
//! money in floats drifts. A decimal instead stores an integer and a
//! fixed power of ten to divide it by, so `12.50` is held as `1250` with
//! a scale of 2, and every value is exact.
//!
//! A decimal type has two parameters:
//!
//! - **precision** `p`: how many digits it holds in all, from 1 to 76;
//! - **scale** `s`: how many of them come after the point, from 0 to `p`.
//!
//! ```text
//!   decimal<12, 2>      ┌──── p - s = 10 ────┐┌ s = 2 ┐
//!                        9 9 9 9 9 9 9 9 9 9 . 9 9        largest value
//!
//!   decimal<5, 5>      0 . 9 9 9 9 9                      all after the point
//!   decimal<5, 0>      9 9 9 9 9                          an integer
//! ```
//!
//! The parameters are part of the type, so `decimal<10, 2>` and
//! `decimal<12, 2>` are different types. One can still be used where the
//! other is expected when that loses nothing, which is *widening*:
//! [`DecimalType::widens_to`].
//!
//! Why 76? It is the most digits that fit in 256 bits, the widest decimal
//! Arrow has. ARCHITECTURE.md covers how each precision is held.
//!
//! The types of arithmetic results are in [`arithmetic`]. Their values,
//! and checking that a value fits its type, come with values.

use std::error::Error;
use std::fmt;

pub mod arithmetic;

/// The most digits any decimal type can hold (§3.1).
pub const MAX_DECIMAL_PRECISION: u32 = 76;

/// A decimal type, `decimal<p, s>`, whose parameters are known to be
/// valid.
///
/// The only way to make one is [`DecimalType::new`], which checks them,
/// so every `DecimalType` describes a type Rocoto allows.
///
/// ```
/// use rocoto_ir::types::DecimalType;
///
/// let money = DecimalType::new(12, 2).unwrap();
/// assert_eq!(money.integer_digits(), 10);
/// assert_eq!(money.to_string(), "decimal<12, 2>");
///
/// assert!(DecimalType::new(77, 0).is_err());   // too many digits
/// assert!(DecimalType::new(4, 5).is_err());    // more after the point than in all
/// ```
///
/// The derived order, by precision and then scale, exists so that types
/// can be sorted. Widening is the order that means something.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DecimalType {
    precision: u8,
    scale: u8,
}

impl DecimalType {
    /// The type `decimal<precision, scale>`, if Rocoto allows it.
    ///
    /// The parameters are `u32` so that the checks see whatever a user
    /// wrote, such as `decimal<300, 2>`, before anything is narrowed.
    pub fn new(precision: u32, scale: u32) -> Result<Self, DecimalTypeError> {
        if !(1..=MAX_DECIMAL_PRECISION).contains(&precision) {
            return Err(DecimalTypeError::PrecisionOutOfRange { precision });
        }
        if scale > precision {
            return Err(DecimalTypeError::ScaleAbovePrecision { precision, scale });
        }
        // Both are at most 76 now, so they fit in a byte.
        Ok(DecimalType {
            precision: precision as u8,
            scale: scale as u8,
        })
    }

    /// How many digits the type holds in all: `p`.
    pub fn precision(self) -> u32 {
        self.precision.into()
    }

    /// How many of its digits come after the point: `s`.
    pub fn scale(self) -> u32 {
        self.scale.into()
    }

    /// How many of its digits come before the point: `p - s`.
    pub fn integer_digits(self) -> u32 {
        self.precision() - self.scale()
    }

    /// Whether every value of `self` is also a value of `other`, exactly.
    ///
    /// That needs at least as many digits on each side of the point. It
    /// is how `decimal<10, 2>` and `decimal<12, 4>` can be compared and
    /// added: both widen to `decimal<12, 4>` (§3.1, §3.6).
    ///
    /// ```text
    ///   decimal<10, 2>   8 digits . 2 digits
    ///   decimal<12, 4>  8 digits . 4 digits     ✓ widens: 8 >= 8 and 4 >= 2
    ///   decimal<12, 6>  6 digits . 6 digits     ✗ fewer before the point
    /// ```
    ///
    /// ```
    /// use rocoto_ir::types::DecimalType;
    ///
    /// let d = |p, s| DecimalType::new(p, s).unwrap();
    /// assert!(d(10, 2).widens_to(d(12, 4)));
    /// assert!(!d(10, 2).widens_to(d(12, 6)));
    /// assert!(!d(12, 4).widens_to(d(10, 2)));
    /// ```
    pub fn widens_to(self, other: DecimalType) -> bool {
        other.integer_digits() >= self.integer_digits() && other.scale() >= self.scale()
    }
}

/// Prints the type as it is written in Rocoto: `decimal<12, 2>`.
impl fmt::Display for DecimalType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "decimal<{}, {}>", self.precision, self.scale)
    }
}

/// Why a decimal type isn't allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecimalTypeError {
    /// The precision isn't from 1 to [`MAX_DECIMAL_PRECISION`].
    PrecisionOutOfRange {
        /// The precision asked for.
        precision: u32,
    },
    /// The scale is larger than the precision.
    ScaleAbovePrecision {
        /// The precision asked for.
        precision: u32,
        /// The scale asked for.
        scale: u32,
    },
    /// An arithmetic result would need a scale above
    /// [`MAX_DECIMAL_PRECISION`], as `decimal<40, 40> * decimal<40, 40>`
    /// would. The fix is to round an operand first (§3.1).
    ScaleTooLarge {
        /// The scale the result would need.
        scale: u32,
    },
}

impl fmt::Display for DecimalTypeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            DecimalTypeError::PrecisionOutOfRange { precision } => write!(
                f,
                "a decimal holds from 1 to {MAX_DECIMAL_PRECISION} digits, not {precision}"
            ),
            DecimalTypeError::ScaleAbovePrecision { precision, scale } => write!(
                f,
                "a decimal of {precision} digits can't have {scale} after the point"
            ),
            DecimalTypeError::ScaleTooLarge { scale } => write!(
                f,
                "the result would need {scale} digits after the point, \
                 and a decimal holds at most {MAX_DECIMAL_PRECISION}; round an operand first"
            ),
        }
    }
}

impl Error for DecimalTypeError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_extremes() {
        for (p, s) in [(1, 0), (1, 1), (76, 0), (76, 76)] {
            assert!(DecimalType::new(p, s).is_ok(), "decimal<{p}, {s}>");
        }
    }

    #[test]
    fn rejects_precision_outside_1_to_76() {
        for p in [0, 77, 300, u32::MAX] {
            assert_eq!(
                DecimalType::new(p, 0),
                Err(DecimalTypeError::PrecisionOutOfRange { precision: p })
            );
        }
    }

    #[test]
    fn rejects_a_scale_above_the_precision() {
        assert_eq!(
            DecimalType::new(4, 5),
            Err(DecimalTypeError::ScaleAbovePrecision {
                precision: 4,
                scale: 5
            })
        );
    }

    #[test]
    fn errors_say_what_is_wrong() {
        let msg = |r: Result<DecimalType, DecimalTypeError>| r.unwrap_err().to_string();
        assert_eq!(
            msg(DecimalType::new(77, 0)),
            "a decimal holds from 1 to 76 digits, not 77"
        );
        assert_eq!(
            msg(DecimalType::new(4, 5)),
            "a decimal of 4 digits can't have 5 after the point"
        );
        let scale = DecimalTypeError::ScaleTooLarge { scale: 80 }.to_string();
        assert!(scale.contains("80 digits after the point"), "{scale}");
    }

    #[test]
    fn widening_needs_room_on_both_sides_of_the_point() {
        let d = |p, s| DecimalType::new(p, s).unwrap();
        assert!(d(5, 2).widens_to(d(5, 2)));
        assert!(d(5, 2).widens_to(d(6, 2)));
        assert!(d(5, 2).widens_to(d(6, 3)));
        assert!(!d(5, 2).widens_to(d(5, 3)), "one fewer integer digit");
        assert!(!d(5, 2).widens_to(d(5, 1)), "one fewer fraction digit");
    }
}
