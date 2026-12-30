// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The store: transactions over an engine, with snapshot isolation.
//!
//! A transaction reads as of `read_ts`, the last commit when it began,
//! and buffers its writes in memory. Nothing reaches the engine until it
//! commits, and then everything does, in one batch:
//!
//! ```text
//!   begin       read_ts = last_committed                       (no lock)
//!   get, scan   lay the buffer over the snapshot at read_ts ([`scan`])
//!   put, delete go to the buffer
//!   savepoint   marks the buffer, to roll back to ([`savepoint`])
//!   commit      under the commit lock:
//!     1. conflict?  a written key has a version newer than read_ts
//!                   ─▶ CommitError::Conflict, nothing written
//!     2. write      every version at commit_ts = last + 1, and the
//!                   new last commit, in one durable batch
//!     3. publish    last_committed = commit_ts
//! ```
//!
//! Step 1 is *first committer wins*: of two transactions that write the
//! same key concurrently, the second to commit sees the first's version,
//! newer than its snapshot, and fails, so neither overwrites a change it
//! never saw. Checking database constraints, to stop write skew, will go
//! between steps 1 and 2 once there are constraints (ARCHITECTURE.md).
//!
//! Readers take no lock. Until step 3 a commit's versions are newer than
//! every reader's `read_ts`, so they are skipped, and a reader that
//! begins after it sees all of them: a commit is seen whole or not at
//! all.
//!
//! The alternative, writing versions as they are made and marking them
//! committed later, as Postgres does, keeps large transactions out of
//! memory, but makes every reader ask whether each version it meets has
//! committed. Here a transaction's writes are held in memory until it
//! commits, up to a limit ([`DEFAULT_WRITE_LIMIT`]).
//!
//! **A commit that fails part way stops all commits.** If the engine
//! fails writing a batch, it may have kept some of it, perhaps not
//! durably, so `last + 1` can't safely be used again. The store refuses
//! every later commit until it is reopened, which recovers the last
//! commit from what is durable ([`meta`]). Postgres stops on a failed
//! `fsync` for the same reason. Reads go on, since versions newer than
//! a reader's `read_ts` are skipped.

pub mod commit;
pub mod meta;
pub mod savepoint;
pub mod scan;
pub mod transaction;

pub use commit::CommitError;
pub use meta::{FORMAT_VERSION, OpenError};
pub use savepoint::{SAVEPOINT_SIZE, Savepoint, SavepointEnded};
pub use scan::TransactionScan;
pub use transaction::{DEFAULT_WRITE_LIMIT, Transaction, WriteError};

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::engine::Engine;
use crate::version::CommitTs;

/// Transactions over an engine.
pub struct Store<E: Engine> {
    engine: E,
    /// The last commit, which new transactions read as of.
    last_committed: AtomicU64,
    /// Held through each commit, so commits happen one at a time. True
    /// once a commit has failed part way, which stops all commits.
    commit_lock: Mutex<bool>,
    /// The most a transaction may buffer, in encoded bytes.
    write_limit: usize,
}

impl<E: Engine> Store<E> {
    /// Opens the store kept in `engine`, or makes one if `engine` is empty.
    ///
    /// The store must be the only writer to `engine` while it is open:
    /// it numbers commits itself, so a second store, or anything else
    /// writing to the same data, could stamp versions with a timestamp a
    /// reader already reads at, and break its snapshot.
    pub fn open(engine: E) -> Result<Self, OpenError> {
        let last = meta::open(&engine)?;
        Ok(Store {
            engine,
            last_committed: AtomicU64::new(last.0),
            commit_lock: Mutex::new(false),
            write_limit: DEFAULT_WRITE_LIMIT,
        })
    }

    /// Limits each transaction to buffering `bytes` of writes, encoded.
    pub fn with_write_limit(mut self, bytes: usize) -> Self {
        self.write_limit = bytes;
        self
    }

    /// The engine, for snapshot reads.
    pub fn engine(&self) -> &E {
        &self.engine
    }

    /// The last commit.
    pub fn last_committed(&self) -> CommitTs {
        CommitTs(self.last_committed.load(Ordering::Acquire))
    }

    /// Begins a transaction, reading as of the last commit.
    pub fn begin(&self) -> Transaction<'_, E> {
        Transaction::new(self, self.last_committed())
    }
}
