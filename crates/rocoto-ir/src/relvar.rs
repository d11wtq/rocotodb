// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Relvars: a relation-valued variable's heading and keys (§9).
//!
//! A relvar holds a relation, and its keys say which of its attributes
//! tell its tuples apart. A foreign key says where else those values
//! must be found:
//!
//! ```text
//!   let sp: relation { sno: sno, pno: pno, qty: qty }
//!     key { sno, pno }                     no two tuples share both
//!     foreign key { sno } in s             each sno is one of s's
//!
//!   RelvarDef { sp, { pno, qty, sno },
//!     keys: [ { pno, sno } ], foreign keys: [ { sno } in s ] }
//! ```
//!
//! A key is a set of names, so it is held sorted, as a heading is, and
//! `key { pno, sno }` is `key { sno, pno }`. What [`RelvarDef::new`]
//! refuses, the spec refuses (§9):
//!
//! - a key attribute the heading doesn't have, or one named twice;
//! - a key that holds another, as `key { a, b }` does `key { a }`, or
//!   one declared twice: a key is irreducible;
//! - a key that holds a relation, in its type at any depth, as keys
//!   are stored in order and a relation has none;
//! - no key written, where the whole heading, the default, holds one.
//!
//! The same goes for a foreign key's attributes, in this relvar. Whether
//! the target is a relvar, with those attributes holding one of its
//! keys, is for the checker, which has the catalog. So is whether a declared type in a
//! key holds a relation: the IR sees only its name.

use std::fmt;
use std::sync::Arc;

use crate::name::Name;
use crate::qualified::QualifiedName;
use crate::types::{Heading, Type};

/// The most keys and foreign keys one relvar can declare. Checking that
/// no key holds another compares every pair, so this bounds that work.
pub const MAX_KEYS: usize = 64;

/// A key: a set of attribute names, sorted.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    names: Arc<[Name]>,
}

impl Key {
    /// Its attribute names, sorted.
    pub fn names(&self) -> &[Name] {
        &self.names
    }

    /// Whether every name in `other` is in this one.
    pub fn holds(&self, other: &Key) -> bool {
        other
            .names
            .iter()
            .all(|n| self.names.binary_search(n).is_ok())
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.names.is_empty() {
            return f.write_str("{}");
        }
        f.write_str("{ ")?;
        for (i, n) in self.names.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            n.fmt(f)?;
        }
        f.write_str(" }")
    }
}

/// A foreign key: attributes whose values must be those of a tuple of
/// `target`, and which hold one of its keys, so they name one tuple.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ForeignKey {
    /// The attributes, in this relvar and in the target.
    pub key: Key,
    /// The relvar or view they must be found in.
    pub target: QualifiedName,
}

/// A key as declared: its attribute names, in the order written, and
/// the target, if it is a foreign key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyDecl {
    /// The attribute names.
    pub names: Vec<Name>,
    /// For a foreign key, the relvar its values must be found in.
    pub foreign: Option<QualifiedName>,
}

/// A relvar: its name, heading, keys and foreign keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelvarDef {
    name: QualifiedName,
    heading: Heading,
    keys: Vec<Key>,
    foreign: Vec<ForeignKey>,
}

impl RelvarDef {
    /// The relvar `name`, holding relations of `heading`, with `keys` as
    /// declared, in order. With no key, the whole heading is its key.
    ///
    /// ```
    /// use rocoto_ir::relvar::{KeyDecl, RelvarDef};
    /// use rocoto_ir::{Heading, ScalarType, Type};
    ///
    /// let i32 = || Type::Scalar(ScalarType::Int(rocoto_ir::types::IntType::I32));
    /// let h = Heading::new([("sno".into(), i32()), ("pno".into(), i32())]).unwrap();
    /// let keys = [
    ///     KeyDecl { names: vec!["sno".into(), "pno".into()], foreign: None },
    ///     KeyDecl { names: vec!["sno".into()], foreign: Some("s".into()) },
    /// ];
    /// let sp = RelvarDef::new("sp".into(), h.clone(), keys).unwrap();
    /// assert_eq!(
    ///     sp.to_string(),
    ///     "let sp: relation { pno: i32, sno: i32 } key { pno, sno } foreign key { sno } in s"
    /// );
    /// let all = RelvarDef::new("sp".into(), h, []).unwrap();
    /// assert_eq!(all.keys()[0].to_string(), "{ pno, sno }");
    /// ```
    pub fn new(
        name: QualifiedName,
        heading: Heading,
        keys: impl IntoIterator<Item = KeyDecl>,
    ) -> Result<Self, RelvarDefError> {
        let mut def = RelvarDef {
            name,
            heading,
            keys: Vec::new(),
            foreign: Vec::new(),
        };
        // Where each of `def.keys` was written, among all the keys.
        let mut written = Vec::new();
        for (at, decl) in keys.into_iter().enumerate() {
            let error = |kind| RelvarDefError { at: Some(at), kind };
            if at >= MAX_KEYS {
                return Err(error(RelvarDefErrorKind::TooMany));
            }
            let key = def.key(decl.names).map_err(error)?;
            match decl.foreign {
                None => {
                    if def.keys.contains(&key) {
                        return Err(error(RelvarDefErrorKind::DuplicateKey));
                    }
                    def.keys.push(key);
                    written.push(at);
                }
                Some(target) => {
                    let fk = ForeignKey { key, target };
                    if def.foreign.contains(&fk) {
                        return Err(error(RelvarDefErrorKind::DuplicateKey));
                    }
                    def.foreign.push(fk);
                }
            }
        }
        if def.keys.is_empty() {
            let whole = def.heading.iter().map(|a| a.name.clone()).collect();
            let kind = |k| RelvarDefError { at: None, kind: k };
            def.keys.push(def.key(whole).map_err(kind)?);
        }
        // Each key against each other: at most `MAX_KEYS` squared.
        for (i, key) in def.keys.iter().enumerate() {
            if let Some(j) = def.keys.iter().position(|k| k != key && key.holds(k)) {
                // Both were written, as a default key is the only one.
                let kind = RelvarDefErrorKind::Reducible {
                    smaller: written[j],
                };
                return Err(RelvarDefError {
                    at: Some(written[i]),
                    kind,
                });
            }
        }
        Ok(def)
    }

