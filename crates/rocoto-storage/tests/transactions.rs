// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Transactions: interleaved at random against a model of snapshot
//! isolation, and each way a store, a write or a commit can be refused.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::vec;

use proptest::prelude::*;
use rocoto_ir::Name;
use rocoto_ir::types::{Heading, IntType, ScalarType};
use rocoto_ir::values::{IntValue, Relation, ScalarValue, Tuple, Value};
use rocoto_storage::encoding::DecodeError;
use rocoto_storage::engine::{Engine, EngineError, Fjall, Memory, WriteBatch};
use rocoto_storage::snapshot::{Layout, ReadError, scan};
use rocoto_storage::store::{CommitError, OpenError, Store, Transaction, WriteError};
use rocoto_storage::version::{CommitTs, KeyError, RelvarId, key_prefix};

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

/// One step of a schedule, by transaction 0, 1 or 2, which begins at its
/// first step and ends when it commits. Writes go to relvar 1 or 2, so
/// a scan of one must leave out the other's.
#[derive(Clone, Debug)]
enum Op {
    Put(u64, i64, i64),
    Delete(u64, i64),
    Get(u64, i64),
    Scan(u64),
    Commit,
}

fn schedule() -> impl Strategy<Value = Vec<(usize, Op)>> {
    // Negative keys too, whose bytes sort as the numbers do only because
    // the sign bit is flipped.
    let (relvar, key) = (1..=2u64, -2..3i64);
    let op = prop_oneof![
        (relvar.clone(), key.clone(), 0..100i64).prop_map(|(r, k, v)| Op::Put(r, k, v)),
        (relvar.clone(), key.clone()).prop_map(|(r, k)| Op::Delete(r, k)),
        (relvar.clone(), key).prop_map(|(r, k)| Op::Get(r, k)),
        relvar.prop_map(Op::Scan),
        Just(Op::Commit),
    ];
    prop::collection::vec((0..3usize, op), 0..48)
}

/// A tuple of the model: its relvar and key.
type Key = (u64, i64);

/// Snapshot isolation, simply: every commit's whole state, and for each
/// key the last commit that wrote it.
#[derive(Default)]
struct Model {
    states: Vec<BTreeMap<Key, i64>>,
    written_at: BTreeMap<Key, u64>,
}

/// A transaction of the model: what it read as of, and what it wrote.
struct ModelTx {
    read_ts: u64,
    writes: BTreeMap<Key, Option<i64>>,
}

impl Model {
    /// Relvar `relvar` as `tx` sees it.
    fn view(&self, tx: &ModelTx, relvar: u64) -> Vec<(Tuple, Tuple)> {
        let mut view = self.states[tx.read_ts as usize].clone();
        for (k, v) in &tx.writes {
            match v {
                Some(v) => view.insert(*k, *v),
                None => view.remove(k),
            };
        }
        tuples(&view, relvar)
    }

    fn commit(&mut self, tx: ModelTx) -> Result<Option<u64>, ()> {
        if tx.writes.is_empty() {
            return Ok(None);
        }
        if tx
            .writes
            .keys()
            .any(|k| self.written_at.get(k) > Some(&tx.read_ts))
        {
            return Err(());
        }
        let ts = self.states.len() as u64;
        let mut state = self.states.last().unwrap().clone();
        for (k, v) in tx.writes {
            self.written_at.insert(k, ts);
            match v {
                Some(v) => state.insert(k, v),
                None => state.remove(&k),
            };
        }
        self.states.push(state);
        Ok(Some(ts))
    }
}

