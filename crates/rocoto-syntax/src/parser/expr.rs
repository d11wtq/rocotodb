// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Expressions, by precedence climbing (§6.3).
//!
//! `Parser::climb` parses an operand, then takes operators for as long
//! as they bind at least as tightly as the level it was asked for. Each
//! operator's right operand is a climb of its own, at the next level up,
//! so a tighter operator after it is taken there, and a looser one is
//! left for an outer loop:
//!
//! ```text
//!   climb(Or)  a + b * c - d
//!     operand   a
//!     +         climb(Mul)  b * c       `*` binds at least as tightly as Mul
//!               ── stops at `-`, which binds more loosely
//!     -         climb(Mul)  d
//!   = (a + (b * c)) - d
//! ```
//!
//! `??` groups from the right, so its right operand is a climb at its own
//! level. Ranges and comparisons don't chain: a second one in the same
//! loop is `syntax.chained_operator`. `is` is a comparison whose right
//! side is a pattern ([`super::pattern`]), so it is taken in the same
//! loop, and chains with none of them. Prefix operators are operands
//! ([`super::operand`]). The clauses, looser than any operator, are taken
//! in the same loop too, when the climb is at their level
//! ([`super::clause`]).

use rocoto_ir::Span;

use super::Parser;
use super::error::{ParseError, ParseErrorKind};
use super::operand::Parsed;
use crate::ast::{Assoc, BinaryOp, Expr, ExprKind, Prec};
use crate::lexer::{Keyword, Punct, TokenKind};
use rocoto_ir::stack;

