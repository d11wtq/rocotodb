// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types in general: scalars, and the tuple and relation types built from
//! headings (§3.3).
//!
//! A tuple type and a relation type are both made from a heading. A tuple
//! has one value for each attribute; a relation is a set of such tuples.
//! Both are *structural*: two tuple types with the same heading are the
//! same type, whatever they were called where they were written.
//!
//! ```text
//!   Type
//!   ├── Scalar(ScalarType)     i64, str, decimal<12, 2>, ...
//!   ├── Tuple(Heading)         tuple { sno: str, qty: i32 }
//!   └── Relation(Heading)      relation { sno: str, qty: i32 }
//! ```
//!
//! An attribute can have any type, a relation included, so types nest,
//! and comparing, printing or dropping one recurses. The heading is where
//! a type nests, so [`Heading::new`] limits the depth, however the type
//! is built ([`crate::types::heading`]).
//!
//! **Not yet:** arrays, user-defined types, enums and `option` (§3.2,
//! §3.5), which need names resolved first.

use std::fmt;

use crate::types::{Heading, ScalarType};

/// The type of any value the IR can describe so far.
///
/// ```
/// use rocoto_ir::types::{Heading, ScalarType, Type};
///
/// let h = Heading::new([("sno".into(), ScalarType::Str.into())]).unwrap();
/// assert_eq!(Type::Relation(h.clone()).to_string(), "relation { sno: str }");
/// assert_ne!(Type::Relation(h.clone()), Type::Tuple(h));
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Type {
    /// A built-in scalar type.
    Scalar(ScalarType),
    /// `tuple { ... }`: one value for each attribute.
    Tuple(Heading),
    /// `relation { ... }`: a set of tuples, all of one heading.
    Relation(Heading),
}

/// Prints the type as it is written in Rocoto.
impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Scalar(t) => t.fmt(f),
            Type::Tuple(h) => write!(f, "tuple {h}"),
            Type::Relation(h) => write!(f, "relation {h}"),
        }
    }
}

impl Type {
    /// How deeply tuple and relation types nest in it: 0 for a scalar.
    pub fn depth(&self) -> u32 {
        match self {
            Type::Scalar(_) => 0,
            Type::Tuple(h) | Type::Relation(h) => h.depth(),
        }
    }

    /// The work a walk over it does: 1 for a scalar, and its heading's
    /// size for a tuple or relation type.
    pub fn size(&self) -> u64 {
        match self {
            Type::Scalar(_) => 1,
            Type::Tuple(h) | Type::Relation(h) => h.size(),
        }
    }
}

impl From<ScalarType> for Type {
    fn from(t: ScalarType) -> Self {
        Type::Scalar(t)
    }
}

impl From<crate::types::IntType> for Type {
    fn from(t: crate::types::IntType) -> Self {
        Type::Scalar(t.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::IntType;

    #[test]
    fn nested_types_print_as_written() {
        let inner = Heading::new([("pno".into(), ScalarType::Str.into())]).unwrap();
        let outer = Heading::new([
            ("sno".into(), ScalarType::Str.into()),
            ("parts".into(), Type::Relation(inner)),
        ])
        .unwrap();
        assert_eq!(
            Type::Tuple(outer).to_string(),
            "tuple { parts: relation { pno: str }, sno: str }"
        );
        assert_eq!(Type::Tuple(Heading::empty()).to_string(), "tuple {}");
        assert_eq!(Type::from(IntType::I8).to_string(), "i8");
    }
}