/// The tuples of `relvar` in `state`, in key order.
fn tuples(state: &BTreeMap<Key, i64>, relvar: u64) -> Vec<(Tuple, Tuple)> {
    state
        .range((relvar, i64::MIN)..=(relvar, i64::MAX))
        .map(|((_, k), v)| (int_tuple("k", *k), int_tuple("v", *v)))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn transactions_are_snapshot_isolated(schedule in schedule()) {
        let store = Store::open(Memory::new()).unwrap();
        let layouts = [layout(1), layout(2)];
        let layout = |r: u64| &layouts[r as usize - 1];
        let mut model = Model { states: vec![BTreeMap::new()], ..Model::default() };
        let mut txs: Vec<Option<(Transaction<'_, Memory>, ModelTx)>> = vec![None, None, None];
        for (i, op) in schedule {
            let (tx, mtx) = txs[i].get_or_insert_with(|| {
                let read_ts = model.states.len() as u64 - 1;
                (store.begin(), ModelTx { read_ts, writes: BTreeMap::new() })
            });
            prop_assert_eq!(tx.read_ts().0, mtx.read_ts);
            match op {
                Op::Put(r, k, v) => {
                    tx.put(layout(r), &int_tuple("k", k), int_tuple("v", v)).unwrap();
                    mtx.writes.insert((r, k), Some(v));
                }
                Op::Delete(r, k) => {
                    tx.delete(layout(r), &int_tuple("k", k)).unwrap();
                    mtx.writes.insert((r, k), None);
                }
                Op::Get(r, k) => {
                    let got = tx.get(layout(r), &int_tuple("k", k)).unwrap();
                    let want = model.view(mtx, r).into_iter().find(|(key, _)| *key == int_tuple("k", k));
                    prop_assert_eq!(got, want.map(|(_, rest)| rest));
                }
                Op::Scan(r) => {
                    let got: Vec<_> = tx.scan(layout(r)).collect::<Result<_, _>>().unwrap();
                    prop_assert_eq!(got, model.view(mtx, r));
                }
                Op::Commit => {
                    let (tx, mtx) = txs[i].take().unwrap();
                    let got = match tx.commit() {
                        Ok(ts) => Ok(ts.map(|ts| ts.0)),
                        Err(CommitError::Conflict) => Err(()),
                        Err(e) => panic!("{e}"),
                    };
                    prop_assert_eq!(got, model.commit(mtx));
                }
            }
        }
        prop_assert_eq!(store.last_committed().0 as usize, model.states.len() - 1);
        for (ts, state) in model.states.iter().enumerate() {
            for r in 1..=2 {
                let got: Vec<_> = scan(store.engine(), layout(r), CommitTs(ts as u64))
                    .collect::<Result<_, _>>()
                    .unwrap();
                prop_assert_eq!(got, tuples(state, r));
            }
        }
    }
}

#[test]
fn a_store_reopens_where_it_left_off() {
    let dir = tempfile::tempdir().unwrap();
    let layout = layout(1);
    {
        let store = Store::open(Fjall::open(dir.path()).unwrap()).unwrap();
        assert_eq!(store.last_committed(), CommitTs(0));
        for v in 1..=3 {
            let mut tx = store.begin();
            tx.put(&layout, &int_tuple("k", 1), int_tuple("v", v))
                .unwrap();
            assert_eq!(tx.commit().unwrap(), Some(CommitTs(v as u64)));
        }
    }
    let store = Store::open(Fjall::open(dir.path()).unwrap()).unwrap();
    assert_eq!(store.last_committed(), CommitTs(3));
    let tx = store.begin();
    assert_eq!(
        tx.get(&layout, &int_tuple("k", 1)).unwrap(),
        Some(int_tuple("v", 3))
    );
}

#[test]
fn a_transaction_that_wrote_nothing_commits_nothing() {
    let store = Store::open(Memory::new()).unwrap();
    assert_eq!(store.begin().commit().unwrap(), None);
    assert_eq!(store.last_committed(), CommitTs(0));
}

/// An engine holding `entries` as they are, whatever they are.
fn raw(entries: &[(&[u8], &[u8])]) -> Memory {
    let engine = Memory::new();
    let mut batch = WriteBatch::new();
    for (k, v) in entries {
        batch.put(k.to_vec(), v.to_vec());
    }
    engine.write(batch).unwrap();
    engine
}

const FORMAT: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 0, 1];
const LAST: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 0, 2];

