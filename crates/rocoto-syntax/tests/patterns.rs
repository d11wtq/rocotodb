// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Patterns (§6.2): names, `_`, literals, ranges, variants with fields,
//! tuples, `@`, alternatives and parentheses.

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
fn a_literal_matches_a_value_equal_to_it() {
    for (source, tree) in [
        ("20", "20"),
        ("-1", "-1"),
        ("0x1f", "0x1f"),
        ("-2.50", "-2.50"),
        ("1e3", "1e3"),
        ("\"London\"", "(str \"London\")"),
        ("\"\"", "(str)"),
        ("\"a\\tb\"", "(str \"a\\tb\")"),
        ("r\"C:\\temp\"", "(str \"C:\\\\temp\")"),
        ("b\"\\x00\"", "(bytes \"\\0\")"),
        ("br\"x\"", "(bytes \"x\")"),
        ("true", "#true"),
        ("false", "#false"),
        // Quoted, it is a name, which binds (§2).
        ("`true`", "true"),
    ] {
        assert_eq!(parsed_pattern(source), tree, "{source}");
    }
}

#[test]
fn a_range_may_leave_out_one_end() {
    // §6.2: a range pattern is a test, never enumerated.
    for (source, tree) in [
        ("0..<18", "(..< 0 18)"),
        ("1..10", "(.. 1 10)"),
        ("65..", "(.. 65 _)"),
        ("65..<", "(..< 65 _)"),
        ("..0", "(.. _ 0)"),
        ("..<0", "(..< _ 0)"),
        ("-10..-1", "(.. -10 -1)"),
        ("1.5..<2.5", "(..< 1.5 2.5)"),
        ("\"a\"..\"m\"", "(.. (str \"a\") (str \"m\"))"),
        ("0..<18 | 65..", "(| (..< 0 18) (.. 65 _))"),
        ("false..true", "(.. #false #true)"),
        ("a @ 1..", "(@ a (.. 1 _))"),
    ] {
        assert_eq!(parsed_pattern(source), tree, "{source}");
    }
}

#[test]
fn a_variant_s_fields_match_by_position_or_by_name() {
    for (source, tree) in [
        ("some(n)", "(some() n)"),
        ("some(_)", "(some() _)"),
        ("distance::metres(m)", "(distance::metres() m)"),
        ("a(b, 1, \"c\",)", "(a() b 1 (str \"c\"))"),
        ("a()", "(a())"),
        ("some(some(n))", "(some() (some() n))"),
        ("some(a | b)", "(some() (| a b))"),
        (
            "weapon::rifle { caliber, auto: true, ... }",
            "(weapon::rifle{} caliber auto: #true ...)",
        ),
        ("a { b: c | d }", "(a{} b: (| c d))"),
        ("a { ...rest }", "(a{} ...rest)"),
        ("a {}", "(a{})"),
        (
            "a { ready?, `unit price`: 1.. }",
            "(a{} ready? unit price: (.. 1 _))",
        ),
    ] {
        assert_eq!(parsed_pattern(source), tree, "{source}");
    }
}

