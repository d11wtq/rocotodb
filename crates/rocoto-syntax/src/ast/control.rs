// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Conditionals, matches and loops (§3.8, §6.1, §6.2, §10).
//!
//! ```text
//!   if a { x } else if b { y } else { z }    If { [a => x, b => y], else: z }
//!   match s { n where n > 1 => x, _ => y }   Match { s, [n where n > 1 => x, _ => y] }
//!   while n < 10 { n := n + 1; }             While { n < 10, body }
//!   for { sno, ... } in sp { … }             For { { sno, ... }, sp, body }
//! ```
//!
//! An `if` holds its `else if`s side by side, not one inside another, so a
//! long chain of them is one node: it neither deepens the tree (§6.3) nor
//! makes any pass recurse. Each body is a block, always: after a head,
//! `{ a }` is a block whose value is `a`, not a tuple.

use super::{Expr, Pattern};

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

/// `for p in e { … }` (§3.8).
#[derive(Clone, Debug, PartialEq)]
pub struct For {
    /// What each element is bound to: a pattern that every element
    /// matches, which the checker, not the parser, makes sure of.
    pub pattern: Box<Pattern>,
    /// The head after `in`: what is looped over.
    pub iter: Box<Expr>,
    /// The body: a block.
    pub body: Box<Expr>,
}

/// `while c { … }`.
#[derive(Clone, Debug, PartialEq)]
pub struct While {
    /// The head: what must be `true` for the body to run again.
    pub cond: Box<Expr>,
    /// The body: a block.
    pub body: Box<Expr>,
}

/// `match e { p => x, q where g => y }`.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    /// The head: what is matched.
    pub scrutinee: Box<Expr>,
    /// The arms, in order.
    pub arms: Vec<Arm>,
}

/// One arm of a [`Match`]: `p where g => e`.
#[derive(Clone, Debug, PartialEq)]
pub struct Arm {
    /// What the value must match.
    pub pattern: Pattern,
    /// What must also be `true`, after `where`, if written.
    pub guard: Option<Expr>,
    /// What the match gives when this arm is taken.
    pub body: Expr,
}

impl Match {
    /// Its expressions, in the order written: the patterns' are not.
    pub fn exprs(&self) -> impl Iterator<Item = &Expr> {
        std::iter::once(&*self.scrutinee).chain(
            self.arms
                .iter()
                .flat_map(|a| a.guard.iter().chain([&a.body])),
        )
    }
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