fn open_error(engine: Memory) -> OpenError {
    Store::open(engine)
        .err()
        .expect("the store should be refused")
}

#[test]
fn a_store_is_refused_unless_its_own_entries_are_whole() {
    assert!(matches!(
        open_error(raw(&[(b"x", b"")])),
        OpenError::NotAStore
    ));
    let v1 = &1u32.to_be_bytes()[..];
    assert!(matches!(
        open_error(raw(&[(FORMAT, &2u32.to_be_bytes())])),
        OpenError::UnknownFormat { found: 2 }
    ));
    let corrupt = |entries: &[(&[u8], &[u8])]| match open_error(raw(entries)) {
        OpenError::Corrupt(what) => what,
        other => panic!("expected corruption, got {other:?}"),
    };
    assert_eq!(
        corrupt(&[(FORMAT, &[0, 1])]),
        "the format version is not four bytes"
    );
    assert_eq!(corrupt(&[(FORMAT, v1)]), "the last commit is missing");
    assert_eq!(
        corrupt(&[(FORMAT, v1), (LAST, &[1])]),
        "the last commit is not eight bytes"
    );
}

#[test]
fn a_write_must_fit_its_relvar() {
    let store = Store::open(Memory::new()).unwrap();
    let mut tx = store.begin();
    let (k, v) = (int_tuple("k", 1), int_tuple("v", 1));
    let wrong = |r| matches!(r, Err(WriteError::WrongHeading { .. }));
    assert!(wrong(tx.put(&layout(1), &int_tuple("j", 1), v.clone())));
    assert!(wrong(tx.put(&layout(1), &k, int_tuple("w", 1))));
    assert!(wrong(tx.delete(&layout(1), &int_tuple("j", 1))));
    assert!(matches!(
        tx.put(&layout(0), &k, v),
        Err(WriteError::Reserved)
    ));
    let r = Tuple::from_pairs([(Name::new("r"), Relation::dum().into())]).unwrap();
    let rel_key = Layout {
        key: r.heading().clone(),
        ..layout(1)
    };
    assert!(matches!(tx.delete(&rel_key, &r), Err(WriteError::Key(_))));
    assert_eq!(tx.commit().unwrap(), None);
}

/// A [`Memory`] with small limits, that can be made to fail or panic.
#[derive(Default)]
struct Flaky {
    inner: Memory,
    fail_scans: AtomicBool,
    /// Fails only scans of every key, as opening an empty store does.
    fail_full_scans: AtomicBool,
    fail_writes: AtomicBool,
    panic_writes: AtomicBool,
}

fn failed() -> EngineError {
    EngineError::Failed("the disk is on fire".into())
}

impl Engine for Flaky {
    const MAX_KEY_LEN: usize = 32;
    const MAX_VALUE_LEN: usize = 32;
    type Bytes = Vec<u8>;
    type Scan = vec::IntoIter<Result<(Vec<u8>, Vec<u8>), EngineError>>;

    fn scan(&self, from: &[u8], prefix: &[u8]) -> Self::Scan {
        let full = prefix.is_empty() && self.fail_full_scans.load(Ordering::SeqCst);
        if full || self.fail_scans.load(Ordering::SeqCst) {
            return vec![Err(failed())].into_iter();
        }
        self.inner.scan(from, prefix)
    }

    fn write(&self, batch: WriteBatch) -> Result<(), EngineError> {
        assert!(
            !self.panic_writes.load(Ordering::SeqCst),
            "the engine panicked"
        );
        if self.fail_writes.load(Ordering::SeqCst) {
            return Err(failed());
        }
        self.inner.write(batch)
    }
}

fn str_tuple(name: &str, s: &str) -> Tuple {
    Tuple::from_pairs([(Name::new(name), Value::from(ScalarValue::Str(s.into())))]).unwrap()
}

