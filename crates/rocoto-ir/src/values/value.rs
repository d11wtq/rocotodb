// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Values in general: scalars, tuples and relations (§5).
//!
//! [`Value`] mirrors [`Type`]: each variant holds the value of the type
//! variant of the same name, and [`Value::ty`] goes from one to the other.
//!
//! ```text
//!   Value                        Type
//!   Scalar(ScalarValue)  ──▶     Scalar(ScalarType)
//!   Tuple(Tuple)         ──▶     Tuple(Heading)
//!   Relation(Relation)   ──▶     Relation(Heading)
//! ```
//!
//! Values nest exactly as their types do, a relation-valued attribute
//! inside a tuple inside a relation, so comparing or dropping one
//! recurses no deeper than its type, which [`crate::types::MAX_TYPE_DEPTH`]
//! limits.
//!
//! **Size.** Depth is not the only danger. Tuples and relations share
//! their parts through `Arc`s, so a value can be far larger than the
//! memory it takes. Each step here stores `r` once but holds it twice:
//!
//! ```text
//!   let r1 = relation [{ n: 0, r: r0 }, { n: 1, r: r0 }];
//!   let r2 = relation [{ n: 0, r: r1 }, { n: 1, r: r1 }];
//!   ...                               twice the parts at every step
//! ```
//!
//! Hashing or comparing `r30` visits every part, as would encoding it
//! for a client, so it would take billions of steps. So every value has
//! a *size*, the work a walk over it does, counting shared parts every
//! time they appear:
//!
//! ```text
//!   a str or bytes      1, plus 1 per complete 64 bytes, as a walk reads them
//!   any other scalar    1
//!   a tuple             its heading's size, plus its values' sizes
//!   a relation          its heading's size, plus its tuples' values' sizes
//! ```
//!
//! A heading's size counts its attributes ([`crate::types::heading`]),
//! because hashing a tuple or relation hashes its heading too. Each tuple
//! and relation records its size when it is made, at the cost of a sum,
//! and refuses to grow past [`MAX_VALUE_SIZE`]. Every walk over a value
//! is then bounded, however much of it is shared.

use std::fmt;

use crate::types::Type;
use crate::values::{Relation, ScalarValue, Tuple};

/// The largest a value may be, counting every part each time it appears
/// (see the module docs): about 16 million scalars, or 1 GiB of text.
pub const MAX_VALUE_SIZE: u64 = 1 << 24;

/// How many bytes of a `str` or `bytes` count as one unit of size.
pub const BYTES_PER_SIZE_UNIT: u64 = 64;

/// Any value the IR can describe so far.
///
/// ```
/// use rocoto_ir::types::{IntType, Type};
/// use rocoto_ir::values::{IntValue, Value};
///
/// let v = Value::from(IntValue::I32(20));
/// assert_eq!(v.ty(), Type::from(IntType::I32));
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Value {
    /// A scalar.
    Scalar(ScalarValue),
    /// A tuple.
    Tuple(Tuple),
    /// A relation.
    Relation(Relation),
}

impl Value {
    /// Its type.
    pub fn ty(&self) -> Type {
        match self {
            Value::Scalar(v) => Type::Scalar(v.ty()),
            Value::Tuple(t) => Type::Tuple(t.heading().clone()),
            Value::Relation(r) => Type::Relation(r.heading().clone()),
        }
    }

    /// The work a walk over it does, counting each part every time it
    /// appears (see the module docs).
    pub fn size(&self) -> u64 {
        match self {
            Value::Scalar(v) => v.size(),
            Value::Tuple(t) => t.size(),
            Value::Relation(r) => r.size(),
        }
    }
}

/// A tuple or relation would have grown past [`MAX_VALUE_SIZE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValueTooLarge {
    /// How large it would have been, or `u64::MAX` if larger still.
    pub size: u64,
}

impl fmt::Display for ValueTooLarge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a value of size {} is larger than the {MAX_VALUE_SIZE} allowed",
            self.size
        )
    }
}

impl std::error::Error for ValueTooLarge {}

impl<T: Into<ScalarValue>> From<T> for Value {
    fn from(v: T) -> Self {
        Value::Scalar(v.into())
    }
}

impl From<Tuple> for Value {
    fn from(t: Tuple) -> Self {
        Value::Tuple(t)
    }
}

impl From<Relation> for Value {
    fn from(r: Relation) -> Self {
        Value::Relation(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Heading;

    #[test]
    fn tuples_and_relations_know_their_types() {
        let t = Tuple::empty();
        assert_eq!(Value::from(t).ty(), Type::Tuple(Heading::empty()));
        assert_eq!(
            Value::from(Relation::dum()).ty(),
            Type::Relation(Heading::empty())
        );
    }

    #[test]
    fn the_error_says_how_large() {
        let err = ValueTooLarge { size: 99_999_999 };
        assert_eq!(
            err.to_string(),
            "a value of size 99999999 is larger than the 16777216 allowed"
        );
    }
}
