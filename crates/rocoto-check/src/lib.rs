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
//! a [`TypeScope`] that says which names are declared types. Checking
//! declarations, and expressions, come next; ARCHITECTURE.md,
//! "Checking", describes the plan.

// Modules are public, so their explanatory docs appear in rustdoc; the
// items most callers need are re-exported here too.
pub mod error;
pub mod types;

pub use error::{CheckError, CheckErrorKind};
pub use types::{TypeScope, resolve_type};
