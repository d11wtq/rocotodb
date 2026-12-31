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
//! than the prefix: `-(a + b)`, but `not a = b`. So does what a postfix
//! form applies to, unless it is an operand or a postfix form itself:
//! `(a + b).f`, `(-x).abs()`, but `-1.abs()`, whose `-` is the literal's. One more case: `-`
//! written directly before a literal is part of it (§2), so negating a
//! literal is written with a space, `- 1`, which keeps it a negation, as
//! is negating anything whose text begins with one: `- 1.abs()`.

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
            if *op == UnaryOp::Not || begins_with_literal(operand) {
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
        ExprKind::Field(f) => {
            base(out, &f.base)?;
            out.write_char('.')?;
            name(out, &f.field.name)
        }
        // A field that is called is in parentheses, `(t.f)()`, since
        // `t.f()` is a method call (§6).
        ExprKind::Call(c) => {
            let field = matches!(c.callee.kind, ExprKind::Field(_));
            operand_of(out, &c.callee, field || prec(&c.callee) < Prec::Postfix)?;
            args(out, &c.args)
        }
        ExprKind::MethodCall(m) => {
            base(out, &m.receiver)?;
            out.write_char('.')?;
            name(out, &m.method.name)?;
            args(out, &m.args)
        }
        ExprKind::Index(i) => {
            base(out, &i.base)?;
            out.write_char('[')?;
            write(out, &i.index)?;
            out.write_char(']')
        }
    }
}

/// Writes what a postfix form applies to, in parentheses if it binds
/// more loosely: `(a + b).f`, `(-x).abs()`.
fn base(out: &mut impl Write, e: &Expr) -> fmt::Result {
    operand_of(out, e, prec(e) < Prec::Postfix)
}

/// Writes an argument list, in its parentheses.
fn args(out: &mut impl Write, args: &[Expr]) -> fmt::Result {
    out.write_char('(')?;
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            out.write_str(", ")?;
        }
        write(out, arg)?;
    }
    out.write_char(')')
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

/// Whether `e`'s text begins with a number literal without a `-`, as
/// `1`, `1.abs()` and `0xff[i]` do: written directly after a `-`, that
/// `-` would be the literal's (§2), so a negation needs a space.
fn begins_with_literal(e: &Expr) -> bool {
    let first = match &e.kind {
        ExprKind::Number(n) => return !n.negative,
        ExprKind::Field(f) => &f.base,
        ExprKind::Call(c) => &c.callee,
        ExprKind::MethodCall(m) => &m.receiver,
        ExprKind::Index(i) => &i.base,
        _ => return false,
    };
    // A base in parentheses, a prefix or infix form, gives false here.
    begins_with_literal(first)
}

/// How loosely `e` binds, as text without parentheses around it.
fn prec(e: &Expr) -> Prec {
    match &e.kind {
        ExprKind::Unary { op, .. } => op.prec(),
        ExprKind::Binary { op, .. } => op.prec(),
        ExprKind::Field(_) | ExprKind::Call(_) | ExprKind::MethodCall(_) | ExprKind::Index(_) => {
            Prec::Postfix
        }
        ExprKind::Path(_) | ExprKind::Number(_) | ExprKind::Param(_) | ExprKind::SelfValue => {
            Prec::Atom
        }
    }
}
