// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Versions: how every state of every tuple is kept (MVCC).
//!
//! Nothing stored is ever changed in place. A write adds a *version* of a
//! tuple, stamped with the commit it belongs to, and a delete adds one
//! that says the tuple is gone, a *tombstone*. So a tuple's history is all
//! there, and a reader picks the state it should see:
//!
//! ```text
//!   key                       value                   meaning
//!   s │ "S1" │ !9             00                      deleted at 9
//!   s │ "S1" │ !7             01 "Smith" 30 London    updated at 7
//!   s │ "S1" │ !3             01 "Smith" 20 London    inserted at 3
//! ```
//!
//! A key is the relvar's id, the tuple's key attributes, then the commit
//! timestamp with every bit flipped, `!ts` ([`key`]). The flip makes the
//! newest version of a tuple sort *first*. A transaction reads as of the
//! commit it started after, its `read_ts`, and sees each tuple's newest
//! version at or before it. That is one seek: to the tuple's key with
//! `!read_ts`, the first version from there is the one, and if it is a
//! tombstone the tuple is absent:
//!
//! ```text
//!   read_ts 2   no version of S1 at or before 2        no tuple
//!   read_ts 8   finds !7                               status 30
//!   read_ts 10  finds !9, a tombstone                  no tuple
//! ```
//!
//! A transaction that began at 8 keeps seeing status 30 after the delete
//! commits at 9: that is snapshot isolation. Versions are written only
//! at commit, so nothing stored is ever uncommitted, and a reader needs
//! no commit log to decide what is visible, as Postgres's `xmin` and
//! `xmax` do. When old versions can be dropped is not decided yet
//! (ARCHITECTURE.md).
//!
//! A value is a tag, then the attributes outside the key ([`value`]).

pub mod key;
pub mod value;

pub use key::{KeyError, MAX_KEY_LEN, decode_version_key, key_prefix, relvar_prefix, version_key};
pub use value::{Version, decode_version, encode_version};

/// The id of a relvar: the first 8 bytes of every key of its tuples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelvarId(pub u64);

/// The timestamp of a commit. Commits are numbered 1, 2, 3, ... in the
/// order they happen, and a version is stamped with the one that wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommitTs(pub u64);
