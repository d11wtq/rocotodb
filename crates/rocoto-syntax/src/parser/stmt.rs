// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Statements, blocks and scripts (§10, "Statements"; §13).
//!
//! ```text
//!   let x = e      a declaration, with a type if `: T` follows the name
//!   const X = e    a constant (§9), read by [`super::decl`] as `let` is
//!   type t = T     a type (§3.2), read by [`super::type_decl`]
//!   a := e, …      an assignment: to a name or a path, never anything else
//!   e              an expression
//! ```
//!
//! `stored` before a declaration puts it in the catalog (§9), and
//! `virtual` before a `let` makes it a view. They are contextual words
//! (§2), so each is a prefix only there: `stored` before `let`, `const`
//! or `type`, and `virtual` before `let`. A stored declaration is a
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
use crate::ast::{Assign, Block, ExprKind, Prec, Script, Stmt, StmtKind};
use crate::lexer::{Keyword, Punct, Token, TokenKind};
use rocoto_ir::stack;

/// A statement, how deep its deepest expression is, and whether it is an
/// expression that begins with a block and ends at its `}`, so needs no
/// `;`.
pub(super) struct Parts {
    pub(super) stmt: Stmt,
    pub(super) depth: usize,
    pub(super) block_like: bool,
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
        let next = self.peek(1)?;
        let stored_type =
            self.is_word(first, "stored") && next.is_some_and(|t| self.is_word(t, "type"));
        let declaration = self.declaration_ahead(first)?;
        if (stored_type || declaration.is_some_and(|(stored, ..)| stored)) && !top {
            let kind = ParseErrorKind::NotAtTopLevel("stored");
            return Err(ParseError {
                kind,
                span: first.span,
            });
        }
        if stored_type {
            self.bump();
            return self.type_decl(first, true);
        }
        if let Some((stored, view, word)) = declaration {
            for _ in 0..usize::from(stored) + usize::from(view) {
                self.bump();
            }
            return self.declaration(first, word, stored, view);
        }
        if self.is_word(first, "type") && self.type_decl_ahead()? {
            return self.type_decl(first, false);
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

    /// Whether a declaration begins at `first`, and if so whether it is
    /// `stored` and a view, and its `let` or `const`. `stored` and
    /// `virtual` are its prefixes only where one of those follows them,
    /// `virtual` before `let` alone, and names anywhere else.
    fn declaration_ahead(
        &mut self,
        first: Token,
    ) -> Result<Option<(bool, bool, Token)>, ParseError> {
        let keyword = |t: Option<Token>, words: &[Keyword]| {
            t.filter(|t| words.iter().any(|w| t.kind == TokenKind::Keyword(*w)))
        };
        let stored = self.is_word(first, "stored");
        let at = usize::from(stored);
        if let Some(t) = self.peek(at)?
            && self.is_word(t, "virtual")
            && let Some(word) = keyword(self.peek(at + 1)?, &[Keyword::Let])
        {
            return Ok(Some((stored, true, word)));
        }
        let word = keyword(self.peek(at)?, &[Keyword::Let, Keyword::Const]);
        Ok(word.map(|word| (stored, false, word)))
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