    /// `names` as a key of this relvar's heading, or why it can't be one.
    fn key(&self, mut names: Vec<Name>) -> Result<Key, RelvarDefErrorKind> {
        for n in &names {
            let Some(a) = self.heading.get(n.as_str()) else {
                return Err(RelvarDefErrorKind::UnknownAttribute { name: n.clone() });
            };
            if holds_relation(&a.ty) {
                return Err(RelvarDefErrorKind::RelationInKey { name: n.clone() });
            }
        }
        names.sort();
        if let Some(w) = names.windows(2).find(|w| w[0] == w[1]) {
            return Err(RelvarDefErrorKind::DuplicateAttribute { name: w[0].clone() });
        }
        Ok(Key {
            names: names.into(),
        })
    }

    /// Its name.
    pub fn name(&self) -> &QualifiedName {
        &self.name
    }

    /// The heading of the relations it holds.
    pub fn heading(&self) -> &Heading {
        &self.heading
    }

    /// Its keys, in the order declared: at least one.
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// Its foreign keys, in the order declared.
    pub fn foreign_keys(&self) -> &[ForeignKey] {
        &self.foreign
    }
}

/// Whether a value of `ty` can hold a relation, at any depth.
fn holds_relation(ty: &Type) -> bool {
    match ty {
        Type::Scalar(_) | Type::Named(_) => false,
        Type::Relation(_) => true,
        Type::Tuple(h) => h.iter().any(|a| holds_relation(&a.ty)),
        Type::Array(e) | Type::Option(e) => holds_relation(e.ty()),
    }
}

impl fmt::Display for RelvarDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "let {}: relation {}", self.name, self.heading)?;
        for k in &self.keys {
            write!(f, " key {k}")?;
        }
        for fk in &self.foreign {
            write!(f, " foreign key {} in {}", fk.key, fk.target)?;
        }
        Ok(())
    }
}

/// Why a relvar could not be made, and at which key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelvarDefError {
    /// The key's place among the keys as declared, foreign keys too, or
    /// `None` for the whole heading, where no key was declared.
    pub at: Option<usize>,
    /// What was wrong.
    pub kind: RelvarDefErrorKind,
}

/// What was wrong with a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelvarDefErrorKind {
    /// It names an attribute the heading doesn't have.
    UnknownAttribute {
        /// The name.
        name: Name,
    },
    /// It names an attribute twice.
    DuplicateAttribute {
        /// The name.
        name: Name,
    },
    /// It names an attribute whose type holds a relation.
    RelationInKey {
        /// The attribute.
        name: Name,
    },
    /// The same key, or foreign key, was declared before.
    DuplicateKey,
    /// It holds every attribute of another key, at `smaller`.
    Reducible {
        /// The other key's place among the keys as declared.
        smaller: usize,
    },
    /// More than [`MAX_KEYS`] keys and foreign keys.
    TooMany,
}

impl fmt::Display for RelvarDefErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownAttribute { name } => write!(f, "the relvar has no attribute `{name}`"),
            Self::DuplicateAttribute { name } => write!(f, "`{name}` is named twice in one key"),
            Self::RelationInKey { name } => {
                write!(f, "`{name}` holds a relation, so it can't be part of a key")
            }
            Self::DuplicateKey => f.write_str("this key is declared twice"),
            Self::Reducible { .. } => f.write_str(
                "this key holds every attribute of a smaller one, which already tells \
                 tuples apart; a key is irreducible",
            ),
            Self::TooMany => write!(f, "a relvar can have at most {MAX_KEYS} keys"),
        }
    }
}
