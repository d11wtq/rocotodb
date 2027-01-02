// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! A script, checked statement by statement, in order (§13).
//!
//! Each statement is checked against the catalog as the statements
//! before it left it, and a declaration that checks adds to it. One that
//! doesn't adds nothing, and the script goes on, so one run reports an
//! error in each statement that has one. A later statement that names
//! what a refused one would have declared is then refused too, as
//! `name.unknown`.
//!
//! **Not yet:** every statement but a declaration of a type, relvar or
//! constant is `type.not_yet`.

use rocoto_syntax::ast::{Script, StmtKind};

use crate::catalog::Catalog;
use crate::constant::check_const;
use crate::error::{CheckError, CheckErrorKind};
use crate::relvar::check_let;
use crate::type_decl::check_type_decl;

/// Checks `script`'s statements in order, adding what they declare to
/// `catalog`, and gives the errors, at most one a statement.
///
/// ```
/// use rocoto_check::{Catalog, check_script};
/// use rocoto_syntax::parse_script;
///
/// let script = parse_script("type qty = i32; type bag = relation { q: qty, w: nope }").unwrap();
/// let mut catalog = Catalog::new();
/// let errors = check_script(&script, &mut catalog);
/// assert_eq!(errors.len(), 1);
/// assert_eq!(errors[0].to_string(), "no type is named `nope`");
/// ```
pub fn check_script(script: &Script, catalog: &mut Catalog) -> Vec<CheckError> {
    let mut errors = Vec::new();
    for stmt in &script.stmts {
        let checked = match &stmt.kind {
            StmtKind::Type(decl) => check_type_decl(decl, catalog).map(|_| ()),
            StmtKind::Let(decl) => check_let(decl, catalog).map(|_| ()),
            StmtKind::Const(decl) => check_const(decl, catalog).map(|_| ()),
            _ => Err(CheckError {
                kind: CheckErrorKind::NotYet(
                    "a statement other than a declaration of a type, relvar or constant",
                ),
                span: stmt.span,
            }),
        };
        errors.extend(checked.err());
    }
    errors
}
