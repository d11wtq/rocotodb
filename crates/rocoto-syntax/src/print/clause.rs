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
use crate::ast::{Clause, ClauseKind, Expr, Prec};

/// Writes the clause `c`.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("(s join sp)where(qty>1)where(c)").unwrap();
/// assert_eq!(print::expr(&e), "s join sp where qty > 1 where c");
/// ```
pub fn clause(out: &mut impl Write, c: &Clause) -> fmt::Result {
    let next = Follower {
        continues: true,
        begins: false,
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
    }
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
