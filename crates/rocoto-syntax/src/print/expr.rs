// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Expressions, with the fewest parentheses that keep their shape.
//!
//! An operand needs parentheses when it binds more loosely than the
//! operator it belongs to, or as loosely, on the side that operator
//! doesn't group toward (§6.3):
//!
//! ```text
//!   operator groups   left operand needs ( )   right operand needs ( )
//!   left (a - b)      looser                   as loose or looser
//!   right (a ?? b)    as loose or looser       looser
//!   not at all (<)    as loose or looser       as loose or looser
//! ```
//!
//! A prefix operator's operand needs them when it binds more loosely
//! than the prefix: `-(a + b)`, but `not a = b`. So does what a postfix
//! form applies to, unless it is an operand or a postfix form itself:
//! `(a + b).f`, `(-x).abs()`, but `-1.abs()`, whose `-` is the literal's. One more case: `-`
//! written directly before a literal is part of it (§2), so negating a
//! literal is written with a space, `- 1`, which keeps it a negation, as
//! is negating anything whose text begins with one: `- 1.abs()`.

use std::fmt::{self, Write};

use super::first::begins_with;
use super::name::{name, quoted};
use super::{clause, control, jump, pattern, stmt, string};
use crate::ast::{Assoc, BinaryOp, Entry, Expr, ExprKind, Path, Prec, UnaryOp};
use crate::stack;

/// `e` as text.
///
/// ```
/// use rocoto_syntax::{parse_expr, print};
///
/// let e = parse_expr("((a + b)) * (c)").unwrap();
/// assert_eq!(print::expr(&e), "(a + b) * c");
/// ```
pub fn expr(e: &Expr) -> String {
    let mut out = String::new();
    // Writing to a `String` can't fail.
    let _ = write(&mut out, e);
    out
}

/// Writes `e` as text.
pub fn write(out: &mut impl Write, e: &Expr) -> fmt::Result {
    stack::guard(|| write_node(out, e))
}

/// The body of [`write`], for one node.
fn write_node(out: &mut impl Write, e: &Expr) -> fmt::Result {
    if control::opens_body(e) || stmt::is_lead(e) || jump::is_trail(e) {
        return control::in_head(false, || {
            out.write_char('(')?;
            write_kind(out, e)?;
            out.write_char(')')
        });
    }
    write_kind(out, e)
}

/// Writes `e`'s node, without parentheses around it.
fn write_kind(out: &mut impl Write, e: &Expr) -> fmt::Result {
    match &e.kind {
        ExprKind::Path(p) => path(out, p),
        ExprKind::Number(n) => {
            if n.negative {
                out.write_char('-')?;
            }
            out.write_str(&n.text)
        }
        // A parameter's name is always bare: the lexer reads no other.
        ExprKind::Param(param) => write!(out, "${}", param.as_str()),
        ExprKind::SelfValue => out.write_str("self"),
        ExprKind::Bool(b) => out.write_str(if *b { "true" } else { "false" }),
        ExprKind::Str(s) => string::string(out, s),
        ExprKind::Bytes(b) => string::bytes(out, b),
        ExprKind::Block(b) => stmt::block(out, b),
        ExprKind::If(i) => control::if_expr(out, i),
        ExprKind::While(w) => control::while_expr(out, w),
        ExprKind::Match(m) => control::match_expr(out, m),
        ExprKind::For(f) => control::for_expr(out, f),
        ExprKind::Break | ExprKind::Continue | ExprKind::Return(_) | ExprKind::Closure(_) => {
            jump::jump(out, e)
        }
        ExprKind::Clause(c) => clause::clause(out, c),
        ExprKind::Is { value, pattern: p } => {
            let next = jump::Follower {
                continues: true,
                begins: false,
                limit: false,
            };
            followed(out, value, is_value_needs_parentheses(value), next)?;
            out.write_str(" is ")?;
            pattern::write(out, p)
        }
        ExprKind::Unary { op, operand } => {
            out.write_str(op.as_str())?;
            let parenthesize = operand_needs_parentheses(*op, operand);
            if *op == UnaryOp::Not || !parenthesize && begins_with_literal(operand) {
                out.write_char(' ')?;
            }
            operand_of(out, operand, parenthesize)
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let p = op.prec();
            let lhs_needs = lhs_needs_parentheses(*op, lhs);
            followed(out, lhs, lhs_needs, jump::operator(*op))?;
            // Ranges are written tight, as the spec writes them: `1..n`.
            // No operand begins or ends with a `.`, so the `..` stays one
            // token.
            match p {
                Prec::Range => out.write_str(op.as_str())?,
                _ => write!(out, " {} ", op.as_str())?,
            }
            operand_of(out, rhs, rhs_needs_parentheses(*op, rhs))
        }
        ExprKind::Field(f) => {
            base(out, &f.base)?;
            out.write_char('.')?;
            name(out, &f.field.name)
        }
        // A field that is called is in parentheses, `(t.f)()`, since
        // `t.f()` is a method call (§6).
        ExprKind::Call(c) => {
            operand_of(out, &c.callee, callee_needs_parentheses(&c.callee))?;
            args(out, &c.args)
        }
        ExprKind::MethodCall(m) => {
            base(out, &m.receiver)?;
            out.write_char('.')?;
            name(out, &m.method.name)?;
            args(out, &m.args)
        }
        ExprKind::Index(i) => {
            base(out, &i.base)?;
            out.write_char('[')?;
            control::in_head(false, || write(out, &i.index))?;
            out.write_char(']')
        }
        // `tuple { … }` is a tuple (§6.3), so a variable named `tuple` is
        // quoted before a brace form.
        ExprKind::BraceForm(b) => {
            match word(&b.base, "tuple") {
                Some(path) => quoted(out, &path.segments[0])?,
                None if takes_brace_form(&b.base) => write(out, &b.base)?,
                None => base(out, &b.base)?,
            }
            out.write_char(' ')?;
            entries(out, &b.entries)
        }
        // `tuple { … }` and `{ … }` are the same tuple, and a `{` that
        // begins one is always read as one: its first entry is a name or a
        // `...`, or it has none.
        ExprKind::Tuple(t) => entries(out, &t.entries),
    }
}

