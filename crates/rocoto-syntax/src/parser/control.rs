// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Conditionals and loops (§6.1, §10), and the heads that `if`, `while`,
//! `match` and `for` begin with.
//!
//! ```text
//!   if     = "if" head block ( "else" "if" head block )* ( "else" block )?
//!   while  = "while" head block
//!   head   = expr, in which a `{` opens the body
//! ```
//!
//! **The head rule.** A head ends at its first `{`, which opens the body
//! (§6.1). `for t in r { sno }` could otherwise be a loop over
//! `r { sno }`. So in a head, a `{` after an operand is no brace form, a
//! `{` where an operand begins is an error (`if { a } = b { … }`), and
//! `tuple` before a `{` is a name. Brackets lift the rule, so
//! `if (t { sno }) = key { … }` and `if f({ a: 1 }) { … }` are fine,
//! and the body, being in braces, is out of the head too.
//!
//! ```text
//!   if r { sno } = k { … }
//!      └┬┘ └───── the body, then `= k`, which is an error
//!       the head
//! ```
//!
//! An `else if` chain is one [`If`], read by a loop, not by recursion.

use super::Parser;
use super::error::{Expected, ParseError};
use super::operand::Parsed;
use crate::ast::{Branch, ExprKind, If, Prec, While};
use crate::lexer::{Keyword, Punct, Token, TokenKind};

impl Parser<'_> {
    /// An `if`, from its `if`, which is taken.
    pub(super) fn if_expr(&mut self, at: Token) -> Result<Parsed, ParseError> {
        self.deeper(at.span)?;
        let mut branches = Vec::new();
        let mut depths = Vec::new();
        let mut otherwise = None;
        let end = loop {
            let cond = self.head()?;
            let body = self.body()?;
            depths.extend([cond.depth, body.depth]);
            let end = body.outer;
            branches.push(Branch {
                cond: cond.expr,
                body: body.expr,
            });
            if self.peek(0)?.map(|t| t.kind) != Some(TokenKind::Keyword(Keyword::Else)) {
                break end;
            }
            self.bump();
            match self.peek(0)? {
                Some(t) if t.kind == TokenKind::Keyword(Keyword::If) => self.bump(),
                Some(t) if t.kind == TokenKind::Punct(Punct::LBrace) => {
                    let body = self.body()?;
                    depths.push(body.depth);
                    let end = body.outer;
                    otherwise = Some(Box::new(body.expr));
                    break end;
                }
                _ => return Err(self.unexpected(Expected::Else)?),
            }
        };
        self.shallower();
        let kind = ExprKind::If(If {
            branches,
            otherwise,
        });
        Parsed::node(kind, at.span.to(end), &depths, at.span)
    }

    /// A `while`, from its `while`, which is taken.
    pub(super) fn while_expr(&mut self, at: Token) -> Result<Parsed, ParseError> {
        self.deeper(at.span)?;
        let cond = self.head()?;
        let body = self.body()?;
        self.shallower();
        let span = at.span.to(body.outer);
        let kind = ExprKind::While(While {
            cond: Box::new(cond.expr),
            body: Box::new(body.expr),
        });
        Parsed::node(kind, span, &[cond.depth, body.depth], at.span)
    }

    /// A head: an expression that ends at the `{` of its body.
    pub(super) fn head(&mut self) -> Result<Parsed, ParseError> {
        self.in_head(true, |p| p.climb(Prec::Or))
    }

    /// A body: a block, always, even `{ a }`, which elsewhere is a tuple.
    pub(super) fn body(&mut self) -> Result<Parsed, ParseError> {
        let open = self.expect(Punct::LBrace)?;
        self.in_head(false, |p| p.block(open))
    }
}
