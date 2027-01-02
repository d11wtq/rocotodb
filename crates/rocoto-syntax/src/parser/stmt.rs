// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Statements, blocks and scripts (§10, "Statements"; §13).
//!
//! ```text
//!   let x = e      a declaration, with a type if `: T` follows the name
//!   let x: T       one with no value, which needs its type (§9)
//!   const X = e    a constant, which needs its value (§9)
//!   a := e, …      an assignment: to a name or a path, never anything else
//!   e              an expression
//! ```
//!
//! `stored` before a declaration puts it in the catalog (§9). It is a
//! contextual word (§2), so it is the prefix only before `let` or
//! `const`, and a name anywhere else. A stored declaration is a
//! statement only at the top level of a script: anything declared in a
//! block or a body is local to it, and a stored object outlives them.
//!
//! Each statement ends with `;`, but for an expression statement that
//! ends in a block, which needs none and ends at its `}`, as in Rust
//! (§10). The parser knows one by how it begins: with a block, `if`,
//! `match`, `while` or `for`, and later `transaction` and the like. So at the start of a
//! statement, `{ a; } - 1` is a block and then `-1`, while a `let` whose
//! value is a block, `let x = { 1 }`, still needs its `;`. A `{` begins a
//! block there only where §5 says it begins no tuple, so `{ a }` is a
//! tuple, as it is anywhere.
//!
//! In a block, a last expression with no `;` after it is the block's
//! value. At the top level of a script, `;` only separates statements,
//! and every value is a result (§13).

use super::Parser;
use super::error::{Expected, ParseError, ParseErrorKind};
use super::operand::Parsed;
use crate::ast::{Assign, Block, Const, ExprKind, Let, Prec, Script, Stmt, StmtKind};
use crate::lexer::{Keyword, Punct, Token, TokenKind};
use crate::stack;

/// A statement, how deep its deepest expression is, and whether it is an
/// expression that begins with a block and ends at its `}`, so needs no
/// `;`.
struct Parts {
    stmt: Stmt,
    depth: usize,
    block_like: bool,
}