/// Writes a brace form's entries, in their braces.
fn entries(out: &mut impl Write, entries: &[Entry]) -> fmt::Result {
    if entries.is_empty() {
        return out.write_str("{}");
    }
    out.write_str("{ ")?;
    for (i, entry) in entries.iter().enumerate() {
        if i > 0 {
            out.write_str(", ")?;
        }
        match entry {
            Entry::Pun(n) => name(out, &n.name)?,
            Entry::Named { name: n, value } => {
                name(out, &n.name)?;
                out.write_str(": ")?;
                write(out, value)?;
            }
            Entry::Spread(s) => {
                out.write_str("...")?;
                if let Some(value) = &s.value {
                    // `except` is a word, which a bare `return` would
                    // take as its value.
                    let next = jump::Follower {
                        continues: false,
                        begins: !s.except.is_empty(),
                        limit: false,
                    };
                    spread(out, value, next)?;
                }
                if !s.except.is_empty() {
                    out.write_str(" except { ")?;
                    for (i, n) in s.except.iter().enumerate() {
                        if i > 0 {
                            out.write_str(", ")?;
                        }
                        name(out, &n.name)?;
                    }
                    out.write_str(" }")?;
                }
            }
        }
    }
    out.write_str(" }")
}

/// Writes what a spread spreads, which `next` follows, in parentheses if
/// it binds more loosely than a prefix operator's operand, which a
/// `return v` does not, as it reaches to the right.
///
/// Written bare after `...`, `except {` leaves names out (§6.3), so a
/// value whose text begins that way has its `except` quoted, as in
/// `` ...`except` { a } ``. Quoting adds no level, as parentheses would,
/// so the text stays no deeper than the tree.
fn spread(out: &mut impl Write, value: &Expr, next: jump::Follower) -> fmt::Result {
    if prec(value) < Prec::Prefix && !reaches(value) {
        return operand_of(out, value, true);
    }
    jump::followed(value, next, || {
        if !begins_with_except_brace(value) {
            return write(out, value);
        }
        // The text's first word is that `except`, so the printer writes
        // it first, and alone.
        let mut quoting = QuoteFirst {
            out,
            word: "except",
            first: true,
        };
        write(&mut quoting, value)
    })
}

/// Whether `e`'s text begins with `except {`: a brace form on the bare
/// name `except`.
fn begins_with_except_brace(e: &Expr) -> bool {
    begins_with(
        e,
        |e| matches!(&e.kind, ExprKind::BraceForm(b) if word(&b.base, "except").is_some()),
    )
}

/// A writer that quotes `word`, such as `except`, if it is the first
/// thing written. It writes through `dyn`, so that a spread inside a
/// spread needs no new type.
pub(super) struct QuoteFirst<'w> {
    pub(super) out: &'w mut dyn Write,
    pub(super) word: &'static str,
    pub(super) first: bool,
}

impl Write for QuoteFirst<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if std::mem::take(&mut self.first) && s == self.word {
            return write!(self.out, "`{s}`");
        }
        self.out.write_str(s)
    }
}

/// `e`, if it is the one bare name `text`.
pub(super) fn word<'e>(e: &'e Expr, text: &str) -> Option<&'e Path> {
    match &e.kind {
        ExprKind::Path(p) if p.segments.len() == 1 && p.segments[0].as_str() == text => Some(p),
        _ => None,
    }
}

/// Writes what a postfix form applies to, in parentheses if it binds
/// more loosely: `(a + b).f`, `(-x).abs()`.
fn base(out: &mut impl Write, e: &Expr) -> fmt::Result {
    operand_of(out, e, prec(e) < Prec::Postfix)
}

/// Whether `e` is a clause that ends in a name or a `}` of its own, or a
/// brace form on one, after which a brace form applies to the whole
/// (§6.3).
pub(super) fn takes_brace_form(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Clause(c) => c.takes_brace_form(),
        ExprKind::BraceForm(b) => takes_brace_form(&b.base),
        _ => false,
    }
}

