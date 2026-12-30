// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Property tests for key encodings (CLAUDE.md: "Storage keys stay
//! order-preserving and prefix-free").
//!
//! For any keyable type, and any two values of it that proptest picks:
//!
//! - **order:** the encodings compare as bytes exactly as the values
//!   compare;
//! - **prefix-freedom:** neither encoding of two different values is a
//!   prefix of the other, so keys can be concatenated;
//! - **round trip:** decoding an encoding gives the value back.
//!
//! And for any bytes at all, decoding either fails cleanly or gives a
//! value whose encoding is exactly the bytes it read, so every value has
//! one encoding and corruption can't panic the server.
//!
//! The generators are in `common`.

mod common;

use common::{key_type, value};
use proptest::prelude::*;
use rocoto_ir::types::Type;
use rocoto_ir::values::Value;
use rocoto_storage::encoding::{decode, decode_all, encode};

/// A type, and two values of it.
fn two_values() -> impl Strategy<Value = (Type, Value, Value)> {
    key_type().prop_flat_map(|ty| {
        let (a, b) = (value(&ty), value(&ty));
        (Just(ty), a, b)
    })
}

fn enc(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    encode(v, &mut out).unwrap();
    out
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(5_000))]

    #[test]
    fn byte_order_is_value_order((_, a, b) in two_values()) {
        prop_assert_eq!(enc(&a).cmp(&enc(&b)), a.cmp(&b), "{:?} vs {:?}", a, b);
    }

    #[test]
    fn no_encoding_is_a_prefix_of_another((_, a, b) in two_values()) {
        let (x, y) = (enc(&a), enc(&b));
        if a != b {
            prop_assert!(!x.starts_with(&y) && !y.starts_with(&x), "{:?} vs {:?}", a, b);
        }
    }

    #[test]
    fn decoding_gives_the_value_back((ty, a, b) in two_values()) {
        prop_assert_eq!(decode_all(&ty, &enc(&a)), Ok(a.clone()));
        // Two keys written one after the other read back one at a time.
        let both = [enc(&a), enc(&b)].concat();
        let mut input = &both[..];
        prop_assert_eq!(decode(&ty, &mut input), Ok(a));
        prop_assert_eq!(decode(&ty, &mut input), Ok(b));
        prop_assert!(input.is_empty());
    }

    #[test]
    fn any_bytes_decode_to_nothing_or_to_their_own_encoding(
        ty in key_type(),
        bytes in proptest::collection::vec(
            prop_oneof![any::<u8>(), Just(0u8), Just(0xff), Just(0x80)],
            0..40,
        ),
    ) {
        let mut input = &bytes[..];
        if let Ok(v) = decode(&ty, &mut input) {
            let read = bytes.len() - input.len();
            prop_assert_eq!(enc(&v), &bytes[..read]);
        }
    }
}
