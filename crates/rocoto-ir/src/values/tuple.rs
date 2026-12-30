// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Tuple values: one value for each attribute of a heading (§3.3, §5).
//!
//! A heading keeps its attributes sorted by name, so each has a fixed
//! position ([`Heading::position`]). A tuple holds its values in those
//! positions, as a plain list with no names in it, and shares its
//! heading with every other tuple of the same type:
//!
//! ```text
//!   { sno: "S1", status: 20, city: "London" }
//!
//!   heading  [ city: str,  sno: str,  status: i32 ]    shared, by Arc
//!   row      [ "London",   "S1",      20          ]    this tuple's
//! ```
//!
//! A relation stores only rows, since all of its tuples share one heading
//! ([`crate::values::Relation`]), and a [`Tuple`] is then just a row with
//! its heading put back.
//!
//! The constructors check every value's type against its attribute's, so
//! a `Tuple` always has the type its heading says. They also add up its
//! size, and refuse one past [`crate::values::MAX_VALUE_SIZE`]
//! ([`crate::values::value`] explains why).

use std::fmt;
use std::sync::Arc;

use crate::name::Name;
use crate::types::{Heading, HeadingError, Type};
use crate::values::{MAX_VALUE_SIZE, Value, ValueTooLarge};

/// A row: a tuple's values in its heading's order, without the heading.
pub type Row = Arc<[Value]>;

/// A tuple value.
///
/// ```
/// use rocoto_ir::values::{IntValue, ScalarValue, Tuple, Value};
///
/// let t = Tuple::from_pairs([
///     ("status".into(), Value::from(IntValue::I32(20))),
///     ("sno".into(), Value::from(ScalarValue::Str("S1".into()))),
/// ])
/// .unwrap();
/// assert_eq!(t.get("status"), Some(&Value::from(IntValue::I32(20))));
/// assert_eq!(t.heading().to_string(), "{ sno: str, status: i32 }");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tuple {
    heading: Heading,
    row: Row,
    /// The sizes of its values, added up. A function of the row, so it is
    /// last, and comparing it never decides an order.
    row_size: u64,
}

/// The sizes of a row's values, added up.
pub(crate) fn row_size(row: &[Value]) -> u64 {
    row.iter().fold(0, |sum, v| sum.saturating_add(v.size()))
}

/// The size of a row, or an error if a tuple of `heading` with it would be
/// too large.
fn checked_row_size(heading: &Heading, row: &[Value]) -> Result<u64, TupleError> {
    let size = row_size(row);
    let total = heading.size().saturating_add(size);
    if total > MAX_VALUE_SIZE {
        return Err(TupleError::TooLarge(ValueTooLarge { size: total }));
    }
    Ok(size)
}

impl Tuple {
    /// The tuple of `heading` with these values, given in the heading's
    /// order, or an error if there are too few or too many, or one has the
    /// wrong type.
    pub fn new(heading: Heading, values: impl Into<Row>) -> Result<Self, TupleError> {
        let row = values.into();
        if row.len() != heading.len() {
            return Err(TupleError::WrongCount {
                expected: heading.len(),
                found: row.len(),
            });
        }
        for (attribute, value) in heading.iter().zip(row.iter()) {
            let found = value.ty();
            if found != attribute.ty {
                return Err(TupleError::WrongType {
                    name: attribute.name.clone(),
                    expected: attribute.ty.clone(),
                    found,
                });
            }
        }
        let row_size = checked_row_size(&heading, &row)?;
        Ok(Tuple {
            heading,
            row,
            row_size,
        })
    }

    /// The tuple with these attributes, in any order, its heading taken
    /// from the values' types: the IR form of a literal such as
    /// `{ sno: "S1", status: 20 }`.
    pub fn from_pairs(pairs: impl IntoIterator<Item = (Name, Value)>) -> Result<Self, TupleError> {
        let mut pairs: Vec<(Name, Value)> = pairs.into_iter().collect();
        let heading = Heading::new(pairs.iter().map(|(n, v)| (n.clone(), v.ty())))?;
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        let row: Row = pairs.into_iter().map(|(_, v)| v).collect();
        let row_size = checked_row_size(&heading, &row)?;
        Ok(Tuple {
            heading,
            row,
            row_size,
        })
    }

    /// `()`, the tuple with no attributes: `DEE`'s one tuple (§5).
    pub fn empty() -> Self {
        Tuple {
            heading: Heading::empty(),
            row: Arc::new([]),
            row_size: 0,
        }
    }

    /// Its heading.
    pub fn heading(&self) -> &Heading {
        &self.heading
    }

    /// Its values, in its heading's order.
    pub fn row(&self) -> &Row {
        &self.row
    }

