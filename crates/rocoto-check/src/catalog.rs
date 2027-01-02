// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The checker's catalog: what a script has declared so far (§9).
//!
//! The checker reads a script in order, and each declaration adds to the
//! catalog, so a later statement can name what an earlier one declared.
//! A type's entry keeps its definition, and what following the names in
//! it costs:
//!
//! ```text
//!   type t0 = tuple { a: i8 };               t0: depth 1, size 3
//!   type t1 = tuple { a: t0, b: t0 };        t1: depth 3, size 11
//!   type t2 = tuple { a: t1, b: t1 };        t2: depth 5, size 29
//! ```
//!
//! A definition counts a name as a name, so each of these is small. But
//! a walk that follows names to their definitions, as building an Arrow
//! schema will, does the work the expanded depth and size say, and that
//! doubles at each step. So each entry records them, counting what each
//! name it holds costs, with following a name a level deeper than what it
//! names, and an enum and a variant's fields a level each. The checker
//! refuses one past the IR's limits
//! (`MAX_TYPE_DEPTH`, `MAX_TYPE_SIZE`), as it would the same type written
//! out. No name leads back to the type that holds it: version 1 has no
//! recursive types (§3.5), so the checker refuses one as `type.cycle`,
//! in an enum as anywhere else, and following names always ends.
//!
//! Shortcut: stored declarations and the script's own go in one catalog,
//! and a name is its path as written, with no namespaces or `use` yet
//! (§12.1). The stored catalog in `rocoto-storage` comes later.

use std::collections::BTreeMap;

use rocoto_ir::relvar::RelvarDef;
use rocoto_ir::types::TypeDef;
use rocoto_ir::{Name, QualifiedName, Value};

use crate::error::CheckErrorKind;
use crate::types::TypeScope;

/// What has been declared so far.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    types: BTreeMap<QualifiedName, Declared>,
    relvars: BTreeMap<QualifiedName, RelvarDef>,
    consts: BTreeMap<QualifiedName, Value>,
}

/// A declared type: its definition, and the depth and size a walk that
/// follows the names in it sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    /// The definition.
    pub def: TypeDef,
    /// How deeply types nest in it, following names.
    pub depth: u32,
    /// The work a walk over it does, following names.
    pub size: u64,
}

impl Catalog {
    /// An empty catalog.
    pub fn new() -> Self {
        Self::default()
    }

    /// The type declared as `name`, if any.
    pub fn ty(&self, name: &QualifiedName) -> Option<&Declared> {
        self.types.get(name)
    }

    /// The relvar declared as `name`, if any. Types and relvars each
    /// have their own names, so this can share a type's.
    pub fn relvar(&self, name: &QualifiedName) -> Option<&RelvarDef> {
        self.relvars.get(name)
    }

    /// The constant declared as `name`, if any: its value.
    pub fn constant(&self, name: &QualifiedName) -> Option<&Value> {
        self.consts.get(name)
    }

    /// Why `name` can't name a new relvar or constant, if it already
    /// names one: relvars and constants share names, as both are values.
    pub(crate) fn value_named(&self, name: &QualifiedName) -> Option<CheckErrorKind> {
        let text = || name.to_string();
        if self.relvars.contains_key(name) {
            return Some(CheckErrorKind::DuplicateRelvar { name: text() });
        }
        if self.consts.contains_key(name) {
            return Some(CheckErrorKind::DuplicateConst { name: text() });
        }
        None
    }

    /// Adds the constant `name`, which must be new, with its value.
    pub(crate) fn add_const(&mut self, name: QualifiedName, value: Value) {
        self.consts.insert(name, value);
    }

    /// Adds `def`, under its name, which must be new.
    pub(crate) fn add_relvar(&mut self, def: RelvarDef) {
        self.relvars.insert(def.name().clone(), def);
    }

    /// Adds `declared`, under its definition's name, which must be new.
    pub(crate) fn add_type(&mut self, declared: Declared) {
        self.types.insert(declared.def.name().clone(), declared);
    }
}

impl TypeScope for Catalog {
    fn declared(&self, path: &[Name]) -> Option<QualifiedName> {
        let name = QualifiedName::new(path.iter().cloned())?;
        self.types.contains_key(&name).then_some(name)
    }
}
