// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Every tuple of a relvar, as of a commit, in key order.
//!
//! One pass over the relvar's prefix. Versions of a tuple are adjacent and
//! newest first, so for each tuple the scan skips versions newer than
//! `read_ts`, takes the first one at or before it, and then skips the rest
//! of that tuple's versions by its prefix:
//!
//! ```text
//!   entry's prefix = current?   ─▶ an older version: skip
//!   entry's ts > read_ts?       ─▶ too new: skip, an older one may follow
//!   otherwise                   ─▶ this tuple's version: current = prefix
//!                                    decode the key
//!                                    tombstone ─▶ skip
//!                                    live      ─▶ decode the rest, yield
//! ```

use rocoto_ir::values::Tuple;

use super::{Layout, ReadError, split_key};
use crate::encoding::{DecodeError, decode_tuple};
use crate::engine::Engine;
use crate::version::{CommitTs, Version, decode_version, relvar_prefix};

/// Every tuple of `layout`'s relvar as of `read_ts`, as its key and the
/// rest of its attributes, in key order. Read lazily.
pub fn scan<'a, E: Engine>(engine: &E, layout: &'a Layout, read_ts: CommitTs) -> Scan<'a, E> {
    let prefix = relvar_prefix(layout.relvar);
    Scan {
        entries: engine.scan(&prefix, &prefix),
        layout,
        read_ts: read_ts.0,
        current: None,
        failed: false,
    }
}

/// The tuples of a [`scan`].
pub struct Scan<'a, E: Engine> {
    entries: E::Scan,
    layout: &'a Layout,
    read_ts: u64,
    /// The prefix of the tuple last resolved, whose older versions to skip.
    current: Option<Vec<u8>>,
    /// Set at the first error, which ends the scan.
    failed: bool,
}

impl<E: Engine> Scan<'_, E> {
    /// The prefix of the tuple last yielded: its key, as stored. Valid
    /// until the next call to `next`.
    pub(crate) fn last_prefix(&self) -> Option<&[u8]> {
        self.current.as_deref()
    }

    /// Looks at one entry: a tuple to yield, or nothing.
    fn step(&mut self, k: &[u8], v: &[u8]) -> Result<Option<(Tuple, Tuple)>, ReadError> {
        let (prefix, ts) = split_key(k).map_err(ReadError::Corrupt)?;
        if self.current.as_deref() == Some(prefix) || ts > self.read_ts {
            return Ok(None);
        }
        self.current = Some(prefix.to_vec());
        // The key is checked even for a tombstone: a corrupt one would
        // otherwise hide nothing, and the tuple's older live version would
        // follow under its true prefix, as if current.
        let mut key_bytes = &prefix[8..];
        let key = decode_tuple(&self.layout.key, &mut key_bytes).map_err(ReadError::Corrupt)?;
        if !key_bytes.is_empty() {
            let count = key_bytes.len();
            return Err(ReadError::Corrupt(DecodeError::TrailingBytes { count }));
        }
        match decode_version(v, &self.layout.rest).map_err(ReadError::Corrupt)? {
            Version::Deleted => Ok(None),
            Version::Live(rest) => Ok(Some((key, rest))),
        }
    }
}

impl<E: Engine> Iterator for Scan<'_, E> {
    type Item = Result<(Tuple, Tuple), ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        while let Some(entry) = self.entries.next() {
            let step = entry
                .map_err(ReadError::Engine)
                .and_then(|(k, v)| self.step(k.as_ref(), v.as_ref()));
            match step {
                Ok(None) => continue,
                Ok(Some(tuple)) => return Some(Ok(tuple)),
                Err(e) => {
                    self.failed = true;
                    return Some(Err(e));
                }
            }
        }
        None
    }
}
