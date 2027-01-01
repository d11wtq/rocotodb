// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Patterns (§6.2): names, `_`, `@`, alternatives and parentheses.

mod common;

use common::{parsed_pattern, refused_pattern};
use proptest::prelude::*;
use rocoto_syntax::ast::{Pattern, PatternKind};
use rocoto_syntax::parse_pattern;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn a_pattern_is_a_name_a_path_or_anything() {
    for (source, tree) in [
        ("_", "_"),
        ("n", "n"),
        ("order_status::shipped", "order_status::shipped"),
        // A `?` or `!` directly after a name is part of it, as in an
        // expression (§2).
        ("ready?", "ready?"),
        ("a::save!", "a::save!"),
        // A quoted name is a name, so `` `_` `` binds a variable (§6.2).
        ("`_`", "_"),
        ("`unit price`", "unit price"),
        // Contextual words are names here.
        ("tuple", "tuple"),
        ("(((a)))", "a"),
    ] {
        assert_eq!(parsed_pattern(source), tree, "{source}");
    }
}

#[test]
fn at_binds_more_tightly_than_a_pipe() {
    for (source, tree) in [
        ("a | b", "(| a b)"),
        ("a | b | c", "(| a b c)"),
        ("s @ shipped", "(@ s shipped)"),
        ("s @ a | b", "(| (@ s a) b)"),
        ("s @ (a | b)", "(@ s (| a b))"),
        ("a | s @ b", "(| a (@ s b))"),
        ("a @ b @ c", "(@ a (@ b c))"),
        ("s @ _", "(@ s _)"),
        ("`a b` @ x::y", "(@ a b x::y)"),
        // Parentheses group, so `(a | b) | c` keeps its inner alternatives.
        ("(a | b) | c", "(| (| a b) c)"),
    ] {
        assert_eq!(parsed_pattern(source), tree, "{source}");
    }
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("", "syntax.unexpected_end", ""),
        ("1", "syntax.unexpected_token", "1"),
        ("a |", "syntax.unexpected_end", ""),
        ("a | | b", "syntax.unexpected_token", "|"),
        ("| a", "syntax.unexpected_token", "|"),
        ("a @", "syntax.unexpected_end", ""),
        ("_ @ a", "syntax.unexpected_token", "@"),
        // Only a name binds: a path is a variant or a constant.
        ("a::b @ c", "syntax.unexpected_token", "@"),
        ("(a", "syntax.unexpected_end", ""),
        ("()", "syntax.unexpected_token", ")"),
        ("a b", "syntax.unexpected_token", "b"),
        ("a::", "syntax.unexpected_end", ""),
        ("a @ b %", "syntax.unexpected_character", "%"),
    ] {
        assert_eq!(refused_pattern(source), (code, at.into()), "{source}");
    }
    let message = |s| parse_pattern(s).unwrap_err().to_string();
    assert_eq!(message("1"), "expected a pattern");
}

#[test]
fn spans_run_over_the_pattern_without_its_parentheses() {
    let source = "(s @ (a | (b))) | c";
    let p = parse_pattern(source).unwrap();
    assert_eq!(p.span.text(source), Some(source));
    let PatternKind::Or(alts) = &p.kind else {
        panic!()
    };
    assert_eq!(alts[0].span.text(source), Some("s @ (a | (b))"));
    let PatternKind::Bind { name, pattern } = &alts[0].kind else {
        panic!()
    };
    assert_eq!(name.span.text(source), Some("s"));
    assert_eq!(pattern.span.text(source), Some("a | (b)"));
    let children = |p: &Pattern| -> Vec<_> {
        p.children()
            .iter()
            .map(|c| c.span.text(source).unwrap())
            .collect()
    };
    assert_eq!(children(&p), ["s @ (a | (b))", "c"]);
    assert_eq!(children(&alts[0]), ["a | (b)"]);
    assert_eq!(children(&alts[1]), Vec::<&str>::new());
    let source = "`a b` @ ready?";
    let PatternKind::Bind { name, pattern } = parse_pattern(source).unwrap().kind else {
        panic!()
    };
    assert_eq!(name.span.text(source), Some("`a b`"));
    assert_eq!(pattern.span.text(source), Some("ready?"));
}

#[test]
fn nested_patterns_count_towards_the_depth() {
    // Each form is as many levels as it says, and the name inside is one
    // more: `(a | …)` is the parentheses and the alternatives.
    for (open, close, levels) in [("(", ")", 1), ("a @ ", "", 1), ("(a | ", ")", 2)] {
        let nested = |n: usize| format!("{}x{}", open.repeat(n), close.repeat(n));
        let depth = |n| parse_pattern(&nested(n)).map(|_| ()).map_err(|e| e.kind);
        let most = (MAX_DEPTH - 1) / levels;
        assert_eq!(depth(most), Ok(()), "{open}{close}");
        assert_eq!(
            depth(most + 1),
            Err(ParseErrorKind::TooDeep),
            "{open}{close}"
        );
        // The limit is found on the way in, so nothing after it is read:
        // not even a character the lexer refuses.
        let deep = format!("{}x %", open.repeat(100_000));
        let error = parse_pattern(&deep).map(|_| ()).map_err(|e| e.kind);
        assert_eq!(error, Err(ParseErrorKind::TooDeep), "{open}");
    }
}

/// Pattern text, spaced and parenthesised at random.
fn text() -> impl Strategy<Value = String> {
    let name = prop_oneof![
        "x[a-z]?",
        Just("`a b`".to_owned()),
        Just("_".to_owned()),
        Just("ready?".to_owned())
    ];
    let leaf = (name, prop::option::of("x[a-z]?")).prop_map(|(a, b)| match b {
        Some(b) if a != "_" => format!("{a}::{b}"),
        _ => a,
    });
    leaf.prop_recursive(5, 48, 3, |inner| {
        prop_oneof![
            (inner.clone(), " {0,2}").prop_map(|(p, sp)| format!("({sp}{p}{sp})")),
            ("x[a-z]?", inner.clone()).prop_map(|(n, p)| format!("{n} @ ({p})")),
            prop::collection::vec(inner, 2..4).prop_map(|alts| alts.join(" | ")),
        ]
    })
}

/// Checks that `p`'s span, and each pattern's under it, is text that
/// parses as that pattern.
fn spans_parse_as_their_patterns(source: &str, p: &Pattern) -> Result<(), TestCaseError> {
    let text = p.span.text(source).unwrap();
    let again = parse_pattern(text).map_err(|e| TestCaseError::fail(format!("{text:?}: {e}")))?;
    prop_assert!(again.same_tree(p), "{:?} in {:?}", text, source);
    for child in p.children() {
        spans_parse_as_their_patterns(source, child)?;
    }
    Ok(())
}

proptest! {
    #[test]
    fn each_span_is_text_that_parses_as_its_pattern(source in text()) {
        let p = parse_pattern(&source).map_err(|e| TestCaseError::fail(format!("{source:?}: {e}")))?;
        spans_parse_as_their_patterns(&source, &p)?;
    }
}
