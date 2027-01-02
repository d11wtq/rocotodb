// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Rocoto's checker: from an AST to typed IR.
//!
//! The parser gives a tree of what was written, where a name is only
//! text. The checker finds what each name means, works out every type,
//! and refuses what is wrong, with a code and a span, before anything
//! runs:
//!
//! ```text
//!   rocoto-syntax ──▶ AST ──▶ rocoto-check ──▶ IR
//!                              names, types
//! ```
//!
//! So far it turns types as written into IR types ([`types`]), against
//! a [`TypeScope`] that says which names are declared types, and checks
//! a script's type, relvar and constant declarations, in order, into a
//! [`Catalog`] ([`type_decl`], [`relvar`], [`constant`], [`script`]). It has begun on expressions,
//! with literals given the type expected where they are written
//! ([`expr`], [`literal`]). Other declarations, and the rest of the
//! expressions, come next; ARCHITECTURE.md, "Checking", describes the
//! plan.

// Modules are public, so their explanatory docs appear in rustdoc; the
// items most callers need are re-exported here too.
pub mod catalog;
pub mod constant;
pub mod error;
pub mod expr;
pub mod literal;
pub mod relvar;
pub mod script;
pub mod type_decl;
pub mod types;

pub use catalog::{Catalog, Declared};
pub use constant::check_const;
pub use error::{CheckError, CheckErrorKind};
pub use expr::check_expr;
pub use relvar::check_let;
pub use script::check_script;
pub use type_decl::check_type_decl;
pub use types::{TypeScope, resolve_type};
