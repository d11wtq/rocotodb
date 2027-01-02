// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Statements, blocks and scripts.
//!
//! A block is written on one line, each statement with its `;`, and the
//! value last, without one: `{ let n = 1; n + 1 }`. A script puts each
//! statement on a line of its own, each with its `;`, which at the top
//! level only separates them (§13).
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

use super::expr::{operand_of, path, write};
use super::first::leading;
use super::name::name;
use super::{scoped, ty};
use rocoto_ir::Name;

use crate::ast::{Block, Expr, ExprKind, Script, Stmt, StmtKind, Type};

/// `script` as text, a statement to a line.
///
/// ```
/// use rocoto_syntax::{parse_script, print};
///
/// let script = parse_script("let n = 1 ; n:=n+1 ; { n; } - x").unwrap();
/// assert_eq!(print::script(&script), "let n = 1;\nn := n + 1;\n{ n; };\n-x;\n");
/// let swap = parse_script("a:=b,b:=a").unwrap();
/// assert_eq!(print::script(&swap), "a := b, b := a;\n");
/// ```
pub fn script(script: &Script) -> String {
    let mut out = String::new();
    for s in &script.stmts {
        // Writing to a `String` can't fail.
        let _ = stmt(&mut out, s);
        out.push_str(";\n");
    }
    out
}

/// Writes the block `b`, which after a head is a body (§6.1).
pub fn body(out: &mut impl Write, b: &Block) -> fmt::Result {
    write_block(out, b, false)
}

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
    write_block(out, b, true)
}

/// Writes the block `b`, with its value in parentheses if it is a name
/// alone and `tuple_if_bare`, since `{ a }` is then a tuple.
fn write_block(out: &mut impl Write, b: &Block, tuple_if_bare: bool) -> fmt::Result {
    out.write_str("{ ")?;
    for s in &b.stmts {
        stmt(out, s)?;
        out.write_str("; ")?;
    }
    match &b.value {
        // `{ a }` is a tuple.
        Some(value) if tuple_if_bare && b.stmts.is_empty() && is_name(value) => {
            operand_of(out, value, true)?
        }
        Some(value) => statement_expr(out, value)?,
        None => {}
    }
    out.write_str(if b.value.is_some() { " }" } else { "}" })
}

/// Writes the statement `s`, without its `;`.
fn stmt(out: &mut impl Write, s: &Stmt) -> fmt::Result {
    match &s.kind {
        StmtKind::Let(l) => declaration(
            out,
            l.stored,
            "let ",
            &l.name.name,
            l.ty.as_ref(),
            l.value.as_ref(),
        ),
        StmtKind::Const(c) => declaration(
            out,
            c.stored,
            "const ",
            &c.name.name,
            c.ty.as_ref(),
            Some(&c.value),
        ),
        StmtKind::Assign(assigns) => {
            for (i, a) in assigns.iter().enumerate() {
                if i > 0 {
                    out.write_str(", ")?;
                }
                path(out, &a.target)?;
                out.write_str(" := ")?;
                write(out, &a.value)?;
            }
            Ok(())
        }
        StmtKind::Expr(e) => statement_expr(out, e),
    }
}

/// Writes `stored let x: T = value`, or with `const`, with no `= value`
/// if there is none.
///
/// ```
/// use rocoto_syntax::{parse_script, print};
///
/// let s = parse_script("stored const MAX:i32=100;let n=MAX;stored let ids:sequence<i64>").unwrap();
/// assert_eq!(
///     print::script(&s),
///     "stored const MAX: i32 = 100;\nlet n = MAX;\nstored let ids: sequence<i64>;\n"
/// );
/// ```
fn declaration(
    out: &mut impl Write,
    stored: bool,
    word: &str,
    x: &Name,
    t: Option<&Type>,
    value: Option<&Expr>,
) -> fmt::Result {
    if stored {
        out.write_str("stored ")?;
    }
    out.write_str(word)?;
    name(out, x)?;
    if let Some(t) = t {
        out.write_str(": ")?;
        ty::write(out, t)?;
    }
    match value {
        Some(value) => {
            out.write_str(" = ")?;
            write(out, value)
        }
        None => Ok(()),
    }
}

/// Writes `e` where a statement begins. If its text would begin with a
/// block that is not all of it, that block is written in parentheses:
/// `({ a; }) + b`.
///
/// Only that block, not all of `e`: parentheses are a level (§6.3), and
/// around all of `e` they would add one to every operand, so a tree at
/// the limit could print as text past it.
pub(super) fn statement_expr(out: &mut impl Write, e: &Expr) -> fmt::Result {
    let lead = match leading(e, ends_a_statement) {
        Some(lead) if !std::ptr::eq(lead, e) => lead,
        _ => return write(out, e),
    };
    // Taken when the block is written, and put back after, even if the
    // writer panics.
    scoped::with(&LEAD, std::ptr::from_ref(lead), || write(out, e))
}

thread_local! {
    /// The block that [`statement_expr`] is to write in parentheses. It is
    /// the first thing written, so it is taken before any statement inside
    /// it sets another. Compared by address only, never read through.
    static LEAD: Cell<*const Expr> = const { Cell::new(std::ptr::null()) };
}

/// Whether `e` ends a statement or an arm that begins with it, as a block,
/// an `if`, a `match`, a `while` and a `for` do (§6.2, §10).
fn ends_a_statement(e: &Expr) -> bool {
    matches!(
        e.kind,
        ExprKind::Block(_)
            | ExprKind::If(_)
            | ExprKind::Match(_)
            | ExprKind::While(_)
            | ExprKind::For(_)
    )
}

/// Whether `e` is what a statement's writer is to put in parentheses. The
/// first such form written takes the mark, so no other one does.
pub fn is_lead(e: &Expr) -> bool {
    ends_a_statement(e) && LEAD.with(|l| std::ptr::eq(l.replace(std::ptr::null()), e))
}

/// Whether `e` is one name, which alone in braces is a tuple.
fn is_name(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Path(p) if p.segments.len() == 1)
}
