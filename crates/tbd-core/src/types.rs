//! Scalar types, values, headings and tuples.
//!
//! Following the relational model (and unlike SQL) there are no nulls, and a
//! heading is a *set* of attributes: attribute order carries no meaning. We
//! store headings in a `BTreeMap` so that every heading has one canonical
//! attribute order, which storage and execution rely on.
//!
//! A user-defined type has one possible representation (possrep): named
//! components, each of some type. Its values are the tuples of component
//! values, in declaration order:
//!
//! ```text
//!   TYPE POINT POSSREP { X INTEGER, Y INTEGER };
//!
//!   ScalarType::User(POINT { X INTEGER, Y INTEGER })
//!   Value::Possrep([Integer(1), Integer(2)])        -- POINT(1, 2)
//! ```
//!
//! PoC shortcut: a user-defined type carries its components wherever it
//! goes, so storage and execution never look types up. That is sound only
//! while types cannot be altered or dropped.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// A scalar type: built in, or user-defined.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScalarType {
    Integer,
    Char,
    Boolean,
    User(Box<UserType>),
}

/// A user-defined type with a single possrep.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UserType {
    pub name: String,
    /// Components in declaration order: the selector's parameter order.
    pub components: Vec<(String, ScalarType)>,
}

impl UserType {
    pub fn component(&self, name: &str) -> Option<&ScalarType> {
        self.components
            .iter()
            .find(|(c, _)| c == name)
            .map(|(_, t)| t)
    }

    /// How many components it holds, counted through nested types.
    pub fn size(&self) -> usize {
        self.components
            .iter()
            .map(|(_, t)| match t {
                ScalarType::User(u) => 1 + u.size(),
                _ => 1,
            })
            .sum()
    }
}

impl fmt::Display for ScalarType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ScalarType::Integer => "INTEGER",
            ScalarType::Char => "CHAR",
            ScalarType::Boolean => "BOOLEAN",
            ScalarType::User(t) => &t.name,
        })
    }
}

/// A scalar value. Values are totally ordered so they can be used as keys.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Value {
    Integer(i64),
    Char(String),
    Boolean(bool),
    /// A value of a user-defined type: its components in declaration order.
    /// It does not know its type, which the heading it belongs to does.
    Possrep(Vec<Value>),
}

impl Value {
    /// The type of a literal: `None` for a value of a user-defined type,
    /// which can be written only with its selector.
    pub fn literal_type(&self) -> Option<ScalarType> {
        match self {
            Value::Integer(_) => Some(ScalarType::Integer),
            Value::Char(_) => Some(ScalarType::Char),
            Value::Boolean(_) => Some(ScalarType::Boolean),
            Value::Possrep(_) => None,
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
            Value::Possrep(vs) => {
                f.write_str("(")?;
                for (i, v) in vs.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{v}")?;
                }
                f.write_str(")")
            }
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

    pub fn get(&self, name: &str) -> Option<&ScalarType> {
        self.0.get(name)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn remove(&mut self, name: &str) -> Option<ScalarType> {
        self.0.remove(name)
    }

    /// Attributes in canonical (sorted) order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &ScalarType)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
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
