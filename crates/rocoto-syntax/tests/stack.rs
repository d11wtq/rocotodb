// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The deepest trees the language allows parse, print and drop on any
//! thread, however small its stack: the stack grows when it runs low
//! (`rocoto_syntax::stack`). A failure here is a crash, not a panic, so
//! these run in a thread of their own, with a small stack.

use rocoto_syntax::parser::MAX_DEPTH;
use rocoto_syntax::{parse_expr, parse_pattern, parse_type, print};

/// Each way to nest an expression, as deep as the limit allows.
fn deepest() -> Vec<String> {
    let n = MAX_DEPTH - 1;
    let nested = |open: &str, close: &str| format!("{}a{}", open.repeat(n), close.repeat(n));
    vec![
        nested("(", ")"),
        nested("f(", ")"),
        nested("a[", "]"),
        nested("x.m(", ")"),
        nested("- ", ""),
        nested("not ", ""),
        nested("return ", ""),
        nested("|x| ", ""),
        format!("a{}", " where a".repeat(n)),
        format!("a{}", " order by { k }".repeat(n)),
        format!("a{}", " group g by { k }".repeat(n)),
        format!("a{}", " ungroup g".repeat(n)),
        format!("a{}", " rename { a -> b }".repeat(n)),
        format!("a{}", " traverse { a -> b }".repeat(n)),
        // Each `limit (` is two levels.
        format!(
            "{}a{}",
            "a order by { k } limit (".repeat(n / 2),
            ")".repeat(n / 2)
        ),
        // Each `where (` is two levels.
        format!("{}a{}", "a where (".repeat(n / 2), ")".repeat(n / 2)),
        // Each `a + return` is two levels.
        format!("{}a", "a + return ".repeat(n / 2)),
        nested("a ?? ", ""),
        nested("s { a: ", " }"),
        nested("s { ...", " }"),
        nested("{ a: ", " }"),
        nested("{ x; ", " }"),
        nested("{ let x = ", "; }"),
        // A string is a level, and holds the rest.
        format!("\"#{{{}a{}}}\"", "(".repeat(n - 1), ")".repeat(n - 1)),
        // Each `(-` is two levels.
        format!("{}a{}", "(-".repeat(n / 2), ")".repeat(n / 2)),
        // The innermost body, `{ b }`, is two levels, one more than `a`.
        format!("{}a{}", "if ".repeat(n - 1), " { b }".repeat(n - 1)),
        format!("{}a{}", "while ".repeat(n - 1), " { b }".repeat(n - 1)),
        format!("{}a{}", "for x in ".repeat(n - 1), " { b }".repeat(n - 1)),
        // Each body is two: the `if` or `while`, and its block.
        format!("{}a{}", "if a { ".repeat(n / 2), " }".repeat(n / 2)),
        format!(
            "{}a{}",
            "if a { b } else if c { ".repeat(n / 2),
            " }".repeat(n / 2)
        ),
        format!("{}a{}", "while a { ".repeat(n / 2), " }".repeat(n / 2)),
        format!("{}a{}", "for x in r { ".repeat(n / 2), " }".repeat(n / 2)),
        // The innermost arm's body, `b`, is as deep as `a`.
        nested("match ", " { _ => b }"),
        nested("match x { _ => ", " }"),
        nested("match x { _ where ", " => b }"),
        format!("{}a{} is b", "(".repeat(n - 1), ")".repeat(n - 1)),
        format!("a is {}b{}", "(".repeat(n - 1), ")".repeat(n - 1)),
        // An `is` in the head at each level.
        format!(
            "{}a{}",
            "if x is s @ a { ".repeat(n / 2),
            " }".repeat(n / 2)
        ),
    ]
}

