// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Strings, bytes and their raw forms, through the lexer's public API
//! (§2, "Literals"): interpolation, nesting, errors, and that every
//! value can be written and read back.

use proptest::prelude::*;
use rocoto_syntax::lexer::{LexErrorKind, MAX_INTERPOLATION_DEPTH, Punct, TokenKind, Unclosed};
use rocoto_syntax::{Token, lex};

/// Each token's kind and text, or an error's code and text.
fn lexed(source: &str) -> Vec<(Result<TokenKind, &'static str>, &str)> {
    lex(source)
        .map(|item| match item {
            Ok(t) => (Ok(t.kind), t.text(source).unwrap()),
            Err(e) => (Err(e.code()), e.span.text(source).unwrap()),
        })
        .collect()
}

const OPEN: Result<TokenKind, &str> = Ok(TokenKind::StrOpen);
const TEXT: Result<TokenKind, &str> = Ok(TokenKind::StrText);
const INTERP: Result<TokenKind, &str> = Ok(TokenKind::InterpOpen);
const END_INTERP: Result<TokenKind, &str> = Ok(TokenKind::InterpClose);
const CLOSE: Result<TokenKind, &str> = Ok(TokenKind::StrClose);
const IDENT: Result<TokenKind, &str> = Ok(TokenKind::Ident);

