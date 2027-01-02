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
//! Some names are quoted that would be bare in an expression. A `?` or
//! `!` after a type's name is never part of it, so `` `ready?` `` is
//! quoted, and a name `tuple` or `relation` alone is too, since a `{`
//! after it would begin a heading.

use std::fmt::{self, Write};

use rocoto_ir::Name;

use super::name::{name, quoted};
use crate::ast::{Heading, HeadingEntry, Path, Type, TypeArg, TypeKind};
use rocoto_ir::stack;

/// `t` as text.
///
/// ```
/// use rocoto_syntax::{parse_type, print};
///
/// let t = parse_type("relation{a:(i32 ?)[],...s except{b}}").unwrap();
/// assert_eq!(print::ty(&t), "relation { a: i32?[], ...s except { b } }");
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
        TypeKind::Tuple(h) => {
            out.write_str("tuple ")?;
            heading(out, h)
        }
        TypeKind::Relation(h) => {
            out.write_str("relation ")?;
            heading(out, h)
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
        TypeKind::Inferred => out.write_char('_'),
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

/// Writes a type's or shape's path, quoting each name that would not read
/// back as it is.
fn path(out: &mut impl Write, p: &Path) -> fmt::Result {
    for (i, segment) in p.segments.iter().enumerate() {
        if i > 0 {
            out.write_str("::")?;
        }
        let alone = p.segments.len() == 1;
        type_name(out, segment, alone)?;
    }
    Ok(())
}

/// Writes one name of a type's path; `alone` if it is the whole path.
fn type_name(out: &mut impl Write, n: &Name, alone: bool) -> fmt::Result {
    let text = n.as_str();
    let marked = text.ends_with(['?', '!']);
    let heading = alone && matches!(text, "tuple" | "relation");
    if marked || heading {
        return quoted(out, n);
    }
    name(out, n)
}

/// Writes a heading, in its braces.
fn heading(out: &mut impl Write, h: &Heading) -> fmt::Result {
    if h.entries.is_empty() {
        return out.write_str("{}");
    }
    out.write_str("{ ")?;
    for (i, entry) in h.entries.iter().enumerate() {
        if i > 0 {
            out.write_str(", ")?;
        }
        match entry {
            HeadingEntry::Attr { name: n, ty } => {
                name(out, &n.name)?;
                out.write_str(": ")?;
                write(out, ty)?;
            }
            HeadingEntry::Spread(s) => {
                out.write_str("...")?;
                if let Some(shape) = &s.shape {
                    path(out, shape)?;
                }
                if !s.except.is_empty() {
                    out.write_str(" except { ")?;
                    for (i, n) in s.except.iter().enumerate() {
                        if i > 0 {
                            out.write_str(", ")?;
                        }
                        name(out, &n.name)?;
                    }
                    out.write_str(" }")?;
                }
            }
        }
    }
    out.write_str(" }")
}
