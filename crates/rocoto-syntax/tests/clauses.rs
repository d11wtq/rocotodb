// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The clauses (§6.3, level 12), which apply to everything before them:
//! so far `r where p` (§7.1) and `r order by { k } offset m limit n`
//! (§7.6).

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
    let ClauseKind::Where(p) = &c.kind else {
        panic!()
    };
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

#[test]
fn order_by_sorts_by_names_then_skips_and_keeps() {
    for (source, tree) in [
        ("r order by { a }", "(order r [a])"),
        ("r order by { a, b desc }", "(order r [a, b desc])"),
        ("r order by { a asc, b, }", "(order r [a, b])"),
        // §7.6: ties are in a fixed order the engine chooses, so no keys
        // at all is an order too.
        ("r order by {}", "(order r [])"),
        (
            "r order by { k } offset 20 limit 10",
            "(order r [k] (offset 20) (limit 10))",
        ),
        ("r order by { k } offset m", "(order r [k] (offset m))"),
        (
            "r order by { k } limit n + 1",
            "(order r [k] (limit (+ n 1)))",
        ),
        // The words are contextual (§2), so keys can be any of them.
        (
            "r order by { desc desc, asc, limit }",
            "(order r [desc desc, asc, limit])",
        ),
        ("r order by { `desc` }", "(order r [desc])"),
        ("order order by { order }", "(order order [order])"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn order_by_is_a_clause_among_clauses() {
    for (source, tree) in [
        (
            "r where p order by { k } limit 10",
            "(order (where r p) [k] (limit 10))",
        ),
        ("r order by { k } where p", "(where (order r [k]) p)"),
        ("a + r order by { k }", "(order (+ a r) [k])"),
        // A `return` in a count reaches over clauses, so an `order by` in
        // its value takes the `limit` after it.
        (
            "r order by {} offset return a order by {} limit n",
            "(order r [] (offset (return (order a [] (limit n)))))",
        ),
        // A count takes no clause, so one after it applies to the whole.
        (
            "r order by { k } limit a where b",
            "(where (order r [k] (limit a)) b)",
        ),
        (
            "r order by { k } limit (a where b)",
            "(order r [k] (limit (where a b)))",
        ),
        ("return r order by { k }", "(return (order r [k]))"),
        ("|t| t order by { k }", "(|| t (order t [k]))"),
        ("(return) order by { k }", "(order (return) [k])"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_brace_form_after_an_order_with_no_counts_applies_to_it() {
    // §6.3: it ends in its own `}`, so a brace form after it applies to
    // the clause's result, not to its last operand.
    for (source, tree) in [
        ("r order by { k } { a }", "({} (order r [k]) a)"),
        (
            "r order by { k } { a } { b }",
            "({} ({} (order r [k]) a) b)",
        ),
        (
            "r order by { k } { a } where p",
            "(where ({} (order r [k]) a) p)",
        ),
        (
            "r order by { k } { a } order by { b }",
            "(order ({} (order r [k]) a) [b])",
        ),
        // After a count, it is the count's, as after a `where`'s predicate.
        (
            "r order by { k } limit n { a }",
            "(order r [k] (limit ({} n a)))",
        ),
        ("r where p { a }", "(where r ({} p a))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    // In a head, the `{` after the clause opens the body (§6.1).
    assert_eq!(
        parsed("for t in r order by { k } { t }"),
        "(for t (order r [k]) (block t))"
    );
    for (source, code, at) in [
        ("r order by { k } { a } + 1", "syntax.unexpected_token", "+"),
        ("r order by { k } { a }.f", "syntax.unexpected_token", "."),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn in_a_head_the_braces_after_by_are_the_clauses_own() {
    // §6.1: a `{` that the syntax before it requires opens no body.
    for (source, tree) in [
        (
            "for t in r order by { k desc } { t }",
            "(for t (order r [k desc]) (block t))",
        ),
        (
            "for t in r order by { k } limit n { t }",
            "(for t (order r [k] (limit n)) (block t))",
        ),
        ("if r order by { k } { a }", "(if (order r [k]) (block a))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn what_order_by_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("r order { k }", "syntax.unexpected_token", "{"),
        ("r order by k", "syntax.unexpected_token", "k"),
        ("r order by { a b }", "syntax.unexpected_token", "b"),
        ("r order by { a + b }", "syntax.unexpected_token", "+"),
        ("r order by { k } offset", "syntax.unexpected_end", ""),
        // `offset` comes before `limit`, and neither goes alone.
        (
            "r order by { k } limit 1 offset 2",
            "syntax.unexpected_token",
            "offset",
        ),
        ("r limit 1", "syntax.unexpected_token", "limit"),
        ("r offset 1", "syntax.unexpected_token", "offset"),
        // §6.3: an operator binds more tightly than a clause, so it cannot
        // take one as its left operand.
        ("r order by { k } + 1", "syntax.unexpected_token", "+"),
        ("r order by { k } is x", "syntax.unexpected_token", "is"),
        ("r order by { k } .f", "syntax.unexpected_token", "."),
        // Even after a `return`'s value, where it would apply to the
        // `return`, since that would not read as it parses.
        (
            "return x order by { k } > y",
            "syntax.unexpected_token",
            ">",
        ),
        (
            "return x order by { k } is y",
            "syntax.unexpected_token",
            "is",
        ),
        (
            "|t| t where p order by { k } - 1",
            "syntax.unexpected_token",
            "-",
        ),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn what_is_expected_is_said() {
    for (source, message) in [
        ("r order { k }", "expected `by`"),
        (
            "r order by { k } + 1",
            "an operator binds more tightly than a clause, so it cannot follow one; \
             to apply it to the clause's result, write the clause in parentheses",
        ),
    ] {
        assert_eq!(
            parse_expr(source).unwrap_err().to_string(),
            message,
            "{source}"
        );
    }
}

#[test]
fn an_order_spans_from_its_base_to_its_last_part() {
    for (source, end) in [
        ("a + b order by { k }", "}"),
        ("r order by { k } offset m + 1", "m + 1"),
        ("r order by { k } offset m limit n", "n"),
    ] {
        let e = parse_expr(source).unwrap();
        assert_eq!(e.span, Span::new(0, source.len()), "{source}");
        let ExprKind::Clause(c) = e.into_kind() else {
            panic!()
        };
        assert_eq!(
            c.base.span.text(source),
            Some(source.split(" order").next().unwrap())
        );
        let last = c
            .operands()
            .last()
            .map_or(Span::new(source.len() - 1, source.len()), |o| o.span);
        assert_eq!(last.text(source), Some(end), "{source}");
    }
}

#[test]
fn an_order_is_a_level_above_its_counts() {
    let n = MAX_DEPTH - 1;
    let deep = |k: usize| format!("{}a{}", "(".repeat(k), ")".repeat(k));
    let bound = |form: String| parse_expr(&form).map(|_| ()).map_err(|e| e.kind);
    for form in [
        "X order by { k }",
        "r order by { k } offset X",
        "r order by { k } offset b limit X",
    ] {
        assert_eq!(bound(form.replace('X', &deep(n - 1))), Ok(()), "{form}");
        assert_eq!(
            bound(form.replace('X', &deep(n))),
            Err(ParseErrorKind::TooDeep),
            "{form}"
        );
    }
}

#[test]
fn an_order_is_the_same_tree_only_with_the_same_keys_and_counts() {
    let e = |s| parse_expr(s).unwrap();
    let c = e("r order by { a, b desc } offset m limit n");
    assert!(c.same_tree(&e("(r) order by { a asc, b desc, } offset (m) limit (n)")));
    for other in [
        "r order by { a, b } offset m limit n",
        "r order by { a, c desc } offset m limit n",
        "r order by { a } offset m limit n",
        "r order by { a, b desc } limit n",
        "r order by { a, b desc } offset m",
        "r order by { a, b desc } offset n limit m",
        "r where a",
    ] {
        assert!(!c.same_tree(&e(other)), "{other}");
        assert!(!e(other).same_tree(&c), "{other}");
    }
    // Only an offset is not only a limit, though each has one operand.
    assert!(!e("r order by {} offset m").same_tree(&e("r order by {} limit m")));
}
