// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Relation values: a heading and a set of tuples of it (§3.3, §5).
//!
//! A relation is a *set*: it holds each tuple once, and in no order. Both
//! are what make it a relation and not a table. Inserting a tuple it
//! already has changes nothing, and two relations are equal when they
//! hold the same tuples, however they were built.
//!
//! All of a relation's tuples share its heading, so it stores only their
//! rows ([`crate::values::Row`]), in a `BTreeSet`:
//!
//! ```text
//!   Relation
//!   ├── heading   [ city: str, sno: str ]
//!   └── body      { ["London", "S1"],        a set of rows, kept sorted,
//!                   ["Paris",  "S2"] }       so equal relations are
//!                                            equal sets
//! ```
//!
//! A sorted set makes the set's order canonical, so equality, ordering
//! and hashing of relations work, and a relation can be an attribute of
//! a tuple in another relation. The body sits behind an `Arc`, so copying
//! a relation is cheap, and changing a copy copies the set only then.
//!
//! This is the representation of the reference interpreter and of
//! constants: one value, all in memory. Execution streams Arrow batches
//! instead, and never builds one of these for a relvar.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use crate::types::Heading;
use crate::values::{Row, Tuple};

/// A relation value.
///
/// ```
/// use rocoto_ir::values::{IntValue, Relation, Tuple, Value};
///
/// let t = |n| Tuple::from_pairs([("n".into(), Value::from(IntValue::I64(n)))]).unwrap();
/// let r = Relation::new(t(1).heading().clone(), [t(2), t(1), t(2)]).unwrap();
/// assert_eq!(r.len(), 2);                      // the second t(2) is the same tuple
/// assert!(r.contains(&t(1)));
/// assert_eq!(r.iter().next(), Some(t(1)));     // in canonical order
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Relation {
    heading: Heading,
    body: Arc<BTreeSet<Row>>,
}

impl Relation {
    /// The relation of `heading` with no tuples.
    pub fn empty(heading: Heading) -> Self {
        Relation {
            heading,
            body: Arc::default(),
        }
    }

    /// The relation of `heading` with these tuples, each kept once, or an
    /// error if one has another heading.
    pub fn new(
        heading: Heading,
        tuples: impl IntoIterator<Item = Tuple>,
    ) -> Result<Self, HeadingMismatch> {
        let mut relation = Relation::empty(heading);
        for tuple in tuples {
            relation.insert(tuple)?;
        }
        Ok(relation)
    }

    /// `DEE`: no attributes and one tuple, the empty one. It acts as
    /// `true` for relations: `r join DEE` is `r` (§5).
    pub fn dee() -> Self {
        let mut dee = Relation::empty(Heading::empty());
        Arc::make_mut(&mut dee.body).insert(Tuple::empty().into_parts().1);
        dee
    }

    /// `DUM`: no attributes and no tuples. It acts as `false`: `r join DUM`
    /// is empty (§5).
    pub fn dum() -> Self {
        Relation::empty(Heading::empty())
    }

    /// Adds `tuple`, and says whether it was new. A tuple it already has
    /// changes nothing. It is an error if the tuple's heading is not the
    /// relation's.
    pub fn insert(&mut self, tuple: Tuple) -> Result<bool, HeadingMismatch> {
        let (heading, row) = tuple.into_parts();
        if heading != self.heading {
            return Err(HeadingMismatch {
                expected: self.heading.clone(),
                found: heading,
            });
        }
        Ok(Arc::make_mut(&mut self.body).insert(row))
    }

    /// Its heading.
    pub fn heading(&self) -> &Heading {
        &self.heading
    }

    /// How many tuples it has: its *cardinality*.
    pub fn len(&self) -> usize {
        self.body.len()
    }

    /// Whether it has no tuples.
    pub fn is_empty(&self) -> bool {
        self.body.is_empty()
    }

    /// Whether it has `tuple`.
    pub fn contains(&self, tuple: &Tuple) -> bool {
        tuple.heading() == &self.heading && self.body.contains(tuple.row())
    }

    /// Its tuples, in canonical order.
    pub fn iter(&self) -> impl Iterator<Item = Tuple> + '_ {
        self.body
            .iter()
            .map(|row| Tuple::from_parts(self.heading.clone(), row.clone()))
    }
}

/// A tuple's heading was not the relation's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadingMismatch {
    /// The relation's heading.
    pub expected: Heading,
    /// The tuple's heading.
    pub found: Heading,
}

impl fmt::Display for HeadingMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a tuple with heading `{}` cannot be in a relation with heading `{}`",
            self.found, self.expected
        )
    }
}

impl std::error::Error for HeadingMismatch {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::{IntValue, Value};

    fn t(name: &str, n: i64) -> Tuple {
        Tuple::from_pairs([(name.into(), Value::from(IntValue::I64(n)))]).unwrap()
    }

    #[test]
    fn inserting_a_tuple_twice_keeps_it_once() {
        let mut r = Relation::empty(t("n", 0).heading().clone());
        assert!(r.is_empty());
        assert_eq!(r.insert(t("n", 1)), Ok(true));
        assert_eq!(r.insert(t("n", 1)), Ok(false));
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn a_tuple_of_another_heading_is_refused() {
        let mut r = Relation::empty(t("n", 0).heading().clone());
        let err = r.insert(t("m", 1)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a tuple with heading `{ m: i64 }` cannot be in a relation with heading `{ n: i64 }`"
        );
        assert!(!r.contains(&t("m", 1)));
        assert!(Relation::new(r.heading().clone(), [t("m", 1)]).is_err());
    }

    #[test]
    fn dee_has_one_tuple_and_dum_none() {
        let (dee, dum) = (Relation::dee(), Relation::dum());
        assert_eq!(dee.len(), 1);
        assert!(dee.contains(&Tuple::empty()));
        assert!(dum.is_empty() && dum.heading().is_empty());
        assert_ne!(dee, dum);
    }

    #[test]
    fn changing_a_copy_leaves_the_original() {
        let original = Relation::new(t("n", 0).heading().clone(), [t("n", 1)]).unwrap();
        let mut copy = original.clone();
        copy.insert(t("n", 2)).unwrap();
        assert_eq!((original.len(), copy.len()), (1, 2));
    }
}
