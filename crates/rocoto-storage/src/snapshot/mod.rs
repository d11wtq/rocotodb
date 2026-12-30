// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Snapshot reads: a relvar's committed tuples as of a commit.
//!
//! A reader at `read_ts` sees each tuple's newest version at or before
//! `read_ts` ([`crate::version`]), and no tuple if that version is a
//! tombstone. Both ways of reading follow from how versions sort:
//!
//! - [`get`](mod@get), one tuple by its key, is one seek: the first
//!   version from `version_key(…, read_ts)` within the tuple's prefix.
//! - [`scan`](mod@scan), every tuple of a relvar, walks the relvar's
//!   prefix once, in key order, taking the first version at or before
//!   `read_ts` of each tuple and skipping the rest:
//!
//! ```text
//!   read_ts = 8
//!
//!   s │ "S1" │ !9    00              too new: skip
//!   s │ "S1" │ !7    01 … 30 …       S1's version at 8  ─▶ yield S1
//!   s │ "S1" │ !3    01 … 20 …       older: skip
//!   s │ "S2" │ !5    00              S2's version at 8 is a tombstone
//!   s │ "S2" │ !2    01 …            older: skip
//!   s │ "S3" │ !4    01 …            ─▶ yield S3
//! ```
//!
//! A tuple is read back as its key and the rest of its attributes, the
//! two halves it is stored as. Only the version taken for each tuple is
//! decoded: a skipped one is judged by its key's last eight bytes alone.
//!
//! What is stored is trusted no further than encodings are: a key or
//! value that is not what some write made is a [`ReadError`], and a scan
//! ends at its first error, since going on could yield an older version
//! of the tuple it failed on as if it were current.

pub mod get;
pub mod scan;

pub use get::get;
pub use scan::{Scan, scan};

use std::fmt;

use rocoto_ir::types::Heading;
use rocoto_ir::values::Tuple;

use crate::encoding::DecodeError;
use crate::engine::EngineError;
use crate::version::{KeyError, RelvarId, key_prefix};

/// How a relvar's tuples are stored: its id, and its attributes split
/// into its key and the rest. The catalog will hold these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The relvar.
    pub relvar: RelvarId,
    /// Its key attributes.
    pub key: Heading,
    /// Its other attributes.
    pub rest: Heading,
}

/// A snapshot read failed.
#[derive(Debug)]
pub enum ReadError {
    /// The key asked for has another heading than the relvar's key. Keys
    /// are stored as values alone, so it could match another key's bytes.
    WrongKey {
        /// The relvar's key.
        want: Heading,
        /// The key asked for.
        got: Heading,
    },
    /// The key asked for has an attribute no key can hold.
    Key(KeyError),
    /// A stored key or value is not what any write made.
    Corrupt(DecodeError),
    /// The engine failed.
    Engine(EngineError),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::WrongKey { want, got } => {
                write!(f, "the key {got} is not of the relvar's key {want}")
            }
            ReadError::Key(e) => e.fmt(f),
            ReadError::Corrupt(e) => write!(f, "a stored version is corrupt: {e}"),
            ReadError::Engine(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

/// The prefix of the versions of the tuple with `key`: refused unless
/// `key` has the relvar's key heading, since keys are stored as values
/// alone and one of another heading could match another key's bytes.
pub(crate) fn prefix_of(layout: &Layout, key: &Tuple) -> Result<Vec<u8>, ReadError> {
    if key.heading() != &layout.key {
        return Err(ReadError::WrongKey {
            want: layout.key.clone(),
            got: key.heading().clone(),
        });
    }
    key_prefix(layout.relvar, key).map_err(ReadError::Key)
}

/// The commit timestamp of `key`, a version found under `prefix`. Keys of
/// one type are prefix-free, so what follows the prefix can only be a
/// timestamp, of eight bytes.
pub(crate) fn version_ts(key: &[u8], prefix: &[u8]) -> Result<u64, DecodeError> {
    let want = prefix.len() + 8;
    match key.len() {
        len if len < want => Err(DecodeError::UnexpectedEnd),
        len if len > want => Err(DecodeError::TrailingBytes { count: len - want }),
        _ => split_key(key).map(|(_, ts)| ts),
    }
}

/// Splits a stored key into the tuple's prefix and its commit timestamp,
/// which is the last eight bytes, flipped.
fn split_key(key: &[u8]) -> Result<(&[u8], u64), DecodeError> {
    // Eight for the relvar, eight for the timestamp.
    if key.len() < 16 {
        return Err(DecodeError::UnexpectedEnd);
    }
    let (prefix, ts) = key.split_at(key.len() - 8);
    let ts = u64::from_be_bytes(ts.try_into().expect("eight bytes"));
    Ok((prefix, !ts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_splits_into_prefix_and_timestamp() {
        let mut key = vec![0; 8];
        key.extend_from_slice(b"S1");
        key.extend_from_slice(&(!7u64).to_be_bytes());
        assert_eq!(split_key(&key), Ok((&key[..10], 7)));
        assert_eq!(split_key(&key[..15]), Err(DecodeError::UnexpectedEnd));
    }

    #[test]
    fn errors_say_what_went_wrong() {
        let corrupt = ReadError::Corrupt(DecodeError::UnexpectedEnd);
        assert_eq!(
            corrupt.to_string(),
            "a stored version is corrupt: the key ended in the middle of a value"
        );
        let key = ReadError::Key(KeyError::TooLong { len: 9, max: 8 });
        assert_eq!(
            key.to_string(),
            "a key of 9 bytes is longer than the 8 that can be stored"
        );
        let int = |name: &str| {
            Heading::new([(
                rocoto_ir::Name::new(name),
                rocoto_ir::types::IntType::I64.into(),
            )])
            .unwrap()
        };
        let wrong = ReadError::WrongKey {
            want: int("k"),
            got: int("j"),
        };
        assert_eq!(
            wrong.to_string(),
            "the key { j: i64 } is not of the relvar's key { k: i64 }"
        );
        let engine = ReadError::Engine(EngineError::EmptyKey);
        assert_eq!(engine.to_string(), "a key can't be empty");
    }
}