impl Parser<'_> {
    /// An expression, as far as it goes.
    pub fn expr(&mut self) -> Result<Expr, ParseError> {
        Ok(self.climb(Prec::Clause)?.expr)
    }

    /// An expression whose operators all bind at least as tightly as
    /// `min`.
    pub(super) fn climb(&mut self, min: Prec) -> Result<Parsed, ParseError> {
        // Every recursion of the parser passes through here.
        stack::guard(|| self.chain(min))
    }

    /// The body of [`Parser::climb`]: an operand and the chain of
    /// operators after it.
    fn chain(&mut self, min: Prec) -> Result<Parsed, ParseError> {
        let mut lhs = self.operand(min)?;
        let mut last: Option<BinaryOp> = None;
        // After a clause, only another clause: every operator binds more
        // tightly (§6.3), so one after `order by { k }` has no left operand.
        let mut clauses_only = false;
        // Whether what has been taken ends in a clause's own name or `}`,
        // or a brace form after one, so that a brace form may follow it
        // (§6.3).
        let mut takes_brace_form = false;
        loop {
            if takes_brace_form
                && !self.head
                && let Some(open) = self.peek(0)?
                && open.kind == TokenKind::Punct(Punct::LBrace)
            {
                self.bump();
                lhs = self.brace_form(lhs, open.span)?;
                continue;
            }
            if min <= Prec::Clause
                && let Some(word) = self.peek(0)?
                && word.kind == TokenKind::Keyword(Keyword::Where)
            {
                self.bump();
                lhs = self.where_clause(lhs, word.span)?;
                clauses_only = true;
                takes_brace_form = false;
                continue;
            }
            // The other clauses begin with contextual words (§2), but no
            // name can follow an operand, so after one each is its clause.
            if min <= Prec::Clause
                && let Some(word) = self.peek(0)?
                && let Some(which) = ["rename", "group", "ungroup", "order", "traverse"]
                    .into_iter()
                    .find(|w| self.is_word(word, w))
            {
                self.bump();
                lhs = match which {
                    "rename" => self.rename_clause(lhs, word.span)?,
                    "group" => self.group_clause(lhs, word.span)?,
                    "ungroup" => self.ungroup_clause(lhs, word.span)?,
                    "order" => self.order_clause(lhs, word.span)?,
                    _ => self.traverse_clause(lhs, word.span)?,
                };
                clauses_only = true;
                takes_brace_form =
                    matches!(&lhs.expr.kind, ExprKind::Clause(c) if c.takes_brace_form());
                continue;
            }
            if clauses_only {
                // Even where an outer chain would take it, as after the
                // value of a `return`, it would not read as it parses.
                if let Some(t) = self.peek(0)?
                    && (t.kind == TokenKind::Keyword(Keyword::Is) || self.operator()?.is_some())
                {
                    let kind = ParseErrorKind::AfterClause;
                    return Err(ParseError { kind, span: t.span });
                }
                break;
            }
            if min <= Prec::Compare
                && let Some(is) = self.peek(0)?
                && is.kind == TokenKind::Keyword(Keyword::Is)
            {
                if last.is_some_and(|l| l.prec() == Prec::Compare) {
                    let kind = ParseErrorKind::ChainedIs;
                    return Err(ParseError {
                        kind,
                        span: is.span,
                    });
                }
                self.bump();
                lhs = self.is(lhs, is.span)?;
                self.after_pattern()?;
                continue;
            }
            let Some((op, at, width)) = self.operator()? else {
                break;
            };
            if op.prec() < min {
                break;
            }
            if let Some(first) = last.filter(|l| l.prec() == op.prec())
                && op.assoc() == Assoc::None
            {
                let kind = ParseErrorKind::Chained { first, then: op };
                return Err(ParseError { kind, span: at });
            }
            for _ in 0..width {
                self.bump();
            }
            let rhs_min = match op.assoc() {
                Assoc::Right => op.prec(),
                Assoc::Left | Assoc::None => op.prec().tighter(),
            };
            self.deeper(at)?;
            let rhs = self.climb(rhs_min)?;
            self.shallower();
            let span = lhs.outer.to(rhs.outer);
            let depths = [lhs.depth, rhs.depth];
            let kind = ExprKind::Binary {
                op,
                lhs: Box::new(lhs.expr),
                rhs: Box::new(rhs.expr),
            };
            lhs = Parsed::node(kind, span, &depths, at)?;
            last = Some(op);
        }
        Ok(lhs)
    }

    /// Checks what follows the pattern of an `is`: no comparison or other
    /// `is`, which share its level and don't chain, and no tighter
    /// operator. A pattern ends where that operator's operand would go
    /// on, so it would take the whole `is`, as in `x is 1 + 2`.
    fn after_pattern(&mut self) -> Result<(), ParseError> {
        if let Some(t) = self.peek(0)?
            && t.kind == TokenKind::Keyword(Keyword::Is)
        {
            let kind = ParseErrorKind::ChainedIs;
            return Err(ParseError { kind, span: t.span });
        }
        let (kind, span) = match self.operator()? {
            Some((op, at, _)) if op.prec() == Prec::Compare => (ParseErrorKind::ChainedIs, at),
            Some((op, at, _)) if op.prec() > Prec::Compare => (ParseErrorKind::AfterPattern, at),
            _ => return Ok(()),
        };
        Err(ParseError { kind, span })
    }

    /// `value is p`, from after its `is`, at `at`. The pattern reaches as
    /// far as a pattern can (§6.2), so `x is some(n) and n > 0` ends it
    /// before `and`.
    fn is(&mut self, value: Parsed, at: Span) -> Result<Parsed, ParseError> {
        self.deeper(at)?;
        let p = self.pattern()?;
        self.shallower();
        let span = value.outer.to(p.outer);
        let depths = [value.depth, p.depth];
        let kind = ExprKind::Is {
            value: Box::new(value.expr),
            pattern: Box::new(p.pattern),
        };
        Parsed::node(kind, span, &depths, at)
    }

    /// The infix operator at the next token, if there is one: which, its
    /// span, and how many tokens it is.
    pub(super) fn operator(&mut self) -> Result<Option<(BinaryOp, Span, usize)>, ParseError> {
        let Some(token) = self.peek(0)? else {
            return Ok(None);
        };
        let op = match token.kind {
            TokenKind::Punct(p) => match punct_op(p) {
                Some(op) => op,
                None => return Ok(None),
            },
            TokenKind::Keyword(Keyword::And) => BinaryOp::And,
            TokenKind::Keyword(Keyword::Or) => BinaryOp::Or,
            // `join`, `compose`, `left` and `full` are contextual (§2):
            // after an operand, where a name can't go, they are operators.
            TokenKind::Ident => match self.text(token.span) {
                "join" => BinaryOp::Join,
                "compose" => BinaryOp::Compose,
                word @ ("left" | "full") => match self.peek(1)? {
                    Some(next) if self.is_word(next, "join") => {
                        let op = match word {
                            "left" => BinaryOp::LeftJoin,
                            _ => BinaryOp::FullJoin,
                        };
                        return Ok(Some((op, token.span.to(next.span), 2)));
                    }
                    _ => return Ok(None),
                },
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        Ok(Some((op, token.span, 1)))
    }
}

/// The operator a symbol is after an operand, if it is one.
fn punct_op(p: Punct) -> Option<BinaryOp> {
    use BinaryOp::*;
    Some(match p {
        Punct::Star => Mul,
        Punct::Slash => Div,
        Punct::Amp => Intersect,
        Punct::Plus => Add,
        Punct::Minus => Sub,
        Punct::Pipe => Union,
        Punct::Caret => Xor,
        Punct::Matching => Matching,
        Punct::NotMatching => NotMatching,
        Punct::Coalesce => Coalesce,
        Punct::DotDot => Range,
        Punct::DotDotLt => RangeExclusive,
        Punct::Eq => Eq,
        Punct::Ne => Ne,
        Punct::Lt => Lt,
        Punct::Le => Le,
        Punct::Gt => Gt,
        Punct::Ge => Ge,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_symbol_operator_is_written_as_its_symbol() {
        for p in Punct::ALL {
            if let Some(op) = punct_op(*p) {
                assert_eq!(op.as_str(), p.as_str());
            }
        }
    }
}
