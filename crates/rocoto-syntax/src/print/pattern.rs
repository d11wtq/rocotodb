// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Patterns, as text.
//!
//! Only one pattern needs parentheses: alternatives, after `@`, which
//! binds more tightly than `|` (§6.2), or as one alternative of others:
//!
//! ```text
//!   Bind(s, Or(p, q))      s @ (p | q)
//!   Or(Bind(s, p), q)      s @ p | q
//!   Or(Or(p, q), r)        (p | q) | r
//! ```
//!
//! Fields and positional fields hold whole patterns, so `some(a | b)` and
//! `{ a: b | c }` need none. In the head of `if` and the like, a variant's
//! named fields need them too, since a `{` after a path opens the body
//! there (§6.1): `if w is (weapon::rifle { caliber, ... }) { … }`.

use std::fmt::{self, Write};

use super::control;
use super::expr::{self, path};
use super::name::name;
use crate::ast::{Fields, Pattern, PatternKind};
use rocoto_ir::stack;

/// `p` as text.
///
/// ```
/// use rocoto_syntax::{parse_pattern, print};
///
/// let p = parse_pattern("s@(a|(b))|w::r{c:(1..<2),...rest}|some((x))").unwrap();
/// assert_eq!(print::pattern(&p), "s @ (a | b) | w::r { c: 1..<2, ...rest } | some(x)");
/// ```
pub fn pattern(p: &Pattern) -> String {
    let mut out = String::new();
    // Writing to a `String` can't fail.
    let _ = write(&mut out, p);
    out
}

/// Writes `p` as text.
pub fn write(out: &mut impl Write, p: &Pattern) -> fmt::Result {
    stack::guard(|| write_node(out, p))
}

/// The body of [`write`], for one node.
fn write_node(out: &mut impl Write, p: &Pattern) -> fmt::Result {
    // In a head, a `{` after a path opens the body (§6.1). Its fields
    // are in braces, which are out of the head.
    if matches!(p.kind, PatternKind::Named { .. }) && control::in_a_head() {
        out.write_char('(')?;
        write_kind(out, p)?;
        return out.write_char(')');
    }
    write_kind(out, p)
}

/// Writes `p`'s node, without parentheses around it.
fn write_kind(out: &mut impl Write, p: &Pattern) -> fmt::Result {
    match &p.kind {
        PatternKind::Wildcard => out.write_char('_'),
        PatternKind::Path(p) => path(out, p),
        PatternKind::Positional { path: p, fields } => {
            path(out, p)?;
            out.write_char('(')?;
            for (i, f) in fields.iter().enumerate() {
                if i > 0 {
                    out.write_str(", ")?;
                }
                control::in_head(false, || write(out, f))?;
            }
            out.write_char(')')
        }
        PatternKind::Named { path: p, fields } => {
            path(out, p)?;
            out.write_char(' ')?;
            braces(out, fields)
        }
        PatternKind::Tuple(fields) => braces(out, fields),
        PatternKind::Literal(e) => expr::write(out, e),
        PatternKind::Range {
            start,
            end,
            inclusive,
        } => {
            if let Some(s) = start {
                expr::write(out, s)?;
            }
            out.write_str(if *inclusive { ".." } else { "..<" })?;
            match end {
                Some(e) => expr::write(out, e),
                None => Ok(()),
            }
        }
        PatternKind::Bind { name: n, pattern } => {
            name(out, &n.name)?;
            out.write_str(" @ ")?;
            alternative(out, pattern)
        }
        PatternKind::Or(alts) => {
            for (i, a) in alts.iter().enumerate() {
                if i > 0 {
                    out.write_str(" | ")?;
                }
                alternative(out, a)?;
            }
            Ok(())
        }
    }
}

/// Writes `p` where `|` would end it: in parentheses if it has its own.
pub(super) fn alternative(out: &mut impl Write, p: &Pattern) -> fmt::Result {
    if !matches!(p.kind, PatternKind::Or(_)) {
        return write(out, p);
    }
    control::in_head(false, || {
        out.write_char('(')?;
        write(out, p)?;
        out.write_char(')')
    })
}

/// Writes fields in their braces: `{}` when there are none.
fn braces(out: &mut impl Write, f: &Fields) -> fmt::Result {
    if f.fields.is_empty() && f.rest.is_none() {
        return out.write_str("{}");
    }
    out.write_str("{ ")?;
    for (i, field) in f.fields.iter().enumerate() {
        if i > 0 {
            out.write_str(", ")?;
        }
        name(out, &field.name.name)?;
        if let Some(p) = &field.pattern {
            out.write_str(": ")?;
            control::in_head(false, || write(out, p))?;
        }
    }
    if let Some(rest) = &f.rest {
        if !f.fields.is_empty() {
            out.write_str(", ")?;
        }
        out.write_str("...")?;
        if let Some(n) = &rest.name {
            name(out, &n.name)?;
        }
    }
    out.write_str(" }")
}
