//! Scalar types, values, headings and tuples.
//!
//! Following the relational model (and unlike SQL) there are no nulls, and a
//! heading is a *set* of attributes: attribute order carries no meaning. We
//! store headings in a `BTreeMap` so that every heading has one canonical
//! attribute order, which storage and execution rely on.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The built-in scalar types supported by the proof of concept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScalarType {
    Integer,
    Char,
    Boolean,
}

impl fmt::Display for ScalarType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ScalarType::Integer => "INTEGER",
            ScalarType::Char => "CHAR",
            ScalarType::Boolean => "BOOLEAN",
        })
    }
}

/// A scalar value. Values are totally ordered so they can be used as keys.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Value {
    Integer(i64),
    Char(String),
    Boolean(bool),
}

impl Value {
    pub fn scalar_type(&self) -> ScalarType {
        match self {
            Value::Integer(_) => ScalarType::Integer,
            Value::Char(_) => ScalarType::Char,
            Value::Boolean(_) => ScalarType::Boolean,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Integer(i) => write!(f, "{i}"),
            Value::Char(s) => write!(f, "{s:?}"),
            Value::Boolean(true) => f.write_str("TRUE"),
            Value::Boolean(false) => f.write_str("FALSE"),
        }
    }
}

/// A heading: a set of attribute names, each with a type.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Heading(BTreeMap<String, ScalarType>);

impl Heading {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an attribute, returning `false` if the name was already present.
    pub fn insert(&mut self, name: impl Into<String>, ty: ScalarType) -> bool {
        use std::collections::btree_map::Entry;
        match self.0.entry(name.into()) {
            Entry::Vacant(e) => {
                e.insert(ty);
                true
            }
            Entry::Occupied(_) => false,
        }
    }

    pub fn get(&self, name: &str) -> Option<ScalarType> {
        self.0.get(name).copied()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn remove(&mut self, name: &str) -> Option<ScalarType> {
        self.0.remove(name)
    }

    /// Attributes in canonical (sorted) order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, ScalarType)> {
        self.0.iter().map(|(k, v)| (k.as_str(), *v))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Position of an attribute in canonical order.
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.0.keys().position(|k| k == name)
    }
}

impl fmt::Display for Heading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("{")?;
        for (i, (name, ty)) in self.iter().enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            write!(f, " {name} {ty}")?;
        }
        f.write_str(" }")
    }
}

impl FromIterator<(String, ScalarType)> for Heading {
    fn from_iter<I: IntoIterator<Item = (String, ScalarType)>>(iter: I) -> Self {
        Heading(iter.into_iter().collect())
    }
}

/// A tuple whose values are in the canonical attribute order of some heading.
///
/// Tuples do not carry their heading; whoever holds a `Tuple` also knows
/// which heading it belongs to (a relvar definition or a query result).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Tuple(pub Vec<Value>);
