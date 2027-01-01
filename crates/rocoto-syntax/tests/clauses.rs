// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The clauses (§6.3, level 12), which apply to everything before them:
//! so far `r where p` (§7.1).

mod common;

use common::{parsed, refused};
use rocoto_ir::Span;
use rocoto_syntax::ast::{ClauseKind, ExprKind};
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn a_clause_applies_to_everything_before_it() {
    for (source, tree) in [
        ("r where p", "(where r p)"),
        (
            "s join sp where qty > 100 and city = \"Paris\"",
            "(where (join s sp) (and (> qty 100) (= city (str \"Paris\"))))",
        ),
        ("a + b where c", "(where (+ a b) c)"),
        ("not a where b", "(where (not a) b)"),
        ("x is 1 where b", "(where (is x 1) b)"),
        ("a ?? b where c", "(where (?? a b) c)"),
        // A predicate runs to the next clause.
        ("r where a or b where c", "(where (where r (or a b)) c)"),
        (
            "r where a where b where c",
            "(where (where (where r a) b) c)",
        ),
        ("r where (a where b)", "(where r (where a b))"),
        ("(r where p) + 1", "(+ (where r p) 1)"),
        ("r where p.f", "(where r (.f p))"),
        ("r where p { a }", "(where r ({} p a))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn level_13_reaches_over_clauses() {
    // §6.3: `return` and a closure's body take clauses too, wherever they
    // begin.
    for (source, tree) in [
        ("return r where p", "(return (where r p))"),
        ("|t| t where p", "(|| t (where t p))"),
        ("r where return s where p", "(where r (return (where s p)))"),
        ("r where |t| t where p", "(where r (|| t (where t p)))"),
        ("return where p", "(where (return) p)"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_clause_goes_wherever_an_expression_does() {
    for (source, tree) in [
        ("f(r where p, q)", "(call f (where r p) q)"),
        ("a[r where p]", "([] a (where r p))"),
        ("{ x: r where p }", "(tuple (: x (where r p)))"),
        ("\"#{r where p}\"", "(str (where r p))"),
        ("if r where p { a }", "(if (where r p) (block a))"),
        ("for t in r where p { a }", "(for t (where r p) (block a))"),
        ("match r where p { _ => a }", "(match (where r p) (=> _ a))"),
        ("match x { _ => r where p }", "(match x (=> _ (where r p)))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_guard_takes_no_clause() {
    // A guard ends at `=>`, so a clause in one needs parentheses.
    assert_eq!(
        parsed("match x { n where (a where b) => c }"),
        "(match x (=> n (where (where a b)) c))"
    );
    assert_eq!(
        refused("match x { n where a where b => c }"),
        ("syntax.unexpected_token", "where".into())
    );
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("r where", "syntax.unexpected_end", ""),
        ("where p", "syntax.unexpected_token", "where"),
        ("r where p where", "syntax.unexpected_end", ""),
        ("r where where p", "syntax.unexpected_token", "where"),
        ("a + where p", "syntax.unexpected_token", "where"),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn spans_run_from_the_base_to_the_end_of_the_predicate() {
    let source = "a + b where c or d";
    let e = parse_expr(source).unwrap();
    assert_eq!(e.span, Span::new(0, source.len()));
    let ExprKind::Clause(c) = e.into_kind() else {
        panic!()
    };
    let ClauseKind::Where(p) = &c.kind;
    let texts: Vec<_> = [c.base.span, p.span]
        .iter()
        .map(|s| s.text(source).unwrap())
        .collect();
    assert_eq!(texts, ["a + b", "c or d"]);
}

#[test]
fn a_clause_is_a_level_above_its_parts() {
    let n = MAX_DEPTH - 1;
    let deep = |k: usize| format!("{}a{}", "(".repeat(k), ")".repeat(k));
    let bound = |form: String| parse_expr(&form).map(|_| ()).map_err(|e| e.kind);
    // `a` in `n - 1` parentheses is `n` deep, and the clause one more.
    for form in ["X where b", "r where X"] {
        assert_eq!(bound(form.replace('X', &deep(n - 1))), Ok(()), "{form}");
        assert_eq!(
            bound(form.replace('X', &deep(n))),
            Err(ParseErrorKind::TooDeep),
            "{form}"
        );
    }
}

#[test]
fn a_clause_is_the_same_tree_only_with_the_same_operands() {
    let e = |s| parse_expr(s).unwrap();
    let c = e("r where p");
    assert!(c.same_tree(&e("(r) where (p)")));
    assert!(!c.same_tree(&e("s where p")));
    assert!(!c.same_tree(&e("r where q")));
    assert!(!c.same_tree(&e("r")));
}
