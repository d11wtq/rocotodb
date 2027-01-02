// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Parse errors: tokens in an order the grammar doesn't allow.
//!
//! As with the lexer's, each error has a span and a code from §14.3, and
//! the code is the contract. A lexical error reaches the parser first,
//! and keeps the lexer's code. The parser's own:
//!
//! ```text
//!   syntax.unexpected_token     `a + )`, `a b`, `a = not b`
//!   syntax.unexpected_end       `a +`, `(a`
//!   syntax.chained_operator     `a < b < c`, `1..2..3`: these do not chain (§6.3)
//!   syntax.too_deep             nested past MAX_DEPTH (§6.3)
//!   syntax.invalid_assignment   `t.a := 1`: only a name or path (§10)
//!   syntax.not_at_top_level     `{ stored let x = 1; }`: only in a script (§9)
//!   syntax.pattern_interpolation  `"#{a}"` in a pattern, whose value must be known (§6.2)
//! ```
//!
//! The parser stops at its first error, for now. A script's statements
//! will each be parsed on their own, so that one bad statement doesn't
//! hide errors in the rest.

use std::fmt;

use rocoto_ir::Span;

use super::MAX_DEPTH;
use crate::ast::{BinaryOp, Prec};
use crate::lexer::{LexError, LexErrorKind, Punct};

/// Tokens the grammar doesn't allow where they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// What is wrong.
    pub kind: ParseErrorKind,
    /// The text it is about.
    pub span: Span,
}

/// What is wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseErrorKind {
    /// Text that is not a token at all.
    Lex(LexErrorKind),
    /// A token where something else was expected.
    UnexpectedToken {
        /// What was expected.
        expected: Expected,
    },
    /// The end of the script, where something more was expected.
    UnexpectedEnd {
        /// What was expected.
        expected: Expected,
    },
    /// `not` as the operand of an operator that binds more tightly than
    /// it, as in `a = not b`, which would read as `a = (not b)` but
    /// looks like `not (a = b)`.
    NotNeedsParentheses,
    /// Two operators of a level that does not chain, such as `a < b < c`.
    Chained {
        /// The first.
        first: BinaryOp,
        /// The second, where the error is.
        then: BinaryOp,
    },
    /// `is` beside a comparison, or another `is`, as in `a = b is c`:
    /// they share a level, which does not chain.
    ChainedIs,
    /// An operator that binds more tightly than `is` after its pattern,
    /// as in `x is 1 + 2`, where it could only apply to the whole `is`.
    AfterPattern,
    /// An operator or `is` after a clause, as in `r order by { k } + 1`:
    /// every operator binds more tightly than a clause (§6.3), so it can
    /// only apply to what the clause applies to.
    AfterClause,
    /// An operator after an arm's body that ended in a block, as in
    /// `a => if p { b } else { c } - 1`: the arm ends at the `}` (§6.2).
    ArmEnded,
    /// Nesting deeper than [`MAX_DEPTH`].
    TooDeep,
    /// `:=` after something that is no name or path, as in `t.a := 1`.
    InvalidAssignment,
    /// A statement that changes the catalog, such as a `stored`
    /// declaration, in a block or a body rather than at the top level of
    /// a script (§9). It holds the word that begins the statement.
    NotAtTopLevel(&'static str),
    /// `enum { … }` where a type is written, not as a declaration's base:
    /// an enum is declared, and named where it is used (§3.2).
    AnonymousEnum,
    /// A variant's named field whose name is all digits, as `` `0` ``,
    /// which would be a positional field (§3.2).
    DigitFieldName,
    /// Keys after a `let`'s name with no type before them, as in `let r
    /// key { k }`, where `let r: _ key { k }` is meant (§9).
    KeysWithoutType,
    /// `#{…}` in a pattern's string, whose value must be known (§6.2).
    PatternInterpolation,
    /// A `{` where a head needs an operand, as in `if { a } = b { … }`.
    /// In a head, a `{` opens the body (§6.1).
    BraceInHead,
}

/// What the parser expected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expected {
    /// The start of an operand: a name, a literal, `(`, `-` or `not`.
    Operand,
    /// A name, such as after `::`.
    Name,
    /// An entry of a brace form: a name or `...` (§7.2).
    Entry,
    /// The start of a type (§3.3): a name, `fn`, `(`, `tuple {` or
    /// `relation {`.
    Type,
    /// An argument in a type's `<…>`: a type or a number (§3.5).
    TypeArg,
    /// The start of a pattern (§6.2): a name, a literal, `_`, `(`, `{`,
    /// `..` or `..<`.
    Pattern,
    /// A literal: a number, a string, bytes, `true` or `false`, as a
    /// range's end (§6.2).
    Literal,
    /// This symbol.
    Punct(Punct),
    /// A `,`, as a list goes on, or this symbol, which ends it.
    CommaOr(Punct),
    /// A `;`, which ends a statement, or this symbol, which ends the
    /// statements.
    SemiOr(Punct),
    /// A `;`, or the end of the script.
    SemiOrEnd,
    /// What follows `else`: `if`, or a block.
    Else,
    /// The word `in`, after `for`'s pattern.
    In,
    /// The word `by`, after `order`.
    By,
    /// The word `key`, after `foreign`.
    Key,
    /// The `}` that closes an interpolation.
    InterpClose,
    /// The `"` that closes a string or bytes.
    StrClose,
    /// Nothing more: the end of the script.
    End,
}

