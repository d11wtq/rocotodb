// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Declarations (§9): `let` and `const`, views, and a relvar's keys.
//!
//! ```text
//!   let   = ["virtual"] "let" path [":" ("_" | type) keys] ["=" expr]
//!   const = "const" path [":" type] "=" expr
//!   keys  = { "key" names | "foreign" "key" names "in" path }
//!   names = "{" [name {"," name} [","]] "}"
//! ```
//!
//! ```text
//!   stored let sp: relation { sno: sno, pno: pno, qty: qty }
//!     key { sno, pno }                         keys follow a type
//!     foreign key { sno } in s
//!     = [ … ];                                 and the value is optional
//!
//!   stored virtual let london: _ key { sno } = s where city = "London";
//!                                              `_` is a type to infer
//! ```
//!
//! A declared name can be a path, as in `stored let app::users: …`: an
//! object in a namespace (§12.1). Only a stored object is in one, which
//! is for the checker to check, with the name resolved.
//!
//! Keys always follow a type, so that one way of writing a declaration
//! reads one way: `let r key { k }` is refused with a help that says to
//! write `: _`. `_` is a whole type only. A `let` can leave out its
//! value only if its type is written out, as a relvar that starts empty
//! or a sequence does; whether the type allows it is for the checker. A
//! view always has a value, its definition.
//!
//! `virtual`, `key`, `foreign` and `in` are contextual words (§2). No
//! name can follow a type, so after one `key` and `foreign` begin a
//! key, and no expression goes on with `let`, so `virtual` before one
//! is the view's.

use rocoto_ir::Span;

use super::Parser;
use super::error::{Expected, ParseError, ParseErrorKind};
use super::stmt::Parts;
use crate::ast::{Const, Key, Let, Path, Prec, Stmt, StmtKind, Type, TypeKind};
use crate::lexer::{Keyword, Punct, Token, TokenKind};

impl Parser<'_> {
    /// A `let` or a `const`, `word`, from its first word, `first`: a
    /// stored one if `stored`, and a view if `view`.
    pub(super) fn declaration(
        &mut self,
        first: Token,
        word: Token,
        stored: bool,
        view: bool,
    ) -> Result<Parts, ParseError> {
        self.bump();
        let (name, name_span) = self.declared_name()?;
        let let_ = word.kind == TokenKind::Keyword(Keyword::Let);
        let (mut end, mut depth) = (name_span, 0);
        let ty = match self.eat(Punct::Colon)? {
            Some(_) => match self.peek(0)? {
                Some(t) if let_ && t.kind == TokenKind::Underscore => {
                    // A value always follows, so `end` moves past it.
                    self.bump();
                    Some(Type {
                        kind: TypeKind::Inferred,
                        span: t.span,
                    })
                }
                _ => {
                    let t = self.ty()?;
                    (end, depth) = (t.outer, t.depth);
                    Some(t.ty)
                }
            },
            None => None,
        };
        let keys = match &ty {
            Some(_) if let_ => self.keys(&mut end)?,
            None => match self.peek(0)? {
                Some(t) if let_ && (self.is_word(t, "key") || self.is_word(t, "foreign")) => {
                    let kind = ParseErrorKind::KeysWithoutType;
                    return Err(ParseError { kind, span: t.span });
                }
                _ => Vec::new(),
            },
            Some(_) => Vec::new(),
        };
        let value = match self.eat(Punct::Eq)? {
            Some(_) => {
                let value = self.climb(Prec::Clause)?;
                (end, depth) = (value.outer, depth.max(value.depth));
                Some(value.expr)
            }
            // Only a relvar or a variable whose type is written out can
            // leave its value out: a view needs its, and `_` needs one to
            // infer from.
            None if let_ && !view && ty.as_ref().is_some_and(|t| t.kind != TypeKind::Inferred) => {
                None
            }
            None => return Err(self.unexpected(Expected::Punct(Punct::Eq))?),
        };
        let kind = match value {
            Some(value) if !let_ => StmtKind::Const(Const {
                stored,
                name,
                name_span,
                ty,
                value,
            }),
            value => StmtKind::Let(Let {
                stored,
                name,
                name_span,
                ty,
                value,
                view,
                keys,
            }),
        };
        Ok(Parts {
            stmt: Stmt {
                kind,
                span: first.span.to(end),
            },
            depth,
            block_like: false,
        })
    }

    /// The keys and foreign keys next, if any, moving `end` to the last.
    fn keys(&mut self, end: &mut Span) -> Result<Vec<Key>, ParseError> {
        let mut keys = Vec::new();
        while let Some(t) = self.peek(0)? {
            let foreign = self.is_word(t, "foreign");
            if !foreign && !self.is_word(t, "key") {
                break;
            }
            let start = t.span;
            self.bump();
            if foreign {
                self.word("key", Expected::Key)?;
            }
            self.expect(Punct::LBrace)?;
            let (names, _, close) = self.list(Punct::RBrace, |p| Ok((p.ident()?, 0)))?;
            *end = close;
            let foreign = match foreign {
                true => {
                    self.word("in", Expected::In)?;
                    let (path, span) = self.declared_name()?;
                    *end = span;
                    Some(path)
                }
                false => None,
            };
            keys.push(Key {
                names,
                foreign,
                span: start.to(*end),
            });
        }
        Ok(keys)
    }

    /// A name, or a path of names such as `app::users` (§12.1), which
    /// must be next, and where it was written.
    pub(super) fn declared_name(&mut self) -> Result<(Path, Span), ParseError> {
        match self.peek(0)? {
            Some(t) if matches!(t.kind, TokenKind::Ident | TokenKind::QuotedName) => {
                self.name_path(t)
            }
            _ => Err(self.unexpected(Expected::Name)?),
        }
    }

    /// The contextual word `word`, which must be next.
    fn word(&mut self, word: &str, expected: Expected) -> Result<(), ParseError> {
        match self.peek(0)? {
            Some(t) if self.is_word(t, word) => {
                self.bump();
                Ok(())
            }
            _ => Err(self.unexpected(expected)?),
        }
    }
}
