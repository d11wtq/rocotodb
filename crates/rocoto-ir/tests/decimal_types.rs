// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Property tests for decimal types and their arithmetic (§3.1).
//!
//! The unit tests check the spec's table on chosen examples. These check
//! what the table is *for*, over every pair of decimal types proptest
//! picks: a result type holds every result exactly unless the precision
//! was capped, and widening is an order.
//!
//! "Holds every result" is checked through widening: if both operands
//! widen to the sum's type, every operand value fits in it, and the extra
//! integer digit leaves room for the carry.

use proptest::prelude::*;
use rocoto_ir::types::{DecimalType, DecimalTypeError, MAX_DECIMAL_PRECISION};

/// Any valid decimal type.
fn decimal() -> impl Strategy<Value = DecimalType> {
    (1..=MAX_DECIMAL_PRECISION)
        .prop_flat_map(|p| (Just(p), 0..=p))
        .prop_map(|(p, s)| DecimalType::new(p, s).unwrap())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn new_accepts_exactly_the_spec_s_parameters(p in 0u32..100, s in 0u32..100) {
        let valid = (1..=MAX_DECIMAL_PRECISION).contains(&p) && s <= p;
        prop_assert_eq!(DecimalType::new(p, s).is_ok(), valid);
    }

    #[test]
    fn a_sum_s_type_holds_both_operands_and_a_carry(a in decimal(), b in decimal()) {
        let sum = a.add_type(b);
        prop_assert_eq!(sum.scale(), a.scale().max(b.scale()));
        let uncapped = a.integer_digits().max(b.integer_digits()) + sum.scale() + 1;
        if uncapped <= MAX_DECIMAL_PRECISION {
            prop_assert_eq!(sum.precision(), uncapped);
            prop_assert!(a.widens_to(sum) && b.widens_to(sum));
            prop_assert!(sum.integer_digits() > a.integer_digits().max(b.integer_digits()));
        } else {
            prop_assert_eq!(sum.precision(), MAX_DECIMAL_PRECISION);
        }
    }

    #[test]
    fn a_product_s_type_has_every_digit_of_both(a in decimal(), b in decimal()) {
        match a.mul_type(b) {
            Ok(product) => {
                prop_assert_eq!(product.scale(), a.scale() + b.scale());
                let uncapped = a.precision() + b.precision();
                prop_assert_eq!(product.precision(), uncapped.min(MAX_DECIMAL_PRECISION));
            }
            Err(e) => {
                prop_assert!(a.scale() + b.scale() > MAX_DECIMAL_PRECISION);
                prop_assert_eq!(e, DecimalTypeError::ScaleTooLarge { scale: a.scale() + b.scale() });
            }
        }
    }

    #[test]
    fn a_quotient_keeps_the_larger_scale(a in decimal(), b in decimal()) {
        let q = a.div_type(b);
        prop_assert_eq!(q.scale(), a.scale().max(b.scale()));
        // Room for the dividend's integer digits, grown by dividing by a
        // value as small as the divisor allows.
        let uncapped = a.integer_digits() + b.scale() + q.scale();
        prop_assert_eq!(q.precision(), uncapped.min(MAX_DECIMAL_PRECISION));
    }

    #[test]
    fn a_column_s_sum_has_ten_more_digits(a in decimal()) {
        let sum = a.sum_type();
        prop_assert_eq!(sum.precision(), (a.precision() + 10).min(MAX_DECIMAL_PRECISION));
        prop_assert_eq!(sum.scale(), a.scale());
        prop_assert!(a.widens_to(sum));
    }

    #[test]
    fn widening_is_reflexive(a in decimal()) {
        prop_assert!(a.widens_to(a));
    }

    #[test]
    fn widening_is_transitive(a in decimal(), b in decimal(), c in decimal()) {
        if a.widens_to(b) && b.widens_to(c) {
            prop_assert!(a.widens_to(c));
        }
    }

    #[test]
    fn widening_both_ways_means_the_same_type(a in decimal(), b in decimal()) {
        if a.widens_to(b) && b.widens_to(a) {
            prop_assert_eq!(a, b);
        }
    }
}