impl From<LexError> for ParseError {
    fn from(e: LexError) -> Self {
        ParseError {
            kind: ParseErrorKind::Lex(e.kind),
            span: e.span,
        }
    }
}

impl ParseError {
    /// The error's code (§14.3).
    pub fn code(&self) -> &'static str {
        match self.kind {
            ParseErrorKind::Lex(kind) => LexError {
                kind,
                span: self.span,
            }
            .code(),
            ParseErrorKind::UnexpectedToken { .. }
            | ParseErrorKind::NotNeedsParentheses
            | ParseErrorKind::BraceInHead
            | ParseErrorKind::AfterPattern
            | ParseErrorKind::AfterClause
            | ParseErrorKind::ArmEnded => "syntax.unexpected_token",
            ParseErrorKind::UnexpectedEnd { .. } => "syntax.unexpected_end",
            ParseErrorKind::Chained { .. } | ParseErrorKind::ChainedIs => "syntax.chained_operator",
            ParseErrorKind::TooDeep => "syntax.too_deep",
            ParseErrorKind::InvalidAssignment => "syntax.invalid_assignment",
            ParseErrorKind::NotAtTopLevel(_) => "syntax.not_at_top_level",
            ParseErrorKind::KeysWithoutType => "syntax.unexpected_token",
            ParseErrorKind::AnonymousEnum => "syntax.unexpected_token",
            ParseErrorKind::DigitFieldName => "syntax.unexpected_token",
            ParseErrorKind::PatternInterpolation => "syntax.pattern_interpolation",
        }
    }
}

impl fmt::Display for Expected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expected::Operand => f.write_str("an operand"),
            Expected::Name => f.write_str("a name"),
            Expected::Entry => f.write_str("a name or `...`"),
            Expected::Punct(p) => write!(f, "`{}`", p.as_str()),
            Expected::CommaOr(p) => write!(f, "`,` or `{}`", p.as_str()),
            Expected::Type => f.write_str("a type"),
            Expected::TypeArg => f.write_str("a type or a number"),
            Expected::Pattern => f.write_str("a pattern"),
            Expected::Literal => f.write_str("a number, a string, bytes, `true` or `false`"),
            Expected::SemiOr(p) => write!(f, "`;` or `{}`", p.as_str()),
            Expected::SemiOrEnd => f.write_str("`;` or the end of the script"),
            Expected::Else => f.write_str("`if` or `{`"),
            Expected::In => f.write_str("`in`"),
            Expected::By => f.write_str("`by`"),
            Expected::Key => f.write_str("`key`"),
            Expected::InterpClose => f.write_str("`}` to close the interpolation"),
            Expected::StrClose => f.write_str("`\"` to close the string"),
            Expected::End => f.write_str("the end of the script"),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            ParseErrorKind::Lex(kind) => LexError {
                kind,
                span: self.span,
            }
            .fmt(f),
            ParseErrorKind::UnexpectedToken { expected } => write!(f, "expected {expected}"),
            ParseErrorKind::UnexpectedEnd { expected } => {
                write!(f, "expected {expected}, but the script ends")
            }
            ParseErrorKind::NotNeedsParentheses => {
                f.write_str("`not` binds more loosely than the operator before it; write `(not …)`")
            }
            ParseErrorKind::Chained { first, .. } if first.prec() == Prec::Range => {
                f.write_str("a range has two ends, so ranges do not chain")
            }
            ParseErrorKind::Chained { first, then } => write!(
                f,
                "`{}` and `{}` do not chain; join the two with `and`, or add parentheses",
                first.as_str(),
                then.as_str()
            ),
            ParseErrorKind::ChainedIs => f.write_str(
                "`is` and the comparisons do not chain; join the two with `and`, or add parentheses",
            ),
            ParseErrorKind::AfterPattern => f.write_str(
                "a pattern ends before an operator that binds more tightly than `is`; \
                 to apply it to the `is`, write `(x is p)`",
            ),
            ParseErrorKind::AfterClause => f.write_str(
                "an operator binds more tightly than a clause, so it cannot follow one; \
                 to apply it to the clause's result, write the clause in parentheses",
            ),
            ParseErrorKind::ArmEnded => f.write_str(
                "an arm whose body ends in a block ends at its `}`; \
                 to go on, write the body in parentheses",
            ),
            ParseErrorKind::TooDeep => {
                write!(f, "this is nested more than {MAX_DEPTH} deep")
            }
            ParseErrorKind::InvalidAssignment => {
                f.write_str("only a name or a path can be assigned to")
            }
            ParseErrorKind::AnonymousEnum => f.write_str(
                "an enum is declared as a type, as in `type t = enum { a, b }`, \
                 and named where it is used",
            ),
            ParseErrorKind::DigitFieldName => f.write_str(
                "a field named by digits is a positional one: write `v(T)`, \
                 not `` v { `0`: T } ``",
            ),
            ParseErrorKind::KeysWithoutType => f.write_str(
                "keys follow a type; write `_` for one inferred from the value, \
                 as in `let r: _ key { k } = …`",
            ),
            ParseErrorKind::NotAtTopLevel(word) => write!(
                f,
                "a `{word}` statement goes only at the top level of a script, \
                 not in a block or a body"
            ),
            ParseErrorKind::PatternInterpolation => f.write_str(
                "a string in a pattern cannot interpolate, since its value must be known",
            ),
            ParseErrorKind::BraceInHead => f.write_str(
                "in the head of `if`, `while`, `match` or `for`, a `{` opens the body; \
                 to use braces there, write them in parentheses",
            ),
        }
    }
}

