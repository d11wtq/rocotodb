// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Conformance tests for engines (`rocoto_storage::engine`).
//!
//! Every engine must behave as a sorted map of byte strings. These write
//! random batches to an engine and to a `BTreeMap`, then check that random
//! scans of both agree. The same checks run on `Memory` and on `Fjall`, so
//! a new engine is tested by adding one line. Keys are drawn from a few
//! byte values, `00`, `01`, `7F` and `FF`, so that keys sharing prefixes,
//! and prefixes ending in `FF`, come up often.
//!
//! fjall is also checked for what only an engine on disk can do: keep
//! its data across a reopen, and refuse a key longer than it can store.

use std::collections::BTreeMap;

use proptest::prelude::*;
use rocoto_storage::engine::{Engine, EngineError, Fjall, Memory, WriteBatch};

type Key = Vec<u8>;

fn key() -> impl Strategy<Value = Key> {
    proptest::collection::vec(
        prop_oneof![Just(0x00), Just(0x01), Just(0x7F), Just(0xFF)],
        1..4,
    )
}

/// Batches of puts, each a few keys with values numbering them.
fn batches() -> impl Strategy<Value = Vec<Vec<Key>>> {
    proptest::collection::vec(proptest::collection::vec(key(), 0..6), 0..4)
}

/// Scans, each a `from` and a `prefix`, the prefix possibly empty.
fn scans() -> impl Strategy<Value = Vec<(Key, Key)>> {
    let prefix = prop_oneof![1 => Just(vec![]), 3 => key()];
    proptest::collection::vec((key(), prefix), 1..6)
}

/// Writes `batches` to `engine`, then checks each scan against a model.
fn agrees_with_a_sorted_map<E: Engine>(
    engine: &E,
    batches: &[Vec<Key>],
    scans: &[(Key, Key)],
) -> Result<(), TestCaseError> {
    let mut model = BTreeMap::new();
    let mut n = 0u32;
    for keys in batches {
        let mut batch = WriteBatch::new();
        for k in keys {
            n += 1;
            batch.put(k.clone(), n.to_be_bytes().to_vec());
            model.insert(k.clone(), n.to_be_bytes().to_vec());
        }
        engine.write(batch).unwrap();
    }
    for (from, prefix) in scans {
        let got: Vec<(Key, Key)> = engine
            .scan(from, prefix)
            .map(|e| e.map(|(k, v)| (k.as_ref().to_vec(), v.as_ref().to_vec())))
            .collect::<Result<_, _>>()
            .unwrap();
        let want: Vec<(Key, Key)> = model
            .iter()
            .filter(|(k, _)| k >= &from && k.starts_with(prefix))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        prop_assert_eq!(got, want, "scan from {:?} within {:?}", from, prefix);
    }
    Ok(())
}

fn open_fjall() -> (tempfile::TempDir, Fjall) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Fjall::open(dir.path()).unwrap();
    (dir, engine)
}

proptest! {
    #[test]
    fn memory_is_a_sorted_map(batches in batches(), scans in scans()) {
        agrees_with_a_sorted_map(&Memory::new(), &batches, &scans)?;
    }
}

proptest! {
    // Each case opens a database on disk, and syncs every batch.
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn fjall_is_a_sorted_map(batches in batches(), scans in scans()) {
        let (_dir, engine) = open_fjall();
        agrees_with_a_sorted_map(&engine, &batches, &scans)?;
    }
}

#[test]
fn fjall_keeps_what_it_wrote_after_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let mut batch = WriteBatch::new();
    batch.put(b"k1".to_vec(), b"v1".to_vec());
    batch.put(b"k2".to_vec(), b"v2".to_vec());
    Fjall::open(dir.path()).unwrap().write(batch).unwrap();

    let engine = Fjall::open(dir.path()).unwrap();
    let got: Vec<_> = engine
        .scan(b"", b"k")
        .map(|e| e.unwrap())
        .map(|(k, v)| (k.as_ref().to_vec(), v.as_ref().to_vec()))
        .collect();
    assert_eq!(
        got,
        [
            (b"k1".to_vec(), b"v1".to_vec()),
            (b"k2".to_vec(), b"v2".to_vec())
        ]
    );
}

#[test]
fn fjall_stores_the_longest_key_and_refuses_a_batch_with_a_longer_one() {
    let (_dir, engine) = open_fjall();
    let longest = vec![b'x'; Fjall::MAX_KEY_LEN];
    let mut fits = WriteBatch::new();
    fits.put(longest.clone(), b"v".to_vec());
    engine.write(fits).unwrap();
    let got: Vec<_> = engine
        .scan(&longest, &longest)
        .map(|e| e.map(|(k, v)| (k.as_ref().to_vec(), v.as_ref().to_vec())))
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(got, [(longest, b"v".to_vec())]);

    let mut too_long = WriteBatch::new();
    too_long.put(b"a".to_vec(), b"v".to_vec());
    too_long.put(vec![b'y'; Fjall::MAX_KEY_LEN + 1], b"v".to_vec());
    let err = engine.write(too_long).unwrap_err();
    assert!(
        matches!(
            err,
            EngineError::KeyTooLong {
                len: 65_536,
                max: 65_535
            }
        ),
        "{err}"
    );
    // Nothing in the batch was written, not even the short key.
    assert_eq!(engine.scan(b"a", b"a").count(), 0);
}

/// Writes a good key and an empty one in one batch.
fn refuses_an_empty_key<E: Engine>(engine: &E) {
    let mut batch = WriteBatch::new();
    batch.put(b"a".to_vec(), b"v".to_vec());
    batch.put(vec![], b"v".to_vec());
    assert!(matches!(engine.write(batch), Err(EngineError::EmptyKey)));
    assert_eq!(engine.scan(b"", b"").count(), 0);
}

#[test]
fn neither_engine_takes_an_empty_key() {
    refuses_an_empty_key(&Memory::new());
    refuses_an_empty_key(&open_fjall().1);
}

#[test]
fn memory_has_no_key_limit_but_memory() {
    let mut batch = WriteBatch::new();
    batch.put(vec![b'x'; Fjall::MAX_KEY_LEN + 1], vec![]);
    Memory::new().write(batch).unwrap();
}

#[test]
fn fjall_reports_its_own_failures_as_engine_errors() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let Err(err) = Fjall::open(file.path()) else {
        panic!("opened a database in a file");
    };
    assert!(matches!(err, EngineError::Failed(_)), "{err}");
    assert!(
        err.to_string().starts_with("the storage engine failed: "),
        "{err}"
    );
}
