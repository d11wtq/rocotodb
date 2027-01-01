// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! `for p in e { … }` (§3.8): a pattern, the word `in`, a head, and a
//! body. The pattern is in the head too (§6.1).

mod common;

use common::{parsed, refused, script};
use rocoto_ir::Span;
use rocoto_syntax::ast::ExprKind;
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn a_for_binds_a_pattern_to_each_element() {
    for (source, tree) in [
        ("for t in r { t; }", "(for t r (block (; t)))"),
        (
            "for { sno, qty, ... } in shipments { total := total + qty; }",
            "(for ({} sno qty ...) shipments (block (:= total (+ total qty))))",
        ),
        ("for i in 1..10 {}", "(for i (.. 1 10) (block))"),
        ("for _ in xs {}", "(for _ xs (block))"),
        (
            "for x @ { a, ... } in r {}",
            "(for (@ x ({} a ...)) r (block))",
        ),
        // The checker, not the parser, refuses one that can fail.
        ("for some(x) in xs {}", "(for (some() x) xs (block))"),
        // A body `{ a }` is a block, as after any head.
        ("for x in r { sno }", "(for x r (block sno))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn in_is_a_word_only_after_the_pattern() {
    // §2: `in` is contextual, so a name elsewhere, even the pattern.
    assert_eq!(parsed("for in in xs {}"), "(for in xs (block))");
    assert_eq!(parsed("for x in in {}"), "(for x in (block))");
    // An open range ends before it.
    assert_eq!(parsed("for 1.. in xs {}"), "(for (.. 1 _) xs (block))");
    for (source, at) in [
        ("for x `in` r {}", "`in`"),
        ("for x r {}", "r"),
        ("for x, y in r {}", ","),
    ] {
        assert_eq!(
            refused(source),
            ("syntax.unexpected_token", at.into()),
            "{source}"
        );
    }
    let e = parse_expr("for x on r {}").unwrap_err();
    assert_eq!(e.to_string(), "expected `in`");
}

#[test]
fn the_pattern_and_the_head_end_at_the_first_brace() {
    // §3.8: a variant's named fields need parentheses in the pattern.
    assert_eq!(parsed("for (w { a }) in r {}"), "(for (w{} a) r (block))");
    assert_eq!(
        refused("for w { a } in r {}"),
        ("syntax.unexpected_token", "{".into())
    );
    assert_eq!(parsed("for x in (r { a }) {}"), "(for x ({} r a) (block))");
    assert_eq!(
        parsed("for x in f({ a }) {}"),
        "(for x (call f (tuple a)) (block))"
    );
    assert_eq!(
        refused("for x in { a } {}"),
        ("syntax.unexpected_token", "{".into())
    );
    assert_eq!(
        parse_expr("for x in { a } {}").unwrap_err().kind,
        ParseErrorKind::BraceInHead
    );
}

#[test]
fn a_for_is_an_operand_and_ends_a_statement_it_begins() {
    assert_eq!(parsed("for x in xs {} + 1"), "(+ (for x xs (block)) 1)");
    assert_eq!(
        script("for x in xs { a; } - 1"),
        "(; (for x xs (block (; a)))) (; (- 1))"
    );
    assert_eq!(
        script("(for x in xs {}) - 1"),
        "(; (- (for x xs (block)) 1))"
    );
    assert_eq!(
        parsed("match x { a => for y in x {} b => c }"),
        "(match x (=> a (for y x (block))) (=> b c))"
    );
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("for", "syntax.unexpected_end", ""),
        ("for x", "syntax.unexpected_end", ""),
        ("for x in", "syntax.unexpected_end", ""),
        ("for x in xs", "syntax.unexpected_end", ""),
        // `in` is the pattern here, so `in` is missing after it.
        ("for in xs {}", "syntax.unexpected_token", "xs"),
        ("for x in xs a", "syntax.unexpected_token", "a"),
        ("for x in xs { a", "syntax.unexpected_end", ""),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn spans_run_from_the_keyword_to_the_closing_brace() {
    let source = "for { a, ... } in r { b; }";
    let e = parse_expr(source).unwrap();
    assert_eq!(e.span, Span::new(0, source.len()));
    let ExprKind::For(f) = e.into_kind() else {
        panic!()
    };
    let texts = [f.pattern.span, f.iter.span, f.body.span].map(|s| s.text(source).unwrap());
    assert_eq!(texts, ["{ a, ... }", "r", "{ b; }"]);
}

#[test]
fn a_for_is_a_level_above_its_parts() {
    let n = MAX_DEPTH - 1;
    let deep = |k: usize| format!("{}a{}", "(".repeat(k), ")".repeat(k));
    let bound = |form: String| parse_expr(&form).map(|_| ()).map_err(|e| e.kind);
    // `a` in `n - 1` parentheses is `n` deep, and the `for` one more. In
    // the body, the block is a level too.
    for (form, k) in [
        ("for X in r {}", n),
        ("for x in X {}", n),
        ("for x in r { X }", n - 1),
    ] {
        assert_eq!(bound(form.replace('X', &deep(k - 1))), Ok(()), "{form}");
        assert_eq!(
            bound(form.replace('X', &deep(k))),
            Err(ParseErrorKind::TooDeep),
            "{form}"
        );
    }
}

#[test]
fn a_for_is_the_same_tree_only_with_the_same_pattern() {
    let e = |s| parse_expr(s).unwrap();
    let f = e("for a in r { b; }");
    assert!(f.same_tree(&e("for (a) in (r) { (b); }")));
    assert!(!f.same_tree(&e("for c in r { b; }")));
    assert!(!f.same_tree(&e("for a in s { b; }")));
    assert!(!f.same_tree(&e("while r { b; }")));
}
