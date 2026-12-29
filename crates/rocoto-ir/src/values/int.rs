// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Integer values: one variant for each integer type (§3.1).
//!
//! Each variant holds the Rust integer of the same width, so a value can
//! never be out of its type's range: an `I8` cannot hold 300, because an
//! `i8` cannot.
//!
//! The front end reads an integer literal before it knows the type it
//! will take, so it works in `i128`, which holds every value of every
//! integer type. [`IntValue::new`] then narrows that to a type, and says
//! no if the number does not fit:
//!
//! ```text
//!   literal 300 ──▶ i128 300 ──▶ IntValue::new(u16, 300) = Some(U16(300))
//!                           └──▶ IntValue::new(i8, 300)  = None
//! ```

use crate::types::IntType;

/// A value of one of the integer types.
///
/// Values of different types are different values, even when they hold
/// the same number: `I32(1)` is not `I64(1)`. The type checker never lets
/// the two meet, so this only matters to code that keeps values of mixed
/// types together, such as a test.
///
/// ```
/// use rocoto_ir::types::IntType;
/// use rocoto_ir::values::IntValue;
///
/// let v = IntValue::new(IntType::U8, 200).unwrap();
/// assert_eq!(v, IntValue::U8(200));
/// assert_eq!(v.ty(), IntType::U8);
/// assert_eq!(v.get(), 200);
/// assert_eq!(IntValue::new(IntType::I8, 200), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IntValue {
    /// An `i8`.
    I8(i8),
    /// An `i16`.
    I16(i16),
    /// An `i32`.
    I32(i32),
    /// An `i64`.
    I64(i64),
    /// A `u8`.
    U8(u8),
    /// A `u16`.
    U16(u16),
    /// A `u32`.
    U32(u32),
    /// A `u64`.
    U64(u64),
}

impl IntValue {
    /// The value `n` of type `ty`, or `None` if `n` is out of its range.
    pub fn new(ty: IntType, n: i128) -> Option<Self> {
        Some(match ty {
            IntType::I8 => IntValue::I8(n.try_into().ok()?),
            IntType::I16 => IntValue::I16(n.try_into().ok()?),
            IntType::I32 => IntValue::I32(n.try_into().ok()?),
            IntType::I64 => IntValue::I64(n.try_into().ok()?),
            IntType::U8 => IntValue::U8(n.try_into().ok()?),
            IntType::U16 => IntValue::U16(n.try_into().ok()?),
            IntType::U32 => IntValue::U32(n.try_into().ok()?),
            IntType::U64 => IntValue::U64(n.try_into().ok()?),
        })
    }

    /// Its type.
    pub fn ty(self) -> IntType {
        match self {
            IntValue::I8(_) => IntType::I8,
            IntValue::I16(_) => IntType::I16,
            IntValue::I32(_) => IntType::I32,
            IntValue::I64(_) => IntType::I64,
            IntValue::U8(_) => IntType::U8,
            IntValue::U16(_) => IntType::U16,
            IntValue::U32(_) => IntType::U32,
            IntValue::U64(_) => IntType::U64,
        }
    }

    /// The number it holds, widened to `i128`, which holds them all.
    pub fn get(self) -> i128 {
        match self {
            IntValue::I8(n) => n.into(),
            IntValue::I16(n) => n.into(),
            IntValue::I32(n) => n.into(),
            IntValue::I64(n) => n.into(),
            IntValue::U8(n) => n.into(),
            IntValue::U16(n) => n.into(),
            IntValue::U32(n) => n.into(),
            IntValue::U64(n) => n.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_s_extremes_fit_and_one_past_them_does_not() {
        for ty in IntType::ALL {
            for n in [ty.min(), ty.max()] {
                let v = IntValue::new(ty, n).unwrap();
                assert_eq!((v.ty(), v.get()), (ty, n));
            }
            assert_eq!(IntValue::new(ty, ty.min() - 1), None, "{ty}");
            assert_eq!(IntValue::new(ty, ty.max() + 1), None, "{ty}");
        }
    }

    #[test]
    fn the_same_number_in_two_types_is_two_values() {
        assert_ne!(IntValue::I32(1), IntValue::I64(1));
    }
}
