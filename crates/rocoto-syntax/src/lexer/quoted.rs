// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Quoted names: any name that isn't a bare identifier, in backticks
//! (§2, "Quoted names").
//!
//! A quoted name is how a result gets the titles people read, so it may
//! hold almost any text: `` `Temp (°C)` ``, `` `m²` ``, `` `type` ``. It
//! is one token, and its name is the text between the backticks, with
//! its two escapes read and in Unicode's NFC:
//!
//! ```text
//!   `the \`best\` one`     the `best` one      \` is a backtick
//!   `C:\\temp`             C:\temp             \\ is a backslash
//!   `café`, as e + U+0301  café, as U+00E9     NFC: one name, however typed
//! ```
//!
//! Refused are the characters that would let two names look the same,
//! or text read other than it runs. Each is named by its Unicode general
//! category:
//!
//! ```text
//!   Cc          controls, line breaks included: a name is one line
//!   Cf          format characters, such as the bidi controls and
//!               U+200B ZERO WIDTH SPACE; but not U+200C and U+200D,
//!               the joiners, which some scripts and emoji need
//!   Zs Zl Zp    spaces other than U+0020, and line and paragraph
//!               separators: they look like a plain space
//!   Cn          code points Unicode has not assigned: their NFC
//!               could change once it does
//! ```
//!
//! A name may not be empty, start or end with a space, or be longer than
//! [`MAX_NAME_LEN`] bytes once read.
//!
//! The name runs to the closing backtick, and an error covers it all, so
//! the lexer goes on after it. One with no closing backtick on its line
//! is unterminated, and ends at the line break: the next line is lexed
//! as code, not swallowed into the name.

use std::borrow::Cow;
use std::fmt;

use rocoto_ir::MAX_NAME_LEN;
use unicode_normalization::{UnicodeNormalization, is_nfc};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

use super::{EscapeError, LexErrorKind, Scanned, TokenKind};

/// What is wrong with a quoted name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    /// Nothing between the backticks.
    Empty,
    /// A character a name cannot hold.
    Refused(char),
    /// A space at the start or the end.
    EdgeSpace,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NameError::Empty => f.write_str("a name can't be empty"),
            NameError::Refused(c) => write!(
                f,
                "a name can't hold `{}` (U+{:04X}): it can't be seen, or looks like another character",
                c.escape_debug(),
                u32::from(*c)
            ),
            NameError::EdgeSpace => f.write_str("a name can't start or end with a space"),
        }
    }
}

/// The quoted name whose opening backtick is at `start`.
pub(super) fn scan(source: &str, start: usize) -> Scanned {
    let from = start + 1;
    let mut chars = source[from..].char_indices().map(|(i, c)| (from + i, c));
    // The first thing wrong, reported once the name's end is found.
    let mut error = None;
    let end = loop {
        let Some((at, c)) = chars.next() else {
            return (Err(LexErrorKind::UnterminatedName), source.len());
        };
        match c {
            '`' => break at + 1,
            // The line break is left for the lexer, as whitespace.
            '\n' => return (Err(LexErrorKind::UnterminatedName), at),
            '\\' => match chars.next() {
                Some((_, '`' | '\\')) => {}
                Some((at, '\n')) => return (Err(LexErrorKind::UnterminatedName), at),
                Some((_, c)) => {
                    let e = LexErrorKind::InvalidEscape(EscapeError::Unknown(c));
                    error.get_or_insert(e);
                }
                None => return (Err(LexErrorKind::UnterminatedName), source.len()),
            },
            c if refused(c) => {
                error.get_or_insert(LexErrorKind::InvalidName(NameError::Refused(c)));
            }
            // A space first is wrong at once. A space last can only be
            // known at the end, and nothing comes after it, so it is
            // checked there and is still the first thing wrong.
            ' ' if at == from => {
                error.get_or_insert(LexErrorKind::InvalidName(NameError::EdgeSpace));
            }
            _ => {}
        }
    };
    if let Some(error) = error {
        return (Err(error), end);
    }
    let name = value(&source[from..end - 1]);
    let kind = if name.is_empty() {
        Err(LexErrorKind::InvalidName(NameError::Empty))
    } else if name.ends_with(' ') {
        Err(LexErrorKind::InvalidName(NameError::EdgeSpace))
    } else if name.len() > MAX_NAME_LEN {
        let len = name.len();
        Err(LexErrorKind::NameTooLong {
            len,
            max: MAX_NAME_LEN,
        })
    } else {
        Ok(TokenKind::QuotedName)
    };
    (kind, end)
}

/// Whether a quoted name refuses `c`.
fn refused(c: char) -> bool {
    match c.general_category() {
        GeneralCategory::Format => !matches!(c, '\u{200C}' | '\u{200D}'),
        GeneralCategory::SpaceSeparator => c != ' ',
        GeneralCategory::Control
        | GeneralCategory::LineSeparator
        | GeneralCategory::ParagraphSeparator
        | GeneralCategory::Unassigned => true,
        _ => false,
    }
}

