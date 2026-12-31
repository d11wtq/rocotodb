// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Inside a string's quotes: text, escapes and interpolations (§2,
//! "Literals").
//!
//! A string can hold code, `"total: #{sum(xs, x)}"`, and that code can
//! hold strings, so a string is not one token. The lexer gives it in
//! pieces, and the code inside `#{…}` as ordinary tokens:
//!
//! ```text
//!   "total: #{n + 1}\n"
//!
//!   StrOpen      "
//!   StrText      total:␣         the source's text, exactly
//!   InterpOpen   #{
//!     Ident n, Punct(Plus), Int  ordinary tokens, lexed as code
//!   InterpClose  }
//!   Escape('\n') \n              the character it stands for
//!   StrClose     "
//! ```
//!
//! A string's value is its text runs and its escapes' characters, in
//! order, so the parser builds it without reading an escape again. A
//! text run never holds a `\`, and every escape was checked here.
//!
//! The lexer keeps a stack of where it is, in a string or in an
//! interpolation, which [`super::Lexer`] drives. This file reads the
//! pieces inside the quotes. Bytes, `b"…"`, are read the same way, with
//! three differences: their text must be ASCII, `\x7f` gives a byte, and
//! there is no interpolation, so `#{` is text and `\#` and `\u` are not
//! escapes.
//!
//! | Escape | Gives | In |
//! |---|---|---|
//! | `\n` `\r` `\t` `\0` | newline, carriage return, tab, zero | both |
//! | `\\` `\"` | `\`, `"` | both |
//! | `\#` | `#`, so `"\#{x}"` is the text `#{x}` | strings |
//! | `\u{1F600}` | that character: 1 to 6 hex digits, not a surrogate | strings |
//! | `\x7f` | that byte: two hex digits | bytes |

use std::fmt;

use super::{LexErrorKind, Scanned, TokenKind, bidi};

/// What is wrong with an escape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeError {
    /// A backslash and a character that is not an escape.
    Unknown(char),
    /// A backslash at the end of the script.
    Nothing,
    /// A `\u` not of the form `\u{…}`, with 1 to 6 hex digits naming a
    /// character.
    Unicode,
    /// A `\x` without two hex digits.
    Byte,
}

impl fmt::Display for EscapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // A character that would print as an escape of its own, such
            // as U+202E as `\u{202e}`, is named by its code point, so
            // the message never shows what looks like a valid escape.
            EscapeError::Unknown(c) if !c.is_ascii_graphic() && c.escape_debug().len() > 1 => {
                write!(
                    f,
                    "a backslash before U+{:04X} is not an escape; a backslash is written `\\\\`",
                    u32::from(*c)
                )
            }
            EscapeError::Unknown(c) => {
                write!(f, "`\\{c}` is not an escape; a backslash is written `\\\\`")
            }
            EscapeError::Nothing => f.write_str("a backslash at the end of the script"),
            EscapeError::Unicode => {
                f.write_str("a `\\u` escape is `\\u{…}`, with 1 to 6 hex digits naming a character")
            }
            EscapeError::Byte => f.write_str("a `\\x` escape is two hex digits, as in `\\x7f`"),
        }
    }
}

/// The piece at `pos`, inside the quotes of a string, or of bytes if
/// `bytes`. `pos` is before the end of `source`.
pub(super) fn piece(source: &str, pos: usize, bytes: bool) -> Scanned {
    match &source.as_bytes()[pos..] {
        [b'"', ..] => (Ok(TokenKind::StrClose), pos + 1),
        [b'\\', ..] => escape(source, pos, bytes),
        [b'#', b'{', ..] if !bytes => (Ok(TokenKind::InterpOpen), pos + 2),
        [b, ..] if bytes && !b.is_ascii() => {
            let c = source[pos..].chars().next().expect("pos < len");
            (Err(LexErrorKind::NotAscii(c)), pos + c.len_utf8())
        }
        _ if bidi::starts_at(source.as_bytes(), pos) => {
            let c = source[pos..].chars().next().expect("pos < len");
            (Err(LexErrorKind::BidiControl(c)), pos + c.len_utf8())
        }
        _ => (
            Ok(TokenKind::StrText),
            text_end(source.as_bytes(), pos, bytes),
        ),
    }
}

