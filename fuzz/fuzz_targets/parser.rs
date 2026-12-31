// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The parser on any input: it must not panic or overflow the stack, and
//! every span it gives, in a tree or an error, must lie within the
//! script, on character boundaries.
//!
//! So far the parser reads operands only; the checks grow with it.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rocoto_syntax::parse_expr;

fuzz_target!(|data: &[u8]| {
    let Ok(source) = std::str::from_utf8(data) else {
        return;
    };
    match parse_expr(source) {
        Ok(expr) => assert!(expr.span.text(source).is_some(), "{expr:?}"),
        Err(e) => assert!(e.span.text(source).is_some(), "{e:?}"),
    }
});
