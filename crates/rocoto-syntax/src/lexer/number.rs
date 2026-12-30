// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Number literals (§2, "Literals").
//!
//! The lexer checks a number's form and says which of three kinds it is.
//! It does not work out the value: a literal takes the type it is
//! expected to have, so `300` is fine as an `i32` and an error as a `u8`,
//! and only the checker knows which is expected.
//!
//! ```text
//!   42  1_000  0xff  0o17  0b1010      Int, in base 10, 16, 8 or 2
//!   12.50  0.5                         Decimal: a point, no exponent; exact
//!   2.5e-3  1e6  1E+6                  Float: an exponent
//! ```
//!
//! The rules, and what each refuses:
//!
//! - An underscore sits between two digits: `1_000`, never `_1`, `1_`,
//!   `1__0` or `0x_ff`.
//! - There is a digit on each side of a point. `1.` and `.5` are not
//!   numbers, and `1..2` is `1`, `..`, `2`: a point is part of a number
//!   only when a digit follows it.
//! - An exponent has digits: `1e` and `1e+` are errors.
//! - Nothing follows directly: `5u8` is an error, as Rocoto has no
//!   suffixes (write `u8::from(5)`), and so are `0b12` and `0xfg`.
//!
//! A `-` before a number is not part of it here; see the lexer's
//! [module docs](super).
//!
//! After an error the lexer skips the rest of the word, so `5u8` is one
//! error and not two.

use std::fmt;

use super::ident::{end_of_word, is_continue};
use super::{LexErrorKind, Scanned, TokenKind};

/// The base an integer literal is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Radix {
    /// `0b1010`
    Binary,
    /// `0o17`
    Octal,
    /// `42`
    Decimal,
    /// `0xff`
    Hex,
}

impl Radix {
    /// The base, as a number.
    pub fn base(self) -> u32 {
        match self {
            Radix::Binary => 2,
            Radix::Octal => 8,
            Radix::Decimal => 10,
            Radix::Hex => 16,
        }
    }
}

/// What is wrong with a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberError {
    /// An underscore not between two digits.
    MisplacedUnderscore,
    /// A base prefix, such as `0x`, with no digits after it.
    MissingDigits,
    /// A digit too big for the base, such as the `2` in `0b12`.
    BadDigit {
        /// The digit.
        digit: char,
        /// The base.
        radix: Radix,
    },
    /// An `e` with no digits after it.
    MissingExponent,
    /// Letters or digits directly after the number, such as `u8` in `5u8`.
    Suffix,
}

impl fmt::Display for NumberError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NumberError::MisplacedUnderscore => {
                f.write_str("an underscore in a number must sit between two digits")
            }
            NumberError::MissingDigits => f.write_str("a number needs digits after its base"),
            NumberError::BadDigit { digit, radix } => {
                write!(f, "`{digit}` is not a digit in base {}", radix.base())
            }
            NumberError::MissingExponent => f.write_str("an exponent needs digits"),
            NumberError::Suffix => f.write_str(
                "a number can't be followed directly by letters or digits; \
                 for a type, write it as `u8::from(5)`",
            ),
        }
    }
}

/// A number starting at `start`, whose first byte is a digit.
pub(super) fn scan(source: &str, start: usize) -> Scanned {
    match kind_and_end(source.as_bytes(), start) {
        Ok((kind, end)) => match source.as_bytes().get(end) {
            Some(&b) if is_continue(b) => fail(source, NumberError::Suffix, end),
            _ => (Ok(kind), end),
        },
        Err((error, end)) => fail(source, error, end),
    }
}

/// The error, with the rest of the word skipped.
fn fail(source: &str, error: NumberError, end: usize) -> Scanned {
    let end = end_of_word(source, end);
    (Err(LexErrorKind::Number(error)), end)
}

type Found = Result<(TokenKind, usize), (NumberError, usize)>;

/// The number's kind and end, before checking what follows it.
fn kind_and_end(b: &[u8], start: usize) -> Found {
    let radix = match b.get(start..start + 2) {
        Some(b"0x") => Some(Radix::Hex),
        Some(b"0o") => Some(Radix::Octal),
        Some(b"0b") => Some(Radix::Binary),
        _ => None,
    };
    if let Some(radix) = radix {
        let end = digits(b, start + 2, radix)?;
        return Ok((TokenKind::Int(radix), end));
    }
    let mut end = digits(b, start, Radix::Decimal)?;
    let mut kind = TokenKind::Int(Radix::Decimal);
    if b.get(end) == Some(&b'.') && b.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end = digits(b, end + 1, Radix::Decimal)?;
        kind = TokenKind::Decimal;
    }
    if let Some(b'e' | b'E') = b.get(end) {
        let mut at = end + 1;
        if let Some(b'+' | b'-') = b.get(at) {
            at += 1;
        } else if b
            .get(at)
            .is_some_and(|&c| is_continue(c) && !c.is_ascii_digit())
        {
            // `5else`, `5em`: letters, so a suffix, not an exponent.
            return Ok((kind, end));
        }
        if !b.get(at).is_some_and(u8::is_ascii_digit) {
            return Err((NumberError::MissingExponent, at));
        }
        end = digits(b, at, Radix::Decimal)?;
        kind = TokenKind::Float;
    }
    Ok((kind, end))
}

