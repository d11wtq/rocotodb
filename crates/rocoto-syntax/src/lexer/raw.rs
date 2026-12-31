// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Raw strings, `r"…"`, and raw bytes, `br"…"` (§2, "Literals").
//!
//! A raw string has no escapes and no interpolation, so `r"C:\temp"` is
//! seven characters. Each one is a single token, and its contents are
//! exactly the source between its quotes ([`Token::raw_contents`]).
//!
//! To put a `"` inside, put the same number of `#`s on each side. The
//! string ends at the first `"` followed by that many `#`s:
//!
//! ```text
//!   r#"a "quoted" word"#
//!   ─┬─                ┬─
//!    └ opens with one #  └ closes: a `"` and one #
//!        "quoted"          a `"` alone doesn't close it
//! ```
//!
//! `r#type` is not a raw string, since a letter follows the `#`, not a
//! `"`: it is the word `r`, then an unexpected `#`. Raw bytes are the
//! same as raw strings, with ASCII contents.
//!
//! [`Token::raw_contents`]: super::Token::raw_contents

use rocoto_ir::Span;

use super::{LexErrorKind, Scanned, TokenKind, Unclosed, bidi};

/// A raw string at `start`, or raw bytes if `bytes`, whose prefix (`r`
/// or `br`) is `prefix` bytes long. `None` if no `"` follows the prefix
/// and its `#`s, so it is not one.
pub(super) fn scan(source: &str, start: usize, prefix: usize, bytes: bool) -> Option<Scanned> {
    let b = source.as_bytes();
    let hashes = b[start + prefix..]
        .iter()
        .take_while(|&&c| c == b'#')
        .count();
    let quote = start + prefix + hashes;
    if b.get(quote) != Some(&b'"') {
        return None;
    }
    let contents = quote + 1;
    let Some(close) = closing_quote(b, contents, hashes) else {
        let opened = Span::new(start, contents);
        let what = Unclosed::String;
        return Some((Err(LexErrorKind::Unterminated { opened, what }), b.len()));
    };
    let end = close + 1 + hashes;
    if bytes && let Some(c) = source[contents..close].chars().find(|c| !c.is_ascii()) {
        return Some((Err(LexErrorKind::NotAscii(c)), end));
    }
    // A raw string has no escapes, so it can't hold a bidi control at all.
    if let Some((_, c)) = bidi::find(&source[contents..close]) {
        return Some((Err(LexErrorKind::BidiControl(c)), end));
    }
    let kind = match bytes {
        true => TokenKind::RawBytes,
        false => TokenKind::RawStr,
    };
    Some((Ok(kind), end))
}

/// The first `"` from `from` that `hashes` `#`s follow.
///
/// Each `"` is checked against the `#`s directly after it, and every
/// `#` follows at most one `"`, so this reads each byte at most twice.
fn closing_quote(b: &[u8], from: usize, hashes: usize) -> Option<usize> {
    let mut at = from;
    loop {
        let quote = at + b[at..].iter().position(|&c| c == b'"')?;
        let after = &b[quote + 1..];
        if after.len() >= hashes && after[..hashes].iter().all(|&c| c == b'#') {
            return Some(quote);
        }
        at = quote + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(source: &str) -> Option<Scanned> {
        scan(source, 0, 1, false)
    }

    #[test]
    fn a_raw_string_ends_at_its_quote_and_hashes() {
        assert_eq!(raw(r#"r"C:\temp" x"#), Some((Ok(TokenKind::RawStr), 10)));
        let source = r###"r#"a "quoted" word"# x"###;
        assert_eq!(raw(source), Some((Ok(TokenKind::RawStr), 20)));
        let source = r###"r##"a "# b"## x"###;
        assert_eq!(raw(source), Some((Ok(TokenKind::RawStr), 13)));
    }

    #[test]
    fn without_a_quote_it_is_not_a_raw_string() {
        assert_eq!(raw("r#type"), None);
        assert_eq!(raw("r##"), None);
    }

    #[test]
    fn an_unclosed_raw_string_runs_to_the_end() {
        let unterminated = |end| {
            let opened = Span::new(0, end);
            Err(LexErrorKind::Unterminated {
                opened,
                what: Unclosed::String,
            })
        };
        assert_eq!(raw(r#"r"abc"#), Some((unterminated(2), 5)));
        // One `#` opened it, so a `"` alone can't close it.
        assert_eq!(raw(r##"r#"abc" "##), Some((unterminated(3), 8)));
    }

    #[test]
    fn raw_bytes_are_ascii() {
        let bytes = |s| scan(s, 0, 2, true);
        assert_eq!(bytes(r#"br"a\b""#), Some((Ok(TokenKind::RawBytes), 7)));
        assert_eq!(
            bytes(r#"br"né""#),
            Some((Err(LexErrorKind::NotAscii('é')), 7))
        );
    }
}
