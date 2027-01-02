// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The clauses (§6.3, level 12), which apply to everything before them:
//! so far `r where p` (§7.1), `r order by { k } offset m limit n`
//! (§7.6), `r group x by { k }` and `r ungroup x` (§7.4),
//! `r rename { a -> b }` (§7.3) and `r traverse { a -> b }` (§7.8).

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

#[test]
fn group_nests_all_but_its_keys_and_ungroup_unnests() {
    for (source, tree) in [
        ("sp group items by { sno }", "(group sp items [sno])"),
        ("r group x by { a, b, }", "(group r x [a, b])"),
        // One group of every tuple, if there are any.
        ("r group x by {}", "(group r x [])"),
        ("r ungroup items", "(ungroup r items)"),
        (
            "sp group items by { sno } ungroup items",
            "(ungroup (group sp items [sno]) items)",
        ),
        // The words are contextual (§2), so names can be any of them.
        ("group group by by { by }", "(group group by [by])"),
        ("ungroup ungroup ungroup", "(ungroup ungroup ungroup)"),
        ("r ungroup `group`", "(ungroup r group)"),
        // §7.4: division.
        (
            "(sp group items by { sno }) where items { pno } >= p { pno }",
            "(where (group sp items [sno]) (>= ({} items pno) ({} p pno)))",
        ),
        (
            "r where p group x by { k } order by { k }",
            "(order (group (where r p) x [k]) [k])",
        ),
        ("a + r ungroup x", "(ungroup (+ a r) x)"),
        ("return r ungroup x", "(return (ungroup r x))"),
        ("(return) ungroup x", "(ungroup (return) x)"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_brace_form_after_a_group_or_an_ungroup_applies_to_it() {
    // §6.3, §7.4: a summary is a group and then a brace form.
    for (source, tree) in [
        (
            "sp group items by { sno } { sno, total: sum(items, qty) }",
            "({} (group sp items [sno]) sno (: total (call sum items qty)))",
        ),
        ("r ungroup x { a }", "({} (ungroup r x) a)"),
        ("r ungroup x { a } { b }", "({} ({} (ungroup r x) a) b)"),
        (
            "r group x by { k } { k } where p",
            "(where ({} (group r x [k]) k) p)",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    // In a head, the `{` after the clause opens the body (§6.1), and the
    // braces after `by` are the clause's own.
    for (source, tree) in [
        (
            "for t in sp group items by { sno } { t }",
            "(for t (group sp items [sno]) (block t))",
        ),
        (
            "for t in r ungroup x { t }",
            "(for t (ungroup r x) (block t))",
        ),
        (
            "for t in (sp group items by { sno } { sno }) { t }",
            "(for t ({} (group sp items [sno]) sno) (block t))",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn what_group_and_ungroup_are_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("r group by { k }", "syntax.unexpected_token", "{"),
        ("r group x { k }", "syntax.unexpected_token", "{"),
        ("r group x by k", "syntax.unexpected_token", "k"),
        ("r group x by { a + b }", "syntax.unexpected_token", "+"),
        ("r group x by { k desc }", "syntax.unexpected_token", "desc"),
        ("r group x by { k", "syntax.unexpected_end", ""),
        ("r group", "syntax.unexpected_end", ""),
        ("r ungroup", "syntax.unexpected_end", ""),
        ("r ungroup 1", "syntax.unexpected_token", "1"),
        ("r ungroup x.f", "syntax.unexpected_token", "."),
        ("r ungroup x + 1", "syntax.unexpected_token", "+"),
        ("r group x by { k } is y", "syntax.unexpected_token", "is"),
        ("r ungroup x { a } - 1", "syntax.unexpected_token", "-"),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
    assert_eq!(
        parse_expr("r group x { k }").unwrap_err().to_string(),
        "expected `by`"
    );
}

#[test]
fn a_group_spans_to_its_brace_and_an_ungroup_to_its_name() {
    for (source, base) in [
        ("a + b group x by { k }", "a + b"),
        ("a + b ungroup x", "a + b"),
    ] {
        let e = parse_expr(source).unwrap();
        assert_eq!(e.span, Span::new(0, source.len()), "{source}");
        let ExprKind::Clause(c) = e.into_kind() else {
            panic!()
        };
        assert_eq!(c.base.span.text(source), Some(base), "{source}");
    }
}

#[test]
fn a_group_is_a_level_above_its_base() {
    let n = MAX_DEPTH - 1;
    let deep = |k: usize| format!("{}a{}", "(".repeat(k), ")".repeat(k));
    let bound = |form: String| parse_expr(&form).map(|_| ()).map_err(|e| e.kind);
    for form in ["X group x by { k }", "X ungroup x"] {
        assert_eq!(bound(form.replace('X', &deep(n - 1))), Ok(()), "{form}");
        assert_eq!(
            bound(form.replace('X', &deep(n))),
            Err(ParseErrorKind::TooDeep),
            "{form}"
        );
    }
}

#[test]
fn a_group_is_the_same_tree_only_with_the_same_names() {
    let e = |s| parse_expr(s).unwrap();
    let g = e("r group x by { a, b }");
    assert!(g.same_tree(&e("(r) group x by { a, b, }")));
    for other in [
        "r group y by { a, b }",
        "r group x by { a, c }",
        "r group x by { a }",
        "r group x by { b, a }",
        "s group x by { a, b }",
        "r ungroup x",
        "r order by { a, b }",
    ] {
        assert!(!g.same_tree(&e(other)), "{other}");
        assert!(!e(other).same_tree(&g), "{other}");
    }
    let u = e("r ungroup x");
    assert!(u.same_tree(&e("(r) ungroup x")));
    assert!(!u.same_tree(&e("r ungroup y")));
    assert!(!u.same_tree(&e("s ungroup x")));
}

#[test]
fn rename_and_traverse_take_arrows_between_names() {
    for (source, tree) in [
        ("r rename { old -> new }", "(rename r [old -> new])"),
        (
            "r rename { a -> b, c -> d, }",
            "(rename r [a -> b, c -> d])",
        ),
        ("r rename {}", "(rename r [])"),
        // §2: a quoted name gives a title.
        (
            "readings rename { temp -> `Temp (°C)` }",
            "(rename readings [temp -> Temp (°C)])",
        ),
        (
            "mm traverse { major -> minor }",
            "(traverse mm major -> minor)",
        ),
        (
            "rename rename { rename -> traverse } traverse { a -> b }",
            "(traverse (rename rename [rename -> traverse]) a -> b)",
        ),
        (
            "r where p rename { a -> b } order by { b }",
            "(order (rename (where r p) [a -> b]) [b])",
        ),
        (
            "return r traverse { a -> b }",
            "(return (traverse r a -> b))",
        ),
        // §6.3: each ends in a `}` of its own.
        ("r rename { a -> b } { b }", "({} (rename r [a -> b]) b)"),
        (
            "r traverse { a -> b } { a } where p",
            "(where ({} (traverse r a -> b) a) p)",
        ),
        // §6.1: in a head, the braces are the clause's own.
        (
            "for t in r rename { a -> b } { t }",
            "(for t (rename r [a -> b]) (block t))",
        ),
        (
            "if r traverse { a -> b } { c }",
            "(if (traverse r a -> b) (block c))",
        ),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn what_rename_and_traverse_are_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("r rename a -> b", "syntax.unexpected_token", "a"),
        ("r rename { a }", "syntax.unexpected_token", "}"),
        ("r rename { a b }", "syntax.unexpected_token", "b"),
        ("r rename { a -> }", "syntax.unexpected_token", "}"),
        ("r rename { a -> b.c }", "syntax.unexpected_token", "."),
        ("r rename { a -> b", "syntax.unexpected_end", ""),
        ("r rename { a => b }", "syntax.unexpected_token", "=>"),
        // One edge, no more and no fewer.
        ("r traverse {}", "syntax.unexpected_token", "}"),
        ("r traverse { a -> b, }", "syntax.unexpected_token", ","),
        (
            "r traverse { a -> b, c -> d }",
            "syntax.unexpected_token",
            ",",
        ),
        ("r traverse", "syntax.unexpected_end", ""),
        ("r rename { a -> b } + 1", "syntax.unexpected_token", "+"),
        (
            "r traverse { a -> b } is x",
            "syntax.unexpected_token",
            "is",
        ),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn a_rename_spans_to_its_brace() {
    for source in ["a + b rename { x -> y }", "a + b traverse { x -> y }"] {
        let e = parse_expr(source).unwrap();
        assert_eq!(e.span, Span::new(0, source.len()), "{source}");
        let ExprKind::Clause(c) = e.into_kind() else {
            panic!()
        };
        assert_eq!(c.base.span.text(source), Some("a + b"), "{source}");
    }
}

#[test]
fn a_rename_is_a_level_above_its_base() {
    let n = MAX_DEPTH - 1;
    let deep = |k: usize| format!("{}a{}", "(".repeat(k), ")".repeat(k));
    let bound = |form: String| parse_expr(&form).map(|_| ()).map_err(|e| e.kind);
    for form in ["X rename { a -> b }", "X traverse { a -> b }"] {
        assert_eq!(bound(form.replace('X', &deep(n - 1))), Ok(()), "{form}");
        assert_eq!(
            bound(form.replace('X', &deep(n))),
            Err(ParseErrorKind::TooDeep),
            "{form}"
        );
    }
}

#[test]
fn a_rename_is_the_same_tree_only_with_the_same_arrows() {
    let e = |s| parse_expr(s).unwrap();
    let r = e("r rename { a -> b, c -> d }");
    assert!(r.same_tree(&e("(r) rename { a -> b, c -> d, }")));
    for other in [
        "r rename { a -> b }",
        "r rename { a -> b, c -> e }",
        "r rename { a -> b, e -> d }",
        "r rename { c -> d, a -> b }",
        "s rename { a -> b, c -> d }",
        "r traverse { a -> b }",
    ] {
        assert!(!r.same_tree(&e(other)), "{other}");
        assert!(!e(other).same_tree(&r), "{other}");
    }
    let t = e("r traverse { a -> b }");
    assert!(t.same_tree(&e("(r) traverse { a -> b }")));
    for other in [
        "r traverse { b -> a }",
        "r traverse { a -> c }",
        "r traverse { c -> b }",
        "s traverse { a -> b }",
        "r rename { a -> b }",
    ] {
        assert!(!t.same_tree(&e(other)), "{other}");
    }
}