impl std::error::Error for ParseError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_has_its_code_and_message() {
        let cases = [
            (
                ParseErrorKind::Lex(LexErrorKind::UnexpectedCharacter('%')),
                "syntax.unexpected_character",
                "unexpected character `%`",
            ),
            (
                ParseErrorKind::UnexpectedToken {
                    expected: Expected::Operand,
                },
                "syntax.unexpected_token",
                "expected an operand",
            ),
            (
                ParseErrorKind::UnexpectedToken {
                    expected: Expected::Punct(Punct::RParen),
                },
                "syntax.unexpected_token",
                "expected `)`",
            ),
            (
                ParseErrorKind::UnexpectedToken {
                    expected: Expected::CommaOr(Punct::RParen),
                },
                "syntax.unexpected_token",
                "expected `,` or `)`",
            ),
            // The lexer reports a string left open, so no script gives
            // this, but the parser still says what it expects.
            (
                ParseErrorKind::UnexpectedEnd {
                    expected: Expected::StrClose,
                },
                "syntax.unexpected_end",
                "expected `\"` to close the string, but the script ends",
            ),
            (
                ParseErrorKind::UnexpectedEnd {
                    expected: Expected::Name,
                },
                "syntax.unexpected_end",
                "expected a name, but the script ends",
            ),
            (
                ParseErrorKind::UnexpectedToken {
                    expected: Expected::End,
                },
                "syntax.unexpected_token",
                "expected the end of the script",
            ),
            (
                ParseErrorKind::NotNeedsParentheses,
                "syntax.unexpected_token",
                "`not` binds more loosely than the operator before it; write `(not …)`",
            ),
            (
                ParseErrorKind::Chained {
                    first: BinaryOp::Lt,
                    then: BinaryOp::Le,
                },
                "syntax.chained_operator",
                "`<` and `<=` do not chain; join the two with `and`, or add parentheses",
            ),
            (
                ParseErrorKind::Chained {
                    first: BinaryOp::Range,
                    then: BinaryOp::RangeExclusive,
                },
                "syntax.chained_operator",
                "a range has two ends, so ranges do not chain",
            ),
            (
                ParseErrorKind::ChainedIs,
                "syntax.chained_operator",
                "`is` and the comparisons do not chain; join the two with `and`, or add parentheses",
            ),
            (
                ParseErrorKind::AfterPattern,
                "syntax.unexpected_token",
                "a pattern ends before an operator that binds more tightly than `is`; \
                 to apply it to the `is`, write `(x is p)`",
            ),
            (
                ParseErrorKind::AfterClause,
                "syntax.unexpected_token",
                "an operator binds more tightly than a clause, so it cannot follow one; \
                 to apply it to the clause's result, write the clause in parentheses",
            ),
            (
                ParseErrorKind::ArmEnded,
                "syntax.unexpected_token",
                "an arm whose body ends in a block ends at its `}`; \
                 to go on, write the body in parentheses",
            ),
            (
                ParseErrorKind::TooDeep,
                "syntax.too_deep",
                "this is nested more than 256 deep",
            ),
            (
                ParseErrorKind::PatternInterpolation,
                "syntax.pattern_interpolation",
                "a string in a pattern cannot interpolate, since its value must be known",
            ),
            (
                ParseErrorKind::BraceInHead,
                "syntax.unexpected_token",
                "in the head of `if`, `while`, `match` or `for`, a `{` opens the body; \
                 to use braces there, write them in parentheses",
            ),
            (
                ParseErrorKind::UnexpectedToken {
                    expected: Expected::Else,
                },
                "syntax.unexpected_token",
                "expected `if` or `{`",
            ),
        ];
        for (kind, code, message) in cases {
            let error = ParseError {
                kind,
                span: Span::new(0, 1),
            };
            assert_eq!(error.code(), code);
            assert_eq!(error.to_string(), message);
        }
    }
}
