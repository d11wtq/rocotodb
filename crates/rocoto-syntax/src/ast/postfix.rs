// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The postfix forms: what binds most tightly of all (§6.3, level 1).
//!
//! ```text
//!   t.sno          Field        a field of a tuple or structured value
//!   f(a, b)        Call         a function, procedure or closure
//!   x.f(a)         MethodCall   f(x, a), written as a method (§6)
//!   xs[i]          Index        an element of an array
//! ```
//!
//! A method call is kept as written, not turned into `f(x, a)`: the AST
//! stays close to the text, and the printer writes it back as it was.
//! `t.sno` and `t.sno()` differ only in the parentheses (§6), so the
//! parser tells them apart by whether a `(` follows.

use super::{Expr, Ident};

/// `base.field`.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The value whose field is read.
    pub base: Box<Expr>,
    /// The field.
    pub field: Ident,
}

/// `callee(args)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// What is called: most often a name or path.
    pub callee: Box<Expr>,
    /// The arguments, in order.
    pub args: Vec<Expr>,
}

/// `receiver.method(args)`, which means `method(receiver, args)` (§6).
#[derive(Clone, Debug, PartialEq)]
pub struct MethodCall {
    /// The value before the `.`, the call's first argument.
    pub receiver: Box<Expr>,
    /// The method.
    pub method: Ident,
    /// The arguments after the receiver, in order.
    pub args: Vec<Expr>,
}

/// `base[index]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Index {
    /// The value indexed.
    pub base: Box<Expr>,
    /// The index.
    pub index: Box<Expr>,
}
