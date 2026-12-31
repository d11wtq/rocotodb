// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Names through the lexer's public API: bare and quoted (§2, "Quoted
//! names"), and properties that hold for any name.

use proptest::prelude::*;
use rocoto_syntax::lex;
use rocoto_syntax::lexer::{Keyword, Punct, TokenKind};
use unicode_normalization::UnicodeNormalization;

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
const QUOTED: Result<TokenKind, &str> = Ok(TokenKind::QuotedName);

#[test]
fn a_quoted_name_may_be_a_reserved_word() {
    // §2: the backticks make any text a name, keywords and `_` included.
    assert_eq!(
        lexed("`where` where `_` `unit price`.x"),
        [
            (QUOTED, "`where`"),
            (kw(Keyword::Where), "where"),
            (QUOTED, "`_`"),
            (QUOTED, "`unit price`"),
            (p(Punct::Dot), "."),
            (IDENT, "x"),
        ]
    );
}

#[test]
fn r_hash_makes_no_name() {
    // Raw identifiers gave way to quoted names: `r#type` is `r`, `#`, `type`.
    assert_eq!(
        lexed("r#type"),
        [
            (IDENT, "r"),
            (Err("syntax.unexpected_character"), "#"),
            (IDENT, "type"),
        ]
    );
}

#[test]
fn a_quoted_name_is_read_and_normalized() {
    // §2: `\`` and `\\` are its escapes, and NFC makes `é` one name
    // however it was typed.
    let source = concat!(r"`a\\b\`c` ", "`cafe\u{301}` `caf\u{e9}`");
    let names: Vec<String> = lex(source)
        .map(|t| t.unwrap().name(source).unwrap().into_owned())
        .collect();
    assert_eq!(names, ["a\\b`c", "caf\u{e9}", "caf\u{e9}"]);
}

#[test]
fn an_error_in_a_quoted_name_covers_it() {
    assert_eq!(
        lexed(concat!("`a\u{200B}b` `` `x ` ", r"`y\n`", " `open\nz")),
        [
            (Err("syntax.invalid_name"), "`a\u{200B}b`"),
            (Err("syntax.invalid_name"), "``"),
            (Err("syntax.invalid_name"), "`x `"),
            (Err("syntax.invalid_escape"), "`y\\n`"),
            (Err("syntax.unterminated_name"), "`open"),
            (IDENT, "z"),
        ]
    );
}

#[test]
fn a_bare_name_with_other_letters_points_to_backticks() {
    let error = lex("attaché").nth(1).unwrap().unwrap_err();
    assert_eq!(error.code(), "syntax.unexpected_character");
    assert!(error.to_string().contains("`` `attaché` ``"), "{error}");
}

/// `name` written as a quoted name, with its two escapes.
fn quote(name: &str) -> String {
    format!("`{}`", name.replace('\\', r"\\").replace('`', r"\`"))
}

/// Names a quoted name may hold: visible text of many kinds, and the
/// characters that need escapes or normalizing. The `x`s at the ends
/// keep a space from the edges.
fn name() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9 _°²₂µ€日本é`\\\\\u{301}\u{200D}👩()-]{0,30}".prop_map(|s| format!("x{s}x"))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    #[test]
    fn a_quoted_name_lexes_back_to_its_nfc(name in name()) {
        let source = quote(&name);
        let tokens: Vec<_> = lex(&source).collect::<Result<_, _>>().unwrap();
        prop_assert_eq!(tokens.len(), 1);
        prop_assert_eq!(tokens[0].kind, TokenKind::QuotedName);
        let expected: String = name.nfc().collect();
        prop_assert_eq!(tokens[0].name(&source).unwrap(), expected);
    }

    #[test]
    fn a_refused_character_anywhere_is_one_error_for_the_name(
        name in name(),
        at in any::<prop::sample::Index>(),
        refused in prop::sample::select(vec!['\t', '\r', '\u{202E}', '\u{200B}', '\u{A0}', '\u{2028}', '\u{E0000}']),
    ) {
        let mut chars: Vec<char> = name.chars().collect();
        chars.insert(at.index(chars.len() + 1), refused);
        let source = quote(&chars.into_iter().collect::<String>());
        let items: Vec<_> = lex(&source).collect();
        prop_assert_eq!(items.len(), 1);
        let error = items[0].unwrap_err();
        prop_assert_eq!(error.code(), "syntax.invalid_name");
        prop_assert_eq!(error.span.text(&source), Some(source.as_str()));
    }
}
