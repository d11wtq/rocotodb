// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Expressions, checked into the IR (§6).
//!
//! Each expression is checked against the type expected where it is
//! written, if anything gives one, and becomes an IR expression of the
//! type it has ([`rocoto_ir::expr`]):
//!
//! ```text
//!   written   expecting   gives
//!   100       i32         an i32
//!   100       nothing     an i64, the default (§2)
//!   100       str         type.mismatch: expected `str`, found `i64`
//!   "S1"      nothing     a str
//! ```
//!
//! The type expected does two things. A literal takes it, if it can
//! ([`crate::literal`]). And what is found must be of it, or it is
//! `type.mismatch`, at the expression.
//!
//! Shortcut: so far only literals are checked: numbers, `true` and
//! `false`, strings without interpolation, and bytes. Anything else is
//! `type.not_yet`. And a type must match exactly, as no coercion (§3.6)
//! is applied yet.

use std::sync::Arc;

use rocoto_ir::expr::Expr;
use rocoto_ir::stack;
use rocoto_ir::types::Type;
use rocoto_ir::values::ScalarValue;
use rocoto_syntax::ast::{self, ExprKind, StrPart};

use crate::error::{CheckError, CheckErrorKind};
use crate::literal;

/// Checks `e`, expecting a value of type `expected` if it is given.
///
/// ```
/// use rocoto_check::check_expr;
/// use rocoto_ir::types::{IntType, Type};
/// use rocoto_syntax::parse_expr;
///
/// let e = check_expr(&parse_expr("300").unwrap(), Some(&IntType::I32.into())).unwrap();
/// assert_eq!(e.ty(), &Type::from(IntType::I32));
/// let err = check_expr(&parse_expr("300").unwrap(), Some(&IntType::U8.into())).unwrap_err();
/// assert_eq!(err.code(), "type.literal_range");
/// ```
pub fn check_expr(e: &ast::Expr, expected: Option<&Type>) -> Result<Expr, CheckError> {
    let found = stack::guard(|| check(e, expected))?;
    match expected {
        Some(t) if found.ty() != t => Err(CheckError {
            kind: CheckErrorKind::Mismatch {
                expected: t.to_string(),
                found: found.ty().to_string(),
            },
            span: e.span,
        }),
        _ => Ok(found),
    }
}

fn check(e: &ast::Expr, expected: Option<&Type>) -> Result<Expr, CheckError> {
    let value = |v: ScalarValue| Ok(Expr::value(v.into(), e.span));
    match &e.kind {
        ExprKind::Number(n) => literal::number(n, expected, e.span),
        ExprKind::Bool(b) => value(ScalarValue::Bool(*b)),
        ExprKind::Str(s) => match &s.parts[..] {
            [] => value(ScalarValue::Str(Arc::from(""))),
            [StrPart::Text(t)] => value(ScalarValue::Str(Arc::from(t.as_str()))),
            _ => not_yet(e, "an interpolated string"),
        },
        ExprKind::Bytes(b) => value(ScalarValue::Bytes(Arc::from(&b[..]))),
        _ => not_yet(e, "this expression"),
    }
}

fn not_yet(e: &ast::Expr, what: &'static str) -> Result<Expr, CheckError> {
    Err(CheckError {
        kind: CheckErrorKind::NotYet(what),
        span: e.span,
    })
}
