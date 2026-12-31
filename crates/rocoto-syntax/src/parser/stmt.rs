// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Statements and blocks (§10, "Statements").
//!
//! ```text
//!   let x = e      a declaration
//!   e              an expression
//! ```
//!
//! Each statement ends with `;`, but for one that ends in a block, which
//! needs none and ends at its `}`, as in Rust. So at the start of a
//! statement, `{ a; } - 1` is a block and then `-1`. A `{` begins a block
//! there only where §5 says it begins no tuple, so `{ a }` is a tuple, as
//! it is anywhere.
//!
//! In a block, a last expression with no `;` after it is the block's
//! value.

use super::Parser;
use super::error::{Expected, ParseError, ParseErrorKind};
use super::operand::Parsed;
use crate::ast::{Block, ExprKind, Let, Prec, Stmt, StmtKind};
use crate::lexer::{Keyword, Punct, Token, TokenKind};
use crate::stack;

/// A statement, how deep its deepest expression is, and whether it ends
/// in a block, so needs no `;`.
struct Parts {
    stmt: Stmt,
    depth: usize,
    block_like: bool,
}

impl Parser<'_> {
    /// A block, from its `{`, which is taken.
    ///
    /// A statement that begins with a block reads it here, not through
    /// [`Parser::climb`], so this guards the stack itself (§6.3).
    pub(super) fn block(&mut self, open: Token) -> Result<Parsed, ParseError> {
        stack::guard(|| self.block_body(open))
    }

    /// The body of [`Parser::block`].
    fn block_body(&mut self, open: Token) -> Result<Parsed, ParseError> {
        self.deeper(open.span)?;
        let mut stmts = Vec::new();
        let mut depth = 0;
        let (value, close) = loop {
            if let Some(close) = self.eat(Punct::RBrace)? {
                break (None, close);
            }
            let parts = self.stmt()?;
            depth = depth.max(parts.depth);
            if self.eat(Punct::Semi)?.is_some() {
                stmts.push(parts.stmt);
                continue;
            }
            if let Some(close) = self.eat(Punct::RBrace)? {
                match parts.stmt.kind {
                    StmtKind::Expr(e) => break (Some(Box::new(e)), close),
                    // A declaration has no value to give.
                    _ => return Err(self.missing_semi(close)),
                }
            }
            if !parts.block_like {
                return Err(self.unexpected(Expected::SemiOr(Punct::RBrace))?);
            }
            stmts.push(parts.stmt);
        };
        self.shallower();
        let kind = ExprKind::Block(Block { stmts, value });
        Parsed::node(kind, open.span.to(close.span), &[depth], open.span)
    }

    /// One statement, without its `;`.
    fn stmt(&mut self) -> Result<Parts, ParseError> {
        let Some(first) = self.peek(0)? else {
            return Err(self.unexpected(Expected::Operand)?);
        };
        if first.kind == TokenKind::Keyword(Keyword::Let) {
            self.bump();
            let name = self.ident()?;
            self.expect(Punct::Eq)?;
            let value = self.climb(Prec::Or)?;
            let span = first.span.to(value.outer);
            let kind = StmtKind::Let(Let {
                name,
                value: value.expr,
            });
            return Ok(Parts {
                stmt: Stmt { kind, span },
                depth: value.depth,
                block_like: false,
            });
        }
        if first.kind == TokenKind::Punct(Punct::LBrace) && !self.tuple_ahead()? {
            self.bump();
            let block = self.block(first)?;
            let stmt = Stmt {
                span: block.outer,
                kind: StmtKind::Expr(block.expr),
            };
            return Ok(Parts {
                stmt,
                depth: block.depth,
                block_like: true,
            });
        }
        let e = self.climb(Prec::Or)?;
        let stmt = Stmt {
            span: e.outer,
            kind: StmtKind::Expr(e.expr),
        };
        Ok(Parts {
            stmt,
            depth: e.depth,
            block_like: false,
        })
    }

    /// The error for a `;` missing before `close`.
    fn missing_semi(&self, close: Token) -> ParseError {
        ParseError {
            kind: ParseErrorKind::UnexpectedToken {
                expected: Expected::Punct(Punct::Semi),
            },
            span: close.span,
        }
    }
}
