// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Savepoints: random nestings of savepoints, rollbacks and releases
//! against a model that copies the buffer at each savepoint.

use std::collections::BTreeMap;

use proptest::prelude::*;
use rocoto_ir::Name;
use rocoto_ir::types::{Heading, IntType};
use rocoto_ir::values::{IntValue, Tuple, Value};
use rocoto_storage::engine::Memory;
use rocoto_storage::snapshot::{Layout, scan};
use rocoto_storage::store::{SAVEPOINT_SIZE, SavepointEnded, Store, WriteError};
use rocoto_storage::version::{RelvarId, Version, encode_version, key_prefix};

fn int_tuple(name: &str, n: i64) -> Tuple {
    Tuple::from_pairs([(Name::new(name), Value::from(IntValue::I64(n)))]).unwrap()
}

fn layout() -> Layout {
    let int = |name: &str| Heading::new([(Name::new(name), IntType::I64.into())]).unwrap();
    Layout {
        relvar: RelvarId(1),
        key: int("k"),
        rest: int("v"),
    }
}

#[derive(Clone, Debug)]
enum Op {
    Put(i64, i64),
    Delete(i64),
    Savepoint,
    /// Of the n-th savepoint ever begun, modulo how many there are.
    Rollback(usize),
    Release(usize),
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    let op = prop_oneof![
        3 => (0..4i64, 0..100i64).prop_map(|(k, v)| Op::Put(k, v)),
        1 => (0..4i64).prop_map(Op::Delete),
        2 => Just(Op::Savepoint),
        1 => any::<usize>().prop_map(Op::Rollback),
        1 => any::<usize>().prop_map(Op::Release),
    ];
    prop::collection::vec(op, 0..40)
}

/// What a transaction has written: a value, or a delete, by key.
type Writes = BTreeMap<i64, Option<i64>>;

/// The size the write limit counts for `writes`.
fn size(writes: &Writes) -> usize {
    writes
        .iter()
        .map(|(k, v)| {
            let key = key_prefix(RelvarId(1), &int_tuple("k", *k)).unwrap();
            let version = match v {
                Some(v) => Version::Live(int_tuple("v", *v)),
                None => Version::Deleted,
            };
            key.len() + encode_version(&version).len()
        })
        .sum()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn a_rollback_restores_the_buffer_as_its_savepoint_began(
        committed in prop::collection::btree_map(0..4i64, 0..100i64, 0..4),
        ops in ops(),
    ) {
        let store = Store::open(Memory::new()).unwrap();
        let layout = layout();
        let mut tx = store.begin();
        for (k, v) in &committed {
            tx.put(&layout, &int_tuple("k", *k), int_tuple("v", *v)).unwrap();
        }
        tx.commit().unwrap();

        let mut tx = store.begin();
        let mut writes = Writes::new();
        // Every savepoint begun, and the model's open ones: each one's
        // index in `tokens`, and a copy of the writes as it began.
        let mut tokens = Vec::new();
        let mut open: Vec<(usize, Writes)> = Vec::new();
        for op in ops {
            match op {
                Op::Put(k, v) => {
                    tx.put(&layout, &int_tuple("k", k), int_tuple("v", v)).unwrap();
                    writes.insert(k, Some(v));
                }
                Op::Delete(k) => {
                    tx.delete(&layout, &int_tuple("k", k)).unwrap();
                    writes.insert(k, None);
                }
                Op::Savepoint => {
                    open.push((tokens.len(), writes.clone()));
                    tokens.push(tx.savepoint().unwrap());
                }
                Op::Rollback(n) | Op::Release(n) if tokens.is_empty() => {
                    let _ = n;
                }
                Op::Rollback(n) => {
                    let n = n % tokens.len();
                    let at = open.iter().position(|(i, _)| *i == n);
                    match at {
                        Some(at) => {
                            prop_assert_eq!(tx.rollback_to(tokens[n]), Ok(()));
                            writes = open[at].1.clone();
                            open.truncate(at);
                        }
                        None => prop_assert_eq!(tx.rollback_to(tokens[n]), Err(SavepointEnded)),
                    }
                }
                Op::Release(n) => {
                    let n = n % tokens.len();
                    let at = open.iter().position(|(i, _)| *i == n);
                    match at {
                        Some(at) => {
                            prop_assert_eq!(tx.release(tokens[n]), Ok(()));
                            open.truncate(at);
                        }
                        None => prop_assert_eq!(tx.release(tokens[n]), Err(SavepointEnded)),
                    }
                }
            }
            let mut view = committed.clone();
            for (k, v) in &writes {
                match v {
                    Some(v) => view.insert(*k, *v),
                    None => view.remove(k),
                };
            }
            let want: Vec<_> = view
                .iter()
                .map(|(k, v)| (int_tuple("k", *k), int_tuple("v", *v)))
                .collect();
            let got: Vec<_> = tx.scan(&layout).collect::<Result<_, _>>().unwrap();
            prop_assert_eq!(&got, &want);
            for k in 0..4 {
                let want = view.get(&k).map(|v| int_tuple("v", *v));
                prop_assert_eq!(tx.get(&layout, &int_tuple("k", k)).unwrap(), want);
            }
            // With none open, only the writes themselves are held.
            if open.is_empty() {
                prop_assert_eq!(tx.buffered(), size(&writes));
            } else {
                prop_assert!(tx.buffered() >= size(&writes));
            }
        }
        let ts = tx.commit().unwrap();
        prop_assert_eq!(ts.is_some(), !writes.is_empty());
        if let Some(ts) = ts {
            let got: Vec<_> = scan(store.engine(), &layout, ts).collect::<Result<_, _>>().unwrap();
            let mut view = committed.clone();
            for (k, v) in &writes {
                match v {
                    Some(v) => view.insert(*k, *v),
                    None => view.remove(k),
                };
            }
            let want: Vec<_> = view
                .iter()
                .map(|(k, v)| (int_tuple("k", *k), int_tuple("v", *v)))
                .collect();
            prop_assert_eq!(got, want);
        }
    }
}

