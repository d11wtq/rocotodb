// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Rocoto's surface syntax: the only crate that knows how a script is
//! written.
//!
//! A script is read in two steps. The *lexer* cuts the text into tokens,
//! such as names, numbers and operators. The *parser* then builds those
//! tokens into an AST, a tree that keeps what was written and where:
//!
//! ```text
//!   "s where qty > 100"
//!        │ lexer
//!        ▼
//!   Ident(s) Keyword(where) Ident(qty) Punct(>) Int(100)
//!        │ parser
//!        ▼
//!   Where { input: s, predicate: Gt(qty, 100) }
//! ```
//!
//! Everything after this crate sees the IR from `rocoto-ir`, never a
//! token. So far the parser reads scripts of declarations (`let`,
//! `const` and `type`, enums included, any of them `stored` and named by
//! a path, with a relvar's keys and views),
//! assignment and expressions
//! ([`parse_script`]): names, numbers, strings, operators,
//! fields, calls, indexing, tuples, the brace form, blocks, `if`,
//! `while`, `match`, `for`, `break`, `continue`, `return`, closures,
//! `x is p`, and the clauses `where`, `rename`, `group … by`,
//! `ungroup`, `order by … offset … limit` and `traverse`. It reads
//! types too ([`parse_type`]), as in `let n: option<i32> = …`, and
//! patterns ([`parse_pattern`]), as in `s @ shipped | pending`. The
//! [printer](mod@print) writes them back; the rest of the grammar comes
//! next.

pub mod ast;
pub mod lexer;
pub mod parser;
pub mod print;
pub mod stack;

pub use lexer::{LexError, Lexer, Token, TokenKind, lex};
pub use parser::{ParseError, Parser, parse_expr, parse_pattern, parse_script, parse_type};