#[test]
fn a_tuple_pattern_matches_by_attribute() {
    for (source, tree) in [
        ("{ sno, status: 20, ... }", "({} sno status: 20 ...)"),
        ("{}", "({})"),
        ("{ ... }", "({} ...)"),
        ("{ a, ...rest, }", "({} a ...rest)"),
        ("{ t: { u, ... }, ... }", "({} t: ({} u ...) ...)"),
        // A pun binds its field, even one named as a variant is (§6.2).
        ("{ pending }", "({} pending)"),
        ("{ `true` }", "({} true)"),
        ("s @ { a } | {}", "(| (@ s ({} a)) ({}))"),
        ("{ ...`a b` }", "({} ...a b)"),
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
        // A pattern's value must be known, so its string cannot interpolate.
        ("\"a #{b} c\"", "syntax.pattern_interpolation", "#{"),
        ("1..\"#{b}\"", "syntax.pattern_interpolation", "#{"),
        // Only a `-` directly before a number is part of it (§2).
        ("- 1", "syntax.unexpected_token", "-"),
        ("-a", "syntax.unexpected_token", "-"),
        ("1..- 2", "syntax.unexpected_token", "-"),
        ("-", "syntax.unexpected_token", "-"),
        // A range needs an end, and only a literal can be one.
        ("..", "syntax.unexpected_end", ""),
        ("..<", "syntax.unexpected_end", ""),
        ("..a", "syntax.unexpected_token", "a"),
        ("1..a", "syntax.unexpected_token", "a"),
        ("1..2..3", "syntax.unexpected_token", ".."),
        ("1 2", "syntax.unexpected_token", "2"),
        ("1.abs()", "syntax.unexpected_token", "."),
        // Parentheses group patterns, not a range's ends.
        ("1..(2)", "syntax.unexpected_token", "("),
        // At most one `...`, and it comes last.
        ("{ ..., a }", "syntax.unexpected_token", "a"),
        ("{ ...a, ...b }", "syntax.unexpected_token", "..."),
        ("{ ...a b }", "syntax.unexpected_token", "b"),
        ("{ 1 }", "syntax.unexpected_token", "1"),
        // `true` is no name, so it can't be a pun (§6.2).
        ("{ true }", "syntax.unexpected_token", "true"),
        ("true @ a", "syntax.unexpected_token", "@"),
        ("{ a: }", "syntax.unexpected_token", "}"),
        ("{ a b }", "syntax.unexpected_token", "b"),
        ("{ a", "syntax.unexpected_end", ""),
        ("a(b c)", "syntax.unexpected_token", "c"),
        ("a(", "syntax.unexpected_end", ""),
        ("a(,)", "syntax.unexpected_token", ","),
        ("_(a)", "syntax.unexpected_token", "("),
        ("a @ b(", "syntax.unexpected_end", ""),
    ] {
        assert_eq!(refused_pattern(source), (code, at.into()), "{source}");
    }
    let message = |s| parse_pattern(s).unwrap_err().to_string();
    assert_eq!(message("+"), "expected a pattern");
    assert_eq!(
        message("..a"),
        "expected a number, a string, bytes, `true` or `false`"
    );
    assert_eq!(
        message("\"#{a}\""),
        "a string in a pattern cannot interpolate, since its value must be known"
    );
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
    assert_eq!(children(source, &p), ["s @ (a | (b))", "c"]);
    assert_eq!(children(source, &alts[0]), ["a | (b)"]);
    assert_eq!(children(source, &alts[1]), Vec::<&str>::new());
    let source = "(-1..<2) | (\"a\"..) | ..b\"z\"";
    let PatternKind::Or(alts) = parse_pattern(source).unwrap().into_kind() else {
        panic!()
    };
    let spans: Vec<_> = alts.iter().map(|a| a.span.text(source).unwrap()).collect();
    assert_eq!(spans, ["-1..<2", "\"a\"..", "..b\"z\""]);
    let PatternKind::Range {
        start: Some(start),
        end: Some(end),
        ..
    } = &alts[0].kind
    else {
        panic!()
    };
    assert_eq!(start.span.text(source), Some("-1"));
    assert_eq!(end.span.text(source), Some("2"));
    let source = "w::r { c: (1), ...rest } | some((x), y)";
    let p = parse_pattern(source).unwrap();
    let PatternKind::Or(alts) = &p.kind else {
        panic!()
    };
    assert_eq!(alts[0].span.text(source), Some("w::r { c: (1), ...rest }"));
    let PatternKind::Named { fields, .. } = &alts[0].kind else {
        panic!()
    };
    let rest = fields.rest.as_ref().unwrap();
    assert_eq!(rest.span.text(source), Some("...rest"));
    assert_eq!(rest.name.as_ref().unwrap().span.text(source), Some("rest"));
    assert_eq!(fields.fields[0].name.span.text(source), Some("c"));
    assert_eq!(children(source, &alts[0]), ["1"]);
    assert_eq!(alts[1].span.text(source), Some("some((x), y)"));
    assert_eq!(children(source, &alts[1]), ["x", "y"]);
    let source = "{ a, b: c, ... }";
    let p = parse_pattern(source).unwrap();
    assert_eq!(children(source, &p), ["c"]);
    let PatternKind::Tuple(fields) = &p.kind else {
        panic!()
    };
    assert_eq!(fields.rest.as_ref().unwrap().span.text(source), Some("..."));
    let source = "`a b` @ ready?";
    let PatternKind::Bind { name, pattern } = parse_pattern(source).unwrap().into_kind() else {
        panic!()
    };
    assert_eq!(name.span.text(source), Some("`a b`"));
    assert_eq!(pattern.span.text(source), Some("ready?"));
}

