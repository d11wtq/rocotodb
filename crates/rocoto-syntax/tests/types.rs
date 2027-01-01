// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types (§3.3–§3.5): names and arguments, headings, function types and
//! suffixes, how far each reaches, and `let` with a type.

mod common;

use common::{parsed_type, refused, refused_type, script};
use proptest::prelude::*;
use rocoto_syntax::ast::{HeadingEntry, StmtKind, Type, TypeKind};
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};
use rocoto_syntax::{parse_expr, parse_script, parse_type, print};

#[test]
fn a_type_is_a_name_with_its_arguments() {
    for (source, tree) in [
        ("i32", "i32"),
        ("app::qty", "app::qty"),
        ("`unit price`", "unit price"),
        ("option<str>", "(option<> str)"),
        ("decimal<12, 2>", "(decimal<> #12 #2)"),
        ("decimal<12, SCALE>", "(decimal<> #12 SCALE)"),
        ("a<-1, 0x1f, 1.5, 1e3>", "(a<> #-1 #0x1f #1.5 #1e3)"),
        ("a<b<c>,>", "(a<> (b<> c))"),
        ("option<option<i32>>", "(option<> (option<> i32))"),
        ("a<>", "a"),
        // Contextual words are names here.
        ("tuple", "tuple"),
        ("relation::x", "relation::x"),
    ] {
        assert_eq!(parsed_type(source), tree, "{source}");
    }
}

#[test]
fn a_heading_lists_attributes_and_spreads() {
    for (source, tree) in [
        ("tuple {}", "(tuple)"),
        ("relation {}", "(relation)"),
        ("tuple { a: i32, b: str, }", "(tuple a: i32 b: str)"),
        ("tuple { ready?: bool }", "(tuple ready?: bool)"),
        (
            "relation { ...shipment, at: timestamp }",
            "(relation ...shipment at: timestamp)",
        ),
        (
            "tuple { ...app::s except { a, b } }",
            "(tuple ...app::s except a b)",
        ),
        ("relation { sno: sno, ... }", "(relation sno: sno ...)"),
        ("tuple { ... except { a } }", "(tuple ... except a)"),
        // A shape named `except`, then its except list.
        (
            "tuple { ...except except { a } }",
            "(tuple ...except except a)",
        ),
        ("tuple { ...except }", "(tuple ...except)"),
        ("tuple { t: tuple { u: i32 } }", "(tuple t: (tuple u: i32))"),
        ("tuple { a: i32 }[]", "([] (tuple a: i32))"),
    ] {
        assert_eq!(parsed_type(source), tree, "{source}");
    }
    // A quoted `tuple` is a name, and no `{` can follow a type.
    let refusal = refused_type("`tuple` { a: i32 }");
    assert_eq!(refusal, ("syntax.unexpected_token", "{".into()));
}

#[test]
fn a_function_type_s_result_reaches_as_far_as_it_can() {
    // §3.3, as in Rust.
    for (source, tree) in [
        ("fn()", "(fn)"),
        ("fn(i32, str,) -> bool", "(fn i32 str -> bool)"),
        ("fn(i32) -> i32[]", "(fn i32 -> ([] i32))"),
        ("fn(i32) -> i32?", "(fn i32 -> (? i32))"),
        ("(fn(i32) -> i32)[]", "([] (fn i32 -> i32))"),
        ("fn(i32)[]", "([] (fn i32))"),
        ("fn() -> fn() -> a", "(fn -> (fn -> a))"),
        ("fn(fn(a) -> b) -> c", "(fn (fn a -> b) -> c)"),
        ("option<fn(a) -> b>", "(option<> (fn a -> b))"),
    ] {
        assert_eq!(parsed_type(source), tree, "{source}");
    }
}

#[test]
fn suffixes_apply_left_to_right() {
    for (source, tree) in [
        ("i32[]", "([] i32)"),
        ("i32?", "(? i32)"),
        ("i32 ?", "(? i32)"),
        ("i32?[]", "([] (? i32))"),
        ("i32[]?", "(? ([] i32))"),
        ("i32[][]", "([] ([] i32))"),
        ("option<i32>?", "(? (option<> i32))"),
        // The lexer reads `??` whole; after a type it is two `?`.
        ("str??", "(? (? str))"),
        ("str???", "(? (? (? str)))"),
        ("str? ?", "(? (? str))"),
        ("(i32)", "i32"),
        ("((i32[]))?", "(? ([] i32))"),
        // A `?` is never part of a type's name (§3.5).
        ("`ready?`", "ready?"),
        ("`ready?`?", "(? ready?)"),
    ] {
        assert_eq!(parsed_type(source), tree, "{source}");
    }
}

