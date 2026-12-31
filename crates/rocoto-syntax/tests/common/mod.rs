// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Helpers for the parser's tests. Each test binary uses some of them.

#![allow(dead_code)]

use rocoto_syntax::ast::{Expr, ExprKind};
use rocoto_syntax::parse_expr;

/// A tree as an S-expression, which shows its grouping and nothing else.
pub(crate) fn sexp(e: &Expr) -> String {
    let all = |es: &[&Expr]| es.iter().map(|e| sexp(e)).collect::<Vec<_>>().join(" ");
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
        ExprKind::Unary { op, .. } => format!("({} {})", op.as_str(), all(&e.children())),
        ExprKind::Binary { op, .. } => format!("({} {})", op.as_str(), all(&e.children())),
        ExprKind::Field(f) => format!("(.{} {})", f.field.name.as_str(), all(&e.children())),
        ExprKind::Call(_) => format!("(call {})", all(&e.children())),
        ExprKind::MethodCall(m) => {
            format!("(.{}() {})", m.method.name.as_str(), all(&e.children()))
        }
        ExprKind::Index(_) => format!("([] {})", all(&e.children())),
    }
}

/// Whether `a` and `b` are the same tree, wherever each was written.
pub(crate) fn same(a: &Expr, b: &Expr) -> bool {
    a.same_tree(b)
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
