// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Patterns (§6.2).
//!
//! ```text
//!   pattern  = alt ( "|" alt )*
//!   alt      = name "@" alt
//!            | "_" | "(" pattern ")"
//!            | literal ( ( ".." | "..<" ) literal? )?
//!            | ( ".." | "..<" ) literal
//!            | "{" fields "}"
//!            | path ( "(" patterns ")" | "{" fields "}" )?
//!   patterns = ( pattern ( "," pattern )* ","? )?
//!   fields   = ( field ( "," field )* ","? )?
//!   field    = name ( ":" pattern )? | "..." name?
//! ```
//!
//! `@` binds more tightly than `|`, so `a @ b | c` is `(a @ b) | c`. A
//! literal is a number, with a `-` directly before it if negative (§2), a
//! string with no interpolation, bytes, `true` or `false`. The names in
//! braces may end with one `...`, and nothing comes after it.
//!
//! Like an expression, a pattern counts towards [`super::MAX_DEPTH`]:
//! each node and pair of parentheses is a level.

use rocoto_ir::Span;

use super::error::{Expected, ParseError, ParseErrorKind};
use super::operand::{Parsed, number_kind};
use super::{Parser, too_deep};
use crate::ast::{Expr, ExprKind, FieldPattern, Fields, Ident, Pattern, PatternKind, Rest};
use crate::lexer::{Keyword, Punct, Token, TokenKind};
use rocoto_ir::stack;

/// A pattern as parsed: the pattern, its text with any parentheses around
/// it, and how deep it is.
pub struct ParsedPattern {
    /// The pattern.
    pub pattern: Pattern,
    /// Its text, with any parentheses around it.
    pub outer: Span,
    /// How deeply it is nested, its own level included.
    pub depth: usize,
}

impl ParsedPattern {
    /// A pattern made from `kind`, at `span`, whose children are as deep
    /// as `children`.
    fn node(kind: PatternKind, span: Span, children: &[usize]) -> Result<Self, ParseError> {
        let depth = 1 + children.iter().copied().max().unwrap_or(0);
        too_deep(depth, span)?;
        Ok(ParsedPattern {
            pattern: Pattern { kind, span },
            outer: span,
            depth,
        })
    }
}