/// Whether what is called is written in parentheses: if it binds more
/// loosely, or is a field, since `t.f()` is a method call (§6).
pub(super) fn callee_needs_parentheses(callee: &Expr) -> bool {
    matches!(callee.kind, ExprKind::Field(_)) || prec(callee) < Prec::Postfix
}

/// Writes an argument list, in its parentheses.
fn args(out: &mut impl Write, args: &[Expr]) -> fmt::Result {
    out.write_char('(')?;
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            out.write_str(", ")?;
        }
        control::in_head(false, || write(out, arg))?;
    }
    out.write_char(')')
}

/// Writes `e`, in parentheses if `parenthesize`.
pub(super) fn operand_of(out: &mut impl Write, e: &Expr, parenthesize: bool) -> fmt::Result {
    if parenthesize {
        control::in_head(false, || {
            out.write_char('(')?;
            write(out, e)?;
            out.write_char(')')
        })
    } else {
        write(out, e)
    }
}

/// Whether `e`'s text begins with a number literal without a `-`, as
/// `1`, `1.abs()` and `0xff[i]` do: written directly after a `-`, that
/// `-` would be the literal's (§2), so a negation needs a space.
///
/// Only called where `e` is not in parentheses.
fn begins_with_literal(e: &Expr) -> bool {
    begins_with(e, |e| matches!(&e.kind, ExprKind::Number(n) if !n.negative))
}

/// Whether what `is` tests is written in parentheses: if it binds as
/// loosely as a comparison, since those don't chain, or more loosely.
pub(super) fn is_value_needs_parentheses(value: &Expr) -> bool {
    prec(value) <= Prec::Compare
}

/// Whether the left operand of `op` is written in parentheses: if it
/// binds more loosely, or as loosely and `op` doesn't group to the left.
/// Writes `e`, an operand that something follows, in parentheses if
/// `parenthesize`, or else with the `return` it ends in marked if that
/// `return` would go on ([`jump`]).
fn followed(
    out: &mut impl Write,
    e: &Expr,
    parenthesize: bool,
    next: jump::Follower,
) -> fmt::Result {
    match parenthesize {
        true => operand_of(out, e, true),
        false => jump::followed(e, next, || write(out, e)),
    }
}

/// Whether `rhs`, the right operand of `op`, needs parentheses. A
/// `return v` needs none for its own sake: it binds as loosely as
/// anything, but nothing of the operator's goes after it.
pub(super) fn rhs_needs_parentheses(op: BinaryOp, rhs: &Expr) -> bool {
    let (p, right) = (op.prec(), prec(rhs));
    !reaches(rhs) && (right < p || (right == p && op.assoc() != Assoc::Right))
}

/// Whether `operand`, the operand of the prefix operator `op`, needs
/// parentheses, which a `return v` does not, as a right operand does not.
pub(super) fn operand_needs_parentheses(op: UnaryOp, operand: &Expr) -> bool {
    !reaches(operand) && prec(operand) < op.prec()
}

/// Whether `e` is a form whose operand reaches as far right as it can.
pub(super) fn reaches(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Return(Some(_)) | ExprKind::Closure(_))
}

pub(super) fn lhs_needs_parentheses(op: BinaryOp, lhs: &Expr) -> bool {
    let (p, left) = (op.prec(), prec(lhs));
    left < p || (left == p && op.assoc() != Assoc::Left)
}

/// Writes the path `p`: names joined by `::`.
pub(super) fn path(out: &mut impl Write, p: &Path) -> fmt::Result {
    for (i, segment) in p.segments.iter().enumerate() {
        if i > 0 {
            out.write_str("::")?;
        }
        name(out, segment)?;
    }
    Ok(())
}

/// How loosely `e` binds, as text without parentheses around it.
pub(super) fn prec(e: &Expr) -> Prec {
    match &e.kind {
        ExprKind::Unary { op, .. } => op.prec(),
        ExprKind::Binary { op, .. } => op.prec(),
        ExprKind::Is { .. } => Prec::Compare,
        // On a clause, it is as loose as the clause.
        ExprKind::BraceForm(b) if takes_brace_form(&b.base) => Prec::Clause,
        ExprKind::Field(_)
        | ExprKind::Call(_)
        | ExprKind::MethodCall(_)
        | ExprKind::Index(_)
        | ExprKind::BraceForm(_) => Prec::Postfix,
        ExprKind::Path(_)
        | ExprKind::Number(_)
        | ExprKind::Param(_)
        | ExprKind::SelfValue
        | ExprKind::Bool(_)
        | ExprKind::Str(_)
        | ExprKind::Bytes(_)
        | ExprKind::Block(_)
        | ExprKind::If(_)
        | ExprKind::While(_)
        | ExprKind::Match(_)
        | ExprKind::For(_)
        | ExprKind::Tuple(_) => Prec::Atom,
        // No postfix form may follow them (§6.3), so before one they are
        // in parentheses, as a prefix operator is.
        ExprKind::Break | ExprKind::Continue | ExprKind::Return(None) => Prec::Prefix,
        ExprKind::Return(Some(_)) | ExprKind::Closure(_) => Prec::Reach,
        ExprKind::Clause(_) => Prec::Clause,
    }
}
