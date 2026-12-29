// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Regression tests for value size (`rocoto_ir::values::value`).
//!
//! A tuple whose two attributes are both the previous tuple doubles in
//! size at each step while its memory grows by one tuple, because the two
//! attributes share one `Arc`. Thirty steps would make a value that takes
//! billions of steps to hash or compare. These check that building stops
//! at `MAX_VALUE_SIZE`, so a hostile script can't get there, and that the
//! values that are allowed compare and hash alike whether their parts are
//! shared or built separately.

use std::hash::{BuildHasher, RandomState};

use rocoto_ir::values::{
    IntValue, MAX_VALUE_SIZE, Relation, RelationError, Tuple, TupleError, Value, ValueTooLarge,
};

/// `{ a: t, b: t }`, sharing `t`.
fn double(t: Value) -> Result<Value, TupleError> {
    Tuple::from_pairs([("a".into(), t.clone()), ("b".into(), t)]).map(Value::from)
}

/// `levels` doublings of the leaf `n`. Its size is `2^(levels + 1) - 1`.
fn tower(levels: u32, n: i64) -> Result<Value, TupleError> {
    let mut v = Value::from(IntValue::I64(n));
    for _ in 0..levels {
        v = double(v)?;
    }
    Ok(v)
}

#[test]
fn doubling_stops_at_the_limit() {
    // 2^24 - 1 fits; the next doubling, 2^25 - 1, does not.
    let largest = tower(23, 0).unwrap();
    assert_eq!(largest.size(), MAX_VALUE_SIZE - 1);
    let err = double(largest).unwrap_err();
    assert_eq!(
        err,
        TupleError::TooLarge(ValueTooLarge {
            size: 2 * MAX_VALUE_SIZE - 1
        })
    );
    assert!(
        err.to_string()
            .starts_with("a value made of 33554431 parts")
    );
}

#[test]
fn shared_and_separately_built_values_agree() {
    let state = RandomState::new();
    let shared = tower(12, 7).unwrap();
    // The same value, with no part shared: every node built afresh.
    fn unshared(levels: u32) -> Value {
        if levels == 0 {
            return IntValue::I64(7).into();
        }
        let pairs = [
            ("a".into(), unshared(levels - 1)),
            ("b".into(), unshared(levels - 1)),
        ];
        Tuple::from_pairs(pairs).unwrap().into()
    }
    let separate = unshared(12);
    assert_eq!(shared, separate);
    assert_eq!(state.hash_one(&shared), state.hash_one(&separate));
    assert!(tower(12, 8).unwrap() > separate);
}

#[test]
fn a_relation_stops_growing_at_the_limit() {
    // Tuples of 2^23 - 1 parts: two fit, with the relation's own 1, and a
    // third does not.
    let big = |n| match tower(22, n).unwrap() {
        Value::Tuple(t) => t,
        _ => unreachable!(),
    };
    let mut r = Relation::empty(big(0).heading().clone());
    assert_eq!(r.insert(big(0)), Ok(true));
    assert_eq!(r.insert(big(1)), Ok(true));
    assert_eq!(r.size(), MAX_VALUE_SIZE - 1);
    let err = r.insert(big(2)).unwrap_err();
    assert_eq!(
        err,
        RelationError::TooLarge(ValueTooLarge {
            size: MAX_VALUE_SIZE - 1 + (MAX_VALUE_SIZE / 2 - 1)
        })
    );
    assert_eq!(r.len(), 2);
    assert!(
        err.to_string()
            .ends_with("larger than the 16777216 allowed")
    );
}
