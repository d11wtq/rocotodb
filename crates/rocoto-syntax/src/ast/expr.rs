// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Expressions (§6, §7.1). So far, the operands: names, numbers,
//! parameters and `self`. Operators come next.

use rocoto_ir::{Name, Span};

use crate::lexer::Radix;

/// An expression, and where it was written.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    /// What it is.
    pub kind: ExprKind,
    /// Where it was written, without any parentheses around it.
    pub span: Span,
}

/// What an expression is.
#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    /// A name, or a path such as `arrow::flint`.
    Path(Path),
    /// A number, such as `42`, `-12.50` or `1e6`.
    Number(Number),
    /// A request parameter, `$name` (§13.1), without its `$`.
    Param(Name),
    /// `self`: the value inside a type's `where` (§3.2).
    SelfValue,
}

/// A name, or names joined by `::`: `email`, `shared::email`,
/// `weapon::rifle`. A name that ends in `?` or `!` (§2) has it in its
/// text: `empty?`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path {
    /// The names, outermost first. Never empty.
    pub segments: Vec<Name>,
}

/// A number as written. Its value isn't worked out here: a literal takes
/// the type it is expected to have (§2), which only the checker knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Number {
    /// Which kind of literal.
    pub kind: NumberKind,
    /// Whether a `-` was written directly before it, so `-128` is one
    /// literal, an `i8`, and not `128` negated (§2).
    pub negative: bool,
    /// Its text, without the `-`: `0xff`, `1_000`, `12.50`.
    pub text: String,
}

/// Which kind of number literal (§2, "Literals").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberKind {
    /// An integer, in a radix.
    Int(Radix),
    /// A point and no exponent: exact.
    Decimal,
    /// An exponent: a float.
    Float,
}
