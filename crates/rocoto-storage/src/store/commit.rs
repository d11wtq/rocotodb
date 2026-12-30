// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Committing a transaction: check for conflicts, write, publish.
//!
//! Under the commit lock, each written key's newest version is one seek,
//! to the key's prefix, since the newest version sorts first:
//!
//! ```text
//!   read_ts = 7, writing S1 and S2
//!
//!   s │ "S1" │ !9  …   newest is 9 > 7: someone else wrote S1  ─▶ conflict
//!   s │ "S2" │ !4  …   newest is 4 <= 7: seen by this one      ─▶ fine
//! ```
//!
//! With no conflict, the commit's timestamp is the last commit plus one.
//! Every version, and the new last commit, go to the engine in one
//! batch, which is durable once written; then the new timestamp is
//! published for transactions that begin from then on.

use std::fmt;
use std::sync::atomic::Ordering;

use super::Transaction;
use super::meta::last_commit_key;
use crate::encoding::DecodeError;
use crate::engine::{Engine, EngineError, WriteBatch};
use crate::snapshot::version_ts;
use crate::version::CommitTs;

impl<E: Engine> Transaction<'_, E> {
    /// Commits the transaction, returning its commit's timestamp, or
    /// None if it wrote nothing, so there was nothing to commit.
    pub fn commit(self) -> Result<Option<CommitTs>, CommitError> {
        if self.writes.is_empty() {
            return Ok(None);
        }
        let store = self.store;
        // Poisoned only if a commit panicked part way.
        let Ok(mut broken) = store.commit_lock.lock() else {
            return Err(CommitError::Stopped);
        };
        if *broken {
            return Err(CommitError::Stopped);
        }
        for prefix in self.writes.keys() {
            if let Some(entry) = store.engine.scan(prefix, prefix).next() {
                let (k, _) = entry.map_err(CommitError::Engine)?;
                let ts = version_ts(k.as_ref(), prefix).map_err(CommitError::Corrupt)?;
                if ts > self.read_ts.0 {
                    return Err(CommitError::Conflict);
                }
            }
        }
        let last = store.last_committed.load(Ordering::Acquire);
        let Some(ts) = last.checked_add(1) else {
            return Err(CommitError::OutOfTimestamps);
        };
        let mut batch = WriteBatch::new();
        for (prefix, write) in self.writes {
            let mut key = prefix;
            key.extend_from_slice(&(!ts).to_be_bytes());
            batch.put(key, write.value);
        }
        batch.put(last_commit_key(), ts.to_be_bytes().to_vec());
        if let Err(e) = store.engine.write(batch) {
            // Every key and value was checked when it was written, so the
            // engine itself failed, and may have kept part of the batch.
            *broken = true;
            return Err(CommitError::Engine(e));
        }
        store.last_committed.store(ts, Ordering::Release);
        Ok(Some(CommitTs(ts)))
    }
}

/// A commit failed. Every error but [`CommitError::Engine`] is found
/// before anything is written, so nothing was committed.
#[derive(Debug)]
pub enum CommitError {
    /// Another transaction committed a write to a key this one wrote,
    /// after this one began. Nothing was committed, and retrying may
    /// succeed.
    Conflict,
    /// An earlier commit failed part way, so the store must be reopened
    /// before anything more is committed.
    Stopped,
    /// Every timestamp has been used.
    OutOfTimestamps,
    /// A stored key is not what any write made.
    Corrupt(DecodeError),
    /// The engine failed, during the conflict check or the write. A
    /// failed write's outcome is unknown: the engine may have kept the
    /// whole batch, so after a reopen the commit may turn out to have
    /// happened. Retrying could apply it twice.
    Engine(EngineError),
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommitError::Conflict => {
                f.write_str("another transaction changed what this one wrote, after this one began")
            }
            CommitError::Stopped => {
                f.write_str("a commit failed part way, so the store must be reopened")
            }
            CommitError::OutOfTimestamps => f.write_str("every commit timestamp has been used"),
            CommitError::Corrupt(e) => write!(f, "a stored version is corrupt: {e}"),
            CommitError::Engine(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for CommitError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_what_went_wrong() {
        let cases = [
            (
                CommitError::Conflict,
                "another transaction changed what this one wrote, after this one began",
            ),
            (
                CommitError::Stopped,
                "a commit failed part way, so the store must be reopened",
            ),
            (
                CommitError::OutOfTimestamps,
                "every commit timestamp has been used",
            ),
            (
                CommitError::Corrupt(DecodeError::UnexpectedEnd),
                "a stored version is corrupt: the key ended in the middle of a value",
            ),
            (
                CommitError::Engine(EngineError::EmptyKey),
                "a key can't be empty",
            ),
        ];
        for (e, want) in cases {
            assert_eq!(e.to_string(), want);
        }
    }
}
