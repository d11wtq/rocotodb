// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Generators shared by the property tests: every keyable type, and any
//! value of a type, relations included.
//!
//! Values come from small domains as well as whole ranges, so that equal
//! values, zeros in text, and the ends of each type all come up.

#![allow(dead_code, unreachable_pub)]

use proptest::prelude::*;
use rocoto_ir::Name;
use rocoto_ir::types::{
    DecimalType, FloatType, Heading, IntType, MAX_DECIMAL_PRECISION, ScalarType, TimePrecision,
    Type,
};
use rocoto_ir::values::{
    DateValue, DecimalValue, DurationValue, FloatValue, I256, IntValue, Relation, ScalarValue,
    TimeValue, TimestampValue, Tuple, Uuid, Value,
};

pub fn precision() -> impl Strategy<Value = TimePrecision> {
    proptest::sample::select(TimePrecision::ALL.to_vec())
}

/// Any keyable scalar type.
pub fn scalar_type() -> impl Strategy<Value = ScalarType> {
    let decimal = (1..=MAX_DECIMAL_PRECISION)
        .prop_flat_map(|p| (Just(p), 0..=p))
        .prop_map(|(p, s)| ScalarType::Decimal(DecimalType::new(p, s).unwrap()));
    prop_oneof![
        Just(ScalarType::Bool),
        proptest::sample::select(IntType::ALL.to_vec()).prop_map(ScalarType::Int),
        Just(ScalarType::Float(FloatType::F32)),
        Just(ScalarType::Float(FloatType::F64)),
        decimal,
        Just(ScalarType::Str),
        Just(ScalarType::Bytes),
        Just(ScalarType::Date),
        precision().prop_map(ScalarType::Time),
        precision().prop_map(ScalarType::Timestamp),
        precision().prop_map(ScalarType::Duration),
        Just(ScalarType::Uuid),
    ]
}

/// Any keyable type: a scalar, or a tuple of one to three of them.
pub fn key_type() -> impl Strategy<Value = Type> {
    let tuple = proptest::collection::vec(scalar_type(), 1..4).prop_map(|types| {
        let attrs = types
            .into_iter()
            .enumerate()
            .map(|(i, t)| (Name::new(format!("a{i}")), Type::Scalar(t)));
        Type::Tuple(Heading::new(attrs).unwrap())
    });
    prop_oneof![3 => scalar_type().prop_map(Type::Scalar), 1 => tuple]
}

/// A 256-bit integer of any length, from 0 to 77 digits.
pub fn integer() -> impl Strategy<Value = I256> {
    (any::<[u8; 32]>(), 0u32..256).prop_map(|(b, shift)| I256::from_le_bytes(b) >> shift)
}

