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
//! loop is `syntax.chained_operator`. Prefix operators are operands
//! ([`super::operand`]).

use rocoto_ir::Span;

use super::Parser;
use super::error::{ParseError, ParseErrorKind};
use super::operand::Parsed;
use crate::ast::{Assoc, BinaryOp, Expr, ExprKind, Prec};
use crate::lexer::{Keyword, Punct, TokenKind};
use crate::stack;

impl Parser<'_> {
    /// An expression, as far as it goes.
    pub fn expr(&mut self) -> Result<Expr, ParseError> {
        Ok(self.climb(Prec::Or)?.expr)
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
        while let Some((op, at, width)) = self.operator()? {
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

    /// The infix operator at the next token, if there is one: which, its
    /// span, and how many tokens it is.
    fn operator(&mut self) -> Result<Option<(BinaryOp, Span, usize)>, ParseError> {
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
                    Some(next)
                        if next.kind == TokenKind::Ident && self.text(next.span) == "join" =>
                    {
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
