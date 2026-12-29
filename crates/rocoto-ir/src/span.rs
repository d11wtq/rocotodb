// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Spans: where in a script something was written.
//!
//! Every error a user sees points back into their script (§14.3), as
//! rustc's errors do. To make that possible, each token, AST node and
//! IR node remembers the stretch of source text it came from. That
//! stretch is a *span*: a start and an end, measured in bytes from the
//! beginning of the script.
//!
//! ```text
//!   source:  s where city = "Paris"
//!   offset:  0123456789...
//!                    ^^^^
//!                    Span { start: 8, end: 12 }  covers "city"
//! ```
//!
//! A span is *half-open*: `start` is the first byte inside it, and `end`
//! is the first byte after it, as with Rust's `start..end` ranges. So its
//! length is `end - start`, an empty span has `start == end`, and two
//! spans that touch, such as `0..4` and `4..9`, share no byte. An empty
//! span still has a position, which is useful for errors such as "expected
//! `;` here".
//!
//! Offsets count bytes, not characters. That is what Rust's `str` indexes
//! by, so `&source[span.range()]` gives the text back directly. A tool
//! that shows columns to a person converts bytes to characters itself,
//! once, when it prints.
//!
//! Offsets are `u32`, not `usize`. Spans are stored in every node of
//! every tree, so halving their size on 64-bit machines adds up, and
//! nobody sends a 4 GiB script. The server refuses a script longer than
//! [`MAX_SOURCE_LEN`] before it is parsed, so every offset fits.

use std::fmt;
use std::ops::Range;

/// The longest script, in bytes, that spans can describe.
///
/// Whatever accepts scripts must refuse a longer one before parsing it,
/// so that every offset inside it fits in a [`Span`].
pub const MAX_SOURCE_LEN: usize = u32::MAX as usize;

/// A half-open range of byte offsets, `start..end`, into a script.
///
/// See the [module documentation](self) for what spans are for and how
/// they measure.
///
/// ```
/// use rocoto_ir::Span;
///
/// let source = "s where city = \"Paris\"";
/// let city = Span::new(8, 12);
/// assert_eq!(city.text(source), Some("city"));
/// assert_eq!(city.len(), 4);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    start: u32,
    end: u32,
}

impl Span {
    /// The span from byte `start` up to, but not including, byte `end`.
    ///
    /// # Panics
    ///
    /// If `start > end`, or `end > MAX_SOURCE_LEN`. Spans are made by the
    /// lexer and parser from positions they have already read, and the
    /// script's length is checked before that, so either would be a bug
    /// in rocotodb, never something a user's input can cause.
    pub fn new(start: usize, end: usize) -> Self {
        assert!(
            start <= end,
            "a span cannot end ({end}) before it starts ({start})"
        );
        let end = u32::try_from(end).expect("scripts are limited to MAX_SOURCE_LEN bytes");
        // `start <= end`, so it fits too.
        Span {
            start: start as u32,
            end,
        }
    }

    /// The empty span at byte `at`: a position between two bytes.
    ///
    /// # Panics
    ///
    /// If `at > MAX_SOURCE_LEN`, for the reason given on [`Span::new`].
    ///
    /// ```
    /// use rocoto_ir::Span;
    ///
    /// let here = Span::empty(5);
    /// assert!(here.is_empty());
    /// assert_eq!(here.start(), 5);
    /// ```
    pub fn empty(at: usize) -> Self {
        Span::new(at, at)
    }

    /// The offset of the first byte in the span.
    pub fn start(self) -> usize {
        self.start as usize
    }

    /// The offset of the first byte after the span.
    pub fn end(self) -> usize {
        self.end as usize
    }

    /// How many bytes the span covers.
    pub fn len(self) -> usize {
        (self.end - self.start) as usize
    }

    /// Whether the span covers no bytes at all.
    pub fn is_empty(self) -> bool {
        self.start == self.end
    }

