// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types, as text.
//!
//! Only one type needs parentheses: a function type with a result, under
//! a suffix. Its result would take the suffix (§3.3):
//!
//! ```text
//!   Array(Fn(i32 -> i32))     (fn(i32) -> i32)[]
//!   Fn(i32 -> Array(i32))     fn(i32) -> i32[]
//!   Array(Fn(i32))            fn(i32)[]
//! ```
//!
//! A `?` or `!` after a type's name is never part of it, so a name that
//! ends in one is quoted, as `` `ready?` `` is, though it would be bare in
//! an expression.

use std::fmt::{self, Write};

use rocoto_ir::Name;

use super::name::{name, quoted};
use crate::ast::{Path, Type, TypeArg, TypeKind};
use crate::stack;

/// `t` as text.
///
/// ```
/// use rocoto_syntax::{parse_type, print};
///
/// let t = parse_type("(fn(decimal< 12,-2 >)->(i32 ?))[]").unwrap();
/// assert_eq!(print::ty(&t), "(fn(decimal<12, -2>) -> i32?)[]");
/// ```
pub fn ty(t: &Type) -> String {
    let mut out = String::new();
    // Writing to a `String` can't fail.
    let _ = write(&mut out, t);
    out
}

/// Writes `t` as text.
pub fn write(out: &mut impl Write, t: &Type) -> fmt::Result {
    stack::guard(|| write_node(out, t))
}

/// The body of [`write`], for one node.
fn write_node(out: &mut impl Write, t: &Type) -> fmt::Result {
    match &t.kind {
        TypeKind::Named { path: p, args } => {
            path(out, p)?;
            if args.is_empty() {
                return Ok(());
            }
            out.write_char('<')?;
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    out.write_str(", ")?;
                }
                match arg {
                    TypeArg::Type(t) => write(out, t)?,
                    TypeArg::Const(n, _) => {
                        if n.negative {
                            out.write_char('-')?;
                        }
                        out.write_str(&n.text)?;
                    }
                }
            }
            out.write_char('>')
        }
        TypeKind::Fn { params, result } => {
            out.write_str("fn(")?;
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    out.write_str(", ")?;
                }
                write(out, p)?;
            }
            out.write_char(')')?;
            match result {
                Some(r) => {
                    out.write_str(" -> ")?;
                    write(out, r)
                }
                None => Ok(()),
            }
        }
        TypeKind::Array(t) => {
            suffixed(out, t)?;
            out.write_str("[]")
        }
        TypeKind::Optional(t) => {
            suffixed(out, t)?;
            out.write_char('?')
        }
    }
}

/// Writes what a suffix applies to, in parentheses if it is a function
/// type with a result, which would take the suffix.
fn suffixed(out: &mut impl Write, t: &Type) -> fmt::Result {
    if !matches!(
        &t.kind,
        TypeKind::Fn {
            result: Some(_),
            ..
        }
    ) {
        return write(out, t);
    }
    out.write_char('(')?;
    write(out, t)?;
    out.write_char(')')
}

/// Writes a type's path, quoting each name that would not read back as
/// it is.
fn path(out: &mut impl Write, p: &Path) -> fmt::Result {
    for (i, segment) in p.segments.iter().enumerate() {
        if i > 0 {
            out.write_str("::")?;
        }
        type_name(out, segment)?;
    }
    Ok(())
}

/// Writes one name of a type's path.
fn type_name(out: &mut impl Write, n: &Name) -> fmt::Result {
    if n.as_str().ends_with(['?', '!']) {
        return quoted(out, n);
    }
    name(out, n)
}
