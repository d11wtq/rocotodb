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

#![no_main]

use libfuzzer_sys::fuzz_target;
use rocoto_syntax::ast::{Expr, ExprKind};
use rocoto_syntax::parser::MAX_DEPTH;
use rocoto_syntax::{parse_expr, print};

fuzz_target!(|data: &[u8]| {
    let Ok(source) = std::str::from_utf8(data) else {
        return;
    };
    match parse_expr(source) {
        Ok(expr) => {
            check(source, &expr, 1);
            let text = print::expr(&expr);
            let again = parse_expr(&text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
            assert!(same(&expr, &again), "{source:?} printed as {text:?}");
            assert_eq!(print::expr(&again), text);
        }
        Err(e) => assert!(e.span.text(source).is_some(), "{e:?}"),
    }
});

/// Checks the node `e`, which is `depth` deep.
fn check(source: &str, e: &Expr, depth: usize) {
    assert!(depth <= MAX_DEPTH);
    assert!(e.span.text(source).is_some(), "{e:?}");
    let children: &[&Expr] = match &e.kind {
        ExprKind::Unary { operand, .. } => &[operand],
        ExprKind::Binary { lhs, rhs, .. } => &[lhs, rhs],
        ExprKind::Path(_) | ExprKind::Number(_) | ExprKind::Param(_) | ExprKind::SelfValue => &[],
    };
    for child in children {
        assert!(child.span.start() >= e.span.start() && child.span.end() <= e.span.end());
        check(source, child, depth + 1);
    }
}

/// Whether `a` and `b` are the same tree, wherever each was written.
fn same(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Unary { op, operand }, ExprKind::Unary { op: o, operand: x }) => {
            op == o && same(operand, x)
        }
        (
            ExprKind::Binary { op, lhs, rhs },
            ExprKind::Binary {
                op: o,
                lhs: l,
                rhs: r,
            },
        ) => op == o && same(lhs, l) && same(rhs, r),
        (ExprKind::Unary { .. } | ExprKind::Binary { .. }, _)
        | (_, ExprKind::Unary { .. } | ExprKind::Binary { .. }) => false,
        (x, y) => x == y,
    }
}
