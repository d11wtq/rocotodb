// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! An engine in memory: a `BTreeMap` behind a lock.
//!
//! It is the plainest possible [`Engine`], for tests: the transaction
//! layer can be tested on it quickly, and fjall is tested against it. A
//! scan copies out its entries when it is made, which is slow for large
//! maps but simple, and nothing kept here survives the process, so it is
//! "durable" only trivially.

use std::collections::BTreeMap;
use std::sync::{PoisonError, RwLock};
use std::vec;

use super::{Engine, EngineError, WriteBatch, scan_bounds};

/// An engine that keeps everything in memory, and loses it on drop.
#[derive(Debug, Default)]
pub struct Memory {
    map: RwLock<BTreeMap<Vec<u8>, Vec<u8>>>,
}

impl Memory {
    /// An empty engine.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Engine for Memory {
    /// No limit but memory.
    const MAX_KEY_LEN: usize = usize::MAX;
    /// No limit but memory.
    const MAX_VALUE_LEN: usize = usize::MAX;

    type Bytes = Vec<u8>;
    type Scan = vec::IntoIter<Result<(Vec<u8>, Vec<u8>), EngineError>>;

    fn scan(&self, from: &[u8], prefix: &[u8]) -> Self::Scan {
        // A poisoned lock only means a panic elsewhere, while the lock was
        // held: a write's extend can't stop partway, so the map is whole.
        let map = self.map.read().unwrap_or_else(PoisonError::into_inner);
        let entries: Vec<_> = match scan_bounds(from, prefix) {
            Some(bounds) => map
                .range(bounds)
                .map(|(k, v)| Ok((k.clone(), v.clone())))
                .collect(),
            None => Vec::new(),
        };
        entries.into_iter()
    }

    fn write(&self, batch: WriteBatch) -> Result<(), EngineError> {
        batch.check(Self::MAX_KEY_LEN, Self::MAX_VALUE_LEN)?;
        let mut map = self.map.write().unwrap_or_else(PoisonError::into_inner);
        map.extend(batch.puts);
        Ok(())
    }
}
