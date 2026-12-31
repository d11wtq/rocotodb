// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Bare names: identifiers, labels and parameters (§2). Quoted names
//! are in [`super::quoted`].
//!
//! An identifier is an ASCII letter or `_`, then any number of ASCII
//! letters, digits and `_`s, up to [`MAX_NAME_LEN`]. `_` alone is not
//! one: it is the pattern that matches anything. The other two forms are
//! an identifier with a prefix:
//!
//! ```text
//!   'outer    a label (§11)
//!   $email    a parameter (§13.1)
//! ```
//!
//! Case conventions (`snake_case`, `UPPER_SNAKE_CASE` for constants, `T`
//! for type parameters) are not the lexer's business: which applies
//! depends on what the name names, which the checker knows.
//!
//! A reserved word after `'` or `$` is a name, since those prefixes mean
//! nothing else, so `$type` needs no backticks.

use rocoto_ir::MAX_NAME_LEN;

use super::{Keyword, LexErrorKind, Scanned, TokenKind};

/// Whether `name` can be written as a bare name, without backticks: an
/// identifier that is not a reserved word or `_`, perhaps with one `?` or
/// `!` after it, which the parser joins to it (§2).
///
/// ```
/// use rocoto_syntax::lexer::is_bare;
///
/// assert!(is_bare("empty?") && is_bare("join") && is_bare("_tmp"));
/// assert!(!is_bare("where") && !is_bare("_") && !is_bare("Temp (°C)"));
/// ```
pub fn is_bare(name: &str) -> bool {
    let word = name.strip_suffix(['?', '!']).unwrap_or(name);
    let bytes = word.as_bytes();
    bytes.first().is_some_and(|&b| is_start(b))
        && bytes.iter().all(|&b| is_continue(b))
        && word != "_"
        && name.len() <= MAX_NAME_LEN
        && Keyword::from_text(word).is_none()
}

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
        "_" => Ok(TokenKind::Underscore),
        text if text.len() > MAX_NAME_LEN => Err(too_long(text)),
        text => Ok(Keyword::from_text(text).map_or(TokenKind::Ident, TokenKind::Keyword)),
    };
    (kind, end)
}

/// The error for a name `text` past the limit.
fn too_long(text: &str) -> LexErrorKind {
    LexErrorKind::NameTooLong {
        len: text.len(),
        max: MAX_NAME_LEN,
    }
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
        text if text.len() > MAX_NAME_LEN => (Err(too_long(text)), end),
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
    fn a_name_is_at_most_the_limit() {
        let at_limit = "a".repeat(MAX_NAME_LEN);
        assert_eq!(word(&at_limit, 0), (Ok(TokenKind::Ident), MAX_NAME_LEN));
        let over = "a".repeat(MAX_NAME_LEN + 1);
        let too_long = Err(LexErrorKind::NameTooLong {
            len: MAX_NAME_LEN + 1,
            max: MAX_NAME_LEN,
        });
        assert_eq!(word(&over, 0), (too_long, over.len()));
        assert_eq!(param(&format!("${over}"), 0), (too_long, over.len() + 1));
        assert_eq!(label(&format!("'{at_limit}"), 0).0, Ok(TokenKind::Label));
    }

    #[test]
    fn a_prefix_needs_a_name() {
        let expected = |after| Err(LexErrorKind::ExpectedName { after });
        assert_eq!(label("' ", 0), (expected("'"), 1));
        assert_eq!(param("$_ ", 0), (expected("$"), 2));
        assert_eq!(param("$type", 0), (Ok(TokenKind::Param), 5));
        assert_eq!(label("'outer:", 0), (Ok(TokenKind::Label), 6));
    }
}
