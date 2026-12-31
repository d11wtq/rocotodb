// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The brace form: projection, extension and removal (§7.2), which binds
//! as tightly as the other postfix forms.

mod common;

use common::{parsed, refused};
use rocoto_syntax::ast::{Entry, ExprKind};
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn a_brace_form_applies_to_what_is_directly_before_it() {
    for (source, tree) in [
        // §7.2
        ("s { sno, city }", "({} s sno city)"),
        (
            "s { ..., doubled: status * 2 }",
            "({} s (...) (: doubled (* status 2)))",
        ),
        ("s { ... except { status } }", "({} s (... except status))"),
        (
            "s { ... except { bar }, foo: bar * 2 }",
            "({} s (... except bar) (: foo (* bar 2)))",
        ),
        // §7.3
        (
            "r { ... except { supplier }, ...supplier }",
            "({} r (... except supplier) (... supplier))",
        ),
        // Level 1 of §6.3, left to right.
        ("s join sp { qty }", "(join s ({} sp qty))"),
        ("(s join sp) { qty }", "({} (join s sp) qty)"),
        ("t { a }.a", "(.a ({} t a))"),
        ("t.u { a }", "({} (.u t) a)"),
        ("f(x) { a } { }", "({} ({} (call f x) a))"),
        ("-t { a }", "(- ({} t a))"),
        ("s {}", "({} s)"),
        ("s { a, }", "({} s a)"),
        ("s { a: 1, b: x ?? 0, }", "({} s (: a 1) (: b (?? x 0)))"),
        (
            "s { `Temp (°C)`: temp, ready? }",
            "({} s (: Temp (°C) temp) ready?)",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_spread_takes_an_operand() {
    for (source, tree) in [
        ("s { ...t.supplier }", "({} s (... (.supplier t)))"),
        ("s { ...f(x) { a } }", "({} s (... ({} (call f x) a)))"),
        ("s { ...(a ?? b) }", "({} s (... (?? a b)))"),
        ("s { ...-x }", "({} s (... (- x)))"),
        ("s { ...s except { a } }", "({} s (... s except a))"),
        ("s { ...s except { a, b, } }", "({} s (... s except a b))"),
        // After `...`, `except {` leaves names out; quoted, it is a name.
        ("s { ...except { a } }", "({} s (... except a))"),
        ("s { ...`except` { a } }", "({} s (... ({} except a)))"),
        ("s { ...except }", "({} s (... except))"),
        (
            "s { ...except except { a } }",
            "({} s (... except except a))",
        ),
        ("s { ...except.a }", "({} s (... (.a except)))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("s { a b }", "syntax.unexpected_token", "b"),
        ("s { a + 1 }", "syntax.unexpected_token", "+"),
        ("s { 1 }", "syntax.unexpected_token", "1"),
        ("s { , }", "syntax.unexpected_token", ","),
        ("s { a,, }", "syntax.unexpected_token", ","),
        ("s { a: }", "syntax.unexpected_token", "}"),
        ("s { a", "syntax.unexpected_end", ""),
        ("s {", "syntax.unexpected_end", ""),
        ("s { where }", "syntax.unexpected_token", "where"),
        ("s { ...a + b }", "syntax.unexpected_token", "+"),
        ("s { ...not a }", "syntax.unexpected_token", "not"),
        ("s { ... except {", "syntax.unexpected_end", ""),
        ("s { ... except { 1 } }", "syntax.unexpected_token", "1"),
        // The error at `1` comes first, not the one at `%` after it.
        ("s { ...a 1 % }", "syntax.unexpected_token", "1"),
        (
            "s { ... except { a } except { b } }",
            "syntax.unexpected_token",
            "except",
        ),
        ("s { ...", "syntax.unexpected_end", ""),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
    assert_eq!(
        parse_expr("s { 1 }").unwrap_err().to_string(),
        "expected a name or `...`"
    );
    assert_eq!(
        parse_expr("s { a b }").unwrap_err().to_string(),
        "expected `,` or `}`"
    );
}

#[test]
fn spans_run_from_the_first_token_to_the_closing_brace() {
    let source = "(s).t { a: x, ...u except { b } }";
    let e = parse_expr(source).unwrap();
    assert_eq!(e.span.text(source), Some(source));
    let ExprKind::BraceForm(b) = &e.kind else {
        panic!()
    };
    assert_eq!(b.base.span.text(source), Some("(s).t"));
    let Entry::Spread(spread) = &b.entries[1] else {
        panic!()
    };
    assert_eq!(spread.span.text(source), Some("...u except { b }"));
    assert_eq!(spread.except[0].span.text(source), Some("b"));
    for (source, spread) in [
        ("s { ... }", "..."),
        ("s { ...t }", "...t"),
        ("s { ...(t) }", "...(t)"),
    ] {
        let e = parse_expr(source).unwrap();
        assert_eq!(e.span.text(source), Some(source));
        let ExprKind::BraceForm(t) = &e.kind else {
            panic!()
        };
        let Entry::Spread(s) = &t.entries[0] else {
            panic!()
        };
        assert_eq!(s.span.text(source), Some(spread), "{source}");
    }
}

#[test]
fn nested_entries_count_towards_the_depth() {
    for (open, close) in [("s { a: ", " }"), ("s { ...", " }")] {
        let nested = |n: usize| format!("{}a{}", open.repeat(n), close.repeat(n));
        assert!(parse_expr(&nested(MAX_DEPTH - 1)).is_ok(), "{open}");
        let e = parse_expr(&nested(MAX_DEPTH)).unwrap_err();
        assert_eq!(e.kind, ParseErrorKind::TooDeep, "{open}");
        assert_eq!(
            parse_expr(&nested(100_000)).unwrap_err().kind,
            ParseErrorKind::TooDeep
        );
    }
    let chain = |n: usize| format!("s{}", " { a }".repeat(n));
    assert!(parse_expr(&chain(MAX_DEPTH - 1)).is_ok());
    assert_eq!(
        parse_expr(&chain(MAX_DEPTH)).unwrap_err().kind,
        ParseErrorKind::TooDeep
    );
}

#[test]
fn entries_side_by_side_are_not_nested() {
    let entries = vec!["a: s { b: (c) }"; 2000].join(", ");
    let e = parse_expr(&format!("s {{ {entries} }}")).unwrap();
    assert_eq!(e.children().len(), 2001);
    let spreads = vec!["...s except { a }"; 2000].join(", ");
    assert!(parse_expr(&format!("s {{ {spreads} }}")).is_ok());
}
