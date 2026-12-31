// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Lists: items between brackets, separated by commas.
//!
//! ```text
//!   f(a, b)      ( … )   arguments
//!   s { a, b }   { … }   entries, and the names after `except`
//! ```
//!
//! Any list may end with a comma (§6), so items can be one per line,
//! each with its comma, and added or moved without touching the others:
//! `f(a, b,)`. A comma with no item before it is an error: `f(,)`.

use rocoto_ir::Span;

use super::Parser;
use super::error::{Expected, ParseError};
use crate::lexer::Punct;

impl Parser<'_> {
    /// The items of a list whose opening symbol is taken, up to and
    /// including the `close` that ends it. `item` reads one item and says
    /// how deep it is. Gives the items, how deep the deepest is, and the
    /// span of `close`.
    pub(super) fn list<T>(
        &mut self,
        close: Punct,
        mut item: impl FnMut(&mut Self) -> Result<(T, usize), ParseError>,
    ) -> Result<(Vec<T>, usize, Span), ParseError> {
        let mut items = Vec::new();
        let mut depth = 0;
        loop {
            if let Some(end) = self.eat(close)? {
                return Ok((items, depth, end.span));
            }
            let (next, d) = item(self)?;
            depth = depth.max(d);
            items.push(next);
            if self.eat(Punct::Comma)?.is_none() {
                return match self.eat(close)? {
                    Some(end) => Ok((items, depth, end.span)),
                    None => Err(self.unexpected(Expected::CommaOr(close))?),
                };
            }
        }
    }
}
