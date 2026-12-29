// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Decimal values: an integer and its type's scale (§3.1).
//!
//! A `decimal<p, s>` value is held as a whole number, its *unscaled*
//! value, which is understood to be divided by `10^s`. The type says what
//! `s` is, so the value needs only the integer:
//!
//! ```text
//!   type decimal<6, 2>      unscaled     means
//!                               1250      12.50
//!                             -99999    -999.99
//!                             999999    9999.99     the largest: 10^6 - 1
//!                            1000000                too many digits: refused
//! ```
//!
//! The unscaled value has at most `p` digits, so its size must stay under
//! `10^p`. With `p` up to 76 that is too big for an `i128`, which holds
//! only 38 digits, so it is an [`I256`], a 256-bit integer from the
//! `ethnum` crate. Arrow's `Decimal128` and `Decimal256` hold the same
//! unscaled integer, though in their own types, so `rocoto-exec` changes
//! only how it is held, never what it means:
//!
//! ```text
//!   p <= 38   Decimal128, an i128:  narrow the I256, which always fits,
//!             since 10^38 < 2^127; widening back extends the sign
//!   p >  38   Decimal256, Arrow's own i256: the same 32 bytes, passed
//!             through to_le_bytes and from_le_bytes
//! ```
//!
//! Two decimals of different types are different values, as two integers
//! of different types are: `decimal<4, 2>` `1.00` is not
//! `decimal<5, 2>` `1.00`. The type checker widens one to the other's
//! type before they meet (§3.1).

use std::cmp::Ordering;
use std::fmt;

pub use ethnum::I256;

use crate::types::DecimalType;

/// A value of a decimal type: `unscaled / 10^s`, with at most `p` digits.
///
/// ```
/// use rocoto_ir::types::DecimalType;
/// use rocoto_ir::values::{DecimalValue, I256};
///
/// let money = DecimalType::new(6, 2).unwrap();
/// let price = DecimalValue::new(money, I256::new(1250)).unwrap();
/// assert_eq!(price.to_string(), "12.50");
/// assert_eq!(price.unscaled(), I256::new(1250));
/// assert_eq!(DecimalValue::new(money, I256::new(1_000_000)), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DecimalValue {
    ty: DecimalType,
    unscaled: I256,
}

impl DecimalValue {
    /// The value `unscaled / 10^s` of type `ty`, or `None` if `unscaled`
    /// has more than `p` digits.
    pub fn new(ty: DecimalType, unscaled: I256) -> Option<Self> {
        // `10^p`, the first number with `p + 1` digits. It fits in an
        // `I256` even for `p = 76`, since 10^76 < 2^255.
        let limit = I256::new(10).pow(ty.precision());
        (unscaled.unsigned_abs() < limit.unsigned_abs()).then_some(DecimalValue { ty, unscaled })
    }

    /// Its type.
    pub fn ty(self) -> DecimalType {
        self.ty
    }

    /// The whole number it holds, before dividing by `10^s`.
    pub fn unscaled(self) -> I256 {
        self.unscaled
    }
}

/// Values of one type in numeric order. Values of different types are
/// ordered by precision and then scale first, which only mixed
/// collections such as tests ever see.
impl Ord for DecimalValue {
    fn cmp(&self, other: &Self) -> Ordering {
        let key = |v: &Self| (v.ty.precision(), v.ty.scale(), v.unscaled);
        key(self).cmp(&key(other))
    }
}

impl PartialOrd for DecimalValue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Prints it as a Rocoto literal: all `s` digits after the point, so
/// `decimal<6, 2>` 12.5 is `12.50`, and no point when `s` is 0.
impl fmt::Display for DecimalValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scale = self.ty.scale() as usize;
        let digits = self.unscaled.unsigned_abs().to_string();
        // At least one digit before the point: 5 at scale 2 is 0.05.
        let digits = format!("{digits:0>width$}", width = scale + 1);
        let (int, frac) = digits.split_at(digits.len() - scale);
        let sign = if self.unscaled < 0 { "-" } else { "" };
        if scale == 0 {
            write!(f, "{sign}{int}")
        } else {
            write!(f, "{sign}{int}.{frac}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::MAX_DECIMAL_PRECISION;

    fn value(p: u32, s: u32, unscaled: i128) -> DecimalValue {
        DecimalValue::new(DecimalType::new(p, s).unwrap(), I256::new(unscaled)).unwrap()
    }

    #[test]
    fn holds_up_to_p_digits_either_side_of_zero() {
        let ty = DecimalType::new(3, 1).unwrap();
        for n in [999, -999, 0] {
            assert!(DecimalValue::new(ty, I256::new(n)).is_some(), "{n}");
        }
        for n in [1000, -1000] {
            assert_eq!(DecimalValue::new(ty, I256::new(n)), None, "{n}");
        }
    }

    #[test]
    fn the_widest_type_holds_76_nines_and_no_more() {
        let ty = DecimalType::new(MAX_DECIMAL_PRECISION, 0).unwrap();
        let limit = I256::new(10).pow(MAX_DECIMAL_PRECISION);
        let nines = DecimalValue::new(ty, limit - 1).unwrap();
        assert_eq!(nines.to_string(), "9".repeat(76));
        assert_eq!(DecimalValue::new(ty, -(limit - 1)).unwrap().ty(), ty);
        assert_eq!(DecimalValue::new(ty, limit), None);
        assert_eq!(DecimalValue::new(ty, I256::MIN), None);
        assert_eq!(DecimalValue::new(ty, I256::MAX), None);
    }

    #[test]
    fn prints_every_digit_of_the_scale() {
        assert_eq!(value(6, 2, 1250).to_string(), "12.50");
        assert_eq!(value(6, 2, -5).to_string(), "-0.05");
        assert_eq!(value(6, 2, 0).to_string(), "0.00");
        assert_eq!(value(5, 5, 12345).to_string(), "0.12345");
        assert_eq!(value(5, 0, -42).to_string(), "-42");
    }

    #[test]
    fn the_same_number_in_two_types_is_two_values() {
        assert_ne!(value(4, 2, 100), value(5, 2, 100));
        assert!(value(4, 2, 100) < value(5, 2, -100));
    }
}