/// The end of the text run from `pos`: the next `"`, `\` or, in a
/// string, `#{` or bidi control; in bytes, the next character that isn't
/// ASCII. Each stops at an ASCII byte or before a character's first
/// byte, so on a character boundary.
fn text_end(b: &[u8], pos: usize, bytes: bool) -> usize {
    let mut at = pos;
    while let Some(&c) = b.get(at) {
        let stop = match c {
            b'"' | b'\\' => true,
            b'#' => !bytes && b.get(at + 1) == Some(&b'{'),
            c if bytes => !c.is_ascii(),
            _ => bidi::starts_at(b, at),
        };
        if stop {
            break;
        }
        at += 1;
    }
    at
}

/// The escape whose backslash is at `pos`.
fn escape(source: &str, pos: usize, bytes: bool) -> Scanned {
    let Some(c) = source[pos + 1..].chars().next() else {
        return (
            Err(LexErrorKind::InvalidEscape(EscapeError::Nothing)),
            pos + 1,
        );
    };
    if bidi::is_control(c) {
        // The error covers only the backslash, and the control is left
        // for the next piece, which reports it with its own span.
        let error = LexErrorKind::InvalidEscape(EscapeError::Unknown(c));
        return (Err(error), pos + 1);
    }
    let end = pos + 1 + c.len_utf8();
    let simple = match c {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        '0' => '\0',
        '\\' | '"' => c,
        '#' if !bytes => '#',
        'u' if !bytes => return unicode(source, pos),
        'x' if bytes => return byte(source, pos),
        _ => {
            return (
                Err(LexErrorKind::InvalidEscape(EscapeError::Unknown(c))),
                end,
            );
        }
    };
    let kind = match bytes {
        // Every simple escape is ASCII, so it is also a byte.
        true => TokenKind::ByteEscape(simple as u8),
        false => TokenKind::Escape(simple),
    };
    (Ok(kind), end)
}

/// `\u{…}`, whose backslash is at `pos`.
fn unicode(source: &str, pos: usize) -> Scanned {
    let b = source.as_bytes();
    let fail = |end| (Err(LexErrorKind::InvalidEscape(EscapeError::Unicode)), end);
    let open = pos + 2;
    if b.get(open) != Some(&b'{') {
        return fail(open);
    }
    let digits = open + 1;
    let len = b[digits..]
        .iter()
        .take_while(|c| c.is_ascii_hexdigit())
        .count();
    let close = digits + len;
    if b.get(close) != Some(&b'}') {
        return fail(close);
    }
    let end = close + 1;
    if !(1..=6).contains(&len) {
        return fail(end);
    }
    // At most six hex digits, so it fits in a u32. `from_u32` refuses
    // surrogates and anything past U+10FFFF.
    let value = u32::from_str_radix(&source[digits..close], 16).expect("1 to 6 hex digits");
    match char::from_u32(value) {
        Some(c) => (Ok(TokenKind::Escape(c)), end),
        None => fail(end),
    }
}

