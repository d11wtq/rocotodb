// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Type declarations (§3.2, §3.5).
//!
//! ```text
//!   type   = "type" path [params] "=" type ["where" expr]
//!            ["derives" "{" [path {"," path} [","]] "}"] ["default" expr]
//!   params = "<" [param {"," param} [","]] ">"
//!   param  = name [":" path {"+" path}]
//! ```
//!
//! ```text
//!   stored type qty = i32 where self >= 0 derives { ordered, numeric } default qty(0);
//!   type pair<T> = tuple { left: T, right: T };
//!   type bag<T: ordered + numeric, S: shape> = relation { v: T, ...S };
//! ```
//!
//! `type`, `derives`, `default` and `shape` are contextual words (§2). At
//! the start of a statement, `type` begins a declaration when a name or
//! a path follows it, and then `<` or `=`. An expression can begin with
//! the name `type` and then a clause, as in `type order by { k }`, but
//! no clause goes on that way. The `where` takes any
//! expression but a clause, as a `where` clause's predicate does, so
//! `derives` and `default` after it begin the next part.

use super::Parser;
use super::error::{Expected, ParseError};
use super::stmt::Parts;
use crate::ast::{Path, Prec, Stmt, StmtKind, TypeDecl, TypeParam};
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
        let base = self.ty()?;
        let (mut end, mut depth) = (base.outer, base.depth);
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
            base: base.ty,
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