    /// The smallest span that covers both `self` and `other`, and
    /// anything between them.
    ///
    /// A parser uses this to give a node the span from its first token
    /// to its last:
    ///
    /// ```text
    ///   s where city = "Paris"
    ///   ^                        s           0..1
    ///                  ^^^^^^^   "Paris"     15..22
    ///   ^^^^^^^^^^^^^^^^^^^^^^   s.to(paris) 0..22
    /// ```
    ///
    /// ```
    /// use rocoto_ir::Span;
    ///
    /// let s = Span::new(0, 1);
    /// let paris = Span::new(15, 22);
    /// assert_eq!(s.to(paris), Span::new(0, 22));
    /// assert_eq!(paris.to(s), Span::new(0, 22));
    /// ```
    pub fn to(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    /// The span as a Rust range, for slicing the source.
    pub fn range(self) -> Range<usize> {
        self.start()..self.end()
    }

    /// The text the span covers in `source`.
    ///
    /// `None` if the span runs past the end of `source`, or if either end
    /// falls inside a multi-byte UTF-8 character, which would mean it
    /// belongs to a different script.
    pub fn text(self, source: &str) -> Option<&str> {
        source.get(self.range())
    }
}

impl From<Span> for Range<usize> {
    fn from(span: Span) -> Self {
        span.range()
    }
}

/// Shows a span as `start..end`, as Rust writes ranges.
impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}..{}", self.start, self.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_is_end_minus_start() {
        assert_eq!(Span::new(3, 10).len(), 7);
        assert_eq!(Span::new(3, 3).len(), 0);
    }

    #[test]
    fn only_a_span_with_equal_ends_is_empty() {
        assert!(Span::empty(4).is_empty());
        assert!(!Span::new(4, 5).is_empty());
    }

    #[test]
    #[should_panic(expected = "cannot end")]
    fn a_span_cannot_end_before_it_starts() {
        Span::new(5, 4);
    }

    // On a 32-bit target `MAX_SOURCE_LEN` is `usize::MAX`, so no offset
    // can pass it, and `+ 1` wouldn't compile.
    #[test]
    #[cfg(target_pointer_width = "64")]
    #[should_panic(expected = "MAX_SOURCE_LEN")]
    fn a_span_cannot_pass_the_longest_script() {
        Span::new(0, MAX_SOURCE_LEN + 1);
    }

    #[test]
    fn the_longest_script_still_fits() {
        let all = Span::new(0, MAX_SOURCE_LEN);
        assert_eq!(all.len(), MAX_SOURCE_LEN);
    }

    #[test]
    fn to_covers_the_gap_between_spans() {
        let a = Span::new(2, 4);
        let b = Span::new(9, 11);
        assert_eq!(a.to(b), Span::new(2, 11));
    }

    #[test]
    fn to_of_a_span_inside_another_is_the_outer_one() {
        let outer = Span::new(0, 20);
        let inner = Span::new(5, 6);
        assert_eq!(outer.to(inner), outer);
        assert_eq!(inner.to(outer), outer);
    }

    #[test]
    fn to_keeps_an_empty_span_s_position() {
        assert_eq!(Span::empty(3).to(Span::empty(8)), Span::new(3, 8));
    }

    #[test]
    fn text_is_none_past_the_end() {
        assert_eq!(Span::new(2, 9).text("abc"), None);
    }

    #[test]
    fn text_is_none_inside_a_character() {
        // In "fé", "é" is two bytes, 1..3, so a span ending at 2 splits it.
        assert_eq!(Span::new(0, 2).text("fé"), None);
        assert_eq!(Span::new(1, 3).text("fé"), Some("é"));
    }

    #[test]
    fn display_is_a_rust_range() {
        assert_eq!(Span::new(8, 12).to_string(), "8..12");
    }

    #[test]
    fn converts_to_a_range() {
        let r: Range<usize> = Span::new(1, 4).into();
        assert_eq!(r, 1..4);
    }
}
