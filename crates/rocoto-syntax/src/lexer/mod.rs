// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The lexer: a script's text, cut into tokens (§2).
//!
//! A lexer reads characters and groups them into the words of the
//! language, so the parser can think in names, numbers and operators
//! instead of bytes. Whitespace and comments only separate tokens, and
//! are dropped:
//!
//! ```text
//!   let n = 0x1f; // hex
//!   ─┬─ ┬ ┬ ─┬── ┬
//!    │  │ │  │   └─ Punct(Semi)
//!    │  │ │  └───── Int(Hex), span 8..12: "0x1f"
//!    │  │ └──────── Punct(Eq)
//!    │  └────────── Ident, span 4..5: "n"
//!    └───────────── Keyword(Let)
//! ```
//!
//! A token is only its kind and its [`Span`]: its text is always the
//! source's, at that span, so nothing is copied. A number's value isn't
//! worked out here, because a literal takes the type it is expected to
//! have (§2, "Literals"), and only the checker knows that.
//!
//! **Longest match.** At each position the lexer takes the longest token
//! that fits, so `...` is one token and not `..` then `.`, and `!=` is
//! one and not `!` then `=`. Every token can be recognised from its
//! first few bytes, so the lexer never backtracks, and its work is
//! linear in the script's length.
//!
//! **No context.** What a token is never depends on what came before it.
//! Two rules of §2 seem to need context, and the parser applies both,
//! because only it knows where an operand begins:
//!
//! - `-` directly before a literal is part of it, so `-128` is one `i8`.
//!   The lexer gives `-` and `128`, and the parser joins them when the
//!   `-` begins an operand and nothing separates the two.
//! - A name may end in `?` or `!` (`empty?`, `next!`), while `T?` as a
//!   type means `option<T>`. The lexer gives the name and then `?` or
//!   `!`, and the parser joins them where a name is expected.
//!
//! "Nothing separates the two" is a question about spans: the first
//! token's end is the second's start.
//!
//! **Errors.** A byte that starts no token, or a malformed number, gives
//! an error, and lexing goes on after it, so one pass finds every
//! error. Each error has a code from §14.3 ([`LexError::code`]).
//!
//! Identifiers are ASCII (§2), and so is every token but strings and
//! comments. Any other character outside them is an error, so names
//! can't hide look-alike letters, such as a Cyrillic `а` for a Latin `a`.
//!
//! **Not yet:** strings, raw strings and bytes (§2, "Literals"). Until
//! they land, `"` is an unexpected character.

pub mod error;
pub mod ident;
pub mod keyword;
pub mod number;
pub mod punct;
pub mod token;

pub use error::{LexError, LexErrorKind};
pub use keyword::Keyword;
pub use number::{NumberError, Radix};
pub use punct::Punct;
pub use token::{Token, TokenKind};

use rocoto_ir::{MAX_SOURCE_LEN, Span};

/// The tokens of `source`, in order, with an error in place of each
/// stretch that is not a token.
///
/// ```
/// use rocoto_syntax::lexer::{Keyword, Punct, TokenKind, lex};
///
/// let kinds: Vec<_> = lex("let n = 5;").map(|t| t.unwrap().kind).collect();
/// assert_eq!(
///     kinds,
///     [
///         TokenKind::Keyword(Keyword::Let),
///         TokenKind::Ident,
///         TokenKind::Punct(Punct::Eq),
///         TokenKind::Int(rocoto_syntax::lexer::Radix::Decimal),
///         TokenKind::Punct(Punct::Semi),
///     ]
/// );
/// ```
pub fn lex(source: &str) -> Lexer<'_> {
    Lexer::new(source)
}

/// An iterator over the tokens of a script. See [`lex`].
pub struct Lexer<'s> {
    source: &'s str,
    /// The offset of the next byte to read.
    pos: usize,
    /// Set if the script is too long to lex: the only item is then an
    /// error.
    too_long: Option<(usize, usize)>,
}

