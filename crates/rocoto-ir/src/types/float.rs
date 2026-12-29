// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Binary floating-point types: `f32` and `f64` (§3.1, §4).
//!
//! These are IEEE 754 floats, as in Rust, with one rule changed: **NaN is
//! never a value.** IEEE says NaN is not equal to itself, and a relation
//! is a set, so removing duplicates depends on `=` being an equivalence:
//! every value equal to itself. A NaN in a relation would break that, so
//! an operation that would produce one is a run-time error instead, as
//! dividing by zero is (§4).
//!
//! ```text
//!   allowed:  finite numbers, +inf, -inf      (-0.0 is stored as 0.0)
//!   never:    NaN                             (inf - inf, 0 * inf, 0 / 0, ...)
//! ```
//!
//! `f128` is left out, because Arrow has no 128-bit float.

use std::fmt;

/// One of Rocoto's floating-point types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FloatType {
    /// `f32`: IEEE 754 single precision.
    F32,
    /// `f64`: IEEE 754 double precision.
    F64,
}

impl FloatType {
    /// The width in bits: 32 or 64.
    pub fn bits(self) -> u32 {
        match self {
            FloatType::F32 => 32,
            FloatType::F64 => 64,
        }
    }
}

/// Prints the type as it is written in Rocoto, such as `f64`.
impl fmt::Display for FloatType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "f{}", self.bits())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_f_then_bits() {
        assert_eq!(FloatType::F32.to_string(), "f32");
        assert_eq!(FloatType::F64.to_string(), "f64");
    }
}
