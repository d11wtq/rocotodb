// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Writing declarations (§9), as [`crate::parser::decl`] reads them.
//!
//! ```text
//!   tree                                  text
//!   Let(r, R, keys [{ a }])               let r: R key { a }
//!   Let(view, v, _, keys [{ a }], s)      virtual let v: _ key { a } = s
//! ```
//!
//! A declaration's value ends it, so it is written as it is, and keys
//! follow a type, which the tree always has where there are keys.

use std::fmt::{self, Write};

use super::expr::{path, write};
use super::name::name;
use super::ty;
use crate::ast::{Const, Key, Let};

/// Writes `l`.
///
/// ```
/// use rocoto_syntax::{parse_script, print};
///
/// let s = parse_script("stored let sp:relation{sno:sno}key{sno}foreign key{sno}in s").unwrap();
/// assert_eq!(
///     print::script(&s),
///     "stored let sp: relation { sno: sno } key { sno } foreign key { sno } in s;\n"
/// );
/// let s = parse_script("virtual let v:_ key{a}=s where p").unwrap();
/// assert_eq!(print::script(&s), "virtual let v: _ key { a } = s where p;\n");
/// ```
pub fn let_decl(out: &mut impl Write, l: &Let) -> fmt::Result {
    if l.stored {
        out.write_str("stored ")?;
    }
    if l.view {
        out.write_str("virtual ")?;
    }
    out.write_str("let ")?;
    name(out, &l.name.name)?;
    if let Some(t) = &l.ty {
        out.write_str(": ")?;
        ty::write(out, t)?;
    }
    keys(out, &l.keys)?;
    match &l.value {
        Some(value) => {
            out.write_str(" = ")?;
            write(out, value)
        }
        None => Ok(()),
    }
}

/// Writes `c`.
pub fn const_decl(out: &mut impl Write, c: &Const) -> fmt::Result {
    if c.stored {
        out.write_str("stored ")?;
    }
    out.write_str("const ")?;
    name(out, &c.name.name)?;
    if let Some(t) = &c.ty {
        out.write_str(": ")?;
        ty::write(out, t)?;
    }
    out.write_str(" = ")?;
    write(out, &c.value)
}

/// Writes ` key { a }` and ` foreign key { a } in r` for each of `keys`.
fn keys(out: &mut impl Write, keys: &[Key]) -> fmt::Result {
    for key in keys {
        out.write_str(if key.foreign.is_some() {
            " foreign key {"
        } else {
            " key {"
        })?;
        for (i, n) in key.names.iter().enumerate() {
            out.write_str(if i == 0 { " " } else { ", " })?;
            name(out, &n.name)?;
        }
        out.write_str(if key.names.is_empty() { "}" } else { " }" })?;
        if let Some(target) = &key.foreign {
            out.write_str(" in ")?;
            path(out, target)?;
        }
    }
    Ok(())
}