/// The text of each pattern directly in `p`.
fn children<'s>(source: &'s str, p: &Pattern) -> Vec<&'s str> {
    p.children()
        .iter()
        .map(|c| c.span.text(source).unwrap())
        .collect()
}

#[test]
fn nested_patterns_count_towards_the_depth() {
    // Each form is as many levels as it says, and the name inside is one
    // more: `(a | …)` is the parentheses and the alternatives.
    for (open, close, levels) in [
        ("(", ")", 1),
        ("a @ ", "", 1),
        ("(a | ", ")", 2),
        ("some(", ")", 1),
        ("a { b: ", " }", 1),
        ("{ b: ", " }", 1),
    ] {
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

#[test]
fn a_range_s_ends_are_a_level_below_it() {
    let bound = |n: usize, leaf: &str| {
        let source = format!("{}{leaf}", "a @ ".repeat(n));
        parse_pattern(&source).map(|_| ()).map_err(|e| e.kind)
    };
    assert_eq!(bound(MAX_DEPTH - 2, "1..2"), Ok(()));
    assert_eq!(bound(MAX_DEPTH - 1, "1..2"), Err(ParseErrorKind::TooDeep));
    // A literal alone is one level, as a name is.
    assert_eq!(bound(MAX_DEPTH - 1, "1"), Ok(()));
}

/// Pattern text, spaced and parenthesised at random.
fn text() -> impl Strategy<Value = String> {
    let name = prop_oneof![
        "x[a-z]?",
        Just("`a b`".to_owned()),
        Just("_".to_owned()),
        Just("ready?".to_owned())
    ];
    let path = (name, prop::option::of("x[a-z]?")).prop_map(|(a, b)| match b {
        Some(b) if a != "_" => format!("{a}::{b}"),
        _ => a,
    });
    let leaf = prop_oneof![
        3 => path,
        1 => Just("true".to_owned()),
        1 => Just("false".to_owned()),
    ];
    leaf.prop_recursive(5, 48, 3, |inner| {
        prop_oneof![
            (inner.clone(), " {0,2}").prop_map(|(p, sp)| format!("({sp}{p}{sp})")),
            ("x[a-z]?", inner.clone()).prop_map(|(n, p)| format!("{n} @ ({p})")),
            ("x[a-z]?", prop::collection::vec(inner.clone(), 0..3))
                .prop_map(|(n, ps)| format!("{n}({})", ps.join(", "))),
            (
                prop::option::of("x[a-z]?"),
                prop::collection::vec(
                    prop_oneof![
                        inner.clone().prop_map(|p| format!("f: {p}")),
                        Just("g".to_owned())
                    ],
                    0..3
                ),
                prop::option::of(prop_oneof![Just("...".to_owned()), Just("...r".to_owned())])
            )
                .prop_map(|(n, fs, rest)| {
                    let fields: Vec<_> = fs.into_iter().chain(rest).collect();
                    format!("{} {{ {} }}", n.unwrap_or_default(), fields.join(", "))
                }),
            (
                "-?[0-9]{1,2}|\"[a-z]\"",
                "\\.\\.<?",
                prop::option::of("-?[0-9]")
            )
                .prop_map(|(a, dots, b)| format!("{a}{dots}{}", b.unwrap_or_default())),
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
