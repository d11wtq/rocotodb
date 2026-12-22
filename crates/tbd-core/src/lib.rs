//! Core relational model for tbd.
//!
//! This crate is deliberately free of any storage, execution or language
//! concerns. It defines:
//!
//! - [`types`]: scalar types, values, headings and tuples.
//! - [`ir`]: the relational algebra IR that every language frontend lowers to.
//! - [`operators`]: the registry that scalar operator calls resolve against.
//! - [`inline`]: expands calls of user-defined operators into their bodies.
//! - [`typecheck`]: static checking of IR against a catalog, producing headings.
//!
//! Errors produced here carry a [`Span`] into the original source so that the
//! frontend can render diagnostics in its own terms.

pub mod inline;
pub mod ir;
pub mod operators;
pub mod typecheck;
pub mod types;

pub use types::{Heading, ScalarType, Tuple, Value};

/// A byte range into the source text a statement was parsed from.
///
/// IR built programmatically (not from source) uses [`Span::NONE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub const NONE: Span = Span { start: 0, end: 0 };

    pub fn new(start: usize, end: usize) -> Self {
        Span { start, end }
    }

    /// The smallest span covering both `self` and `other`.
    pub fn to(self, other: Span) -> Span {
        Span::new(self.start.min(other.start), self.end.max(other.end))
    }
}
