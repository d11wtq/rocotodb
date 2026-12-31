// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! String and bytes literals (§2, "Literals"), as their values.
//!
//! ```text
//!   "total: #{n + 1}\n"     Str [Text("total: "), Interp(n + 1), Text("\n")]
//!   r"C:\temp"              Str [Text("C:\temp")]
//!   b"\x7fELF"              Bytes [0x7f, b'E', b'L', b'F']
//! ```
//!
//! A literal keeps its value, not its text: escapes are read, and a raw
//! string is the same as any other with the same characters. A number
//! keeps its digits because its type depends on them (§2). A string's
//! type does not depend on how it was written, so the printer may write
//! it its own way.

use super::Expr;

/// A string: its text, with the values of its interpolations among it.
///
/// No two texts are side by side, and none is empty, so each string has
/// one form: `"a#{x}"` is `[Text("a"), Interp(x)]`, and `""` is `[]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Str {
    /// The pieces, in order.
    pub parts: Vec<StrPart>,
}

/// A piece of a string.
#[derive(Clone, Debug, PartialEq)]
pub enum StrPart {
    /// Characters, escapes read.
    Text(String),
    /// `#{expr}`: the value of `expr`, as text.
    Interp(Expr),
}

impl Str {
    /// The string's interpolated expressions, in order.
    pub fn interps(&self) -> impl Iterator<Item = &Expr> {
        self.parts.iter().filter_map(|p| match p {
            StrPart::Text(_) => None,
            StrPart::Interp(e) => Some(e),
        })
    }

    /// Whether `self` and `other` have the same text, in the same places
    /// around their interpolations, whatever those hold.
    pub fn same_text(&self, other: &Str) -> bool {
        self.parts.len() == other.parts.len()
            && self.parts.iter().zip(&other.parts).all(|pair| match pair {
                (StrPart::Text(a), StrPart::Text(b)) => a == b,
                (StrPart::Interp(_), StrPart::Interp(_)) => true,
                _ => false,
            })
    }
}
