// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The postfix forms (§6.3, level 1), after an operand.
//!
//! They apply left to right to whatever is directly before them, so
//! `a.b(c)[0].d { e }` is read as it is written:
//!
//! ```text
//!   a  .b(c)        MethodCall(a, b, [c])
//!      [0]          Index(…, 0)
//!      .d           Field(…, d)
//!      { e }        BraceForm(…, [e]), whose entries [`super::braces`]
//!                   reads (§7.2)
//! ```
//!
//! A chain deepens the tree without the parser recursing, so each node's
//! depth is checked as it is built, as an infix chain's is. An argument
//! list may end with a comma, as any list may (§6).

use rocoto_ir::Span;

use super::Parser;
use super::error::ParseError;
use super::operand::Parsed;
use crate::ast::{BraceForm, Call, Expr, ExprKind, Field, Index, MethodCall, Prec};
use crate::lexer::{Punct, TokenKind};

impl Parser<'_> {
    /// `base`, and any postfix forms after it.
    pub(super) fn postfix(&mut self, mut base: Parsed) -> Result<Parsed, ParseError> {
        while let Some(token) = self.peek(0)? {
            base = match token.kind {
                TokenKind::Punct(Punct::Dot) => {
                    self.bump();
                    let field = self.ident()?;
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
                    let index = self.in_head(false, |p| p.climb(Prec::Clause))?;
                    let close = self.expect(Punct::RBracket)?;
                    self.shallower();
                    let span = base.outer.to(close.span);
                    let kind = ExprKind::Index(Index {
                        base: Box::new(base.expr),
                        index: Box::new(index.expr),
                    });
                    Parsed::node(kind, span, &[base.depth, index.depth], token.span)?
                }
                // In a head, a `{` opens the body (§6.1).
                TokenKind::Punct(Punct::LBrace) if !self.head => {
                    self.bump();
                    self.brace_form(base, token.span)?
                }
                _ => break,
            };
        }
        Ok(base)
    }

    /// `base { … }`, from after its `{`, at `at`: on an operand, or on a
    /// clause that ends in a `}` of its own (§6.3).
    pub(super) fn brace_form(&mut self, base: Parsed, at: Span) -> Result<Parsed, ParseError> {
        let (entries, depth, close) = self.entries(at)?;
        let span = base.outer.to(close);
        let kind = ExprKind::BraceForm(BraceForm {
            base: Box::new(base.expr),
            entries,
        });
        Parsed::node(kind, span, &[base.depth, depth], at)
    }

    /// The arguments after a `(`, which is taken, up to and including the
    /// `)`: the arguments, how deep the deepest is, and the `)`'s span.
    /// `at` is the span of the token that began the call.
    fn args(&mut self, at: Span) -> Result<(Vec<Expr>, usize, Span), ParseError> {
        self.deeper(at)?;
        let args = self.in_head(false, |p| {
            p.list(Punct::RParen, |p| {
                let arg = p.climb(Prec::Clause)?;
                Ok((arg.expr, arg.depth))
            })
        })?;
        self.shallower();
        Ok(args)
    }
}