/// What a scanner found from a token's first byte: a token's kind, or an
/// error, and in either case the offset just past it.
type Scanned = (Result<TokenKind, LexErrorKind>, usize);

impl<'s> Lexer<'s> {
    /// A lexer over `source`.
    ///
    /// A script longer than [`MAX_SOURCE_LEN`] gives one error,
    /// `syntax.too_long`, since its spans couldn't be told. Whatever
    /// accepts scripts should refuse a much shorter one first.
    pub fn new(source: &'s str) -> Self {
        Lexer::with_limit(source, MAX_SOURCE_LEN)
    }

    /// A lexer that refuses a script longer than `max`, so the limit can
    /// be tested without a 4 GiB script.
    fn with_limit(source: &'s str, max: usize) -> Self {
        Lexer {
            source,
            pos: 0,
            too_long: (source.len() > max).then_some((source.len(), max)),
        }
    }

    /// Skips whitespace and comments.
    fn skip_trivia(&mut self) {
        let bytes = self.source.as_bytes();
        loop {
            match bytes.get(self.pos..) {
                Some([b' ' | b'\t' | b'\n' | b'\r', ..]) => self.pos += 1,
                // A comment runs to the end of its line. A `\n` byte is
                // never inside a multi-byte character, so stopping at one
                // stays on a character boundary.
                Some([b'/', b'/', ..]) => {
                    self.pos = match bytes[self.pos..].iter().position(|&b| b == b'\n') {
                        Some(at) => self.pos + at + 1,
                        None => bytes.len(),
                    }
                }
                _ => return,
            }
        }
    }

    /// Scans the token that starts at `start`, whose first byte is `first`.
    fn token_at(&self, start: usize, first: u8) -> Scanned {
        let source = self.source;
        match first {
            b'r' if source.as_bytes().get(start + 1) == Some(&b'#') => {
                ident::raw(source, start).unwrap_or_else(|| ident::word(source, start))
            }
            b if ident::is_start(b) => ident::word(source, start),
            b'0'..=b'9' => number::scan(source, start),
            b'\'' => ident::label(source, start),
            b'$' => ident::param(source, start),
            _ => match punct::scan(&source.as_bytes()[start..]) {
                Some(p) => (Ok(TokenKind::Punct(p)), start + p.as_str().len()),
                None => {
                    // Not ASCII, or ASCII that starts no token. Either
                    // way the error covers the whole character, so the
                    // lexer goes on from a character boundary.
                    let c = source[start..].chars().next().expect("start < len");
                    let end = start + c.len_utf8();
                    (Err(LexErrorKind::UnexpectedCharacter(c)), end)
                }
            },
        }
    }
}

impl Iterator for Lexer<'_> {
    type Item = Result<Token, LexError>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some((len, max)) = self.too_long.take() {
            self.pos = self.source.len();
            let kind = LexErrorKind::TooLong { len, max };
            return Some(Err(LexError {
                kind,
                span: Span::empty(0),
            }));
        }
        self.skip_trivia();
        let start = self.pos;
        let &first = self.source.as_bytes().get(start)?;
        let (kind, end) = self.token_at(start, first);
        self.pos = end;
        let span = Span::new(start, end);
        Some(match kind {
            Ok(kind) => Ok(Token { kind, span }),
            Err(kind) => Err(LexError { kind, span }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_too_long_to_lex_is_one_error() {
        let mut lexer = Lexer::with_limit("let n", 4);
        let error = lexer.next().unwrap().unwrap_err();
        assert_eq!(error.kind, LexErrorKind::TooLong { len: 5, max: 4 });
        assert_eq!(error.code(), "syntax.too_long");
        assert!(lexer.next().is_none());
    }

    #[test]
    fn a_script_at_the_limit_is_lexed() {
        let lexer = Lexer::with_limit("let", 3);
        assert_eq!(lexer.count(), 1);
    }
}
