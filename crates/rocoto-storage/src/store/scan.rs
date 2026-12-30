// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! A transaction's scan of a relvar: its snapshot, with its own writes
//! laid over it.
//!
//! The snapshot's scan and the buffer are both in key order, by the
//! bytes of each key, so the two merge in one pass, like two sorted
//! lists. Where both have a key, the buffer's write is the newer, so it
//! wins, and a buffered delete hides the snapshot's tuple:
//!
//! ```text
//!   snapshot        buffer               scan
//!   S1 {20}                              S1 {20}
//!   S2 {10}         S2 {40}              S2 {40}      the write wins
//!                   S3 {30}              S3 {30}      new
//!   S4 {50}         S4 deleted                        hidden
//! ```
//!
//! Each side is compared by its key's stored bytes, which give the same
//! order the snapshot's scan does, so nothing is decoded to compare.
//! The snapshot's side is read lazily, one tuple ahead; the buffer is
//! already in memory. The scan ends at the snapshot's first error, as
//! the snapshot's scan does.

use std::cmp::Ordering;
use std::collections::btree_map;
use std::iter::Peekable;
use std::ops::Bound;

use rocoto_ir::values::Tuple;

use super::Transaction;
use super::transaction::Write;
use crate::engine::Engine;
use crate::snapshot::{Layout, ReadError, Scan, scan};
use crate::version::{Version, relvar_prefix};

impl<E: Engine> Transaction<'_, E> {
    /// Every tuple of `layout`'s relvar as this transaction sees it, as
    /// its key and the rest of its attributes, in key order.
    pub fn scan<'t>(&'t self, layout: &'t Layout) -> TransactionScan<'t, E> {
        let start = relvar_prefix(layout.relvar).to_vec();
        // The first key of the next relvar, if there is one.
        let end = match layout.relvar.0.checked_add(1) {
            Some(next) => Bound::Excluded(next.to_be_bytes().to_vec()),
            None => Bound::Unbounded,
        };
        TransactionScan {
            committed: scan(&self.store.engine, layout, self.read_ts),
            next_committed: None,
            committed_done: false,
            failed: false,
            buffered: self.writes.range((Bound::Included(start), end)).peekable(),
        }
    }
}

/// The tuples of a transaction's [`Transaction::scan`].
pub struct TransactionScan<'t, E: Engine> {
    committed: Scan<'t, E>,
    /// The snapshot's next tuple, read but not yet yielded. Its key's
    /// bytes are `committed.last_prefix()`.
    next_committed: Option<(Tuple, Tuple)>,
    /// The snapshot's scan has ended.
    committed_done: bool,
    /// Set at the snapshot's first error, which ends the scan.
    failed: bool,
    buffered: Peekable<btree_map::Range<'t, Vec<u8>, Write>>,
}

impl<E: Engine> Iterator for TransactionScan<'_, E> {
    type Item = Result<(Tuple, Tuple), ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        loop {
            if self.next_committed.is_none() && !self.committed_done {
                match self.committed.next() {
                    Some(Ok(tuple)) => self.next_committed = Some(tuple),
                    Some(Err(e)) => {
                        self.failed = true;
                        return Some(Err(e));
                    }
                    None => self.committed_done = true,
                }
            }
            let order = match (&self.next_committed, self.buffered.peek()) {
                (None, None) => return None,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), Some((prefix, _))) => {
                    let committed = self.committed.last_prefix().expect("a tuple was read");
                    committed.cmp(prefix.as_slice())
                }
            };
            if order == Ordering::Less {
                return self.next_committed.take().map(Ok);
            }
            if order == Ordering::Equal {
                // The buffer's write of this key replaces the snapshot's.
                self.next_committed = None;
            }
            let (_, write) = self.buffered.next().expect("peeked");
            if let Version::Live(rest) = &write.version {
                return Some(Ok((write.key.clone(), rest.clone())));
            }
        }
    }
}
