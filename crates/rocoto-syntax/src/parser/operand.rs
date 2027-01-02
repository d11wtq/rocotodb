// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Operands: what an operator applies to (§6.3, level 1 and below).
//!
//! ```text
//!   email   arrow::flint   empty?   `Temp (°C)`    names and paths
//!   42   -128   0xff   12.50   1e6                 numbers
//!   "total: #{n}"   r"C:\temp"   b"\x7f"   br"\d"   strings and bytes
//!   $limit   self                                  a parameter, self
//!   ( … )                                          parentheses
//!   { let x = 1; x + 1 }                           a block (§10)
//!   { sno, status: 20 }   tuple { sno }            a tuple (§5)
//!   if a { b } else { c }   while a { b }          control flow (§6.1)
//!   match a { p => b }                             a match (§6.2)
//!   break   continue   return a                    jumps (§10)
//!   |x| x * 2                                      a closure (§10)
//!   for p in a { b }                               a loop (§3.8)
//!   -a   not a                                     prefix operators
//! ```
//!
//! An operand that is no prefix operator may have postfix forms after
//! it ([`super::postfix`]): `t.sno`, `f(x)`.
//!
//! A prefix operator's operand is a climb at its own level (§6.3), so
//! `-a * b` is `(-a) * b`, and `not a = b` is `not (a = b)`. `not` may
//! begin only an operand that may bind as loosely as it does, so
//! `a = not b` needs parentheses.
//!
//! Two rules of §2 are applied here, by checking that two tokens touch:
//! a `-` directly before a literal is part of it, and a `?` or `!`
//! directly after a bare name, or a parameter's, is part of the name.

use rocoto_ir::{MAX_NAME_LEN, Name, Span};

use super::error::{Expected, ParseError, ParseErrorKind};
use super::{Parser, too_deep};
use crate::ast::{Expr, ExprKind, Number, NumberKind, Path, Prec, UnaryOp};
use crate::lexer::{Keyword, LexErrorKind, Punct, Token, TokenKind};

/// An expression, with what its parent needs to know about it.
pub(super) struct Parsed {
    pub(super) expr: Expr,
    /// Its span with any parentheses around it, for its parent's span.
    pub(super) outer: Span,
    /// How deep its tree is (§6.3): 1 for an operand with no operands,
    /// and 1 more for each operator or pair of parentheses above that.
    pub(super) depth: usize,
}

impl Parsed {
    /// An operand with no operands of its own.
    pub(super) fn leaf(kind: ExprKind, span: Span) -> Result<Self, ParseError> {
        Parsed::node(kind, span, &[], span)
    }

    /// A node made from `kind`, which spans `span`, and whose children
    /// are as deep as `children`. Too deep is an error `at` its operator.
    pub(super) fn node(
        kind: ExprKind,
        span: Span,
        children: &[usize],
        at: Span,
    ) -> Result<Self, ParseError> {
        let depth = 1 + children.iter().copied().max().unwrap_or(0);
        too_deep(depth, at)?;
        Ok(Parsed {
            expr: Expr { kind, span },
            outer: span,
            depth,
        })
    }
}

