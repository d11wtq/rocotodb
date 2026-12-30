// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Lexical errors: text that is not a token.
//!
//! Each error has a span, covering the text it is about, and a code from
//! §14.3. The code is the contract: a client can match on it, while the
//! message may be reworded. The lexer's codes:
//!
//! ```text
//!   syntax.unexpected_character   a character that starts no token: `%`, `é`
//!   syntax.expected_name          `'` or `$` with no name after it, or `_`
//!                                 alone after `'`, `$` or `r#`
//!   syntax.invalid_number         `1__0`, `0b12`, `1e`, `5u8`
//!   syntax.too_long               a script longer than spans can describe
//! ```
//!
//! `r#` followed by neither a letter nor `_` is not a raw identifier at
//! all: it lexes as the name `r`, then whatever follows, so `r#1` is `r`
//! and an unexpected `#`. That leaves `r#"` free to begin a raw string.

use std::fmt;

use rocoto_ir::Span;

use super::NumberError;

/// Text that is not a token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LexError {
    /// What is wrong.
    pub kind: LexErrorKind,
    /// The text it is about.
    pub span: Span,
}

/// What is wrong with the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LexErrorKind {
    /// A character that starts no token.
    UnexpectedCharacter(char),
    /// `'` or `$` with no name after it, or `_` alone after `'`, `$` or
    /// `r#`, since `_` is not a name.
    ExpectedName {
        /// The prefix.
        after: &'static str,
    },
    /// A malformed number.
    Number(NumberError),
    /// A script longer than [`rocoto_ir::MAX_SOURCE_LEN`].
    TooLong {
        /// Its length, in bytes.
        len: usize,
        /// The longest allowed.
        max: usize,
    },
}

impl LexError {
    /// The error's code (§14.3).
    pub fn code(&self) -> &'static str {
        match self.kind {
            LexErrorKind::UnexpectedCharacter(_) => "syntax.unexpected_character",
            LexErrorKind::ExpectedName { .. } => "syntax.expected_name",
            LexErrorKind::Number(_) => "syntax.invalid_number",
            LexErrorKind::TooLong { .. } => "syntax.too_long",
        }
    }
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            LexErrorKind::UnexpectedCharacter(c) => {
                write!(f, "unexpected character `{}`", c.escape_debug())
            }
            LexErrorKind::ExpectedName { after: "'" } => f.write_str(
                "expected a label's name after `'`; strings are written in double quotes",
            ),
            LexErrorKind::ExpectedName { after } => write!(f, "expected a name after `{after}`"),
            LexErrorKind::Number(e) => e.fmt(f),
            LexErrorKind::TooLong { len, max } => {
                write!(f, "the script is {len} bytes long, past the limit of {max}")
            }
        }
    }
}

impl std::error::Error for LexError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(kind: LexErrorKind) -> LexError {
        LexError {
            kind,
            span: Span::new(0, 1),
        }
    }

    #[test]
    fn each_error_has_its_code_and_message() {
        let cases = [
            (
                LexErrorKind::UnexpectedCharacter('\u{7}'),
                "syntax.unexpected_character",
                "unexpected character `\\u{7}`",
            ),
            (
                LexErrorKind::ExpectedName { after: "'" },
                "syntax.expected_name",
                "expected a label's name after `'`; strings are written in double quotes",
            ),
            (
                LexErrorKind::ExpectedName { after: "$" },
                "syntax.expected_name",
                "expected a name after `$`",
            ),
            (
                LexErrorKind::Number(NumberError::MissingDigits),
                "syntax.invalid_number",
                "a number needs digits after its base",
            ),
            (
                LexErrorKind::TooLong { len: 9, max: 8 },
                "syntax.too_long",
                "the script is 9 bytes long, past the limit of 8",
            ),
        ];
        for (kind, code, message) in cases {
            assert_eq!(error(kind).code(), code);
            assert_eq!(error(kind).to_string(), message);
        }
    }
}
