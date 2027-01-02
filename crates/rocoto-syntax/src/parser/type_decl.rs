// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Type declarations (§3.2, §3.5).
//!
//! ```text
//!   type   = "type" path [params] "=" body ["where" expr]
//!            ["derives" "{" [path {"," path} [","]] "}"] ["default" expr]
//!   params = "<" [param {"," param} [","]] ">"
//!   param  = name [":" path {"+" path}]
//!   body   = type | "enum" "{" [variant {"," variant} [","]] "}"
//!   variant = name [ "(" field {"," field} [","] ")"
//!                  | "{" name ":" field {"," name ":" field} [","] "}" ]
//!   field  = type ["where" expr]
//! ```
//!
//! ```text
//!   stored type qty = i32 where self >= 0 derives { ordered, numeric } default qty(0);
//!   type pair<T> = tuple { left: T, right: T };
//!   type bag<T: ordered + numeric, S: shape> = relation { v: T, ...S };
//!   stored type distance = enum {
//!     kilometres(i32 where self >= 0),
//!     metres(f64 where self >= 0.0 and self < 1000.0),
//!   } default distance::kilometres(0);
//! ```
//!
//! `type`, `derives`, `default` and `shape` are contextual words (§2). At
//! the start of a statement, `type` begins a declaration when a name or
//! a path follows it, and then `<` or `=`. An expression can begin with
//! the name `type` and then a clause, as in `type order by { k }`, but
//! no clause goes on that way. The `where` takes any
//! expression but a clause, as a `where` clause's predicate does, so
//! `derives` and `default` after it begin the next part.
//!
//! `enum` is a contextual word too: it begins the variants when `{`
//! follows it, and is a type's name otherwise. A variant with parentheses
//! or braces has at least one field; with none it is written bare, as
//! `flint`. A field's `where`, like the type's, takes no clause, so it
//! ends at the `,` or the bracket after it.

use rocoto_ir::Span;

use super::Parser;
use super::error::{Expected, ParseError, ParseErrorKind};
use super::stmt::Parts;
use crate::ast::{
    NamedField, Path, Prec, Stmt, StmtKind, TypeBody, TypeDecl, TypeParam, Variant, VariantField,
    VariantFields,
};
use crate::lexer::{Keyword, Punct, Token, TokenKind};

