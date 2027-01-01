// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Blocks and their statements (§10, "Statements"): how each statement
//! ends, and what a block's value is.

mod common;

use common::{parsed, refused};
use rocoto_syntax::ast::ExprKind;
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn a_block_s_value_is_its_last_expression_without_a_semicolon() {
    for (source, tree) in [
        ("{ let x = 1; x + 1 }", "(block (let x 1) (+ x 1))"),
        ("{ let x = 1; x + 1; }", "(block (let x 1) (; (+ x 1)))"),
        ("{ let `unit price` = 2; }", "(block (let unit price 2))"),
        ("{ 1 }", "(block 1)"),
        ("{ a; b; c }", "(block (; a) (; b) c)"),
        ("{ a.f(); }", "(block (; (.f() a)))"),
        ("{ f!(x); g }", "(block (; (call f! x)) g)"),
        // A block is an operand like any other.
        ("{ 1 } + 2", "(+ (block 1) 2)"),
        ("f({ let x = 1; x })", "(call f (block (let x 1) x))"),
        ("{ x; }.a", "(.a (block (; x)))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_statement_that_ends_in_a_block_needs_no_semicolon() {
    // §10: it ends at its `}`, so what follows is the next statement.
    for (source, tree) in [
        ("{ { a; } }", "(block (block (; a)))"),
        ("{ { a; } b }", "(block (; (block (; a))) b)"),
        ("{ { a; }; b }", "(block (; (block (; a))) b)"),
        ("{ { a; } - 1 }", "(block (; (block (; a))) (- 1))"),
        ("{ { a; } -1 }", "(block (; (block (; a))) -1)"),
        (
            "{ { a; } { b; } }",
            "(block (; (block (; a))) (block (; b)))",
        ),
        // In parentheses, it is part of an expression.
        ("{ ({ a; }) - 1 }", "(block (- (block (; a)) 1))"),
        // A tuple is no block, and goes on as any expression does.
        ("{ { a } + b }", "(block (+ (tuple a) b))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("{ let }", "syntax.unexpected_token", "}"),
        ("{ let 1 = 2; }", "syntax.unexpected_token", "1"),
        ("{ let x 2; }", "syntax.unexpected_token", "2"),
        ("{ let x = }", "syntax.unexpected_token", "}"),
        ("{ let x = 1 let y = 2; }", "syntax.unexpected_token", "let"),
        ("{ a;; }", "syntax.unexpected_token", ";"),
        ("{ let x = 1 }", "syntax.unexpected_token", "}"),
        ("{ a b }", "syntax.unexpected_token", "b"),
        ("{ a;", "syntax.unexpected_end", ""),
        // Only an expression statement may leave out its `;` (§10).
        ("{ let x = { 1 } x }", "syntax.unexpected_token", "x"),
        // The block ends the statement, so nothing may be applied to it.
        ("{ { a; }.f }", "syntax.unexpected_token", "."),
        // Assignment is a statement, not an expression (§10).
        ("f(x := 1)", "syntax.unexpected_token", ":="),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
    let message = |s| parse_expr(s).unwrap_err().to_string();
    assert_eq!(message("{ a b }"), "expected `;` or `}`");
    assert_eq!(message("{ let x = 1 }"), "expected `;`");
}

#[test]
fn spans_run_from_a_statement_s_first_token_to_its_last() {
    let source = "{ let x = (1);\n{ x; } f(x); }";
    let e = parse_expr(source).unwrap();
    assert_eq!(e.span.text(source), Some(source));
    let ExprKind::Block(b) = e.into_kind() else {
        panic!()
    };
    let texts: Vec<_> = b
        .stmts
        .iter()
        .map(|s| s.span.text(source).unwrap())
        .collect();
    assert_eq!(texts, ["let x = (1)", "{ x; }", "f(x)"]);
}

#[test]
fn nested_blocks_count_towards_the_depth() {
    for (open, close) in [("{ x; ", " }"), ("{ let x = ", "; }"), ("{ ", " }")] {
        let nested = |n: usize| format!("{}1{}", open.repeat(n), close.repeat(n));
        assert!(parse_expr(&nested(MAX_DEPTH - 1)).is_ok(), "{open}");
        let e = parse_expr(&nested(MAX_DEPTH)).unwrap_err();
        assert_eq!(e.kind, ParseErrorKind::TooDeep, "{open}");
        let e = parse_expr(&nested(100_000)).unwrap_err();
        assert_eq!(e.kind, ParseErrorKind::TooDeep, "{open}");
    }
}

#[test]
fn statements_side_by_side_are_not_nested() {
    let block = format!("{{ {} }}", vec!["let x = { a; (b) };"; 2000].concat());
    let ExprKind::Block(b) = parse_expr(&block).unwrap().into_kind() else {
        panic!()
    };
    assert_eq!(b.stmts.len(), 2000);
}
