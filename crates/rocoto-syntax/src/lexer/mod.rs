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
//! **No context, outside strings.** What an ordinary token is never
//! depends on what came before it. Strings are the exception: inside
//! one, text is read differently, and a `}` closes an interpolation or
//! is a brace depending on the stack described under **Strings** below.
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
//! Bare identifiers are ASCII (§2), and so is every token but strings,
//! quoted names and comments. Any other character outside them is an
//! error, so ordinary names can't hide look-alike letters, such as a
//! Cyrillic `а` for a Latin `a`. A name that needs other characters is
//! quoted, `` `Temp (°C)` ``, which [`quoted`] reads.
//!
//! **Strings** are the one place the lexer keeps state, because a string
//! can hold code and that code can hold strings. It keeps a stack of
//! where it is:
//!
//! ```text
//!   "a #{ f("b #{ x }") } c"
//!   ^ push String              in a string: text, escapes, `#{`, `"`
//!      ^ push Interp           in code: tokens; `{` and `}` counted
//!           ^ push String
//!              ^ push Interp
//!                   ^ pop: the `}` that matches `#{`
//!                     ^ pop: `"`
//!                       ^ pop
//!                         ^ pop
//! ```
//!
//! See [`string`] for the pieces a string is given in. Interpolations
//! nest at most [`MAX_INTERPOLATION_DEPTH`] deep, so hostile input can't
//! grow the stack without bound.

pub mod bidi;
pub mod error;
pub mod ident;
pub mod keyword;
pub mod number;
pub mod punct;
pub mod quoted;
pub mod raw;
pub mod string;
pub mod token;

pub use error::{LexError, LexErrorKind, Unclosed};
pub use ident::is_bare;
pub use keyword::Keyword;
pub use number::{NumberError, Radix};
pub use punct::Punct;
pub use quoted::NameError;
pub use string::EscapeError;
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

/// How deeply interpolations may nest: `"#{"#{x}"}"` is two deep.
pub const MAX_INTERPOLATION_DEPTH: usize = 16;

/// An iterator over the tokens of a script. See [`lex`].
pub struct Lexer<'s> {
    source: &'s str,
    /// The offset of the next byte to read.
    pos: usize,
    /// Where the lexer is: in code if empty, else in the innermost
    /// string or interpolation, which is last.
    modes: Vec<Mode>,
    /// Set if the script is too long to lex: the only item is then an
    /// error.
    too_long: Option<(usize, usize)>,
}

