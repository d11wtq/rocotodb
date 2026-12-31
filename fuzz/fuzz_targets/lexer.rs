// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Fuzzes the lexer (spec §2) with arbitrary scripts.
//!
//! A crash is a panic, an overflow (debug assertions are on) or a hang.
//! Beyond not crashing, every script must lex into items that cover it
//! in order, as `tokens_and_errors_cover_the_script_in_order` in
//! `crates/rocoto-syntax/tests/lexer.rs` checks for the scripts proptest
//! makes up:
//!
//! ```text
//!   let x = "a#{ b }"  // c
//!   ^^^ ~ ^ ~^~~ ^ ~^          items (^ and ~ take turns): in order,
//!                              apart, on character boundaries
//!      · · ·    · ·  ······    gaps: only whitespace and comments
//! ```
//!
//! Only an error for a string or interpolation left open may have an
//! empty span, and only at the end of the script, where it is the last
//! item.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rocoto_syntax::lexer::{LexError, LexErrorKind};
use rocoto_syntax::{Token, lex};

fuzz_target!(|data: &[u8]| {
    // The lexer takes text; other bytes never reach it.
    let Ok(source) = std::str::from_utf8(data) else {
        return;
    };
    let mut at = 0;
    let mut open = false;
    for item in lex(source) {
        assert!(!open, "an item follows the error for what was left open");
        let span = match item {
            Ok(token) => {
                visit(token, source);
                token.span
            }
            Err(LexError { kind, span }) => {
                open = matches!(kind, LexErrorKind::Unterminated { .. });
                span
            }
        };
        assert!(
            !span.is_empty() || (open && span.start() == source.len()),
            "empty span at {span}"
        );
        assert!(span.text(source).is_some(), "{span} splits a character");
        let gap = source.get(at..span.start());
        assert!(
            gap.is_some_and(is_trivia),
            "{at}..{} is not trivia",
            span.start()
        );
        at = span.end();
    }
    assert!(is_trivia(&source[at..]), "{at}.. is not trivia");
});

/// Reads a token the ways the parser will, none of which may panic.
fn visit(token: Token, source: &str) {
    assert!(token.text(source).is_some());
    let _ = token.name(source);
    let _ = token.raw_contents(source);
}

/// Whether `gap` is only whitespace and comments, with no bidi control
/// in a comment: such a comment is an error, never trivia.
fn is_trivia(mut gap: &str) -> bool {
    loop {
        gap = gap.trim_start_matches([' ', '\t', '\n', '\r']);
        match gap.strip_prefix("//") {
            Some(comment) => {
                let (line, rest) = comment.split_once('\n').unwrap_or((comment, ""));
                if line.chars().any(rocoto_syntax::lexer::bidi::is_control) {
                    return false;
                }
                gap = rest;
            }
            None => return gap.is_empty(),
        }
    }
}