/// The name that `text`, the inside of a valid quoted name, spells: its
/// escapes read, in NFC. Borrowed when that is `text` itself.
pub(super) fn value(text: &str) -> Cow<'_, str> {
    let read = match text.contains('\\') {
        false => Cow::Borrowed(text),
        true => {
            let mut read = String::with_capacity(text.len());
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                // A valid name's backslash is always followed by the
                // character it escapes.
                read.push(match c {
                    '\\' => chars.next().unwrap_or('\\'),
                    c => c,
                });
            }
            Cow::Owned(read)
        }
    };
    match is_nfc(&read) {
        true => read,
        false => Cow::Owned(read.nfc().collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(source: &str) -> Scanned {
        scan(source, 0)
    }

    fn invalid(e: NameError) -> Result<TokenKind, LexErrorKind> {
        Err(LexErrorKind::InvalidName(e))
    }

    #[test]
    fn a_quoted_name_ends_at_its_backtick() {
        assert_eq!(kind("`unit price` x"), (Ok(TokenKind::QuotedName), 12));
        assert_eq!(kind(r"`a\`b` x"), (Ok(TokenKind::QuotedName), 6));
        assert_eq!(kind(r"`a\\` x"), (Ok(TokenKind::QuotedName), 5));
    }

    #[test]
    fn its_value_reads_escapes_and_is_nfc() {
        assert_eq!(value(r"the \`best\` one"), "the `best` one");
        assert_eq!(value(r"C:\\temp"), r"C:\temp");
        assert_eq!(value("cafe\u{301}"), "caf\u{e9}");
        assert!(matches!(value("plain"), Cow::Borrowed("plain")));
        // NFC, not NFKC: `²` is not `2`.
        assert_eq!(value("m²"), "m²");
    }

    #[test]
    fn visible_characters_are_allowed() {
        for name in [
            "`Temp (°C)`",
            "`CO₂`",
            "`m²`",
            "`日付`",
            "`👨\u{200D}👩\u{200D}👧`",
        ] {
            assert_eq!(
                kind(name),
                (Ok(TokenKind::QuotedName), name.len()),
                "{name}"
            );
        }
    }

    #[test]
    fn invisible_and_unassigned_characters_are_refused() {
        for c in [
            '\t',
            '\u{202E}',
            '\u{200B}',
            '\u{A0}',
            '\u{2028}',
            '\u{2029}',
            '\u{E0000}',
        ] {
            let name = format!("`a{c}b`");
            assert_eq!(
                kind(&name),
                (invalid(NameError::Refused(c)), name.len()),
                "{c:?}"
            );
        }
    }

    #[test]
    fn a_name_is_not_empty_or_edged_with_spaces() {
        assert_eq!(kind("`` x"), (invalid(NameError::Empty), 2));
        assert_eq!(kind("` a`"), (invalid(NameError::EdgeSpace), 4));
        assert_eq!(kind("`a `"), (invalid(NameError::EdgeSpace), 4));
    }

    #[test]
    fn other_backslashes_are_errors() {
        let error = Err(LexErrorKind::InvalidEscape(EscapeError::Unknown('n')));
        assert_eq!(kind(r"`a\nb` x"), (error, 6));
    }

    #[test]
    fn the_first_error_is_reported_for_the_whole_name() {
        let name = "`\u{200B}\\q`";
        assert_eq!(
            kind(name),
            (invalid(NameError::Refused('\u{200B}')), name.len())
        );
        // A space first comes before a later escape.
        let name = r"` a\q`";
        assert_eq!(kind(name), (invalid(NameError::EdgeSpace), name.len()));
    }

    #[test]
    fn an_unclosed_name_ends_at_its_line() {
        let open = Err(LexErrorKind::UnterminatedName);
        assert_eq!(kind("`abc\nx"), (open, 4));
        assert_eq!(kind("`abc\\\nx"), (open, 5));
        assert_eq!(kind("`abc"), (open, 4));
        assert_eq!(kind("`abc\\"), (open, 5));
    }

    #[test]
    fn a_name_is_at_most_the_limit_once_read() {
        let at_limit = format!("`{}`", "a".repeat(MAX_NAME_LEN));
        assert_eq!(kind(&at_limit), (Ok(TokenKind::QuotedName), at_limit.len()));
        // Escapes count once read: 255 `\\`s are 255 bytes.
        let escaped = format!("`{}`", r"\\".repeat(MAX_NAME_LEN));
        assert_eq!(kind(&escaped).0, Ok(TokenKind::QuotedName));
        let over = format!("`{}é`", "a".repeat(MAX_NAME_LEN - 1));
        let too_long = Err(LexErrorKind::NameTooLong {
            len: MAX_NAME_LEN + 1,
            max: MAX_NAME_LEN,
        });
        assert_eq!(kind(&over), (too_long, over.len()));
    }

    #[test]
    fn the_unicode_tables_agree_on_a_version() {
        // A character assigned in one table but not the other would be
        // allowed in a name without being normalized.
        let (a, b, c) = unicode_normalization::UNICODE_VERSION;
        let normalization = (u64::from(a), u64::from(b), u64::from(c));
        assert_eq!(normalization, unicode_properties::UNICODE_VERSION);
    }
}