#[test]
fn what_a_savepoint_keeps_to_undo_to_counts_toward_the_limit() {
    // Each write of a key here is 25 bytes, as encoded, and the
    // savepoint's mark is the rest of the limit.
    let limit = 50 + SAVEPOINT_SIZE;
    let store = Store::open(Memory::new()).unwrap().with_write_limit(limit);
    let layout = layout();
    let mut tx = store.begin();
    let put = |tx: &mut rocoto_storage::store::Transaction<'_, Memory>, v| {
        tx.put(&layout, &int_tuple("k", 1), int_tuple("v", v))
    };
    put(&mut tx, 1).unwrap();
    let sp = tx.savepoint().unwrap();
    // The first write is kept to undo to, so the second costs 25 more.
    put(&mut tx, 2).unwrap();
    assert!(matches!(
        put(&mut tx, 3),
        Err(WriteError::TooMuchWritten { limit: l }) if l == limit
    ));
    // Released, with none left open, what was kept is freed.
    tx.release(sp).unwrap();
    assert_eq!(tx.buffered(), 25);
    put(&mut tx, 3).unwrap();
}

#[test]
fn a_savepoint_of_another_transaction_is_refused() {
    let store = Store::open(Memory::new()).unwrap();
    let layout = layout();
    // Each transaction's first savepoint: were ids counted per
    // transaction, these would be the same token.
    let mut a = store.begin();
    let foreign = a.savepoint().unwrap();
    let mut b = store.begin();
    let own = b.savepoint().unwrap();
    b.put(&layout, &int_tuple("k", 1), int_tuple("v", 1))
        .unwrap();
    assert_eq!(b.rollback_to(foreign), Err(SavepointEnded));
    assert_eq!(b.release(foreign), Err(SavepointEnded));
    // B's write and savepoint are untouched.
    assert_eq!(
        b.get(&layout, &int_tuple("k", 1)).unwrap(),
        Some(int_tuple("v", 1))
    );
    b.rollback_to(own).unwrap();
    assert_eq!(b.get(&layout, &int_tuple("k", 1)).unwrap(), None);
}

#[test]
fn an_open_savepoint_counts_toward_the_limit() {
    let refused = |r| matches!(r, Err(WriteError::TooMuchWritten { .. }));
    // With no room, not even an empty savepoint can begin.
    let store = Store::open(Memory::new()).unwrap().with_write_limit(0);
    let mut tx = store.begin();
    assert!(refused(tx.savepoint()));
    assert_eq!(tx.buffered(), 0);

    let store = Store::open(Memory::new())
        .unwrap()
        .with_write_limit(2 * SAVEPOINT_SIZE);
    let mut tx = store.begin();
    let outer = tx.savepoint().unwrap();
    let inner = tx.savepoint().unwrap();
    assert!(refused(tx.savepoint()));
    // Ending a savepoint frees its mark: an inner release as well as
    // the last.
    tx.release(inner).unwrap();
    assert_eq!(tx.buffered(), SAVEPOINT_SIZE);
    let inner = tx.savepoint().unwrap();
    tx.rollback_to(outer).unwrap();
    assert_eq!(tx.buffered(), 0);
    assert_eq!(tx.release(inner), Err(SavepointEnded));
    tx.savepoint().unwrap();
    tx.savepoint().unwrap();
}
