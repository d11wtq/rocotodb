// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Statements and blocks.
//!
//! A block is written on one line, each statement with its `;`, and the
//! value last, without one: `{ let n = 1; n + 1 }`.
//!
//! Two cases need care, where a block's text would read differently:
//!
//! ```text
//!   ({ a; }) - 1    at the start of a statement, a block ends it (§10),
//!                   so a block that begins a longer expression is in ( )
//!   { (a) }         a block whose only content is a name: `{ a }` is
//!                   a tuple (§5)
//! ```

use std::cell::Cell;
use std::fmt::{self, Write};

use super::expr::{operand_of, write};
use super::first::leading;
use super::name::name;
use crate::ast::{Block, Expr, ExprKind, Stmt, StmtKind};

/// Writes the block `b`.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("{let n=1;{n;}-x}").unwrap();
/// assert_eq!(print::expr(&e), "{ let n = 1; { n; }; -x }");
/// assert_eq!(print::expr(&parse_expr("{ a; }").unwrap()), "{ a; }");
/// assert_eq!(print::expr(&parse_expr("{ (a) }").unwrap()), "{ (a) }");
/// ```
pub fn block(out: &mut impl Write, b: &Block) -> fmt::Result {
    out.write_str("{ ")?;
    for s in &b.stmts {
        stmt(out, s)?;
        out.write_str("; ")?;
    }
    match &b.value {
        // `{ a }` is a tuple.
        Some(value) if b.stmts.is_empty() && is_name(value) => operand_of(out, value, true)?,
        Some(value) => statement_expr(out, value)?,
        None => {}
    }
    out.write_str(if b.value.is_some() { " }" } else { "}" })
}

/// Writes the statement `s`, without its `;`.
fn stmt(out: &mut impl Write, s: &Stmt) -> fmt::Result {
    match &s.kind {
        StmtKind::Let(l) => {
            out.write_str("let ")?;
            name(out, &l.name.name)?;
            out.write_str(" = ")?;
            write(out, &l.value)
        }
        StmtKind::Expr(e) => statement_expr(out, e),
    }
}

/// Writes `e` where a statement begins. If its text would begin with a
/// block that is not all of it, that block is written in parentheses:
/// `({ a; }) + b`.
///
/// Only that block, not all of `e`: parentheses are a level (§6.3), and
/// around all of `e` they would add one to every operand, so a tree at
/// the limit could print as text past it.
fn statement_expr(out: &mut impl Write, e: &Expr) -> fmt::Result {
    let is_block = |e: &Expr| matches!(e.kind, ExprKind::Block(_));
    let lead = match leading(e, is_block) {
        Some(lead) if !std::ptr::eq(lead, e) => lead,
        _ => return write(out, e),
    };
    LEAD.with(|l| l.set(lead));
    let written = write(out, e);
    // Taken when the block is written, but cleared here whatever happens.
    LEAD.with(|l| l.set(std::ptr::null()));
    written
}

thread_local! {
    /// The block that [`statement_expr`] is to write in parentheses. It is
    /// the first thing written, so it is taken before any statement inside
    /// it sets another. Compared by address only, never read through.
    static LEAD: Cell<*const Expr> = const { Cell::new(std::ptr::null()) };
}

/// Writes the block `e`, which is `b`: in parentheses if it is the block
/// a statement begins with.
pub fn block_expr(out: &mut impl Write, e: &Expr, b: &Block) -> fmt::Result {
    let lead = LEAD.with(|l| std::ptr::eq(l.replace(std::ptr::null()), e));
    if !lead {
        return block(out, b);
    }
    out.write_char('(')?;
    block(out, b)?;
    out.write_char(')')
}

/// Whether `e` is one name, which alone in braces is a tuple.
fn is_name(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Path(p) if p.segments.len() == 1)
}
