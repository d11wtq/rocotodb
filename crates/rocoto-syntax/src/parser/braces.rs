// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The entries between a brace form's braces (§5, §7.2).
//!
//! ```text
//!   s { sno, status: 20, ...supplier, ... except { city } }
//!       ───  ──────────  ───────────  ──────────────────
//!       pun  named       spread       rest, but for city
//! ```
//!
//! A spread's value is an operand, as a prefix operator's is (§7.3), so
//! `...t.supplier` spreads a field and `...(a ?? b)` needs parentheses.
//! `except` is a contextual word (§2). After `...` or what it spreads, it
//! begins the names to leave out when a `{` follows it, so
//! `...except { a }` is a rest without `a`, and `` ...`except` { a } ``
//! spreads a projection of a variable named `except` (§6.3).

use rocoto_ir::Span;

use super::Parser;
use super::error::{Expected, ParseError};
use crate::ast::{Entry, Ident, Prec, Spread};
use crate::lexer::{Punct, Token, TokenKind};

impl Parser<'_> {
    /// The entries after a `{`, which is taken, up to and including the
    /// `}`: the entries, how deep the deepest value is, and the `}`'s
    /// span. `at` is the `{`'s span.
    pub(super) fn entries(&mut self, at: Span) -> Result<(Vec<Entry>, usize, Span), ParseError> {
        self.deeper(at)?;
        let entries = self.list(Punct::RBrace, Parser::entry)?;
        self.shallower();
        Ok(entries)
    }

    /// One entry, and how deep its value is: 0 if it has none.
    fn entry(&mut self) -> Result<(Entry, usize), ParseError> {
        match self.peek(0)? {
            Some(dots) if dots.kind == TokenKind::Punct(Punct::Ellipsis) => {
                self.bump();
                self.spread(dots)
            }
            Some(t) if matches!(t.kind, TokenKind::Ident | TokenKind::QuotedName) => {
                let name = self.ident()?;
                if self.eat(Punct::Colon)?.is_none() {
                    return Ok((Entry::Pun(name), 0));
                }
                let value = self.climb(Prec::Clause)?;
                let entry = Entry::Named {
                    name,
                    value: value.expr,
                };
                Ok((entry, value.depth))
            }
            _ => Err(self.unexpected(Expected::Entry)?),
        }
    }

    /// A spread, after its `...`, which is taken.
    fn spread(&mut self, dots: Token) -> Result<(Entry, usize), ParseError> {
        let ends = matches!(
            self.peek(0)?,
            Some(t) if matches!(t.kind, TokenKind::Punct(Punct::Comma | Punct::RBrace))
        );
        let (value, depth, mut span) = if ends || self.except_ahead()? {
            (None, 0, dots.span)
        } else {
            let value = self.climb(Prec::Prefix)?;
            let span = dots.span.to(value.outer);
            (Some(Box::new(value.expr)), value.depth, span)
        };
        let mut except = Vec::new();
        if self.except_ahead()? {
            let (names, close) = self.except_names()?;
            except = names;
            span = span.to(close);
        }
        Ok((
            Entry::Spread(Spread {
                value,
                except,
                span,
            }),
            depth,
        ))
    }

    /// Whether the next tokens are the word `except` and a `{`. The token
    /// after is read only after `except`, so that an error further on is
    /// not reported before the one here.
    pub(super) fn except_ahead(&mut self) -> Result<bool, ParseError> {
        match self.peek(0)? {
            Some(word) if self.is_word(word, "except") => {
                let open = self.peek(1)?.map(|t| t.kind);
                Ok(open == Some(TokenKind::Punct(Punct::LBrace)))
            }
            _ => Ok(false),
        }
    }

    /// The names after `except`, from the `except`, which
    /// [`Parser::except_ahead`] found, to the `}`, whose span comes too.
    pub(super) fn except_names(&mut self) -> Result<(Vec<Ident>, Span), ParseError> {
        self.bump();
        self.bump();
        let (names, _, close) = self.list(Punct::RBrace, |p| Ok((p.ident()?, 0)))?;
        Ok((names, close))
    }

    /// A name, bare or quoted, as an attribute, field or method.
    pub(super) fn ident(&mut self) -> Result<Ident, ParseError> {
        match self.peek(0)? {
            Some(t) if matches!(t.kind, TokenKind::Ident | TokenKind::QuotedName) => {
                let (name, span) = self.segment(t)?;
                Ok(Ident { name, span })
            }
            _ => Err(self.unexpected(Expected::Name)?),
        }
    }
}