/// Any value of the scalar type `ty`.
pub fn scalar_value(ty: ScalarType) -> BoxedStrategy<ScalarValue> {
    match ty {
        ScalarType::Bool => any::<bool>().prop_map(ScalarValue::from).boxed(),
        ScalarType::Int(t) => prop_oneof![t.min()..=t.max(), -2i128..2]
            .prop_filter_map("in range", move |n| IntValue::new(t, n))
            .prop_map(ScalarValue::from)
            .boxed(),
        ScalarType::Float(FloatType::F64) => {
            let small = proptest::sample::select(vec![0.0, -0.0, 1.0, -1.0, f64::INFINITY]);
            prop_oneof![proptest::num::f64::ANY, small]
                .prop_filter_map("not NaN", |x| FloatValue::f64(x).ok())
                .prop_map(ScalarValue::from)
                .boxed()
        }
        ScalarType::Float(FloatType::F32) => {
            let small = proptest::sample::select(vec![0.0, -0.0, 1.0, -1.0, f32::NEG_INFINITY]);
            prop_oneof![proptest::num::f32::ANY, small]
                .prop_filter_map("not NaN", |x| FloatValue::f32(x).ok())
                .prop_map(ScalarValue::from)
                .boxed()
        }
        ScalarType::Decimal(t) => {
            let limit = I256::new(10).pow(t.precision());
            prop_oneof![integer(), (-2i128..2).prop_map(I256::new)]
                .prop_map(move |n| DecimalValue::new(t, n % limit).unwrap())
                .prop_map(ScalarValue::from)
                .boxed()
        }
        ScalarType::Str => "[\\x00\\x01ab\u{e9}\u{10ffff}]{0,4}"
            .prop_map(|s| ScalarValue::Str(s.into()))
            .boxed(),
        ScalarType::Bytes => proptest::collection::vec(
            proptest::sample::select(vec![0u8, 1, 0x61, 0xfe, 0xff]),
            0..5,
        )
        .prop_map(|b| ScalarValue::Bytes(b.into()))
        .boxed(),
        ScalarType::Date => prop_oneof![any::<i32>(), -2i32..2]
            .prop_map(|d| DateValue::from_days(d).into())
            .boxed(),
        ScalarType::Time(p) => {
            let per_day = 86_400 * p.units_per_second();
            prop_oneof![0..per_day, 0i64..2]
                .prop_map(move |n| TimeValue::new(p, n).unwrap().into())
                .boxed()
        }
        ScalarType::Timestamp(p) => prop_oneof![any::<i64>(), -2i64..2]
            .prop_map(move |n| TimestampValue::new(p, n).into())
            .boxed(),
        ScalarType::Duration(p) => prop_oneof![any::<i64>(), -2i64..2]
            .prop_map(move |n| DurationValue::new(p, n).into())
            .boxed(),
        ScalarType::Uuid => prop_oneof![any::<[u8; 16]>(), (0u8..2).prop_map(|b| [b; 16])]
            .prop_map(|b| Uuid::from_bytes(b).into())
            .boxed(),
    }
}

/// Any value of the type `ty`.
pub fn value(ty: &Type) -> BoxedStrategy<Value> {
    match ty {
        Type::Scalar(t) => scalar_value(*t).prop_map(Value::Scalar).boxed(),
        Type::Tuple(h) => {
            let heading = h.clone();
            let parts: Vec<_> = h.iter().map(|a| value(&a.ty)).collect();
            parts
                .prop_map(move |values| Tuple::new(heading.clone(), values).unwrap().into())
                .boxed()
        }
        Type::Relation(h) => {
            let heading = h.clone();
            proptest::collection::vec(value(&Type::Tuple(h.clone())), 0..4)
                .prop_map(move |ts| {
                    let tuples = ts.into_iter().map(|t| match t {
                        Value::Tuple(t) => t,
                        _ => unreachable!(),
                    });
                    Relation::new(heading.clone(), tuples).unwrap().into()
                })
                .boxed()
        }
        // The generators make no types of these, which have no values yet.
        Type::Array(_) | Type::Option(_) | Type::Named(_) => {
            unreachable!("no values of `{ty}` yet")
        }
    }
}

/// Any type that can be stored outside a key: a keyable type, a relation
/// of one, or a tuple holding such a relation.
pub fn stored_type() -> impl Strategy<Value = Type> {
    let relation = || {
        key_type().prop_map(|t| {
            let attrs = match t {
                Type::Tuple(h) => h,
                scalar => Heading::new([(Name::new("k"), scalar)]).unwrap(),
            };
            Type::Relation(attrs)
        })
    };
    let nested = (scalar_type(), relation()).prop_map(|(s, r)| {
        Type::Tuple(Heading::new([(Name::new("n"), Type::Scalar(s)), (Name::new("r"), r)]).unwrap())
    });
    prop_oneof![2 => key_type(), 1 => relation(), 1 => nested]
}

/// The key types of a relvar are tuples: a scalar `t` becomes `{ k: t }`.
pub fn key_heading() -> impl Strategy<Value = Heading> {
    key_type().prop_map(|t| match t {
        Type::Tuple(h) => h,
        scalar => Heading::new([(Name::new("k"), scalar)]).unwrap(),
    })
}
