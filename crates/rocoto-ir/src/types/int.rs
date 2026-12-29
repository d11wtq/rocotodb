// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Fixed-width integer types: `i8` to `i64`, and `u8` to `u64` (§3.1).
//!
//! An integer type is a width in bits and a signedness. An *n*-bit signed
//! integer uses two's complement, so it holds −2ⁿ⁻¹ to 2ⁿ⁻¹ − 1; an
//! unsigned one holds 0 to 2ⁿ − 1:
//!
//! ```text
//!   type   bits   min                          max
//!   i8       8    -128                         127
//!   u8       8    0                            255
//!   i64     64    -9223372036854775808         9223372036854775807
//!   u64     64    0                            18446744073709551615
//! ```
//!
//! Arithmetic that leaves the range is an error, never a silent wrap
//! (§14.1). The bounds are returned as `i128`, which holds every bound of
//! every type here, so code that checks a value against a type, such as a
//! literal against the type it is expected to have, needs no special
//! case for `u64`.

use std::fmt;

/// One of Rocoto's integer types.
///
/// ```
/// use rocoto_ir::types::IntType;
///
/// assert_eq!(IntType::I8.min(), -128);
/// assert_eq!(IntType::U16.max(), 65_535);
/// assert!(IntType::I32.contains(-5));
/// assert!(!IntType::U32.contains(-5));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IntType {
    /// `i8`
    I8,
    /// `i16`
    I16,
    /// `i32`
    I32,
    /// `i64`
    I64,
    /// `u8`
    U8,
    /// `u16`
    U16,
    /// `u32`
    U32,
    /// `u64`
    U64,
}

impl IntType {
    /// Every integer type, signed first, each group narrowest first.
    pub const ALL: [IntType; 8] = [
        IntType::I8,
        IntType::I16,
        IntType::I32,
        IntType::I64,
        IntType::U8,
        IntType::U16,
        IntType::U32,
        IntType::U64,
    ];

    /// The width in bits: 8, 16, 32 or 64.
    pub fn bits(self) -> u32 {
        match self {
            IntType::I8 | IntType::U8 => 8,
            IntType::I16 | IntType::U16 => 16,
            IntType::I32 | IntType::U32 => 32,
            IntType::I64 | IntType::U64 => 64,
        }
    }

    /// Whether the type holds negative numbers.
    pub fn is_signed(self) -> bool {
        matches!(
            self,
            IntType::I8 | IntType::I16 | IntType::I32 | IntType::I64
        )
    }

    /// The smallest value of the type.
    pub fn min(self) -> i128 {
        if self.is_signed() {
            -(1i128 << (self.bits() - 1))
        } else {
            0
        }
    }

    /// The largest value of the type.
    pub fn max(self) -> i128 {
        if self.is_signed() {
            (1i128 << (self.bits() - 1)) - 1
        } else {
            (1i128 << self.bits()) - 1
        }
    }

    /// Whether `n` is a value of the type.
    pub fn contains(self, n: i128) -> bool {
        (self.min()..=self.max()).contains(&n)
    }
}

/// Prints the type as it is written in Rocoto, such as `i64`.
impl fmt::Display for IntType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.is_signed() { 'i' } else { 'u' };
        write!(f, "{sign}{}", self.bits())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rust's own integer types, as the reference for the bounds.
    #[test]
    fn bounds_match_rust_s_integer_types() {
        let rust: [(i128, i128); 8] = [
            (i8::MIN.into(), i8::MAX.into()),
            (i16::MIN.into(), i16::MAX.into()),
            (i32::MIN.into(), i32::MAX.into()),
            (i64::MIN.into(), i64::MAX.into()),
            (u8::MIN.into(), u8::MAX.into()),
            (u16::MIN.into(), u16::MAX.into()),
            (u32::MIN.into(), u32::MAX.into()),
            (u64::MIN.into(), u64::MAX.into()),
        ];
        for (t, (min, max)) in IntType::ALL.into_iter().zip(rust) {
            assert_eq!((t.min(), t.max()), (min, max), "{t}");
        }
    }

    #[test]
    fn contains_includes_both_bounds_and_nothing_past_them() {
        for t in IntType::ALL {
            assert!(t.contains(t.min()) && t.contains(t.max()), "{t}");
            assert!(!t.contains(t.min() - 1) && !t.contains(t.max() + 1), "{t}");
        }
    }

    #[test]
    fn names_are_sign_then_bits() {
        let names: Vec<String> = IntType::ALL.iter().map(|t| t.to_string()).collect();
        assert_eq!(
            names,
            ["i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64"]
        );
    }
}
