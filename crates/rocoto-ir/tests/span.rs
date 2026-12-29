// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Spans through the crate's public API, used as the parser will use
//! them: one span per token, joined into one span per expression, and
//! sliced back out of the source.

use rocoto_ir::Span;

/// The span of each word in `source`, as a lexer would find them.
fn words(source: &str) -> Vec<Span> {
    let mut spans = vec![];
    let mut start = None;
    for (i, c) in source.char_indices().chain([(source.len(), ' ')]) {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                spans.push(Span::new(s, i));
                start = None;
            }
            _ => {}
        }
    }
    spans
}

#[test]
fn token_spans_slice_back_to_their_text() {
    let source = "s where città = \"Pàris\"";
    let texts: Vec<&str> = words(source)
        .into_iter()
        .map(|span| span.text(source).unwrap())
        .collect();
    assert_eq!(texts, ["s", "where", "città", "=", "\"Pàris\""]);
}

#[test]
fn joining_the_first_and_last_token_covers_the_expression() {
    let source = "  s where city = \"Paris\"  ";
    let tokens = words(source);
    let expr = tokens[0].to(*tokens.last().unwrap());
    assert_eq!(expr.text(source), Some("s where city = \"Paris\""));
}

#[test]
fn a_span_slices_source_as_a_range() {
    let source = "insert s [ ... ]";
    let span = Span::new(7, 8);
    assert_eq!(&source[span.range()], "s");
    assert_eq!(&source[std::ops::Range::from(span)], "s");
}
