// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The result types of decimal arithmetic (§3.1).
//!
//! When two decimals are added, what type is the sum? Rocoto's answer,
//! like SQL's, is a type big enough to hold the exact result of any two
//! values of the operand types, so no digit is ever dropped silently:
//!
//! ```text
//!   operation       result scale     result precision
//!   a + b, a - b    max(s1, s2)      max(p1 - s1, p2 - s2) + max(s1, s2) + 1
//!   a * b           s1 + s2          p1 + p2
//!   a / b           max(s1, s2)      (p1 - s1) + s2 + max(s1, s2)
//!   sum(r, a)       s                p + 10
//! ```
//!
//! Why these numbers? Take `decimal<5, 2> + decimal<4, 3>`:
//!
//! ```text
//!     999.99        3 integer digits, 2 after the point
//!   +   9.999       1 integer digit,  3 after the point
//!   = 1009.989      4 integer digits, 3 after the point: decimal<7, 3>
//! ```
//!
//! The scale is the larger one, so neither operand's fraction is cut.
//! The integer part needs as many digits as the larger operand's, plus
//! one for a carry. A product needs the digits of both. A quotient keeps
//! the larger scale and truncates the rest (§3.1). A sum over a relation
//! gets 10 more digits, enough for ten billion maximal values.
//!
//! **The cap.** A precision past [`MAX_DECIMAL_PRECISION`] is cut back
//! to it. The result type is then smaller than the exact result might
//! need, so a value that doesn't fit is a run-time overflow error, as
//! with integers (§14.1). Execution checks every result anyway.
//!
//! **Too many decimal places.** Capping the scale would drop digits
//! after the point silently, so a scale above the maximum is a type
//! error instead. Only multiplication can get there:
//! `decimal<40, 40> * decimal<40, 40>` would need a scale of 80, and the
//! fix is to round an operand first.
//!
//! These are types only. Computing the values, and the checks, happen in
//! `rocoto-exec`.

use super::{DecimalType, DecimalTypeError, MAX_DECIMAL_PRECISION};

impl DecimalType {
    /// The type of `self + other`. `-` has the same type.
    ///
    /// ```
    /// use rocoto_ir::types::DecimalType;
    ///
    /// let d = |p, s| DecimalType::new(p, s).unwrap();
    /// assert_eq!(d(5, 2).add_type(d(4, 3)), d(7, 3));
    /// ```
    pub fn add_type(self, other: DecimalType) -> DecimalType {
        let scale = self.scale().max(other.scale());
        let integer = self.integer_digits().max(other.integer_digits());
        capped(integer + scale + 1, scale)
    }

    /// The type of `self - other`: the same as [`add_type`](Self::add_type).
    pub fn sub_type(self, other: DecimalType) -> DecimalType {
        self.add_type(other)
    }

    /// The type of `self * other`, or an error if it would need more
    /// digits after the point than any decimal holds.
    ///
    /// ```
    /// use rocoto_ir::types::DecimalType;
    ///
    /// let d = |p, s| DecimalType::new(p, s).unwrap();
    /// assert_eq!(d(5, 2).mul_type(d(4, 3)), Ok(d(9, 5)));
    /// assert!(d(40, 40).mul_type(d(40, 40)).is_err());
    /// ```
    pub fn mul_type(self, other: DecimalType) -> Result<DecimalType, DecimalTypeError> {
        let scale = self.scale() + other.scale();
        if scale > MAX_DECIMAL_PRECISION {
            return Err(DecimalTypeError::ScaleTooLarge { scale });
        }
        Ok(capped(self.precision() + other.precision(), scale))
    }

