// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The vocabulary every rocotodb crate after the front end speaks.
//!
//! A Rocoto script passes through a pipeline of crates. Each one turns
//! its input into something closer to execution:
//!
//! ```text
//!  text ──▶ rocoto-syntax ──▶ AST ──▶ rocoto-check ──▶ IR ──▶ rocoto-exec
//!                                                       │
//!                                                       └──▶ rocoto-wasm
//! ```
//!
//! The *IR* (intermediate representation) is the typed, fully resolved
//! form of a program: every name already looked up, and every
//! expression's type known. This crate defines it, together with the
//! pieces everything else shares, such as source spans. It depends on
//! no other rocotodb crate, so any crate can use it.
//!
//! So far it holds [`Span`], [`Name`], the built-in scalar types, the
//! tuple and relation types built from headings, arrays, options and
//! declared types with their definitions ([`types`]), and values of the
//! scalars, tuples and relations ([`values`]), and the guard that every
//! walk of a tree goes through ([`stack`]). Of the IR itself, it holds
//! the first scalar expressions ([`expr`]): literals, names, the
//! built-in operators, fields and tuples. `ARCHITECTURE.md` describes
//! the rest of the plan.

// Modules are public, so their explanatory docs appear in rustdoc; the
// items most crates need are re-exported here too.
pub mod expr;
pub mod name;
pub mod qualified;
pub mod relvar;
pub mod size;
pub mod span;
pub mod stack;
pub mod types;
pub mod values;

pub use name::{MAX_NAME_LEN, Name};
pub use qualified::QualifiedName;
pub use span::{MAX_SOURCE_LEN, Span};
pub use types::{Heading, ScalarType, Type};
pub use values::{Relation, ScalarValue, Tuple, Value};
