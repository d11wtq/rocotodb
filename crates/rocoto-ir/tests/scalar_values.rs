// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Property tests for scalar values (§3.1, §4).
//!
//! Relations are sets, and sets are built on `==`, `Ord` and `Hash`. If
//! those disagree, a relation can hold a duplicate, or lose a tuple, and
//! nothing would say so. These tests check that they agree for any
//! values proptest picks, and that the order is the one the spec means:
//! the numbers' order for numbers, and code points for text.

use std::cmp::Ordering;
use std::hash::{BuildHasher, Hash, RandomState};

use proptest::prelude::*;
use rocoto_ir::types::{DecimalType, IntType, TimePrecision};
use rocoto_ir::values::{
    DateValue, DecimalValue, DurationValue, FloatValue, I256, IntValue, ScalarValue, TimeValue,
    TimestampValue, Uuid,
};

/// Any integer type.
fn int_type() -> impl Strategy<Value = IntType> {
    proptest::sample::select(IntType::ALL.to_vec())
}

/// Any float but NaN, in either width, with zeros, infinities and
/// subnormals likely.
fn float_value() -> impl Strategy<Value = FloatValue> {
    use proptest::num::{f32, f64};
    let kinds = f64::POSITIVE | f64::NEGATIVE | f64::ZERO | f64::INFINITE | f64::SUBNORMAL;
    let kinds32 = f32::POSITIVE | f32::NEGATIVE | f32::ZERO | f32::INFINITE | f32::SUBNORMAL;
    prop_oneof![
        kinds.prop_map(|x| FloatValue::f64(x).unwrap()),
        kinds32.prop_map(|x| FloatValue::f32(x).unwrap()),
    ]
}

/// Any scalar value, of any type, with small domains so that equal
/// values come up often.
fn scalar_value() -> impl Strategy<Value = ScalarValue> {
    prop_oneof![
        any::<bool>().prop_map(ScalarValue::from),
        (int_type(), -3i128..3).prop_filter_map("in range", |(ty, n)| {
            IntValue::new(ty, n).map(ScalarValue::from)
        }),
        float_value().prop_map(ScalarValue::from),
        (1u32..3, -3i128..3).prop_filter_map("fits", |(p, n)| {
            let ty = DecimalType::new(p, 0).unwrap();
            DecimalValue::new(ty, I256::new(n)).map(ScalarValue::from)
        }),
        "[ab]{0,2}".prop_map(|s| ScalarValue::Str(s.into())),
        proptest::collection::vec(0u8..2, 0..3).prop_map(|b| ScalarValue::Bytes(b.into())),
        (0u8..2).prop_map(|b| ScalarValue::from(Uuid::from_bytes([b; 16]))),
        (-1i32..2).prop_map(|d| ScalarValue::from(DateValue::from_days(d))),
        (precision(), 0i64..2).prop_map(|(p, n)| TimeValue::new(p, n).unwrap().into()),
        (precision(), -1i64..2).prop_map(|(p, n)| TimestampValue::new(p, n).into()),
        (precision(), -1i64..2).prop_map(|(p, n)| DurationValue::new(p, n).into()),
    ]
}

/// Two of the time precisions, so that equal counts in different
/// precisions come up.
fn precision() -> impl Strategy<Value = TimePrecision> {
    proptest::sample::select(vec![TimePrecision::Millis, TimePrecision::Micros])
}

fn hash_of<T: Hash>(state: &RandomState, value: &T) -> u64 {
    state.hash_one(value)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn an_int_value_exists_exactly_when_its_type_holds_it(
        ty in int_type(),
        // Shifting by a random amount spreads the magnitudes, so the
        // edges of the small types come up, not just huge numbers.
        n in any::<i128>().prop_map(|n| n >> (n as u8 % 127)),
    ) {
        match IntValue::new(ty, n) {
            Some(v) => prop_assert_eq!((v.ty(), v.get()), (ty, n)),
            None => prop_assert!(!ty.contains(n)),
        }
    }

    #[test]
    fn ints_of_one_type_order_as_their_numbers(
        (ty, a, b) in int_type().prop_flat_map(|ty| {
            (Just(ty), ty.min()..=ty.max(), ty.min()..=ty.max())
        }),
    ) {
        let x = IntValue::new(ty, a).unwrap();
        let y = IntValue::new(ty, b).unwrap();
        prop_assert_eq!(x.cmp(&y), a.cmp(&b));
    }

    #[test]
    fn floats_order_and_equal_as_ieee_says(
        a in proptest::num::f64::ANY,
        b in proptest::num::f64::ANY,
    ) {
        match (FloatValue::f64(a), FloatValue::f64(b)) {
            (Ok(x), Ok(y)) => {
                prop_assert_eq!(Some(x.cmp(&y)), a.partial_cmp(&b));
                prop_assert_eq!(x == y, a == b);
            }
            _ => prop_assert!(a.is_nan() || b.is_nan()),
        }
    }

    #[test]
    fn f32s_order_and_equal_as_ieee_says(
        a in proptest::num::f32::ANY,
        b in proptest::num::f32::ANY,
    ) {
        match (FloatValue::f32(a), FloatValue::f32(b)) {
            (Ok(x), Ok(y)) => {
                prop_assert_eq!(Some(x.cmp(&y)), a.partial_cmp(&b));
                prop_assert_eq!(x == y, a == b);
            }
            _ => prop_assert!(a.is_nan() || b.is_nan()),
        }
    }

    #[test]
    fn text_orders_by_code_points(a: String, b: String) {
        let by_chars = a.chars().cmp(b.chars());
        let x = ScalarValue::Str(a.into());
        let y = ScalarValue::Str(b.into());
        prop_assert_eq!(x.cmp(&y), by_chars);
    }

    #[test]
    fn equal_values_compare_equal_and_hash_alike(
        a in scalar_value(),
        b in scalar_value(),
    ) {
        let state = RandomState::new();
        prop_assert_eq!(a == b, a.cmp(&b) == Ordering::Equal);
        prop_assert_eq!(a.partial_cmp(&b), Some(a.cmp(&b)));
        prop_assert_eq!(b.cmp(&a), a.cmp(&b).reverse());
        if a == b {
            prop_assert_eq!(hash_of(&state, &a), hash_of(&state, &b));
            prop_assert_eq!(a.ty(), b.ty());
        }
    }

    #[test]
    fn the_order_is_transitive(
        a in scalar_value(),
        b in scalar_value(),
        c in scalar_value(),
    ) {
        if a <= b && b <= c {
            prop_assert!(a <= c);
        }
        if a == b && b == c {
            prop_assert_eq!(a, c);
        }
    }
}
