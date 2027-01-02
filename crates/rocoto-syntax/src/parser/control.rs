// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Conditionals and loops (§3.8, §6.1, §10), and the heads that `if`,
//! `while`, `match` and `for` begin with.
//!
//! ```text
//!   if     = "if" head block ( "else" "if" head block )* ( "else" block )?
//!   match  = "match" head "{" ( arm ( "," arm )* ","? )? "}"
//!   arm    = pattern ( "where" expr )? "=>" expr
//!   while  = "while" head block
//!   for    = "for" pattern "in" head block, the pattern in the head too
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
//! `in` is a contextual word (§2): a name elsewhere, and after `for`'s
//! pattern, where a name could not go on, the word.
//!
//! An `else if` chain is one [`If`], read by a loop, not by recursion.
//! An arm whose body ends in a block, as a block, `if`, `match`, `while`
//! or `for` does, needs no comma after it (§6.2), and ends at its `}`, as a
//! statement would.

use rocoto_ir::Span;

use super::Parser;
use super::error::{Expected, ParseError, ParseErrorKind};
use super::operand::{Parsed, number_kind};
use crate::ast::{Arm, Branch, ExprKind, For, If, Match, Prec, While};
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

    /// A `for`, from its `for`, which is taken. The pattern is in the
    /// head, so a variant's named fields there need parentheses (§3.8).
    pub(super) fn for_expr(&mut self, at: Token) -> Result<Parsed, ParseError> {
        self.deeper(at.span)?;
        let pattern = self.in_head(true, Parser::pattern)?;
        match self.peek(0)? {
            Some(word) if self.is_word(word, "in") => self.bump(),
            _ => return Err(self.unexpected(Expected::In)?),
        }
        let iter = self.head()?;
        let body = self.body()?;
        self.shallower();
        let span = at.span.to(body.outer);
        let kind = ExprKind::For(For {
            pattern: Box::new(pattern.pattern),
            iter: Box::new(iter.expr),
            body: Box::new(body.expr),
        });
        Parsed::node(
            kind,
            span,
            &[pattern.depth, iter.depth, body.depth],
            at.span,
        )
    }

    /// A `match`, from its `match`, which is taken.
    pub(super) fn match_expr(&mut self, at: Token) -> Result<Parsed, ParseError> {
        self.deeper(at.span)?;
        let scrutinee = self.head()?;
        self.expect(Punct::LBrace)?;
        let (arms, depth, close) = self.in_head(false, Parser::arms)?;
        self.shallower();
        let span = at.span.to(close);
        let kind = ExprKind::Match(Match {
            scrutinee: Box::new(scrutinee.expr),
            arms,
        });
        Parsed::node(kind, span, &[scrutinee.depth, depth], at.span)
    }

    /// A match's arms, after its `{`, up to and including the `}`: the
    /// arms, how deep the deepest is, and the `}`'s span.
    fn arms(&mut self) -> Result<(Vec<Arm>, usize, Span), ParseError> {
        let mut arms = Vec::new();
        let mut depth = 0;
        loop {
            if let Some(close) = self.eat(Punct::RBrace)? {
                return Ok((arms, depth, close.span));
            }
            let pattern = self.pattern()?;
            depth = depth.max(pattern.depth);
            let guard = match self.peek(0)? {
                Some(t) if t.kind == TokenKind::Keyword(Keyword::Where) => {
                    self.bump();
                    // §6.2: a guard takes no clause, so it ends at `=>`.
                    let guard = self.climb(Prec::Or)?;
                    depth = depth.max(guard.depth);
                    Some(guard.expr)
                }
                _ => None,
            };
            self.expect(Punct::FatArrow)?;
            // A body that ends in a block ends the arm there (§6.2).
            let (body, comma) = match self.block_like()? {
                Some(body) => (body, false),
                None => (self.climb(Prec::Clause)?, true),
            };
            depth = depth.max(body.depth);
            arms.push(Arm {
                pattern: pattern.pattern,
                guard,
                body: body.expr,
            });
            if self.eat(Punct::Comma)?.is_some() {
                continue;
            }
            if comma {
                let close = self.expect_kind(
                    TokenKind::Punct(Punct::RBrace),
                    Expected::CommaOr(Punct::RBrace),
                )?;
                return Ok((arms, depth, close.span));
            }
            self.arm_ended()?;
        }
    }

    /// Checks that no operator follows an arm's body that ended in a
    /// block, as in `a => if p { b } else { c } - 1`, where it could only
    /// have meant to go on. A `-` that touches a number begins the next
    /// arm's pattern, as in `-1 => …`. `is` is no operator the chain
    /// reads, but it goes on the same way.
    fn arm_ended(&mut self) -> Result<(), ParseError> {
        if let Some(is) = self.peek(0)?
            && is.kind == TokenKind::Keyword(Keyword::Is)
        {
            let kind = ParseErrorKind::ArmEnded;
            return Err(ParseError {
                kind,
                span: is.span,
            });
        }
        let Some((_, at, _)) = self.operator()? else {
            return Ok(());
        };
        if self.peek(0)?.map(|t| t.kind) == Some(TokenKind::Punct(Punct::Minus))
            && let Some(n) = self.peek(1)?
            && n.span.start() == at.end()
            && number_kind(n).is_some()
        {
            return Ok(());
        }
        let kind = ParseErrorKind::ArmEnded;
        Err(ParseError { kind, span: at })
    }

    /// A head: an expression that ends at the `{` of its body.
    pub(super) fn head(&mut self) -> Result<Parsed, ParseError> {
        self.in_head(true, |p| p.climb(Prec::Clause))
    }

    /// A body: a block, always, even `{ a }`, which elsewhere is a tuple.
    pub(super) fn body(&mut self) -> Result<Parsed, ParseError> {
        let open = self.expect(Punct::LBrace)?;
        self.in_head(false, |p| p.block(open))
    }
}
