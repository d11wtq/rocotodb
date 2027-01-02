// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Headings: the attributes of a tuple or relation type (§3.3).
//!
//! A heading is a *set* of attributes, each a name and a type, with no
//! two names the same. A set has no order, so `{ sno: sno, city: str }`
//! and `{ city: str, sno: sno }` are the same heading, and the same
//! type. SQL columns have an order, but Rocoto attributes do not.
//!
//! The machine still has to lay the attributes out in *some* order:
//! fields of an Arrow struct, parts of a stored key. So every heading is
//! kept in one canonical order, sorted by name, and two headings are then
//! equal exactly when their sorted lists are:
//!
//! ```text
//!   written                       held, sorted by name
//!   { sno: sno, city: str }  ──▶  [ city: str, sno: sno ]
//!   { city: str, sno: sno }  ──▶  [ city: str, sno: sno ]   the same
//! ```
//!
//! Sorting once, when the heading is made, also means an attribute is
//! found by binary search, and its position is the same in every tuple of
//! the heading. A tuple can then hold its values in that order, with no
//! names at all ([`Heading::position`]).
//!
//! **Depth.** An attribute can be a tuple or a relation, with attributes
//! of its own, so a type is a tree, and comparing, hashing, printing and
//! dropping one recurse down it. A tree deep enough would overflow the
//! stack and abort the server. So every heading records how deep it is,
//! and [`Heading::new`] refuses one deeper than [`MAX_TYPE_DEPTH`]:
//!
//! ```text
//!   i64                                   depth 0
//!   tuple { n: i64 }                      depth 1
//!   relation { t: tuple { n: i64 } }      depth 2
//! ```
//!
//! **Size.** Depth alone does not bound the work. Headings share their
//! attribute types through `Arc`s, so a heading whose attributes `a` and
//! `b` are both the previous heading's relation type doubles at each
//! level while its memory barely grows. Thirty levels are well inside
//! the depth limit, yet hashing one would take billions of steps. So
//! every heading also records its *size*, the work a walk over it does:
//! 1, plus for each attribute its name's size ([`crate::size`]: 1 for
//! a short name) and its type's size, where a scalar
//! type's is 1. `Heading::new` refuses one larger than [`MAX_TYPE_SIZE`].
//!
//! Arrays and options nest too, and [`crate::types::Element::new`]
//! enforces the same two limits for them. Every way to make a nested
//! type goes through one of the two constructors, so both limits hold
//! however a type is built: from a script, from the catalog, or in a
//! test.

use std::fmt;
use std::sync::Arc;

use crate::name::Name;
use crate::types::Type;

/// One attribute of a heading: a name and a type.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Attribute {
    /// Its name.
    pub name: Name,
    /// Its type.
    pub ty: Type,
}

/// The deepest a type may nest: how many tuple, relation, array and
/// option types may sit one inside another. Real schemas nest a few levels; this leaves room for
/// generated ones while keeping recursion far from the stack's limit.
pub const MAX_TYPE_DEPTH: u32 = 64;

/// The largest a type may be, counting each attribute every time it
/// appears (see the module docs). A relvar of a thousand attributes is
/// far inside it.
pub const MAX_TYPE_SIZE: u64 = 1 << 16;

/// A set of attributes, held sorted by name, with no name twice.
///
/// ```
/// use rocoto_ir::types::{Heading, IntType, ScalarType};
///
/// let sp = Heading::new([
///     ("sno".into(), ScalarType::Str.into()),
///     ("pno".into(), ScalarType::Str.into()),
///     ("qty".into(), IntType::I32.into()),
/// ])
/// .unwrap();
/// let names: Vec<_> = sp.iter().map(|a| a.name.as_str()).collect();
/// assert_eq!(names, ["pno", "qty", "sno"]);
/// assert_eq!(sp.position("qty"), Some(1));
/// assert_eq!(sp.to_string(), "{ pno: str, qty: i32, sno: str }");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Heading {
    attributes: Arc<[Attribute]>,
    /// One more than the deepest attribute type: see the module docs.
    depth: u32,
    /// The work a walk over it does: see the module docs.
    size: u64,
}

