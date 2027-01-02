// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! A type's name and its arguments (§3.5).
//!
//! ```text
//!   option<str>          a type
//!   decimal<12, 2>       numbers
//!   decimal<12, SCALE>   a name, which the checker may find is a constant
//! ```
//!
//! An argument that begins with a number or a `-` is a number, read as
//! an operand is, so a `-` directly before a literal is part of it (§2).
//! Anything else is a type.
//!
//! The arguments close with `>`, even where the lexer read `>=`: in
//! `let n: option<i32>= 1`, that is `>` and then `=`. Rocoto has no `>>`,
//! so `option<option<i32>>` needs no such care.

use rocoto_ir::Span;

use super::Parser;
use super::error::{Expected, ParseError, ParseErrorKind};
use super::ty::ParsedType;
use crate::ast::{ExprKind, Prec, TypeArg, TypeKind};
use crate::lexer::{Punct, TokenKind};

impl Parser<'_> {
    /// A type's name, and its arguments if `<` follows.
    pub(super) fn named_ty(&mut self) -> Result<ParsedType, ParseError> {
        let (path, span) = self.type_path()?;
        let Some(open) = self.eat(Punct::Lt)? else {
            let args = Vec::new();
            return ParsedType::node(TypeKind::Named { path, args }, span, &[]);
        };
        self.deeper(open.span)?;
        let mut args = Vec::new();
        let mut depth = 0;
        let close = loop {
            if let Some(close) = self.close_angle()? {
                break close;
            }
            let (arg, d) = self.type_arg()?;
            args.push(arg);
            depth = depth.max(d);
            if self.eat(Punct::Comma)?.is_none() {
                match self.close_angle()? {
                    Some(close) => break close,
                    None => return Err(self.unexpected(Expected::CommaOr(Punct::Gt))?),
                }
            }
        };
        self.shallower();
        let kind = TypeKind::Named { path, args };
        ParsedType::node(kind, span.to(close), &[depth])
    }

    /// One argument in `<…>`: a number, or a type.
    fn type_arg(&mut self) -> Result<(TypeArg, usize), ParseError> {
        let number = matches!(
            self.peek(0)?.map(|t| t.kind),
            Some(TokenKind::Int(_) | TokenKind::Decimal | TokenKind::Float)
                | Some(TokenKind::Punct(Punct::Minus))
        );
        if !number {
            let t = self.ty()?;
            return Ok((TypeArg::Type(t.ty), t.depth));
        }
        let e = self.climb(Prec::Postfix)?;
        let span = e.expr.span;
        match e.expr.into_kind() {
            ExprKind::Number(n) => Ok((TypeArg::Const(n, span), 0)),
            _ => Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken {
                    expected: Expected::TypeArg,
                },
                span: e.outer,
            }),
        }
    }

    /// The `>` that closes a type's arguments, if it is next. A `>=` is
    /// split, and its `=` left to read next.
    pub(super) fn close_angle(&mut self) -> Result<Option<Span>, ParseError> {
        let Some(t) = self.peek(0)? else {
            return Ok(None);
        };
        match t.kind {
            TokenKind::Punct(Punct::Gt) => {
                self.bump();
                Ok(Some(t.span))
            }
            TokenKind::Punct(Punct::Ge) => Ok(Some(self.split_first(t, Punct::Eq))),
            _ => Ok(None),
        }
    }
}
