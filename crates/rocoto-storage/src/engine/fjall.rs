// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The fjall engine: the only module in rocotodb that names fjall.
//!
//! fjall is a log-structured merge tree (LSM tree). A write goes to a
//! journal on disk and to a sorted table in memory, which is flushed to
//! sorted files that are merged in the background. All versions live in
//! one keyspace (fjall's name for a separate tree), `versions`:
//!
//! ```text
//!   data dir/
//!     journals ── each batch, synced before write() returns
//!     keyspaces/versions/ ── sorted tables of version keys and values
//! ```
//!
//! fjall stores a key's length as a `u16` and a value's as a `u32`, so
//! keys are at most 65,535 bytes and values just under 4 GiB. It asserts
//! both, and that keys aren't empty, so they are checked before a batch
//! reaches it. Its errors, and its byte and iterator types, are wrapped here,
//! so no fjall type is part of this crate's API.

use std::path::Path;

use ::fjall::{Database, Guard, Iter, Keyspace, KeyspaceCreateOptions, PersistMode, Slice};

use super::{Engine, EngineError, ScanRange, WriteBatch, scan_bounds};

/// An engine on disk, in fjall.
pub struct Fjall {
    db: Database,
    versions: Keyspace,
}

impl Fjall {
    /// Opens the store in the directory `path`, creating it if need be.
    pub fn open(path: &Path) -> Result<Self, EngineError> {
        let db = Database::builder(path).open().map_err(failed)?;
        let versions = db
            .keyspace("versions", KeyspaceCreateOptions::default)
            .map_err(failed)?;
        Ok(Fjall { db, versions })
    }
}

impl Engine for Fjall {
    const MAX_KEY_LEN: usize = u16::MAX as usize;
    const MAX_VALUE_LEN: usize = u32::MAX as usize;

    type Bytes = FjallBytes;
    type Scan = FjallScan;

    fn scan(&self, from: &[u8], prefix: &[u8]) -> FjallScan {
        let bounds: Option<ScanRange> = scan_bounds(from, prefix);
        FjallScan(bounds.map(|bounds| self.versions.range(bounds)))
    }

    fn write(&self, batch: WriteBatch) -> Result<(), EngineError> {
        batch.check(Self::MAX_KEY_LEN, Self::MAX_VALUE_LEN)?;
        let mut b = self.db.batch().durability(Some(PersistMode::SyncAll));
        for (k, v) in batch.puts() {
            b.insert(&self.versions, k.as_slice(), v.as_slice());
        }
        b.commit().map_err(failed)
    }
}

/// Bytes read from fjall, shared with it rather than copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FjallBytes(Slice);

impl AsRef<[u8]> for FjallBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// The entries of a [`Fjall`] scan, read lazily. None for an empty scan.
pub struct FjallScan(Option<Iter>);

impl Iterator for FjallScan {
    type Item = Result<(FjallBytes, FjallBytes), EngineError>;

    fn next(&mut self) -> Option<Self::Item> {
        let entry: Guard = self.0.as_mut()?.next()?;
        Some(
            entry
                .into_inner()
                .map(|(k, v)| (FjallBytes(k), FjallBytes(v)))
                .map_err(failed),
        )
    }
}

fn failed(e: ::fjall::Error) -> EngineError {
    EngineError::Failed(Box::new(e))
}
