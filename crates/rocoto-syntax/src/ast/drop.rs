// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Dropping a tree, one guarded level at a time.
//!
//! Rust drops a tree by recursion: dropping an [`Expr`] drops its
//! operands, which drop theirs, and so on down, one stack frame or more a
//! level. [`MAX_DEPTH`] bounds how deep that goes, but not how much
//! stack each level takes, which depends on the build. So dropping
//! follows the rule every other walk of a tree follows (see
//! `rocoto_ir::stack`): each level goes through [`stack::guard`].
//!
//! Every way a tree nests passes through an [`Expr`], a [`Type`] or a
//! [`Pattern`], so those three are enough. Each one's `drop` moves its
//! contents out, leaving a kind that owns nothing in their place, and
//! drops them inside the guard. What they hold drops there, and when it
//! reaches the next `Expr`, `Type` or `Pattern`, that one does the same.
//!
//! ```text
//!   drop(Expr)
//!   └── guard ── drop(Binary)
//!                ├── drop(Expr)  ── guard ── …
//!                └── drop(Expr)  ── guard ── …
//! ```
//!
//! The cost is a check of the stack per node, small beside freeing the
//! node. Another cost comes from Rust's own rules: a type that
//! implements `Drop` can't have its fields moved out, so code that takes
//! a node apart takes its `kind` with `into_kind`, which leaves the
//! placeholder behind.
//!
//! [`MAX_DEPTH`]: crate::parser::MAX_DEPTH

use std::mem;

use super::{Expr, ExprKind, Heading, Pattern, PatternKind, Type, TypeKind};
use rocoto_ir::stack;

impl Expr {
    /// What it is, taken out of it, since a type with `drop` can't be
    /// taken apart by moving its fields out.
    pub fn into_kind(mut self) -> ExprKind {
        mem::replace(&mut self.kind, ExprKind::SelfValue)
    }
}

impl Drop for Expr {
    fn drop(&mut self) {
        let kind = mem::replace(&mut self.kind, ExprKind::SelfValue);
        stack::guard(move || drop(kind));
    }
}

impl Type {
    /// What it is, taken out of it, as [`Expr::into_kind`] does.
    pub fn into_kind(mut self) -> TypeKind {
        mem::replace(&mut self.kind, empty_type())
    }
}

impl Drop for Type {
    fn drop(&mut self) {
        let kind = mem::replace(&mut self.kind, empty_type());
        stack::guard(move || drop(kind));
    }
}

/// `tuple {}`, which owns nothing.
fn empty_type() -> TypeKind {
    TypeKind::Tuple(Heading {
        entries: Vec::new(),
    })
}

impl Pattern {
    /// What it is, taken out of it, as [`Expr::into_kind`] does.
    pub fn into_kind(mut self) -> PatternKind {
        mem::replace(&mut self.kind, PatternKind::Wildcard)
    }
}

impl Drop for Pattern {
    fn drop(&mut self) {
        let kind = mem::replace(&mut self.kind, PatternKind::Wildcard);
        stack::guard(move || drop(kind));
    }
}
