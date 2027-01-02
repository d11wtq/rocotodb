// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The clauses (§6.3, level 12): `where` and `order by … offset …
//! limit`, and later `rename`, `group … by`, `ungroup` and `traverse`.
//!
//! ```text
//!   s join sp where qty > 100 order by { qty desc }
//!
//!   Clause(order by { qty desc })
//!   └── Clause(where qty > 100)
//!       └── Binary(join) s sp
//! ```
//!
//! A clause applies to everything before it, so a query reads from left
//! to right: each one's base is the query so far. The clauses share a
//! level, looser than any operator, and group from the left.

use super::{Expr, Ident};

/// A clause and what it applies to.
#[derive(Clone, Debug, PartialEq)]
pub struct Clause {
    /// The expression before the clause: the query so far.
    pub base: Box<Expr>,
    /// Which clause, with its own operands.
    pub kind: ClauseKind,
}

/// Which clause a [`Clause`] is.
#[derive(Clone, Debug, PartialEq)]
pub enum ClauseKind {
    /// `where p`: the tuples for which `p` holds (§7.1).
    Where(Box<Expr>),
    /// `order by { k desc } offset m limit n`: an array, in order (§7.6).
    Order(Order),
}

/// `order by { keys } offset m limit n`, whose `offset` and `limit` are
/// each optional, but in that order: skip `m`, then keep `n` (§7.6).
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    /// The attributes to sort by, the first the most significant.
    pub keys: Vec<SortKey>,
    /// How many to skip.
    pub offset: Option<Box<Expr>>,
    /// How many to keep.
    pub limit: Option<Box<Expr>>,
}

/// An attribute to sort by, and which way.
#[derive(Clone, Debug, PartialEq)]
pub struct SortKey {
    /// The attribute: a name, not an expression (§7.6).
    pub name: Ident,
    /// Whether it was written `desc`. Without it, or with `asc`, the
    /// order is ascending.
    pub descending: bool,
}

impl Clause {
    /// Its expressions after the base, in the order written.
    pub fn operands(&self) -> Vec<&Expr> {
        match &self.kind {
            ClauseKind::Where(p) => vec![p],
            ClauseKind::Order(o) => o.offset.iter().chain(&o.limit).map(|e| &**e).collect(),
        }
    }

    /// Whether its text ends in a `}` of its own, as `order by { k }`
    /// with no count does. A brace form directly after it applies to its
    /// result (§6.3).
    pub fn ends_in_brace(&self) -> bool {
        matches!(&self.kind, ClauseKind::Order(o) if o.offset.is_none() && o.limit.is_none())
    }

    /// Whether `other` is the same clause, with the same parts other than
    /// its operands, which [`Clause::operands`] gives.
    pub fn same_shape(&self, other: &Clause) -> bool {
        match (&self.kind, &other.kind) {
            (ClauseKind::Where(_), ClauseKind::Where(_)) => true,
            (ClauseKind::Order(a), ClauseKind::Order(b)) => {
                a.keys.len() == b.keys.len()
                    && a.keys
                        .iter()
                        .zip(&b.keys)
                        .all(|(x, y)| x.name.name == y.name.name && x.descending == y.descending)
                    // The counts are the children, so with the same number
                    // of them and the same `limit`, the same `offset`.
                    && a.limit.is_some() == b.limit.is_some()
            }
            _ => false,
        }
    }
}