#[test]
fn a_let_may_give_its_type() {
    for (source, stmts) in [
        ("let n: i32 = 0", "(let n: i32 0)"),
        ("let n: str? = x", "(let n: (? str) x)"),
        // `>=` after the arguments is `>` and then `=`.
        ("let n: option<i32>= 1", "(let n: (option<> i32) 1)"),
        ("let f: fn(i32) -> i32 = g", "(let f: (fn i32 -> i32) g)"),
        ("let a: i32[] = b; a", "(let a: ([] i32) b) (; a)"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
    let s = parse_script("let n: str?? = x").unwrap();
    assert_eq!(print::script(&s), "let n: str?? = x;\n");
    // In an expression, `>=` and `??` are operators as ever.
    assert!(parse_expr("{ let x = a >= b ?? c; x }").is_ok());
}

#[test]
fn what_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("", "syntax.unexpected_end", ""),
        ("1", "syntax.unexpected_token", "1"),
        ("()", "syntax.unexpected_token", ")"),
        ("(i32", "syntax.unexpected_end", ""),
        ("a::", "syntax.unexpected_end", ""),
        ("a::1", "syntax.unexpected_token", "1"),
        ("i32[", "syntax.unexpected_token", "["),
        ("i32[1]", "syntax.unexpected_token", "["),
        ("str ?? x", "syntax.unexpected_token", "x"),
        ("a<", "syntax.unexpected_end", ""),
        ("a<b c>", "syntax.unexpected_token", "c"),
        ("a<b", "syntax.unexpected_end", ""),
        ("a<1 + 2>", "syntax.unexpected_token", "+"),
        ("a<- 1>", "syntax.unexpected_token", "- 1"),
        ("a<1.abs()>", "syntax.unexpected_token", "1.abs()"),
        ("a>", "syntax.unexpected_token", ">"),
        ("fn", "syntax.unexpected_end", ""),
        ("fn i32", "syntax.unexpected_token", "i32"),
        ("fn(i32) ->", "syntax.unexpected_end", ""),
        ("tuple { a }", "syntax.unexpected_token", "}"),
        ("tuple { a: }", "syntax.unexpected_token", "}"),
        ("tuple { a: i32 b: i32 }", "syntax.unexpected_token", "b"),
        ("tuple { 1: i32 }", "syntax.unexpected_token", "1"),
        ("tuple { ...1 }", "syntax.unexpected_token", "1"),
        // The error at `1` comes first, not the one at `%` after it.
        ("tuple { ...1 % }", "syntax.unexpected_token", "1"),
        ("tuple { ...a 1 % }", "syntax.unexpected_token", "1"),
        (
            "tuple { ...a except { 1 } }",
            "syntax.unexpected_token",
            "1",
        ),
        // The error at `x` comes first, not the one at `%` after it.
        ("i32 x %", "syntax.unexpected_token", "x"),
        ("i32[ %", "syntax.unexpected_character", "%"),
    ] {
        assert_eq!(refused_type(source), (code, at.into()), "{source}");
    }
    let message = |s| parse_type(s).unwrap_err().to_string();
    assert_eq!(message("1"), "expected a type");
    assert_eq!(message("a<1 + 2>"), "expected `,` or `>`");
    assert_eq!(message("a<- 1>"), "expected a type or a number");
    // `let` reads its type before its `=`.
    let (code, at) = refused("{ let x: = 1; }");
    assert_eq!((code, at.as_str()), ("syntax.unexpected_token", "="));
}

#[test]
fn spans_run_over_the_type_without_its_parentheses() {
    let source = "((str)?)[]";
    let t = parse_type(source).unwrap();
    assert_eq!(t.span.text(source), Some(source));
    let TypeKind::Array(o) = &t.kind else {
        panic!()
    };
    assert_eq!(o.span.text(source), Some("(str)?"));
    let source = "let n: str?? = x";
    let s = parse_script(source).unwrap();
    let StmtKind::Let(l) = &s.stmts[0].kind else {
        panic!()
    };
    let TypeKind::Optional(inner) = &l.ty.as_ref().unwrap().kind else {
        panic!()
    };
    assert_eq!(inner.span.text(source), Some("str?"));
    let source = "(fn(i32) -> (str)?)[]";
    let t = parse_type(source).unwrap();
    let TypeKind::Array(f) = &t.kind else {
        panic!()
    };
    assert_eq!(f.span.text(source), Some("fn(i32) -> (str)?"));
    let TypeKind::Fn {
        result: Some(r), ..
    } = &f.kind
    else {
        panic!()
    };
    assert_eq!(r.span.text(source), Some("(str)?"));
    let source = "tuple { ...a::b except { c }, ... , ...d }";
    let TypeKind::Tuple(h) = parse_type(source).unwrap().into_kind() else {
        panic!()
    };
    let spans: Vec<_> = h
        .entries
        .iter()
        .map(|e| match e {
            HeadingEntry::Spread(s) => s.span.text(source).unwrap(),
            HeadingEntry::Attr { .. } => panic!(),
        })
        .collect();
    assert_eq!(spans, ["...a::b except { c }", "...", "...d"]);
    let source = "a<b>= x";
    let mut parser = rocoto_syntax::Parser::new(source);
    assert_eq!(parser.ty().unwrap().ty.span.text(source), Some("a<b>"));
}

