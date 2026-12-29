// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Scalar values: one value of a built-in scalar type (§3.1).
//!
//! [`crate::types`] says what values a type allows; this module holds the
//! values themselves. Each [`ScalarValue`] variant matches a
//! [`ScalarType`] variant, and [`ScalarValue::ty`] goes from one to the
//! other:
//!
//! ```text
//!   ScalarValue                          ScalarType
//!   Bool(true)               ── ty() ──▶ Bool
//!   Int(IntValue::U8(7))     ── ty() ──▶ Int(IntType::U8)
//!   Float(FloatValue)        ── ty() ──▶ Float(F32 or F64)     never NaN
//!   Decimal(DecimalValue)    ── ty() ──▶ Decimal(decimal<p, s>)
//!   Str("S1"), Bytes([..])   ── ty() ──▶ Str, Bytes
//!   Date(DateValue)          ── ty() ──▶ Date                  days since 1970
//!   Time(TimeValue)          ── ty() ──▶ Time(p)               units since midnight
//!   Timestamp(..)            ── ty() ──▶ Timestamp(p)          units since 1970, UTC
//!   Duration(..)             ── ty() ──▶ Duration(p)           units, can be negative
//!   Uuid(..)                 ── ty() ──▶ Uuid
//! ```
//!
//! These values are for constants, literals, the reference interpreter
//! and tests: one value at a time. Execution works on whole Arrow arrays
//! instead, and never builds a `ScalarValue` per row.
//!
//! **Equality is always an equivalence** (§4), so every value is `Eq`,
//! `Ord` and `Hash`, floats included, and relations can be sets of them.
//! Within one type, `Ord` is the natural order: numbers by size, `false`
//! before `true`, text and bytes by their bytes, which for UTF-8 is the
//! order of code points. Values of different types are ordered by type,
//! in the order of the variants. The type checker never compares those,
//! so that order exists only to let mixed collections, such as a test's,
//! be sorted.
//!
//! Text and bytes are held behind an `Arc`, so cloning a value, which a
//! tuple of them does often, never copies the text.

use std::sync::Arc;

pub mod date;
pub mod decimal;
pub mod duration;
pub mod float;
pub mod int;
pub mod relation;
pub mod time;
pub mod timestamp;
pub mod tuple;
pub mod uuid;
pub mod value;

pub use date::DateValue;
pub use decimal::{DecimalValue, I256};
pub use duration::DurationValue;
pub use float::{FloatValue, NanError};
pub use int::IntValue;
pub use relation::{Relation, RelationError};
pub use time::TimeValue;
pub use timestamp::TimestampValue;
pub use tuple::{Row, Tuple, TupleError};
pub use uuid::Uuid;
pub use value::{MAX_VALUE_SIZE, Value, ValueTooLarge};

use crate::types::ScalarType;
use crate::values::value::BYTES_PER_SIZE_UNIT;

/// One value of a built-in scalar type.
///
/// ```
/// use rocoto_ir::types::{IntType, ScalarType};
/// use rocoto_ir::values::{IntValue, ScalarValue};
///
/// let status = ScalarValue::from(IntValue::I32(20));
/// assert_eq!(status.ty(), ScalarType::Int(IntType::I32));
/// assert!(ScalarValue::Str("S1".into()) < ScalarValue::Str("S2".into()));
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ScalarValue {
    /// A `bool`.
    Bool(bool),
    /// An integer.
    Int(IntValue),
    /// A float, never NaN.
    Float(FloatValue),
    /// An exact decimal.
    Decimal(DecimalValue),
    /// A `str`: UTF-8 text.
    Str(Arc<str>),
    /// A `bytes`: any sequence of bytes.
    Bytes(Arc<[u8]>),
    /// A `date`: a calendar day.
    Date(DateValue),
    /// A `time<p>`: a time of day.
    Time(TimeValue),
    /// A `timestamp<p>`: an instant.
    Timestamp(TimestampValue),
    /// A `duration<p>`: a length of time.
    Duration(DurationValue),
    /// A `uuid`.
    Uuid(Uuid),
}

