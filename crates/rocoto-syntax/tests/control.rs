// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! `if` and `while` (§6.1, §10): their heads, which end at the `{` of
//! the body, their bodies, which are always blocks, and how each ends a
//! statement that begins with it.

mod common;

use common::{parsed, refused, refused_script, script};
use rocoto_ir::Span;
use rocoto_syntax::ast::ExprKind;
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn an_if_has_branches_and_perhaps_an_else() {
    for (source, tree) in [
        ("if a { b }", "(if a (block b))"),
        ("if a { b } else { c }", "(if a (block b) (else (block c)))"),
        (
            "if status > 20 { \"high\" } else if status > 10 { \"medium\" } else { \"low\" }",
            "(if (> status 20) (block (str \"high\")) (> status 10) (block (str \"medium\")) \
             (else (block (str \"low\"))))",
        ),
        ("if a { b } else if c { d }", "(if a (block b) c (block d))"),
        ("if a { b; }", "(if a (block (; b)))"),
        ("if a { let x = 1; x }", "(if a (block (let x 1) x))"),
        // An `if` in an `else` block is a block's value, not a branch.
        (
            "if a { b } else { if c { d } }",
            "(if a (block b) (else (block (if c (block d)))))",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_while_has_a_head_and_a_body() {
    for (source, tree) in [
        (
            "while n < 10 { n := n + 1; }",
            "(while (< n 10) (block (:= n (+ n 1))))",
        ),
        ("while more { }", "(while more (block))"),
        (
            "while a { while b { c } }",
            "(while a (block (while b (block c))))",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_body_is_a_block_even_where_it_would_be_a_tuple() {
    // §6.1: after a head, `{` opens the body, and `{ a }` elsewhere is a
    // tuple (§5).
    for (source, tree) in [
        ("if c { a }", "(if c (block a))"),
        ("if c { a } else { b }", "(if c (block a) (else (block b)))"),
        ("while c { a }", "(while c (block a))"),
        ("if c { { a } }", "(if c (block (tuple a)))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_head_ends_at_its_first_brace() {
    // §6.1: braces after an expression in a head are the body, so the
    // brace form and tuples there need parentheses.
    for (source, tree) in [
        ("if r { sno }", "(if r (block sno))"),
        (
            "if (t { sno }) = key { a }",
            "(if (= ({} t sno) key) (block a))",
        ),
        (
            "if f({ a: 1 }) { b }",
            "(if (call f (tuple (: a 1))) (block b))",
        ),
        ("if a[{ b }] { c }", "(if ([] a (tuple b)) (block c))"),
        (
            "if \"#{ { a } }\" = s { b }",
            "(if (= (str (tuple a)) s) (block b))",
        ),
        ("if ({ a; }) { b }", "(if (block (; a)) (block b))"),
        // `tuple {` is a tuple elsewhere (§6.3), but here the name, then
        // the body.
        ("if tuple { a }", "(if tuple (block a))"),
        ("while t.ok? { a }", "(while (.ok? t) (block a))"),
        // A head may hold an `if`, whose own body ends its own head.
        (
            "if if a { b } else { c } { d }",
            "(if (if a (block b) (else (block c))) (block d))",
        ),
        (
            "while while a { b } = c { d }",
            "(while (= (while a (block b)) c) (block d))",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    // After the head and its body, the brace form is back.
    assert_eq!(
        parsed("(if a { b } else { c }) { d }"),
        "({} (if a (block b) (else (block c))) d)"
    );
}

#[test]
fn in_an_expression_an_if_is_an_operand() {
    for (source, tree) in [
        (
            "if a { 1 } else { 2 } + 3",
            "(+ (if a (block 1) (else (block 2))) 3)",
        ),
        (
            "- if a { 1 } else { 2 }",
            "(- (if a (block 1) (else (block 2))))",
        ),
        (
            "f(if a { 1 } else { 2 })",
            "(call f (if a (block 1) (else (block 2))))",
        ),
        (
            "if a { t } else { u }.sno",
            "(.sno (if a (block t) (else (block u))))",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn an_if_or_while_at_the_start_of_a_statement_ends_it() {
    // §10: `if a { b } - 1` is the `if`, then `-1`.
    for (source, stmts) in [
        ("if a { b } - 1", "(; (if a (block b))) (; (- 1))"),
        (
            "if a { b } else { c } - 1",
            "(; (if a (block b) (else (block c)))) (; (- 1))",
        ),
        ("while a { b; } x", "(; (while a (block (; b)))) (; x)"),
        (
            "if a { b } if c { d }",
            "(; (if a (block b))) (; (if c (block d)))",
        ),
        ("(if a { b }) - 1", "(; (- (if a (block b)) 1))"),
        (
            "let x = if a { b } else { c }; x",
            "(let x (if a (block b) (else (block c)))) (; x)",
        ),
        ("{ if a { b } c }", "(; (block (; (if a (block b))) c))"),
        ("{ if a { b } }", "(; (block (if a (block b))))"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("if { a } = b { c }", "syntax.unexpected_token", "{"),
        ("while { a } { b }", "syntax.unexpected_token", "{"),
        ("if a", "syntax.unexpected_end", ""),
        ("if a b", "syntax.unexpected_token", "b"),
        ("if { b }", "syntax.unexpected_token", "{"),
        ("if a { b } else", "syntax.unexpected_end", ""),
        ("if a { b } else c", "syntax.unexpected_token", "c"),
        (
            "if a { b } else while c { d }",
            "syntax.unexpected_token",
            "while",
        ),
        ("if a { b", "syntax.unexpected_end", ""),
        ("else { a }", "syntax.unexpected_token", "else"),
        ("while a", "syntax.unexpected_end", ""),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
    // Statement by statement, a brace form after the body is no longer
    // the head's.
    assert_eq!(
        refused_script("if r { sno } = k { }"),
        ("syntax.unexpected_token", "=".into())
    );
    let message = |s| parse_expr(s).unwrap_err().to_string();
    assert_eq!(
        message("if { a } = b { c }"),
        "in the head of `if`, `while`, `match` or `for`, a `{` opens the body; \
         to use braces there, write them in parentheses"
    );
    assert_eq!(message("if a { b } else c"), "expected `if` or `{`");
    assert_eq!(
        parse_expr("if { a } { b }").unwrap_err().kind,
        ParseErrorKind::BraceInHead
    );
}

#[test]
fn spans_run_from_the_keyword_to_the_last_brace() {
    let source = "if a { b } else if c { d } else { e }";
    let e = parse_expr(source).unwrap();
    assert_eq!(e.span, Span::new(0, source.len()));
    let ExprKind::If(i) = e.into_kind() else {
        panic!()
    };
    let texts: Vec<_> = i
        .branches
        .iter()
        .flat_map(|b| [&b.cond, &b.body])
        .chain(i.otherwise.as_deref())
        .map(|e| e.span.text(source).unwrap())
        .collect();
    assert_eq!(texts, ["a", "{ b }", "c", "{ d }", "{ e }"]);
    let source = "while (a) { b; }";
    assert_eq!(parse_expr(source).unwrap().span, Span::new(0, source.len()));
}

#[test]
fn an_else_if_chain_is_one_level_however_long() {
    let chain = format!(
        "if a {{ b }}{} else {{ c }}",
        " else if a { b }".repeat(1000)
    );
    let ExprKind::If(i) = parse_expr(&chain).unwrap().into_kind() else {
        panic!()
    };
    assert_eq!(i.branches.len(), 1001);
}

#[test]
fn a_head_and_a_body_are_each_a_level_below_their_if() {
    // A tree at the limit, with its deepest node under an `if`.
    let bound = |n: usize, form: &str| {
        let inner = format!("{}a{}", "(".repeat(n), ")".repeat(n));
        parse_expr(&form.replace('X', &inner))
            .map(|_| ())
            .map_err(|e| e.kind)
    };
    let n = MAX_DEPTH - 1;
    // The head: `a` in `n` parentheses is `n + 1` deep, and the `if` one more.
    assert_eq!(bound(n - 1, "if X { b }"), Ok(()));
    assert_eq!(bound(n, "if X { b }"), Err(ParseErrorKind::TooDeep));
    assert_eq!(bound(n - 1, "while X { b }"), Ok(()));
    assert_eq!(bound(n, "while X { b }"), Err(ParseErrorKind::TooDeep));
    // A body: its block is one more level.
    assert_eq!(bound(n - 2, "if a { b } else { X }"), Ok(()));
    assert_eq!(
        bound(n - 1, "if a { b } else { X }"),
        Err(ParseErrorKind::TooDeep)
    );
    assert_eq!(bound(n - 2, "if a { b } else if c { X }"), Ok(()));
    assert_eq!(
        bound(n - 1, "if a { b } else if c { X }"),
        Err(ParseErrorKind::TooDeep)
    );
    assert_eq!(bound(n - 2, "while a { X }"), Ok(()));
    assert_eq!(bound(n - 1, "while a { X }"), Err(ParseErrorKind::TooDeep));
}

/// A writer that panics when it is to write `at`.
struct Bomb(&'static str);

impl std::fmt::Write for Bomb {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        assert_ne!(s, self.0, "the writer failed");
        Ok(())
    }
}

#[test]
fn a_writer_that_panics_in_a_head_leaves_the_printer_out_of_it() {
    use rocoto_syntax::print;
    let e = parse_expr("if a { b }").unwrap();
    let panicked = std::panic::catch_unwind(|| print::expr::write(&mut Bomb("a"), &e));
    assert!(panicked.is_err());
    // On the same thread, a tuple is not in a head, so needs no parentheses.
    assert_eq!(print::expr(&parse_expr("{ a }").unwrap()), "{ a }");
}
