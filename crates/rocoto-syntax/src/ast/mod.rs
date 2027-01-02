// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The AST: a script as it was written, as a tree.
//!
//! The parser builds it from tokens, and the checker reads it to build
//! the IR. It keeps what the IR drops: every node's [`Span`], so an
//! error can point at the text, and the forms the script used, such as a
//! number's digits as written.
//!
//! ```text
//!   a + b * -1
//!
//!   Binary(Add)               span 0..10
//!   ├── Path(a)               span 0..1
//!   └── Binary(Mul)           span 4..10
//!       ├── Path(b)           span 4..5
//!       └── Number(-1)        span 8..10
//! ```
//!
//! Parentheses are not nodes. They only group, and the tree's shape
//! already says how, so `(a + b) * c` is a `Mul` whose left operand is an
//! `Add`. The printer ([`crate::print`]) writes back the parentheses a
//! tree needs, so printing a tree and parsing the text gives the same
//! tree.
//!
//! [`Span`]: rocoto_ir::Span

pub mod braces;
pub mod clause;
pub mod closure;
pub mod control;
pub mod decl;
pub mod drop;
pub mod expr;
pub mod ident;
pub mod pattern;
pub mod postfix;
pub mod stmt;
pub mod string;
pub mod ty;

pub use braces::{BraceForm, Entry, Spread, Tuple};
pub use clause::{Arrow, Clause, ClauseKind, Group, Order, SortKey};
pub use closure::{Closure, ClosureParam};
pub use control::{Arm, Branch, For, If, Match, While};
pub use decl::{NamedField, TypeBody, TypeDecl, TypeParam, Variant, VariantField, VariantFields};
pub use expr::{Assoc, BinaryOp, Expr, ExprKind, Number, NumberKind, Path, Prec, UnaryOp};
pub use ident::Ident;
pub use pattern::{FieldPattern, Fields, Pattern, PatternKind, Rest};
pub use postfix::{Call, Field, Index, MethodCall};
pub use stmt::{Assign, Block, Const, Key, Let, Script, Stmt, StmtKind};
pub use string::{Str, StrPart};
pub use ty::{Heading, HeadingEntry, ShapeSpread, Type, TypeArg, TypeKind};
