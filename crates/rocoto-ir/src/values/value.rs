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
//! memory it takes:
//!
//! ```text
//!   let t1 = { a: t0, b: t0 };      size 3      t0 stored once,
//!   let t2 = { a: t1, b: t1 };      size 7      but counted twice
//!   ...
//!   let t30 = { a: t29, b: t29 };   size 2^31 - 1, from 30 small steps
//! ```
//!
//! Hashing or comparing `t30` visits every part, as would encoding it
//! for a client, so it would take billions of steps. So a value's *size*
//! counts its parts every time they appear: 1 for a scalar, and for a
//! tuple or relation 1 plus the sizes of its parts. Each tuple and
//! relation records its size when it is made, at the cost of a sum, and
//! refuses to grow past [`MAX_VALUE_SIZE`]. Every walk over a value is
//! then bounded too.

use std::fmt;

use crate::types::Type;
use crate::values::{Relation, ScalarValue, Tuple};

/// The largest a value may be, counting every part each time it appears
/// (see the module docs): about 16 million.
pub const MAX_VALUE_SIZE: u64 = 1 << 24;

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

    /// How many values it is made of, counting each part every time it
    /// appears: 1 for a scalar.
    pub fn size(&self) -> u64 {
        match self {
            Value::Scalar(_) => 1,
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
            "a value made of {} parts is larger than the {MAX_VALUE_SIZE} allowed",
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
            "a value made of 99999999 parts is larger than the 16777216 allowed"
        );
    }
}
