// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! `x is p` (§6.2): a comparison whose right side is a pattern, which
//! reaches as far as a pattern can, and in a head stops at the body.

mod common;

use common::{parsed, refused};
use rocoto_ir::Span;
use rocoto_syntax::ast::ExprKind;
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn is_tests_a_value_against_a_pattern() {
    for (source, tree) in [
        ("x is some(n)", "(is x (some() n))"),
        ("x is _", "(is x _)"),
        ("x is pending | shipped", "(is x (| pending shipped))"),
        ("x is s @ (a | b)", "(is x (@ s (| a b)))"),
        ("x is w::r { a, ... }", "(is x (w::r{} a ...))"),
        ("t is { sno, ... }", "(is t ({} sno ...))"),
        ("age is 0..<18", "(is age (..< 0 18))"),
        ("done is true", "(is done #true)"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn is_binds_as_a_comparison_does() {
    // §6.3: `is` is at the comparisons' level, and a pattern reaches as
    // far as a pattern can, so `and` and `or` end it (§6.2).
    for (source, tree) in [
        ("x is some(n) and n > 0", "(and (is x (some() n)) (> n 0))"),
        ("x is a or y is b", "(or (is x a) (is y b))"),
        ("not x is some(_)", "(not (is x (some() _)))"),
        ("a + b is 1..<3", "(is (+ a b) (..< 1 3))"),
        ("a ?? b is c", "(is (?? a b) c)"),
        ("t.status is shipped", "(is (.status t) shipped)"),
        ("(x is a) = b", "(= (is x a) b)"),
        ("f(x is a)", "(call f (is x a))"),
        ("{ x is a }.f", "(.f (block (is x a)))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn is_chains_with_no_comparison() {
    for (source, at) in [
        ("a = b is c", "is"),
        ("a is b = c", "="),
        ("a is b is c", "is"),
        ("a < b is c", "is"),
        ("a is b < c", "<"),
    ] {
        assert_eq!(
            refused(source),
            ("syntax.chained_operator", at.into()),
            "{source}"
        );
    }
    // Nor does a tighter operator take it, once its pattern has ended.
    for (source, at) in [
        ("x is 1 + 2", "+"),
        ("x is a - 1", "-"),
        ("x is a * b", "*"),
        ("x is a ?? b", "??"),
        ("x is a join b", "join"),
        ("x is a =~ b", "=~"),
    ] {
        assert_eq!(
            refused(source),
            ("syntax.unexpected_token", at.into()),
            "{source}"
        );
    }
    assert_eq!(
        parse_expr("x is 1 + 2").unwrap_err().kind,
        ParseErrorKind::AfterPattern
    );
    assert_eq!(parsed("(x is a) + 1"), "(+ (is x a) 1)");
    let message = parse_expr("a = b is c").unwrap_err().to_string();
    assert_eq!(
        message,
        "`is` and the comparisons do not chain; join the two with `and`, or add parentheses"
    );
    assert_eq!(
        parse_expr("a is b < c").unwrap_err().kind,
        ParseErrorKind::ChainedIs
    );
}

#[test]
fn in_a_head_a_brace_after_a_path_opens_the_body() {
    // §6.1: so named fields need parentheses there, and a pattern that
    // begins with `{` needs none.
    for (source, tree) in [
        (
            "if w is arrow::flint { a }",
            "(if (is w arrow::flint) (block a))",
        ),
        (
            "if w is (weapon::rifle { caliber, ... }) { a }",
            "(if (is w (weapon::rifle{} caliber ...)) (block a))",
        ),
        (
            "if t is { sno, ... } { a }",
            "(if (is t ({} sno ...)) (block a))",
        ),
        (
            "if t is { a: w { b } } { c }",
            "(if (is t ({} a: (w{} b))) (block c))",
        ),
        (
            "if x is some(w { b }) { c }",
            "(if (is x (some() (w{} b))) (block c))",
        ),
        ("if x is s @ w { a }", "(if (is x (@ s w)) (block a))"),
        ("if x is a | b { c }", "(if (is x (| a b)) (block c))"),
        (
            "if x is (a | w { b }) { c }",
            "(if (is x (| a (w{} b))) (block c))",
        ),
        (
            "while x is some(_) { a; }",
            "(while (is x (some() _)) (block (; a)))",
        ),
        ("if x is 1..<2 { a }", "(if (is x (..< 1 2)) (block a))"),
        // Out of the head, named fields are back.
        ("f(x is a { b })", "(call f (is x (a{} b)))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    // Without them, the fields are the body, a block, and `,` ends no
    // statement.
    assert_eq!(
        refused("if w is weapon::rifle { caliber, ... } { a }"),
        ("syntax.unexpected_token", ",".into())
    );
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("x is", "syntax.unexpected_end", ""),
        ("x is +", "syntax.unexpected_token", "+"),
        ("is a", "syntax.unexpected_token", "is"),
        ("x is a b", "syntax.unexpected_token", "b"),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn an_is_spans_its_value_and_its_pattern() {
    let source = "(t.a) is some(n) and b";
    let e = parse_expr(source).unwrap();
    let ExprKind::Binary { lhs, .. } = e.into_kind() else {
        panic!()
    };
    assert_eq!(lhs.span, Span::new(0, 16));
    let ExprKind::Is { value, pattern } = lhs.into_kind() else {
        panic!()
    };
    assert_eq!(value.span.text(source), Some("t.a"));
    assert_eq!(pattern.span.text(source), Some("some(n)"));
}

#[test]
fn an_is_is_a_level_above_its_value_and_its_pattern() {
    let n = MAX_DEPTH - 1;
    let bound = |form: String| parse_expr(&form).map(|_| ()).map_err(|e| e.kind);
    // `a` in `n - 1` parentheses is `n` deep, and the `is` one more.
    let value = |k: usize| format!("{}a{} is b", "(".repeat(k), ")".repeat(k));
    assert_eq!(bound(value(n - 1)), Ok(()));
    assert_eq!(bound(value(n)), Err(ParseErrorKind::TooDeep));
    let pattern = |k: usize| format!("x is {}b{}", "(".repeat(k), ")".repeat(k));
    assert_eq!(bound(pattern(n - 1)), Ok(()));
    assert_eq!(bound(pattern(n)), Err(ParseErrorKind::TooDeep));
    // The parser counts the `is` as a level on the way in, so a script
    // too deep stops at the first pattern that is a level too many.
    let source = format!("{}x is (b){}", "(".repeat(n), ")".repeat(n));
    let e = parse_expr(&source).unwrap_err();
    assert_eq!(e.kind, ParseErrorKind::TooDeep);
    assert_eq!(e.span, Span::new(n + 5, n + 6), "{source}");
}

#[test]
fn an_is_is_the_same_tree_only_with_the_same_pattern() {
    let is = |s| parse_expr(s).unwrap();
    assert!(is("x is a | b").same_tree(&is("(x) is ((a) | b)")));
    assert!(!is("x is a").same_tree(&is("x is b")));
    assert!(!is("x is a").same_tree(&is("y is a")));
}
