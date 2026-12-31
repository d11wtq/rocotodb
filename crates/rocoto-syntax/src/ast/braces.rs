// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The brace forms: a tuple literal (§5), and what follows a value to
//! project, extend or remove its attributes (§7.2).
//!
//! ```text
//!   { sno, status: 20 }               Tuple
//!   s { ..., doubled: status * 2 }    BraceForm on s
//!
//!   each entry:
//!     sno                   Pun       sno: sno, from what is in scope (§5)
//!     status: 20            Named
//!     ...                   Spread    the input's other attributes
//!     ... except { a }                all of them but a
//!     ...supplier           Spread    the attributes of a value (§7.3)
//! ```
//!
//! A pun is kept as written, as a method call is: the AST stays close to
//! the text. Both forms read the same entries, so they are one type.
//! `tuple { … }` is the same tuple as `{ … }`, so the AST keeps no word.

use rocoto_ir::Span;

use super::{Expr, Ident};

/// `base { entries }`: projection, extension and removal (§7.2).
#[derive(Clone, Debug, PartialEq)]
pub struct BraceForm {
    /// The tuple or relation the entries read.
    pub base: Box<Expr>,
    /// The entries, in order.
    pub entries: Vec<Entry>,
}

/// `{ entries }` or `tuple { entries }`: a tuple (§5).
#[derive(Clone, Debug, PartialEq)]
pub struct Tuple {
    /// The entries, in order.
    pub entries: Vec<Entry>,
}

/// One entry of a brace form or tuple.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// `name`, which means `name: name` (§5).
    Pun(Ident),
    /// `name: value`.
    Named {
        /// The attribute.
        name: Ident,
        /// Its value.
        value: Expr,
    },
    /// `...`, `...value`, either with names left out.
    Spread(Spread),
}

/// `...`, or `...value`, and the names after `except`, if any.
#[derive(Clone, Debug, PartialEq)]
pub struct Spread {
    /// What is spread: a tuple's attributes (§7.3), or, if none is
    /// written, the input's other attributes (§7.2).
    pub value: Option<Box<Expr>>,
    /// The attributes left out: `... except { a, b }`.
    pub except: Vec<Ident>,
    /// From the `...` to the end of the entry.
    pub span: Span,
}

impl Entry {
    /// The expression in the entry, if it has one.
    pub fn value(&self) -> Option<&Expr> {
        match self {
            Entry::Pun(_) => None,
            Entry::Named { value, .. } => Some(value),
            Entry::Spread(s) => s.value.as_deref(),
        }
    }

    /// Whether `self` and `other` are the same, but for their values and
    /// where each was written.
    pub fn same_shape(&self, other: &Entry) -> bool {
        let names =
            |a: &[Ident], b: &[Ident]| a.iter().map(|i| &i.name).eq(b.iter().map(|i| &i.name));
        match (self, other) {
            (Entry::Pun(a), Entry::Pun(b)) => a.name == b.name,
            (Entry::Named { name: a, .. }, Entry::Named { name: b, .. }) => a.name == b.name,
            (Entry::Spread(a), Entry::Spread(b)) => {
                a.value.is_some() == b.value.is_some() && names(&a.except, &b.except)
            }
            _ => false,
        }
    }
}
