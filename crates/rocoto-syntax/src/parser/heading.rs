// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Headings, in tuple and relation types (§3.3, §3.4).
//!
//! ```text
//!   tuple { sno: sno, qty: qty }         attributes
//!   relation { ...shipment, at: date }   a shape spread
//!   tuple { ...s except { qty } }        all of `s` but `qty`
//!   relation { sno: sno, ... }           an anonymous rest (§3.5)
//! ```
//!
//! As in a brace form (§6.3), `except` followed by `{` after `...` begins
//! the list of names left out, so `... except { a }` leaves `a` out of an
//! anonymous rest, and `...except` is a shape named `except`.

use rocoto_ir::Span;

use super::Parser;
use super::error::ParseError;
use crate::ast::{Heading, HeadingEntry, ShapeSpread};
use crate::lexer::{Punct, Token, TokenKind};

impl Parser<'_> {
    /// A heading's entries, from its `{`, which is taken, to its `}`.
    pub(super) fn heading(&mut self, open: Token) -> Result<(Heading, usize, Span), ParseError> {
        self.deeper(open.span)?;
        let (entries, depth, close) = self.list(Punct::RBrace, Parser::heading_entry)?;
        self.shallower();
        Ok((Heading { entries }, depth, close))
    }

    /// `name: T`, or a spread.
    fn heading_entry(&mut self) -> Result<(HeadingEntry, usize), ParseError> {
        let Some(dots) = self.eat(Punct::Ellipsis)? else {
            let name = self.ident()?;
            self.expect(Punct::Colon)?;
            let t = self.ty()?;
            return Ok((HeadingEntry::Attr { name, ty: t.ty }, t.depth));
        };
        let mut span = dots.span;
        let name = matches!(
            self.peek(0)?.map(|t| t.kind),
            Some(TokenKind::Ident | TokenKind::QuotedName)
        );
        let shape = if name && !self.except_ahead()? {
            let (path, end) = self.type_path()?;
            span = span.to(end);
            Some(path)
        } else {
            None
        };
        let except = match self.except_ahead()? {
            true => {
                let (names, close) = self.except_names()?;
                span = span.to(close);
                names
            }
            false => Vec::new(),
        };
        let spread = ShapeSpread {
            shape,
            except,
            span,
        };
        Ok((HeadingEntry::Spread(spread), 0))
    }
}
