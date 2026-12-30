// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Version values: deleted, or the attributes outside the key.
//!
//! ```text
//!   00                                    a tombstone: deleted at this ts
//!   01 │ the non-key attributes, stored   the tuple, as of this ts
//! ```
//!
//! The key attributes are already in the key, so the value holds only the
//! rest, in their heading's order, with the stored encoding
//! ([`crate::encoding::stored`]), which can hold relation-valued
//! attributes as keys cannot.

use rocoto_ir::types::{Heading, Type};
use rocoto_ir::values::{Tuple, Value};

use crate::encoding::{DecodeError, decode_stored_tuple, encode_stored};

/// What one version of a tuple says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Version {
    /// The tuple was deleted.
    Deleted,
    /// The tuple, by its attributes outside the key.
    Live(Tuple),
}

/// The stored bytes of a version.
///
/// ```
/// use rocoto_ir::values::Tuple;
/// use rocoto_storage::version::{Version, encode_version};
///
/// assert_eq!(encode_version(&Version::Deleted), [0]);
/// assert_eq!(encode_version(&Version::Live(Tuple::empty())), [1]);
/// ```
pub fn encode_version(version: &Version) -> Vec<u8> {
    match version {
        Version::Deleted => vec![0],
        Version::Live(rest) => {
            let mut out = vec![1];
            encode_stored(&Value::Tuple(rest.clone()), &mut out);
            out
        }
    }
}

/// Reads a version's bytes back, given the heading of the attributes
/// outside the key.
pub fn decode_version(bytes: &[u8], rest_heading: &Heading) -> Result<Version, DecodeError> {
    let (tag, mut input) = bytes.split_first().ok_or(DecodeError::UnexpectedEnd)?;
    let version = match tag {
        0 => Version::Deleted,
        1 => Version::Live(decode_stored_tuple(rest_heading, &mut input)?),
        _ => {
            let ty = Type::Tuple(rest_heading.clone());
            return Err(DecodeError::Invalid { ty });
        }
    };
    if !input.is_empty() {
        return Err(DecodeError::TrailingBytes { count: input.len() });
    }
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rocoto_ir::values::IntValue;

    #[test]
    fn versions_round_trip() {
        let rest = Tuple::from_pairs([("qty".into(), Value::from(IntValue::I32(300)))]).unwrap();
        let heading = rest.heading().clone();
        for v in [Version::Deleted, Version::Live(rest)] {
            assert_eq!(decode_version(&encode_version(&v), &heading), Ok(v));
        }
    }

    #[test]
    fn a_bad_tag_or_extra_bytes_are_refused() {
        let h = Heading::empty();
        let invalid = Err(DecodeError::Invalid {
            ty: Type::Tuple(h.clone()),
        });
        assert_eq!(decode_version(&[2], &h), invalid);
        assert_eq!(decode_version(&[], &h), Err(DecodeError::UnexpectedEnd));
        assert_eq!(
            decode_version(&[0, 0], &h),
            Err(DecodeError::TrailingBytes { count: 1 })
        );
    }
}
