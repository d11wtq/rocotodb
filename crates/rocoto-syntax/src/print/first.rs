// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! What an expression's text begins with, as the printer writes it.
//!
//! Some words mean more where they begin a form, so the printer must know
//! what its text will begin with before it writes it:
//!
//! ```text
//!   - 1.abs()        a `-` before a literal would be the literal's (§2)
//!   ...`except` { }  `except {` after `...` leaves names out (§6.3)
//!   ({ a; }) - 1     a block begins a statement, and ends it (§10)
//! ```
//!
//! An infix form's text begins with its left operand's, and a postfix
//! form's with its base's, unless the printer puts that in parentheses.
//! A prefix form's text begins with its operator.

use super::clause::base_needs_parentheses;
use super::expr::{
    callee_needs_parentheses, ends_in_clause_brace, is_value_needs_parentheses,
    lhs_needs_parentheses, prec,
};
use crate::ast::{Expr, ExprKind, Prec};

/// Whether `test` holds for `e`, or for what its text begins with, and so
/// on.
pub fn begins_with(e: &Expr, test: impl Fn(&Expr) -> bool) -> bool {
    leading(e, test).is_some()
}

/// The first of `e`, what its text begins with, and so on, for which
/// `test` holds.
pub fn leading(e: &Expr, test: impl Fn(&Expr) -> bool) -> Option<&Expr> {
    let mut e = e;
    loop {
        if test(e) {
            return Some(e);
        }
        e = first(e)?;
    }
}

/// The operand whose text begins `e`'s, if one does.
fn first(e: &Expr) -> Option<&Expr> {
    match &e.kind {
        ExprKind::Binary { op, lhs, .. } => (!lhs_needs_parentheses(*op, lhs)).then_some(lhs),
        ExprKind::Is { value, .. } => (!is_value_needs_parentheses(value)).then_some(value),
        ExprKind::Call(c) => (!callee_needs_parentheses(&c.callee)).then_some(&c.callee),
        ExprKind::Field(f) => bare(&f.base),
        ExprKind::MethodCall(m) => bare(&m.receiver),
        ExprKind::Index(i) => bare(&i.base),
        ExprKind::BraceForm(b) if ends_in_clause_brace(&b.base) => Some(&b.base),
        ExprKind::BraceForm(b) => bare(&b.base),
        ExprKind::Clause(c) => (!base_needs_parentheses(&c.base)).then_some(&c.base),
        _ => None,
    }
}

/// `base`, if a postfix form writes it without parentheses.
fn bare(base: &Expr) -> Option<&Expr> {
    (prec(base) >= Prec::Postfix).then_some(base)
}
