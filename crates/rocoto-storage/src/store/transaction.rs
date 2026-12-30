// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! A transaction: a snapshot to read, and a buffer of writes over it.
//!
//! Writes go to the buffer, keyed by the bytes of the tuple's key, so a
//! second write of a key replaces the first, and a read of a key
//! written looks no further:
//!
//! ```text
//!   buffer                       get(S1)  ─▶ buffer: the update
//!     s │ "S1"   live {status 40}  get(S2)  ─▶ buffer: deleted, no tuple
//!     s │ "S2"   deleted           get(S3)  ─▶ not written: the snapshot
//! ```
//!
//! A write is checked when it is made, so a commit can't fail on what
//! was written: each tuple must match its relvar's headings, and its key
//! and value must fit in the engine. Whether a tuple is there to update
//! or delete is the layer above's to decide; a delete of a tuple that
//! isn't there writes a tombstone that hides nothing.

use std::collections::BTreeMap;
use std::fmt;

use rocoto_ir::types::Heading;
use rocoto_ir::values::Tuple;

use super::Store;
use super::meta::STORE_RELVAR;
use crate::engine::Engine;
use crate::snapshot::{Layout, ReadError, get::seek, prefix_of};
use crate::version::{CommitTs, KeyError, Version, encode_version, key_prefix};

/// A transaction on a [`Store`].
pub struct Transaction<'s, E: Engine> {
    pub(super) store: &'s Store<E>,
    pub(super) read_ts: CommitTs,
    /// Each written tuple's version, by its key's prefix.
    pub(super) writes: BTreeMap<Vec<u8>, Write>,
}

/// One buffered write.
pub(super) struct Write {
    /// What was written.
    version: Version,
    /// `version`, encoded as it will be stored.
    pub(super) value: Vec<u8>,
}

impl<'s, E: Engine> Transaction<'s, E> {
    pub(super) fn new(store: &'s Store<E>, read_ts: CommitTs) -> Self {
        Transaction {
            store,
            read_ts,
            writes: BTreeMap::new(),
        }
    }

    /// The commit this transaction reads as of.
    pub fn read_ts(&self) -> CommitTs {
        self.read_ts
    }

    /// The rest of the tuple with this key, as this transaction sees it:
    /// its own write if it made one, else the snapshot's.
    pub fn get(&self, layout: &Layout, key: &Tuple) -> Result<Option<Tuple>, ReadError> {
        let prefix = prefix_of(layout, key)?;
        match self.writes.get(&prefix) {
            Some(write) => match &write.version {
                Version::Deleted => Ok(None),
                Version::Live(rest) => Ok(Some(rest.clone())),
            },
            None => seek(&self.store.engine, layout, &prefix, self.read_ts),
        }
    }

    /// Writes the tuple with this key and rest, replacing any there is.
    pub fn put(&mut self, layout: &Layout, key: &Tuple, rest: Tuple) -> Result<(), WriteError> {
        if rest.heading() != &layout.rest {
            return Err(WriteError::WrongHeading {
                want: layout.rest.clone(),
                got: rest.heading().clone(),
            });
        }
        self.write(layout, key, Version::Live(rest))
    }

    /// Deletes the tuple with this key.
    pub fn delete(&mut self, layout: &Layout, key: &Tuple) -> Result<(), WriteError> {
        self.write(layout, key, Version::Deleted)
    }

    fn write(&mut self, layout: &Layout, key: &Tuple, version: Version) -> Result<(), WriteError> {
        if layout.relvar == STORE_RELVAR {
            return Err(WriteError::Reserved);
        }
        if key.heading() != &layout.key {
            return Err(WriteError::WrongHeading {
                want: layout.key.clone(),
                got: key.heading().clone(),
            });
        }
        let prefix = key_prefix(layout.relvar, key).map_err(WriteError::Key)?;
        let len = prefix.len() + 8;
        if len > E::MAX_KEY_LEN {
            let max = E::MAX_KEY_LEN;
            return Err(WriteError::Key(KeyError::TooLong { len, max }));
        }
        let value = encode_version(&version);
        if value.len() > E::MAX_VALUE_LEN {
            let (len, max) = (value.len(), E::MAX_VALUE_LEN);
            return Err(WriteError::ValueTooLong { len, max });
        }
        self.writes.insert(prefix, Write { version, value });
        Ok(())
    }
}

/// A write was refused. Nothing was written.
#[derive(Debug)]
pub enum WriteError {
    /// The key or the rest has another heading than the relvar's.
    WrongHeading {
        /// The relvar's.
        want: Heading,
        /// The tuple's.
        got: Heading,
    },
    /// The key can't be stored.
    Key(KeyError),
    /// The rest is too long for the engine to store.
    ValueTooLong {
        /// Its length in bytes, encoded.
        len: usize,
        /// The longest the engine can store.
        max: usize,
    },
    /// The relvar is the store's own.
    Reserved,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::WrongHeading { want, got } => {
                write!(f, "a tuple of {got} is not of the relvar's {want}")
            }
            WriteError::Key(e) => e.fmt(f),
            WriteError::ValueTooLong { len, max } => write!(
                f,
                "a tuple of {len} bytes is longer than the {max} that can be stored"
            ),
            WriteError::Reserved => f.write_str("relvar 0 is the store's own"),
        }
    }
}

impl std::error::Error for WriteError {}

#[cfg(test)]
mod tests {
    use rocoto_ir::Name;
    use rocoto_ir::types::IntType;

    use super::*;

    #[test]
    fn errors_say_what_went_wrong() {
        let int = |name: &str| Heading::new([(Name::new(name), IntType::I64.into())]).unwrap();
        let cases = [
            (
                WriteError::WrongHeading {
                    want: int("v"),
                    got: int("w"),
                },
                "a tuple of { w: i64 } is not of the relvar's { v: i64 }",
            ),
            (
                WriteError::Key(KeyError::TooLong { len: 9, max: 8 }),
                "a key of 9 bytes is longer than the 8 that can be stored",
            ),
            (
                WriteError::ValueTooLong { len: 9, max: 8 },
                "a tuple of 9 bytes is longer than the 8 that can be stored",
            ),
            (WriteError::Reserved, "relvar 0 is the store's own"),
        ];
        for (e, want) in cases {
            assert_eq!(e.to_string(), want);
        }
    }
}
