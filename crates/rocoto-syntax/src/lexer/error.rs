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
//!                                 alone after one
//!   syntax.invalid_name           a quoted name with a character it can't
//!                                 hold, or empty, or edged with a space
//!   syntax.name_too_long          a name past 255 bytes
//!   syntax.unterminated_name      a quoted name with no closing backtick
//!                                 on its line
//!   syntax.invalid_number         `1__0`, `0b12`, `1e`, `5u8`
//!   syntax.invalid_escape         `"\q"`, `"\u{D800}"`, `b"\x7"`, `` `\n` ``
//!   syntax.not_ascii              `b"é"`: bytes are ASCII
//!   syntax.bidi_control           a bidi control in a comment or a string,
//!                                 not written as an escape ([`super::bidi`])
//!   syntax.unterminated_string    a `"` that nothing closes
//!   syntax.unterminated_interpolation
//!                                 a `#{` that nothing closes
//!   syntax.too_deep               interpolations nested past the limit
//!   syntax.too_long               a script longer than spans can describe
//! ```
//!
//! A string or interpolation left open is found only at the end of the
//! script, so its error has an empty span there, and names where the
//! string was opened ([`LexErrorKind::Unterminated`]). A raw string left
//! open is one token that runs to the end, so its error covers it, from
//! its opening. Either way it is the last item: only the innermost thing
//! left open is reported.
//!
//! A quoted name is one token, so an error in it covers it whole, and
//! names the first character or escape that is wrong. One with no closing
//! backtick ends at its line break, since a name is one line.

use std::fmt;

use rocoto_ir::Span;

use super::{EscapeError, MAX_INTERPOLATION_DEPTH, NameError, NumberError};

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
    /// `'` or `$` with no name after it, or `_` alone after one, since
    /// `_` is not a name.
    ExpectedName {
        /// The prefix.
        after: &'static str,
    },
    /// A quoted name that is not a valid name.
    InvalidName(NameError),
    /// A name longer than [`rocoto_ir::MAX_NAME_LEN`].
    NameTooLong {
        /// Its length, in bytes, once read.
        len: usize,
        /// The longest allowed.
        max: usize,
    },
    /// A quoted name with no closing backtick on its line.
    UnterminatedName,
    /// A malformed number.
    Number(NumberError),
    /// A malformed escape in a string, bytes or a quoted name.
    InvalidEscape(EscapeError),
    /// A character in bytes that isn't ASCII.
    NotAscii(char),
    /// A bidi control in a comment or a string ([`super::bidi`]). In a
    /// string the error covers the control; a comment or a raw string is
    /// one piece, so it covers that.
    BidiControl(char),
    /// A string or interpolation that nothing closes.
    Unterminated {
        /// Where it was opened: its quote, with any prefix, or its `#{`.
        opened: Span,
        /// Which it is.
        what: Unclosed,
    },
    /// An interpolation nested inside more than
    /// [`MAX_INTERPOLATION_DEPTH`] others.
    TooDeep,
    /// A script longer than [`rocoto_ir::MAX_SOURCE_LEN`].
    TooLong {
        /// Its length, in bytes.
        len: usize,
        /// The longest allowed.
        max: usize,
    },
}

/// What was left open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unclosed {
    /// A string or bytes, opened by `"`, or a raw one by `r#"`.
    String,
    /// An interpolation, opened by `#{`.
    Interpolation,
}

