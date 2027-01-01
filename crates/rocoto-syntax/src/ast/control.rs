// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Conditionals and loops (§6.1, §10).
//!
//! ```text
//!   if a { x } else if b { y } else { z }    If { [a => x, b => y], else: z }
//!   while n < 10 { n := n + 1; }             While { n < 10, body }
//! ```
//!
//! An `if` holds its `else if`s side by side, not one inside another, so a
//! long chain of them is one node: it neither deepens the tree (§6.3) nor
//! makes any pass recurse. Each body is a block, always: after a head,
//! `{ a }` is a block whose value is `a`, not a tuple.

use super::Expr;

/// `if c { … } else if d { … } else { … }`.
#[derive(Clone, Debug, PartialEq)]
pub struct If {
    /// The conditions and their bodies, in order: at least one.
    pub branches: Vec<Branch>,
    /// The body after the last `else`, if there is one: a block.
    pub otherwise: Option<Box<Expr>>,
}

/// One condition of an [`If`], and the body it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    /// The head: what must be `true`.
    pub cond: Expr,
    /// The body: a block.
    pub body: Expr,
}

/// `while c { … }`.
#[derive(Clone, Debug, PartialEq)]
pub struct While {
    /// The head: what must be `true` for the body to run again.
    pub cond: Box<Expr>,
    /// The body: a block.
    pub body: Box<Expr>,
}

impl If {
    /// Its expressions, in the order written.
    pub fn exprs(&self) -> impl Iterator<Item = &Expr> {
        self.branches
            .iter()
            .flat_map(|b| [&b.cond, &b.body])
            .chain(self.otherwise.as_deref())
    }
}