/// The end of a run of `radix` digits and underscores from `from`, if
/// it is well formed.
fn digits(b: &[u8], from: usize, radix: Radix) -> Result<usize, (NumberError, usize)> {
    let in_run = |c: u8| match radix {
        Radix::Hex => c.is_ascii_hexdigit() || c == b'_',
        _ => c.is_ascii_digit() || c == b'_',
    };
    let run = &b[from..];
    let len = run.iter().take_while(|&&c| in_run(c)).count();
    let (run, end) = (&run[..len], from + len);
    if run.is_empty() {
        return Err((NumberError::MissingDigits, end));
    }
    if let Some(&c) = run.iter().find(|&&c| c != b'_' && !digit_in(c, radix)) {
        let digit = char::from(c);
        return Err((NumberError::BadDigit { digit, radix }, end));
    }
    if run.starts_with(b"_") || run.ends_with(b"_") || run.windows(2).any(|w| w == b"__") {
        return Err((NumberError::MisplacedUnderscore, end));
    }
    Ok(end)
}

/// Whether `c`, a decimal or hex digit, is a digit in `radix`.
fn digit_in(c: u8, radix: Radix) -> bool {
    char::from(c).is_digit(radix.base())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lexed(source: &str) -> Scanned {
        scan(source, 0)
    }

    fn error(e: NumberError, end: usize) -> Scanned {
        (Err(LexErrorKind::Number(e)), end)
    }

    #[test]
    fn integers_in_each_base() {
        assert_eq!(lexed("42"), (Ok(TokenKind::Int(Radix::Decimal)), 2));
        assert_eq!(lexed("1_000_000"), (Ok(TokenKind::Int(Radix::Decimal)), 9));
        assert_eq!(lexed("0xFf_0a"), (Ok(TokenKind::Int(Radix::Hex)), 7));
        assert_eq!(lexed("0o17"), (Ok(TokenKind::Int(Radix::Octal)), 4));
        assert_eq!(lexed("0b1010"), (Ok(TokenKind::Int(Radix::Binary)), 6));
    }

    #[test]
    fn a_point_makes_a_decimal_and_an_exponent_a_float() {
        assert_eq!(lexed("12.50"), (Ok(TokenKind::Decimal), 5));
        assert_eq!(lexed("2.5e-3"), (Ok(TokenKind::Float), 6));
        assert_eq!(lexed("1e6"), (Ok(TokenKind::Float), 3));
        assert_eq!(lexed("1E+6"), (Ok(TokenKind::Float), 4));
        assert_eq!(lexed("1_0.0_1e1_0"), (Ok(TokenKind::Float), 11));
    }

    #[test]
    fn a_point_needs_a_digit_after_it() {
        // §3.7: `1..2` is a range; `1.f()` a method call.
        assert_eq!(lexed("1..2"), (Ok(TokenKind::Int(Radix::Decimal)), 1));
        assert_eq!(lexed("1.f"), (Ok(TokenKind::Int(Radix::Decimal)), 1));
        assert_eq!(lexed("1."), (Ok(TokenKind::Int(Radix::Decimal)), 1));
    }

    #[test]
    fn an_underscore_sits_between_digits() {
        let e = NumberError::MisplacedUnderscore;
        assert_eq!(lexed("1_"), error(e, 2));
        assert_eq!(lexed("1__0"), error(e, 4));
        assert_eq!(lexed("0x_ff"), error(e, 5));
        assert_eq!(lexed("1.0_"), error(e, 4));
        assert_eq!(lexed("1e_5"), error(NumberError::Suffix, 4));
    }

    #[test]
    fn digits_must_fit_the_base() {
        let bad = |digit, radix| NumberError::BadDigit { digit, radix };
        assert_eq!(lexed("0b102"), error(bad('2', Radix::Binary), 5));
        assert_eq!(lexed("0o8"), error(bad('8', Radix::Octal), 3));
        assert_eq!(lexed("0x"), error(NumberError::MissingDigits, 2));
        assert_eq!(lexed("0xg"), error(NumberError::MissingDigits, 3));
    }

    #[test]
    fn an_exponent_needs_digits() {
        assert_eq!(lexed("1e"), error(NumberError::MissingExponent, 2));
        assert_eq!(lexed("1e+"), error(NumberError::MissingExponent, 3));
        assert_eq!(lexed("1e-x"), error(NumberError::MissingExponent, 4));
    }

    #[test]
    fn nothing_follows_a_number_directly() {
        // §2: no suffixes such as Rust's `5u8`.
        assert_eq!(lexed("5u8 "), error(NumberError::Suffix, 3));
        assert_eq!(lexed("5else"), error(NumberError::Suffix, 5));
        assert_eq!(lexed("0xfg"), error(NumberError::Suffix, 4));
        assert_eq!(lexed("1.5x"), error(NumberError::Suffix, 4));
    }

    #[test]
    fn each_error_says_what_is_wrong() {
        let bad = NumberError::BadDigit {
            digit: '2',
            radix: Radix::Binary,
        };
        assert_eq!(bad.to_string(), "`2` is not a digit in base 2");
        for e in [
            NumberError::MisplacedUnderscore,
            NumberError::MissingDigits,
            NumberError::MissingExponent,
            NumberError::Suffix,
        ] {
            assert!(!e.to_string().is_empty());
        }
    }
}
