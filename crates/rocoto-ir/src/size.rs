// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! What text costs in a size: the one rule that names, strings and bytes
//! share.
//!
//! Types and values record a *size*: the work a walk over them does, such
//! as hashing, comparing or printing, counting each shared part every
//! time it appears ([`crate::types::heading`], [`crate::values::value`]).
//! Most parts cost the same whatever they hold: an `i64`, a `uuid`, a
//! `decimal`. Text is the exception, since a walk reads every byte of it,
//! so it is charged by length:
//!
//! ```text
//!   bytes     0..63   64..127   128..191   ...   1 MiB
//!   size        1        2          3              16,385
//! ```
//!
//! Names, `str` values and `bytes` values all go through [`text_size`],
//! so no kind of text is ever charged as a single part.

/// How many bytes of text count as one unit of size.
pub const BYTES_PER_SIZE_UNIT: u64 = 64;

/// The size of `len` bytes of text: 1, plus 1 for every complete
/// [`BYTES_PER_SIZE_UNIT`] bytes.
///
/// ```
/// use rocoto_ir::size::text_size;
///
/// assert_eq!(text_size(0), 1);
/// assert_eq!(text_size(63), 1);
/// assert_eq!(text_size(64), 2);
/// ```
pub fn text_size(len: usize) -> u64 {
    1 + len as u64 / BYTES_PER_SIZE_UNIT
}
