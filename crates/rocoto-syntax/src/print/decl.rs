// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Writing declarations (§9), as [`crate::parser::decl`] and
//! [`crate::parser::type_decl`] read them.
//!
//! ```text
//!   tree                                  text
//!   Let(r, R, keys [{ a }])               let r: R key { a }
//!   Let(v, view, s, keys [{ a }])         let v = virtual s key { a }
//!   Let(v, view, Return, keys [{ a }])    let v = virtual (return) key { a }
//!   Let(x, Call(virtual, 1))              let x = `virtual`(1)
//! ```
//!
//! A view's keys follow its expression, so a bare `return` at its end
//! is written in parentheses, as it would take `key` as its value. At
//! the start of a `let`'s value, `virtual` is the view's, so a value
//! that begins with the name `virtual` has it quoted.

use std::fmt::{self, Write};

use super::clause;
use super::expr::{QuoteFirst, operand_of, path, word, write};
use super::first::begins_with;
use super::jump::{self, Follower};
use super::name::name;
use super::ty;
use crate::ast::{Const, Key, Let, TypeBody, TypeDecl, Variant, VariantFields};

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
/// let s = parse_script("let v=virtual(s where p)key{a}").unwrap();
/// assert_eq!(print::script(&s), "let v = virtual s where p key { a };\n");
/// ```
pub fn let_decl(out: &mut impl Write, l: &Let) -> fmt::Result {
    if l.stored {
        out.write_str("stored ")?;
    }
    out.write_str("let ")?;
    path(out, &l.name)?;
    if let Some(t) = &l.ty {
        out.write_str(": ")?;
        ty::write(out, t)?;
    }
    if !l.view {
        keys(out, &l.keys)?;
    }
    let Some(value) = &l.value else {
        return Ok(());
    };
    out.write_str(" = ")?;
    if !l.view {
        if !begins_with(value, |e| word(e, "virtual").is_some()) {
            return write(out, value);
        }
        // The text's first word is that `virtual`, so the printer writes
        // it first, and alone. Quoting adds no level, as parentheses
        // would, so the text stays no deeper than the tree.
        let mut quoting = QuoteFirst {
            out,
            word: "virtual",
            first: true,
        };
        return write(&mut quoting, value);
    }
    out.write_str("virtual ")?;
    let next = Follower {
        continues: false,
        begins: !l.keys.is_empty(),
        limit: false,
    };
    jump::followed(value, next, || write(out, value))?;
    keys(out, &l.keys)
}

/// Writes `c`.
pub fn const_decl(out: &mut impl Write, c: &Const) -> fmt::Result {
    if c.stored {
        out.write_str("stored ")?;
    }
    out.write_str("const ")?;
    path(out, &c.name)?;
    if let Some(t) = &c.ty {
        out.write_str(": ")?;
        ty::write(out, t)?;
    }
    out.write_str(" = ")?;
    write(out, &c.value)
}

/// Writes `t`.
///
/// ```
/// use rocoto_syntax::{parse_script, print};
///
/// let s = parse_script("stored type qty=i32 where self>=0 derives{ordered,numeric,}default qty(0)").unwrap();
/// assert_eq!(
///     print::script(&s),
///     "stored type qty = i32 where self >= 0 derives { ordered, numeric } default qty(0);\n"
/// );
/// let s = parse_script("type bag<T:ordered+numeric,S:shape,>=relation{v:T,...S}").unwrap();
/// assert_eq!(
///     print::script(&s),
///     "type bag<T: ordered + numeric, S: shape> = relation { v: T, ...S };\n"
/// );
/// ```
pub fn type_decl(out: &mut impl Write, t: &TypeDecl) -> fmt::Result {
    if t.stored {
        out.write_str("stored ")?;
    }
    out.write_str("type ")?;
    path(out, &t.name)?;
    if !t.params.is_empty() {
        for (i, p) in t.params.iter().enumerate() {
            out.write_str(if i == 0 { "<" } else { ", " })?;
            name(out, &p.name.name)?;
            for (j, bound) in p.bounds.iter().enumerate() {
                out.write_str(if j == 0 { ": " } else { " + " })?;
                path(out, bound)?;
            }
        }
        out.write_char('>')?;
    }
    out.write_str(" = ")?;
    match &t.base {
        TypeBody::Type(base) => ty::write(out, base)?,
        TypeBody::Enum(variants) => {
            out.write_str("enum {")?;
            for (i, v) in variants.iter().enumerate() {
                out.write_str(if i == 0 { " " } else { ", " })?;
                variant(out, v)?;
            }
            out.write_str(if variants.is_empty() { "}" } else { " }" })?;
        }
    }
    if let Some(e) = &t.restriction {
        out.write_str(" where ")?;
        // A bare `return` would take `derives` or `default` as its value.
        let next = Follower {
            continues: false,
            begins: !t.derives.is_empty() || t.default.is_some(),
            limit: false,
        };
        match clause::operand_needs_parentheses(e) {
            true => operand_of(out, e, true)?,
            false => jump::followed(e, next, || write(out, e))?,
        }
    }
    for (i, p) in t.derives.iter().enumerate() {
        out.write_str(if i == 0 { " derives { " } else { ", " })?;
        path(out, p)?;
    }
    if !t.derives.is_empty() {
        out.write_str(" }")?;
    }
    if let Some(e) = &t.default {
        out.write_str(" default ")?;
        write(out, e)?;
    }
    Ok(())
}

/// Writes `v`: `flint`, `crossbow(arrow)` or `rifle { caliber: f32 }`.
///
/// ```
/// use rocoto_syntax::{parse_script, print};
///
/// let s = parse_script("type w=enum{flint,bow(arrow,),rifle{caliber:f32 where caliber>0.0}}").unwrap();
/// assert_eq!(
///     print::script(&s),
///     "type w = enum { flint, bow(arrow), rifle { caliber: f32 where caliber > 0.0 } };\n"
/// );
/// ```
fn variant(out: &mut impl Write, v: &Variant) -> fmt::Result {
    name(out, &v.name.name)?;
    let (open, close) = match &v.fields {
        VariantFields::Unit => return Ok(()),
        VariantFields::Positional(_) => ("(", ")"),
        VariantFields::Named(_) => (" { ", " }"),
    };
    out.write_str(open)?;
    let names: Vec<_> = match &v.fields {
        VariantFields::Named(fields) => fields.iter().map(|f| Some(&f.name)).collect(),
        _ => vec![None; v.fields().len()],
    };
    for (i, (field, n)) in v.fields().into_iter().zip(names).enumerate() {
        if i > 0 {
            out.write_str(", ")?;
        }
        if let Some(n) = n {
            name(out, &n.name)?;
            out.write_str(": ")?;
        }
        ty::write(out, &field.ty)?;
        if let Some(e) = &field.restriction {
            out.write_str(" where ")?;
            clause::operand(out, e)?;
        }
    }
    out.write_str(close)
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