#[test]
fn nested_types_count_towards_the_depth() {
    for (open, close) in [
        ("(", ")"),
        ("a<", ">"),
        ("fn(", ")"),
        ("fn() -> ", ""),
        ("tuple { a: ", " }"),
        ("", "[]"),
        ("", "?"),
    ] {
        let nested = |n: usize| format!("{}x{}", open.repeat(n), close.repeat(n));
        let depth = |n| parse_type(&nested(n)).map(|_| ()).map_err(|e| e.kind);
        // Each form is a level, and the name inside is one more.
        assert_eq!(depth(MAX_DEPTH - 1), Ok(()), "{open}{close}");
        assert_eq!(
            depth(MAX_DEPTH),
            Err(ParseErrorKind::TooDeep),
            "{open}{close}"
        );
        assert_eq!(
            depth(100_000),
            Err(ParseErrorKind::TooDeep),
            "{open}{close}"
        );
        // A form that opens before the name finds the limit on the way in,
        // so nothing after it is read: not even a character the lexer
        // refuses.
        if !open.is_empty() {
            let deep = format!("{}x %", open.repeat(100_000));
            let error = parse_type(&deep).map(|_| ()).map_err(|e| e.kind);
            assert_eq!(error, Err(ParseErrorKind::TooDeep), "{open}");
        }
    }
}

#[test]
fn a_let_s_type_counts_towards_its_block_s_depth() {
    let t = format!(
        "{}x{}",
        "(".repeat(MAX_DEPTH - 2),
        ")".repeat(MAX_DEPTH - 2)
    );
    assert!(parse_expr(&format!("{{ let a: {t} = 1; }}")).is_ok());
    let e = parse_expr(&format!("{{ {{ let a: {t} = 1; }} }}")).unwrap_err();
    assert_eq!(e.kind, ParseErrorKind::TooDeep);
}

/// Type text, spaced and parenthesised at random.
fn text() -> impl Strategy<Value = String> {
    let name = prop_oneof![
        "x[a-z]?",
        Just("`a b`".to_owned()),
        Just("tuple".to_owned())
    ];
    let leaf = (name.clone(), prop::option::of(name)).prop_map(|(a, b)| match b {
        Some(b) => format!("{a}::{b}"),
        None => a,
    });
    leaf.prop_recursive(5, 48, 3, |inner| {
        prop_oneof![
            (inner.clone(), " {0,2}").prop_map(|(t, sp)| format!("({sp}{t}{sp})")),
            (inner.clone(), "\\[\\]|\\?| \\?|\\?\\?").prop_map(|(t, s)| format!("({t}){s}")),
            (
                prop::collection::vec(inner.clone(), 0..3),
                prop::option::of(inner.clone())
            )
                .prop_map(|(ps, r)| {
                    let r = r.map(|r| format!(" -> ({r})")).unwrap_or_default();
                    format!("fn({}){r}", ps.join(", "))
                }),
            (
                "x[a-z]?",
                prop::collection::vec(prop_oneof![inner.clone(), "-?[0-9]{1,2}".boxed()], 1..3)
            )
                .prop_map(|(n, args)| format!("{n}<{}>", args.join(","))),
            (
                "tuple|relation",
                prop::collection::vec(
                    prop_oneof![
                        inner.prop_map(|t| format!("a: {t}")),
                        Just("...s except { b }".to_owned()),
                        Just("...".to_owned()),
                    ],
                    0..3
                )
            )
                .prop_map(|(word, es)| format!("{word} {{ {} }}", es.join(", "))),
        ]
    })
}

/// Checks that `t`'s span, and each type's under it, is text that parses
/// as that type.
fn spans_parse_as_their_types(source: &str, t: &Type) -> Result<(), TestCaseError> {
    let text = t.span.text(source).unwrap();
    let again = parse_type(text).map_err(|e| TestCaseError::fail(format!("{text:?}: {e}")))?;
    prop_assert!(again.same_tree(t), "{:?} in {:?}", text, source);
    for child in t.children() {
        spans_parse_as_their_types(source, child)?;
    }
    Ok(())
}

proptest! {
    #[test]
    fn every_type_s_span_is_the_text_that_parses_as_it(source in text()) {
        let t = parse_type(&source).unwrap_or_else(|e| panic!("{source:?}: {e}"));
        spans_parse_as_their_types(&source, &t)?;
    }
}