#[test]
fn an_interpolation_holds_code_and_code_holds_strings() {
    assert_eq!(
        lexed(r##""a #{ f("b #{x}") } c""##),
        [
            (OPEN, "\""),
            (TEXT, "a "),
            (INTERP, "#{"),
            (IDENT, "f"),
            (Ok(TokenKind::Punct(Punct::LParen)), "("),
            (OPEN, "\""),
            (TEXT, "b "),
            (INTERP, "#{"),
            (IDENT, "x"),
            (END_INTERP, "}"),
            (CLOSE, "\""),
            (Ok(TokenKind::Punct(Punct::RParen)), ")"),
            (END_INTERP, "}"),
            (TEXT, " c"),
            (CLOSE, "\""),
        ]
    );
}

#[test]
fn braces_inside_an_interpolation_are_counted() {
    let lbrace = Ok(TokenKind::Punct(Punct::LBrace));
    let rbrace = Ok(TokenKind::Punct(Punct::RBrace));
    assert_eq!(
        lexed(r##""#{ {a}.a }" }"##),
        [
            (OPEN, "\""),
            (INTERP, "#{"),
            (lbrace, "{"),
            (IDENT, "a"),
            (rbrace, "}"),
            (Ok(TokenKind::Punct(Punct::Dot)), "."),
            (IDENT, "a"),
            (END_INTERP, "}"),
            (CLOSE, "\""),
            // Outside any string, a `}` is an ordinary brace.
            (rbrace, "}"),
        ]
    );
}

#[test]
fn a_hash_alone_or_escaped_is_text() {
    // §2: `\#` is a `#`, so `"\#{x}"` is the text `#{x}`.
    assert_eq!(
        lexed(r##""# \#{x}""##),
        [
            (OPEN, "\""),
            (TEXT, "# "),
            (Ok(TokenKind::Escape('#')), "\\#"),
            (TEXT, "{x}"),
            (CLOSE, "\""),
        ]
    );
}

#[test]
fn whitespace_and_slashes_in_a_string_are_text() {
    assert_eq!(
        lexed("\"  // not a comment\n\""),
        [(OPEN, "\""), (TEXT, "  // not a comment\n"), (CLOSE, "\"")]
    );
}

#[test]
fn bytes_have_no_interpolation() {
    assert_eq!(
        lexed(r##"b"#{x}\x00é" bx"##),
        [
            (Ok(TokenKind::BytesOpen), "b\""),
            (TEXT, "#{x}"),
            (Ok(TokenKind::ByteEscape(0)), "\\x00"),
            (Err("syntax.not_ascii"), "é"),
            (CLOSE, "\""),
            (IDENT, "bx"),
        ]
    );
}

#[test]
fn a_bad_escape_is_an_error_and_the_string_goes_on() {
    assert_eq!(
        lexed(r#""a\qb\u{D800}c""#),
        [
            (OPEN, "\""),
            (TEXT, "a"),
            (Err("syntax.invalid_escape"), "\\q"),
            (TEXT, "b"),
            (Err("syntax.invalid_escape"), "\\u{D800}"),
            (TEXT, "c"),
            (CLOSE, "\""),
        ]
    );
}

#[test]
fn raw_forms_and_the_words_that_look_like_them() {
    assert_eq!(
        lexed(r###"r"\d" r#"a "b""# br"\x" r b br rb"###),
        [
            (Ok(TokenKind::RawStr), r#"r"\d""#),
            (Ok(TokenKind::RawStr), r##"r#"a "b""#"##),
            (Ok(TokenKind::RawBytes), r#"br"\x""#),
            (IDENT, "r"),
            (IDENT, "b"),
            (IDENT, "br"),
            (IDENT, "rb"),
        ]
    );
}

/// The one error lexing `source` gives, which must be its last item.
fn last_error(source: &str) -> rocoto_syntax::LexError {
    let items: Vec<_> = lex(source).collect();
    let errors: Vec<_> = items.iter().filter_map(|i| i.err()).collect();
    assert_eq!(errors.len(), 1, "{items:?}");
    items.last().unwrap().unwrap_err()
}

#[test]
fn a_string_left_open_is_an_error_at_the_end() {
    let error = last_error(r#"x "abc"#);
    assert_eq!(error.code(), "syntax.unterminated_string");
    assert_eq!(error.span.start(), 6);
    assert!(error.span.is_empty());
    let opened = rocoto_ir::Span::new(2, 3);
    assert_eq!(
        error.kind,
        LexErrorKind::Unterminated {
            opened,
            what: Unclosed::String
        }
    );
}

#[test]
fn an_interpolation_left_open_is_an_error_at_the_end() {
    // The innermost thing left open is reported, once.
    let error = last_error(r##""a #{ "b #{ x"##);
    assert_eq!(error.code(), "syntax.unterminated_interpolation");
    let error = last_error("\"a #{ x \"");
    assert_eq!(error.code(), "syntax.unterminated_string");
    let error = last_error(r##""a #{ x"##);
    assert_eq!(error.code(), "syntax.unterminated_interpolation");
    let opened = rocoto_ir::Span::new(3, 5);
    let what = Unclosed::Interpolation;
    assert_eq!(error.kind, LexErrorKind::Unterminated { opened, what });
    let error = last_error(r#"r#"abc"#);
    assert_eq!(error.code(), "syntax.unterminated_string");
    assert_eq!(error.span.start(), 0);
}

#[test]
fn a_raw_string_left_open_inside_an_interpolation_is_one_error() {
    // The raw string swallows the rest of the script, interpolation and
    // outer string included, so it is the one thing left open.
    let source = r##""#{ r"abc"##;
    let error = last_error(source);
    assert_eq!(error.code(), "syntax.unterminated_string");
    assert_eq!(error.span.text(source), Some(r#"r"abc"#));
}

#[test]
fn nothing_follows_the_error_for_what_was_left_open() {
    // `take`, so a lexer that kept giving the error would fail here and
    // not hang.
    assert_eq!(lex("\"a #{ \"b").take(10).count(), 6);
}

/// `depth` strings, each interpolating the next.
fn nested(depth: usize) -> String {
    let mut s = "x".to_owned();
    for _ in 0..depth {
        s = format!("\"#{{{s}}}\"");
    }
    s
}

#[test]
fn interpolations_nest_up_to_the_limit() {
    let at_limit = nested(MAX_INTERPOLATION_DEPTH);
    assert!(lex(&at_limit).all(|t| t.is_ok()));
    // Past it, the `#{` is an error and the rest of that string is
    // text, which still closes every string and brace around it, so
    // lexing goes on as before.
    let source = format!("{} y", nested(MAX_INTERPOLATION_DEPTH + 1));
    let items: Vec<_> = lex(&source).collect();
    let errors: Vec<_> = items.iter().filter_map(|i| i.err()).collect();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code(), "syntax.too_deep");
    assert_eq!(errors[0].span.text(&source), Some("#{"));
    let last = items.last().unwrap().unwrap();
    assert_eq!(
        (last.kind, last.text(&source)),
        (TokenKind::Ident, Some("y"))
    );
}

/// A string's value, from its tokens: its text runs and its escapes.
fn value(source: &str, tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|t| match t.kind {
            TokenKind::StrText => t.text(source).unwrap().to_owned(),
            TokenKind::Escape(c) => c.to_string(),
            _ => String::new(),
        })
        .collect()
}

/// Bytes' value, from their tokens.
fn byte_value(source: &str, tokens: &[Token]) -> Vec<u8> {
    tokens
        .iter()
        .flat_map(|t| match t.kind {
            TokenKind::StrText => t.text(source).unwrap().as_bytes().to_vec(),
            TokenKind::ByteEscape(b) => vec![b],
            _ => vec![],
        })
        .collect()
}

fn tokens(source: &str) -> Vec<Token> {
    lex(source).collect::<Result<_, _>>().unwrap()
}

/// Enough `#`s that `"` and that many never appear in `text`.
fn hashes_for(text: &str) -> String {
    let longest = text
        .split('"')
        .skip(1)
        .map(|after| after.len() - after.trim_start_matches('#').len())
        .max();
    "#".repeat(longest.map_or(0, |n| n + 1))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    #[test]
    fn any_string_can_be_written_and_read_back(text in any::<String>(), unicode in any::<bool>()) {
        let mut source = String::from("\"");
        for c in text.chars() {
            match c {
                '\\' | '"' | '#' => source.extend(['\\', c]),
                '\n' if unicode => source.push_str("\\n"),
                c if unicode && !c.is_ascii() => source.push_str(&format!("\\u{{{:x}}}", c as u32)),
                c => source.push(c),
            }
        }
        source.push('"');
        let tokens = tokens(&source);
        prop_assert_eq!(value(&source, &tokens), text);
        prop_assert_eq!(tokens.last().map(|t| t.kind), Some(TokenKind::StrClose));
    }

    #[test]
    fn any_bytes_can_be_written_and_read_back(data in any::<Vec<u8>>()) {
        let mut source = String::from("b\"");
        for &b in &data {
            match b {
                b'\\' | b'"' => source.extend(['\\', char::from(b)]),
                b' '..=b'~' => source.push(char::from(b)),
                b => source.push_str(&format!("\\x{b:02x}")),
            }
        }
        source.push('"');
        prop_assert_eq!(byte_value(&source, &tokens(&source)), data);
    }

    #[test]
    fn any_raw_string_can_be_written_and_read_back(text in any::<String>(), bytes in any::<bool>()) {
        let text = match bytes {
            true => text.chars().filter(char::is_ascii).collect(),
            false => text,
        };
        let hashes = hashes_for(&text);
        let prefix = if bytes { "br" } else { "r" };
        let source = format!("{prefix}{hashes}\"{text}\"{hashes}");
        let tokens = tokens(&source);
        prop_assert_eq!(tokens.len(), 1);
        prop_assert_eq!(tokens[0].raw_contents(&source), Some(text.as_str()));
    }
}

#[test]
fn a_bidi_control_in_a_string_is_an_error_and_the_string_goes_on() {
    // §2: refused where Trojan Source hides them, but fine as an escape.
    assert_eq!(
        lexed("\"a\u{202E}b\" \"\\u{202E}\""),
        [
            (Ok(TokenKind::StrOpen), "\""),
            (Ok(TokenKind::StrText), "a"),
            (Err("syntax.bidi_control"), "\u{202E}"),
            (Ok(TokenKind::StrText), "b"),
            (Ok(TokenKind::StrClose), "\""),
            (Ok(TokenKind::StrOpen), "\""),
            (Ok(TokenKind::Escape('\u{202E}')), "\\u{202E}"),
            (Ok(TokenKind::StrClose), "\""),
        ]
    );
}

#[test]
fn a_bidi_control_after_a_backslash_is_still_reported() {
    // The escape is wrong, and the control is reported in its own right.
    assert_eq!(
        lexed("\"\\\u{202E}\""),
        [
            (Ok(TokenKind::StrOpen), "\""),
            (Err("syntax.invalid_escape"), "\\"),
            (Err("syntax.bidi_control"), "\u{202E}"),
            (Ok(TokenKind::StrClose), "\""),
        ]
    );
}

#[test]
fn a_bidi_control_in_a_comment_or_raw_string_covers_it() {
    assert_eq!(
        lexed("x // a \u{2066}b\ny r\"\u{2069}\" z"),
        [
            (IDENT, "x"),
            (Err("syntax.bidi_control"), "// a \u{2066}b"),
            (IDENT, "y"),
            (Err("syntax.bidi_control"), "r\"\u{2069}\""),
            (IDENT, "z"),
        ]
    );
}

#[test]
fn bytes_and_code_refuse_a_bidi_control_as_they_refuse_any_non_ascii() {
    assert_eq!(
        lexed("b\"\u{202E}\" \u{202E}"),
        [
            (Ok(TokenKind::BytesOpen), "b\""),
            (Err("syntax.not_ascii"), "\u{202E}"),
            (Ok(TokenKind::StrClose), "\""),
            (Err("syntax.unexpected_character"), "\u{202E}"),
        ]
    );
}
