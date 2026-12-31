// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Names: of attributes, and later of variables, types and relvars.
//!
//! By the time a name reaches the IR, the lexer has checked that it is a
//! valid name (§2). A quoted name has also lost its backticks, its
//! escapes have been read, and it is in Unicode's NFC: the attribute
//! written `` `type` `` is named `type`, because the backticks only get a
//! keyword past the parser. So a [`Name`] is just its text, and the IR
//! never asks whether the text is a keyword. No name is longer than
//! [`MAX_NAME_LEN`].
//!
//! Names are compared by their bytes, which for UTF-8 is by code point.
//! That order is the canonical order of a heading's attributes
//! ([`crate::types::Heading`]), so it must never change: it decides the
//! order of the fields in every Arrow struct, and of the attributes in
//! every stored tuple.
//!
//! The text sits behind an `Arc`, so a name copied into every tuple of a
//! relation is one allocation, shared.

use std::borrow::Borrow;
use std::fmt;
use std::sync::Arc;

/// The longest a name may be, in bytes, bare or quoted, once a quoted
/// name's escapes are read and it is normalized (§2).
pub const MAX_NAME_LEN: usize = 255;

/// A name, such as an attribute's.
///
/// ```
/// use rocoto_ir::Name;
///
/// let city = Name::new("city");
/// assert_eq!(city.as_str(), "city");
/// assert!(Name::new("City") < city);   // by code point: 'C' < 'c'
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(Arc<str>);

impl Name {
    /// The name with this text.
    pub fn new(text: impl Into<Arc<str>>) -> Self {
        Name(text.into())
    }

    /// Its text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What it costs in a heading's size: like any text, 1 plus 1 for every
    /// complete 64 bytes ([`crate::size`]).
    pub fn size(&self) -> u64 {
        crate::size::text_size(self.0.len())
    }
}

/// Lets a sorted list of names be searched with a plain `&str`. This is
/// sound because a `Name` compares, hashes and orders exactly as its text.
impl Borrow<str> for Name {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Name {
    fn from(text: &str) -> Self {
        Name::new(text)
    }
}

/// Prints the name's text, with no backticks.
impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_and_borrows_as_its_text() {
        let name = Name::from("type");
        assert_eq!(name.to_string(), "type");
        let text: &str = name.borrow();
        assert_eq!(text, "type");
    }

    #[test]
    fn a_long_name_costs_its_length() {
        assert_eq!(Name::from("sno").size(), 1);
        assert_eq!(Name::new("n".repeat(1 << 20)).size(), 16_385);
    }

    #[test]
    fn orders_by_code_point() {
        let mut names = ["é", "b", "a", "B"].map(Name::from);
        names.sort();
        assert_eq!(names.map(|n| n.to_string()), ["B", "a", "b", "é"]);
    }
}
