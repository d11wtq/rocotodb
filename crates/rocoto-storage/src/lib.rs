// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Where rocotodb keeps its data: relvars, versions and the catalog.
//!
//! Storage sits on fjall, an ordered key-value store: it keeps byte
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
//! and values of every version of every tuple are [`version`]. fjall
//! itself, and transactions, come next; ARCHITECTURE.md describes the
//! plan.

pub mod encoding;
pub mod version;