#[test]
fn a_write_must_fit_the_engine() {
    let store = Store::open(Flaky::default()).unwrap();
    let str_heading =
        |name: &str| Heading::new([(Name::new(name), ScalarType::Str.into())]).unwrap();
    let layout = Layout {
        relvar: RelvarId(1),
        key: str_heading("k"),
        rest: str_heading("v"),
    };
    let mut tx = store.begin();
    // 8 + 14 + 2 + 8: the longest key there can be.
    let key = str_tuple("k", &"x".repeat(14));
    tx.put(&layout, &key, str_tuple("v", &"y".repeat(29)))
        .unwrap();
    let long_key = str_tuple("k", &"x".repeat(15));
    assert!(matches!(
        tx.delete(&layout, &long_key),
        Err(WriteError::Key(KeyError::TooLong { len: 33, max: 32 }))
    ));
    assert!(matches!(
        tx.put(&layout, &key, str_tuple("v", &"y".repeat(30))),
        Err(WriteError::ValueTooLong { len: 33, max: 32 })
    ));
    assert_eq!(tx.commit().unwrap(), Some(CommitTs(1)));
}

#[test]
fn a_second_writer_of_a_key_conflicts() {
    let store = Store::open(Memory::new()).unwrap();
    let layout = layout(1);
    let (mut a, mut b) = (store.begin(), store.begin());
    a.put(&layout, &int_tuple("k", 1), int_tuple("v", 1))
        .unwrap();
    b.delete(&layout, &int_tuple("k", 1)).unwrap();
    assert_eq!(a.commit().unwrap(), Some(CommitTs(1)));
    assert!(matches!(b.commit(), Err(CommitError::Conflict)));
}

#[test]
fn a_commit_the_engine_fails_stops_all_commits() {
    let store = Store::open(Flaky::default()).unwrap();
    let layout = layout(1);
    let write = |v| {
        let mut tx = store.begin();
        tx.put(&layout, &int_tuple("k", 1), int_tuple("v", v))
            .unwrap();
        tx.commit()
    };
    store.engine().fail_writes.store(true, Ordering::SeqCst);
    assert!(matches!(
        write(1),
        Err(CommitError::Engine(EngineError::Failed(_)))
    ));
    store.engine().fail_writes.store(false, Ordering::SeqCst);
    assert!(matches!(write(2), Err(CommitError::Stopped)));
    assert_eq!(store.last_committed(), CommitTs(0));
}

#[test]
fn a_commit_that_panics_stops_all_commits() {
    let store = Store::open(Flaky::default()).unwrap();
    let layout = layout(1);
    let write = |v| {
        let mut tx = store.begin();
        tx.put(&layout, &int_tuple("k", 1), int_tuple("v", v))
            .unwrap();
        tx.commit()
    };
    store.engine().panic_writes.store(true, Ordering::SeqCst);
    assert!(catch_unwind(AssertUnwindSafe(|| write(1))).is_err());
    store.engine().panic_writes.store(false, Ordering::SeqCst);
    assert!(matches!(write(2), Err(CommitError::Stopped)));
}

#[test]
fn engine_failures_are_reported() {
    let engine = Flaky::default();
    engine.fail_scans.store(true, Ordering::SeqCst);
    assert!(matches!(Store::open(engine), Err(OpenError::Engine(_))));

    let engine = Flaky::default();
    engine.fail_full_scans.store(true, Ordering::SeqCst);
    assert!(matches!(Store::open(engine), Err(OpenError::Engine(_))));

    let engine = Flaky::default();
    engine.fail_writes.store(true, Ordering::SeqCst);
    assert!(matches!(Store::open(engine), Err(OpenError::Engine(_))));

    let store = Store::open(Flaky::default()).unwrap();
    let mut tx = store.begin();
    tx.put(&layout(1), &int_tuple("k", 1), int_tuple("v", 1))
        .unwrap();
    store.engine().fail_scans.store(true, Ordering::SeqCst);
    assert!(matches!(tx.commit(), Err(CommitError::Engine(_))));
}

