// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! One tuple by its key, as of a commit: one seek.
//!
//! ```text
//!   seek to  s │ "S1" │ !read_ts
//!   first entry from there, if it still starts  s │ "S1"
//!     none         ─▶ no version at or before read_ts: no tuple
//!     tombstone    ─▶ no tuple
//!     live         ─▶ the tuple
//! ```

use rocoto_ir::values::Tuple;

use super::{Layout, ReadError, prefix_of, version_ts};
use crate::engine::Engine;
use crate::version::{CommitTs, Version, decode_version};

/// The rest of the tuple with this key, as of `read_ts`, if there is one.
pub fn get<E: Engine>(
    engine: &E,
    layout: &Layout,
    key: &Tuple,
    read_ts: CommitTs,
) -> Result<Option<Tuple>, ReadError> {
    let prefix = prefix_of(layout, key)?;
    seek(engine, layout, &prefix, read_ts)
}

/// [`get`], given the key's prefix, from [`prefix_of`].
pub(crate) fn seek<E: Engine>(
    engine: &E,
    layout: &Layout,
    prefix: &[u8],
    read_ts: CommitTs,
) -> Result<Option<Tuple>, ReadError> {
    // A key too long to store never was.
    let want = prefix.len() + 8;
    if want > E::MAX_KEY_LEN {
        return Ok(None);
    }
    let mut from = prefix.to_vec();
    from.extend_from_slice(&(!read_ts.0).to_be_bytes());
    let Some(entry) = engine.scan(&from, prefix).next() else {
        return Ok(None);
    };
    let (k, v) = entry.map_err(ReadError::Engine)?;
    version_ts(k.as_ref(), prefix).map_err(ReadError::Corrupt)?;
    match decode_version(v.as_ref(), &layout.rest).map_err(ReadError::Corrupt)? {
        Version::Deleted => Ok(None),
        Version::Live(rest) => Ok(Some(rest)),
    }
}
