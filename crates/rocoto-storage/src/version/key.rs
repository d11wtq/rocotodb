// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Version keys: relvar, tuple key, then the inverted commit timestamp.
//!
//! ```text
//!   ┌── relvar id ──┐┌──── key attributes, encoded ────┐┌──── !ts ─────┐
//!   00 00 00 00 00 07 │ 53 31 00 00                      │ FF … FF F6
//!   u64, big-endian     each in heading order (encoding)  u64::MAX - ts
//! ```
//!
//! Each part is fixed-width or prefix-free, so keys sort by relvar, then
//! by tuple key, then newest first. That gives three useful ranges:
//!
//! - every tuple of a relvar starts with [`relvar_prefix`];
//! - every version of one tuple starts with [`key_prefix`]. Because the
//!   key encodings are prefix-free, no other tuple's versions do;
//! - the version a snapshot sees is the first key at or after
//!   [`version_key`] with its `read_ts`, if it still has the tuple's
//!   prefix ([`crate::version`]).
//!
//! fjall stores a key's length as a `u16`, so a key may be at most
//! [`MAX_KEY_LEN`] bytes. A tuple key that would make a longer one, such
//! as a very long string, is a [`KeyError::TooLong`], not a panic.

use std::fmt;

use rocoto_ir::types::Heading;
use rocoto_ir::values::{Tuple, Value};

use super::{CommitTs, RelvarId};
use crate::encoding::{DecodeError, EncodeError, decode_tuple, encode};

/// The longest key fjall can store: 65,535 bytes.
pub const MAX_KEY_LEN: usize = u16::MAX as usize;

/// The bytes every key of `relvar` starts with.
pub fn relvar_prefix(relvar: RelvarId) -> [u8; 8] {
    relvar.0.to_be_bytes()
}

/// The bytes every version of the tuple with this key starts with.
pub fn key_prefix(relvar: RelvarId, key: &Tuple) -> Result<Vec<u8>, KeyError> {
    let mut out = relvar_prefix(relvar).to_vec();
    encode(&Value::Tuple(key.clone()), &mut out).map_err(KeyError::NotKeyable)?;
    Ok(out)
}

/// The key of the version of this tuple written at `ts`. With a reader's
/// `read_ts` it is also where to seek for the version the reader sees.
///
/// ```
/// use rocoto_ir::values::{ScalarValue, Tuple, Value};
/// use rocoto_storage::version::{CommitTs, RelvarId, version_key};
///
/// let key = Tuple::from_pairs([("sno".into(), Value::from(ScalarValue::Str("S1".into())))])
///     .unwrap();
/// let older = version_key(RelvarId(7), &key, CommitTs(3)).unwrap();
/// let newer = version_key(RelvarId(7), &key, CommitTs(9)).unwrap();
/// assert!(newer < older);   // newest first
/// ```
pub fn version_key(relvar: RelvarId, key: &Tuple, ts: CommitTs) -> Result<Vec<u8>, KeyError> {
    let mut out = key_prefix(relvar, key)?;
    out.extend_from_slice(&(!ts.0).to_be_bytes());
    if out.len() > MAX_KEY_LEN {
        return Err(KeyError::TooLong { len: out.len() });
    }
    Ok(out)
}

/// Reads a version key back: its relvar, the tuple key (of `key_heading`)
/// and the commit timestamp. Like [`version_key`], it refuses a key longer
/// than [`MAX_KEY_LEN`], so the two accept exactly the same keys.
pub fn decode_version_key(
    bytes: &[u8],
    key_heading: &Heading,
) -> Result<(RelvarId, Tuple, CommitTs), DecodeError> {
    if bytes.len() > MAX_KEY_LEN {
        return Err(DecodeError::TooLong {
            len: bytes.len(),
            max: MAX_KEY_LEN,
        });
    }
    let mut input = bytes;
    let relvar = RelvarId(u64::from_be_bytes(take8(&mut input)?));
    let key = decode_tuple(key_heading, &mut input)?;
    let ts = CommitTs(!u64::from_be_bytes(take8(&mut input)?));
    if !input.is_empty() {
        return Err(DecodeError::TrailingBytes { count: input.len() });
    }
    Ok((relvar, key, ts))
}

