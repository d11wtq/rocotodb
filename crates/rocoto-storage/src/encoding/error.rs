// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! What can go wrong encoding a key, or decoding one.
//!
//! Encoding fails only for a value that has no key encoding at all: a
//! relation. Decoding reads bytes from disk, so it must survive any bytes,
//! and each way they can fail to be a value has an error here. None of
//! these is the user's mistake: a decode error means corruption or a bug,
//! and is reported as an internal error, not shown as one of these.

use std::fmt;

use rocoto_ir::types::Type;

/// A value could not be encoded as a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// A value of this type has no key encoding: a relation.
    NotKeyable {
        /// Its type.
        ty: Type,
    },
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncodeError::NotKeyable { ty } => {
                write!(f, "a value of type `{ty}` cannot be part of a key")
            }
        }
    }
}

impl std::error::Error for EncodeError {}

/// Bytes could not be decoded as a key value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The bytes ran out in the middle of a value.
    UnexpectedEnd,
    /// Bytes were left after the value.
    TrailingBytes {
        /// How many.
        count: usize,
    },
    /// In text, `00` was followed by this byte, not `00` or `FF`.
    BadEscape {
        /// The byte after the `00`.
        byte: u8,
    },
    /// A `str`'s bytes were not UTF-8.
    InvalidUtf8,
    /// The bytes are no value of this type, such as a `bool` of `02`.
    Invalid {
        /// The type being decoded.
        ty: Type,
    },
    /// A value of this type has no key encoding: a relation.
    NotKeyable {
        /// Its type.
        ty: Type,
    },
    /// Shortcut: values of this type have no encoding yet: an array or
    /// an option, whose values the IR can't hold yet.
    NotYet {
        /// Its type.
        ty: Type,
    },
    /// The key is longer than any key that can be stored, so no write
    /// made it.
    TooLong {
        /// Its length in bytes.
        len: usize,
        /// The longest a stored key can be.
        max: usize,
    },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::UnexpectedEnd => f.write_str("the key ended in the middle of a value"),
            DecodeError::TrailingBytes { count } => {
                write!(f, "{count} bytes were left after the key's value")
            }
            DecodeError::BadEscape { byte } => {
                write!(f, "text in a key has the bad escape 00 {byte:02X}")
            }
            DecodeError::InvalidUtf8 => f.write_str("a `str` in a key is not UTF-8"),
            DecodeError::Invalid { ty } => write!(f, "the key's bytes are no `{ty}` value"),
            DecodeError::NotKeyable { ty } => {
                write!(f, "a value of type `{ty}` cannot be part of a key")
            }
            DecodeError::NotYet { ty } => {
                write!(f, "values of type `{ty}` cannot be stored yet")
            }
            DecodeError::TooLong { len, max } => {
                write!(
                    f,
                    "a key of {len} bytes is longer than the {max} that can be stored"
                )
            }
        }
    }
}

impl std::error::Error for DecodeError {}

#[cfg(test)]
mod tests {
    use super::*;
    use rocoto_ir::types::{Element, Heading, ScalarType};

    #[test]
    fn every_error_says_what_went_wrong() {
        let rel = Type::Relation(Heading::empty());
        let cases: [(String, &str); 9] = [
            (
                EncodeError::NotKeyable { ty: rel.clone() }.to_string(),
                "a value of type `relation {}` cannot be part of a key",
            ),
            (
                DecodeError::UnexpectedEnd.to_string(),
                "the key ended in the middle of a value",
            ),
            (
                DecodeError::TrailingBytes { count: 3 }.to_string(),
                "3 bytes were left after the key's value",
            ),
            (
                DecodeError::BadEscape { byte: 7 }.to_string(),
                "text in a key has the bad escape 00 07",
            ),
            (
                DecodeError::InvalidUtf8.to_string(),
                "a `str` in a key is not UTF-8",
            ),
            (
                DecodeError::Invalid {
                    ty: ScalarType::Bool.into(),
                }
                .to_string(),
                "the key's bytes are no `bool` value",
            ),
            (
                DecodeError::NotKeyable { ty: rel }.to_string(),
                "a value of type `relation {}` cannot be part of a key",
            ),
            (
                DecodeError::NotYet {
                    ty: Type::Array(Element::new(ScalarType::Str.into()).unwrap()),
                }
                .to_string(),
                "values of type `str[]` cannot be stored yet",
            ),
            (
                DecodeError::TooLong { len: 9, max: 8 }.to_string(),
                "a key of 9 bytes is longer than the 8 that can be stored",
            ),
        ];
        for (got, want) in cases {
            assert_eq!(got, want);
        }
    }
}
