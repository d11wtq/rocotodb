// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The clauses (§6.3, level 12): `where`, and later `rename`, `group … by`,
//! `ungroup`, `order by … limit … offset` and `traverse`.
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

use super::Expr;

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
}

impl Clause {
    /// Its expressions after the base, in the order written.
    pub fn operands(&self) -> Vec<&Expr> {
        match &self.kind {
            ClauseKind::Where(p) => vec![p],
        }
    }
}
