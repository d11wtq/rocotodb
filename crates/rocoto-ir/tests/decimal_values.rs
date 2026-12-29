// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Property tests for decimal values (§3.1).
//!
//! A decimal value is an integer of at most `p` digits, read with `s` of
//! them after the point. These check, for any type and integer proptest
//! picks across all 76 digits, that exactly those integers are accepted,
//! that the printed form says the same number, and that values of one
//! type order as their numbers.

use proptest::prelude::*;
use rocoto_ir::types::{DecimalType, MAX_DECIMAL_PRECISION};
use rocoto_ir::values::{DecimalValue, I256};

/// Any valid decimal type.
fn decimal_type() -> impl Strategy<Value = DecimalType> {
    (1..=MAX_DECIMAL_PRECISION)
        .prop_flat_map(|p| (Just(p), 0..=p))
        .prop_map(|(p, s)| DecimalType::new(p, s).unwrap())
}

/// Any 256-bit integer, shifted right by a random amount so that every
/// number of digits, from 0 to 77, comes up, not just huge numbers.
fn integer() -> impl Strategy<Value = I256> {
    (any::<[u8; 32]>(), 0u32..256).prop_map(|(bytes, shift)| I256::from_le_bytes(bytes) >> shift)
}

/// A type, and an integer that fits it.
fn fitting() -> impl Strategy<Value = (DecimalType, I256)> {
    (decimal_type(), integer()).prop_map(|(ty, n)| {
        let limit = I256::new(10).pow(ty.precision());
        (ty, n % limit)
    })
}

/// How many decimal digits `n` has, with 0 having none.
fn digits(n: I256) -> u32 {
    if n == 0 {
        0
    } else {
        n.unsigned_abs().to_string().len() as u32
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn a_value_exists_exactly_when_it_has_at_most_p_digits(
        ty in decimal_type(),
        n in integer(),
    ) {
        let value = DecimalValue::new(ty, n);
        prop_assert_eq!(value.is_some(), digits(n) <= ty.precision());
        if let Some(v) = value {
            prop_assert_eq!((v.ty(), v.unscaled()), (ty, n));
        }
    }

    #[test]
    fn the_printed_form_has_s_decimals_and_means_the_same_number(
        (ty, n) in fitting(),
    ) {
        let text = DecimalValue::new(ty, n).unwrap().to_string();
        let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
        prop_assert_eq!(frac.len() as u32, ty.scale());
        prop_assert!(!int.trim_start_matches('-').is_empty());
        let back: I256 = format!("{int}{frac}").parse().unwrap();
        prop_assert_eq!(back, n);
    }

    #[test]
    fn values_of_one_type_order_as_their_numbers(
        ((ty, a), b) in fitting().prop_flat_map(|(ty, a)| {
            let limit = I256::new(10).pow(ty.precision());
            (Just((ty, a)), integer().prop_map(move |b| b % limit))
        }),
    ) {
        let x = DecimalValue::new(ty, a).unwrap();
        let y = DecimalValue::new(ty, b).unwrap();
        prop_assert_eq!(x.cmp(&y), a.cmp(&b));
        prop_assert_eq!(x == y, a == b);
    }
}
