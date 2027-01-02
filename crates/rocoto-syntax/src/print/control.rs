// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Conditionals, matches and loops, and the heads they begin with (§3.8,
//! §6.1, §6.2).
//!
//! In a head, a `{` opens the body, so what would write one at the head's
//! own level is written in parentheses: a brace form, a tuple or a block.
//! Only that, not the whole head, since any text for the tree must have
//! those parentheses and no others (see [`super`]):
//!
//! ```text
//!   If(Eq(BraceForm(t, sno), key))    if (t { sno }) = key { … }
//!   If(Call(f, Tuple(a)))             if f({ a }) { … }, already in ( )
//! ```
//!
//! Whether the printer is in a head is kept beside it, as the block that
//! begins a statement is ([`super::stmt`]), and brackets clear it.

use std::cell::Cell;
use std::fmt::{self, Write};

use super::expr::write;
use super::{clause, pattern, scoped, stmt};
use crate::ast::{Expr, ExprKind, For, If, Match, While};

thread_local! {
    /// Whether what is being written is in a head, not in brackets.
    static HEAD: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` in a head, if `head`, or out of one, as it was before after.
pub fn in_head<T>(head: bool, f: impl FnOnce() -> T) -> T {
    scoped::with(&HEAD, head, f)
}

/// Whether what is being written is in a head, not in brackets.
pub fn in_a_head() -> bool {
    HEAD.with(Cell::get)
}

/// Whether `e` must be written in parentheses, being in a head where its
/// `{` would open the body.
pub fn opens_body(e: &Expr) -> bool {
    in_a_head()
        && matches!(
            e.kind,
            ExprKind::BraceForm(_) | ExprKind::Tuple(_) | ExprKind::Block(_)
        )
}

/// Writes the `if` `i`.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("if a{x}else if(t{b})=k{y}else{z}").unwrap();
/// assert_eq!(print::expr(&e), "if a { x } else if (t { b }) = k { y } else { z }");
/// ```
pub fn if_expr(out: &mut impl Write, i: &If) -> fmt::Result {
    for (n, branch) in i.branches.iter().enumerate() {
        out.write_str(if n == 0 { "if " } else { " else if " })?;
        head(out, &branch.cond)?;
        out.write_char(' ')?;
        body(out, &branch.body)?;
    }
    if let Some(otherwise) = &i.otherwise {
        out.write_str(" else ")?;
        body(out, otherwise)?;
    }
    Ok(())
}

/// Writes the `match` `m`, on one line.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("match s{n where n>1=>a,_=>{b;}}").unwrap();
/// assert_eq!(print::expr(&e), "match s { n where n > 1 => a, _ => { b; } }");
/// ```
pub fn match_expr(out: &mut impl Write, m: &Match) -> fmt::Result {
    out.write_str("match ")?;
    head(out, &m.scrutinee)?;
    if m.arms.is_empty() {
        return out.write_str(" {}");
    }
    out.write_str(" { ")?;
    in_head(false, || {
        for (i, arm) in m.arms.iter().enumerate() {
            if i > 0 {
                out.write_str(", ")?;
            }
            pattern::write(out, &arm.pattern)?;
            if let Some(guard) = &arm.guard {
                out.write_str(" where ")?;
                // It takes no clause, since one would go on to `=>`.
                clause::operand(out, guard)?;
            }
            out.write_str(" => ")?;
            // A body that begins with a block ends there, as a statement
            // does, so one that goes on has that block in parentheses.
            stmt::statement_expr(out, &arm.body)?;
        }
        Ok(())
    })?;
    out.write_str(" }")
}

/// Writes the `for` `f`. Its pattern is in the head.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("for (w{a}) in r{b;}").unwrap();
/// assert_eq!(print::expr(&e), "for (w { a }) in r { b; }");
/// ```
pub fn for_expr(out: &mut impl Write, f: &For) -> fmt::Result {
    out.write_str("for ")?;
    in_head(true, || pattern::write(out, &f.pattern))?;
    out.write_str(" in ")?;
    head(out, &f.iter)?;
    out.write_char(' ')?;
    body(out, &f.body)
}

/// Writes the `while` `w`.
pub fn while_expr(out: &mut impl Write, w: &While) -> fmt::Result {
    out.write_str("while ")?;
    head(out, &w.cond)?;
    out.write_char(' ')?;
    body(out, &w.body)
}

/// Writes the head `e`.
fn head(out: &mut impl Write, e: &Expr) -> fmt::Result {
    in_head(true, || write(out, e))
}

/// Writes the body `e`, a block, which after a head is never a tuple.
fn body(out: &mut impl Write, e: &Expr) -> fmt::Result {
    match &e.kind {
        ExprKind::Block(b) => in_head(false, || stmt::body(out, b)),
        // The parser gives no other, but any expression is one in braces.
        _ => in_head(false, || {
            out.write_str("{ ")?;
            write(out, e)?;
            out.write_str(" }")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Branch;
    use crate::parse_expr;
    use crate::print::expr;

    #[test]
    fn a_body_that_is_no_block_is_written_in_braces() {
        let (a, b) = (parse_expr("a").unwrap(), parse_expr("b + 1").unwrap());
        let e = Expr {
            span: a.span,
            kind: ExprKind::If(If {
                branches: vec![Branch { cond: a, body: b }],
                otherwise: None,
            }),
        };
        assert_eq!(expr(&e), "if a { b + 1 }");
    }
}
