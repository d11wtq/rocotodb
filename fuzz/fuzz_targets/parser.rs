// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The parser on any input: it must not panic or overflow the stack, and
//! a tree it gives must keep the promises later passes rely on.
//!
//! ```text
//!   - no node is deeper than MAX_DEPTH
//!   - each node's span lies within the script, on character boundaries
//!   - each child's span lies within its parent's
//!   - an error's span lies within the script
//!   - printing the tree and parsing that gives the same tree, which
//!     prints the same text again
//! ```
//!
//! Each input is tried as an expression, as a script, which keeps the
//! same promises for every statement, as a type, and as a pattern.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rocoto_syntax::ast::{Expr, Pattern, Script, Type};
use rocoto_syntax::parser::MAX_DEPTH;
use rocoto_syntax::{parse_expr, parse_pattern, parse_script, parse_type, print};

fuzz_target!(|data: &[u8]| {
    let Ok(source) = std::str::from_utf8(data) else {
        return;
    };
    match parse_expr(source) {
        Ok(expr) => {
            check(source, &expr, 1);
            let text = print::expr(&expr);
            let again = parse_expr(&text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
            assert!(expr.same_tree(&again), "{source:?} printed as {text:?}");
            assert_eq!(print::expr(&again), text);
        }
        Err(e) => assert!(e.span.text(source).is_some(), "{e:?}"),
    }
    match parse_script(source) {
        Ok(script) => {
            for stmt in &script.stmts {
                assert!(stmt.span.text(source).is_some(), "{stmt:?}");
                for e in stmt.exprs() {
                    check(source, e, 1);
                }
            }
            let text = print::script(&script);
            let again = parse_script(&text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
            assert!(same(&script, &again), "{source:?} printed as {text:?}");
            assert_eq!(print::script(&again), text);
        }
        Err(e) => assert!(e.span.text(source).is_some(), "{e:?}"),
    }
    match parse_type(source) {
        Ok(t) => {
            check_type(source, &t, 1);
            let text = print::ty(&t);
            let again = parse_type(&text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
            assert!(t.same_tree(&again), "{source:?} printed as {text:?}");
            assert_eq!(print::ty(&again), text);
        }
        Err(e) => assert!(e.span.text(source).is_some(), "{e:?}"),
    }
    match parse_pattern(source) {
        Ok(p) => {
            check_pattern(source, &p, 1);
            let text = print::pattern(&p);
            let again = parse_pattern(&text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
            assert!(p.same_tree(&again), "{source:?} printed as {text:?}");
            assert_eq!(print::pattern(&again), text);
        }
        Err(e) => assert!(e.span.text(source).is_some(), "{e:?}"),
    }
});

/// Checks a pattern as [`check`] does an expression.
fn check_pattern(source: &str, p: &Pattern, depth: usize) {
    assert!(depth <= MAX_DEPTH);
    assert!(p.span.text(source).is_some(), "{p:?}");
    for child in p.children() {
        assert!(child.span.start() >= p.span.start() && child.span.end() <= p.span.end());
        check_pattern(source, child, depth + 1);
    }
}

/// Checks a type as [`check`] does an expression.
fn check_type(source: &str, t: &Type, depth: usize) {
    assert!(depth <= MAX_DEPTH);
    assert!(t.span.text(source).is_some(), "{t:?}");
    for child in t.children() {
        assert!(child.span.start() >= t.span.start() && child.span.end() <= t.span.end());
        check_type(source, child, depth + 1);
    }
}

/// Whether two scripts have the same statements, wherever each was
/// written.
fn same(a: &Script, b: &Script) -> bool {
    a.stmts.len() == b.stmts.len()
        && a.stmts.iter().zip(&b.stmts).all(|(x, y)| {
            x.same_shape(y) && x.exprs().iter().zip(y.exprs()).all(|(e, f)| e.same_tree(f))
        })
}

/// Checks the node `e`, which is `depth` deep.
fn check(source: &str, e: &Expr, depth: usize) {
    assert!(depth <= MAX_DEPTH);
    assert!(e.span.text(source).is_some(), "{e:?}");
    for child in e.children() {
        assert!(child.span.start() >= e.span.start() && child.span.end() <= e.span.end());
        check(source, child, depth + 1);
    }
}
