// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Closures (§10): `|p, q: T| e`.
//!
//! ```text
//!   |acc, { qty, ... }| acc + qty     Closure { [acc, { qty, ... }], acc + qty }
//!   || 0                              Closure { [], 0 }
//! ```
//!
//! Each parameter is a pattern every argument matches, which the checker,
//! not the parser, makes sure of, and may have a type. The body is an
//! expression that reaches as far to the right as it can (§6.3).

use super::{Expr, Pattern, Type};

/// `|p, q: T| e`.
#[derive(Clone, Debug, PartialEq)]
pub struct Closure {
    /// The parameters, in order: none, for `|| e`.
    pub params: Vec<ClosureParam>,
    /// What the closure gives.
    pub body: Box<Expr>,
}

/// One parameter of a [`Closure`]: a pattern, and perhaps its type.
#[derive(Clone, Debug, PartialEq)]
pub struct ClosureParam {
    /// What the argument is bound to.
    pub pattern: Pattern,
    /// Its type, if written.
    pub ty: Option<Type>,
}
