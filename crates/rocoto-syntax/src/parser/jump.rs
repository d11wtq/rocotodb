// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! `break`, `continue`, `return` and closures (§6.3, §10).
//!
//! ```text
//!   break             Break
//!   continue          Continue
//!   return            Return(None)
//!   return r where p  Return(r where p)
//!   |a, b: T| a + b   Closure([a, b: T], a + b)
//!
//!   closure = "|" ( param ( "," param )* ","? )? "|" expr
//!   param   = pattern, with no `|` outside parentheses, ( ":" type )?
//! ```
//!
//! They are the prefix forms of the loosest level, 13, with `commit` and
//! `rollback`, which come later. `break` and `continue` take
//! no operand. `return` takes one if the next token can begin an
//! expression, as in Rust, so `return;` and `{ return }` have none, and
//! that operand reaches as far to the right as it can, wherever the
//! `return` is: `a + return b * c` returns `b * c`.
//!
//! A closure's body reaches as far too. Its parameters are patterns, but
//! a top-level `|` would end them, so an alternative there needs
//! parentheses: `|(a | b)| e`. They are between `|`s, so out of any head
//! (§6.1). `||` is two `|`s, so `|| e` has no parameters.
//!
//! None of them takes a postfix form: `break.f` is an error, and so is
//! `return.f`, whose `.` cannot begin an expression.

use super::Parser;
use super::error::ParseError;
use super::operand::Parsed;
use crate::ast::{Closure, ClosureParam, ExprKind, Prec};
use crate::lexer::{Punct, Token};

impl Parser<'_> {
    /// A `return`, from its `return`, which is taken.
    pub(super) fn return_expr(&mut self, at: Token) -> Result<Parsed, ParseError> {
        match self.peek(0)? {
            Some(next) if self.begins_operand(next) => {
                self.deeper(at.span)?;
                let value = self.climb(Prec::Reach)?;
                self.shallower();
                let span = at.span.to(value.outer);
                let kind = ExprKind::Return(Some(Box::new(value.expr)));
                Parsed::node(kind, span, &[value.depth], at.span)
            }
            _ => Parsed::leaf(ExprKind::Return(None), at.span),
        }
    }

    /// A closure, from its first `|`, which is taken.
    pub(super) fn closure(&mut self, at: Token) -> Result<Parsed, ParseError> {
        self.deeper(at.span)?;
        let (params, params_depth, _) =
            self.in_head(false, |p| p.list(Punct::Pipe, Parser::closure_param))?;
        let body = self.climb(Prec::Reach)?;
        self.shallower();
        let span = at.span.to(body.outer);
        let kind = ExprKind::Closure(Closure {
            params,
            body: Box::new(body.expr),
        });
        Parsed::node(kind, span, &[params_depth, body.depth], at.span)
    }

    /// One of a closure's parameters, and how deep it is.
    fn closure_param(&mut self) -> Result<(ClosureParam, usize), ParseError> {
        let pattern = self.alt()?;
        let ty = match self.eat(Punct::Colon)? {
            Some(_) => Some(self.ty()?),
            None => None,
        };
        let depth = pattern.depth.max(ty.as_ref().map_or(0, |t| t.depth));
        let param = ClosureParam {
            pattern: pattern.pattern,
            ty: ty.map(|t| t.ty),
        };
        Ok((param, depth))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::{Keyword, Punct};
    use crate::parser::error::{Expected, ParseErrorKind};

    /// Whether the parser refuses `source` at its first token, as no
    /// operand.
    fn refused_at_once(source: &str) -> bool {
        matches!(
            Parser::new(source).operand(Prec::Reach),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken { expected: Expected::Operand },
                span,
            }) if span.start() == 0
        )
    }

    #[test]
    fn what_begins_an_operand_is_what_operand_reads() {
        let words = Keyword::ALL.iter().map(|k| k.as_str());
        let puncts = Punct::ALL.iter().map(|p| p.as_str());
        let others = [
            "a", "`a`", "$p", "\"s\"", "b\"x\"", "r\"x\"", "1", "1.5", "1e3", "_", "'l",
        ];
        for source in words.chain(puncts).chain(others) {
            let mut parser = Parser::new(source);
            let token = parser.peek(0).unwrap().unwrap();
            assert_eq!(
                parser.begins_operand(token),
                !refused_at_once(source),
                "{source}"
            );
        }
    }

    #[test]
    fn in_a_head_a_brace_begins_no_operand() {
        let mut parser = Parser::new("{");
        let token = parser.peek(0).unwrap().unwrap();
        assert!(parser.begins_operand(token));
        parser.head = true;
        assert!(!parser.begins_operand(token));
    }
}