/// What the lexer is inside.
#[derive(Debug)]
enum Mode {
    /// A string, or bytes, opened at `open`.
    Str { open: Span, bytes: bool },
    /// An interpolation opened at `open`, with `braces` `{`s open in it.
    Interp { open: Span, braces: usize },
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
            modes: Vec::new(),
            too_long: (source.len() > max).then_some((source.len(), max)),
        }
    }

    /// Skips whitespace and comments. A comment that holds a bidi control
    /// is not skipped but given as an error, which covers it.
    fn skip_trivia(&mut self) -> Option<LexError> {
        let bytes = self.source.as_bytes();
        loop {
            match bytes.get(self.pos..) {
                Some([b' ' | b'\t' | b'\n' | b'\r', ..]) => self.pos += 1,
                // A comment runs to the end of its line. A `\n` byte is
                // never inside a multi-byte character, so stopping at one
                // stays on a character boundary.
                Some([b'/', b'/', ..]) => {
                    let start = self.pos;
                    self.pos = match bytes[start..].iter().position(|&b| b == b'\n') {
                        Some(at) => start + at,
                        None => bytes.len(),
                    };
                    if let Some((_, c)) = bidi::find(&self.source[start..self.pos]) {
                        let span = Span::new(start, self.pos);
                        let kind = LexErrorKind::BidiControl(c);
                        return Some(LexError { kind, span });
                    }
                }
                _ => return None,
            }
        }
    }

    /// Scans the token that starts at `start`, whose first byte is `first`.
    fn token_at(&self, start: usize, first: u8) -> Scanned {
        let source = self.source;
        let next = source.as_bytes().get(start + 1);
        match first {
            b'"' => (Ok(TokenKind::StrOpen), start + 1),
            b'b' if next == Some(&b'"') => (Ok(TokenKind::BytesOpen), start + 2),
            b'b' if next == Some(&b'r') => {
                raw::scan(source, start, 2, true).unwrap_or_else(|| ident::word(source, start))
            }
            b'r' if matches!(next, Some(b'"' | b'#')) => {
                raw::scan(source, start, 1, false).unwrap_or_else(|| ident::word(source, start))
            }
            b'`' => quoted::scan(source, start),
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
        let in_string = match self.modes.last() {
            Some(&Mode::Str { bytes, .. }) => Some(bytes),
            _ => None,
        };
        if in_string.is_none()
            && let Some(error) = self.skip_trivia()
        {
            return Some(Err(error));
        }
        let start = self.pos;
        let Some(&first) = self.source.as_bytes().get(start) else {
            return self.unterminated().map(Err);
        };
        let (kind, end) = match in_string {
            Some(bytes) => string::piece(self.source, start, bytes),
            None => self.token_at(start, first),
        };
        self.pos = end;
        let span = Span::new(start, end);
        if let Err(LexErrorKind::Unterminated { .. }) = kind {
            // A raw string left open runs to the end of the script, past
            // every string and interpolation around it. It is the one
            // error for what was left open, so they are closed too.
            self.modes.clear();
        }
        Some(match kind.and_then(|kind| self.step(kind, span)) {
            Ok(kind) => Ok(Token { kind, span }),
            Err(kind) => Err(LexError { kind, span }),
        })
    }
}

impl Lexer<'_> {
    /// Moves between modes for the token `kind` at `span`, and gives the
    /// kind it really is: the `}` that closes an interpolation is not an
    /// ordinary brace. A `#{` past the depth limit is an error, and the
    /// string goes on as if it were text.
    fn step(&mut self, kind: TokenKind, span: Span) -> Result<TokenKind, LexErrorKind> {
        let full = kind == TokenKind::InterpOpen && {
            let open = self
                .modes
                .iter()
                .filter(|m| matches!(m, Mode::Interp { .. }));
            open.count() == MAX_INTERPOLATION_DEPTH
        };
        let braces = match self.modes.last_mut() {
            Some(Mode::Interp { braces, .. }) => Some(braces),
            _ => None,
        };
        match (kind, braces) {
            (TokenKind::StrOpen | TokenKind::BytesOpen, _) => {
                let bytes = kind == TokenKind::BytesOpen;
                self.modes.push(Mode::Str { open: span, bytes });
            }
            (TokenKind::StrClose, _) => {
                self.modes.pop();
            }
            (TokenKind::InterpOpen, _) if full => return Err(LexErrorKind::TooDeep),
            (TokenKind::InterpOpen, _) => {
                self.modes.push(Mode::Interp {
                    open: span,
                    braces: 0,
                });
            }
            (TokenKind::Punct(Punct::LBrace), Some(braces)) => *braces += 1,
            (TokenKind::Punct(Punct::RBrace), Some(0)) => {
                self.modes.pop();
                return Ok(TokenKind::InterpClose);
            }
            (TokenKind::Punct(Punct::RBrace), Some(braces)) => *braces -= 1,
            _ => {}
        }
        Ok(kind)
    }

    /// At the end of the script, the error for the innermost string or
    /// interpolation still open, if one is. Its span is empty, at the
    /// end, and it names where the string or interpolation was opened.
    /// Everything left open is then closed, so it is the last item.
    fn unterminated(&mut self) -> Option<LexError> {
        let (opened, what) = match *self.modes.last()? {
            Mode::Str { open, .. } => (open, Unclosed::String),
            Mode::Interp { open, .. } => (open, Unclosed::Interpolation),
        };
        self.modes.clear();
        Some(LexError {
            kind: LexErrorKind::Unterminated { opened, what },
            span: Span::empty(self.source.len()),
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
