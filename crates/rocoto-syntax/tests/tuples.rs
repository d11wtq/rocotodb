// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Tuple literals (§5): `{ … }` where an operand begins, and `tuple { … }`.

mod common;

use common::{parsed, refused};
use rocoto_syntax::ast::{Entry, ExprKind};
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn a_brace_where_an_operand_begins_is_a_tuple() {
    for (source, tree) in [
        (
            "{ sno: s1, status: 20 }",
            "(tuple (: sno s1) (: status 20))",
        ),
        ("{ sno, status: 20 }", "(tuple sno (: status 20))"),
        ("{}", "(tuple)"),
        ("{ a }", "(tuple a)"),
        ("{ ready? }", "(tuple ready?)"),
        ("{ save!: 1 }", "(tuple (: save! 1))"),
        ("{ `a b` }", "(tuple a b)"),
        ("{ ...t, a }", "(tuple (... t) a)"),
        ("{ ... }", "(tuple (...))"),
        ("tuple { sno: s1 }", "(tuple (: sno s1))"),
        ("tuple {}", "(tuple)"),
        // A contextual word in a pun is a name (§5).
        (
            "{ commit, join, except, tuple }",
            "(tuple commit join except tuple)",
        ),
        ("{ a } { a }", "({} (tuple a) a)"),
        ("{ a: 1 }.a + 1", "(+ (.a (tuple (: a 1))) 1)"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_quoted_tuple_is_a_name() {
    // §6.3: a quoted name is always a name, so this projects a variable.
    assert_eq!(parsed("`tuple` { a }"), "({} tuple a)");
    assert_eq!(parsed("tuple"), "tuple");
    assert_eq!(parsed("tuple.a"), "(.a tuple)");
}

#[test]
fn a_tuple_nests_and_spreads() {
    // §7.3: wrapping.
    assert_eq!(
        parsed("r { ... except { sno, sname }, supplier: { sno, sname } }"),
        "({} r (... except sno sname) (: supplier (tuple sno sname)))"
    );
    assert_eq!(parsed("{ ...{ a } }"), "(tuple (... (tuple a)))");
    assert_eq!(parsed("{ ...except { a } }"), "(tuple (... except a))");
}

#[test]
fn a_brace_that_begins_no_tuple_begins_a_block() {
    for (source, tree) in [
        ("{ a + 1 }", "(block (+ a 1))"),
        // A `?` apart from the name is not part of it (§2).
        ("{ a ?? b }", "(block (?? a b))"),
        ("{ 1 }", "(block 1)"),
        ("{ a; }", "(block (; a))"),
        ("{ (a) }", "(block a)"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    for (source, code, at) in [
        ("{ a ? }", "syntax.unexpected_token", "?"),
        ("{ a b }", "syntax.unexpected_token", "b"),
        ("{ a", "syntax.unexpected_end", ""),
        ("{", "syntax.unexpected_end", ""),
        // After `tuple`, it is always a tuple.
        ("tuple { 1 }", "syntax.unexpected_token", "1"),
        ("tuple { a + 1 }", "syntax.unexpected_token", "+"),
        ("tuple {", "syntax.unexpected_end", ""),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn a_span_runs_from_the_first_token_to_the_closing_brace() {
    for source in ["{ a }", "tuple { a }", "{}"] {
        assert_eq!(parse_expr(source).unwrap().span.text(source), Some(source));
    }
    let source = "{ x: 1, ... }";
    let ExprKind::Tuple(t) = &parse_expr(source).unwrap().kind else {
        panic!()
    };
    let Entry::Spread(s) = &t.entries[1] else {
        panic!()
    };
    assert_eq!(s.span.text(source), Some("..."));
}

#[test]
fn nested_tuples_count_towards_the_depth() {
    for (open, close) in [("{ a: ", " }"), ("{ ...", " }"), ("tuple { a: ", " }")] {
        let nested = |n: usize| format!("{}a{}", open.repeat(n), close.repeat(n));
        assert!(parse_expr(&nested(MAX_DEPTH - 1)).is_ok(), "{open}");
        let e = parse_expr(&nested(MAX_DEPTH)).unwrap_err();
        assert_eq!(e.kind, ParseErrorKind::TooDeep, "{open}");
        assert_eq!(
            parse_expr(&nested(100_000)).unwrap_err().kind,
            ParseErrorKind::TooDeep
        );
    }
    // A pun is no expression, so `{ b }` is one deep, as `b` is.
    let n = MAX_DEPTH - 1;
    let puns = format!("{}{{ b }}{}", "{ a: ".repeat(n), " }".repeat(n));
    assert!(parse_expr(&puns).is_ok());
}

#[test]
fn entries_side_by_side_are_not_nested() {
    let entries = vec!["a: { b: (c) }"; 2000].join(", ");
    let e = parse_expr(&format!("{{ {entries} }}")).unwrap();
    assert_eq!(e.children().len(), 2000);
}
