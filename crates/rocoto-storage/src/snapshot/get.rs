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

use super::{Layout, ReadError};
use crate::encoding::DecodeError;
use crate::engine::Engine;
use crate::version::{CommitTs, Version, decode_version, key_prefix, version_key};

/// The rest of the tuple with this key, as of `read_ts`, if there is one.
pub fn get<E: Engine>(
    engine: &E,
    layout: &Layout,
    key: &Tuple,
    read_ts: CommitTs,
) -> Result<Option<Tuple>, ReadError> {
    if key.heading() != &layout.key {
        return Err(ReadError::WrongKey {
            want: layout.key.clone(),
            got: key.heading().clone(),
        });
    }
    let prefix = key_prefix(layout.relvar, key).map_err(ReadError::Key)?;
    // The key encoded, so the only way left to fail is too long a key,
    // which can't be stored, so never was.
    let Ok(seek) = version_key(layout.relvar, key, read_ts, E::MAX_KEY_LEN) else {
        return Ok(None);
    };
    let Some(entry) = engine.scan(&seek, &prefix).next() else {
        return Ok(None);
    };
    let (k, v) = entry.map_err(ReadError::Engine)?;
    // Keys of one type are prefix-free, so what follows the prefix can
    // only be a timestamp, of eight bytes.
    let want = prefix.len() + 8;
    match k.as_ref().len() {
        len if len < want => return Err(ReadError::Corrupt(DecodeError::UnexpectedEnd)),
        len if len > want => {
            let count = len - want;
            return Err(ReadError::Corrupt(DecodeError::TrailingBytes { count }));
        }
        _ => {}
    }
    match decode_version(v.as_ref(), &layout.rest).map_err(ReadError::Corrupt)? {
        Version::Deleted => Ok(None),
        Version::Live(rest) => Ok(Some(rest)),
    }
}
