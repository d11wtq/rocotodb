// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The printer: an AST back to text.
//!
//! Printing then parsing gives the same tree, spans aside, and property
//! tests and a fuzz target check that. The printer writes the fewest
//! parentheses that keep the tree's shape, read off the same table of
//! §6.3 the parser climbs ([`Prec`]), so the two can't disagree:
//!
//! ```text
//!   Binary(Mul)                      (a + b) * c
//!   ├── Binary(Add) a b              `+` binds more loosely than `*`,
//!   └── c                            so the left operand needs them
//! ```
//!
//! It writes one space around each infix operator but a range's, as in
//! `a + 1` and `0..<n`, and none inside parentheses. A name that can't be written bare is quoted (§2). The
//! text is never deeper than the source the tree came from: each pair of
//! parentheses it writes is one that any text for that tree must have.
//!
//! [`Prec`]: crate::ast::Prec

pub mod clause;
pub mod control;
pub mod decl;
pub mod expr;
pub mod first;
pub mod jump;
pub mod name;
pub mod pattern;
pub mod scoped;
pub mod stmt;
pub mod string;
pub mod ty;

pub use expr::expr;
pub use pattern::pattern;
pub use stmt::script;
pub use ty::ty;
