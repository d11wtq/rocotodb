// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The lexer, through its public API: the rules of §2 on whole scripts,
//! and properties that hold for any input at all.

use proptest::prelude::*;
use rocoto_syntax::lexer::{Keyword, LexError, LexErrorKind, Punct, Radix, TokenKind};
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

fn kw(k: Keyword) -> Result<TokenKind, &'static str> {
    Ok(TokenKind::Keyword(k))
}

fn p(p: Punct) -> Result<TokenKind, &'static str> {
    Ok(TokenKind::Punct(p))
}

const IDENT: Result<TokenKind, &str> = Ok(TokenKind::Ident);
const INT: Result<TokenKind, &str> = Ok(TokenKind::Int(Radix::Decimal));

#[test]
fn a_script_lexes_into_its_tokens() {
    let source = "let big = s where qty >= 1_000; // big ones\n\
                  for i in 0..<count(big) { $limit }";
    assert_eq!(
        lexed(source),
        [
            (kw(Keyword::Let), "let"),
            (IDENT, "big"),
            (p(Punct::Eq), "="),
            (IDENT, "s"),
            (kw(Keyword::Where), "where"),
            (IDENT, "qty"),
            (p(Punct::Ge), ">="),
            (INT, "1_000"),
            (p(Punct::Semi), ";"),
            (kw(Keyword::For), "for"),
            (IDENT, "i"),
            (IDENT, "in"),
            (INT, "0"),
            (p(Punct::DotDotLt), "..<"),
            (IDENT, "count"),
            (p(Punct::LParen), "("),
            (IDENT, "big"),
            (p(Punct::RParen), ")"),
            (p(Punct::LBrace), "{"),
            (Ok(TokenKind::Param), "$limit"),
            (p(Punct::RBrace), "}"),
        ]
    );
}

#[test]
fn a_trailing_question_or_bang_is_its_own_token() {
    // §2 and §3.5: the parser joins `empty?` and `next!` into names, and
    // reads `T?` as `option<T>`.
    assert_eq!(
        lexed("empty?() next!() T?? a!=b"),
        [
            (IDENT, "empty"),
            (p(Punct::Question), "?"),
            (p(Punct::LParen), "("),
            (p(Punct::RParen), ")"),
            (IDENT, "next"),
            (p(Punct::Bang), "!"),
            (p(Punct::LParen), "("),
            (p(Punct::RParen), ")"),
            (IDENT, "T"),
            (p(Punct::Coalesce), "??"),
            (IDENT, "a"),
            (p(Punct::Ne), "!="),
            (IDENT, "b"),
        ]
    );
}

#[test]
fn a_minus_is_never_part_of_a_number() {
    // §2: the parser decides whether `-` negates or subtracts.
    let tokens: Vec<Token> = lex("-128").map(Result::unwrap).collect();
    assert_eq!(tokens[0].kind, TokenKind::Punct(Punct::Minus));
    assert_eq!(tokens[1].kind, TokenKind::Int(Radix::Decimal));
    // Nothing separates them: one's end is the other's start.
    assert_eq!(tokens[0].span.end(), tokens[1].span.start());
}

#[test]
fn a_raw_name_may_be_a_reserved_word() {
    assert_eq!(
        lexed("r#type type r#where r #x"),
        [
            (Ok(TokenKind::RawIdent), "r#type"),
            (IDENT, "type"),
            (Ok(TokenKind::RawIdent), "r#where"),
            (IDENT, "r"),
            (Err("syntax.unexpected_character"), "#"),
            (IDENT, "x"),
        ]
    );
}

#[test]
fn r_hash_is_raw_only_before_a_name() {
    // `r#` with no letter after it is the name `r`, so `r#"` can begin a
    // raw string; `_` is not a name, so `r#_` is an error.
    assert_eq!(
        lexed("r#1 r#_"),
        [
            (IDENT, "r"),
            (Err("syntax.unexpected_character"), "#"),
            (INT, "1"),
            (Err("syntax.expected_name"), "r#_"),
        ]
    );
}

#[test]
fn lexing_goes_on_after_an_error() {
    assert_eq!(
        lexed("a % 5u8 'b c'"),
        [
            (IDENT, "a"),
            (Err("syntax.unexpected_character"), "%"),
            (Err("syntax.invalid_number"), "5u8"),
            (Ok(TokenKind::Label), "'b"),
            (IDENT, "c"),
            (Err("syntax.expected_name"), "'"),
        ]
    );
}

#[test]
fn names_are_ascii_but_comments_need_not_be() {
    // §2: an error covers the whole character, never part of one.
    assert_eq!(
        lexed("cafй // naïve\nx"),
        [
            (IDENT, "caf"),
            (Err("syntax.unexpected_character"), "й"),
            (IDENT, "x"),
        ]
    );
}