impl Parser<'_> {
    /// A type declaration, from its `type`, which is next, and its first
    /// word, `first`, which is `stored` if `stored`.
    pub(super) fn type_decl(&mut self, first: Token, stored: bool) -> Result<Parts, ParseError> {
        self.bump();
        let (name, name_span) = self.declared_name()?;
        let params = match self.eat(Punct::Lt)? {
            Some(_) => self.type_params()?,
            None => Vec::new(),
        };
        self.expect(Punct::Eq)?;
        let (base, mut end, mut depth) = self.type_body()?;
        let restriction = match self.peek(0)? {
            Some(t) if t.kind == TokenKind::Keyword(Keyword::Where) => {
                self.bump();
                let e = self.climb(Prec::Or)?;
                (end, depth) = (e.outer, depth.max(e.depth));
                Some(e.expr)
            }
            _ => None,
        };
        let mut derives = Vec::new();
        if let Some(t) = self.peek(0)?
            && self.is_word(t, "derives")
        {
            self.bump();
            self.expect(Punct::LBrace)?;
            let (paths, _, close) = self.list(Punct::RBrace, |p| Ok((p.declared_name()?.0, 0)))?;
            derives = paths;
            end = close;
        }
        let default = match self.peek(0)? {
            Some(t) if self.is_word(t, "default") => {
                self.bump();
                let e = self.climb(Prec::Clause)?;
                (end, depth) = (e.outer, depth.max(e.depth));
                Some(e.expr)
            }
            _ => None,
        };
        let kind = StmtKind::Type(TypeDecl {
            stored,
            name,
            name_span,
            params,
            base,
            restriction,
            derives,
            default,
        });
        Ok(Parts {
            stmt: Stmt {
                kind,
                span: first.span.to(end),
            },
            depth,
            block_like: false,
        })
    }

    /// A base type, or `enum { … }`, and where it ends and how deep it is.
    fn type_body(&mut self) -> Result<(TypeBody, Span, usize), ParseError> {
        if let Some(t) = self.peek(0)?
            && self.is_word(t, "enum")
            && self.peek(1)?.map(|t| t.kind) == Some(TokenKind::Punct(Punct::LBrace))
        {
            self.bump();
            self.bump();
            let (variants, depth, close) = self.list(Punct::RBrace, Parser::variant)?;
            return Ok((TypeBody::Enum(variants), close, depth));
        }
        let t = self.ty()?;
        Ok((TypeBody::Type(t.ty), t.outer, t.depth))
    }

    /// One variant of an enum, and how deep its fields are.
    fn variant(&mut self) -> Result<(Variant, usize), ParseError> {
        let name = self.ident()?;
        let (fields, depth) = match self.peek(0)?.map(|t| t.kind) {
            Some(TokenKind::Punct(Punct::LParen)) => {
                self.bump();
                let (fields, depth, close) = self.list(Punct::RParen, Parser::variant_field)?;
                if fields.is_empty() {
                    return Err(none_at(close, Expected::Type));
                }
                (VariantFields::Positional(fields), depth)
            }
            Some(TokenKind::Punct(Punct::LBrace)) => {
                self.bump();
                let (fields, depth, close) = self.list(Punct::RBrace, |p| {
                    let name = p.ident()?;
                    // A name is never empty, so this is one of digits only.
                    if name.name.as_str().bytes().all(|b| b.is_ascii_digit()) {
                        let kind = ParseErrorKind::DigitFieldName;
                        return Err(ParseError {
                            kind,
                            span: name.span,
                        });
                    }
                    p.expect(Punct::Colon)?;
                    let (field, depth) = p.variant_field()?;
                    Ok((NamedField { name, field }, depth))
                })?;
                if fields.is_empty() {
                    return Err(none_at(close, Expected::Name));
                }
                (VariantFields::Named(fields), depth)
            }
            _ => (VariantFields::Unit, 0),
        };
        Ok((Variant { name, fields }, depth))
    }

    /// A field's type, and its `where` if it has one.
    fn variant_field(&mut self) -> Result<(VariantField, usize), ParseError> {
        let ty = self.ty()?;
        let mut depth = ty.depth;
        let restriction = match self.peek(0)? {
            Some(t) if t.kind == TokenKind::Keyword(Keyword::Where) => {
                self.bump();
                let e = self.climb(Prec::Or)?;
                depth = depth.max(e.depth);
                Some(e.expr)
            }
            _ => None,
        };
        Ok((
            VariantField {
                ty: ty.ty,
                restriction,
            },
            depth,
        ))
    }

    /// Whether a type declaration begins at the `type` that is next: a
    /// name or a path follows it, and then `<` or `=`.
    pub(super) fn type_decl_ahead(&mut self) -> Result<bool, ParseError> {
        let mut at = 1;
        loop {
            let Some(name) = self.peek(at)? else {
                return Ok(false);
            };
            match name.kind {
                TokenKind::Ident | TokenKind::QuotedName => at += 1,
                _ => return Ok(false),
            }
            // A `?` or `!` after a name, as in `empty?` (§2). One that is
            // not part of it is an error either way.
            if self
                .peek(at)?
                .is_some_and(|t| matches!(t.kind, TokenKind::Punct(Punct::Question | Punct::Bang)))
            {
                at += 1;
            }
            match self.peek(at)?.map(|t| t.kind) {
                Some(TokenKind::Punct(Punct::PathSep)) => at += 1,
                Some(TokenKind::Punct(Punct::Lt | Punct::Eq)) => return Ok(true),
                _ => return Ok(false),
            }
        }
    }

    /// The parameters after `<`, to the `>` that closes them.
    fn type_params(&mut self) -> Result<Vec<TypeParam>, ParseError> {
        let mut params = Vec::new();
        loop {
            if self.close_angle()?.is_some() {
                return Ok(params);
            }
            let name = self.ident()?;
            let mut bounds: Vec<Path> = Vec::new();
            if self.eat(Punct::Colon)?.is_some() {
                loop {
                    bounds.push(self.declared_name()?.0);
                    if self.eat(Punct::Plus)?.is_none() {
                        break;
                    }
                }
            }
            params.push(TypeParam { name, bounds });
            if self.eat(Punct::Comma)?.is_none() {
                return match self.close_angle()? {
                    Some(_) => Ok(params),
                    None => Err(self.unexpected(Expected::CommaOr(Punct::Gt))?),
                };
            }
        }
    }
}

/// The error for brackets with nothing in them, at `close`, where
/// `expected` was.
fn none_at(close: Span, expected: Expected) -> ParseError {
    let kind = ParseErrorKind::UnexpectedToken { expected };
    ParseError { kind, span: close }
}
