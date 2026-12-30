// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Engines: the ordered key-value stores versions are kept in.
//!
//! Everything above this module (keys, versions, transactions) is ours,
//! and asks very little of the store underneath. [`Engine`] is that
//! little, so fjall could be replaced by another store, such as RocksDB,
//! by writing one more implementation of it:
//!
//! ```text
//!     transactions, MVCC        (ours: generic over E: Engine)
//!   ─────────── Engine ──────────────────────────────────────────
//!     Fjall                     Memory
//!     fjall on disk             a BTreeMap, for tests
//! ```
//!
//! The transaction layer takes the engine as a type parameter, not as a
//! `dyn Engine`, so each use is compiled for the one engine it runs on:
//! calls go straight to fjall and can be inlined, and the trait costs
//! nothing at run time.
//!
//! What an engine must do:
//!
//! 1. Order keys by their bytes, as `[u8]` compares.
//! 2. Scan forward from a key, within a prefix ([`Engine::scan`]).
//! 3. Apply a [`WriteBatch`] atomically: after a crash, all of it or none.
//! 4. Make a batch durable before [`Engine::write`] returns.
//!
//! And what it need not do: snapshots, transactions or conflict checks.
//! Versions carry their own commit timestamps, and readers skip any
//! newer than their own, so a scan that sees writes made after it began
//! is harmless.
//!
//! Each engine also says how long a key it can store
//! ([`Engine::MAX_KEY_LEN`]), and refuses longer keys in a batch with
//! [`EngineError::KeyTooLong`], writing nothing.

mod fjall;
mod memory;

pub use self::fjall::{Fjall, FjallBytes, FjallScan};
pub use self::memory::Memory;

use std::error::Error;
use std::fmt;
use std::ops::Bound;

/// An ordered, durable key-value store.
pub trait Engine: Send + Sync {
    /// The longest key the engine can store.
    const MAX_KEY_LEN: usize;

    /// The engine's own bytes, so reads need not copy.
    type Bytes: AsRef<[u8]>;

    /// The iterator [`Engine::scan`] returns.
    type Scan: Iterator<Item = Result<(Self::Bytes, Self::Bytes), EngineError>>;

    /// Every entry whose key is at least `from` and starts with `prefix`,
    /// in key order. A seek is the first of them.
    fn scan(&self, from: &[u8], prefix: &[u8]) -> Self::Scan;

    /// Applies every write in `batch`, atomically and durably.
    fn write(&self, batch: WriteBatch) -> Result<(), EngineError>;
}

/// Writes to apply together. Versions are only ever added, so a batch
/// only puts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WriteBatch {
    puts: Vec<(Vec<u8>, Vec<u8>)>,
}

impl WriteBatch {
    /// An empty batch.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets `key` to `value`, replacing any value it has.
    pub fn put(&mut self, key: Vec<u8>, value: Vec<u8>) {
        self.puts.push((key, value));
    }

    /// The puts, in the order they were made.
    pub fn puts(&self) -> &[(Vec<u8>, Vec<u8>)] {
        &self.puts
    }

    /// Refuses the batch if any key is longer than `max`.
    fn check(&self, max: usize) -> Result<(), EngineError> {
        match self.puts.iter().find(|(k, _)| k.len() > max) {
            Some((k, _)) => Err(EngineError::KeyTooLong { len: k.len(), max }),
            None => Ok(()),
        }
    }
}

/// The start and end of a scan, as `range` takes them.
type ScanRange = (Bound<Vec<u8>>, Bound<Vec<u8>>);

/// The bounds of a scan: from the later of `from` and `prefix`, up to the
/// first key past every key with `prefix`. None if `from` is already past
/// them all, so the scan is empty: a range whose start is after its end
/// would panic in a `BTreeMap`.
fn scan_bounds(from: &[u8], prefix: &[u8]) -> Option<ScanRange> {
    let start = from.max(prefix).to_vec();
    let end = prefix_end(prefix);
    if end.as_ref().is_some_and(|end| start >= *end) {
        return None;
    }
    Some((
        Bound::Included(start),
        end.map_or(Bound::Unbounded, Bound::Excluded),
    ))
}

/// The least key greater than every key starting with `prefix`, if there
/// is one: `prefix` with its trailing `FF`s dropped and its last byte
/// increased. A prefix of only `FF`s, or none, has none.
///
/// ```text
///   61 62      ─▶  61 63
///   61 FF FF   ─▶  62
///   FF FF      ─▶  none: every key from there on starts with it
/// ```
fn prefix_end(prefix: &[u8]) -> Option<Vec<u8>> {
    let last = prefix.iter().rposition(|&b| b != 0xFF)?;
    let mut end = prefix[..=last].to_vec();
    end[last] += 1;
    Some(end)
}

/// The engine could not do what was asked.
#[derive(Debug)]
pub enum EngineError {
    /// A key in a batch is longer than the engine can store.
    KeyTooLong {
        /// Its length in bytes.
        len: usize,
        /// The longest the engine can store.
        max: usize,
    },
    /// The engine itself failed, such as on a disk error.
    Failed(Box<dyn Error + Send + Sync>),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::KeyTooLong { len, max } => {
                write!(
                    f,
                    "a key of {len} bytes is longer than the {max} that can be stored"
                )
            }
            EngineError::Failed(e) => write!(f, "the storage engine failed: {e}"),
        }
    }
}

impl Error for EngineError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            EngineError::KeyTooLong { .. } => None,
            EngineError::Failed(e) => Some(e.as_ref()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_a_prefix_is_the_next_key_past_it() {
        assert_eq!(prefix_end(&[0x61, 0x62]), Some(vec![0x61, 0x63]));
        assert_eq!(prefix_end(&[0x61, 0xFF, 0xFF]), Some(vec![0x62]));
        assert_eq!(prefix_end(&[0xFF, 0xFF]), None);
        assert_eq!(prefix_end(&[]), None);
    }

    #[test]
    fn a_scan_starts_no_earlier_than_its_prefix() {
        let bounds = scan_bounds(&[0x01], &[0x05]);
        assert_eq!(
            bounds,
            Some((Bound::Included(vec![0x05]), Bound::Excluded(vec![0x06])))
        );
    }

    #[test]
    fn a_scan_from_past_its_prefix_is_empty() {
        assert_eq!(scan_bounds(&[0x06], &[0x05]), None);
        assert_eq!(
            scan_bounds(&[0x05, 0x01], &[0x05]).map(|b| b.1),
            Some(Bound::Excluded(vec![0x06]))
        );
    }

    #[test]
    fn errors_say_what_went_wrong() {
        let long = EngineError::KeyTooLong { len: 9, max: 8 };
        assert_eq!(
            long.to_string(),
            "a key of 9 bytes is longer than the 8 that can be stored"
        );
        assert!(long.source().is_none());
        let failed = EngineError::Failed("disk full".into());
        assert_eq!(failed.to_string(), "the storage engine failed: disk full");
        assert_eq!(failed.source().unwrap().to_string(), "disk full");
    }
}
