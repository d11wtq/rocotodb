// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Names: identifiers, raw identifiers, labels and parameters (§2).
//!
//! An identifier is an ASCII letter or `_`, then any number of ASCII
//! letters, digits and `_`s. `_` alone is not one: it is the pattern
//! that matches anything. The other three forms are an identifier with a
//! prefix:
//!
//! ```text
//!   r#type    a raw identifier: the name `type`, though `type` is a word
//!   'outer    a label (§11)
//!   $email    a parameter (§13.1)
//! ```
//!
//! Case conventions (`snake_case`, `UPPER_SNAKE_CASE` for constants, `T`
//! for type parameters) are not the lexer's business: which applies
//! depends on what the name names, which the checker knows.
//!
//! A reserved word after `'` or `$` is a name, since those prefixes mean
//! nothing else, so `$type` needs no `r#`.

use super::{Keyword, LexErrorKind, Scanned, TokenKind};

/// Whether `b` can begin an identifier.
pub(super) fn is_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

/// Whether `b` can continue an identifier.
pub(super) fn is_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The offset just past the identifier characters from `from`.
pub(super) fn end_of_word(source: &str, from: usize) -> usize {
    let rest = &source.as_bytes()[from..];
    from + rest.iter().take_while(|&&b| is_continue(b)).count()
}

/// A word starting at `start`: a reserved word, `_`, or an identifier.
pub(super) fn word(source: &str, start: usize) -> Scanned {
    let end = end_of_word(source, start);
    let kind = match &source[start..end] {
        "_" => TokenKind::Underscore,
        text => Keyword::from_text(text).map_or(TokenKind::Ident, TokenKind::Keyword),
    };
    (Ok(kind), end)
}

/// A raw identifier, `r#name`, at `start`. `None` if no identifier
/// character follows the `r#`, for the `r` to be lexed as a word.
pub(super) fn raw(source: &str, start: usize) -> Option<Scanned> {
    let from = start + 2;
    if !source.as_bytes().get(from).is_some_and(|&b| is_start(b)) {
        return None;
    }
    Some(named(source, from, "r#", TokenKind::RawIdent))
}

/// A label, `'name`, at `start`.
pub(super) fn label(source: &str, start: usize) -> Scanned {
    named(source, start + 1, "'", TokenKind::Label)
}

/// A parameter, `$name`, at `start`.
pub(super) fn param(source: &str, start: usize) -> Scanned {
    named(source, start + 1, "$", TokenKind::Param)
}

/// The name from `from`, after `prefix`, as a `kind` token. Without
/// one, or with `_` alone, it is an error.
fn named(source: &str, from: usize, prefix: &'static str, kind: TokenKind) -> Scanned {
    let starts = source.as_bytes().get(from).is_some_and(|&b| is_start(b));
    let end = match starts {
        true => end_of_word(source, from),
        false => from,
    };
    match &source[from..end] {
        "" | "_" => (Err(LexErrorKind::ExpectedName { after: prefix }), end),
        _ => (Ok(kind), end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_ends_at_the_first_other_character() {
        assert_eq!(word("abc_1 x", 0), (Ok(TokenKind::Ident), 5));
        assert_eq!(
            word("where(", 0),
            (Ok(TokenKind::Keyword(Keyword::Where)), 5)
        );
        assert_eq!(word("_ ", 0), (Ok(TokenKind::Underscore), 1));
        assert_eq!(word("_x", 0), (Ok(TokenKind::Ident), 2));
    }

    #[test]
    fn r_hash_without_a_name_is_not_raw() {
        assert_eq!(raw("r#", 0), None);
        assert_eq!(raw("r#1", 0), None);
        assert_eq!(raw("r#type", 0), Some((Ok(TokenKind::RawIdent), 6)));
    }

    #[test]
    fn a_prefix_needs_a_name() {
        let expected = |after| Err(LexErrorKind::ExpectedName { after });
        assert_eq!(label("' ", 0), (expected("'"), 1));
        assert_eq!(param("$_ ", 0), (expected("$"), 2));
        assert_eq!(raw("r#_", 0), Some((expected("r#"), 3)));
        assert_eq!(param("$type", 0), (Ok(TokenKind::Param), 5));
        assert_eq!(label("'outer:", 0), (Ok(TokenKind::Label), 6));
    }
}
