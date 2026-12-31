// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Helpers for the parser's tests. Each test binary uses some of them.

#![allow(dead_code)]

use rocoto_syntax::ast::{Expr, ExprKind};
use rocoto_syntax::parse_expr;

/// A tree as an S-expression, which shows its grouping and nothing else.
pub(crate) fn sexp(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Path(p) => p
            .segments
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("::"),
        ExprKind::Number(n) => format!("{}{}", if n.negative { "-" } else { "" }, n.text),
        ExprKind::Param(name) => format!("${}", name.as_str()),
        ExprKind::SelfValue => "self".into(),
        ExprKind::Unary { op, operand } => format!("({} {})", op.as_str(), sexp(operand)),
        ExprKind::Binary { op, lhs, rhs } => {
            format!("({} {} {})", op.as_str(), sexp(lhs), sexp(rhs))
        }
    }
}

/// Whether `a` and `b` are the same tree, wherever each was written.
pub(crate) fn same(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Path(x), ExprKind::Path(y)) => x == y,
        (ExprKind::Number(x), ExprKind::Number(y)) => x == y,
        (ExprKind::Param(x), ExprKind::Param(y)) => x == y,
        (ExprKind::SelfValue, ExprKind::SelfValue) => true,
        (
            ExprKind::Unary { op, operand },
            ExprKind::Unary {
                op: op2,
                operand: o2,
            },
        ) => op == op2 && same(operand, o2),
        (
            ExprKind::Binary { op, lhs, rhs },
            ExprKind::Binary {
                op: op2,
                lhs: l2,
                rhs: r2,
            },
        ) => op == op2 && same(lhs, l2) && same(rhs, r2),
        _ => false,
    }
}

/// `source`, parsed and shown as an S-expression.
pub(crate) fn parsed(source: &str) -> String {
    match parse_expr(source) {
        Ok(e) => sexp(&e),
        Err(e) => panic!("{source:?}: {e}"),
    }
}

/// The code of the error `source` gives, and the text it covers.
pub(crate) fn refused(source: &str) -> (&'static str, String) {
    match parse_expr(source) {
        Ok(e) => panic!("{source:?} parsed as {}", sexp(&e)),
        Err(e) => (e.code(), e.span.text(source).unwrap_or_default().to_owned()),
    }
}