#[test]
fn the_deepest_trees_parse_and_print_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(32 * 1024)
        .spawn(|| {
            for source in deepest() {
                let e =
                    parse_expr(&source).unwrap_or_else(|err| panic!("{}: {err}", &source[..12]));
                let text = print::expr(&e);
                let again = parse_expr(&text).unwrap();
                assert!(again.same_tree(&e), "{}", &source[..12]);
                // Both trees are dropped here, on the small stack too.
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

/// Each way to nest a type, as deep as the limit allows.
fn deepest_types() -> Vec<String> {
    let n = MAX_DEPTH - 1;
    let nested = |open: &str, close: &str| format!("{}a{}", open.repeat(n), close.repeat(n));
    vec![
        nested("(", ")"),
        nested("a<", ">"),
        nested("fn(", ")"),
        nested("fn() -> ", ""),
        nested("tuple { a: ", " }"),
        nested("", "[]"),
        nested("", "?"),
        // Each level is three: the array, the parentheses and the function.
        format!("{}a{}", "(fn() -> ".repeat(n / 3), ")[]".repeat(n / 3)),
    ]
}

/// Each way to nest a pattern, as deep as the limit allows.
fn deepest_patterns() -> Vec<String> {
    let n = MAX_DEPTH - 1;
    let nested = |open: &str, close: &str| format!("{}a{}", open.repeat(n), close.repeat(n));
    vec![
        nested("(", ")"),
        nested("a @ ", ""),
        nested("some(", ")"),
        nested("a { b: ", " }"),
        nested("{ b: ", " }"),
        // Each level is two: the parentheses and the alternatives.
        format!("{}a{}", "(a | ".repeat(n / 2), ")".repeat(n / 2)),
    ]
}

#[test]
fn the_deepest_types_parse_and_print_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(|| {
            for source in deepest_types() {
                let t =
                    parse_type(&source).unwrap_or_else(|err| panic!("{}: {err}", &source[..12]));
                let text = print::ty(&t);
                let again = parse_type(&text).unwrap();
                assert!(again.same_tree(&t), "{}", &source[..12]);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn the_deepest_patterns_parse_and_print_on_a_small_stack() {
    // Smaller than the guard's red zone, so that the first guard moves to a
    // new segment, and a recursion that skips the guard overflows this
    // stack even with frames as small as the printer's.
    std::thread::Builder::new()
        .stack_size(32 * 1024)
        .spawn(|| {
            for source in deepest_patterns() {
                let p =
                    parse_pattern(&source).unwrap_or_else(|err| panic!("{}: {err}", &source[..12]));
                let text = print::pattern(&p);
                let again = parse_pattern(&text).unwrap();
                assert!(again.same_tree(&p), "{}", &source[..12]);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn the_deepest_trees_drop_on_a_small_stack() {
    // Built here, and dropped on a stack smaller than the guard's red zone,
    // so that a drop that skips the guard overflows it (`ast::drop`).
    let exprs: Vec<_> = deepest().iter().map(|s| parse_expr(s).unwrap()).collect();
    let types: Vec<_> = deepest_types()
        .iter()
        .map(|s| parse_type(s).unwrap())
        .collect();
    let patterns: Vec<_> = deepest_patterns()
        .iter()
        .map(|s| parse_pattern(s).unwrap())
        .collect();
    std::thread::Builder::new()
        .stack_size(32 * 1024)
        .spawn(move || drop((exprs, types, patterns)))
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn the_deepest_trees_are_refused_on_a_small_stack_when_text_follows() {
    // The parser drops the tree it built when text follows it, on the
    // caller's stack, before it returns the error.
    std::thread::Builder::new()
        .stack_size(32 * 1024)
        .spawn(|| {
            for source in deepest() {
                assert!(
                    parse_expr(&format!("{source} )")).is_err(),
                    "{}",
                    &source[..12]
                );
            }
            for source in deepest_types() {
                assert!(
                    parse_type(&format!("{source} )")).is_err(),
                    "{}",
                    &source[..12]
                );
            }
            for source in deepest_patterns() {
                assert!(
                    parse_pattern(&format!("{source} )")).is_err(),
                    "{}",
                    &source[..12]
                );
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
