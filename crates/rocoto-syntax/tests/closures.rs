// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Closures (§10): `|p, q: T| e`, whose parameters are patterns, perhaps
//! typed, and whose body reaches as far to the right as it can (§6.3).

mod common;

use common::{parsed, refused};
use rocoto_ir::Span;
use rocoto_syntax::ast::ExprKind;
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn a_closure_has_parameters_and_a_body() {
    for (source, tree) in [
        ("|x| x * 2", "(|| x (* x 2))"),
        ("|acc, x| acc + x", "(|| acc x (+ acc x))"),
        ("|x,| x", "(|| x x)"),
        // `||` is two `|`s.
        ("|| 0", "(|| 0)"),
        ("| | 0", "(|| 0)"),
        ("|x: i32| x", "(|| (x: i32) x)"),
        ("|x: fn(i32) -> i32, y| x", "(|| (x: (fn i32 -> i32)) y x)"),
        ("|x: i32?| x", "(|| (x: (? i32)) x)"),
        // §10: a parameter is a pattern, which the checker, not the
        // parser, makes sure every argument matches.
        ("|{ qty, ... }| qty * 2", "(|| ({} qty ...) (* qty 2))"),
        ("|_| 1", "(|| _ 1)"),
        ("|x @ { a, ... }| a", "(|| (@ x ({} a ...)) a)"),
        ("|some(x)| x", "(|| (some() x) x)"),
        ("|(a | b)| e", "(|| (| a b) e)"),
        // A `|` outside parentheses ends the parameters.
        ("|a | b| e", "(|| a (| b e))"),
        // `{ x }` is a tuple, as everywhere (§5).
        ("|x| { x }", "(|| x (tuple x))"),
        ("|x| { x; }", "(|| x (block (; x)))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn the_body_reaches_as_far_right_as_it_can() {
    for (source, tree) in [
        ("a + |x| x * 2", "(+ a (|| x (* x 2)))"),
        ("a | |x| x | y", "(| a (|| x (| x y)))"),
        ("|x| |y| x + y", "(|| x (|| y (+ x y)))"),
        ("|x| return x + 1", "(|| x (return (+ x 1)))"),
        ("(|x| x) + 1", "(+ (|| x x) 1)"),
        ("f(|x| x, y)", "(call f (|| x x) y)"),
        ("a.map(|x| x + 1).f", "(.f (.map() a (|| x (+ x 1))))"),
        (
            "match a { _ => |x| x, _ => b }",
            "(match a (=> _ (|| x x)) (=> _ b))",
        ),
        ("if |x| x { a }", "(if (|| x x) (block a))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn the_parameters_are_out_of_a_head() {
    // §6.1: they are between `|`s, so a `{` after a path is its fields.
    assert_eq!(
        parsed("if |w { a }| a { b }"),
        "(if (|| (w{} a) a) (block b))"
    );
    assert_eq!(
        parsed("if |x: tuple { a: i32 }| x { b }"),
        "(if (|| (x: (tuple a: i32)) x) (block b))"
    );
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("|x", "syntax.unexpected_end", ""),
        ("|x|", "syntax.unexpected_end", ""),
        ("|,| x", "syntax.unexpected_token", ","),
        ("|x y| z", "syntax.unexpected_token", "y"),
        ("|x: | y", "syntax.unexpected_token", "|"),
        ("|x:| y", "syntax.unexpected_token", "|"),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn spans_run_from_the_first_bar_to_the_end_of_the_body() {
    let source = "|a, b: i32| a + b";
    let e = parse_expr(source).unwrap();
    assert_eq!(e.span, Span::new(0, source.len()));
    let ExprKind::Closure(c) = e.into_kind() else {
        panic!()
    };
    let texts: Vec<_> = [
        c.params[0].pattern.span,
        c.params[1].pattern.span,
        c.body.span,
    ]
    .iter()
    .map(|s| s.text(source).unwrap())
    .collect();
    assert_eq!(texts, ["a", "b", "a + b"]);
}

#[test]
fn a_closure_is_a_level_above_its_parts() {
    let n = MAX_DEPTH - 1;
    let deep = |k: usize| format!("{}a{}", "(".repeat(k), ")".repeat(k));
    let bound = |form: String| parse_expr(&form).map(|_| ()).map_err(|e| e.kind);
    // `a` in `n - 1` parentheses is `n` deep, and the closure one more.
    for form in ["|X| b", "|x| X", "|x, X| b"] {
        assert_eq!(bound(form.replace('X', &deep(n - 1))), Ok(()), "{form}");
        assert_eq!(
            bound(form.replace('X', &deep(n))),
            Err(ParseErrorKind::TooDeep),
            "{form}"
        );
    }
    let typed = |k: usize| format!("|x: {}a{}| b", "(".repeat(k), ")".repeat(k));
    assert_eq!(bound(typed(n - 1)), Ok(()));
    assert_eq!(bound(typed(n)), Err(ParseErrorKind::TooDeep));
}

#[test]
fn a_closure_is_the_same_tree_only_with_the_same_parameters() {
    let e = |s| parse_expr(s).unwrap();
    let c = e("|a, b: i32| a");
    assert!(c.same_tree(&e("|(a), b: (i32)| (a)")));
    assert!(!c.same_tree(&e("|a, c: i32| a")));
    assert!(!c.same_tree(&e("|a, b: i64| a")));
    assert!(!c.same_tree(&e("|a, b| a")));
    assert!(!e("|a, b| a").same_tree(&c));
    assert!(!c.same_tree(&e("|a| a")));
    assert!(!c.same_tree(&e("|a, b: i32| b")));
}
