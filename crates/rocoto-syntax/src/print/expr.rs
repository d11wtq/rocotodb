// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Expressions, with the fewest parentheses that keep their shape.
//!
//! An operand needs parentheses when it binds more loosely than the
//! operator it belongs to, or as loosely, on the side that operator
//! doesn't group toward (§6.3):
//!
//! ```text
//!   operator groups   left operand needs ( )   right operand needs ( )
//!   left (a - b)      looser                   as loose or looser
//!   right (a ?? b)    as loose or looser       looser
//!   not at all (<)    as loose or looser       as loose or looser
//! ```
//!
//! A prefix operator's operand needs them when it binds more loosely
//! than the prefix: `-(a + b)`, but `not a = b`. One more case: `-`
//! written directly before a literal is part of it (§2), so negating a
//! literal is written with a space, `- 1`, which keeps it a negation.

use std::fmt::{self, Write};

use super::name::name;
use crate::ast::{Assoc, Expr, ExprKind, Prec, UnaryOp};
use crate::stack;

/// `e` as text.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("((a + b)) * (c)").unwrap();
/// assert_eq!(print::expr(&e), "(a + b) * c");
/// ```
pub fn expr(e: &Expr) -> String {
    let mut out = String::new();
    // Writing to a `String` can't fail.
    let _ = write(&mut out, e);
    out
}

/// Writes `e` as text.
pub fn write(out: &mut impl Write, e: &Expr) -> fmt::Result {
    stack::guard(|| write_node(out, e))
}

/// The body of [`write`], for one node.
fn write_node(out: &mut impl Write, e: &Expr) -> fmt::Result {
    match &e.kind {
        ExprKind::Path(path) => {
            for (i, segment) in path.segments.iter().enumerate() {
                if i > 0 {
                    out.write_str("::")?;
                }
                name(out, segment)?;
            }
            Ok(())
        }
        ExprKind::Number(n) => {
            if n.negative {
                out.write_char('-')?;
            }
            out.write_str(&n.text)
        }
        // A parameter's name is always bare: the lexer reads no other.
        ExprKind::Param(param) => write!(out, "${}", param.as_str()),
        ExprKind::SelfValue => out.write_str("self"),
        ExprKind::Unary { op, operand } => {
            out.write_str(op.as_str())?;
            let literal = matches!(&operand.kind, ExprKind::Number(n) if !n.negative);
            if *op == UnaryOp::Not || literal {
                out.write_char(' ')?;
            }
            operand_of(out, operand, prec(operand) < op.prec())
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let (p, assoc) = (op.prec(), op.assoc());
            let (left, right) = (prec(lhs), prec(rhs));
            let lhs_needs = left < p || (left == p && assoc != Assoc::Left);
            let rhs_needs = right < p || (right == p && assoc != Assoc::Right);
            operand_of(out, lhs, lhs_needs)?;
            // Ranges are written tight, as the spec writes them: `1..n`.
            // No operand begins or ends with a `.`, so the `..` stays one
            // token.
            match p {
                Prec::Range => out.write_str(op.as_str())?,
                _ => write!(out, " {} ", op.as_str())?,
            }
            operand_of(out, rhs, rhs_needs)
        }
    }
}

/// Writes `e`, in parentheses if `parenthesize`.
fn operand_of(out: &mut impl Write, e: &Expr, parenthesize: bool) -> fmt::Result {
    if parenthesize {
        out.write_char('(')?;
        write(out, e)?;
        out.write_char(')')
    } else {
        write(out, e)
    }
}

/// How loosely `e` binds, as text without parentheses around it.
fn prec(e: &Expr) -> Prec {
    match &e.kind {
        ExprKind::Unary { op, .. } => op.prec(),
        ExprKind::Binary { op, .. } => op.prec(),
        ExprKind::Path(_) | ExprKind::Number(_) | ExprKind::Param(_) | ExprKind::SelfValue => {
            Prec::Atom
        }
    }
}