impl LexError {
    /// The error's code (§14.3).
    pub fn code(&self) -> &'static str {
        match self.kind {
            LexErrorKind::UnexpectedCharacter(_) => "syntax.unexpected_character",
            LexErrorKind::ExpectedName { .. } => "syntax.expected_name",
            LexErrorKind::InvalidName(_) => "syntax.invalid_name",
            LexErrorKind::NameTooLong { .. } => "syntax.name_too_long",
            LexErrorKind::UnterminatedName => "syntax.unterminated_name",
            LexErrorKind::Number(_) => "syntax.invalid_number",
            LexErrorKind::InvalidEscape(_) => "syntax.invalid_escape",
            LexErrorKind::NotAscii(_) => "syntax.not_ascii",
            LexErrorKind::BidiControl(_) => "syntax.bidi_control",
            LexErrorKind::Unterminated { what, .. } => match what {
                Unclosed::String => "syntax.unterminated_string",
                Unclosed::Interpolation => "syntax.unterminated_interpolation",
            },
            LexErrorKind::TooDeep => "syntax.too_deep",
            LexErrorKind::TooLong { .. } => "syntax.too_long",
        }
    }
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            LexErrorKind::UnexpectedCharacter(c) if c.is_alphanumeric() => write!(
                f,
                "unexpected character `{c}`: a bare name is ASCII, and one with other letters is quoted, as in `` `attaché` ``"
            ),
            LexErrorKind::UnexpectedCharacter(c) => {
                write!(f, "unexpected character `{}`", c.escape_debug())
            }
            LexErrorKind::ExpectedName { after: "'" } => f.write_str(
                "expected a label's name after `'`; strings are written in double quotes",
            ),
            LexErrorKind::ExpectedName { after } => write!(f, "expected a name after `{after}`"),
            LexErrorKind::InvalidName(e) => e.fmt(f),
            LexErrorKind::NameTooLong { len, max } => {
                write!(f, "the name is {len} bytes long, past the limit of {max}")
            }
            LexErrorKind::UnterminatedName => f.write_str(
                "the quoted name is never closed by a backtick on its line; a name is one line",
            ),
            LexErrorKind::Number(e) => e.fmt(f),
            LexErrorKind::InvalidEscape(e) => e.fmt(f),
            LexErrorKind::NotAscii(c) => write!(
                f,
                "`{}` is not ASCII, and bytes can hold only ASCII; write other bytes as `\\x` escapes, in `b\"…\"`, since raw bytes have none",
                c.escape_debug()
            ),
            LexErrorKind::BidiControl(c) => write!(
                f,
                "U+{:04X} is a bidi control, which can make code display other than it runs; a string can hold it as the escape `{}`",
                u32::from(c),
                c.escape_unicode()
            ),
            LexErrorKind::Unterminated { opened, what } => match what {
                Unclosed::String => write!(f, "the string opened at {opened} is never closed"),
                Unclosed::Interpolation => {
                    write!(f, "the `#{{` at {opened} is never closed by a `}}`")
                }
            },
            LexErrorKind::TooDeep => write!(
                f,
                "interpolations are nested more than {MAX_INTERPOLATION_DEPTH} deep"
            ),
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
                LexErrorKind::InvalidEscape(EscapeError::Byte),
                "syntax.invalid_escape",
                "a `\\x` escape is two hex digits, as in `\\x7f`",
            ),
            (
                LexErrorKind::NotAscii('é'),
                "syntax.not_ascii",
                "`é` is not ASCII, and bytes can hold only ASCII; write other bytes as `\\x` escapes, in `b\"…\"`, since raw bytes have none",
            ),
            (
                LexErrorKind::Unterminated {
                    opened: Span::new(3, 4),
                    what: Unclosed::String,
                },
                "syntax.unterminated_string",
                "the string opened at 3..4 is never closed",
            ),
            (
                LexErrorKind::Unterminated {
                    opened: Span::new(3, 5),
                    what: Unclosed::Interpolation,
                },
                "syntax.unterminated_interpolation",
                "the `#{` at 3..5 is never closed by a `}`",
            ),
            (
                LexErrorKind::TooDeep,
                "syntax.too_deep",
                "interpolations are nested more than 16 deep",
            ),
            (
                LexErrorKind::TooLong { len: 9, max: 8 },
                "syntax.too_long",
                "the script is 9 bytes long, past the limit of 8",
            ),
            (
                LexErrorKind::UnexpectedCharacter('é'),
                "syntax.unexpected_character",
                "unexpected character `é`: a bare name is ASCII, and one with other letters is quoted, as in `` `attaché` ``",
            ),
            (
                LexErrorKind::InvalidName(NameError::Refused('\u{200B}')),
                "syntax.invalid_name",
                "a name can't hold `\\u{200b}` (U+200B): it can't be seen, or looks like another character",
            ),
            (
                LexErrorKind::InvalidName(NameError::Empty),
                "syntax.invalid_name",
                "a name can't be empty",
            ),
            (
                LexErrorKind::InvalidName(NameError::EdgeSpace),
                "syntax.invalid_name",
                "a name can't start or end with a space",
            ),
            (
                LexErrorKind::NameTooLong { len: 256, max: 255 },
                "syntax.name_too_long",
                "the name is 256 bytes long, past the limit of 255",
            ),
            (
                LexErrorKind::BidiControl('\u{202E}'),
                "syntax.bidi_control",
                "U+202E is a bidi control, which can make code display other than it runs; a string can hold it as the escape `\\u{202e}`",
            ),
            (
                LexErrorKind::UnterminatedName,
                "syntax.unterminated_name",
                "the quoted name is never closed by a backtick on its line; a name is one line",
            ),
        ];
        for (kind, code, message) in cases {
            assert_eq!(error(kind).code(), code);
            assert_eq!(error(kind).to_string(), message);
        }
    }
}
