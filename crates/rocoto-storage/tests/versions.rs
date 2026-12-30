// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Property tests for versions (`rocoto_storage::version`) and the stored
//! encoding of values outside keys (`rocoto_storage::encoding::stored`).
//!
//! Snapshot reads rest on the order of version keys: by relvar, then by
//! tuple key, then newest first. These check that order, that one tuple's
//! versions are exactly the keys with its prefix, and that a seek with a
//! reader's `read_ts` finds the newest version at or before it, among
//! versions of neighbouring tuples too, through an engine's scan. They also
//! check that stored values and version values round-trip, relations
//! included, and that any bytes decode to nothing or to their own encoding.

mod common;

use std::cmp::Reverse;

use common::{key_heading, stored_type, value};
use proptest::prelude::*;
use rocoto_ir::types::{Heading, Type};
use rocoto_ir::values::{Tuple, Value};
use rocoto_storage::encoding::{decode_stored, encode_stored};
use rocoto_storage::engine::{Engine, Memory, WriteBatch};
use rocoto_storage::version::{
    CommitTs, RelvarId, Version, decode_version, decode_version_key, encode_version, key_prefix,
    version_key,
};

/// A tuple of `heading`.
fn tuple(heading: &Heading) -> BoxedStrategy<Tuple> {
    value(&Type::Tuple(heading.clone()))
        .prop_map(|v| match v {
            Value::Tuple(t) => t,
            _ => unreachable!(),
        })
        .boxed()
}

/// A key heading, and two versions of keys of it, each with a relvar and a
/// commit timestamp from small ranges, so that ties come up.
fn two_versions() -> impl Strategy<Value = (Heading, [(RelvarId, Tuple, CommitTs); 2])> {
    key_heading().prop_flat_map(|h| {
        let version =
            (0u64..3, tuple(&h), 0u64..4).prop_map(|(r, k, ts)| (RelvarId(r), k, CommitTs(ts)));
        (Just(h), [version.clone(), version])
    })
}

fn key(r: RelvarId, k: &Tuple, ts: CommitTs) -> Vec<u8> {
    version_key(r, k, ts, Memory::MAX_KEY_LEN).unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn keys_sort_by_relvar_then_tuple_key_then_newest_first(
        (_, [(r1, k1, t1), (r2, k2, t2)]) in two_versions(),
    ) {
        let by_bytes = key(r1, &k1, t1).cmp(&key(r2, &k2, t2));
        let by_parts = (r1, &k1, Reverse(t1)).cmp(&(r2, &k2, Reverse(t2)));
        prop_assert_eq!(by_bytes, by_parts);
    }

    #[test]
    fn a_tuple_s_versions_are_exactly_the_keys_with_its_prefix(
        (_, [(r1, k1, _), (r2, k2, t2)]) in two_versions(),
    ) {
        let prefix = key_prefix(r1, &k1).unwrap();
        let same_tuple = r1 == r2 && k1 == k2;
        prop_assert_eq!(key(r2, &k2, t2).starts_with(&prefix), same_tuple);
    }

    #[test]
    fn version_keys_decode_back((h, [(r, k, ts), _]) in two_versions()) {
        prop_assert_eq!(decode_version_key(&key(r, &k, ts), &h, Memory::MAX_KEY_LEN), Ok((r, k, ts)));
    }

    #[test]
    fn a_seek_finds_the_newest_version_a_snapshot_sees(
        (target, neighbours, stamps, read_ts) in key_heading().prop_flat_map(|h| (
            tuple(&h),
            proptest::collection::vec((tuple(&h), 0u64..6), 0..6),
            proptest::collection::btree_set(0u64..6, 0..5),
            0u64..7,
        )),
    ) {
        // A store holding versions of the target and of its neighbours,
        // each version's value naming its timestamp.
        let relvar = RelvarId(1);
        let mut batch = WriteBatch::new();
        for &ts in &stamps {
            batch.put(key(relvar, &target, CommitTs(ts)), ts.to_be_bytes().to_vec());
        }
        for (k, ts) in &neighbours {
            if *k != target {
                batch.put(key(relvar, k, CommitTs(*ts)), ts.to_be_bytes().to_vec());
            }
        }
        let store = Memory::new();
        store.write(batch).unwrap();
        let prefix = key_prefix(relvar, &target).unwrap();
        let seek = key(relvar, &target, CommitTs(read_ts));
        let found = store
            .scan(&seek, &prefix)
            .next()
            .map(|entry| u64::from_be_bytes(entry.unwrap().1.try_into().unwrap()));
        let expected = stamps.iter().copied().filter(|&ts| ts <= read_ts).max();
        prop_assert_eq!(found, expected);
    }

    #[test]
    fn stored_values_decode_back(
        (ty, v) in stored_type().prop_flat_map(|ty| (Just(ty.clone()), value(&ty))),
    ) {
        let mut bytes = Vec::new();
        encode_stored(&v, &mut bytes);
        let mut input = &bytes[..];
        prop_assert_eq!(decode_stored(&ty, &mut input), Ok(v));
        prop_assert!(input.is_empty());
    }

    #[test]
    fn versions_decode_back(
        (h, rest, live) in stored_type()
            .prop_map(|ty| match ty {
                Type::Tuple(h) => h,
                other => Heading::new([("x".into(), other)]).unwrap(),
            })
            .prop_flat_map(|h| (Just(h.clone()), tuple(&h), any::<bool>())),
    ) {
        let v = if live { Version::Live(rest) } else { Version::Deleted };
        prop_assert_eq!(decode_version(&encode_version(&v), &h), Ok(v));
    }

    #[test]
    fn any_bytes_decode_to_nothing_or_to_their_own_stored_encoding(
        ty in stored_type(),
        bytes in proptest::collection::vec(
            prop_oneof![any::<u8>(), Just(0u8), Just(0x80)],
            0..48,
        ),
    ) {
        let mut input = &bytes[..];
        if let Ok(v) = decode_stored(&ty, &mut input) {
            let read = bytes.len() - input.len();
            let mut again = Vec::new();
            encode_stored(&v, &mut again);
            prop_assert_eq!(again, &bytes[..read]);
        }
    }
}
