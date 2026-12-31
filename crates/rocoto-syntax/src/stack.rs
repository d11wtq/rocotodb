// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Enough stack for any tree the language allows.
//!
//! [`MAX_DEPTH`] bounds how deep a tree may be, and so how deeply any
//! pass recurses on it. That bound is the language's rule, the same in
//! every build. How much stack each level takes is not: it depends on
//! the build (a debug build's frames are several times a release
//! build's), and it grows as the grammar does. Measured in a debug build,
//! a pair of parentheses takes about 6 KiB a level, so 256 of them need
//! 1.5 MiB, three quarters of a test thread's 2 MiB, and a nested call,
//! at about 10 KiB, needs more than all of it.
//!
//! So each recursive step goes through [`guard`], which, when less than
//! [`RED_ZONE`] of the stack is left, goes on in a new segment of
//! [`SEGMENT`] on the heap, as rustc does. A script within the limit
//! then never overflows, on any thread and in any build, and one past it
//! is `syntax.too_deep`, never a crash.
//!
//! The rule for code that walks a tree: every function that recurses on
//! it goes through [`guard`], once per level. Here that is the parser's
//! `climb` and `block`, the printer's `write` and [`Expr::same_tree`]. Dropping a
//! tree recurses too, but on frames small enough that the limit keeps it
//! safe, and a test checks that on a small stack.
//!
//! [`Expr::same_tree`]: crate::ast::Expr::same_tree
//!
//! ```text
//!   thread stack            heap
//!   ┌───────────┐           ┌───────────┐
//!   │ climb     │           │ climb     │ ◄── carries on here
//!   │ operand   │           │ ...       │
//!   │ ...       │  ──────►  └───────────┘
//!   │ red zone  │  under RED_ZONE left: switch
//!   └───────────┘
//! ```
//!
//! [`MAX_DEPTH`]: crate::parser::MAX_DEPTH

/// How much stack must be left to go on without switching: more than any
/// one level of recursion takes, in any build.
pub const RED_ZONE: usize = 128 * 1024;

/// How large each new segment is.
pub const SEGMENT: usize = 1024 * 1024;

/// Runs `f`, on a new segment of stack if this one is running low.
pub fn guard<R>(f: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(RED_ZONE, SEGMENT, f)
}
