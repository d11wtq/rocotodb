// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types (§3.3).
//!
//! ```text
//!   type    = prefix ( "[" "]" | "?" )*
//!   prefix  = "fn" "(" types ")" ( "->" type )?
//!           | "(" type ")"
//!           | ("tuple" | "relation") "{" heading "}"
//!           | path ( "<" args ">" )?
//! ```
//!
//! `[]` and `?` apply to the type before them, left to right: `i32?[]` is
//! an array of options. A function type's result is a whole type, so it
//! takes every suffix after it, as in Rust: `fn(i32) -> i32[]` gives an
//! array, and `(fn(i32) -> i32)[]` is an array of functions.
//!
//! Two rules differ from expressions:
//!
//! - A `?` after a name is the option suffix, never part of the name:
//!   `str?` is `option<str>` (§3.5). A type named with a `?` is quoted.
//! - The lexer reads `??` whole, as an operator. After a type it is two
//!   `?`: `str??` is an option of an option.
//!
//! Like an expression, a type counts towards [`super::MAX_DEPTH`]: each
//! node, `<…>`, heading and pair of parentheses is a level. Arguments
//! are read by [`super::generic`], and headings by [`super::heading`].
//! `tuple` and `relation` are contextual words (§2): they begin a heading
//! only when `{` follows, and are names otherwise. So is `enum`, and
//! `enum {` is refused here with a help: an enum is a declaration's base
//! only, read by [`super::type_decl`], and named where it is used.

use rocoto_ir::{Name, Span};

use super::error::{Expected, ParseError, ParseErrorKind};
use super::{Parser, too_deep};
use crate::ast::{Path, Type, TypeKind};
use crate::lexer::{Keyword, Punct, Token, TokenKind};
use rocoto_ir::stack;

/// A type as parsed: the type, its text with any parentheses around it,
/// and how deep it is.
pub struct ParsedType {
    /// The type.
    pub ty: Type,
    /// Its text, with any parentheses around it.
    pub outer: Span,
    /// How deeply it is nested, its own level included.
    pub depth: usize,
}

impl ParsedType {
    /// A type made from `kind`, at `span`, whose children are as deep as
    /// `children`.
    pub(super) fn node(kind: TypeKind, span: Span, children: &[usize]) -> Result<Self, ParseError> {
        let depth = 1 + children.iter().copied().max().unwrap_or(0);
        too_deep(depth, span)?;
        Ok(ParsedType {
            ty: Type { kind, span },
            outer: span,
            depth,
        })
    }
}