#[test]
fn a_commit_refuses_a_corrupt_version_of_what_it_wrote() {
    let mut bad = key_prefix(RelvarId(1), &int_tuple("k", 1)).unwrap();
    bad.push(0);
    let v1 = &1u32.to_be_bytes()[..];
    let store = Store::open(raw(&[(FORMAT, v1), (LAST, &[0; 8]), (&bad, &[])])).unwrap();
    let mut tx = store.begin();
    tx.put(&layout(1), &int_tuple("k", 1), int_tuple("v", 1))
        .unwrap();
    assert!(matches!(
        tx.commit(),
        Err(CommitError::Corrupt(DecodeError::UnexpectedEnd))
    ));
}

#[test]
fn a_commit_after_the_last_timestamp_is_refused() {
    let v1 = &1u32.to_be_bytes()[..];
    let store = Store::open(raw(&[(FORMAT, v1), (LAST, &u64::MAX.to_be_bytes())])).unwrap();
    let mut tx = store.begin();
    tx.put(&layout(1), &int_tuple("k", 1), int_tuple("v", 1))
        .unwrap();
    assert!(matches!(tx.commit(), Err(CommitError::OutOfTimestamps)));
}

#[test]
fn a_transaction_can_buffer_only_so_much() {
    // Each write is a 17-byte key and a 10-byte value: 27 bytes.
    let store = Store::open(Memory::new()).unwrap().with_write_limit(54);
    let layout = layout(1);
    let mut tx = store.begin();
    let put = |tx: &mut Transaction<'_, Memory>, k, v| {
        tx.put(&layout, &int_tuple("k", k), int_tuple("v", v))
    };
    put(&mut tx, 1, 1).unwrap();
    put(&mut tx, 2, 2).unwrap();
    // Writing a key again replaces what it buffered, so costs nothing more.
    put(&mut tx, 2, 3).unwrap();
    assert!(matches!(
        put(&mut tx, 3, 3),
        Err(WriteError::TooMuchWritten { limit: 54 })
    ));
    // A delete replaces the update with something smaller, an 18-byte
    // write, but still leaves too little room for another 27.
    tx.delete(&layout, &int_tuple("k", 2)).unwrap();
    put(&mut tx, 3, 3).unwrap_err();
    // What was refused was never buffered.
    assert_eq!(
        tx.get(&layout, &int_tuple("k", 1)).unwrap(),
        Some(int_tuple("v", 1))
    );
    assert_eq!(tx.get(&layout, &int_tuple("k", 3)).unwrap(), None);
    assert_eq!(tx.commit().unwrap(), Some(CommitTs(1)));
}

#[test]
fn a_scan_of_the_last_relvar_sees_its_own_writes() {
    let store = Store::open(Memory::new()).unwrap();
    let layout = layout(u64::MAX);
    let mut tx = store.begin();
    tx.put(&layout, &int_tuple("k", 1), int_tuple("v", 1))
        .unwrap();
    let got: Vec<_> = tx.scan(&layout).collect::<Result<_, _>>().unwrap();
    assert_eq!(got, [(int_tuple("k", 1), int_tuple("v", 1))]);
}

#[test]
fn a_transaction_scan_ends_at_the_snapshots_first_error() {
    // A key too short to hold a timestamp, then the transaction's own
    // write, which sorts after it.
    let bad = [0, 0, 0, 0, 0, 0, 0, 1, 0];
    let v1 = &1u32.to_be_bytes()[..];
    let store = Store::open(raw(&[(FORMAT, v1), (LAST, &[0; 8]), (&bad, &[])])).unwrap();
    let layout = layout(1);
    let mut tx = store.begin();
    tx.put(&layout, &int_tuple("k", 2), int_tuple("v", 2))
        .unwrap();
    let mut tuples = tx.scan(&layout);
    assert!(matches!(tuples.next(), Some(Err(ReadError::Corrupt(_)))));
    assert!(tuples.next().is_none());
}