fn take8(input: &mut &[u8]) -> Result<[u8; 8], DecodeError> {
    let (head, rest) = input
        .split_first_chunk::<8>()
        .ok_or(DecodeError::UnexpectedEnd)?;
    *input = rest;
    Ok(*head)
}

/// A version key could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// The tuple key has an attribute with no key encoding.
    NotKeyable(EncodeError),
    /// The key would be longer than [`MAX_KEY_LEN`].
    TooLong {
        /// How long it would be.
        len: usize,
    },
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::NotKeyable(e) => e.fmt(f),
            KeyError::TooLong { len } => write!(
                f,
                "a key of {len} bytes is longer than the {MAX_KEY_LEN} that can be stored"
            ),
        }
    }
}

impl std::error::Error for KeyError {}

#[cfg(test)]
mod tests {
    use super::*;
    use rocoto_ir::types::Heading;
    use rocoto_ir::values::{Relation, ScalarValue};

    fn str_key(s: String) -> Tuple {
        Tuple::from_pairs([("k".into(), Value::from(ScalarValue::Str(s.into())))]).unwrap()
    }

    #[test]
    fn a_key_at_the_limit_is_stored_and_one_past_it_is_not() {
        // 8 for the relvar, 2 for the text's end, 8 for the timestamp.
        let fits = str_key("x".repeat(MAX_KEY_LEN - 18));
        assert_eq!(
            version_key(RelvarId(1), &fits, CommitTs(1)).unwrap().len(),
            MAX_KEY_LEN
        );
        let long = str_key("x".repeat(MAX_KEY_LEN - 17));
        let err = version_key(RelvarId(1), &long, CommitTs(1)).unwrap_err();
        let heading = fits.heading().clone();

        // Decoding agrees at the boundary: what can be written reads back,
        // and the same bytes one character longer are refused.
        let bytes = version_key(RelvarId(1), &fits, CommitTs(1)).unwrap();
        assert_eq!(
            decode_version_key(&bytes, &heading),
            Ok((RelvarId(1), fits, CommitTs(1)))
        );
        let mut over = bytes.clone();
        over.insert(8, b'x');
        assert_eq!(
            decode_version_key(&over, &heading),
            Err(DecodeError::TooLong {
                len: MAX_KEY_LEN + 1,
                max: MAX_KEY_LEN
            })
        );

        assert_eq!(
            err,
            KeyError::TooLong {
                len: MAX_KEY_LEN + 1
            }
        );
        assert_eq!(
            err.to_string(),
            "a key of 65536 bytes is longer than the 65535 that can be stored"
        );
    }

    #[test]
    fn a_relation_in_a_key_is_refused() {
        let key = Tuple::from_pairs([("r".into(), Relation::dum().into())]).unwrap();
        let err = key_prefix(RelvarId(1), &key).unwrap_err();
        assert!(matches!(err, KeyError::NotKeyable(_)));
        assert!(err.to_string().ends_with("cannot be part of a key"));
    }

    #[test]
    fn decoding_needs_the_whole_key_and_nothing_more() {
        let key = str_key("S1".into());
        let bytes = version_key(RelvarId(7), &key, CommitTs(9)).unwrap();
        let heading = &key.heading().clone();
        assert_eq!(
            decode_version_key(&bytes, heading),
            Ok((RelvarId(7), key, CommitTs(9)))
        );
        let short = &bytes[..bytes.len() - 1];
        assert_eq!(
            decode_version_key(short, heading),
            Err(DecodeError::UnexpectedEnd)
        );
        let long = [&bytes[..], &[0]].concat();
        assert_eq!(
            decode_version_key(&long, heading),
            Err(DecodeError::TrailingBytes { count: 1 })
        );
        assert_eq!(
            decode_version_key(&[], &Heading::empty()),
            Err(DecodeError::UnexpectedEnd)
        );
    }
}
