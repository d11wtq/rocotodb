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
//!                   so an expression that begins with one is in ( )
//!   { (a) }         a block whose only content is a name: `{ a }` is
//!                   a tuple (§5)
//! ```

use std::fmt::{self, Write};

use super::expr::{operand_of, path, write};
use super::first::begins_with;
use super::name::name;
use crate::ast::{Block, Expr, ExprKind, Script, Stmt, StmtKind};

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

/// Writes `e` where a statement begins: in parentheses if its text would
/// begin with a block that is not all of it.
fn statement_expr(out: &mut impl Write, e: &Expr) -> fmt::Result {
    let is_block = |e: &Expr| matches!(e.kind, ExprKind::Block(_));
    operand_of(out, e, !is_block(e) && begins_with(e, is_block))
}

/// Whether `e` is one name, which alone in braces is a tuple.
fn is_name(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Path(p) if p.segments.len() == 1)
}
