// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! What the store keeps about itself: its format version, and its last
//! commit.
//!
//! Both live beside the versions, under relvar 0, which the catalog
//! never gives a relvar. Their keys are nine bytes, and every version
//! key is at least sixteen (a relvar and a timestamp), so they can't be
//! mistaken for versions:
//!
//! ```text
//!   key                          value
//!   00 00 00 00 00 00 00 00 01   format version: u32 BE
//!   00 00 00 00 00 00 00 00 02   last commit: u64 BE
//! ```
//!
//! The last commit is written in the same batch as the commit's
//! versions, so after a crash it is always the newest commit there is.
//! Opening reads it back rather than looking for the newest version,
//! which would mean reading every key.
//!
//! The format version says how everything in the store is laid out. A
//! build knows one, [`FORMAT_VERSION`], and refuses a store with any
//! other rather than guess. An older one will be migrated once there is
//! one.

use std::fmt;

use crate::engine::{Engine, EngineError, WriteBatch};
use crate::version::{CommitTs, RelvarId, relvar_prefix};

/// The layout of stores this build makes and reads.
pub const FORMAT_VERSION: u32 = 1;

/// The relvar the store's own keys live under.
pub const STORE_RELVAR: RelvarId = RelvarId(0);

/// The key of one of the store's own entries.
fn meta_key(tag: u8) -> Vec<u8> {
    let mut key = relvar_prefix(STORE_RELVAR).to_vec();
    key.push(tag);
    key
}

/// The key of the format version.
fn format_key() -> Vec<u8> {
    meta_key(1)
}

/// The key of the last commit.
pub(crate) fn last_commit_key() -> Vec<u8> {
    meta_key(2)
}

/// Reads the store in `engine`, or makes one there if it is empty, and
/// returns its last commit.
pub(crate) fn open<E: Engine>(engine: &E) -> Result<CommitTs, OpenError> {
    let Some(format) = read(engine, &format_key())? else {
        match engine.scan(&[], &[]).next() {
            Some(Ok(_)) => return Err(OpenError::NotAStore),
            Some(Err(e)) => return Err(OpenError::Engine(e)),
            None => {}
        }
        let mut batch = WriteBatch::new();
        batch.put(format_key(), FORMAT_VERSION.to_be_bytes().to_vec());
        batch.put(last_commit_key(), 0u64.to_be_bytes().to_vec());
        engine.write(batch).map_err(OpenError::Engine)?;
        return Ok(CommitTs(0));
    };
    let format = format
        .try_into()
        .map(u32::from_be_bytes)
        .map_err(|_| OpenError::Corrupt("the format version is not four bytes"))?;
    if format != FORMAT_VERSION {
        return Err(OpenError::UnknownFormat { found: format });
    }
    let last = read(engine, &last_commit_key())?
        .ok_or(OpenError::Corrupt("the last commit is missing"))?;
    let last = last
        .try_into()
        .map(u64::from_be_bytes)
        .map_err(|_| OpenError::Corrupt("the last commit is not eight bytes"))?;
    Ok(CommitTs(last))
}

/// The value stored under exactly `key`, if any.
fn read<E: Engine>(engine: &E, key: &[u8]) -> Result<Option<Vec<u8>>, OpenError> {
    match engine.scan(key, key).next() {
        Some(Ok((k, v))) if k.as_ref() == key => Ok(Some(v.as_ref().to_vec())),
        Some(Err(e)) => Err(OpenError::Engine(e)),
        _ => Ok(None),
    }
}

/// A store could not be opened.
#[derive(Debug)]
pub enum OpenError {
    /// The engine holds data, but not a store's.
    NotAStore,
    /// The store has a format version this build doesn't know.
    UnknownFormat {
        /// The store's version.
        found: u32,
    },
    /// The store's own entries are not what any build wrote.
    Corrupt(&'static str),
    /// The engine failed.
    Engine(EngineError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::NotAStore => f.write_str("the engine holds data that is not a store's"),
            OpenError::UnknownFormat { found } => write!(
                f,
                "the store has format version {found}, and this build knows only {FORMAT_VERSION}"
            ),
            OpenError::Corrupt(what) => write!(f, "the store is corrupt: {what}"),
            OpenError::Engine(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for OpenError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_what_went_wrong() {
        let cases = [
            (
                OpenError::NotAStore,
                "the engine holds data that is not a store's",
            ),
            (
                OpenError::UnknownFormat { found: 2 },
                "the store has format version 2, and this build knows only 1",
            ),
            (
                OpenError::Corrupt("the last commit is missing"),
                "the store is corrupt: the last commit is missing",
            ),
            (
                OpenError::Engine(EngineError::EmptyKey),
                "a key can't be empty",
            ),
        ];
        for (e, want) in cases {
            assert_eq!(e.to_string(), want);
        }
    }
}
