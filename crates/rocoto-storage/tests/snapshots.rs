// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Tests for snapshot reads (`rocoto_storage::snapshot`).
//!
//! The property test writes a random history of commits, each inserting,
//! updating and deleting tuples in two neighbouring relvars, then reads
//! one of them at every timestamp, with `scan` and with `get`, and checks
//! both against a model that replays the history up to that timestamp.
//! The unit tests check that what no write could make is an error, and
//! that a scan stops at its first one.

use std::collections::BTreeMap;

use proptest::prelude::*;
use rocoto_ir::Name;
use rocoto_ir::types::{Heading, IntType, ScalarType};
use rocoto_ir::values::{IntValue, Relation, ScalarValue, Tuple, Value};
use rocoto_storage::encoding::DecodeError;
use rocoto_storage::engine::{Engine, Fjall, Memory, WriteBatch};
use rocoto_storage::snapshot::{Layout, ReadError, get, scan};
use rocoto_storage::version::{
    CommitTs, RelvarId, Version, encode_version, key_prefix, relvar_prefix, version_key,
};

fn int_tuple(name: &str, n: i64) -> Tuple {
    Tuple::from_pairs([(Name::new(name), Value::from(IntValue::I64(n)))]).unwrap()
}

fn layout(relvar: u64) -> Layout {
    let int = |name: &str| Heading::new([(Name::new(name), IntType::I64.into())]).unwrap();
    Layout {
        relvar: RelvarId(relvar),
        key: int("k"),
        rest: int("v"),
    }
}

/// One write: to relvar 1 or 2, of key `k`, setting `v` or deleting.
type Write = (u64, i64, Option<i64>);

/// Commits 1, 2, 3, ..., each a few writes.
fn history() -> impl Strategy<Value = Vec<Vec<Write>>> {
    let write = (1u64..=2, 0i64..5, proptest::option::of(0i64..100));
    proptest::collection::vec(proptest::collection::vec(write, 1..4), 0..8)
}

/// Writes each commit of `history` as one batch, at timestamps 1, 2, ...
fn store(history: &[Vec<Write>]) -> Memory {
    let engine = Memory::new();
    for (i, commit) in history.iter().enumerate() {
        let ts = CommitTs(i as u64 + 1);
        let mut batch = WriteBatch::new();
        for &(relvar, k, v) in commit {
            let key = version_key(RelvarId(relvar), &int_tuple("k", k), ts, usize::MAX).unwrap();
            let version = v.map_or(Version::Deleted, |v| Version::Live(int_tuple("v", v)));
            batch.put(key, encode_version(&version));
        }
        engine.write(batch).unwrap();
    }
    engine
}

/// Relvar 1 as of `read_ts`, by replaying the history.
fn model(history: &[Vec<Write>], read_ts: u64) -> BTreeMap<i64, i64> {
    let mut state = BTreeMap::new();
    for commit in history.iter().take(read_ts as usize) {
        for &(relvar, k, v) in commit {
            if relvar == 1 {
                match v {
                    Some(v) => state.insert(k, v),
                    None => state.remove(&k),
                };
            }
        }
    }
    state
}

proptest! {
    #[test]
    fn reads_see_the_history_up_to_their_timestamp(history in history()) {
        let engine = store(&history);
        let layout = layout(1);
        for read_ts in 0..=history.len() as u64 + 1 {
            let want = model(&history, read_ts);
            let scanned: Vec<_> = scan(&engine, &layout, CommitTs(read_ts))
                .collect::<Result<_, _>>()
                .unwrap();
            let expected: Vec<_> =
                want.iter().map(|(&k, &v)| (int_tuple("k", k), int_tuple("v", v))).collect();
            prop_assert_eq!(scanned, expected, "scan at {}", read_ts);
            for k in 0..5 {
                let got = get(&engine, &layout, &int_tuple("k", k), CommitTs(read_ts)).unwrap();
                prop_assert_eq!(got, want.get(&k).map(|&v| int_tuple("v", v)), "get {} at {}", k, read_ts);
            }
        }
    }
}

/// An engine holding `entries` as they are, whatever they are.
fn raw(entries: &[(Vec<u8>, Vec<u8>)]) -> Memory {
    let engine = Memory::new();
    let mut batch = WriteBatch::new();
    for (k, v) in entries {
        batch.put(k.clone(), v.clone());
    }
    engine.write(batch).unwrap();
    engine
}

fn live(v: i64) -> Vec<u8> {
    encode_version(&Version::Live(int_tuple("v", v)))
}

fn corrupt(r: Result<impl std::fmt::Debug, ReadError>) -> DecodeError {
    match r {
        Err(ReadError::Corrupt(e)) => e,
        other => panic!("expected corruption, got {other:?}"),
    }
}

