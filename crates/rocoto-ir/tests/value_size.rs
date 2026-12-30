// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Regression tests for value size (`rocoto_ir::values::value`).
//!
//! Tuples, relations and headings share their parts through `Arc`s, so
//! a value can need far more work to hash or compare than the memory it
//! takes. Here are three ways to build one, each in a few small steps:
//!
//! - a relation whose two tuples both hold the previous relation, which
//!   doubles in size at each step;
//! - a tuple whose two attributes are both the previous tuple, whose
//!   *type* doubles too;
//! - many tuples sharing one long string, which hashing reads every time.
//!
//! These check that each is refused at its limit, so a hostile script
//! can't get there, and that values within the limits compare and hash
//! alike whether their parts are shared or built separately.

use std::hash::{BuildHasher, RandomState};

use rocoto_ir::types::{HeadingError, MAX_TYPE_SIZE};
use rocoto_ir::values::{
    IntValue, MAX_VALUE_SIZE, Relation, RelationError, ScalarValue, Tuple, TupleError, Value,
};

fn int(n: i64) -> Value {
    IntValue::I64(n).into()
}

/// `relation [{ n: 0, r }, { n: 1, r }]`, sharing `r`.
fn double(r: &Relation) -> Result<Relation, String> {
    let t = |n| Tuple::from_pairs([("n".into(), int(n)), ("r".into(), r.clone().into())]);
    let (a, b) = (
        t(0).map_err(|e| e.to_string())?,
        t(1).map_err(|e| e.to_string())?,
    );
    Relation::new(a.heading().clone(), [a, b]).map_err(|e| e.to_string())
}

#[test]
fn doubling_a_relation_stops_at_the_value_limit() {
    let mut r = Relation::dee();
    let mut levels = 0;
    let err = loop {
        match double(&r) {
            Ok(next) => {
                assert!(next.size() > 2 * r.size());
                r = next;
                levels += 1;
            }
            Err(e) => break e,
        }
    };
    // Its type grows by one level a step, so the value limit, not the
    // type limits, is what stops it.
    assert!(r.size() <= MAX_VALUE_SIZE);
    assert!((20..24).contains(&levels), "{levels}");
    assert!(err.ends_with("larger than the 16777216 allowed"), "{err}");
    // A tuple holding the largest relation twice is too large as well.
    let pairs = [("a".into(), r.clone().into()), ("b".into(), r.into())];
    let err = Tuple::from_pairs(pairs).unwrap_err();
    assert!(matches!(err, TupleError::TooLarge(_)), "{err:?}");
    assert!(err.to_string().starts_with("a value of size "));
}

#[test]
fn doubling_a_tuple_stops_at_the_type_limit() {
    let mut t = int(0);
    let err = loop {
        match Tuple::from_pairs([("a".into(), t.clone()), ("b".into(), t.clone())]) {
            Ok(next) => t = next.into(),
            Err(e) => break e,
        }
    };
    assert!(t.size() <= MAX_VALUE_SIZE);
    let TupleError::Heading(HeadingError::TooLarge { size }) = err else {
        panic!("{err:?}")
    };
    assert!(size > MAX_TYPE_SIZE);
}

#[test]
fn shared_and_separately_built_values_agree() {
    let state = RandomState::new();
    let mut shared = Relation::dee();
    for _ in 0..8 {
        shared = double(&shared).unwrap();
    }
    // The same value, with no part shared: every relation built afresh.
    fn unshared(levels: u32) -> Relation {
        if levels == 0 {
            return Relation::dee();
        }
        let t = |n| {
            let pairs = [
                ("n".into(), int(n)),
                ("r".into(), unshared(levels - 1).into()),
            ];
            Tuple::from_pairs(pairs).unwrap()
        };
        let (a, b) = (t(0), t(1));
        Relation::new(a.heading().clone(), [a, b]).unwrap()
    }
    let separate = unshared(8);
    assert_eq!(shared, separate);
    assert_eq!(state.hash_one(&shared), state.hash_one(&separate));
    assert_eq!(shared.size(), separate.size());
}

#[test]
fn a_shared_string_counts_every_time_it_appears() {
    // One 1 MiB string, in every tuple: 16,385 units each time.
    let text = Value::from(ScalarValue::Str("x".repeat(1 << 20).into()));
    let tuple = |i| Tuple::from_pairs([("i".into(), int(i)), ("t".into(), text.clone())]);
    let mut r = Relation::empty(tuple(0).unwrap().heading().clone());
    let mut i = 0;
    let err = loop {
        match r.insert(tuple(i).unwrap()) {
            Ok(added) => assert!(added),
            Err(e) => break e,
        }
        i += 1;
    };
    // About 2^24 / 16,386 tuples fit: about 1,000, not millions.
    assert_eq!(i, 1023);
    assert!(r.size() <= MAX_VALUE_SIZE);
    assert!(matches!(err, RelationError::TooLarge(_)), "{err:?}");
}
