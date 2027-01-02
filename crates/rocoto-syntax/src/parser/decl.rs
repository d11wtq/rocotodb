// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Declarations (§9): `let` and `const`, and a relvar's keys.
//!
//! ```text
//!   let   = "let" path [":" type] keys ["=" value]
//!   value = "virtual" expr keys | expr
//!   const = "const" path [":" type] "=" expr
//!   keys  = { "key" names | "foreign" "key" names "in" path }
//!   names = "{" [name {"," name} [","]] "}"
//! ```
//!
//! ```text
//!   stored let sp: relation { sno: sno, pno: pno, qty: qty }
//!     key { sno, pno }                         a relvar's keys follow its type
//!     foreign key { sno } in s
//!     = [ … ];                                 and its value is optional
//!
//!   stored let london = virtual (s where city = "London") key { sno };
//!                                              a view's follow its expression
//! ```
//!
//! A declared name can be a path, as in `stored let app::users: …`: an
//! object in a namespace (§12.1). Only a stored object is in one, which
//! is for the checker to check, with the name resolved.
//!
//! Only a `let` with a type can leave out its value, as a relvar that
//! starts empty or a sequence does. Whether the type allows it is for
//! the checker.
//!
//! `virtual`, `key`, `foreign` and `in` are contextual words (§2). No
//! name can follow a type or an operand, so after one `key` and
//! `foreign` begin a key. At the start of a `let`'s value, `virtual` is
//! the view's when it is a name by itself, not the start of `virtual::x`
//! or `virtual?`: `let x = virtual(1)` declares a view of `(1)`, and a
//! value that begins with the name `virtual` is written with it quoted,
//! `` let x = `virtual`(1) ``, or in parentheses.

use rocoto_ir::Span;

use super::Parser;
use super::error::{Expected, ParseError, ParseErrorKind};
use super::stmt::Parts;
use crate::ast::{Const, Key, Let, Path, Prec, Stmt, StmtKind};
use crate::lexer::{Keyword, Punct, Token, TokenKind};

impl Parser<'_> {
    /// A `let` or a `const`, `word`, from its first word, `first`, which
    /// is `stored` if `stored`.
    pub(super) fn declaration(
        &mut self,
        first: Token,
        word: Token,
        stored: bool,
    ) -> Result<Parts, ParseError> {
        self.bump();
        let (name, name_span) = self.declared_name()?;
        let (mut end, mut depth) = (name_span, 0);
        let ty = match self.eat(Punct::Colon)? {
            Some(_) => {
                let t = self.ty()?;
                (end, depth) = (t.outer, t.depth);
                Some(t.ty)
            }
            None => None,
        };
        let kind = if word.kind == TokenKind::Keyword(Keyword::Const) {
            self.expect(Punct::Eq)?;
            let value = self.climb(Prec::Clause)?;
            (end, depth) = (value.outer, depth.max(value.depth));
            StmtKind::Const(Const {
                stored,
                name,
                name_span,
                ty,
                value: value.expr,
            })
        } else {
            let mut keys = self.keys(&mut end)?;
            let (value, view) = match self.eat(Punct::Eq)? {
                Some(_) => {
                    let view = match self.peek(0)? {
                        Some(v) if self.is_word(v, "virtual") && !self.name_goes_on()? => {
                            if !keys.is_empty() {
                                let kind = ParseErrorKind::KeysBeforeView;
                                return Err(ParseError { kind, span: v.span });
                            }
                            self.bump();
                            true
                        }
                        _ => false,
                    };
                    let value = self.climb(Prec::Clause)?;
                    (end, depth) = (value.outer, depth.max(value.depth));
                    if view {
                        keys = self.keys(&mut end)?;
                    }
                    (Some(value.expr), view)
                }
                None if ty.is_some() => (None, false),
                None => return Err(self.unexpected(Expected::Punct(Punct::Eq))?),
            };
            StmtKind::Let(Let {
                stored,
                name,
                name_span,
                ty,
                value,
                view,
                keys,
            })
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
            keys.push(Key { names, foreign });
        }
        Ok(keys)
    }

    /// Whether the name that is next goes on past its first word: into
    /// a path, as `virtual::x` does, or a name with a `?` or a `!`, as
    /// `virtual?` is (§2). Neither can begin an operand, so one not
    /// directly after the word is an error either way.
    fn name_goes_on(&mut self) -> Result<bool, ParseError> {
        Ok(self.peek(1)?.is_some_and(|t| {
            matches!(
                t.kind,
                TokenKind::Punct(Punct::PathSep | Punct::Question | Punct::Bang)
            )
        }))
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