impl Heading {
    /// The heading with these attributes, in any order, or an error if a
    /// name appears twice, or the heading would nest deeper than
    /// [`MAX_TYPE_DEPTH`] or be larger than [`MAX_TYPE_SIZE`].
    pub fn new(attributes: impl IntoIterator<Item = (Name, Type)>) -> Result<Self, HeadingError> {
        let mut attributes: Vec<Attribute> = attributes
            .into_iter()
            .map(|(name, ty)| Attribute { name, ty })
            .collect();
        attributes.sort_by(|a, b| a.name.cmp(&b.name));
        if let Some(pair) = attributes.windows(2).find(|p| p[0].name == p[1].name) {
            return Err(HeadingError::DuplicateAttribute {
                name: pair[0].name.clone(),
            });
        }
        let depth = 1 + attributes.iter().map(|a| a.ty.depth()).max().unwrap_or(0);
        if depth > MAX_TYPE_DEPTH {
            return Err(HeadingError::TooDeep { depth });
        }
        let size = attributes.iter().fold(1u64, |sum, a| {
            sum.saturating_add(a.name.size())
                .saturating_add(a.ty.size())
        });
        if size > MAX_TYPE_SIZE {
            return Err(HeadingError::TooLarge { size });
        }
        Ok(Heading {
            attributes: attributes.into(),
            depth,
            size,
        })
    }

    /// The heading with no attributes: that of `()`, `DEE` and `DUM` (§5).
    pub fn empty() -> Self {
        Heading {
            attributes: Arc::new([]),
            depth: 1,
            size: 1,
        }
    }

    /// How deep it nests: 1, plus the depth of its deepest attribute type.
    pub fn depth(&self) -> u32 {
        self.depth
    }

    /// The work a walk over it does: 1, plus for each attribute its name's
    /// size and its type's.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// How many attributes it has: its *degree*.
    pub fn len(&self) -> usize {
        self.attributes.len()
    }

    /// Whether it has no attributes.
    pub fn is_empty(&self) -> bool {
        self.attributes.is_empty()
    }

    /// Where the attribute `name` sits in the canonical order, if the
    /// heading has it.
    pub fn position(&self, name: &str) -> Option<usize> {
        self.attributes
            .binary_search_by(|a| a.name.as_str().cmp(name))
            .ok()
    }

    /// The attribute `name`, if the heading has it.
    pub fn get(&self, name: &str) -> Option<&Attribute> {
        self.position(name).map(|i| &self.attributes[i])
    }

    /// The attributes, in canonical order.
    pub fn iter(&self) -> std::slice::Iter<'_, Attribute> {
        self.attributes.iter()
    }
}

impl<'a> IntoIterator for &'a Heading {
    type Item = &'a Attribute;
    type IntoIter = std::slice::Iter<'a, Attribute>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Prints `{ name: type, ... }` in canonical order, or `{}` when empty.
impl fmt::Display for Heading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("{}");
        }
        f.write_str("{ ")?;
        for (i, a) in self.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{}: {}", a.name, a.ty)?;
        }
        f.write_str(" }")
    }
}

/// Why a heading could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadingError {
    /// Two attributes had the same name.
    DuplicateAttribute {
        /// The name given twice.
        name: Name,
    },
    /// The heading would nest deeper than [`MAX_TYPE_DEPTH`].
    TooDeep {
        /// How deep it would have been.
        depth: u32,
    },
    /// The heading would be larger than [`MAX_TYPE_SIZE`].
    TooLarge {
        /// How large it would have been, or `u64::MAX` if larger still.
        size: u64,
    },
}

impl fmt::Display for HeadingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HeadingError::DuplicateAttribute { name } => {
                write!(f, "the attribute `{name}` appears twice")
            }
            HeadingError::TooDeep { depth } => write!(
                f,
                "a type nests {depth} levels deep, in tuples, relations, arrays and options, \
                 more than the {MAX_TYPE_DEPTH} allowed"
            ),
            HeadingError::TooLarge { size } => write!(
                f,
                "a type of size {size}, counting nested types each time they \
                 appear, is larger than the {MAX_TYPE_SIZE} allowed"
            ),
        }
    }
}

