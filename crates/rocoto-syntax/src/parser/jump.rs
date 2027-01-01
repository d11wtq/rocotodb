// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! `break`, `continue` and `return` (§6.3, §10).
//!
//! ```text
//!   break          Break
//!   continue       Continue
//!   return         Return(None)
//!   return r where p      Return(r where p)
//! ```
//!
//! They are the prefix forms of the loosest level, 13, with closures,
//! `commit` and `rollback`, which come later. `break` and `continue` take
//! no operand. `return` takes one if the next token can begin an
//! expression, as in Rust, so `return;` and `{ return }` have none, and
//! that operand reaches as far to the right as it can, wherever the
//! `return` is: `a + return b * c` returns `b * c`.
//!
//! None of them takes a postfix form: `break.f` is an error, and so is
//! `return.f`, whose `.` cannot begin an expression.

use super::Parser;
use super::error::ParseError;
use super::operand::Parsed;
use crate::ast::{ExprKind, Prec};
use crate::lexer::Token;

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
