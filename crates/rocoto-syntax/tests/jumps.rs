// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! `break`, `continue` and `return` (§6.3, §10): the prefix forms of the
//! loosest level, whose operand, if they take one, reaches as far to the
//! right as it can.

mod common;

use common::{parsed, refused, script};
use rocoto_ir::Span;
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn break_and_continue_take_no_operand() {
    assert_eq!(parsed("break"), "break");
    assert_eq!(parsed("continue"), "continue");
    assert_eq!(
        script("while a { break; continue }"),
        "(; (while a (block (; break) continue)))"
    );
    // What follows is the next operator's, or an error.
    assert_eq!(parsed("break + 1"), "(+ break 1)");
    assert_eq!(parsed("continue - 1"), "(- continue 1)");
    for (source, at) in [("break x", "x"), ("continue (x)", "("), ("break.f", ".")] {
        assert_eq!(
            refused(source),
            ("syntax.unexpected_token", at.into()),
            "{source}"
        );
    }
}

#[test]
fn return_takes_a_value_if_the_next_token_can_begin_one() {
    for (source, tree) in [
        ("return x", "(return x)"),
        ("return -1", "(return -1)"),
        ("return - 1", "(return (- 1))"),
        ("return (x)", "(return x)"),
        ("return { a }", "(return (tuple a))"),
        ("return { a; }", "(return (block (; a)))"),
        ("return not a", "(return (not a))"),
        ("return if a { b }", "(return (if a (block b)))"),
        ("return return", "(return (return))"),
        ("return $p", "(return $p)"),
        ("return \"s\"", "(return (str \"s\"))"),
        // `join` is a word, so it can begin a name.
        ("return join", "(return join)"),
        // No `+`, `*`, `and` or `is` can.
        ("return + 1", "(+ (return) 1)"),
        ("return and a", "(and (return) a)"),
        ("return is _", "(is (return) _)"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    assert_eq!(script("return;"), "(; (return))");
    assert_eq!(script("{ return }"), "(; (block (return)))");
    assert_eq!(parsed("f(return, a)"), "(call f (return) a)");
    // In a head, a `{` opens the body (§6.1), so begins no value.
    assert_eq!(parsed("if return { a }"), "(if (return) (block a))");
    assert_eq!(parsed("if return x { a }"), "(if (return x) (block a))");
}

#[test]
fn a_return_s_value_reaches_as_far_right_as_it_can() {
    // §6.3: wherever the `return` begins.
    for (source, tree) in [
        ("return a + b * c", "(return (+ a (* b c)))"),
        ("a * return b + c", "(* a (return (+ b c)))"),
        ("a or return b or c", "(or a (return (or b c)))"),
        ("a = return b = c", "(= a (return (= b c)))"),
        ("return x is p and q", "(return (and (is x p) q))"),
        ("- return a + b", "(- (return (+ a b)))"),
        ("not return a", "(not (return a))"),
        ("return return a + b", "(return (return (+ a b)))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    // Brackets end it, as do a `,` and the `{` of a body.
    for (source, tree) in [
        ("(return a) + b", "(+ (return a) b)"),
        ("f(return a, b)", "(call f (return a) b)"),
        (
            "match x { _ => return a, _ => b }",
            "(match x (=> _ (return a)) (=> _ b))",
        ),
        ("while return a { b }", "(while (return a) (block b))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn none_takes_a_postfix_form() {
    for (source, at) in [("return.f", "."), ("break[0]", "["), ("continue.f()", ".")] {
        assert_eq!(
            refused(source),
            ("syntax.unexpected_token", at.into()),
            "{source}"
        );
    }
    assert_eq!(parsed("(return).f"), "(.f (return))");
    assert_eq!(parsed("(break)[0]"), "([] break 0)");
}

#[test]
fn spans_cover_the_keyword_and_the_value() {
    for source in ["break", "continue", "return", "return a + b"] {
        let e = parse_expr(source).unwrap();
        assert_eq!(e.span, Span::new(0, source.len()), "{source}");
    }
    let e = parse_expr("a + return (b)").unwrap();
    let rocoto_syntax::ast::ExprKind::Binary { rhs, .. } = e.into_kind() else {
        panic!()
    };
    assert_eq!(rhs.span, Span::new(4, 14));
}

#[test]
fn a_return_is_a_level_above_its_value() {
    let n = MAX_DEPTH - 1;
    let deep = |k: usize| format!("{}a{}", "(".repeat(k), ")".repeat(k));
    let bound = |form: String| parse_expr(&form).map(|_| ()).map_err(|e| e.kind);
    // `a` in `n - 1` parentheses is `n` deep, and the `return` one more.
    assert_eq!(bound(format!("return {}", deep(n - 1))), Ok(()));
    assert_eq!(
        bound(format!("return {}", deep(n))),
        Err(ParseErrorKind::TooDeep)
    );
    let returns = |k: usize| format!("{}a", "return ".repeat(k));
    assert_eq!(bound(returns(n)), Ok(()));
    assert_eq!(bound(returns(n + 1)), Err(ParseErrorKind::TooDeep));
}

#[test]
fn a_return_is_the_same_tree_only_with_the_same_value() {
    let e = |s| parse_expr(s).unwrap();
    assert!(e("return a").same_tree(&e("return (a)")));
    assert!(!e("return a").same_tree(&e("return b")));
    assert!(!e("return a").same_tree(&e("return")));
    assert!(!e("return").same_tree(&e("break")));
    assert!(!e("break").same_tree(&e("continue")));
    assert!(e("continue").same_tree(&e("(continue)")));
}
