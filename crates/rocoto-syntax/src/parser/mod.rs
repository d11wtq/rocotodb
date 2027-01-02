// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The parser: tokens in, an AST out.
//!
//! It reads the tokens once, left to right, looking at most three tokens
//! ahead, and builds the tree as it goes. Expressions are parsed by
//! *precedence climbing* ([`expr`]): one function per operand
//! ([`operand`]), one loop per chain of operators, and the table of §6.3
//! to say where a chain ends.
//!
//! ```text
//!   tokens ──► Parser ──► Expr
//!              │  peek(n): a small window over the lexer
//!              │  depth:   how deeply it is nested so far
//! ```
//!
//! **Depth.** A script controls how deep its tree is, and everything that
//! walks a tree, this parser included, recurses on it. So the parser
//! refuses a tree deeper than [`MAX_DEPTH`] with `syntax.too_deep`
//! (§6.3), and every later pass may recurse without its own check.
//!
//! It is the tree's depth that is limited, not the parser's: a chain
//! such as `a + a + a` deepens the tree without recursing. Each node
//! knows its depth as it is built. The parser also counts how deeply it
//! has recursed, since it recurses before it builds: `((((a))))`,
//! `- - - a` and `a ?? a ?? a` are each parsed from the inside out. Each
//! level of recursion is a level of the tree it will build, so that count
//! stops a deep script early, and never refuses a tree the limit allows.

pub mod braces;
pub mod clause;
pub mod control;
pub mod decl;
pub mod error;
pub mod expr;
pub mod generic;
pub mod heading;
pub mod jump;
pub mod list;
pub mod operand;
pub mod pattern;
pub mod postfix;
pub mod stmt;
pub mod string;
pub mod tuple;
pub mod ty;
pub mod type_decl;

use std::collections::VecDeque;

use rocoto_ir::Span;

use crate::ast::{Expr, Pattern, Script, Type};
use crate::lexer::{Lexer, Punct, Token, TokenKind};

pub use error::{Expected, ParseError, ParseErrorKind};

/// How deep an expression's tree may be (§6.3, `syntax.too_deep`).
///
/// Deep enough for any expression a person writes; shallow enough that a
/// pass recursing on the tree stays well within a thread's stack.
pub const MAX_DEPTH: usize = 256;

/// Parses `source` as one expression.
///
/// ```
/// use rocoto_syntax::ast::{BinaryOp, ExprKind};
/// use rocoto_syntax::parse_expr;
///
/// let e = parse_expr("a + b * c").unwrap();
/// let ExprKind::Binary { op, rhs, .. } = e.into_kind() else { panic!() };
/// assert_eq!(op, BinaryOp::Add);
/// assert!(matches!(rhs.kind, ExprKind::Binary { op: BinaryOp::Mul, .. }));
/// ```
pub fn parse_expr(source: &str) -> Result<Expr, ParseError> {
    let mut parser = Parser::new(source);
    let expr = parser.expr()?;
    parser.end()?;
    Ok(expr)
}

/// Parses `source` as a script: statements, each ended by `;` but for
/// the last and those that end in a block (§10, §13).
///
/// ```
/// use rocoto_syntax::parse_script;
///
/// let script = parse_script("let n = 1; n := n + 1; { n; } n").unwrap();
/// assert_eq!(script.stmts.len(), 4);
/// ```
pub fn parse_script(source: &str) -> Result<Script, ParseError> {
    Parser::new(source).script()
}

/// Parses `source` as one type (§3.3).
///
/// ```
/// use rocoto_syntax::ast::TypeKind;
/// use rocoto_syntax::parse_type;
///
/// let t = parse_type("fn(i32) -> str?[]").unwrap();
/// let TypeKind::Fn { result: Some(result), .. } = t.into_kind() else { panic!() };
/// assert!(matches!(result.kind, TypeKind::Array(_)));
/// ```
pub fn parse_type(source: &str) -> Result<Type, ParseError> {
    let mut parser = Parser::new(source);
    let t = parser.ty()?;
    parser.end()?;
    Ok(t.ty)
}

/// Parses `source` as one pattern (§6.2).
///
/// ```
/// use rocoto_syntax::ast::PatternKind;
/// use rocoto_syntax::parse_pattern;
///
/// let p = parse_pattern("s @ shipped | pending").unwrap();
/// let PatternKind::Or(alts) = p.into_kind() else { panic!() };
/// assert!(matches!(alts[0].kind, PatternKind::Bind { .. }));
/// ```
pub fn parse_pattern(source: &str) -> Result<Pattern, ParseError> {
    let mut parser = Parser::new(source);
    let p = parser.pattern()?;
    parser.end()?;
    Ok(p.pattern)
}