impl std::error::Error for HeadingError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{IntType, ScalarType};

    fn heading(attrs: &[(&str, Type)]) -> Result<Heading, HeadingError> {
        Heading::new(attrs.iter().map(|(n, t)| (Name::from(*n), t.clone())))
    }

    #[test]
    fn the_order_written_does_not_matter() {
        let i = Type::from(IntType::I64);
        let s = Type::from(ScalarType::Str);
        let a = heading(&[("b", i.clone()), ("a", s.clone())]).unwrap();
        let b = heading(&[("a", s), ("b", i)]).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn a_name_twice_is_an_error_even_with_another_type() {
        let err = heading(&[
            ("a", IntType::I64.into()),
            ("b", IntType::I64.into()),
            ("a", ScalarType::Str.into()),
        ])
        .unwrap_err();
        assert_eq!(err, HeadingError::DuplicateAttribute { name: "a".into() });
        assert_eq!(err.to_string(), "the attribute `a` appears twice");
    }

    #[test]
    fn finds_attributes_by_name() {
        let h = heading(&[("x", IntType::U8.into()), ("y", ScalarType::Bool.into())]).unwrap();
        assert_eq!(h.get("y").unwrap().ty, ScalarType::Bool.into());
        assert_eq!(h.get("z"), None);
        assert_eq!(h.position("x"), Some(0));
        assert_eq!((&h).into_iter().count(), 2);
    }

    #[test]
    fn the_empty_heading_has_nothing_and_prints_as_braces() {
        let empty = Heading::empty();
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        assert_eq!(empty, heading(&[]).unwrap());
        assert_eq!(empty.to_string(), "{}");
        assert_eq!(empty.depth(), 1);
    }

    /// `tuple { t: tuple { t: ... i64 } }`, `depth` levels deep.
    fn nested(depth: u32) -> Result<Type, HeadingError> {
        let mut ty = Type::from(IntType::I64);
        for _ in 0..depth {
            ty = Type::Tuple(heading(&[("t", ty)])?);
        }
        Ok(ty)
    }

    #[test]
    fn nesting_stops_at_the_limit() {
        assert_eq!(nested(MAX_TYPE_DEPTH).unwrap().depth(), MAX_TYPE_DEPTH);
        let err = nested(MAX_TYPE_DEPTH + 1).unwrap_err();
        assert_eq!(err, HeadingError::TooDeep { depth: 65 });
        assert_eq!(
            err.to_string(),
            "a type nests 65 levels deep, in tuples, relations, arrays and options, more than the 64 allowed"
        );
    }

    #[test]
    fn size_counts_each_attribute_every_time_it_appears() {
        let pair = heading(&[("a", IntType::I8.into()), ("b", IntType::I8.into())]).unwrap();
        assert_eq!(pair.size(), 5);
        // Both attributes share `pair`'s type, and each counts it.
        let r = Type::Relation(pair);
        let twice = heading(&[("a", r.clone()), ("b", r)]).unwrap();
        assert_eq!(twice.size(), 1 + 2 * (1 + 5));
    }

    #[test]
    fn a_long_name_counts_every_time_it_appears() {
        // One 64 KiB name, shared by both attributes of every level.
        let long = Name::new("n".repeat(1 << 16));
        assert_eq!(long.size(), 1025);
        let one = Heading::new([(long.clone(), IntType::I8.into())]).unwrap();
        assert_eq!(one.size(), 1 + 1025 + 1);
        let mut h = one;
        let mut levels = 0;
        let err = loop {
            let r = Type::Relation(h.clone());
            let attrs = [
                (long.clone(), r.clone()),
                (Name::new(format!("{levels}")), r),
            ];
            match Heading::new(attrs) {
                Ok(next) => h = next,
                Err(e) => break e,
            }
            levels += 1;
        };
        // Charged per name, it stops after a handful of levels, not 13.
        assert!(levels < 6, "{levels}");
        assert!(matches!(err, HeadingError::TooLarge { .. }), "{err:?}");
    }

    #[test]
    fn doubling_a_heading_stops_at_the_size_limit() {
        // Each level's `a` and `b` share the level below: 2^k growth, in
        // k levels of depth, far inside the depth limit.
        let mut h = Heading::empty();
        let err = loop {
            let r = Type::Relation(h.clone());
            match heading(&[("a", r.clone()), ("b", r)]) {
                Ok(next) => h = next,
                Err(e) => break e,
            }
        };
        assert!(h.size() <= MAX_TYPE_SIZE && h.depth() < 20);
        let HeadingError::TooLarge { size } = err else {
            panic!("{err:?}")
        };
        assert_eq!(size, 1 + 2 * (1 + h.size()));
        assert!(err.to_string().ends_with("larger than the 65536 allowed"));
    }

    #[test]
    fn depth_follows_the_deepest_attribute() {
        let deep = nested(3).unwrap();
        let h = heading(&[("a", IntType::I8.into()), ("b", deep)]).unwrap();
        assert_eq!(h.depth(), 4);
    }
}