impl Parser<'_> {
    /// A type, with every suffix after it.
    pub fn ty(&mut self) -> Result<ParsedType, ParseError> {
        stack::guard(|| self.ty_body())
    }

    /// The body of [`Parser::ty`].
    fn ty_body(&mut self) -> Result<ParsedType, ParseError> {
        let mut t = self.prefix_ty()?;
        loop {
            let Some(next) = self.peek(0)? else {
                return Ok(t);
            };
            // The token after `[` is read only after a `[`, so that an error
            // further on is not reported before the one here.
            let (array, end) = match next.kind {
                TokenKind::Punct(Punct::LBracket) => match self.peek(1)? {
                    Some(close) if close.kind == TokenKind::Punct(Punct::RBracket) => {
                        self.bump();
                        self.bump();
                        (true, close.span)
                    }
                    _ => return Ok(t),
                },
                TokenKind::Punct(Punct::Question) => {
                    self.bump();
                    (false, next.span)
                }
                // `T??` is an option of an option: the lexer read `??`.
                TokenKind::Punct(Punct::Coalesce) => {
                    (false, self.split_first(next, Punct::Question))
                }
                _ => return Ok(t),
            };
            let inner = Box::new(t.ty);
            let kind = if array {
                TypeKind::Array(inner)
            } else {
                TypeKind::Optional(inner)
            };
            t = ParsedType::node(kind, t.outer.to(end), &[t.depth])?;
        }
    }

    /// A type without its suffixes.
    fn prefix_ty(&mut self) -> Result<ParsedType, ParseError> {
        let Some(first) = self.peek(0)? else {
            return Err(self.unexpected(Expected::Type)?);
        };
        match first.kind {
            TokenKind::Keyword(Keyword::Fn) => {
                self.bump();
                self.fn_ty(first)
            }
            TokenKind::Punct(Punct::LParen) => {
                self.bump();
                self.deeper(first.span)?;
                let inner = self.ty()?;
                let close = self.expect(Punct::RParen)?;
                self.shallower();
                let outer = first.span.to(close.span);
                let depth = inner.depth + 1;
                too_deep(depth, first.span)?;
                Ok(ParsedType {
                    ty: inner.ty,
                    outer,
                    depth,
                })
            }
            TokenKind::Ident | TokenKind::QuotedName => {
                // A declaration's `enum { … }` is read before its type is, so
                // one here is where a type is written (§3.2).
                if self.is_word(first, "enum")
                    && self.peek(1)?.map(|t| t.kind) == Some(TokenKind::Punct(Punct::LBrace))
                {
                    let kind = ParseErrorKind::AnonymousEnum;
                    return Err(ParseError {
                        kind,
                        span: first.span,
                    });
                }
                let tuple = self.is_word(first, "tuple");
                if !(tuple || self.is_word(first, "relation")) {
                    return self.named_ty();
                }
                let brace = self.peek(1)?.map(|t| t.kind) == Some(TokenKind::Punct(Punct::LBrace));
                if !brace {
                    return self.named_ty();
                }
                self.bump();
                let open = self.expect(Punct::LBrace)?;
                let (heading, depth, close) = self.heading(open)?;
                let kind = if tuple {
                    TypeKind::Tuple(heading)
                } else {
                    TypeKind::Relation(heading)
                };
                ParsedType::node(kind, first.span.to(close), &[depth])
            }
            _ => Err(self.unexpected(Expected::Type)?),
        }
    }

    /// `fn(…) -> T`, after its `fn`.
    fn fn_ty(&mut self, word: Token) -> Result<ParsedType, ParseError> {
        let open = self.expect(Punct::LParen)?;
        self.deeper(open.span)?;
        let (params, depth, close) = self.list(Punct::RParen, |p| {
            let t = p.ty()?;
            Ok((t.ty, t.depth))
        })?;
        // The result is inside this level too, so that `fn() -> fn() -> …`
        // finds the limit on the way in.
        let (result, depth, end) = match self.eat(Punct::Arrow)? {
            Some(_) => {
                let r = self.ty()?;
                (Some(Box::new(r.ty)), depth.max(r.depth), r.outer)
            }
            None => (None, depth, close),
        };
        self.shallower();
        let kind = TypeKind::Fn { params, result };
        ParsedType::node(kind, word.span.to(end), &[depth])
    }

    /// A type's path: names joined by `::`.
    pub(super) fn type_path(&mut self) -> Result<(Path, Span), ParseError> {
        let (first, mut span) = self.type_name()?;
        let mut segments = vec![first];
        while self.eat(Punct::PathSep)?.is_some() {
            let (name, end) = self.type_name()?;
            segments.push(name);
            span = span.to(end);
        }
        Ok((Path { segments }, span))
    }

    /// One name of a type's path. A `?` after it is never part of it.
    fn type_name(&mut self) -> Result<(Name, Span), ParseError> {
        match self.peek(0)? {
            Some(t) if matches!(t.kind, TokenKind::Ident | TokenKind::QuotedName) => {
                self.bump();
                let name = Name::new(t.name(self.source).unwrap_or_default().into_owned());
                Ok((name, t.span))
            }
            _ => Err(self.unexpected(Expected::Name)?),
        }
    }

    /// Takes the first symbol of `t`, the next token, which the lexer
    /// read as two, and leaves the second, `rest`, to read next. Gives the
    /// first's span.
    pub(super) fn split_first(&mut self, t: Token, rest: Punct) -> Span {
        let (start, end) = (t.span.start(), t.span.end());
        self.ahead[0] = Token {
            kind: TokenKind::Punct(rest),
            span: Span::new(start + 1, end),
        };
        Span::new(start, start + 1)
    }
}