/// The state of a parse: where it is in the tokens.
pub struct Parser<'s> {
    source: &'s str,
    lexer: Lexer<'s>,
    /// The next tokens, read but not yet taken.
    ahead: VecDeque<Token>,
    /// How deeply the operand being parsed is nested.
    depth: usize,
    /// Whether this is the head of `if`, `while`, `match` or `for`, not
    /// nested in brackets, where a `{` opens the body (§6.1).
    head: bool,
}

impl<'s> Parser<'s> {
    /// A parser at the start of `source`.
    pub fn new(source: &'s str) -> Self {
        Parser {
            source,
            lexer: Lexer::new(source),
            ahead: VecDeque::with_capacity(2),
            depth: 0,
            head: false,
        }
    }

    /// The token `n` ahead, or `None` at the end. A lexical
    /// error is the parse's error when the parser reaches it.
    fn peek(&mut self, n: usize) -> Result<Option<Token>, ParseError> {
        while self.ahead.len() <= n {
            match self.lexer.next() {
                Some(token) => self.ahead.push_back(token?),
                None => return Ok(None),
            }
        }
        Ok(Some(self.ahead[n]))
    }

    /// Moves past the next token, which the caller has peeked.
    fn bump(&mut self) {
        self.ahead.pop_front();
    }

    /// The text at `span`, which is a token's, so lies in the script.
    fn text(&self, span: Span) -> &'s str {
        self.source.get(span.range()).unwrap_or_default()
    }

    /// Takes the next token if it is `punct`.
    fn eat(&mut self, punct: Punct) -> Result<Option<Token>, ParseError> {
        match self.peek(0)? {
            Some(t) if t.kind == TokenKind::Punct(punct) => {
                self.bump();
                Ok(Some(t))
            }
            _ => Ok(None),
        }
    }

    /// An error at the next token: `expected`, where something else is.
    fn unexpected(&mut self, expected: Expected) -> Result<ParseError, ParseError> {
        Ok(match self.peek(0)? {
            Some(t) => ParseError {
                kind: ParseErrorKind::UnexpectedToken { expected },
                span: t.span,
            },
            None => ParseError {
                kind: ParseErrorKind::UnexpectedEnd { expected },
                span: Span::empty(self.source.len()),
            },
        })
    }

    /// Whether `token` is the contextual word `word` (§2), written bare.
    /// A quoted name's text has its backticks, so `` `except` `` is not.
    fn is_word(&self, token: Token, word: &str) -> bool {
        self.text(token.span) == word
    }

    /// Takes the next token, which must be `punct`.
    fn expect(&mut self, punct: Punct) -> Result<Token, ParseError> {
        self.expect_kind(TokenKind::Punct(punct), Expected::Punct(punct))
    }

    /// Takes the next token, which must be of `kind`, or says what was
    /// `expected` there.
    fn expect_kind(&mut self, kind: TokenKind, expected: Expected) -> Result<Token, ParseError> {
        match self.peek(0)? {
            Some(t) if t.kind == kind => {
                self.bump();
                Ok(t)
            }
            _ => Err(self.unexpected(expected)?),
        }
    }

    /// Checks that the script has ended.
    pub fn end(&mut self) -> Result<(), ParseError> {
        match self.peek(0)? {
            None => Ok(()),
            Some(_) => Err(self.unexpected(Expected::End)?),
        }
    }

    /// Goes one level deeper, at `span`, or refuses to.
    fn deeper(&mut self, span: Span) -> Result<(), ParseError> {
        self.depth += 1;
        too_deep(self.depth, span)
    }

    /// Comes back out of a level [`Parser::deeper`] went into.
    fn shallower(&mut self) {
        self.depth -= 1;
    }

    /// Runs `f` in a head, if `head`, or out of one: inside brackets, or
    /// in a body. Whichever it was before, it is again after.
    fn in_head<T>(&mut self, head: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let outer = std::mem::replace(&mut self.head, head);
        let result = f(self);
        self.head = outer;
        result
    }
}

/// The error for a tree `depth` deep, if that is too deep.
fn too_deep(depth: usize, span: Span) -> Result<(), ParseError> {
    if depth > MAX_DEPTH {
        let kind = ParseErrorKind::TooDeep;
        return Err(ParseError { kind, span });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lexical_error_is_the_parse_error() {
        let e = parse_expr("(%").unwrap_err();
        assert_eq!(e.code(), "syntax.unexpected_character");
        assert_eq!(e.span, Span::new(1, 2));
    }

    #[test]
    fn the_end_is_checked() {
        let e = parse_expr("a b").unwrap_err();
        assert_eq!(
            e.kind,
            ParseErrorKind::UnexpectedToken {
                expected: Expected::End
            }
        );
        assert_eq!(e.span, Span::new(2, 3));
    }

    #[test]
    fn a_missing_operand_at_the_end_is_an_empty_span_there() {
        let e = parse_expr("((").unwrap_err();
        assert_eq!(
            e.kind,
            ParseErrorKind::UnexpectedEnd {
                expected: Expected::Operand
            }
        );
        assert_eq!(e.span, Span::empty(2));
    }
}
