// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Patterns as written (§6.2), for `match` arms and `x is p`.
//!
//! ```text
//!   _                               Wildcard
//!   n, order_status::shipped        Path
//!   s @ shipped                     Bind
//!   pending | shipped               Or
//! ```
//!
//! Whether a name binds a variable, or is a variant or a constant, is the
//! checker's to work out, since it depends on the matched type: a bare
//! name is a [`PatternKind::Path`] of one segment either way.

use rocoto_ir::Span;

use super::{Ident, Path};

/// A pattern, and where it was written.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    /// What it is.
    pub kind: PatternKind,
    /// Where it was written, without parentheses around it.
    pub span: Span,
}

/// What a pattern is.
#[derive(Clone, Debug, PartialEq)]
pub enum PatternKind {
    /// `_`, which matches anything.
    Wildcard,
    /// A name or path: a new variable, a variant, or a constant.
    Path(Path),
    /// `name @ p`: what `p` matches, bound to `name`.
    Bind {
        /// The name it is bound to.
        name: Ident,
        /// What it must match.
        pattern: Box<Pattern>,
    },
    /// `p | q | …`: two or more alternatives, in order.
    Or(Vec<Pattern>),
}

impl Pattern {
    /// The patterns directly in this one, in order.
    pub fn children(&self) -> Vec<&Pattern> {
        match &self.kind {
            PatternKind::Or(alts) => alts.iter().collect(),
            PatternKind::Bind { pattern, .. } => vec![pattern],
            PatternKind::Wildcard | PatternKind::Path(_) => vec![],
        }
    }

    /// Whether `self` and `other` are the same pattern as written,
    /// wherever each was written.
    ///
    /// ```
    /// use rocoto_syntax::parse_pattern;
    ///
    /// let p = |s| parse_pattern(s).unwrap();
    /// assert!(p("s @ (a | b) | c").same_tree(&p("(s@((a)|b))|(c)")));
    /// for (a, b) in [
    ///     ("_", "a"), ("a", "b"), ("a::b", "a"), ("a | b", "a | c"), ("a | b", "a | b | c"),
    ///     ("a | b", "a"), ("a @ b", "a @ c"), ("a @ b", "c @ b"), ("a @ b", "b"),
    /// ] {
    ///     assert!(!p(a).same_tree(&p(b)), "{a} {b}");
    /// }
    /// ```
    pub fn same_tree(&self, other: &Pattern) -> bool {
        crate::stack::guard(|| self.same_node(other))
    }

    /// The body of [`Pattern::same_tree`], for one node and what is under
    /// it.
    fn same_node(&self, other: &Pattern) -> bool {
        let same_all = |a: &[Pattern], b: &[Pattern]| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same_tree(y))
        };
        match (&self.kind, &other.kind) {
            (PatternKind::Wildcard, PatternKind::Wildcard) => true,
            (PatternKind::Path(a), PatternKind::Path(b)) => a == b,
            (
                PatternKind::Bind {
                    name: m,
                    pattern: p,
                },
                PatternKind::Bind {
                    name: n,
                    pattern: q,
                },
            ) => m.name == n.name && p.same_tree(q),
            (PatternKind::Or(a), PatternKind::Or(b)) => same_all(a, b),
            _ => false,
        }
    }
}
