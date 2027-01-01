// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Scripts and assignment (§10, "Statements"; §13): how each statement
//! of a script ends, and what may be assigned to.

mod common;

use common::{refused, refused_script, script};
use rocoto_syntax::ast::StmtKind;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};
use rocoto_syntax::{parse_expr, parse_script};

#[test]
fn a_script_is_statements_separated_by_semicolons() {
    for (source, stmts) in [
        ("", ""),
        ("a", "(; a)"),
        ("a;", "(; a)"),
        ("a; b", "(; a) (; b)"),
        ("a; b;", "(; a) (; b)"),
        ("let n = 1; n", "(let n 1) (; n)"),
        ("let `unit price` = 2", "(let unit price 2)"),
        ("n := n + 1", "(:= n (+ n 1))"),
        ("app::orders := s", "(:= app::orders s)"),
        // §8: every value first, then all are assigned.
        ("a := b, b := a;", "(:= a b b a)"),
        ("(a) := 1", "(:= a 1)"),
        ("f!(ref_x); g", "(; (call f! ref_x)) (; g)"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn a_statement_that_ends_in_a_block_needs_no_semicolon() {
    // §10: it ends at its `}`, so what follows is the next statement.
    for (source, stmts) in [
        ("{ a; } b", "(; (block (; a))) (; b)"),
        ("{ a; }; b", "(; (block (; a))) (; b)"),
        ("{ a; } - 1", "(; (block (; a))) (; (- 1))"),
        ("{ a; } -1", "(; (block (; a))) (; -1)"),
        ("{ a; } { b; }", "(; (block (; a))) (; (block (; b)))"),
        // In parentheses, it is part of an expression.
        ("({ a; }) - 1", "(; (- (block (; a)) 1))"),
        // A tuple is no block, and goes on as any expression does.
        ("{ a } + b", "(; (+ (tuple a) b))"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn only_a_name_or_path_is_assigned_to() {
    for (source, at) in [
        ("t.a := 1", "t.a"),
        ("xs[0] := 1", "xs[0]"),
        ("f() := 1", "f()"),
        ("1 := 1", "1"),
        ("a := 1, b.c := 2", "b.c"),
        ("$p := 1", "$p"),
    ] {
        let (code, text) = refused_script(source);
        assert_eq!(
            (code, text.as_str()),
            ("syntax.invalid_assignment", at),
            "{source}"
        );
    }
    let e = parse_script("t.a := 1").unwrap_err();
    assert_eq!(e.kind, ParseErrorKind::InvalidAssignment);
    assert_eq!(e.to_string(), "only a name or a path can be assigned to");
    // An assignment is a statement, never an expression (§10).
    assert_eq!(
        refused("f(x := 1)"),
        ("syntax.unexpected_token", ":=".into())
    );
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("a b", "syntax.unexpected_token", "b"),
        ("let", "syntax.unexpected_end", ""),
        ("let 1 = 2", "syntax.unexpected_token", "1"),
        // No name can hide `true` or `false` (§2).
        ("let true = 2", "syntax.unexpected_token", "true"),
        ("false := 2", "syntax.invalid_assignment", "false"),
        ("let x 2", "syntax.unexpected_token", "2"),
        ("let x =", "syntax.unexpected_end", ""),
        ("let x = 1 let y = 2", "syntax.unexpected_token", "let"),
        ("a := ", "syntax.unexpected_end", ""),
        ("a := 1,", "syntax.unexpected_end", ""),
        ("a := 1, b", "syntax.unexpected_end", ""),
        ("a;;", "syntax.unexpected_token", ";"),
        ("{ a := 1 }", "syntax.unexpected_token", "}"),
    ] {
        assert_eq!(refused_script(source), (code, at.into()), "{source}");
    }
    let message = |s| parse_script(s).unwrap_err().to_string();
    assert_eq!(message("a b"), "expected `;` or the end of the script");
}

#[test]
fn spans_run_from_a_statement_s_first_token_to_its_last() {
    let source = "let x = (1);\na := b, (c) := d;\n{ x; }";
    let s = parse_script(source).unwrap();
    let texts: Vec<_> = s
        .stmts
        .iter()
        .map(|s| s.span.text(source).unwrap())
        .collect();
    assert_eq!(texts, ["let x = (1)", "a := b, (c) := d", "{ x; }"]);
    let StmtKind::Assign(assigns) = &s.stmts[1].kind else {
        panic!()
    };
    assert_eq!(assigns[1].target_span.text(source), Some("c"));
}

#[test]
fn nested_assignments_count_towards_the_depth() {
    for (open, close) in [("{ a := ", "; }"), ("{ a := 1, b := ", "; }")] {
        let nested = |n: usize| format!("{}a{}", open.repeat(n), close.repeat(n));
        assert!(parse_expr(&nested(MAX_DEPTH - 1)).is_ok(), "{open}");
        let e = parse_expr(&nested(MAX_DEPTH)).unwrap_err();
        assert_eq!(e.kind, ParseErrorKind::TooDeep, "{open}");
        assert_eq!(
            parse_script(&nested(100_000)).unwrap_err().kind,
            ParseErrorKind::TooDeep
        );
    }
}

#[test]
fn statements_side_by_side_are_not_nested() {
    let stmts = vec!["let x = { a; (b) };"; 2000].concat();
    let s = parse_script(&stmts).unwrap();
    assert_eq!(s.stmts.len(), 2000);
}
