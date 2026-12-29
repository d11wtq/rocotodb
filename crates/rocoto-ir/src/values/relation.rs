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
//! A relation also records its size, its heading's plus its rows', and
//! refuses to grow past [`crate::values::MAX_VALUE_SIZE`]
//! ([`crate::values::value`] explains why).
//!
//! This is the representation of the reference interpreter and of
//! constants: one value, all in memory. Execution never builds one of
//! these for a relvar or a query's result. It streams Arrow batches, and
//! keeps relations sets in other ways: a relvar holds one tuple per key,
//! and lowering removes duplicates where an operator can make them
//! (ARCHITECTURE.md).

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use crate::types::Heading;
use crate::values::{MAX_VALUE_SIZE, Row, Tuple, ValueTooLarge};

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
    /// Its heading's size, plus its rows'. A function of the rest, so it
    /// is last.
    size: u64,
}

impl Relation {
    /// The relation of `heading` with no tuples.
    pub fn empty(heading: Heading) -> Self {
        let size = heading.size();
        Relation {
            heading,
            body: Arc::default(),
            size,
        }
    }

    /// The relation of `heading` with these tuples, each kept once, or an
    /// error if one has another heading or they are too large together.
    pub fn new(
        heading: Heading,
        tuples: impl IntoIterator<Item = Tuple>,
    ) -> Result<Self, RelationError> {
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
        let (_, row, size) = Tuple::empty().into_parts();
        Arc::make_mut(&mut dee.body).insert(row);
        dee.size += size;
        dee
    }

    /// `DUM`: no attributes and no tuples. It acts as `false`: `r join DUM`
    /// is empty (§5).
    pub fn dum() -> Self {
        Relation::empty(Heading::empty())
    }

    /// Adds `tuple`, and says whether it was new. A tuple it already has
    /// changes nothing. It is an error if the tuple's heading is not the
    /// relation's, or if adding it would make the relation too large.
    pub fn insert(&mut self, tuple: Tuple) -> Result<bool, RelationError> {
        let (heading, row, size) = tuple.into_parts();
        if heading != self.heading {
            return Err(RelationError::HeadingMismatch {
                expected: self.heading.clone(),
                found: heading,
            });
        }
        if self.body.contains(&row) {
            return Ok(false);
        }
        let grown = self.size.saturating_add(size);
        if grown > MAX_VALUE_SIZE {
            return Err(RelationError::TooLarge(ValueTooLarge { size: grown }));
        }
        Arc::make_mut(&mut self.body).insert(row);
        self.size = grown;
        Ok(true)
    }

    /// Its heading.
    pub fn heading(&self) -> &Heading {
        &self.heading
    }

    /// How many tuples it has: its *cardinality*.
    pub fn len(&self) -> usize {
        self.body.len()
    }

    /// The work a walk over it does: its heading's size, plus its rows'
    /// ([`crate::values::value`]).
    pub fn size(&self) -> u64 {
        self.size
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

/// Why a tuple could not be added to a relation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelationError {
    /// The tuple's heading was not the relation's.
    HeadingMismatch {
        /// The relation's heading.
        expected: Heading,
        /// The tuple's heading.
        found: Heading,
    },
    /// The relation would be larger than [`MAX_VALUE_SIZE`].
    TooLarge(ValueTooLarge),
}

impl fmt::Display for RelationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RelationError::HeadingMismatch { expected, found } => write!(
                f,
                "a tuple with heading `{found}` cannot be in a relation with heading `{expected}`"
            ),
            RelationError::TooLarge(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RelationError {}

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
        // A tuple it already has adds nothing to its size, so inserting
        // one never fails for size.
        assert_eq!(r.size(), 3 + 1); // the heading `{ n: i64 }`, one value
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
        assert_eq!((dee.size(), dum.size()), (1, 1));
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
