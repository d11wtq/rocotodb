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
}

impl Heading {
    /// The heading with these attributes, in any order, or an error naming
    /// an attribute that appears twice.
    pub fn new(
        attributes: impl IntoIterator<Item = (Name, Type)>,
    ) -> Result<Self, DuplicateAttribute> {
        let mut attributes: Vec<Attribute> = attributes
            .into_iter()
            .map(|(name, ty)| Attribute { name, ty })
            .collect();
        attributes.sort_by(|a, b| a.name.cmp(&b.name));
        if let Some(pair) = attributes.windows(2).find(|p| p[0].name == p[1].name) {
            return Err(DuplicateAttribute {
                name: pair[0].name.clone(),
            });
        }
        Ok(Heading {
            attributes: attributes.into(),
        })
    }

    /// The heading with no attributes: that of `()`, `DEE` and `DUM` (§5).
    pub fn empty() -> Self {
        Heading {
            attributes: Arc::new([]),
        }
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

/// Two attributes of one heading had the same name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateAttribute {
    /// The name given twice.
    pub name: Name,
}

impl fmt::Display for DuplicateAttribute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the attribute `{}` appears twice", self.name)
    }
}

impl std::error::Error for DuplicateAttribute {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{IntType, ScalarType};

    fn heading(attrs: &[(&str, Type)]) -> Result<Heading, DuplicateAttribute> {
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
        assert_eq!(err.name.as_str(), "a");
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
    }
}
