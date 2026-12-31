// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types as written (§3).
//!
//! ```text
//!   i32, app::qty                     Named, no arguments
//!   decimal<12, 2>, option<str>       Named, with arguments (§3.5)
//!   fn(i32, str) -> bool              Fn (§3.3)
//!   i32[]                             Array
//!   str?                              Optional: `option<str>` (§3.5)
//! ```
//!
//! Which names are types or constants is the checker's to work out, so
//! an argument written as a name, such as `SCALE` in
//! `decimal<12, SCALE>`, is a `Named` type here.

use rocoto_ir::Span;

use super::{Number, Path};

/// A type, and where it was written.
#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    /// What it is.
    pub kind: TypeKind,
    /// Where it was written, without parentheses around it.
    pub span: Span,
}

/// What a type is.
#[derive(Clone, Debug, PartialEq)]
pub enum TypeKind {
    /// A name, with its arguments if any: `i32`, `option<str>`.
    Named {
        /// The name.
        path: Path,
        /// The arguments in `<…>`, in order: none if there were no `<…>`.
        args: Vec<TypeArg>,
    },
    /// `fn(T, …) -> U`.
    Fn {
        /// The parameters' types, in order.
        params: Vec<Type>,
        /// What it gives, if written: none means `tuple {}`.
        result: Option<Box<Type>>,
    },
    /// `T[]`.
    Array(Box<Type>),
    /// `T?`.
    Optional(Box<Type>),
}

/// One argument in a type's `<…>`.
#[derive(Clone, Debug, PartialEq)]
pub enum TypeArg {
    /// A type, or a name the checker may find is a constant.
    Type(Type),
    /// A number, as in `decimal<12, 2>`, and where it was written.
    Const(Number, Span),
}

impl Type {
    /// The types directly in this one, in order.
    pub fn children(&self) -> Vec<&Type> {
        match &self.kind {
            TypeKind::Named { args, .. } => args
                .iter()
                .filter_map(|a| match a {
                    TypeArg::Type(t) => Some(t),
                    TypeArg::Const(..) => None,
                })
                .collect(),
            TypeKind::Fn { params, result } => params.iter().chain(result.as_deref()).collect(),
            TypeKind::Array(t) | TypeKind::Optional(t) => vec![t],
        }
    }

    /// Whether `self` and `other` are the same type as written, wherever
    /// each was written.
    ///
    /// ```
    /// use rocoto_syntax::parse_type;
    ///
    /// let t = |s| parse_type(s).unwrap();
    /// assert!(t("a::b ?[]").same_tree(&t("((a::b)?)[]")));
    /// assert!(t("option< a::b<1, c> >").same_tree(&t("(option<a::b<1,c>>)")));
    /// for (a, b) in [
    ///     ("a", "b"), ("a::b", "a"), ("a[]", "a?"), ("a[]", "b[]"), ("a?", "a"),
    ///     ("a<1>", "a<2>"), ("a<1>", "a<b>"), ("a<b>", "a<1>"), ("a<b>", "a"),
    ///     ("a<b>", "a<c>"), ("a<1>", "a<-1>"), ("a<1>", "a<1.0>"),
    ///     ("fn(a)", "fn(a) -> b"), ("fn(a) -> b", "fn(a)"), ("fn(a) -> b", "fn(a) -> c"),
    ///     ("fn(a)", "fn(b)"), ("fn(a)", "fn(a, a)"), ("fn(a)", "a"),
    /// ] {
    ///     assert!(!t(a).same_tree(&t(b)), "{a} {b}");
    /// }
    /// ```
    pub fn same_tree(&self, other: &Type) -> bool {
        crate::stack::guard(|| self.same_node(other))
    }

    /// The body of [`Type::same_tree`], for one node and what is under it.
    fn same_node(&self, other: &Type) -> bool {
        let same_arg = |a: &TypeArg, b: &TypeArg| match (a, b) {
            (TypeArg::Type(s), TypeArg::Type(t)) => s.same_tree(t),
            (TypeArg::Const(m, _), TypeArg::Const(n, _)) => m == n,
            _ => false,
        };
        let same_all = |a: &[Type], b: &[Type]| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same_tree(y))
        };
        match (&self.kind, &other.kind) {
            (TypeKind::Named { path: p, args: a }, TypeKind::Named { path: q, args: b }) => {
                p == q && a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_arg(x, y))
            }
            (
                TypeKind::Fn {
                    params: p,
                    result: r,
                },
                TypeKind::Fn {
                    params: q,
                    result: s,
                },
            ) => {
                same_all(p, q)
                    && match (r, s) {
                        (Some(r), Some(s)) => r.same_tree(s),
                        (None, None) => true,
                        _ => false,
                    }
            }
            (TypeKind::Array(a), TypeKind::Array(b))
            | (TypeKind::Optional(a), TypeKind::Optional(b)) => a.same_tree(b),
            _ => false,
        }
    }
}