    /// The type of `self / other`. The quotient keeps the larger scale,
    /// and truncates toward zero past it.
    ///
    /// ```
    /// use rocoto_ir::types::DecimalType;
    ///
    /// let d = |p, s| DecimalType::new(p, s).unwrap();
    /// // §3.1's example: 1.00 / 3.00 is 0.33.
    /// assert_eq!(d(4, 2).div_type(d(4, 2)).scale(), 2);
    /// ```
    pub fn div_type(self, other: DecimalType) -> DecimalType {
        let scale = self.scale().max(other.scale());
        // Dividing by a value below 1 makes the quotient bigger: by up to
        // `other.scale()` digits, for a divisor such as 0.001.
        capped(self.integer_digits() + other.scale() + scale, scale)
    }

    /// The type of `sum` over values of this type.
    ///
    /// ```
    /// use rocoto_ir::types::DecimalType;
    ///
    /// let d = |p, s| DecimalType::new(p, s).unwrap();
    /// assert_eq!(d(12, 2).sum_type(), d(22, 2));
    /// assert_eq!(d(70, 2).sum_type(), d(76, 2));   // capped
    /// ```
    pub fn sum_type(self) -> DecimalType {
        capped(self.precision() + 10, self.scale())
    }
}

/// `decimal<precision, scale>`, with the precision cut back to the most
/// a decimal holds.
///
/// Every caller passes a `scale` of at most [`MAX_DECIMAL_PRECISION`],
/// and a `precision` of at least 1 and at least `scale`. Capping keeps
/// both true, so the type is always valid.
fn capped(precision: u32, scale: u32) -> DecimalType {
    DecimalType::new(precision.min(MAX_DECIMAL_PRECISION), scale)
        .expect("arithmetic result types have a valid scale by construction")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(p: u32, s: u32) -> DecimalType {
        DecimalType::new(p, s).unwrap()
    }

    #[test]
    fn add_follows_the_spec_s_table() {
        // max(5 - 2, 4 - 3) + max(2, 3) + 1 = 3 + 3 + 1
        assert_eq!(d(5, 2).add_type(d(4, 3)), d(7, 3));
        assert_eq!(d(10, 0).add_type(d(10, 0)), d(11, 0));
    }

    #[test]
    fn sub_is_typed_as_add() {
        assert_eq!(d(5, 2).sub_type(d(4, 3)), d(5, 2).add_type(d(4, 3)));
    }

    #[test]
    fn mul_adds_precisions_and_scales() {
        assert_eq!(d(5, 2).mul_type(d(4, 3)), Ok(d(9, 5)));
    }

    #[test]
    fn mul_past_76_decimal_places_is_a_type_error() {
        assert_eq!(
            d(40, 40).mul_type(d(40, 40)),
            Err(DecimalTypeError::ScaleTooLarge { scale: 80 })
        );
        // Exactly 76 is fine.
        assert_eq!(d(38, 38).mul_type(d(38, 38)), Ok(d(76, 76)));
    }

    #[test]
    fn div_follows_the_spec_s_table() {
        // (6 - 2) + 3 + max(2, 3) = 4 + 3 + 3
        assert_eq!(d(6, 2).div_type(d(5, 3)), d(10, 3));
        // §3.1: integer division is the case where both scales are 0.
        assert_eq!(d(10, 0).div_type(d(3, 0)), d(10, 0));
    }

    #[test]
    fn a_sum_gets_ten_more_digits() {
        assert_eq!(d(12, 2).sum_type(), d(22, 2));
    }

    #[test]
    fn precisions_past_76_are_capped() {
        assert_eq!(d(76, 0).add_type(d(76, 0)), d(76, 0));
        assert_eq!(d(50, 10).mul_type(d(50, 10)), Ok(d(76, 20)));
        assert_eq!(d(76, 0).div_type(d(76, 5)), d(76, 5));
        assert_eq!(d(76, 3).sum_type(), d(76, 3));
    }

    #[test]
    fn the_smallest_types_give_valid_results() {
        let one = d(1, 0);
        let tenth = d(1, 1);
        assert_eq!(one.add_type(tenth), d(3, 1));
        assert_eq!(tenth.mul_type(tenth), Ok(d(2, 2)));
        assert_eq!(tenth.div_type(one), d(1, 1));
        assert_eq!(one.div_type(tenth), d(3, 1));
    }
}