#[test]
fn a_comment_may_end_the_script() {
    assert_eq!(lexed("x // no newline"), [(IDENT, "x")]);
    assert_eq!(lexed("// only\n// comments\n"), []);
}

/// Whether `gap` is only whitespace and comments.
fn is_trivia(mut gap: &str) -> bool {
    loop {
        gap = gap.trim_start_matches([' ', '\t', '\n', '\r']);
        match gap.strip_prefix("//") {
            Some(comment) => gap = comment.split_once('\n').map_or("", |(_, rest)| rest),
            None => return gap.is_empty(),
        }
    }
}

/// Text that is mostly the bytes tokens are made of, to reach the
/// lexer's corners more often than arbitrary text would.
fn script() -> impl Strategy<Value = String> {
    prop_oneof![
        any::<String>(),
        "[a-z0-9_ .:<>=!?~$'#r/\n+*^&|(){}\\[\\]eExob-]{0,40}",
        "[0-9_.eE+xob-]{1,12}",
        "[a-z0-9 \"\\\\#{}rbux]{0,40}",
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    #[test]
    fn tokens_and_errors_cover_the_script_in_order(source in script()) {
        let mut at = 0;
        let items: Vec<_> = lex(&source).collect();
        // What was left open is reported once, as the last item.
        let unterminated = items.iter().position(|item| {
            matches!(item, Err(LexError { kind: LexErrorKind::Unterminated { .. }, .. }))
        });
        prop_assert!(unterminated.is_none_or(|i| i + 1 == items.len()), "{items:?}");
        for item in items {
            let span = match item {
                Ok(token) => token.span,
                Err(LexError { span, .. }) => span,
            };
            // Only a string left open has an empty span, at the end.
            let open = matches!(
                item,
                Err(LexError { kind: LexErrorKind::Unterminated { .. }, .. })
            );
            let at_end = open && span.start() == source.len();
            prop_assert!(!span.is_empty() || at_end, "empty span at {span}");
            // On character boundaries, so `text` slices it.
            let gap = source.get(at..span.start());
            prop_assert!(span.text(&source).is_some(), "{span} splits a character");
            prop_assert!(gap.is_some_and(is_trivia), "{at}..{} is not trivia", span.start());
            at = span.end();
        }
        prop_assert!(is_trivia(&source[at..]));
    }

    #[test]
    fn tokens_written_apart_lex_back(tokens in prop::collection::vec(token(), 0..20)) {
        let source = tokens.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" \n");
        let got: Vec<_> = lex(&source)
            .map(|t| t.map(|t| (t.kind, t.text(&source).unwrap().to_owned())))
            .collect::<Result<_, _>>()
            .unwrap();
        prop_assert_eq!(got, tokens);
    }
}

/// A valid token, and its text.
fn token() -> impl Strategy<Value = (TokenKind, String)> {
    let word = "[a-zA-Z][a-zA-Z0-9_]{0,8}|_[a-zA-Z0-9_]{1,8}";
    let kind_of = |w: &str| Keyword::from_text(w).map_or(TokenKind::Ident, TokenKind::Keyword);
    let keyword = prop::sample::select(Keyword::ALL)
        .prop_map(|k| (TokenKind::Keyword(k), k.as_str().to_owned()));
    let punct =
        prop::sample::select(Punct::ALL).prop_map(|p| (TokenKind::Punct(p), p.as_str().to_owned()));
    let digits = "[0-9](_?[0-9]){0,6}";
    prop_oneof![
        word.prop_map(move |w| (kind_of(&w), w)),
        keyword,
        word.prop_map(|w| (TokenKind::RawIdent, format!("r#{w}"))),
        word.prop_map(|w| (TokenKind::Label, format!("'{w}"))),
        word.prop_map(|w| (TokenKind::Param, format!("${w}"))),
        Just((TokenKind::Underscore, "_".to_owned())),
        digits.prop_map(|d| (TokenKind::Int(Radix::Decimal), d)),
        "0x[0-9a-fA-F](_?[0-9a-fA-F]){0,6}".prop_map(|d| (TokenKind::Int(Radix::Hex), d)),
        "0o[0-7](_?[0-7]){0,6}".prop_map(|d| (TokenKind::Int(Radix::Octal), d)),
        "0b[01](_?[01]){0,6}".prop_map(|d| (TokenKind::Int(Radix::Binary), d)),
        (digits, digits).prop_map(|(a, b)| (TokenKind::Decimal, format!("{a}.{b}"))),
        (digits, "(\\.[0-9]{1,3})?", "[eE][+-]?", digits)
            .prop_map(|(a, f, e, x)| (TokenKind::Float, format!("{a}{f}{e}{x}"))),
        punct,
    ]
}