#[test]
fn a_scan_ends_at_its_first_corrupt_entry() {
    // Too short to hold a timestamp, and sorted before a good entry.
    let mut short = relvar_prefix(RelvarId(1)).to_vec();
    short.push(0x01);
    let good = version_key(RelvarId(1), &int_tuple("k", 1), CommitTs(1), usize::MAX).unwrap();
    let engine = raw(&[(short, live(0)), (good, live(1))]);
    let layout = layout(1);
    let mut tuples = scan(&engine, &layout, CommitTs(1));
    assert_eq!(corrupt(tuples.next().unwrap()), DecodeError::UnexpectedEnd);
    assert!(tuples.next().is_none());
}

#[test]
fn a_scan_refuses_a_key_with_bytes_after_its_attributes() {
    let mut key = key_prefix(RelvarId(1), &int_tuple("k", 1)).unwrap();
    key.push(0);
    key.extend_from_slice(&(!1u64).to_be_bytes());
    let engine = raw(&[(key, live(1))]);
    let found = scan(&engine, &layout(1), CommitTs(1)).next().unwrap();
    assert_eq!(corrupt(found), DecodeError::TrailingBytes { count: 1 });
}

#[test]
fn a_scan_refuses_a_tombstone_whose_key_is_corrupt() {
    // Sorts before, and would hide nothing from, the live version under
    // the true key, which must not be yielded as current.
    let mut bad = key_prefix(RelvarId(1), &int_tuple("k", 1)).unwrap();
    bad.push(0);
    bad.extend_from_slice(&(!2u64).to_be_bytes());
    let good = version_key(RelvarId(1), &int_tuple("k", 1), CommitTs(1), usize::MAX).unwrap();
    let engine = raw(&[(bad, encode_version(&Version::Deleted)), (good, live(1))]);
    let layout = layout(1);
    let mut tuples = scan(&engine, &layout, CommitTs(2));
    assert_eq!(
        corrupt(tuples.next().unwrap()),
        DecodeError::TrailingBytes { count: 1 }
    );
    assert!(tuples.next().is_none());
}

#[test]
fn a_get_refuses_a_key_of_another_heading() {
    // u64 2^63 and i64 0 are stored as the same bytes.
    let engine = raw(&[(
        version_key(RelvarId(1), &int_tuple("k", 0), CommitTs(1), usize::MAX).unwrap(),
        live(1),
    )]);
    let key = Tuple::from_pairs([(Name::new("k"), Value::from(IntValue::U64(1 << 63)))]).unwrap();
    let found = get(&engine, &layout(1), &key, CommitTs(1));
    assert!(
        matches!(found, Err(ReadError::WrongKey { .. })),
        "{found:?}"
    );
}

#[test]
fn a_scan_refuses_a_value_no_write_made() {
    let key = version_key(RelvarId(1), &int_tuple("k", 1), CommitTs(1), usize::MAX).unwrap();
    let engine = raw(&[(key, vec![7])]);
    let found = scan(&engine, &layout(1), CommitTs(1)).next().unwrap();
    assert!(matches!(corrupt(found), DecodeError::Invalid { .. }));
}

#[test]
fn a_get_refuses_a_version_whose_timestamp_is_the_wrong_length() {
    let prefix = key_prefix(RelvarId(1), &int_tuple("k", 1)).unwrap();
    let latest = CommitTs(u64::MAX);
    for (suffix, want) in [
        (vec![0xFF; 3], DecodeError::UnexpectedEnd),
        (vec![0; 9], DecodeError::TrailingBytes { count: 1 }),
    ] {
        let engine = raw(&[([&prefix[..], &suffix].concat(), live(1))]);
        let found = get(&engine, &layout(1), &int_tuple("k", 1), latest);
        assert_eq!(corrupt(found), want);
    }
}

#[test]
fn a_get_of_a_key_too_long_to_store_finds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Fjall::open(dir.path()).unwrap();
    let text = |s: String| Value::from(ScalarValue::Str(s.into()));
    let key = Tuple::from_pairs([(Name::new("k"), text("x".repeat(Fjall::MAX_KEY_LEN)))]).unwrap();
    let layout = Layout {
        relvar: RelvarId(1),
        key: key.heading().clone(),
        rest: Heading::new([(Name::new("v"), ScalarType::Bool.into())]).unwrap(),
    };
    assert_eq!(get(&engine, &layout, &key, CommitTs(1)).unwrap(), None);
}

#[test]
fn a_get_of_a_key_no_key_can_hold_is_an_error() {
    let key = Tuple::from_pairs([(Name::new("r"), Relation::dum().into())]).unwrap();
    let layout = Layout {
        key: key.heading().clone(),
        ..layout(1)
    };
    let found = get(&Memory::new(), &layout, &key, CommitTs(1));
    assert!(matches!(found, Err(ReadError::Key(_))), "{found:?}");
}
