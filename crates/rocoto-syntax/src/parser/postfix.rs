// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The postfix forms (§6.3, level 1), after an operand.
//!
//! They apply left to right to whatever is directly before them, so
//! `a.b(c)[0].d` is read as it is written:
//!
//! ```text
//!   a  .b(c)        MethodCall(a, b, [c])
//!      [0]          Index(…, 0)
//!      .d           Field(…, d)
//! ```
//!
//! A chain deepens the tree without the parser recursing, so each node's
//! depth is checked as it is built, as an infix chain's is. An argument
//! list may end with a comma, as any list may (§6).

use rocoto_ir::Span;

use super::Parser;
use super::error::{Expected, ParseError};
use super::operand::Parsed;
use crate::ast::{Call, Expr, ExprKind, Field, Ident, Index, MethodCall, Prec};
use crate::lexer::{Punct, TokenKind};

impl Parser<'_> {
    /// `base`, and any postfix forms after it.
    pub(super) fn postfix(&mut self, mut base: Parsed) -> Result<Parsed, ParseError> {
        while let Some(token) = self.peek(0)? {
            base = match token.kind {
                TokenKind::Punct(Punct::Dot) => {
                    self.bump();
                    let field = self.field()?;
                    if self.eat(Punct::LParen)?.is_some() {
                        let (args, depth, close) = self.args(token.span)?;
                        let span = base.outer.to(close);
                        let kind = ExprKind::MethodCall(MethodCall {
                            receiver: Box::new(base.expr),
                            method: field,
                            args,
                        });
                        Parsed::node(kind, span, &[base.depth, depth], token.span)?
                    } else {
                        let span = base.outer.to(field.span);
                        let kind = ExprKind::Field(Field {
                            base: Box::new(base.expr),
                            field,
                        });
                        Parsed::node(kind, span, &[base.depth], token.span)?
                    }
                }
                TokenKind::Punct(Punct::LParen) => {
                    self.bump();
                    let (args, depth, close) = self.args(token.span)?;
                    let span = base.outer.to(close);
                    let kind = ExprKind::Call(Call {
                        callee: Box::new(base.expr),
                        args,
                    });
                    Parsed::node(kind, span, &[base.depth, depth], token.span)?
                }
                TokenKind::Punct(Punct::LBracket) => {
                    self.bump();
                    self.deeper(token.span)?;
                    let index = self.climb(Prec::Or)?;
                    let close = self.expect(Punct::RBracket)?;
                    self.shallower();
                    let span = base.outer.to(close.span);
                    let kind = ExprKind::Index(Index {
                        base: Box::new(base.expr),
                        index: Box::new(index.expr),
                    });
                    Parsed::node(kind, span, &[base.depth, index.depth], token.span)?
                }
                _ => break,
            };
        }
        Ok(base)
    }

    /// The name after a `.`.
    fn field(&mut self) -> Result<Ident, ParseError> {
        match self.peek(0)? {
            Some(t) if matches!(t.kind, TokenKind::Ident | TokenKind::QuotedName) => {
                let (name, span) = self.segment(t)?;
                Ok(Ident { name, span })
            }
            _ => Err(self.unexpected(Expected::Name)?),
        }
    }

    /// The arguments after a `(`, which is taken, up to and including the
    /// `)`: the arguments, how deep the deepest is, and the `)`'s span.
    /// `at` is the span of the token that began the call.
    fn args(&mut self, at: Span) -> Result<(Vec<Expr>, usize, Span), ParseError> {
        self.deeper(at)?;
        let mut args = Vec::new();
        let mut depth = 0;
        let close = loop {
            if let Some(close) = self.eat(Punct::RParen)? {
                break close;
            }
            let arg = self.climb(Prec::Or)?;
            depth = depth.max(arg.depth);
            args.push(arg.expr);
            if self.eat(Punct::Comma)?.is_none() {
                match self.eat(Punct::RParen)? {
                    Some(close) => break close,
                    None => return Err(self.unexpected(Expected::CommaOr(Punct::RParen))?),
                }
            }
        };
        self.shallower();
        Ok((args, depth, close.span))
    }
}
