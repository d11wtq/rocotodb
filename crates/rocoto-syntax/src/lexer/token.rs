// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Tokens: what the lexer gives the parser.
//!
//! A [`Token`] is a kind and a span, and nothing else, so it is `Copy`
//! and small. Its text is the source's at that span ([`Token::text`]),
//! and a name's text without its prefix is [`Token::name`]:
//!
//! ```text
//!   token      kind              text       name
//!   city       Ident             city       city
//!   `type`     QuotedName        `type`     type
//!   `a\`b`     QuotedName        `a\`b`     a`b
//!   'outer     Label             'outer     outer
//!   $email     Param             $email     email
//!   where      Keyword(Where)    where      —
//! ```
//!
//! A string is several tokens, because it can hold code; see
//! [`super::string`]. A raw string is one, and its contents are
//! [`Token::raw_contents`].
//!
//! Only reserved words (§2, "Keywords") are [`TokenKind::Keyword`].
//! Contextual words, such as `key` or `join`, are special in one position
//! only, and are names everywhere else, so they lex as
//! [`TokenKind::Ident`] and the parser looks at their text.

use std::borrow::Cow;

use rocoto_ir::Span;

use super::{Keyword, Punct, Radix, quoted};

/// A token: what it is, and where it was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    /// What it is.
    pub kind: TokenKind,
    /// Where it was written.
    pub span: Span,
}

/// What a token is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    /// A name, or a contextual word such as `key`.
    Ident,
    /// A name in backticks, such as `` `unit price` ``, which may be a
    /// reserved word (§2).
    QuotedName,
    /// A reserved word.
    Keyword(Keyword),
    /// `_`, alone: the pattern that matches anything (§6.2).
    Underscore,
    /// A label, `'name` (§11).
    Label,
    /// A parameter, `$name` (§13.1).
    Param,
    /// An integer, such as `42` or `0xff`.
    Int(Radix),
    /// A number with a point and no exponent, such as `12.50`: exact.
    Decimal,
    /// A number with an exponent, such as `2.5e-3`: a float.
    Float,
    /// An operator or punctuation, such as `..<` or `{`.
    Punct(Punct),
    /// `"`, opening a string.
    StrOpen,
    /// `b"`, opening bytes.
    BytesOpen,
    /// Text inside a string or bytes, with no escapes in it: its value is
    /// its text.
    StrText,
    /// An escape in a string, such as `\n`, and the character it gives.
    Escape(char),
    /// An escape in bytes, such as `\x7f`, and the byte it gives.
    ByteEscape(u8),
    /// `#{`, opening an interpolation in a string.
    InterpOpen,
    /// The `}` that closes an interpolation.
    InterpClose,
    /// `"`, closing a string or bytes.
    StrClose,
    /// A raw string, such as `r#"a "b" c"#`, whole.
    RawStr,
    /// Raw bytes, such as `br"\d"`, whole.
    RawBytes,
}

impl Token {
    /// The token's text in `source`, the script it was lexed from.
    ///
    /// `None` if `source` is not that script, and the span falls outside
    /// it.
    pub fn text(self, source: &str) -> Option<&str> {
        self.span.text(source)
    }

    /// The name a name, quoted name, label or parameter gives, without its
    /// backticks, `'` or `$`, and with a quoted name's escapes read and in
    /// NFC. `None` for other tokens.
    ///
    /// ```
    /// use rocoto_syntax::lex;
    ///
    /// let source = r"`type` `a\\b` 'outer $email";
    /// let names: Vec<_> = lex(source)
    ///     .map(|t| t.unwrap().name(source).unwrap())
    ///     .collect();
    /// assert_eq!(names, ["type", r"a\b", "outer", "email"]);
    /// ```
    pub fn name(self, source: &str) -> Option<Cow<'_, str>> {
        let text = self.text(source)?;
        let name = match self.kind {
            TokenKind::Ident => text,
            TokenKind::QuotedName => {
                let inside = text.strip_prefix('`')?.strip_suffix('`')?;
                return Some(quoted::value(inside));
            }
            TokenKind::Label | TokenKind::Param => text.get(1..)?,
            _ => return None,
        };
        Some(Cow::Borrowed(name))
    }

    /// The contents of a raw string or raw bytes: the text between its
    /// quotes. `None` for other tokens.
    ///
    /// ```
    /// use rocoto_syntax::lex;
    ///
    /// let source = r###"r#"a "b" c"# br"\d""###;
    /// let contents: Vec<_> = lex(source)
    ///     .map(|t| t.unwrap().raw_contents(source).unwrap())
    ///     .collect();
    /// assert_eq!(contents, [r#"a "b" c"#, r"\d"]);
    /// ```
    pub fn raw_contents(self, source: &str) -> Option<&str> {
        let prefix = match self.kind {
            TokenKind::RawStr => "r",
            TokenKind::RawBytes => "br",
            _ => return None,
        };
        let text = self.text(source)?.strip_prefix(prefix)?;
        let hashes = text.len() - text.trim_start_matches('#').len();
        // `"` and the `#`s on each side, which are ASCII, so these
        // slices fall on character boundaries.
        text.get(hashes + 1..text.len().checked_sub(hashes + 1)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_have_a_name() {
        let token = Token {
            kind: TokenKind::Keyword(Keyword::Where),
            span: Span::new(0, 5),
        };
        assert_eq!(token.text("where"), Some("where"));
        assert_eq!(token.name("where"), None);
        assert_eq!(token.raw_contents("where"), None);
    }

    #[test]
    fn a_name_has_no_prefix() {
        let source = "city `type` 'outer $email";
        let at = |kind, start, end| Token {
            kind,
            span: Span::new(start, end),
        };
        let names = [
            at(TokenKind::Ident, 0, 4),
            at(TokenKind::QuotedName, 5, 11),
            at(TokenKind::Label, 12, 18),
            at(TokenKind::Param, 19, 25),
        ]
        .map(|t| t.name(source).map(Cow::into_owned));
        let names = names.each_ref().map(Option::as_deref);
        assert_eq!(
            names,
            [Some("city"), Some("type"), Some("outer"), Some("email")]
        );
    }

    #[test]
    fn a_span_outside_the_source_has_no_text() {
        let token = Token {
            kind: TokenKind::Ident,
            span: Span::new(0, 9),
        };
        assert_eq!(token.text("abc"), None);
        assert_eq!(token.name("abc"), None);
    }
}
