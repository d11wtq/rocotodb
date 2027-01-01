// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! `break`, `continue` and `return`, and the one place a `return` needs
//! parentheses: where something follows it (§6.3).
//!
//! A `return`'s operand reaches as far to the right as it can, so what
//! comes after it is its operand's, not the `return`'s parent's. Written
//! as the last operand of a left operand, it would take in the rest:
//!
//! ```text
//!   Add(Mul(a, Return(b)), c)     a * (return b) + c
//!   Add(a, Mul(b, Return(c)))     a + b * return c      nothing follows
//!   Sub(Return, 1)                (return) - 1          `-` could begin a value
//!   Spread(Return, except { a })  ...(return) except { a }
//! ```
//!
//! So before a left operand is written, the printer walks down its right
//! side, through what it would write without parentheses, and marks the
//! `return` it ends in, if that one would go on. Only that `return` is
//! put in parentheses, not the whole operand, for the reason
//! [`super::stmt`] gives for a block that begins a statement: a pair is a
//! level (§6.3), and around more of the tree it could print a tree at the
//! limit as text past it.

use std::cell::Cell;
use std::fmt::{self, Write};

use super::expr::{operand_needs_parentheses, rhs_needs_parentheses, write};
use super::scoped;
use crate::ast::{BinaryOp, Expr, ExprKind};

thread_local! {
    /// The `return` that [`followed`] is to write in parentheses.
    static TRAIL: Cell<*const Expr> = const { Cell::new(std::ptr::null()) };
}

/// Writes the `break`, `continue` or `return` `e`.
pub fn jump(out: &mut impl Write, e: &Expr) -> fmt::Result {
    match &e.kind {
        ExprKind::Break => out.write_str("break"),
        ExprKind::Continue => out.write_str("continue"),
        ExprKind::Return(Some(value)) => {
            out.write_str("return ")?;
            write(out, value)
        }
        _ => out.write_str("return"),
    }
}

/// What follows an operand, as far as a `return` it ends in cares.
#[derive(Clone, Copy)]
pub struct Follower {
    /// Whether it goes on with the expression: an operator or `is`,
    /// which a `return v` would take into `v`.
    pub continues: bool,
    /// Whether it could begin a value, which a bare `return` would take.
    pub begins: bool,
}

/// Runs `f`, which writes `e` without parentheses, with the `return` that
/// `e` ends in marked, if `next`, which follows `e`, would be read as
/// part of it.
pub fn followed(e: &Expr, next: Follower, f: impl FnOnce() -> fmt::Result) -> fmt::Result {
    match trailing(e, next) {
        Some(last) => scoped::with(&TRAIL, std::ptr::from_ref(last), f),
        None => f(),
    }
}

/// Whether `e` is the `return` that [`followed`] marked. The mark stays
/// until the operand is written, since each node is written once.
pub fn is_trail(e: &Expr) -> bool {
    TRAIL.with(|t| std::ptr::eq(t.get(), e))
}

/// What follows the left operand of `op`. Its token begins a value if
/// it is `-`, or a word, which reads as a name.
pub fn operator(op: BinaryOp) -> Follower {
    let begins = matches!(
        op,
        BinaryOp::Sub
            | BinaryOp::Join
            | BinaryOp::LeftJoin
            | BinaryOp::FullJoin
            | BinaryOp::Compose
    );
    Follower {
        continues: true,
        begins,
    }
}

/// The `return` that `e`'s text ends in, if it is to be marked.
fn trailing(mut e: &Expr, next: Follower) -> Option<&Expr> {
    loop {
        match &e.kind {
            ExprKind::Return(Some(_)) if next.continues => return Some(e),
            // It takes nothing that follows, but its value's end is
            // followed by the same.
            ExprKind::Return(Some(value)) => e = value,
            ExprKind::Return(None) => return next.begins.then_some(e),
            ExprKind::Binary { op, rhs, .. } if !rhs_needs_parentheses(*op, rhs) => e = rhs,
            ExprKind::Unary { op, operand } if !operand_needs_parentheses(*op, operand) => {
                e = operand
            }
            _ => return None,
        }
    }
}
