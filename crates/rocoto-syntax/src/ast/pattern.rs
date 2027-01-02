// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Patterns as written (§6.2), for `match` arms and `x is p`.
//!
//! ```text
//!   _                               Wildcard
//!   n, order_status::shipped        Path
//!   some(n)                         Positional
//!   weapon::rifle { caliber, ... }  Named
//!   { sno, status: 20, ...rest }    Tuple
//!   20, -1, "London", b"\x00"       Literal
//!   0..<18, 65.., ..0               Range
//!   s @ shipped                     Bind
//!   pending | shipped               Or
//! ```
//!
//! Whether a name binds a variable, or is a variant or a constant, is the
//! checker's to work out, since it depends on the matched type: a bare
//! name is a [`PatternKind::Path`] of one segment either way.

use rocoto_ir::Span;

use super::{Expr, Ident, Path};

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
    /// A variant, and its fields by position: `some(n)`.
    Positional {
        /// The variant.
        path: Path,
        /// The fields' patterns, in order.
        fields: Vec<Pattern>,
    },
    /// A variant, and its fields by name: `weapon::rifle { caliber, ... }`.
    Named {
        /// The variant.
        path: Path,
        /// The fields.
        fields: Fields,
    },
    /// A tuple, by its attributes: `{ sno, status: 20, ... }`.
    Tuple(Fields),
    /// A literal, which matches a value equal to it: a number, a string
    /// with no interpolation, bytes, `true` or `false`.
    Literal(Expr),
    /// `a..b` or `a..<b`, either end of which may be left out.
    Range {
        /// The first value in the range, if written.
        start: Option<Box<Expr>>,
        /// The last value, or with `..<` the first after it, if written.
        end: Option<Box<Expr>>,
        /// Whether `end` is in the range: `..`, not `..<`.
        inclusive: bool,
    },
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

/// The fields in a pattern's braces.
#[derive(Clone, Debug, PartialEq)]
pub struct Fields {
    /// The fields named, in order.
    pub fields: Vec<FieldPattern>,
    /// The `...` that ends them, if written.
    pub rest: Option<Rest>,
}

/// One field in braces: `name: p`, or `name` alone, which binds it.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldPattern {
    /// The field's name.
    pub name: Ident,
    /// What it must match, or none for a name alone (§5, punning).
    pub pattern: Option<Pattern>,
}

/// `...`, or `...rest`, which binds the remaining fields as a tuple.
#[derive(Clone, Debug, PartialEq)]
pub struct Rest {
    /// The name the remaining fields are bound to, if any.
    pub name: Option<Ident>,
    /// Where it was written, from the `...`.
    pub span: Span,
}

impl Pattern {
    /// The patterns directly in this one, in order.
    pub fn children(&self) -> Vec<&Pattern> {
        match &self.kind {
            PatternKind::Positional { fields, .. } | PatternKind::Or(fields) => {
                fields.iter().collect()
            }
            PatternKind::Named { fields, .. } | PatternKind::Tuple(fields) => fields
                .fields
                .iter()
                .filter_map(|f| f.pattern.as_ref())
                .collect(),
            PatternKind::Bind { pattern, .. } => vec![pattern],
            PatternKind::Wildcard
            | PatternKind::Path(_)
            | PatternKind::Literal(_)
            | PatternKind::Range { .. } => vec![],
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
    ///     ("1", "2"), ("1", "-1"), ("\"a\"", "\"b\""), ("1", "\"1\""), ("1", "a"),
    ///     ("1..2", "1..<2"), ("1..2", "0..2"), ("1..2", "1..3"), ("1..", "1..2"),
    ///     ("..2", "1..2"), ("..1", "1.."), ("1..2", "1"),
    ///     ("a(b)", "a(c)"), ("a(b)", "b(b)"), ("a(b)", "a(b, c)"), ("a(b)", "a"),
    ///     ("a { b }", "c { b }"), ("a { b }", "a { c }"), ("a { b }", "a { b: c }"),
    ///     ("a { b: c }", "a { b }"), ("a { b: c }", "a { b: d }"), ("a { b }", "a { b, ... }"),
    ///     ("a { ... }", "a { ...c }"), ("a { ...b }", "a { ...c }"), ("a { b, ... }", "a { b }"),
    ///     ("{ b }", "a { b }"), ("{ b }", "{ c }"), ("{ b }", "{ b, c }"), ("a { b }", "a(b)"),
    /// ] {
    ///     assert!(!p(a).same_tree(&p(b)), "{a} {b}");
    /// }
    /// ```
    pub fn same_tree(&self, other: &Pattern) -> bool {
        rocoto_ir::stack::guard(|| self.same_node(other))
    }

    /// The body of [`Pattern::same_tree`], for one node and what is under
    /// it.
    fn same_node(&self, other: &Pattern) -> bool {
        let same_all = |a: &[Pattern], b: &[Pattern]| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same_tree(y))
        };
        let same_end = |a: &Option<Box<Expr>>, b: &Option<Box<Expr>>| match (a, b) {
            (Some(a), Some(b)) => a.same_tree(b),
            (None, None) => true,
            _ => false,
        };
        match (&self.kind, &other.kind) {
            (PatternKind::Wildcard, PatternKind::Wildcard) => true,
            (PatternKind::Path(a), PatternKind::Path(b)) => a == b,
            (
                PatternKind::Positional { path: p, fields: a },
                PatternKind::Positional { path: q, fields: b },
            ) => p == q && same_all(a, b),
            (
                PatternKind::Named { path: p, fields: a },
                PatternKind::Named { path: q, fields: b },
            ) => p == q && a.same_fields(b),
            (PatternKind::Tuple(a), PatternKind::Tuple(b)) => a.same_fields(b),
            (PatternKind::Literal(a), PatternKind::Literal(b)) => a.same_tree(b),
            (
                PatternKind::Range {
                    start: s,
                    end: e,
                    inclusive: i,
                },
                PatternKind::Range {
                    start: t,
                    end: f,
                    inclusive: j,
                },
            ) => i == j && same_end(s, t) && same_end(e, f),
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

impl Fields {
    /// Whether `self` and `other` are the same fields as written.
    fn same_fields(&self, other: &Fields) -> bool {
        let same_field = |a: &FieldPattern, b: &FieldPattern| {
            a.name.name == b.name.name
                && match (&a.pattern, &b.pattern) {
                    (Some(p), Some(q)) => p.same_tree(q),
                    (None, None) => true,
                    _ => false,
                }
        };
        let rest = |r: &Option<Rest>| r.as_ref().map(|r| r.name.as_ref().map(|n| n.name.clone()));
        self.fields.len() == other.fields.len()
            && self
                .fields
                .iter()
                .zip(&other.fields)
                .all(|(a, b)| same_field(a, b))
            && rest(&self.rest) == rest(&other.rest)
    }
}
