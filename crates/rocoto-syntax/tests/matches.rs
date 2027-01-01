// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! `match` (§6.2): a head, then arms of a pattern, perhaps a guard, and
//! a body, separated by commas, which an arm whose body ends in a block
//! needs none of.

mod common;

use common::{parsed, refused, script};
use rocoto_ir::Span;
use rocoto_syntax::ast::ExprKind;
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn a_match_has_arms_of_a_pattern_a_guard_and_a_body() {
    for (source, tree) in [
        (
            "match status { n where n > 20 => \"high\", n where n > 10 => \"medium\", _ => \"low\", }",
            "(match status (=> n (where (> n 20)) (str \"high\")) \
             (=> n (where (> n 10)) (str \"medium\")) (=> _ (str \"low\")))",
        ),
        ("match x {}", "(match x)"),
        ("match x { a => b }", "(match x (=> a b))"),
        ("match x { a => b, }", "(match x (=> a b))"),
        (
            "match x { a | b => 1, _ => 2 }",
            "(match x (=> (| a b) 1) (=> _ 2))",
        ),
        (
            "match x { some(n) where n is 1..<5 => n }",
            "(match x (=> (some() n) (where (is n (..< 1 5))) n))",
        ),
        (
            "match x { w { a, ... } => a }",
            "(match x (=> (w{} a ...) a))",
        ),
        (
            "match x { a => b or c, d => e }",
            "(match x (=> a (or b c)) (=> d e))",
        ),
        (
            "match x { -1 => a, 1..5 => b }",
            "(match x (=> -1 a) (=> (.. 1 5) b))",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn an_arm_whose_body_ends_in_a_block_needs_no_comma() {
    // §6.2: whichever form it is, as a statement needs no `;` (§10).
    for (source, tree) in [
        (
            "match x { a => { b; } c => d }",
            "(match x (=> a (block (; b))) (=> c d))",
        ),
        (
            "match x { a => if p { b } else { c } d => e }",
            "(match x (=> a (if p (block b) (else (block c)))) (=> d e))",
        ),
        (
            "match x { a => match y { b => c } d => e }",
            "(match x (=> a (match y (=> b c))) (=> d e))",
        ),
        (
            "match x { a => while p { b; } c => d }",
            "(match x (=> a (while p (block (; b)))) (=> c d))",
        ),
        (
            "match x { a => { b; }, c => d }",
            "(match x (=> a (block (; b))) (=> c d))",
        ),
        // A `-` that touches a number begins the next arm's pattern.
        (
            "match x { a => { b; } -1 => c }",
            "(match x (=> a (block (; b))) (=> -1 c))",
        ),
        // A body `{ a }` is a tuple (§5), not a block.
        ("match x { a => { b } }", "(match x (=> a (tuple b)))"),
        (
            "match x { a => { b }, c => d }",
            "(match x (=> a (tuple b)) (=> c d))",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    for (source, at) in [
        ("match x { a => { b } c => d }", "c"),
        ("match x { a => b c => d }", "c"),
        ("match x { a => if p { b } else { c } - 1 }", "-"),
        ("match x { a => { b; } + 1 }", "+"),
        ("match x { a => { b; } and c }", "and"),
        ("match x { a => { b; } is _ }", "is"),
    ] {
        assert_eq!(
            refused(source),
            ("syntax.unexpected_token", at.into()),
            "{source}"
        );
    }
    // A `-` begins a pattern only where it touches a number.
    for source in [
        "match x { a => { b; } - 1 => c }",
        "match x { a => { b; } -x => c }",
        "match x { a => { b; } +1 => c }",
        "match x { a => { b; } is _ }",
    ] {
        let e = parse_expr(source).unwrap_err();
        assert_eq!(e.kind, ParseErrorKind::ArmEnded, "{source}");
    }
    let e = parse_expr("match x { a => { b; } * 2 }").unwrap_err();
    assert_eq!(e.kind, ParseErrorKind::ArmEnded);
    assert_eq!(
        e.to_string(),
        "an arm whose body ends in a block ends at its `}`; to go on, write the body in parentheses"
    );
    assert_eq!(
        parsed("match x { a => (if p { b } else { c }) - 1 }"),
        "(match x (=> a (- (if p (block b) (else (block c))) 1)))"
    );
}

#[test]
fn the_head_ends_at_its_first_brace() {
    for (source, tree) in [
        ("match r { sno => 1 }", "(match r (=> sno 1))"),
        ("match (t { a }) { _ => 1 }", "(match ({} t a) (=> _ 1))"),
        (
            "match f({ a }) { _ => 1 }",
            "(match (call f (tuple a)) (=> _ 1))",
        ),
        (
            "match match x { a => b } { c => d }",
            "(match (match x (=> a b)) (=> c d))",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    assert_eq!(
        refused("match { a } { _ => 1 }"),
        ("syntax.unexpected_token", "{".into())
    );
    // Arms are in braces, out of the head, so named fields need no
    // parentheses there.
    assert_eq!(
        parsed("if match x { w { a } => a } { b }"),
        "(if (match x (=> (w{} a) a)) (block b))"
    );
}

#[test]
fn a_match_is_an_operand_and_ends_a_statement_it_begins() {
    assert_eq!(parsed("match x { a => b } + 1"), "(+ (match x (=> a b)) 1)");
    assert_eq!(
        parsed("f(match x { a => b })"),
        "(call f (match x (=> a b)))"
    );
    assert_eq!(
        script("match x { a => 1 } - 1"),
        "(; (match x (=> a 1))) (; (- 1))"
    );
    assert_eq!(
        script("(match x { a => 1 }) - 1"),
        "(; (- (match x (=> a 1)) 1))"
    );
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("match x", "syntax.unexpected_end", ""),
        ("match x a", "syntax.unexpected_token", "a"),
        ("match x { a b }", "syntax.unexpected_token", "b"),
        ("match x { a => }", "syntax.unexpected_token", "}"),
        ("match x { a where => b }", "syntax.unexpected_token", "=>"),
        ("match x { => b }", "syntax.unexpected_token", "=>"),
        ("match x { a => b", "syntax.unexpected_end", ""),
        ("match x { a =>", "syntax.unexpected_end", ""),
        ("match x { a => b,, }", "syntax.unexpected_token", ","),
        ("match r { sno }", "syntax.unexpected_token", "}"),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn spans_run_from_the_keyword_to_the_closing_brace() {
    let source = "match x { a where g => b, _ => { c; } }";
    let e = parse_expr(source).unwrap();
    assert_eq!(e.span, Span::new(0, source.len()));
    let ExprKind::Match(m) = e.into_kind() else {
        panic!()
    };
    let texts: Vec<_> = m
        .arms
        .iter()
        .flat_map(|a| {
            [
                a.pattern.span,
                a.guard.as_ref().map_or(a.body.span, |g| g.span),
                a.body.span,
            ]
        })
        .map(|s| s.text(source).unwrap())
        .collect();
    assert_eq!(texts, ["a", "g", "b", "_", "{ c; }", "{ c; }"]);
}

#[test]
fn a_match_is_a_level_above_its_parts() {
    let n = MAX_DEPTH - 1;
    let deep = |k: usize| format!("{}a{}", "(".repeat(k), ")".repeat(k));
    let bound = |form: String| parse_expr(&form).map(|_| ()).map_err(|e| e.kind);
    for form in [
        "match X { a => b }",
        "match x { a => X }",
        "match x { a where X => b }",
    ] {
        // `a` in `n - 1` parentheses is `n` deep, and the `match` one more.
        assert_eq!(bound(form.replace('X', &deep(n - 1))), Ok(()), "{form}");
        assert_eq!(
            bound(form.replace('X', &deep(n))),
            Err(ParseErrorKind::TooDeep),
            "{form}"
        );
    }
    let pattern = |k: usize| format!("match x {{ {}a{} => b }}", "(".repeat(k), ")".repeat(k));
    assert_eq!(bound(pattern(n - 1)), Ok(()));
    assert_eq!(bound(pattern(n)), Err(ParseErrorKind::TooDeep));
}

#[test]
fn a_match_is_the_same_tree_only_with_the_same_arms() {
    let e = |s| parse_expr(s).unwrap();
    let m = e("match x { a where g => b, _ => c }");
    assert!(m.same_tree(&e("match (x) { (a) where (g) => (b), _ => (c), }")));
    assert!(!m.same_tree(&e("match x { a where g => b, z => c }")));
    assert!(!m.same_tree(&e("match x { a => g, _ => b, y => c }")));
    assert!(!m.same_tree(&e("match x { a where g => b }")));
    // The same arms and children, with the guard in another arm.
    let moved = e("match x { a => g, _ where b => c }");
    assert!(!e("match x { a where g => b, _ => c }").same_tree(&moved));
}