impl ScalarValue {
    /// Its type.
    pub fn ty(&self) -> ScalarType {
        match self {
            ScalarValue::Bool(_) => ScalarType::Bool,
            ScalarValue::Int(v) => ScalarType::Int(v.ty()),
            ScalarValue::Float(v) => ScalarType::Float(v.ty()),
            ScalarValue::Decimal(v) => ScalarType::Decimal(v.ty()),
            ScalarValue::Str(_) => ScalarType::Str,
            ScalarValue::Bytes(_) => ScalarType::Bytes,
            ScalarValue::Date(_) => ScalarType::Date,
            ScalarValue::Time(v) => ScalarType::Time(v.precision()),
            ScalarValue::Timestamp(v) => ScalarType::Timestamp(v.precision()),
            ScalarValue::Duration(v) => ScalarType::Duration(v.precision()),
            ScalarValue::Uuid(_) => ScalarType::Uuid,
        }
    }

    /// The work a walk over it does ([`value`]): 1, plus 1 for every
    /// complete 64 bytes of a `str` or `bytes`, since hashing or comparing
    /// one reads them all.
    pub fn size(&self) -> u64 {
        let len = match self {
            ScalarValue::Str(s) => s.len(),
            ScalarValue::Bytes(b) => b.len(),
            _ => 0,
        };
        1 + len as u64 / BYTES_PER_SIZE_UNIT
    }
}

impl From<bool> for ScalarValue {
    fn from(b: bool) -> Self {
        ScalarValue::Bool(b)
    }
}

impl From<IntValue> for ScalarValue {
    fn from(v: IntValue) -> Self {
        ScalarValue::Int(v)
    }
}

impl From<FloatValue> for ScalarValue {
    fn from(v: FloatValue) -> Self {
        ScalarValue::Float(v)
    }
}

impl From<DecimalValue> for ScalarValue {
    fn from(v: DecimalValue) -> Self {
        ScalarValue::Decimal(v)
    }
}

impl From<DateValue> for ScalarValue {
    fn from(v: DateValue) -> Self {
        ScalarValue::Date(v)
    }
}

impl From<TimeValue> for ScalarValue {
    fn from(v: TimeValue) -> Self {
        ScalarValue::Time(v)
    }
}

impl From<TimestampValue> for ScalarValue {
    fn from(v: TimestampValue) -> Self {
        ScalarValue::Timestamp(v)
    }
}

impl From<DurationValue> for ScalarValue {
    fn from(v: DurationValue) -> Self {
        ScalarValue::Duration(v)
    }
}

impl From<Uuid> for ScalarValue {
    fn from(v: Uuid) -> Self {
        ScalarValue::Uuid(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{DecimalType, FloatType, IntType, TimePrecision};

    #[test]
    fn every_value_knows_its_type() {
        let money = DecimalType::new(6, 2).unwrap();
        let (ms, ns) = (TimePrecision::Millis, TimePrecision::Nanos);
        let cases: [(ScalarValue, ScalarType); 11] = [
            (true.into(), ScalarType::Bool),
            (IntValue::U64(1).into(), IntType::U64.into()),
            (FloatValue::f32(1.5).unwrap().into(), FloatType::F32.into()),
            (
                DecimalValue::new(money, I256::ONE).unwrap().into(),
                money.into(),
            ),
            (ScalarValue::Str("x".into()), ScalarType::Str),
            (ScalarValue::Bytes([1, 2].into()), ScalarType::Bytes),
            (DateValue::from_days(0).into(), ScalarType::Date),
            (TimeValue::new(ms, 0).unwrap().into(), ScalarType::Time(ms)),
            (TimestampValue::new(ns, 0).into(), ScalarType::Timestamp(ns)),
            (DurationValue::new(ms, 0).into(), ScalarType::Duration(ms)),
            (Uuid::from_bytes([0; 16]).into(), ScalarType::Uuid),
        ];
        for (value, ty) in cases {
            assert_eq!(value.ty(), ty, "{value:?}");
        }
    }

    #[test]
    fn text_orders_by_code_point() {
        let s = |t: &str| ScalarValue::Str(t.into());
        // 'Z' (U+005A) < 'a' (U+0061) < 'é' (U+00E9): no collation, no case folding.
        assert!(s("Z") < s("a") && s("a") < s("é"));
        assert!(s("") < s("a") && s("a") < s("ab"));
    }

    #[test]
    fn text_and_bytes_count_their_length() {
        assert_eq!(ScalarValue::from(true).size(), 1);
        assert_eq!(ScalarValue::Str("a".repeat(63).into()).size(), 1);
        assert_eq!(ScalarValue::Str("a".repeat(64).into()).size(), 2);
        assert_eq!(ScalarValue::Bytes(vec![0; 640].into()).size(), 11);
    }

    #[test]
    fn false_comes_before_true() {
        assert!(ScalarValue::from(false) < ScalarValue::from(true));
    }
}
