// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! A name written in a script, with where it was written.
//!
//! An [`Expr`](super::Expr) has a span; so does a name that is part of
//! one but no expression itself, such as the `f` of `a.f`, so that an
//! error about it, like "`weapon` has no field `caliber`", can point at
//! just the name.

use rocoto_ir::{Name, Span};

/// A name, and where it was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ident {
    /// The name, with a quoted name's escapes read and in NFC.
    pub name: Name,
    /// Where it was written, backticks and any `?` or `!` included.
    pub span: Span,
}
