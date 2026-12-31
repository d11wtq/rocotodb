// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Operands: what an operator applies to (§6.3, level 1 and below).
//!
//! ```text
//!   email   arrow::flint   empty?   `Temp (°C)`    names and paths
//!   42   -128   0xff   12.50   1e6                 numbers
//!   $limit   self                                  a parameter, self
//!   ( … )                                          parentheses
//! ```
//!
//! Two rules of §2 are applied here, by checking that two tokens touch:
//! a `-` directly before a literal is part of it, and a `?` or `!`
//! directly after a bare name, or a parameter's, is part of the name.

use rocoto_ir::{MAX_NAME_LEN, Name, Span};

use super::error::{Expected, ParseError, ParseErrorKind};
use super::{Parser, too_deep};
use crate::ast::{Expr, ExprKind, Number, NumberKind, Path};
use crate::lexer::{Keyword, LexErrorKind, Punct, Token, TokenKind};

/// An expression, with what its parent needs to know about it.
pub(super) struct Parsed {
    pub(super) expr: Expr,
    /// How deep its tree is (§6.3): 1 for an operand with no operands,
    /// and 1 more for each operator or pair of parentheses above that.
    pub(super) depth: usize,
}

impl Parsed {
    /// A node made from `kind` and its children, which spans `span`.
    pub(super) fn node(kind: ExprKind, span: Span, children: &[usize]) -> Result<Self, ParseError> {
        let depth = 1 + children.iter().copied().max().unwrap_or(0);
        too_deep(depth, span)?;
        Ok(Parsed {
            expr: Expr { kind, span },
            depth,
        })
    }
}

impl Parser<'_> {
    /// An expression, as far as it goes.
    pub fn expr(&mut self) -> Result<Expr, ParseError> {
        Ok(self.operand()?.expr)
    }

    /// An operand: anything an operator can apply to.
    pub(super) fn operand(&mut self) -> Result<Parsed, ParseError> {
        let Some(token) = self.peek(0)? else {
            return Err(self.unexpected(Expected::Operand)?);
        };
        match token.kind {
            TokenKind::Punct(Punct::Minus) => {
                self.bump();
                // §2: a `-` directly before a literal is part of it.
                match self.peek(0)? {
                    Some(n) if n.span.start() == token.span.end() => match number_kind(n) {
                        Some(kind) => self.number(n, kind, Some(token)),
                        None => Err(self.unexpected(Expected::Operand)?),
                    },
                    _ => Err(self.unexpected(Expected::Operand)?),
                }
            }
            TokenKind::Punct(Punct::LParen) => {
                self.bump();
                self.deeper(token.span)?;
                let inner = self.operand()?;
                self.expect(Punct::RParen)?;
                self.shallower();
                // Parentheses are no node, but count as a level (§6.3),
                // which keeps the rule simple to state.
                let depth = inner.depth + 1;
                too_deep(depth, token.span)?;
                Ok(Parsed { depth, ..inner })
            }
            TokenKind::Ident | TokenKind::QuotedName => self.path(token),
            TokenKind::Param => {
                let (name, span) = self.segment(token)?;
                Parsed::node(ExprKind::Param(name), span, &[])
            }
            TokenKind::Keyword(Keyword::SelfValue) => {
                self.bump();
                Parsed::node(ExprKind::SelfValue, token.span, &[])
            }
            _ => match number_kind(token) {
                Some(kind) => self.number(token, kind, None),
                None => Err(self.unexpected(Expected::Operand)?),
            },
        }
    }

    /// A name, or a path of names joined by `::`, starting at `first`.
    fn path(&mut self, first: Token) -> Result<Parsed, ParseError> {
        let (name, mut span) = self.segment(first)?;
        let mut segments = vec![name];
        while self.eat(Punct::PathSep)?.is_some() {
            match self.peek(0)? {
                Some(t) if matches!(t.kind, TokenKind::Ident | TokenKind::QuotedName) => {
                    let (name, end) = self.segment(t)?;
                    segments.push(name);
                    span = span.to(end);
                }
                _ => return Err(self.unexpected(Expected::Name)?),
            }
        }
        Parsed::node(ExprKind::Path(Path { segments }), span, &[])
    }

    /// The name at `token`, a name, quoted name or parameter, and its
    /// span.
    ///
    /// A `?` or `!` directly after a bare name is part of it (§2):
    /// `empty?`, `save!`, `$ready?`. Only directly: `empty ?` is a name
    /// and a stray `?`. The lexer leaves them apart, since in a type `T?`
    /// is an option (§3.5).
    fn segment(&mut self, token: Token) -> Result<(Name, Span), ParseError> {
        self.bump();
        if matches!(token.kind, TokenKind::Ident | TokenKind::Param)
            && let Some(mark) = self.peek(0)?
            && matches!(mark.kind, TokenKind::Punct(Punct::Question | Punct::Bang))
            && mark.span.start() == token.span.end()
        {
            self.bump();
            let span = token.span.to(mark.span);
            let name = format!("{}{}", self.name(token).as_str(), self.text(mark.span));
            if name.len() > MAX_NAME_LEN {
                let (len, max) = (name.len(), MAX_NAME_LEN);
                let kind = ParseErrorKind::Lex(LexErrorKind::NameTooLong { len, max });
                return Err(ParseError { kind, span });
            }
            return Ok((Name::new(name), span));
        }
        Ok((self.name(token), token.span))
    }

    /// The name `token` gives, which is a name, quoted name or parameter.
    fn name(&self, token: Token) -> Name {
        Name::new(token.name(self.source).unwrap_or_default().into_owned())
    }

    /// The number literal `token`, after a `-` written directly before
    /// it, if there is one.
    fn number(
        &mut self,
        token: Token,
        kind: NumberKind,
        minus: Option<Token>,
    ) -> Result<Parsed, ParseError> {
        self.bump();
        let text = self.text(token.span);
        let span = minus.map_or(token.span, |m| m.span.to(token.span));
        let number = Number {
            kind,
            negative: minus.is_some(),
            text: text.to_owned(),
        };
        Parsed::node(ExprKind::Number(number), span, &[])
    }
}

/// Which kind of number `token` is, if it is one.
fn number_kind(token: Token) -> Option<NumberKind> {
    match token.kind {
        TokenKind::Int(radix) => Some(NumberKind::Int(radix)),
        TokenKind::Decimal => Some(NumberKind::Decimal),
        TokenKind::Float => Some(NumberKind::Float),
        _ => None,
    }
}
