// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! String and bytes literals, from the pieces the lexer gives (§2).
//!
//! ```text
//!   "a\tb #{n + 1}"
//!
//!   StrOpen  StrText(a) Escape('\t') StrText(b␣)  InterpOpen … InterpClose  StrClose
//!            └──────── Text("a\tb ") ────────┘   Interp(n + 1)
//! ```
//!
//! Text runs and escapes side by side make one text, so a string has one
//! form whatever escapes it used. The code in `#{…}` is any expression,
//! and counts a level of depth, as parentheses do. The lexer has checked
//! every escape, refused the bidi controls, and reported a string left
//! open, so the parser only puts the pieces together. A raw string comes
//! whole, as one token.

use super::Parser;
use super::error::{Expected, ParseError, ParseErrorKind};
use super::operand::Parsed;
use crate::ast::{ExprKind, Prec, Str, StrPart};
use crate::lexer::{Token, TokenKind};

impl Parser<'_> {
    /// A string, from its `"`, which is taken. A pattern's string may not
    /// `interpolate` (§6.2), since its value must be known.
    pub(super) fn string(&mut self, open: Token, interpolate: bool) -> Result<Parsed, ParseError> {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut depth = 0;
        let close = loop {
            match self.peek(0)? {
                Some(Token {
                    kind: TokenKind::StrText,
                    span,
                }) => {
                    self.bump();
                    text.push_str(self.text(span));
                }
                Some(Token {
                    kind: TokenKind::Escape(c),
                    ..
                }) => {
                    self.bump();
                    text.push(c);
                }
                Some(Token {
                    kind: TokenKind::InterpOpen,
                    span,
                }) => {
                    if !interpolate {
                        let kind = ParseErrorKind::PatternInterpolation;
                        return Err(ParseError { kind, span });
                    }
                    self.bump();
                    if !text.is_empty() {
                        parts.push(StrPart::Text(std::mem::take(&mut text)));
                    }
                    self.deeper(span)?;
                    let value = self.in_head(false, |p| p.climb(Prec::Clause))?;
                    self.expect_kind(TokenKind::InterpClose, Expected::InterpClose)?;
                    self.shallower();
                    depth = depth.max(value.depth);
                    parts.push(StrPart::Interp(value.expr));
                }
                _ => break self.expect_kind(TokenKind::StrClose, Expected::StrClose)?,
            }
        };
        if !text.is_empty() {
            parts.push(StrPart::Text(text));
        }
        let kind = ExprKind::Str(Str { parts });
        Parsed::node(kind, open.span.to(close.span), &[depth], open.span)
    }

    /// Bytes, from their `b"`, which is taken.
    pub(super) fn bytes(&mut self, open: Token) -> Result<Parsed, ParseError> {
        let mut bytes = Vec::new();
        let close = loop {
            match self.peek(0)? {
                // Bytes' text is ASCII, so it is its own bytes.
                Some(Token {
                    kind: TokenKind::StrText,
                    span,
                }) => {
                    bytes.extend_from_slice(self.text(span).as_bytes());
                }
                Some(Token {
                    kind: TokenKind::ByteEscape(b),
                    ..
                }) => bytes.push(b),
                _ => break self.expect_kind(TokenKind::StrClose, Expected::StrClose)?,
            }
            self.bump();
        };
        Parsed::node(
            ExprKind::Bytes(bytes),
            open.span.to(close.span),
            &[],
            open.span,
        )
    }

    /// A raw string or raw bytes, `token`, which is taken.
    pub(super) fn raw(&mut self, token: Token) -> Result<Parsed, ParseError> {
        let contents = token.raw_contents(self.source).unwrap_or_default();
        let kind = match token.kind {
            TokenKind::RawBytes => ExprKind::Bytes(contents.as_bytes().to_vec()),
            _ if contents.is_empty() => ExprKind::Str(Str { parts: vec![] }),
            _ => ExprKind::Str(Str {
                parts: vec![StrPart::Text(contents.to_owned())],
            }),
        };
        Parsed::node(kind, token.span, &[], token.span)
    }
}
