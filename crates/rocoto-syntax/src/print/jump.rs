// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! `break`, `continue`, `return` and closures, and the one place a
//! `return` or a closure needs parentheses: where something follows it
//! (§6.3).
//!
//! A `return`'s operand, and a closure's body, reach as far to the right
//! as they can, so what comes after is theirs, not their parent's.
//! Written as the last operand of a left operand, one would take in the
//! rest:
//!
//! ```text
//!   Add(Mul(a, Return(b)), c)     a * (return b) + c
//!   Add(a, Mul(b, Return(c)))     a + b * return c      nothing follows
//!   Sub(Return, 1)                (return) - 1          `-` could begin a value
//!   Spread(Return, except { a })  ...(return) except { a }
//!   Add(Closure(x, x), 1)         (|x| x) + 1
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
use super::{clause, control, pattern, scoped, ty};
use crate::ast::{BinaryOp, ClauseKind, Closure, Expr, ExprKind};

thread_local! {
    /// The `return` or closure that [`followed`] is to write in parentheses.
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
        ExprKind::Closure(c) => closure(out, c),
        _ => out.write_str("return"),
    }
}

/// Writes the closure `c`. Its parameters are between `|`s, so out of a
/// head, and one that is an alternative is in parentheses.
fn closure(out: &mut impl Write, c: &Closure) -> fmt::Result {
    out.write_char('|')?;
    control::in_head(false, || {
        for (i, param) in c.params.iter().enumerate() {
            if i > 0 {
                out.write_str(", ")?;
            }
            pattern::alternative(out, &param.pattern)?;
            if let Some(t) = &param.ty {
                out.write_str(": ")?;
                ty::write(out, t)?;
            }
        }
        Ok(())
    })?;
    out.write_str("| ")?;
    write(out, &c.body)
}

/// What follows an operand, as far as a `return` it ends in cares.
#[derive(Clone, Copy)]
pub struct Follower {
    /// Whether it goes on with the expression: an operator or `is`,
    /// which a `return v` would take into `v`.
    pub continues: bool,
    /// Whether it could begin a value, which a bare `return` would take.
    pub begins: bool,
    /// Whether it is `limit`, which an `order by` with none would take
    /// as its own, as in a `return`'s value.
    pub limit: bool,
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
/// it is `-`, `|`, which begins a closure, or a word, which reads as a
/// name.
pub fn operator(op: BinaryOp) -> Follower {
    let begins = matches!(
        op,
        BinaryOp::Sub
            | BinaryOp::Union
            | BinaryOp::Join
            | BinaryOp::LeftJoin
            | BinaryOp::FullJoin
            | BinaryOp::Compose
    );
    Follower {
        continues: true,
        begins,
        limit: false,
    }
}

/// The `return` or closure that `e`'s text ends in, if it is to be
/// marked, or the `order by` with no `limit` in its value, if `limit`
/// follows.
fn trailing(mut e: &Expr, next: Follower) -> Option<&Expr> {
    loop {
        match &e.kind {
            ExprKind::Return(Some(_)) | ExprKind::Closure(_) if next.continues => return Some(e),
            // It takes nothing that follows, but its value's end is
            // followed by the same.
            ExprKind::Return(Some(value)) => e = value,
            ExprKind::Closure(c) => e = &c.body,
            ExprKind::Return(None) => return next.begins.then_some(e),
            ExprKind::Binary { op, rhs, .. } if !rhs_needs_parentheses(*op, rhs) => e = rhs,
            // A clause ends in its last operand, if it has one, not in a
            // `}` of its own.
            ExprKind::Clause(c)
                if next.limit && matches!(&c.kind, ClauseKind::Order(o) if o.limit.is_none()) =>
            {
                return Some(e);
            }
            ExprKind::Clause(c) => match c.operands().last() {
                Some(p) if !clause::operand_needs_parentheses(p) => e = p,
                _ => return None,
            },
            ExprKind::Unary { op, operand } if !operand_needs_parentheses(*op, operand) => {
                e = operand
            }
            _ => return None,
        }
    }
}
