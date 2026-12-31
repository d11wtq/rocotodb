// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types, as text.
//!
//! A `?` or `!` after a type's name is never part of it, so a name that
//! ends in one is quoted that would be bare in an expression:
//!
//! ```text
//!   Optional(Named(ready))     ready?
//!   Named(ready?)              `ready?`
//! ```

use std::fmt::{self, Write};

use rocoto_ir::Name;

use super::name::{name, quoted};
use crate::ast::{Path, Type, TypeKind};
use crate::stack;

/// `t` as text.
///
/// ```
/// use rocoto_syntax::{parse_type, print};
///
/// let t = parse_type("((a :: b) ?)[]").unwrap();
/// assert_eq!(print::ty(&t), "a::b?[]");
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
        TypeKind::Named(p) => path(out, p),
        TypeKind::Array(t) => {
            write(out, t)?;
            out.write_str("[]")
        }
        TypeKind::Optional(t) => {
            write(out, t)?;
            out.write_char('?')
        }
    }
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
