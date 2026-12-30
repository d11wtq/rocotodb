// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Savepoints: nested transactions, inside a transaction's buffer.
//!
//! A nested `begin` (§11) is a savepoint. Rolling back to it undoes
//! every write since, and ends it and every savepoint begun inside it.
//! Releasing it, which is what committing a nested transaction does,
//! keeps its writes as part of the enclosing transaction. Nothing here
//! touches the engine: only the outermost commit does.
//!
//! While any savepoint is open, each write records what it replaced in
//! the buffer, in an undo log. A savepoint is a mark in that log, and
//! rolling back to it replays the log backwards to the mark:
//!
//! ```text
//!   put S1 {10}          buffer S1 {10}                undo: (none)
//!   savepoint a          mark a = 0
//!   put S1 {20}          buffer S1 {20}                undo: S1 was {10}
//!   savepoint b          mark b = 1
//!   delete S2            buffer S1 {20}, S2 deleted    undo: S1 was {10}, S2 was nothing
//!   release b            b ends; its writes stay, and so does the log, for a
//!   rollback a           undo back to 0: S2 removed, S1 {10} again; a ends
//! ```
//!
//! Releasing keeps the log, because an enclosing savepoint may still be
//! rolled back past those writes. Once no savepoint is open, the log is
//! dropped. Labels, such as `'import`, are the language's: here each
//! savepoint is a [`Savepoint`] token, and one that has ended, because
//! it or an enclosing one was rolled back or released, is refused. So
//! is a token from another transaction: ids come from one counter for
//! the whole process, so no two savepoints ever share one.
//!
//! An open savepoint is memory the transaction holds, so its mark counts
//! toward the write limit too, and a savepoint that would take the
//! transaction past it is refused: else a loop of savepoints, with no
//! writes, could grow a transaction without bound.
//!
//! The alternative, copying the buffer at each savepoint, costs a copy
//! of every write per savepoint, where the log costs one entry per
//! write made while a savepoint is open.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use super::Transaction;
use super::transaction::{Mark, WriteError};
use crate::engine::Engine;

/// An open savepoint of a transaction, from [`Transaction::savepoint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Savepoint(u64);

/// The next savepoint's id. Shared by every transaction, so a token
/// matches no savepoint but its own. A u64 counted up once per
/// savepoint does not run out.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// What an open savepoint costs toward the write limit: its mark.
pub const SAVEPOINT_SIZE: usize = std::mem::size_of::<Mark>();

impl<E: Engine> Transaction<'_, E> {
    /// Begins a savepoint, nested inside any that are open. Refused if
    /// its mark would take the transaction past the write limit.
    pub fn savepoint(&mut self) -> Result<Savepoint, WriteError> {
        let buffered = self.buffered + SAVEPOINT_SIZE;
        if buffered > self.store.write_limit {
            let limit = self.store.write_limit;
            return Err(WriteError::TooMuchWritten { limit });
        }
        self.buffered = buffered;
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        self.savepoints.push(Mark {
            id,
            undo_len: self.undo.len(),
        });
        Ok(Savepoint(id))
    }

    /// Ends the savepoints from `at` on, freeing their marks.
    fn end_from(&mut self, at: usize) {
        self.buffered -= (self.savepoints.len() - at) * SAVEPOINT_SIZE;
        self.savepoints.truncate(at);
    }

    /// Undoes every write since `savepoint` began, and ends it and every
    /// savepoint begun after it.
    pub fn rollback_to(&mut self, savepoint: Savepoint) -> Result<(), SavepointEnded> {
        let at = self.position(savepoint)?;
        let undo_len = self.savepoints[at].undo_len;
        self.end_from(at);
        for (prefix, replaced) in self.undo.drain(undo_len..).rev() {
            let undone = match replaced {
                Some(write) => self.writes.insert(prefix, write),
                None => self.writes.remove(&prefix),
            };
            // The replaced write was still counted; the undone one goes.
            self.buffered -= undone.expect("an undo entry follows a write").size;
        }
        Ok(())
    }

    /// Ends `savepoint` and every savepoint begun after it, keeping their
    /// writes.
    pub fn release(&mut self, savepoint: Savepoint) -> Result<(), SavepointEnded> {
        let at = self.position(savepoint)?;
        self.end_from(at);
        if self.savepoints.is_empty() {
            for (_, replaced) in self.undo.drain(..) {
                self.buffered -= replaced.map_or(0, |w| w.size);
            }
        }
        Ok(())
    }

    /// Where `savepoint` is among the open ones.
    fn position(&self, savepoint: Savepoint) -> Result<usize, SavepointEnded> {
        self.savepoints
            .iter()
            .position(|mark| mark.id == savepoint.0)
            .ok_or(SavepointEnded)
    }
}

/// The savepoint has already ended.
#[derive(Debug, PartialEq, Eq)]
pub struct SavepointEnded;

impl fmt::Display for SavepointEnded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the savepoint has already ended")
    }
}

impl std::error::Error for SavepointEnded {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_error_says_what_went_wrong() {
        assert_eq!(
            SavepointEnded.to_string(),
            "the savepoint has already ended"
        );
    }
}