/// `\x7f`, whose backslash is at `pos`.
fn byte(source: &str, pos: usize) -> Scanned {
    let digits = pos + 2;
    match source.get(digits..digits + 2) {
        Some(hex) if hex.bytes().all(|c| c.is_ascii_hexdigit()) => {
            let value = u8::from_str_radix(hex, 16).expect("two hex digits");
            (Ok(TokenKind::ByteEscape(value)), digits + 2)
        }
        _ => (Err(LexErrorKind::InvalidEscape(EscapeError::Byte)), digits),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bidi_control_is_its_own_piece() {
        // Text stops before one, so this piece must take it, or the
        // lexer would make empty text forever.
        let error = Err(LexErrorKind::BidiControl('\u{202E}'));
        assert_eq!(piece("\u{202E}x\"", 0, false), (error, 3));
        assert_eq!(piece("x\u{202E}", 0, false), (Ok(TokenKind::StrText), 1));
    }

    #[test]
    fn a_backslash_leaves_a_bidi_control_to_be_reported() {
        let escape = Err(LexErrorKind::InvalidEscape(EscapeError::Unknown(
            '\u{202E}',
        )));
        assert_eq!(piece("\\\u{202E}", 0, false), (escape, 1));
        assert_eq!(piece("\\\u{202E}", 0, true), (escape, 1));
    }

    fn string(source: &str) -> Scanned {
        piece(source, 0, false)
    }

    fn bytes(source: &str) -> Scanned {
        piece(source, 0, true)
    }

    fn bad(e: EscapeError, end: usize) -> Scanned {
        (Err(LexErrorKind::InvalidEscape(e)), end)
    }

    #[test]
    fn text_runs_to_a_quote_a_backslash_or_an_interpolation() {
        assert_eq!(string("ab # c\"x"), (Ok(TokenKind::StrText), 6));
        assert_eq!(string("ab\\n"), (Ok(TokenKind::StrText), 2));
        assert_eq!(string("ab#{x}"), (Ok(TokenKind::StrText), 2));
        assert_eq!(string("née\n"), (Ok(TokenKind::StrText), 5));
        assert_eq!(string("#{x}"), (Ok(TokenKind::InterpOpen), 2));
        assert_eq!(string("\""), (Ok(TokenKind::StrClose), 1));
    }

    #[test]
    fn bytes_have_no_interpolation_and_only_ascii() {
        assert_eq!(bytes("a#{x}\""), (Ok(TokenKind::StrText), 5));
        assert_eq!(bytes("aé"), (Ok(TokenKind::StrText), 1));
        assert_eq!(bytes("é"), (Err(LexErrorKind::NotAscii('é')), 2));
    }

    #[test]
    fn the_simple_escapes() {
        for (text, c) in [
            ("\\n", '\n'),
            ("\\r", '\r'),
            ("\\t", '\t'),
            ("\\0", '\0'),
            ("\\\\", '\\'),
            ("\\\"", '"'),
            ("\\#", '#'),
        ] {
            assert_eq!(string(text), (Ok(TokenKind::Escape(c)), 2), "{text}");
        }
        assert_eq!(bytes("\\n"), (Ok(TokenKind::ByteEscape(b'\n')), 2));
        assert_eq!(bytes("\\#"), bad(EscapeError::Unknown('#'), 2));
        assert_eq!(string("\\q"), bad(EscapeError::Unknown('q'), 2));
        assert_eq!(string("\\é"), bad(EscapeError::Unknown('é'), 3));
        assert_eq!(string("\\"), bad(EscapeError::Nothing, 1));
    }

    #[test]
    fn a_unicode_escape_names_a_character() {
        let ok = |c, end| (Ok(TokenKind::Escape(c)), end);
        assert_eq!(string("\\u{1F600}"), ok('😀', 9));
        assert_eq!(string("\\u{41}"), ok('A', 6));
        assert_eq!(string("\\u{10FFFF}"), ok('\u{10FFFF}', 10));
        let e = EscapeError::Unicode;
        assert_eq!(string("\\u41"), bad(e, 2));
        assert_eq!(string("\\u{}"), bad(e, 4));
        assert_eq!(string("\\u{1234567}"), bad(e, 11));
        assert_eq!(string("\\u{41"), bad(e, 5));
        assert_eq!(string("\\u{D800}"), bad(e, 8));
        assert_eq!(string("\\u{110000}"), bad(e, 10));
        assert_eq!(bytes("\\u{41}"), bad(EscapeError::Unknown('u'), 2));
    }

    #[test]
    fn a_byte_escape_is_two_hex_digits() {
        assert_eq!(bytes("\\x7f"), (Ok(TokenKind::ByteEscape(0x7f)), 4));
        assert_eq!(bytes("\\xFF"), (Ok(TokenKind::ByteEscape(0xff)), 4));
        assert_eq!(bytes("\\x7"), bad(EscapeError::Byte, 2));
        assert_eq!(bytes("\\x7g"), bad(EscapeError::Byte, 2));
        assert_eq!(bytes("\\xé"), bad(EscapeError::Byte, 2));
        assert_eq!(string("\\x7f"), bad(EscapeError::Unknown('x'), 2));
    }

    #[test]
    fn each_escape_error_says_what_is_wrong() {
        assert_eq!(
            EscapeError::Unknown('q').to_string(),
            "`\\q` is not an escape; a backslash is written `\\\\`"
        );
        assert_eq!(
            EscapeError::Unknown('\'').to_string(),
            "`\\'` is not an escape; a backslash is written `\\\\`"
        );
        // An invisible character is named, never shown as an escape.
        assert_eq!(
            EscapeError::Unknown('\u{202E}').to_string(),
            "a backslash before U+202E is not an escape; a backslash is written `\\\\`"
        );
        for e in [
            EscapeError::Nothing,
            EscapeError::Unicode,
            EscapeError::Byte,
        ] {
            assert!(!e.to_string().is_empty());
        }
    }
}
