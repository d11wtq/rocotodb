// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Constant declarations, checked into the catalog (§9).
//!
//! ```text
//!   const MAX_MARK: i32 = 100;      MAX_MARK, the i32 100
//!   const LIMIT = 100;              LIMIT, the i64 100: nothing gives
//!                                   a type, so the literal's default
//!   const NAME: str = 100;          type.mismatch, at `100`
//! ```
//!
//! A constant's value is fixed when it is declared, so the catalog keeps
//! the value, not the expression that gave it. Its type is the one
//! written, or else the value's own. Constants and relvars are both
//! values, named where an expression is, so no constant can have a
//! relvar's name, nor a relvar a constant's. Types are kept apart, as
//! the catalog keeps them ([`Catalog`]). Only a stored constant can be
//! in a namespace, as `app::MAX` is (§12.1).
//!
//! **Not yet:** a value that needs working out, as `MAX + 1` or a
//! function call does, needs an evaluator, so only a literal can be a
//! constant's value so far ([`crate::expr`]).

use rocoto_ir::QualifiedName;
use rocoto_ir::expr::ExprKind;
use rocoto_syntax::ast::Const;

use crate::catalog::Catalog;
use crate::error::{CheckError, CheckErrorKind};
use crate::expr::check_expr;
use crate::relvar::not_stored_in_namespace;
use crate::types::resolve_type;

/// Checks `decl`, and adds the constant it declares to `catalog`.
///
/// ```
/// use rocoto_check::{Catalog, check_const};
/// use rocoto_syntax::{ast::StmtKind, parse_script};
///
/// let script = parse_script("const MAX_MARK: i32 = 100").unwrap();
/// let StmtKind::Const(decl) = &script.stmts[0].kind else { unreachable!() };
/// let mut catalog = Catalog::new();
/// let name = check_const(decl, &mut catalog).unwrap();
/// assert_eq!(catalog.constant(&name).unwrap().ty().to_string(), "i32");
/// ```
pub fn check_const(decl: &Const, catalog: &mut Catalog) -> Result<QualifiedName, CheckError> {
    let at = |kind| CheckError {
        kind,
        span: decl.name_span,
    };
    let Some(name) = QualifiedName::new(decl.name.segments.iter().cloned()) else {
        // A parsed path always has a name in it.
        return Err(at(CheckErrorKind::NotYet("an empty name")));
    };
    not_stored_in_namespace(decl.stored, &decl.name, decl.name_span)?;
    let ty = decl
        .ty
        .as_ref()
        .map(|t| resolve_type(t, catalog))
        .transpose()?;
    let value = check_expr(&decl.value, ty.as_ref())?;
    if let Some(kind) = catalog.value_named(&name) {
        return Err(at(kind));
    }
    let ExprKind::Value(v) = value.kind() else {
        // Only a literal is checked so far, and a literal is a value.
        return Err(CheckError {
            kind: CheckErrorKind::NotYet("a constant's value that needs working out"),
            span: decl.value.span,
        });
    };
    catalog.add_const(name.clone(), v.clone());
    Ok(name)
}
