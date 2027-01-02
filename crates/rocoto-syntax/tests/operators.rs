// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Operators: how they group (§6.3), what the parser refuses, the depth
//! limit, and that every node's span is the text of that node.

mod common;

use common::{parsed, refused, sexp};
use proptest::prelude::*;
use rocoto_ir::Span;
use rocoto_syntax::ast::{BinaryOp, Expr, ExprKind, UnaryOp};
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn operators_group_as_the_table_of_6_3_says() {
    for (source, tree) in [
        ("a + b * c", "(+ a (* b c))"),
        ("a - b - c", "(- (- a b) c)"),
        ("a * b / c & d", "(& (/ (* a b) c) d)"),
        ("a | b & c", "(| a (& b c))"),
        ("a + b ^ c * d", "(^ (+ a b) (* c d))"),
        ("s join sp compose p", "(compose (join s sp) p)"),
        ("a left join b full join c", "(full join (left join a b) c)"),
        ("a join b + c", "(+ (join a b) c)"),
        ("a + b =~ c | d", "(=~ (+ a b) (| c d))"),
        ("a =~ b !~ c", "(!~ (=~ a b) c)"),
        ("a ?? b ?? c", "(?? a (?? b c))"),
        ("a ?? 0 + 1", "(?? a (+ 0 1))"),
        ("1..limit ?? 10", "(.. 1 (?? limit 10))"),
        ("0..<n + 1", "(..< 0 (+ n 1))"),
        ("a < 1..2", "(< a (.. 1 2))"),
        ("a = b and c != d or e", "(or (and (= a b) (!= c d)) e)"),
        ("a or b and c", "(or a (and b c))"),
        ("not a = b", "(not (= a b))"),
        ("not a and b", "(and (not a) b)"),
        ("a and not b", "(and a (not b))"),
        ("a or not not b", "(or a (not (not b)))"),
        ("-a * b", "(* (- a) b)"),
        ("- - a", "(- (- a))"),
        ("(a + b) * c", "(* (+ a b) c)"),
        ("((a))", "a"),
        ("(a > 1) ^ (b > 1)", "(^ (> a 1) (> b 1))"),
        ("a ?? (b < c)", "(?? a (< b c))"),
        ("$limit + self", "(+ $limit self)"),
        ("arrow::flint + `type`", "(+ arrow::flint type)"),
        ("empty? and save!", "(and empty? save!)"),
        // `join`, `left` and `full` are names where an operand begins.
        ("join + left * full", "(+ join (* left full))"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn a_minus_directly_before_a_literal_is_part_of_it() {
    // §2: so `-128` can be an `i8`. After an operand it subtracts.
    for (source, tree) in [
        ("-128", "-128"),
        ("- 128", "(- 128)"),
        ("-12.50 * -1e6", "(* -12.50 -1e6)"),
        ("-0xff", "-0xff"),
        ("5-2", "(- 5 2)"),
        ("n -2", "(- n 2)"),
        ("- -1", "(- -1)"),
        ("-a", "(- a)"),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn ranges_and_comparisons_do_not_chain() {
    for (source, at) in [
        ("a < b < c", "<"),
        ("a = b != c", "!="),
        ("a > 1 ^ b > 1", ">"),
        ("1..2..3", ".."),
        ("1..<2..3", ".."),
        ("x and a <= b + 1 >= c", ">="),
    ] {
        assert_eq!(
            refused(source),
            ("syntax.chained_operator", at.into()),
            "{source}"
        );
    }
    assert_eq!(parsed("a < b and b < c"), "(and (< a b) (< b c))");
    assert_eq!(parsed("(a < b) = c"), "(= (< a b) c)");
}

#[test]
fn not_only_begins_an_operand_that_binds_as_loosely_as_it() {
    for source in ["a = not b", "a + not b", "-not a", "a ?? not b"] {
        assert_eq!(
            refused(source),
            ("syntax.unexpected_token", "not".into()),
            "{source}"
        );
    }
    assert_eq!(parsed("a = (not b)"), "(= a (not b))");
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("", "syntax.unexpected_end", ""),
        ("a +", "syntax.unexpected_end", ""),
        ("(a", "syntax.unexpected_end", ""),
        ("a + )", "syntax.unexpected_token", ")"),
        ("(a b)", "syntax.unexpected_token", "b"),
        ("a b", "syntax.unexpected_token", "b"),
        ("a left b", "syntax.unexpected_token", "left"),
        ("a + `join` b", "syntax.unexpected_token", "b"),
        ("a `join` b", "syntax.unexpected_token", "`join`"),
        ("a + 'x", "syntax.unexpected_token", "'x"),
        ("a + 1x", "syntax.invalid_number", "1x"),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
}

#[test]
fn spans_leave_out_the_parentheses_around_a_node_but_cover_those_inside() {
    let source = "((a + b)) * c";
    let e = parse_expr(source).unwrap();
    assert_eq!(e.span.text(source), Some("((a + b)) * c"));
    let ExprKind::Binary { lhs, .. } = &e.kind else {
        panic!()
    };
    assert_eq!(lhs.span.text(source), Some("a + b"));
    let e = parse_expr("( a )").unwrap();
    assert_eq!(e.span, Span::new(2, 3));
}

/// A tree as deep as `depth`, built each way a tree gets deep.
fn deep(depth: usize) -> [String; 5] {
    let n = depth - 1;
    [
        format!("{}a{}", "(".repeat(n), ")".repeat(n)),
        format!("{}a", "- ".repeat(n)),
        format!("{}a", "not ".repeat(n)),
        format!("a{}", " + a".repeat(n)),
        format!("a{}", " ?? a".repeat(n)),
    ]
}

#[test]
fn a_tree_may_be_as_deep_as_max_depth_and_no_deeper() {
    for source in deep(MAX_DEPTH) {
        assert!(parse_expr(&source).is_ok(), "{}", &source[..20]);
    }
    for source in deep(MAX_DEPTH + 1) {
        let e = parse_expr(&source).unwrap_err();
        assert_eq!(e.kind, ParseErrorKind::TooDeep, "{}", &source[..20]);
    }
}

#[test]
fn parentheses_count_as_a_level() {
    // §6.3: `((a))` and `- - a` are 3 deep.
    // Each `(- …)` adds 2, so this is as deep as the limit allows.
    let n = (MAX_DEPTH - 2) / 2;
    let source = format!("- {}a{}", "(- ".repeat(n), ")".repeat(n));
    assert_eq!(1 + 2 * n + 1, MAX_DEPTH);
    assert!(parse_expr(&source).is_ok());
    let e = parse_expr(&format!("- {source}")).unwrap_err();
    assert_eq!(e.kind, ParseErrorKind::TooDeep);
}

#[test]
fn nesting_and_chains_add_up() {
    // Neither is too deep alone, but together the tree is.
    let half = MAX_DEPTH / 2 + 1;
    let chain = " + a".repeat(half);
    for source in [
        format!("{}a{chain}", "not ".repeat(half)),
        format!("{}a{chain}{}", "(b * ".repeat(half), ")".repeat(half)),
        format!("{}(a{chain})", "- ".repeat(half)),
    ] {
        let e = parse_expr(&source).unwrap_err();
        assert_eq!(e.kind, ParseErrorKind::TooDeep, "{}", &source[..20]);
    }
}

#[test]
fn operands_side_by_side_are_not_nested() {
    // A balanced tree of 1024 parenthesised operands is 21 deep, though
    // the parser goes into and out of parentheses 2047 times.
    let mut source = "(a)".to_owned();
    for _ in 0..10 {
        source = format!("({source} + {source})");
    }
    assert!(parse_expr(&source).is_ok());
}

#[test]
fn the_error_is_at_the_operator_that_makes_the_tree_too_deep() {
    let source = format!("a{}", " + a".repeat(MAX_DEPTH));
    let e = parse_expr(&source).unwrap_err();
    assert_eq!(e.span.text(&source), Some("+"));
    assert_eq!(e.span.start(), source.len() - 3);
}

#[test]
fn a_very_deep_script_is_refused_without_overflowing_the_stack() {
    for source in deep(1_000_000) {
        assert_eq!(parse_expr(&source).unwrap_err().code(), "syntax.too_deep");
    }
}

/// A field's name, as written: bare, or quoted.
fn field() -> impl Strategy<Value = String> {
    prop_oneof!["[a-z]{1,3}[?!]?", "`x( [a-z])?`"].prop_filter("keywords are not names", |s| {
        rocoto_syntax::lexer::Keyword::from_text(s.trim_end_matches(['?', '!'])).is_none()
    })
}

/// A random tree, written with every operand parenthesised, as text.
fn tree() -> impl Strategy<Value = String> {
    let leaf = prop_oneof![
        "[a-z][a-z0-9_]{0,3}[?!]?",
        "`[a-z]( [a-z]{1,2})?`",
        "\\$[a-z]{1,3}",
        "-?(0|[1-9][0-9]{0,3}|0x[0-9a-f]{1,3}|[0-9]\\.[0-9]{1,2}|[0-9]e[0-9])",
        Just("self".to_owned()),
        "[a-z]{1,3}::[a-z]{1,3}",
        "\"[a-z #]{0,3}(\\\\[nt\\\\\"#])?\"",
        "r\"[a-z\\\\]{0,3}\"|b\"[a-z]{0,2}(\\\\x7f)?\"|br\"\\\\d\"",
    ]
    .prop_filter("keywords are not names", |s| {
        s.split("::").all(|word| {
            let word = word.trim_end_matches(['?', '!']);
            rocoto_syntax::lexer::Keyword::from_text(word).is_none()
                && !["join", "compose", "left", "full"].contains(&word)
        })
    });
    leaf.prop_recursive(6, 64, 2, |inner| {
        prop_oneof![
            (
                inner.clone(),
                any::<prop::sample::Index>(),
                inner.clone(),
                " {0,2}"
            )
                .prop_map(|(a, i, b, sp)| {
                    let op = BinaryOp::ALL[i.index(BinaryOp::ALL.len())];
                    format!("({a}){sp} {} {sp}({b})", op.as_str())
                }),
            (inner.clone(), prop::bool::ANY).prop_map(|(a, neg)| {
                let op = if neg { UnaryOp::Neg } else { UnaryOp::Not };
                format!("{} ({a})", op.as_str())
            }),
            inner.clone().prop_map(|a| format!("(({a}))")),
            (inner.clone(), field(), " {0,2}").prop_map(|(a, f, sp)| format!("({a}){sp}.{sp}{f}")),
            (
                inner.clone(),
                prop::collection::vec(inner.clone(), 0..3),
                ",?"
            )
                .prop_map(|(f, args, comma)| {
                    // A trailing comma only after an argument.
                    let comma = if args.is_empty() { "" } else { comma.as_str() };
                    format!("({f})({}{comma})", args.join(", "))
                }),
            (inner.clone(), inner.clone()).prop_map(|(a, i)| format!("({a})[{i}]")),
            (inner.clone(), entries(inner.clone()), " {0,2}")
                .prop_map(|(a, es, sp)| format!("({a}){sp}{{{sp}{es}{sp}}}")),
            (entries(inner.clone()), "(tuple ?)?")
                .prop_map(|(es, word)| format!("{word}{{ {es} }}")),
            (inner.clone(), "[a-z ]{0,2}", " {0,2}")
                .prop_map(|(a, t, sp)| format!("\"{t}#{{{sp}({a}){sp}}}{t}\"")),
            (
                inner.clone(),
                inner.clone(),
                prop::collection::vec((inner.clone(), inner.clone()), 0..2),
                prop::option::of(inner.clone()),
                " {0,2}"
            )
                .prop_map(|(c, b, more, otherwise, sp)| {
                    // A body's value in parentheses, since alone the text
                    // of a body `{ a }` would be a tuple.
                    let mut out = format!("if{sp} ({c}){sp} {{ ({b}) }}");
                    for (c, b) in more {
                        out += &format!(" else{sp} if ({c}) {{{sp}({b}); }}");
                    }
                    if let Some(o) = otherwise {
                        out += &format!("{sp} else {{ ({o}) }}");
                    }
                    out
                }),
            (inner.clone(), inner.clone()).prop_map(|(c, b)| format!("while ({c}) {{ ({b}); }}")),
            (inner.clone(), inner.clone(), inner.clone(), inner.clone()).prop_map(
                |(s, g, b, c)| {
                    format!("match ({s}) {{ a where ({g}) => ({b}), _ => {{ ({c}); }} }}")
                }
            ),
            (inner.clone(), inner.clone())
                .prop_map(|(i, b)| format!("for {{ a, ... }} in ({i}) {{ ({b}); }}")),
            inner.clone().prop_map(|a| format!("(return ({a}))")),
            (inner.clone(), inner.clone()).prop_map(|(a, p)| format!("(({a}) where ({p}))")),
            (inner.clone(), inner.clone(), inner.clone()).prop_map(|(a, m, n)| {
                format!("(({a}) order by {{ k desc, j }} offset ({m}) limit ({n}))")
            }),
            inner
                .clone()
                .prop_map(|a| format!("(({a}) group g by {{ k }} ungroup g)")),
            inner
                .clone()
                .prop_map(|a| format!("(({a}) rename {{ a -> b, c -> d }} traverse {{ b -> d }})")),
            inner
                .clone()
                .prop_map(|a| format!("(|x, {{ y, ... }}: tuple {{}}| ({a}))")),
            prop_oneof![Just("(break)"), Just("(continue)"), Just("(return)")]
                .prop_map(str::to_owned),
            (
                inner.clone(),
                prop::sample::select(vec![
                    "_",
                    "some(n)",
                    "a | b",
                    "s @ (a | b)",
                    "w::r { a, ... }",
                    "{ a: 1..<2 }",
                    "\"a\"",
                ])
            )
                .prop_map(|(a, p)| format!("({a}) is {p}")),
            (
                prop::collection::vec((inner.clone(), "(let v = |v := |w := x, v := )?"), 0..3),
                prop::option::of(inner)
            )
                .prop_filter("a block is never empty", |(stmts, value)| {
                    !stmts.is_empty() || value.is_some()
                })
                .prop_map(|(stmts, value)| {
                    let stmts: String = stmts.iter().map(|(e, s)| format!("{s}({e}); ")).collect();
                    let value = value.map(|v| format!("({v}) ")).unwrap_or_default();
                    format!("{{ {stmts}{value}}}")
                }),
        ]
    })
}

/// A brace form's entries, as text, with values from `value`.
fn entries(value: impl Strategy<Value = String> + Clone) -> impl Strategy<Value = String> {
    let entry = prop_oneof![
        field(),
        (field(), value.clone()).prop_map(|(f, v)| format!("{f}: ({v})")),
        (
            prop::option::of(value),
            prop::collection::vec(field(), 1..3)
        )
            .prop_map(|(v, names)| {
                let v = v.map(|v| format!("({v})")).unwrap_or_default();
                format!("...{v} except {{ {} }}", names.join(", "))
            }),
        Just("...".to_owned()),
    ];
    (prop::collection::vec(entry, 0..3), ",?").prop_map(|(es, comma)| {
        // A trailing comma only after an entry.
        let comma = if es.is_empty() { "" } else { comma.as_str() };
        format!("{}{comma}", es.join(", "))
    })
}

/// Checks that each node's span is its own text, and holds its children's.
fn spans_are_texts(source: &str, e: &Expr) {
    let text = e.span.text(source).expect("a span on character boundaries");
    let again = parse_expr(text).unwrap_or_else(|err| panic!("{text:?}: {err}"));
    assert_eq!(sexp(&again), sexp(e), "{text:?}");
    for child in e.children() {
        assert!(child.span.start() >= e.span.start() && child.span.end() <= e.span.end());
        spans_are_texts(source, child);
    }
}

proptest! {
    #[test]
    fn every_node_s_span_is_the_text_that_parses_as_it(source in tree()) {
        let e = parse_expr(&source).unwrap_or_else(|err| panic!("{source:?}: {err}"));
        spans_are_texts(&source, &e);
    }

    #[test]
    fn any_tokens_parse_or_are_refused_with_a_span_in_the_script(
        source in "[a-c1 ()+*?<.=-]{0,30}|(not |and |or |join |- |\\( |\\) |a |1 |< |\\?\\? |\\.\\. ){0,12}|(\\{ |\\} |a |, |: |\\.\\.\\. |except |tuple |1 |\\( |\\) ){0,14}",
    ) {
        match parse_expr(&source) {
            Ok(e) => spans_are_texts(&source, &e),
            Err(e) => prop_assert!(e.span.end() <= source.len()),
        }
    }
}
