//! MVCC storage for tbd, layered on fjall.
//!
//! We use fjall as a plain ordered key-value store and implement
//! multi-versioning ourselves, so that we control visibility, conflict
//! detection and (later) replication. fjall's own transactional databases are
//! not used.
//!
//! # Layout
//!
//! Every version of every tuple is one entry in the `data` keyspace:
//!
//! ```text
//! key   = relvar_id (u64 BE) | encoded key attributes | !commit_ts (u64 BE)
//! value = 0x00 (tombstone)  |  0x01 + encoded tuple
//! ```
//!
//! Inverting the timestamp makes the newest version of a key sort first, so
//! a snapshot read at `ts` takes the first version whose commit timestamp is
//! `<= ts`.
//!
//! The catalog is stored the same way, as two system relvars (relvar
//! definitions and constraints), so DDL is transactional and versioned like
//! any other write.
//!
//! # Transactions
//!
//! Snapshot isolation with first-committer-wins. A transaction reads as of the
//! timestamp at which it began and buffers its writes. At commit, under a
//! global commit lock, it fails if any key it wrote has a version newer than
//! its snapshot. Otherwise a caller-supplied validator (constraint checking)
//! runs against the latest committed state plus the transaction's writes, and
//! everything is applied in one atomic fjall write batch.
//!
//! Not yet implemented: garbage collection of old versions, serializable
//! isolation, secondary indexes, streaming scans.

mod encoding;
mod engine;

pub use engine::{Engine, Snapshot, Transaction, TupleScan};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("storage I/O error: {0}")]
    Fjall(#[from] fjall::Error),
    #[error("transaction conflict: another transaction committed a change to the same data first")]
    Conflict,
    #[error("key constraint violated on `{relvar}`: a tuple with key {key} already exists")]
    KeyViolation { relvar: String, key: String },
    #[error("key is too long: {len} bytes encoded, the maximum is {max}")]
    KeyTooLong { len: usize, max: usize },
    #[error("relvar `{0}` already exists")]
    RelvarExists(String),
    #[error("constraint `{0}` already exists")]
    ConstraintExists(String),
    #[error("operator `{0}` already exists")]
    OperatorExists(String),
    #[error("type `{0}` already exists")]
    TypeExists(String),
    #[error("corrupt data: {0}")]
    Corrupt(String),
}
