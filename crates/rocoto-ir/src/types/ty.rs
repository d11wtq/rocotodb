// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types in general: scalars, the tuple and relation types built from
//! headings (§3.3), and arrays and options, each built from the one
//! type it holds (§3.3, §3.5).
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
//!   ├── Relation(Heading)      relation { sno: str, qty: i32 }
//!   ├── Array(Element)         i32[]
//!   ├── Option(Element)        option<str>, written str?
//!   └── Named(QualifiedName)        qty, app::weapon: a declared type
//! ```
//!
//! An attribute can have any type, a relation included, so types nest,
//! and comparing, printing or dropping one recurses. Headings and
//! elements are where a type nests, so [`Heading::new`] and
//! [`Element::new`] limit the depth, however the type is built
//! ([`crate::types::heading`]). A declared type is a name here, and its
//! definition is kept once ([`crate::types::def`]). So the limits bound
//! a type as written: a walk stops at a name, and what following names
//! costs is bounded where definitions are added to the catalog
//! (ARCHITECTURE.md, on how types nest).
//!
//! **Not yet:** generic types other than `option`, and type arguments
//! to a declared type (§3.5).

use std::fmt;

use crate::qualified::QualifiedName;
use crate::types::{Element, Heading, ScalarType};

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
    /// `T[]`: a sequence of values of one type.
    Array(Element),
    /// `option<T>`, written `T?`: a value, or `none` (§3.5).
    Option(Element),
    /// A declared type, by its name (§3.2).
    Named(QualifiedName),
}

/// Prints the type as it is written in Rocoto.
impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Scalar(t) => t.fmt(f),
            Type::Tuple(h) => write!(f, "tuple {h}"),
            Type::Relation(h) => write!(f, "relation {h}"),
            // A suffix applies to the type before it, so none needs
            // parentheses: `i32?[]` is an array of options (§3.3).
            Type::Array(e) => write!(f, "{}[]", e.ty()),
            Type::Option(e) => write!(f, "{}?", e.ty()),
            Type::Named(n) => n.fmt(f),
        }
    }
}

impl Type {
    /// How deeply types nest in it, as written: 0 for a scalar, and for a
    /// declared type, which is a name here.
    pub fn depth(&self) -> u32 {
        match self {
            Type::Scalar(_) | Type::Named(_) => 0,
            Type::Tuple(h) | Type::Relation(h) => h.depth(),
            Type::Array(e) | Type::Option(e) => e.depth(),
        }
    }

    /// The work a walk over it does: 1 for a scalar, its heading's size
    /// for a tuple or relation type, 1 more than what it holds for an
    /// array or option, and its name's for a declared type.
    pub fn size(&self) -> u64 {
        match self {
            Type::Scalar(_) => 1,
            Type::Tuple(h) | Type::Relation(h) => h.size(),
            Type::Array(e) | Type::Option(e) => e.size(),
            Type::Named(n) => n.size(),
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

    #[test]
    fn arrays_options_and_names_print_as_written() {
        let e = |t: Type| Element::new(t).unwrap();
        let i = Type::from(IntType::I32);
        assert_eq!(
            Type::Array(e(Type::Option(e(i.clone())))).to_string(),
            "i32?[]"
        );
        assert_eq!(
            Type::Option(e(Type::Array(e(i.clone())))).to_string(),
            "i32[]?"
        );
        assert_eq!(Type::Option(e(Type::Option(e(i)))).to_string(), "i32??");
        let qty = Type::Named(QualifiedName::new(["app".into(), "qty".into()]).unwrap());
        assert_eq!(qty.to_string(), "app::qty");
        assert_eq!((qty.depth(), qty.size()), (0, 2));
        let a = Type::Array(e(qty));
        assert_eq!((a.depth(), a.size()), (1, 3));
    }
}
