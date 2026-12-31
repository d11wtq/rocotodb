// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types as written (§3).
//!
//! ```text
//!   i32, app::qty                     Named
//!   i32[]                             Array
//!   str?                              Optional: `option<str>` (§3.5)
//! ```
//!
//! Which names are types is the checker's to work out, so any name is a
//! `Named` type here.

use rocoto_ir::Span;

use super::Path;

/// A type, and where it was written.
#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    /// What it is.
    pub kind: TypeKind,
    /// Where it was written, without parentheses around it.
    pub span: Span,
}

/// What a type is.
#[derive(Clone, Debug, PartialEq)]
pub enum TypeKind {
    /// A name: `i32`, `app::qty`.
    Named(Path),
    /// `T[]`.
    Array(Box<Type>),
    /// `T?`.
    Optional(Box<Type>),
}

impl Type {
    /// The types directly in this one, in order.
    pub fn children(&self) -> Vec<&Type> {
        match &self.kind {
            TypeKind::Named(_) => Vec::new(),
            TypeKind::Array(t) | TypeKind::Optional(t) => vec![t],
        }
    }

    /// Whether `self` and `other` are the same type as written, wherever
    /// each was written.
    ///
    /// ```
    /// use rocoto_syntax::parse_type;
    ///
    /// let t = |s| parse_type(s).unwrap();
    /// assert!(t("a::b ?[]").same_tree(&t("((a::b)?)[]")));
    /// for (a, b) in [("a", "b"), ("a::b", "a"), ("a[]", "a?"), ("a[]", "b[]"), ("a?", "a")] {
    ///     assert!(!t(a).same_tree(&t(b)), "{a} {b}");
    /// }
    /// ```
    pub fn same_tree(&self, other: &Type) -> bool {
        crate::stack::guard(|| self.same_node(other))
    }

    /// The body of [`Type::same_tree`], for one node and what is under it.
    fn same_node(&self, other: &Type) -> bool {
        match (&self.kind, &other.kind) {
            (TypeKind::Named(p), TypeKind::Named(q)) => p == q,
            (TypeKind::Array(a), TypeKind::Array(b))
            | (TypeKind::Optional(a), TypeKind::Optional(b)) => a.same_tree(b),
            _ => false,
        }
    }
}
