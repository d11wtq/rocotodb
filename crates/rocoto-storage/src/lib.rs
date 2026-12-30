// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Where rocotodb keeps its data: relvars, versions and the catalog.
//!
//! Storage sits on an ordered key-value store, fjall: it keeps byte
//! strings sorted, and can scan any range of them in order. Everything
//! rocotodb stores becomes such a key and value:
//!
//! ```text
//!   key   = relvar id │ the tuple's key attributes, encoded │ !commit_ts
//!   value = deleted, or the other attributes, encoded
//! ```
//!
//! Because the store sorts by bytes, the encoding of a key decides what
//! a scan can do. If byte order is value order, `where sno >= "S3"` is a
//! range scan, not a full one. That encoding is [`encoding`]. The keys
//! and values of every version of every tuple are [`version`]. The store
//! itself is behind the [`engine::Engine`] trait, so that fjall could be
//! replaced; only [`engine`] names it. Reading a relvar as of a commit
//! is [`snapshot`], and transactions over it, with their commits, are
//! [`store`].

pub mod encoding;
pub mod engine;
pub mod snapshot;
pub mod store;
pub mod version;
