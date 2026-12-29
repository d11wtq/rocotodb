// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Rocoto's built-in scalar types (§3.1).
//!
//! A *scalar* is a single value, such as a number or a piece of text, as
//! opposed to a tuple, a relation or an array, which are built out of
//! other values (§3.3). Every attribute of every relation ultimately
//! bottoms out in scalars, so these are the types the storage engine
//! encodes, the execution engine computes with, and the wire protocol
//! sends.
//!
//! ```text
//!   ScalarType
//!   ├── Bool
//!   ├── Int(IntType)          i8 i16 i32 i64 u8 u16 u32 u64     int.rs
//!   ├── Float(FloatType)      f32 f64 (never NaN, §4)           float.rs
//!   ├── Decimal(DecimalType)  decimal<p, s>, exact              decimal/
//!   ├── Str, Bytes            UTF-8 text, raw bytes
//!   ├── Date, Time, Timestamp, Duration
//!   └── Uuid                  16 bytes, ordered by its bytes
//! ```
//!
//! A type here is only a description: it says what values are allowed,
//! not how they are held. The representations live where they are used,
//! in `rocoto-storage` (bytes on disk) and `rocoto-exec` (Arrow arrays),
//! and ARCHITECTURE.md lists them side by side.
//!
//! Each type prints as it is written in Rocoto, so `i64`, or
//! `decimal<12, 2>`. That is the form error messages use, and the form a
//! user would type to fix one.
//!
//! **Not decided yet:** the precision and time zone handling of `time`,
//! `timestamp` and `duration`. The spec names the types but doesn't
//! settle them, so they exist here as names only.

use std::fmt;

pub mod decimal;
pub mod float;
pub mod int;

pub use decimal::{DecimalType, DecimalTypeError, MAX_DECIMAL_PRECISION};
pub use float::FloatType;
pub use int::IntType;

/// One of Rocoto's built-in scalar types (§3.1).
///
/// ```
/// use rocoto_ir::types::{DecimalType, IntType, ScalarType};
///
/// assert_eq!(ScalarType::Int(IntType::I64).to_string(), "i64");
/// let money = DecimalType::new(12, 2).unwrap();
/// assert_eq!(ScalarType::Decimal(money).to_string(), "decimal<12, 2>");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScalarType {
    /// `bool`: `true` or `false`.
    Bool,
    /// A fixed-width integer, signed or unsigned.
    Int(IntType),
    /// A binary floating-point number. NaN is never a value (§4).
    Float(FloatType),
    /// An exact decimal with a fixed number of digits.
    Decimal(DecimalType),
    /// `str`: UTF-8 text.
    Str,
    /// `bytes`: any sequence of bytes.
    Bytes,
    /// `date`: a calendar day.
    Date,
    /// `time`: a time of day.
    Time,
    /// `timestamp`: an instant.
    Timestamp,
    /// `duration`: a length of time.
    Duration,
    /// `uuid`: a 128-bit identifier, ordered by its bytes.
    Uuid,
}

/// Prints the type as it is written in Rocoto.
impl fmt::Display for ScalarType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScalarType::Bool => f.write_str("bool"),
            ScalarType::Int(t) => t.fmt(f),
            ScalarType::Float(t) => t.fmt(f),
            ScalarType::Decimal(t) => t.fmt(f),
            ScalarType::Str => f.write_str("str"),
            ScalarType::Bytes => f.write_str("bytes"),
            ScalarType::Date => f.write_str("date"),
            ScalarType::Time => f.write_str("time"),
            ScalarType::Timestamp => f.write_str("timestamp"),
            ScalarType::Duration => f.write_str("duration"),
            ScalarType::Uuid => f.write_str("uuid"),
        }
    }
}

impl From<IntType> for ScalarType {
    fn from(t: IntType) -> Self {
        ScalarType::Int(t)
    }
}

impl From<FloatType> for ScalarType {
    fn from(t: FloatType) -> Self {
        ScalarType::Float(t)
    }
}

impl From<DecimalType> for ScalarType {
    fn from(t: DecimalType) -> Self {
        ScalarType::Decimal(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_prints_as_written_in_rocoto() {
        let cases: [(ScalarType, &str); 11] = [
            (ScalarType::Bool, "bool"),
            (IntType::U8.into(), "u8"),
            (FloatType::F32.into(), "f32"),
            (DecimalType::new(5, 0).unwrap().into(), "decimal<5, 0>"),
            (ScalarType::Str, "str"),
            (ScalarType::Bytes, "bytes"),
            (ScalarType::Date, "date"),
            (ScalarType::Time, "time"),
            (ScalarType::Timestamp, "timestamp"),
            (ScalarType::Duration, "duration"),
            (ScalarType::Uuid, "uuid"),
        ];
        for (ty, text) in cases {
            assert_eq!(ty.to_string(), text);
        }
    }

    #[test]
    fn decimals_with_different_parameters_are_different_types() {
        // §3.1: `decimal<10, 2>` and `decimal<12, 2>` are different types.
        let a = ScalarType::from(DecimalType::new(10, 2).unwrap());
        let b = ScalarType::from(DecimalType::new(12, 2).unwrap());
        assert_ne!(a, b);
    }
}