impl Parser<'_> {
    /// An operand: anything an operator can apply to. `min` is the level
    /// of the operator it is for, or the loosest level if none.
    pub(super) fn operand(&mut self, min: Prec) -> Result<Parsed, ParseError> {
        let Some(token) = self.peek(0)? else {
            return Err(self.unexpected(Expected::Operand)?);
        };
        match token.kind {
            TokenKind::Keyword(Keyword::Not) if min > Prec::Not => Err(ParseError {
                kind: ParseErrorKind::NotNeedsParentheses,
                span: token.span,
            }),
            TokenKind::Keyword(Keyword::Not) => {
                self.bump();
                self.prefix(token, UnaryOp::Not)
            }
            TokenKind::Punct(Punct::Minus) => {
                self.bump();
                // §2: a `-` directly before a literal is part of it, so
                // `-1.abs()` calls `abs` on `-1`.
                match self.peek(0)? {
                    Some(n) if n.span.start() == token.span.end() => match number_kind(n) {
                        Some(kind) => {
                            let literal = self.number(n, kind, Some(token))?;
                            self.postfix(literal)
                        }
                        None => self.prefix(token, UnaryOp::Neg),
                    },
                    _ => self.prefix(token, UnaryOp::Neg),
                }
            }
            // The forms of level 13 take no postfix form (§6.3).
            TokenKind::Keyword(Keyword::Break) => {
                self.bump();
                Parsed::leaf(ExprKind::Break, token.span)
            }
            TokenKind::Keyword(Keyword::Continue) => {
                self.bump();
                Parsed::leaf(ExprKind::Continue, token.span)
            }
            TokenKind::Keyword(Keyword::Return) => {
                self.bump();
                self.return_expr(token)
            }
            TokenKind::Punct(Punct::Pipe) => {
                self.bump();
                self.closure(token)
            }
            _ => {
                let atom = self.atom(token)?;
                self.postfix(atom)
            }
        }
    }

    /// Whether `token` can begin an operand: whether [`Parser::operand`]
    /// would read one from it, not refuse it. In a head, a `{` opens the
    /// body, so it begins none (§6.1).
    pub(super) fn begins_operand(&self, token: Token) -> bool {
        match token.kind {
            TokenKind::Ident
            | TokenKind::QuotedName
            | TokenKind::Param
            | TokenKind::StrOpen
            | TokenKind::BytesOpen
            | TokenKind::RawStr
            | TokenKind::RawBytes
            | TokenKind::Int(_)
            | TokenKind::Decimal
            | TokenKind::Float
            | TokenKind::Punct(Punct::LParen | Punct::Minus | Punct::Pipe)
            | TokenKind::Keyword(
                Keyword::Not
                | Keyword::If
                | Keyword::While
                | Keyword::For
                | Keyword::Match
                | Keyword::SelfValue
                | Keyword::True
                | Keyword::False
                | Keyword::Break
                | Keyword::Continue
                | Keyword::Return,
            ) => true,
            TokenKind::Punct(Punct::LBrace) => !self.head,
            _ => false,
        }
    }

    /// An operand that is no operator applied to anything, at `token`.
    fn atom(&mut self, token: Token) -> Result<Parsed, ParseError> {
        match token.kind {
            TokenKind::Punct(Punct::LParen) => {
                self.bump();
                self.deeper(token.span)?;
                let inner = self.in_head(false, |p| p.climb(Prec::Clause))?;
                let close = self.expect(Punct::RParen)?;
                self.shallower();
                // Parentheses are no node, but count as a level (§6.3),
                // which keeps the rule simple to state.
                let depth = inner.depth + 1;
                too_deep(depth, token.span)?;
                Ok(Parsed {
                    expr: inner.expr,
                    outer: token.span.to(close.span),
                    depth,
                })
            }
            TokenKind::Ident | TokenKind::QuotedName => {
                // In a head, `tuple {` is a name, then the body (§6.3).
                if self.is_word(token, "tuple")
                    && !self.head
                    && let Some(open) = self.peek(1)?
                    && open.kind == TokenKind::Punct(Punct::LBrace)
                {
                    self.bump();
                    self.bump();
                    return self.tuple(token.span, open);
                }
                self.path(token)
            }
            TokenKind::Punct(Punct::LBrace) if self.head => Err(ParseError {
                kind: ParseErrorKind::BraceInHead,
                span: token.span,
            }),
            // A `{` that begins no tuple begins a block (§5).
            TokenKind::Punct(Punct::LBrace) => {
                let tuple = self.tuple_ahead()?;
                self.bump();
                match tuple {
                    true => self.tuple(token.span, token),
                    false => self.block(token),
                }
            }
            TokenKind::StrOpen => {
                self.bump();
                self.string(token, true)
            }
            TokenKind::BytesOpen => {
                self.bump();
                self.bytes(token)
            }
            TokenKind::RawStr | TokenKind::RawBytes => {
                self.bump();
                self.raw(token)
            }
            TokenKind::Param => {
                let (name, span) = self.segment(token)?;
                Parsed::leaf(ExprKind::Param(name), span)
            }
            TokenKind::Keyword(Keyword::If) => {
                self.bump();
                self.if_expr(token)
            }
            TokenKind::Keyword(Keyword::While) => {
                self.bump();
                self.while_expr(token)
            }
            TokenKind::Keyword(Keyword::For) => {
                self.bump();
                self.for_expr(token)
            }
            TokenKind::Keyword(Keyword::Match) => {
                self.bump();
                self.match_expr(token)
            }
            TokenKind::Keyword(Keyword::SelfValue) => {
                self.bump();
                Parsed::leaf(ExprKind::SelfValue, token.span)
            }
            TokenKind::Keyword(word @ (Keyword::True | Keyword::False)) => {
                self.bump();
                Parsed::leaf(ExprKind::Bool(word == Keyword::True), token.span)
            }
            _ => match number_kind(token) {
                Some(kind) => self.number(token, kind, None),
                None => Err(self.unexpected(Expected::Operand)?),
            },
        }
    }

    /// The operand of the prefix operator at `token`, which is taken.
    fn prefix(&mut self, token: Token, op: UnaryOp) -> Result<Parsed, ParseError> {
        self.deeper(token.span)?;
        let operand = self.climb(op.prec())?;
        self.shallower();
        let span = token.span.to(operand.outer);
        let kind = ExprKind::Unary {
            op,
            operand: Box::new(operand.expr),
        };
        Parsed::node(kind, span, &[operand.depth], token.span)
    }

    /// A name, or a path of names joined by `::`, starting at `first`.
    fn path(&mut self, first: Token) -> Result<Parsed, ParseError> {
        let (path, span) = self.name_path(first)?;
        Parsed::leaf(ExprKind::Path(path), span)
    }

    /// The names of a path, joined by `::`, starting at `first`, and its
    /// span. Each name takes any `?` or `!` directly after it (§2).
    pub(super) fn name_path(&mut self, first: Token) -> Result<(Path, Span), ParseError> {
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
        Ok((Path { segments }, span))
    }

    /// The name at `token`, a name, quoted name or parameter, and its
    /// span.
    ///
    /// A `?` or `!` directly after a bare name is part of it (§2):
    /// `empty?`, `save!`, `$ready?`. Only directly: `empty ?` is a name
    /// and a stray `?`. The lexer leaves them apart, since in a type `T?`
    /// is an option (§3.5).
    pub(super) fn segment(&mut self, token: Token) -> Result<(Name, Span), ParseError> {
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
    pub(super) fn number(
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
        Parsed::leaf(ExprKind::Number(number), span)
    }
}

/// Which kind of number `token` is, if it is one.
pub(super) fn number_kind(token: Token) -> Option<NumberKind> {
    match token.kind {
        TokenKind::Int(radix) => Some(NumberKind::Int(radix)),
        TokenKind::Decimal => Some(NumberKind::Decimal),
        TokenKind::Float => Some(NumberKind::Float),
        _ => None,
    }
}
