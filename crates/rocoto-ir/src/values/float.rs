// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Float values, which are never NaN (§4).
//!
//! A relation is a set, so it needs `=` to be an equivalence: every value
//! equal to itself. IEEE 754 breaks that in two places, and Rocoto closes
//! both, at the only door into this type, its constructors:
//!
//! ```text
//!   IEEE                    Rocoto
//!   NaN != NaN              NaN is refused: an operation that makes
//!                           one is a run-time error
//!   -0.0 == 0.0, but the    -0.0 becomes 0.0, so equal values have
//!   bits differ             equal bits, and hash alike
//! ```
//!
//! What gets in is then totally ordered, `-inf` first and `+inf` last,
//! and `f64::total_cmp` gives exactly IEEE's order on it. So unlike a
//! Rust `f64`, a [`FloatValue`] is `Eq`, `Ord` and `Hash`, and can sit in
//! a `BTreeSet` or a `HashMap` key.

use std::cmp::Ordering;
use std::error::Error;
use std::fmt;
use std::hash::{Hash, Hasher};

use crate::types::FloatType;

/// A value of `f32` or `f64`: any float but NaN, with no `-0.0`.
///
/// ```
/// use rocoto_ir::types::FloatType;
/// use rocoto_ir::values::FloatValue;
///
/// let x = FloatValue::f64(-0.0).unwrap();
/// assert_eq!(x, FloatValue::f64(0.0).unwrap());
/// assert_eq!(x.as_f64().to_bits(), 0.0_f64.to_bits());
/// assert_eq!(x.ty(), FloatType::F64);
/// assert!(FloatValue::f32(f32::NAN).is_err());
/// ```
#[derive(Clone, Copy, Debug)]
pub struct FloatValue(Repr);

/// Private, so the only way in is through the checks in the
/// constructors.
#[derive(Clone, Copy, Debug)]
enum Repr {
    F32(f32),
    F64(f64),
}

impl FloatValue {
    /// The `f32` value `x`, or an error if `x` is NaN.
    pub fn f32(x: f32) -> Result<Self, NanError> {
        if x.is_nan() {
            return Err(NanError);
        }
        // `-0.0 == 0.0`, so this turns `-0.0` into `0.0` and keeps the rest.
        Ok(FloatValue(Repr::F32(if x == 0.0 { 0.0 } else { x })))
    }

    /// The `f64` value `x`, or an error if `x` is NaN.
    pub fn f64(x: f64) -> Result<Self, NanError> {
        if x.is_nan() {
            return Err(NanError);
        }
        Ok(FloatValue(Repr::F64(if x == 0.0 { 0.0 } else { x })))
    }

    /// Its type.
    pub fn ty(self) -> FloatType {
        match self.0 {
            Repr::F32(_) => FloatType::F32,
            Repr::F64(_) => FloatType::F64,
        }
    }

    /// The `f32` it holds, if it is an `f32`.
    pub fn as_f32(self) -> Option<f32> {
        match self.0 {
            Repr::F32(x) => Some(x),
            Repr::F64(_) => None,
        }
    }

    /// The number it holds, as an `f64`. Every `f32` is exactly an `f64`
    /// too, so nothing is lost.
    pub fn as_f64(self) -> f64 {
        match self.0 {
            Repr::F32(x) => x.into(),
            Repr::F64(x) => x,
        }
    }
}

/// Values of one type in IEEE order; every `f32` before every `f64`,
/// which only mixed collections such as tests ever see.
impl Ord for FloatValue {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.0, other.0) {
            (Repr::F32(a), Repr::F32(b)) => a.total_cmp(&b),
            (Repr::F64(a), Repr::F64(b)) => a.total_cmp(&b),
            (Repr::F32(_), Repr::F64(_)) => Ordering::Less,
            (Repr::F64(_), Repr::F32(_)) => Ordering::Greater,
        }
    }
}

impl PartialOrd for FloatValue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for FloatValue {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for FloatValue {}

/// Hashes the bits, which is consistent with `==` because `-0.0` and
/// NaN, the two floats whose bits and equality disagree, never get in.
impl Hash for FloatValue {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self.0 {
            Repr::F32(x) => (FloatType::F32, x.to_bits()).hash(state),
            Repr::F64(x) => (FloatType::F64, x.to_bits()).hash(state),
        }
    }
}

/// NaN was offered as a float value, and NaN is never one (§4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NanError;

impl fmt::Display for NanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NaN is not a float value")
    }
}

impl Error for NanError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nan_is_refused_in_both_widths() {
        assert_eq!(FloatValue::f32(f32::NAN), Err(NanError));
        assert_eq!(FloatValue::f64(-f64::NAN), Err(NanError));
        assert_eq!(NanError.to_string(), "NaN is not a float value");
    }

    #[test]
    fn negative_zero_becomes_zero_in_both_widths() {
        let z = FloatValue::f32(-0.0).unwrap().as_f32().unwrap();
        assert!(z.is_sign_positive());
        assert!(FloatValue::f64(-0.0).unwrap().as_f64().is_sign_positive());
    }

    #[test]
    fn both_zeros_hash_alike_in_both_widths() {
        use std::hash::{BuildHasher, RandomState};
        let state = RandomState::new();
        let h = |v: FloatValue| state.hash_one(v);
        let (z32, n32) = (FloatValue::f32(0.0), FloatValue::f32(-0.0));
        let (z64, n64) = (FloatValue::f64(0.0), FloatValue::f64(-0.0));
        assert_eq!(h(z32.unwrap()), h(n32.unwrap()));
        assert_eq!(h(z64.unwrap()), h(n64.unwrap()));
    }

    #[test]
    fn infinities_are_values_at_the_ends() {
        let v = |x| FloatValue::f64(x).unwrap();
        assert!(v(f64::NEG_INFINITY) < v(f64::MIN));
        assert!(v(f64::MAX) < v(f64::INFINITY));
    }

    #[test]
    fn the_same_number_in_two_widths_is_two_values() {
        let a = FloatValue::f32(1.0).unwrap();
        let b = FloatValue::f64(1.0).unwrap();
        assert_ne!(a, b);
        assert!(a < b && b > a);
        assert_eq!(b.as_f32(), None);
        assert_eq!((a.ty(), b.ty()), (FloatType::F32, FloatType::F64));
        assert_eq!(a.as_f64(), 1.0);
    }
}
