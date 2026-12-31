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
use rocoto_syntax::ast::Expr;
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
            assert!(expr.same_tree(&again), "{source:?} printed as {text:?}");
            assert_eq!(print::expr(&again), text);
        }
        Err(e) => assert!(e.span.text(source).is_some(), "{e:?}"),
    }
});

/// Checks the node `e`, which is `depth` deep.
fn check(source: &str, e: &Expr, depth: usize) {
    assert!(depth <= MAX_DEPTH);
    assert!(e.span.text(source).is_some(), "{e:?}");
    for child in e.children() {
        assert!(child.span.start() >= e.span.start() && child.span.end() <= e.span.end());
        check(source, child, depth + 1);
    }
}
