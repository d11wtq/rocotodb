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

use crate::types::Type;
use crate::values::{Relation, ScalarValue, Tuple};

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
}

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
}
