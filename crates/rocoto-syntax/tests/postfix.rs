// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The postfix forms (§6, §6.3 level 1): fields, calls, method calls and
//! indexing, which bind most tightly of all.

mod common;

use common::{parsed, refused};
use rocoto_syntax::ast::ExprKind;
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn postfix_forms_apply_left_to_right_to_what_is_directly_before_them() {
    for (source, tree) in [
        ("t.sno", "(.sno t)"),
        ("t.sno()", "(.sno() t)"),
        ("f()", "(call f)"),
        ("f(a)", "(call f a)"),
        ("f(a, b + c)", "(call f a (+ b c))"),
        ("xs[i + 1]", "([] xs (+ i 1))"),
        ("a.b(c)[0].d", "(.d ([] (.b() a c) 0))"),
        ("f(a)(b)", "(call (call f a) b)"),
        ("arrow::flint(x)", "(call arrow::flint x)"),
        ("(a + b).c", "(.c (+ a b))"),
        ("a + b.c * d[0]", "(+ a (* (.c b) ([] d 0)))"),
        ("x.empty?()", "(.empty?() x)"),
        ("x.`where`", "(.where x)"),
        ("x.type", "(.type x)"),
        ("$p.f + self.g", "(+ (.f $p) (.g self))"),
        ("f (a) . b", "(.b (call f a))"),
        ("f(not a, b ?? c)", "(call f (not a) (?? b c))"),
        ("xs[a = (not b)]", "([] xs (= a (not b)))"),
        ("1.abs()", "(.abs() 1)"),
        ("0xff.abs()", "(.abs() 0xff)"),
        ("1.5.round()", "(.round() 1.5)"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_minus_before_a_literal_is_the_literal_s_but_before_a_name_negates_the_whole() {
    // §6.3: `-1.abs()` calls `abs` on `-1`, while `-x.abs()` is `-(x.abs())`.
    assert_eq!(parsed("-1.abs()"), "(.abs() -1)");
    assert_eq!(parsed("-x.abs()"), "(- (.abs() x))");
    assert_eq!(parsed("- 1.abs()"), "(- (.abs() 1))");
    assert_eq!(parsed("not a.b"), "(not (.b a))");
}

#[test]
fn an_argument_list_may_end_with_a_comma() {
    assert_eq!(parsed("f(a,)"), "(call f a)");
    assert_eq!(parsed("x.m(a, b,)"), "(.m() x a b)");
    assert_eq!(refused("f(,)"), ("syntax.unexpected_token", ",".into()));
    assert_eq!(refused("f(a,,)"), ("syntax.unexpected_token", ",".into()));
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("f(a b)", "syntax.unexpected_token", "b"),
        ("f(a", "syntax.unexpected_end", ""),
        ("f(", "syntax.unexpected_end", ""),
        ("a.", "syntax.unexpected_end", ""),
        ("a.1", "syntax.unexpected_token", "1"),
        ("a.(b)", "syntax.unexpected_token", "("),
        ("a.$b", "syntax.unexpected_token", "$b"),
        ("a[1", "syntax.unexpected_end", ""),
        ("a[1)", "syntax.unexpected_token", ")"),
        ("a[]", "syntax.unexpected_token", "]"),
        ("a.b ?", "syntax.unexpected_token", "?"),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
    let e = parse_expr("f(a b)").unwrap_err();
    assert_eq!(e.to_string(), "expected `,` or `)`");
}

#[test]
fn a_span_runs_from_the_base_to_the_closing_token() {
    let source = "(a).f(b)[c].d";
    let e = parse_expr(source).unwrap();
    assert_eq!(e.span.text(source), Some(source));
    let ExprKind::Field(f) = &e.kind else {
        panic!()
    };
    assert_eq!(f.field.span.text(source), Some("d"));
    assert_eq!(f.base.span.text(source), Some("(a).f(b)[c]"));
    let ExprKind::MethodCall(m) = &parse_expr("x.empty?()").unwrap().kind else {
        panic!()
    };
    assert_eq!(m.method.span.text("x.empty?()"), Some("empty?"));
}

#[test]
fn a_chain_is_as_deep_as_it_is_long() {
    let chain = |n: usize| format!("a{}", ".b".repeat(n));
    assert!(parse_expr(&chain(MAX_DEPTH - 1)).is_ok());
    let source = chain(MAX_DEPTH);
    let e = parse_expr(&source).unwrap_err();
    assert_eq!(e.kind, ParseErrorKind::TooDeep);
    assert_eq!(e.span.start(), source.len() - 2);
    let calls = |n: usize| format!("f{}", "()".repeat(n));
    assert!(parse_expr(&calls(MAX_DEPTH - 1)).is_ok());
    assert_eq!(
        parse_expr(&calls(MAX_DEPTH)).unwrap_err().kind,
        ParseErrorKind::TooDeep
    );
}

#[test]
fn nested_arguments_and_indexes_count_towards_the_depth() {
    for (open, close) in [("f(", ")"), ("a[", "]"), ("x.m(", ")")] {
        let nested = |n: usize| format!("{}a{}", open.repeat(n), close.repeat(n));
        assert!(parse_expr(&nested(MAX_DEPTH - 1)).is_ok(), "{open}");
        let e = parse_expr(&nested(MAX_DEPTH)).unwrap_err();
        assert_eq!(e.kind, ParseErrorKind::TooDeep, "{open}");
        assert_eq!(
            parse_expr(&nested(100_000)).unwrap_err().kind,
            ParseErrorKind::TooDeep
        );
    }
}

#[test]
fn calls_side_by_side_are_not_nested() {
    // Leaving an argument list gives its level back.
    let calls = vec!["f(a)"; 2000].join(", ");
    assert!(parse_expr(&format!("g({calls})")).is_ok());
}

#[test]
fn arguments_side_by_side_are_not_nested() {
    let args = vec!["(a)"; 2000].join(", ");
    let e = parse_expr(&format!("f({args})")).unwrap();
    assert_eq!(e.children().len(), 2001);
}