impl Parser<'_> {
    /// The statements of a whole script.
    pub fn script(&mut self) -> Result<Script, ParseError> {
        let mut stmts = Vec::new();
        while self.peek(0)?.is_some() {
            let parts = self.stmt(true)?;
            stmts.push(parts.stmt);
            if self.eat(Punct::Semi)?.is_none() && !parts.block_like && self.peek(0)?.is_some() {
                return Err(self.unexpected(Expected::SemiOrEnd)?);
            }
        }
        Ok(Script { stmts })
    }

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
            let parts = self.stmt(false)?;
            depth = depth.max(parts.depth);
            if self.eat(Punct::Semi)?.is_some() {
                stmts.push(parts.stmt);
                continue;
            }
            if let Some(close) = self.eat(Punct::RBrace)? {
                match parts.stmt.kind {
                    StmtKind::Expr(e) => break (Some(Box::new(e)), close),
                    // A declaration or assignment has no value to give.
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

    /// One statement, without its `;`, at the top level of a script if
    /// `top`.
    fn stmt(&mut self, top: bool) -> Result<Parts, ParseError> {
        let Some(first) = self.peek(0)? else {
            return Err(self.unexpected(Expected::Operand)?);
        };
        if self.is_word(first, "stored")
            && let Some(next) = self.peek(1)?
            && matches!(next.kind, TokenKind::Keyword(Keyword::Let | Keyword::Const))
        {
            if !top {
                let kind = ParseErrorKind::NotAtTopLevel("stored");
                return Err(ParseError {
                    kind,
                    span: first.span,
                });
            }
            self.bump();
            return self.declaration(first, next, true);
        }
        if matches!(
            first.kind,
            TokenKind::Keyword(Keyword::Let | Keyword::Const)
        ) {
            return self.declaration(first, first, false);
        }
        if let Some(block) = self.block_like()? {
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
        let e = self.climb(Prec::Clause)?;
        if self.peek(0)?.map(|t| t.kind) != Some(TokenKind::Punct(Punct::Assign)) {
            let stmt = Stmt {
                span: e.outer,
                kind: StmtKind::Expr(e.expr),
            };
            return Ok(Parts {
                stmt,
                depth: e.depth,
                block_like: false,
            });
        }
        self.assignments(e)
    }

    /// `let x: T = e`, `let x: T` or `const X: T = e`, from its first
    /// word, `first`,
    /// which is `stored` if `stored`, and its `let` or `const`, `word`.
    fn declaration(
        &mut self,
        first: Token,
        word: Token,
        stored: bool,
    ) -> Result<Parts, ParseError> {
        self.bump();
        let name = self.ident()?;
        let ty = match self.eat(Punct::Colon)? {
            Some(_) => Some(self.ty()?),
            None => None,
        };
        let value = match self.eat(Punct::Eq)? {
            Some(_) => Some(self.climb(Prec::Clause)?),
            // Only a `let` with a type can leave out its value.
            None if ty.is_some() && word.kind == TokenKind::Keyword(Keyword::Let) => None,
            None => return Err(self.unexpected(Expected::Punct(Punct::Eq))?),
        };
        let mut end = name.span;
        let mut depth = 0;
        for (outer, d) in ty
            .iter()
            .map(|t| (t.outer, t.depth))
            .chain(value.iter().map(|v| (v.outer, v.depth)))
        {
            end = outer;
            depth = depth.max(d);
        }
        let span = first.span.to(end);
        let ty = ty.map(|t| t.ty);
        let kind = match value.map(|v| v.expr) {
            Some(value) if word.kind == TokenKind::Keyword(Keyword::Const) => {
                StmtKind::Const(Const {
                    stored,
                    name,
                    ty,
                    value,
                })
            }
            value => StmtKind::Let(Let {
                stored,
                name,
                ty,
                value,
            }),
        };
        Ok(Parts {
            stmt: Stmt { kind, span },
            depth,
            block_like: false,
        })
    }

    /// An expression that ends in a block, if one is next: a block, `if`,
    /// `match`, `while` or `for`. Where a statement or an arm's body begins, it
    /// ends there, at its `}` (§6.2, §10).
    pub(super) fn block_like(&mut self) -> Result<Option<Parsed>, ParseError> {
        let Some(first) = self.peek(0)? else {
            return Ok(None);
        };
        let parse = match first.kind {
            TokenKind::Punct(Punct::LBrace) if !self.tuple_ahead()? => Parser::block,
            TokenKind::Keyword(Keyword::If) => Parser::if_expr,
            TokenKind::Keyword(Keyword::Match) => Parser::match_expr,
            TokenKind::Keyword(Keyword::For) => Parser::for_expr,
            TokenKind::Keyword(Keyword::While) => Parser::while_expr,
            _ => return Ok(None),
        };
        self.bump();
        // An arm's body reaches here without going through `climb`, so
        // this grows the stack for nested arms (§6.2).
        stack::guard(|| parse(self, first)).map(Some)
    }

    /// An assignment, or several, from its first target, `target`.
    fn assignments(&mut self, mut target: Parsed) -> Result<Parts, ParseError> {
        let start = target.outer;
        let mut assigns = Vec::new();
        let mut depth = 0;
        loop {
            let target_span = target.expr.span;
            let ExprKind::Path(path) = target.expr.into_kind() else {
                let kind = ParseErrorKind::InvalidAssignment;
                return Err(ParseError {
                    kind,
                    span: target.outer,
                });
            };
            self.expect(Punct::Assign)?;
            let value = self.climb(Prec::Clause)?;
            depth = depth.max(value.depth);
            let end = value.outer;
            assigns.push(Assign {
                target: path,
                target_span,
                value: value.expr,
            });
            if self.eat(Punct::Comma)?.is_none() {
                let stmt = Stmt {
                    kind: StmtKind::Assign(assigns),
                    span: start.to(end),
                };
                return Ok(Parts {
                    stmt,
                    depth,
                    block_like: false,
                });
            }
            target = self.climb(Prec::Clause)?;
        }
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
