// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Property tests for tuple and relation values (§3.3, §5).
//!
//! A relation is a set of tuples, and a tuple a set of named values, so
//! neither may depend on the order anything was given in, and a relation
//! holds each tuple once. These check that for any tuples proptest picks,
//! and that `==`, the order and hashing agree for values that nest:
//! relations of tuples with relation-valued attributes.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::hash::{BuildHasher, RandomState};

use proptest::prelude::*;
use rocoto_ir::Name;
use rocoto_ir::types::{Heading, IntType, Type};
use rocoto_ir::values::{IntValue, Relation, Tuple, Value};

/// A tuple `{ a: i64, b: i64 }`, from a small range so repeats are common.
fn tuple() -> impl Strategy<Value = Tuple> {
    (0i64..3, 0i64..3).prop_map(|(a, b)| {
        Tuple::from_pairs([
            ("a".into(), IntValue::I64(a).into()),
            ("b".into(), IntValue::I64(b).into()),
        ])
        .unwrap()
    })
}

fn heading() -> Heading {
    Heading::new([
        ("a".into(), IntType::I64.into()),
        ("b".into(), IntType::I64.into()),
    ])
    .unwrap()
}

/// A value that nests: a relation of tuples, each with a relation inside.
fn nested_value() -> impl Strategy<Value = Value> {
    let inner = proptest::collection::vec(tuple(), 0..3)
        .prop_map(|ts| Relation::new(heading(), ts).unwrap());
    let outer_heading = Heading::new([
        ("k".into(), IntType::I64.into()),
        ("r".into(), Type::Relation(heading())),
    ])
    .unwrap();
    let row = (0i64..2, inner).prop_map(|(k, r)| {
        Tuple::from_pairs([
            ("k".into(), IntValue::I64(k).into()),
            ("r".into(), r.into()),
        ])
        .unwrap()
    });
    proptest::collection::vec(row, 0..3)
        .prop_map(move |ts| Value::from(Relation::new(outer_heading.clone(), ts).unwrap()))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1_000))]

    #[test]
    fn a_relation_holds_each_tuple_once_whatever_the_order(
        (tuples, shuffled) in proptest::collection::vec(tuple(), 0..8)
            .prop_flat_map(|ts| (Just(ts.clone()), Just(ts).prop_shuffle())),
    ) {
        let a = Relation::new(heading(), tuples.clone()).unwrap();
        let b = Relation::new(heading(), shuffled).unwrap();
        prop_assert_eq!(&a, &b);
        let distinct: BTreeSet<_> = tuples.iter().cloned().collect();
        prop_assert_eq!(a.len(), distinct.len());
        for t in &tuples {
            prop_assert!(a.contains(t));
        }
        let back: Vec<_> = a.iter().collect();
        prop_assert!(back.is_sorted());
        prop_assert_eq!(back, distinct.into_iter().collect::<Vec<_>>());
    }

    #[test]
    fn a_tuple_does_not_depend_on_the_order_of_its_attributes(
        (pairs, shuffled) in proptest::collection::vec(0i64..3, 0..5)
            .prop_map(|ns| {
                ns.into_iter()
                    .enumerate()
                    .map(|(i, n)| (Name::new(format!("x{i}")), Value::from(IntValue::I64(n))))
                    .collect::<Vec<_>>()
            })
            .prop_flat_map(|ps| (Just(ps.clone()), Just(ps).prop_shuffle())),
    ) {
        let a = Tuple::from_pairs(pairs.clone()).unwrap();
        prop_assert_eq!(&a, &Tuple::from_pairs(shuffled).unwrap());
        for (name, value) in &pairs {
            prop_assert_eq!(a.get(name.as_str()), Some(value));
        }
        prop_assert_eq!(Tuple::new(a.heading().clone(), a.row().clone()), Ok(a.clone()));
    }

    #[test]
    fn nested_values_compare_equal_and_hash_alike(
        a in nested_value(),
        b in nested_value(),
    ) {
        let state = RandomState::new();
        prop_assert_eq!(a == b, a.cmp(&b) == Ordering::Equal);
        prop_assert_eq!(b.cmp(&a), a.cmp(&b).reverse());
        prop_assert_eq!(a.ty(), b.ty());
        if a == b {
            prop_assert_eq!(state.hash_one(&a), state.hash_one(&b));
        }
    }
}
