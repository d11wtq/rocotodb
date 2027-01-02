// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Declarations (§9): so far `const`, a `let` with a type and no value,
//! and `stored` before a `let` or a `const`, which is a statement only
//! at the top level of a script.

mod common;

use common::{refused, refused_script, script};
use rocoto_syntax::ast::Stmt;
use rocoto_syntax::{parse_expr, parse_script};

#[test]
fn a_constant_is_declared_as_a_variable_is() {
    for (source, stmts) in [
        ("const MAX_MARK: i32 = 100", "(const MAX_MARK: i32 100)"),
        ("const N = 1; N + 1", "(const N 1) (; (+ N 1))"),
        (
            "const ORIGIN: tuple { x: i32 } = { x: 0 }",
            "(const ORIGIN: (tuple x: i32) (tuple (: x 0)))",
        ),
        ("const `max mark` = 1", "(const max mark 1)"),
        // A block's `const` is local to it.
        ("{ const N = 1; N }", "(; (block (const N 1) N))"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn stored_puts_a_declaration_in_the_catalog() {
    for (source, stmts) in [
        (
            "stored let order_count: i64 = 0",
            "(stored let order_count: i64 0)",
        ),
        ("stored const MAX_TAGS = 100", "(stored const MAX_TAGS 100)"),
        (
            "stored let a = 1; let b = 2; stored const C = 3",
            "(stored let a 1) (let b 2) (stored const C 3)",
        ),
        // `stored` is a contextual word (§2): a name, but before `let` or
        // `const`.
        ("stored + 1", "(; (+ stored 1))"),
        ("let stored = stored", "(let stored stored)"),
        ("stored := 1", "(:= stored 1)"),
        ("`stored`", "(; stored)"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn a_stored_declaration_goes_only_at_the_top_level() {
    // §9: anything declared in a block or a body is local to it, and a
    // stored object outlives them.
    for source in [
        "{ stored let x = 1; x }",
        "if a { stored const X = 1; }",
        "f(|t| { stored let x = t; x })",
        "while a { { stored let x = 1; } }",
        "let y = { stored let x = 1; x }",
    ] {
        assert_eq!(
            refused_script(source),
            ("syntax.not_at_top_level", "stored".into()),
            "{source}"
        );
    }
    assert_eq!(
        refused("{ stored let x = 1; x }"),
        ("syntax.not_at_top_level", "stored".into())
    );
    assert_eq!(
        parse_expr("{ stored const X = 1; X }")
            .unwrap_err()
            .to_string(),
        "a `stored` statement goes only at the top level of a script, not in a block or a body"
    );
}

#[test]
fn a_let_with_a_type_can_leave_out_its_value() {
    // §9: a relvar starts empty, and a sequence at its start.
    for (source, stmts) in [
        (
            "stored let order_ids: sequence<i64>;",
            "(stored let order_ids: (sequence<> i64))",
        ),
        ("let n: i32", "(let n: i32)"),
        ("let n: i32; n", "(let n: i32) (; n)"),
        ("{ let n: i32; n }", "(; (block (let n: i32) n))"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
    for (source, code, at) in [
        // A `let` with no type, and a constant, need a value.
        ("let n;", "syntax.unexpected_token", ";"),
        ("let n", "syntax.unexpected_end", ""),
        ("const N: i32;", "syntax.unexpected_token", ";"),
        ("stored const N: i32", "syntax.unexpected_end", ""),
        ("let n: i32 1", "syntax.unexpected_token", "1"),
        ("{ let n: i32 }", "syntax.unexpected_token", "}"),
    ] {
        assert_eq!(refused_script(source), (code, at.into()), "{source}");
    }
    assert_eq!(
        parse_script("let n;").unwrap_err().to_string(),
        "expected `=`"
    );
}

#[test]
fn what_a_declaration_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("const", "syntax.unexpected_end", ""),
        ("const N", "syntax.unexpected_end", ""),
        ("const N: = 1", "syntax.unexpected_token", "="),
        ("const N = ", "syntax.unexpected_end", ""),
        ("const 1 = 1", "syntax.unexpected_token", "1"),
        ("const a::b = 1", "syntax.unexpected_token", "::"),
        ("stored let", "syntax.unexpected_end", ""),
        (
            "stored stored let x = 1",
            "syntax.unexpected_token",
            "stored",
        ),
        ("stored x = 1", "syntax.unexpected_token", "x"),
        (
            "let x = 1 stored const y = 2",
            "syntax.unexpected_token",
            "stored",
        ),
        (
            "const N = 1 const M = 2",
            "syntax.unexpected_token",
            "const",
        ),
        ("{ const N = 1 }", "syntax.unexpected_token", "}"),
    ] {
        assert_eq!(refused_script(source), (code, at.into()), "{source}");
    }
}

#[test]
fn a_declaration_spans_from_its_first_word() {
    for source in [
        "stored const N: i32 = 1 + 2",
        "const N = 1 + 2",
        "stored let x = 1",
        "stored let ids: sequence<i64>",
        "let n: (i32)",
    ] {
        let s = parse_script(source).unwrap();
        assert_eq!(s.stmts[0].span.text(source), Some(source), "{source}");
    }
}

#[test]
fn a_declaration_is_the_same_shape_only_with_the_same_word_name_and_type() {
    fn one(source: &str) -> Stmt {
        parse_script(source).unwrap().stmts.remove(0)
    }
    assert!(one("let x: i32").same_shape(&one("let x: i32")));
    assert!(!one("let x: i32").same_shape(&one("let x: i32 = 1")));
    assert!(!one("let x: i32 = 1").same_shape(&one("let x: i32")));
    for source in ["let x: i32 = 1", "const X: i32 = 1"] {
        let s = one(source);
        assert!(
            s.same_shape(&one(&source.replace("= 1", "= 2"))),
            "{source}"
        );
        let stored = format!("stored {source}");
        assert!(one(&stored).same_shape(&one(&stored)), "{source}");
        for other in [
            stored.clone(),
            source.replace(": i32", ""),
            source.replace("i32", "i64"),
            source.replace('x', "y").replace('X', "Y"),
        ] {
            assert!(!s.same_shape(&one(&other)), "{source} against {other}");
            assert!(!one(&other).same_shape(&s), "{other} against {source}");
        }
    }
    assert!(!one("let x = 1").same_shape(&one("const x = 1")));
}