    /// The work a walk over it does: its heading's size, plus its values'
    /// sizes ([`crate::values::value`]).
    pub fn size(&self) -> u64 {
        self.heading.size().saturating_add(self.row_size)
    }

    /// The value of the attribute `name`, if it has one.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.heading.position(name).map(|i| &self.row[i])
    }

    /// Puts a heading back on a row known to match it. Only a relation,
    /// whose rows all passed [`Tuple::new`] or came from a tuple, calls
    /// this.
    pub(crate) fn from_parts(heading: Heading, row: Row) -> Self {
        let row_size = row_size(&row);
        Tuple {
            heading,
            row,
            row_size,
        }
    }

    /// Splits it into its heading, row and row size.
    pub(crate) fn into_parts(self) -> (Heading, Row, u64) {
        (self.heading, self.row, self.row_size)
    }
}

/// Why a tuple could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TupleError {
    /// The heading was not valid.
    Heading(HeadingError),
    /// There were not as many values as attributes.
    WrongCount {
        /// How many attributes the heading has.
        expected: usize,
        /// How many values were given.
        found: usize,
    },
    /// The tuple would be larger than [`MAX_VALUE_SIZE`].
    TooLarge(ValueTooLarge),
    /// A value's type was not its attribute's.
    WrongType {
        /// The attribute.
        name: Name,
        /// The attribute's type.
        expected: Type,
        /// The value's type.
        found: Type,
    },
}

impl From<HeadingError> for TupleError {
    fn from(e: HeadingError) -> Self {
        TupleError::Heading(e)
    }
}

impl fmt::Display for TupleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TupleError::Heading(e) => e.fmt(f),
            TupleError::TooLarge(e) => e.fmt(f),
            TupleError::WrongCount { expected, found } => {
                write!(
                    f,
                    "expected {expected} values, one per attribute, but found {found}"
                )
            }
            TupleError::WrongType {
                name,
                expected,
                found,
            } => write!(
                f,
                "the attribute `{name}` has type `{expected}`, not `{found}`"
            ),
        }
    }
}

impl std::error::Error for TupleError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{IntType, ScalarType};
    use crate::values::IntValue;

    fn int(n: i32) -> Value {
        IntValue::I32(n).into()
    }

    fn heading() -> Heading {
        Heading::new([
            ("a".into(), IntType::I32.into()),
            ("b".into(), ScalarType::Bool.into()),
        ])
        .unwrap()
    }

    #[test]
    fn new_takes_values_in_the_heading_s_order() {
        let t = Tuple::new(heading(), [int(1), true.into()]).unwrap();
        assert_eq!(t.get("a"), Some(&int(1)));
        assert_eq!(t.get("b"), Some(&Value::from(true)));
        assert_eq!(t.get("c"), None);
        assert_eq!(t.row().len(), 2);
    }

    #[test]
    fn new_refuses_the_wrong_count() {
        let err = Tuple::new(heading(), [int(1)]).unwrap_err();
        assert_eq!(
            err,
            TupleError::WrongCount {
                expected: 2,
                found: 1
            }
        );
        assert_eq!(
            err.to_string(),
            "expected 2 values, one per attribute, but found 1"
        );
    }

    #[test]
    fn new_refuses_a_value_of_the_wrong_type() {
        let err = Tuple::new(heading(), [true.into(), true.into()]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "the attribute `a` has type `i32`, not `bool`"
        );
    }

    #[test]
    fn from_pairs_sorts_and_refuses_a_repeated_name() {
        let t = Tuple::from_pairs([("b".into(), true.into()), ("a".into(), int(1))]).unwrap();
        assert_eq!(t, Tuple::new(heading(), [int(1), true.into()]).unwrap());
        let err = Tuple::from_pairs([("a".into(), int(1)), ("a".into(), int(2))]).unwrap_err();
        assert_eq!(err.to_string(), "the attribute `a` appears twice");
    }

    #[test]
    fn the_empty_tuple_has_the_empty_heading() {
        assert_eq!(Tuple::empty(), Tuple::from_pairs([]).unwrap());
        assert!(Tuple::empty().heading().is_empty());
        assert_eq!(Tuple::empty().size(), 1);
    }

    #[test]
    fn size_counts_the_heading_and_every_value() {
        // The heading is 5: itself, and 1 and 1 for each attribute.
        let t = Tuple::new(heading(), [int(1), true.into()]).unwrap();
        assert_eq!(t.size(), 5 + 2);
        // `{ t: tuple {...} }`: 1, then 1 and 5 for `t`, then t's 7.
        let outer = Tuple::from_pairs([("t".into(), t.into())]).unwrap();
        assert_eq!(outer.size(), (1 + 1 + 5) + 7);
    }
}