impl Parser<'_> {
    /// A pattern, with every alternative after it.
    pub fn pattern(&mut self) -> Result<ParsedPattern, ParseError> {
        let first = self.alt()?;
        let pipe = self.peek(0)?.map(|t| t.kind) == Some(TokenKind::Punct(Punct::Pipe));
        if !pipe {
            return Ok(first);
        }
        let (start, mut end, mut depth) = (first.outer, first.outer, first.depth);
        let mut alts = vec![first.pattern];
        while self.eat(Punct::Pipe)?.is_some() {
            let next = self.alt()?;
            end = next.outer;
            depth = depth.max(next.depth);
            alts.push(next.pattern);
        }
        ParsedPattern::node(PatternKind::Or(alts), start.to(end), &[depth])
    }

    /// One alternative: a pattern with no `|` outside parentheses. Every
    /// way a pattern nests passes through here, so the stack is checked
    /// here.
    pub(super) fn alt(&mut self) -> Result<ParsedPattern, ParseError> {
        stack::guard(|| self.alt_body())
    }

    /// The body of [`Parser::alt`].
    fn alt_body(&mut self) -> Result<ParsedPattern, ParseError> {
        let Some(first) = self.peek(0)? else {
            return Err(self.unexpected(Expected::Pattern)?);
        };
        match first.kind {
            TokenKind::Underscore => {
                self.bump();
                ParsedPattern::node(PatternKind::Wildcard, first.span, &[])
            }
            TokenKind::Punct(Punct::LParen) => {
                self.bump();
                self.deeper(first.span)?;
                let inner = self.in_head(false, Parser::pattern)?;
                let close = self.expect(Punct::RParen)?;
                self.shallower();
                let depth = inner.depth + 1;
                too_deep(depth, first.span)?;
                Ok(ParsedPattern {
                    pattern: inner.pattern,
                    outer: first.span.to(close.span),
                    depth,
                })
            }
            TokenKind::Punct(Punct::LBrace) => {
                self.bump();
                let (fields, depth, close) = self.field_patterns(first)?;
                let kind = PatternKind::Tuple(fields);
                ParsedPattern::node(kind, first.span.to(close), &[depth])
            }
            TokenKind::Punct(Punct::DotDot | Punct::DotDotLt) => self.range(None, first.span),
            TokenKind::Ident | TokenKind::QuotedName => self.path_pattern(first),
            _ if starts_literal(first) => {
                let start = self.literal()?;
                let dots = matches!(
                    self.peek(0)?.map(|t| t.kind),
                    Some(TokenKind::Punct(Punct::DotDot | Punct::DotDotLt))
                );
                if !dots {
                    return ParsedPattern::node(PatternKind::Literal(start.expr), start.outer, &[]);
                }
                let span = start.outer;
                self.range(Some(start.expr), span)
            }
            _ => Err(self.unexpected(Expected::Pattern)?),
        }
    }

    /// A pattern that begins with a name: a binding with `@`, a path, or
    /// a variant with its fields.
    fn path_pattern(&mut self, first: Token) -> Result<ParsedPattern, ParseError> {
        let (path, span) = self.name_path(first)?;
        let Some(next) = self.peek(0)? else {
            return ParsedPattern::node(PatternKind::Path(path), span, &[]);
        };
        let alone = match path.segments.as_slice() {
            [name] => Some(name.clone()),
            _ => None,
        };
        match (next.kind, alone) {
            (TokenKind::Punct(Punct::At), Some(name)) => {
                self.bump();
                // The pattern after `@` is inside this level, so that
                // `a @ b @ …` finds the limit on the way in.
                self.deeper(next.span)?;
                let inner = self.alt()?;
                self.shallower();
                let name = Ident { name, span };
                let kind = PatternKind::Bind {
                    name,
                    pattern: Box::new(inner.pattern),
                };
                ParsedPattern::node(kind, span.to(inner.outer), &[inner.depth])
            }
            (TokenKind::Punct(Punct::LParen), _) => {
                self.bump();
                self.deeper(next.span)?;
                let (fields, depth, close) = self.in_head(false, |p| {
                    p.list(Punct::RParen, |p| {
                        let f = p.pattern()?;
                        Ok((f.pattern, f.depth))
                    })
                })?;
                self.shallower();
                let kind = PatternKind::Positional { path, fields };
                ParsedPattern::node(kind, span.to(close), &[depth])
            }
            // In a head, a `{` after a path opens the body (§6.1).
            (TokenKind::Punct(Punct::LBrace), _) if !self.head => {
                self.bump();
                let (fields, depth, close) = self.field_patterns(next)?;
                let kind = PatternKind::Named { path, fields };
                ParsedPattern::node(kind, span.to(close), &[depth])
            }
            _ => ParsedPattern::node(PatternKind::Path(path), span, &[]),
        }
    }

    /// The fields in braces, from the `open`, which is taken, to the `}`.
    fn field_patterns(&mut self, open: Token) -> Result<(Fields, usize, Span), ParseError> {
        self.deeper(open.span)?;
        let mut rest: Option<Rest> = None;
        let (fields, depth, close) = self.in_head(false, |p| {
            p.list(Punct::RBrace, |p| {
                if rest.is_some() {
                    // Nothing comes after the `...`.
                    return Err(p.unexpected(Expected::Punct(Punct::RBrace))?);
                }
                if let Some(dots) = p.eat(Punct::Ellipsis)? {
                    let name = match p.peek(0)? {
                        Some(t) if matches!(t.kind, TokenKind::Ident | TokenKind::QuotedName) => {
                            Some(p.ident()?)
                        }
                        _ => None,
                    };
                    let span = name.as_ref().map_or(dots.span, |n| dots.span.to(n.span));
                    rest = Some(Rest { name, span });
                    return Ok((None, 0));
                }
                let name = p.ident()?;
                if p.eat(Punct::Colon)?.is_none() {
                    return Ok((
                        Some(FieldPattern {
                            name,
                            pattern: None,
                        }),
                        0,
                    ));
                }
                let f = p.pattern()?;
                let pattern = Some(f.pattern);
                Ok((Some(FieldPattern { name, pattern }), f.depth))
            })
        })?;
        self.shallower();
        let fields = Fields {
            fields: fields.into_iter().flatten().collect(),
            rest,
        };
        Ok((fields, depth, close))
    }

    /// A range, from its `..` or `..<`, which is next, after `start` if
    /// one was written, at `span`.
    fn range(&mut self, start: Option<Expr>, span: Span) -> Result<ParsedPattern, ParseError> {
        let Some(dots) = self.peek(0)? else {
            return Err(self.unexpected(Expected::Pattern)?);
        };
        self.bump();
        let inclusive = dots.kind == TokenKind::Punct(Punct::DotDot);
        let mut end_span = dots.span;
        let end = match self.peek(0)? {
            Some(t) if starts_literal(t) => {
                let e = self.literal()?;
                end_span = e.outer;
                Some(Box::new(e.expr))
            }
            // A range needs one end at least: `..` alone matches nothing.
            _ if start.is_none() => return Err(self.unexpected(Expected::Literal)?),
            _ => None,
        };
        let kind = PatternKind::Range {
            start: start.map(Box::new),
            end,
            inclusive,
        };
        ParsedPattern::node(kind, span.to(end_span), &[1])
    }

    /// A literal, which is next.
    fn literal(&mut self) -> Result<Parsed, ParseError> {
        let Some(token) = self.peek(0)? else {
            return Err(self.unexpected(Expected::Literal)?);
        };
        if let Some(kind) = number_kind(token) {
            return self.number(token, kind, None);
        }
        let refused = ParseError {
            kind: ParseErrorKind::UnexpectedToken {
                expected: Expected::Literal,
            },
            span: token.span,
        };
        self.bump();
        match token.kind {
            TokenKind::StrOpen => self.string(token, false),
            TokenKind::BytesOpen => self.bytes(token),
            TokenKind::RawStr | TokenKind::RawBytes => self.raw(token),
            TokenKind::Keyword(word @ (Keyword::True | Keyword::False)) => {
                Parsed::leaf(ExprKind::Bool(word == Keyword::True), token.span)
            }
            // Only a `-` directly before a number is part of it (§2).
            TokenKind::Punct(Punct::Minus) => match self.peek(0)? {
                Some(n) if n.span.start() == token.span.end() => match number_kind(n) {
                    Some(kind) => self.number(n, kind, Some(token)),
                    None => Err(refused),
                },
                _ => Err(refused),
            },
            _ => Err(refused),
        }
    }
}

/// Whether `token` begins a literal.
fn starts_literal(token: Token) -> bool {
    number_kind(token).is_some()
        || matches!(
            token.kind,
            TokenKind::StrOpen
                | TokenKind::BytesOpen
                | TokenKind::RawStr
                | TokenKind::RawBytes
                | TokenKind::Keyword(Keyword::True | Keyword::False)
                | TokenKind::Punct(Punct::Minus)
        )
}
