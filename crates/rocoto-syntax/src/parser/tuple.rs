// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Tuple literals (§5): `{ sno, status: 20 }` and `tuple { sno }`.
//!
//! Where an operand begins, a `{` begins a tuple when it is followed by
//! `}`, by a name and then `,`, `:` or `}`, or by `...`. Otherwise it
//! begins a block, which comes with statements.
//!
//! ```text
//!   {}   { ... }   { a }   { a, … }   { a: … }   { ready? }    tuples
//!   { a + 1 }   { f(x); }   { a.b }                           (blocks)
//! ```
//!
//! A name may end in a `?` or `!` that the lexer leaves apart (§2), so
//! deciding takes up to three tokens after the `{`. `tuple` followed by
//! `{` always begins a tuple, whatever comes next (§6.3), and the entries
//! are a brace form's ([`super::braces`]).

use rocoto_ir::Span;

use super::Parser;
use super::error::ParseError;
use super::operand::Parsed;
use crate::ast::{ExprKind, Tuple};
use crate::lexer::{Punct, Token, TokenKind};

impl Parser<'_> {
    /// Whether the `{` that is the next token begins a tuple (§5).
    pub(super) fn tuple_ahead(&mut self) -> Result<bool, ParseError> {
        let Some(first) = self.peek(1)? else {
            return Ok(false);
        };
        let mut after = 2;
        match first.kind {
            TokenKind::Punct(Punct::RBrace | Punct::Ellipsis) => return Ok(true),
            TokenKind::QuotedName => {}
            TokenKind::Ident => {
                // A `?` or `!` that touches the name is part of it (§2).
                if let Some(mark) = self.peek(2)?
                    && matches!(mark.kind, TokenKind::Punct(Punct::Question | Punct::Bang))
                    && mark.span.start() == first.span.end()
                {
                    after = 3;
                }
            }
            _ => return Ok(false),
        }
        Ok(match self.peek(after)? {
            Some(t) => matches!(
                t.kind,
                TokenKind::Punct(Punct::Comma | Punct::Colon | Punct::RBrace)
            ),
            None => false,
        })
    }

    /// A tuple, from `open`, its `{`, which is taken, and `start`, where
    /// it begins: its `tuple`, if it has one.
    pub(super) fn tuple(&mut self, start: Span, open: Token) -> Result<Parsed, ParseError> {
        let (entries, depth, close) = self.entries(open.span)?;
        let kind = ExprKind::Tuple(Tuple { entries });
        Parsed::node(kind, start.to(close), &[depth], open.span)
    }
}
