//! The Tutorial D frontend.
//!
//! This is the only crate that knows about surface syntax. It turns source
//! text into [`tbd_core::ir::Statement`]s and renders diagnostics (from any
//! layer) against the original source. A different query language would be
//! a sibling of this crate producing the same IR.
//!
//! The parser builds IR directly rather than a separate AST: for the subset
//! we support the AST would be a one-to-one copy of the IR. If the surface
//! language grows sugar (e.g. `PER`, `<OP>` shorthands) we will introduce an
//! AST and a desugaring pass here, without touching other crates.

mod diagnostics;
mod lexer;
mod parser;

pub use diagnostics::render;
pub use parser::{MAX_DEPTH, ParseError, parse};
