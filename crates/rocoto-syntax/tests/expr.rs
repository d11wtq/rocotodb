// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Operands (§2, §6.3): names, numbers, parameters, `self` and
//! parentheses, what the parser refuses, and the depth limit.

use proptest::prelude::*;
use rocoto_ir::Span;
use rocoto_syntax::ast::{Expr, ExprKind, NumberKind};
use rocoto_syntax::lexer::Radix;
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

/// A tree as text that shows its structure and nothing else.
fn sexp(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Path(p) => p
            .segments
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("::"),
        ExprKind::Number(n) => format!("{}{}", if n.negative { "-" } else { "" }, n.text),
        ExprKind::Param(name) => format!("${}", name.as_str()),
        ExprKind::SelfValue => "self".into(),
    }
}

fn parsed(source: &str) -> String {
    match parse_expr(source) {
        Ok(e) => sexp(&e),
        Err(e) => panic!("{source:?}: {e}"),
    }
}

fn refused(source: &str) -> (&'static str, String) {
    match parse_expr(source) {
        Ok(e) => panic!("{source:?} parsed as {}", sexp(&e)),
        Err(e) => (e.code(), e.span.text(source).unwrap_or_default().to_owned()),
    }
}

#[test]
fn each_operand_parses_as_itself() {
    for (source, tree) in [
        ("email", "email"),
        ("arrow::flint", "arrow::flint"),
        ("a :: b :: c", "a::b::c"),
        ("`Temp (°C)`", "Temp (°C)"),
        ("`type`::`a\\`b`", "type::a`b"),
        ("$limit", "$limit"),
        ("$type", "$type"),
        ("self", "self"),
        ("42", "42"),
        ("1_000", "1_000"),
        ("((a))", "a"),
        // `join`, `left` and `full` are names where an operand begins.
        ("join", "join"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_number_keeps_its_kind_and_its_digits_as_written() {
    for (source, kind) in [
        ("0xff", NumberKind::Int(Radix::Hex)),
        ("0b1010", NumberKind::Int(Radix::Binary)),
        ("12.50", NumberKind::Decimal),
        ("2.5e-3", NumberKind::Float),
    ] {
        let ExprKind::Number(n) = parse_expr(source).unwrap().kind else {
            panic!("{source}")
        };
        assert_eq!((n.kind, n.text.as_str(), n.negative), (kind, source, false));
    }
}

#[test]
fn a_minus_directly_before_a_literal_is_part_of_it() {
    // §2: so `-128` can be an `i8`.
    for (source, tree) in [("-128", "-128"), ("-12.50", "-12.50"), ("(-0xff)", "-0xff")] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    let e = parse_expr("-128").unwrap();
    assert_eq!(e.span, Span::new(0, 4));
}

#[test]
fn a_question_or_bang_directly_after_a_bare_name_is_part_of_it() {
    // §2. A quoted name has it inside its backticks instead.
    for (source, tree) in [
        ("empty?", "empty?"),
        ("save!", "save!"),
        ("std::empty?", "std::empty?"),
        ("a!::b?", "a!::b?"),
        ("$ready?", "$ready?"),
        ("$type!", "$type!"),
        ("`ready?`", "ready?"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    // Only directly: whitespace between them leaves the mark apart.
    for (source, at) in [
        ("a ?", "?"),
        ("empty ?", "?"),
        ("empty\n!", "!"),
        ("$ready ?", "?"),
        ("`a`?", "?"),
        ("a!!", "!"),
        ("$a?!", "!"),
        ("1?", "?"),
    ] {
        assert_eq!(
            refused(source),
            ("syntax.unexpected_token", at.into()),
            "{source}"
        );
    }
    let longest = "a".repeat(rocoto_ir::MAX_NAME_LEN - 1);
    assert_eq!(parsed(&format!("{longest}?")), format!("{longest}?"));
    let source = format!("{longest}a?");
    assert_eq!(refused(&source), ("syntax.name_too_long", source.clone()));
    // A parameter's `$` is not part of its name (§13.1).
    assert_eq!(parsed(&format!("${longest}?")), format!("${longest}?"));
    let source = format!("${longest}a?");
    assert_eq!(refused(&source), ("syntax.name_too_long", source.clone()));
    let e = parse_expr("$ready?").unwrap();
    assert_eq!(e.span, Span::new(0, 7));
    let ExprKind::Param(name) = e.kind else {
        panic!()
    };
    assert_eq!(name.as_str(), "ready?");
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("", "syntax.unexpected_end", ""),
        ("(a", "syntax.unexpected_end", ""),
        ("()", "syntax.unexpected_token", ")"),
        ("(a b)", "syntax.unexpected_token", "b"),
        ("a b", "syntax.unexpected_token", "b"),
        ("a::", "syntax.unexpected_end", ""),
        ("a::1", "syntax.unexpected_token", "1"),
        ("- 1", "syntax.unexpected_token", "1"),
        ("-a", "syntax.unexpected_token", "a"),
        ("-", "syntax.unexpected_end", ""),
        ("\"s\"", "syntax.unexpected_token", "\""),
        ("'x", "syntax.unexpected_token", "'x"),
        ("1x", "syntax.invalid_number", "1x"),
        ("(%", "syntax.unexpected_character", "%"),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn a_span_leaves_out_the_parentheses_around_it() {
    let e = parse_expr("( (a::b) )").unwrap();
    assert_eq!(e.span, Span::new(3, 7));
}

#[test]
fn parentheses_may_nest_as_deep_as_max_depth_and_no_deeper() {
    // §6.3: `((a))` is 3 deep.
    let nested = |n: usize| format!("{}a{}", "(".repeat(n), ")".repeat(n));
    assert!(parse_expr(&nested(MAX_DEPTH - 1)).is_ok());
    let e = parse_expr(&nested(MAX_DEPTH)).unwrap_err();
    assert_eq!(e.kind, ParseErrorKind::TooDeep);
    assert_eq!(e.span, Span::new(0, 1));
}

#[test]
fn a_very_deep_script_is_refused_without_overflowing_the_stack() {
    let source = "(".repeat(1_000_000);
    assert_eq!(parse_expr(&source).unwrap_err().code(), "syntax.too_deep");
}

/// An operand, as text, perhaps in parentheses.
fn operand() -> impl Strategy<Value = String> {
    let leaf = prop_oneof![
        "[a-z][a-z0-9_]{0,3}[?!]?",
        "`[a-z]( [a-z]{1,2})?`",
        "\\$[a-z]{1,3}[?!]?",
        "-?(0|[1-9][0-9]{0,3}|0x[0-9a-f]{1,3}|[0-9]\\.[0-9]{1,2}|[0-9]e[0-9])",
        Just("self".to_owned()),
        "[a-z]{1,3} ?:: ?[a-z]{1,3}",
    ]
    .prop_filter("keywords are not names", |s| {
        s.split("::").all(|word| {
            let word = word.trim().trim_end_matches(['?', '!']);
            rocoto_syntax::lexer::Keyword::from_text(word).is_none()
        })
    });
    (leaf, 0..4usize, " {0,2}")
        .prop_map(|(leaf, n, sp)| format!("{}{leaf}{}", format!("({sp}").repeat(n), ")".repeat(n)))
}

proptest! {
    #[test]
    fn an_operand_s_span_is_its_text_without_parentheses(source in operand()) {
        let e = parse_expr(&source).unwrap_or_else(|err| panic!("{source:?}: {err}"));
        let text = e.span.text(&source).unwrap();
        prop_assert_eq!(text.trim_matches(['(', ')', ' ']), text);
        let again = parse_expr(text).unwrap();
        prop_assert_eq!(sexp(&again), sexp(&e));
    }

    #[test]
    fn any_tokens_parse_or_are_refused_with_a_span_in_the_script(
        source in "[a-c1 ()?!:$`-]{0,30}",
    ) {
        match parse_expr(&source) {
            Ok(e) => prop_assert!(e.span.text(&source).is_some()),
            Err(e) => prop_assert!(e.span.text(&source).is_some()),
        }
    }
}
