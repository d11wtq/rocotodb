// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Writing the clauses (§6.3, level 12).
//!
//! ```text
//!   tree                              text
//!   Where(Where(r, a), b)             r where a where b
//!   Where(r, Where(a, b))             r where (a where b)
//!   Add(Where(r, p), 1)               (r where p) + 1
//!   Where(Return(r), p)               (return r) where p
//!   Where(r, Return(Where(s, p)))     r where return s where p
//! ```
//!
//! A clause groups from the left, so a base that is one needs no
//! parentheses, and an operand that is one does. A base that ends in a
//! `return` or a closure is marked ([`super::jump`]), since the clause
//! would go on in its body.

use std::fmt::{self, Write};

use super::expr::{operand_of, prec, reaches, write};
use super::jump::{self, Follower};
use super::name::name;
use crate::ast::{Arrow, Clause, ClauseKind, Expr, Group, Order, Prec};

/// Writes the clause `c`.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("(s join sp)where(qty>1)where(c)").unwrap();
/// assert_eq!(print::expr(&e), "s join sp where qty > 1 where c");
/// ```
pub fn clause(out: &mut impl Write, c: &Clause) -> fmt::Result {
    // A `return`'s value would take the clause, and a bare `return` would
    // take a contextual word, such as `order`, as its value (§2).
    let next = Follower {
        continues: true,
        begins: !matches!(c.kind, ClauseKind::Where(_)),
        limit: false,
    };
    match base_needs_parentheses(&c.base) {
        true => operand_of(out, &c.base, true)?,
        false => jump::followed(&c.base, next, || write(out, &c.base))?,
    }
    match &c.kind {
        ClauseKind::Where(p) => {
            out.write_str(" where ")?;
            operand(out, p)
        }
        ClauseKind::Order(o) => order(out, o),
        ClauseKind::Group(g) => group(out, g),
        ClauseKind::Ungroup(x) => {
            out.write_str(" ungroup ")?;
            name(out, &x.name)
        }
        ClauseKind::Rename(arrows) => {
            out.write_str(" rename {")?;
            for (i, a) in arrows.iter().enumerate() {
                out.write_str(if i == 0 { " " } else { ", " })?;
                arrow(out, a)?;
            }
            out.write_str(if arrows.is_empty() { "}" } else { " }" })
        }
        ClauseKind::Traverse(a) => {
            out.write_str(" traverse { ")?;
            arrow(out, a)?;
            out.write_str(" }")
        }
    }
}

/// Writes `from -> to`.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("r rename{a->b,`c d`->e,}traverse{x->y}").unwrap();
/// assert_eq!(print::expr(&e), "r rename { a -> b, `c d` -> e } traverse { x -> y }");
/// ```
fn arrow(out: &mut impl Write, a: &Arrow) -> fmt::Result {
    name(out, &a.from.name)?;
    out.write_str(" -> ")?;
    name(out, &a.to.name)
}

/// Writes `group x by { … }`.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("sp group items by{sno,}").unwrap();
/// assert_eq!(print::expr(&e), "sp group items by { sno }");
/// ```
fn group(out: &mut impl Write, g: &Group) -> fmt::Result {
    out.write_str(" group ")?;
    name(out, &g.name.name)?;
    out.write_str(" by {")?;
    for (i, key) in g.keys.iter().enumerate() {
        out.write_str(if i == 0 { " " } else { ", " })?;
        name(out, &key.name)?;
    }
    out.write_str(if g.keys.is_empty() { "}" } else { " }" })
}

/// Writes `order by { … }` and its counts.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("r order by{a asc,b desc}offset 10 limit 5").unwrap();
/// assert_eq!(print::expr(&e), "r order by { a, b desc } offset 10 limit 5");
/// ```
fn order(out: &mut impl Write, o: &Order) -> fmt::Result {
    out.write_str(" order by {")?;
    for (i, key) in o.keys.iter().enumerate() {
        out.write_str(if i == 0 { " " } else { ", " })?;
        name(out, &key.name.name)?;
        if key.descending {
            out.write_str(" desc")?;
        }
    }
    out.write_str(if o.keys.is_empty() { "}" } else { " }" })?;
    if let Some(offset) = &o.offset {
        out.write_str(" offset ")?;
        // A bare `return` would take `limit` as its value.
        let next = Follower {
            continues: false,
            begins: o.limit.is_some(),
            limit: o.limit.is_some(),
        };
        match operand_needs_parentheses(offset) {
            true => operand_of(out, offset, true)?,
            false => jump::followed(offset, next, || write(out, offset))?,
        }
    }
    if let Some(limit) = &o.limit {
        out.write_str(" limit ")?;
        operand(out, limit)?;
    }
    Ok(())
}

/// Whether the base of a clause is written in parentheses: if it binds
/// more loosely than a clause, as a `return` or a closure does.
pub(super) fn base_needs_parentheses(base: &Expr) -> bool {
    prec(base) < Prec::Clause
}

/// Whether a clause's own operand is written in parentheses: if it is a
/// clause, which would apply to the whole, but not a `return` or a
/// closure, which takes one (§6.3).
pub(super) fn operand_needs_parentheses(e: &Expr) -> bool {
    !reaches(e) && prec(e) < Prec::Or
}

/// Writes `e`, an operand of a clause or a guard, which takes no clause.
pub(super) fn operand(out: &mut impl Write, e: &Expr) -> fmt::Result {
    operand_of(out, e, operand_needs_parentheses(e))
}
