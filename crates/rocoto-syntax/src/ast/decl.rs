// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Type declarations (§3.2, §3.5).
//!
//! ```text
//!   stored type qty = i32 where self >= 0 derives { ordered } default qty(0);
//!
//!   TypeDecl { stored, qty, i32, where: self >= 0, derives [ordered],
//!              default: qty(0) }
//!
//!   type pair<T> = tuple { left: T, right: T };
//!
//!   TypeDecl { pair, params [T], tuple { left: T, right: T } }
//! ```
//!
//! A type is a base type, restricted by its `where` if it has one, in
//! which `self` is the value. `derives` asks for the obvious
//! implementation of each protocol (§3.6), and `default` gives the value
//! a relvar's attribute of the type starts with.

use rocoto_ir::Span;

use super::{Expr, Ident, Path, Type};

/// `type name<T> = base where e derives { p } default d`.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeDecl {
    /// Whether it was written `stored`: in the catalog (§9).
    pub stored: bool,
    /// The name declared, which can be a path (§12.1).
    pub name: Path,
    /// Where the name was written.
    pub name_span: Span,
    /// Its type parameters, in `<…>`: none if there were no `<…>`.
    pub params: Vec<TypeParam>,
    /// The base type.
    pub base: Type,
    /// The `where` that restricts it, if written.
    pub restriction: Option<Expr>,
    /// The protocols in its `derives { … }`, in order.
    pub derives: Vec<Path>,
    /// Its `default`, if written.
    pub default: Option<Expr>,
}

/// A type parameter: `T`, or `T: ordered + numeric`, or `S: shape`
/// (§3.5).
#[derive(Clone, Debug, PartialEq)]
pub struct TypeParam {
    /// Its name.
    pub name: Ident,
    /// What it must implement, or `shape`, in order.
    pub bounds: Vec<Path>,
}

impl TypeDecl {
    /// Its expressions: the `where`, then the default.
    pub fn exprs(&self) -> Vec<&Expr> {
        self.restriction.iter().chain(&self.default).collect()
    }

    /// Whether `other` is the same but for its expressions and where
    /// each part was written.
    pub fn same_shape(&self, other: &TypeDecl) -> bool {
        self.stored == other.stored
            && self.name == other.name
            && self.params.len() == other.params.len()
            && (self.params.iter().zip(&other.params))
                .all(|(a, b)| a.name.name == b.name.name && a.bounds == b.bounds)
            && self.base.same_tree(&other.base)
            && self.restriction.is_some() == other.restriction.is_some()
            && self.derives == other.derives
            && self.default.is_some() == other.default.is_some()
    }
}
