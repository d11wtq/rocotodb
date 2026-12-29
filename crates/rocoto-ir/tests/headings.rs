// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Property tests for headings (§3.3).
//!
//! A heading is a set, so the order its attributes are written in must
//! not matter, and a name may appear only once. These check both for any
//! list of attributes proptest picks, with names from a small alphabet so
//! that repeats are common, and that every attribute can be found where
//! the canonical order puts it.

use std::collections::BTreeSet;

use proptest::prelude::*;
use rocoto_ir::Name;
use rocoto_ir::types::{Heading, HeadingError, IntType, ScalarType, Type};

/// A list of attributes, names possibly repeated.
fn attributes() -> impl Strategy<Value = Vec<(Name, Type)>> {
    let ty = prop_oneof![
        Just(Type::from(ScalarType::Str)),
        Just(Type::from(IntType::I64)),
        Just(Type::from(ScalarType::Bool)),
    ];
    proptest::collection::vec(("[a-e]{1,2}".prop_map(Name::new), ty), 0..8)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn a_heading_exists_exactly_when_no_name_repeats(attrs in attributes()) {
        let distinct: BTreeSet<_> = attrs.iter().map(|(n, _)| n.clone()).collect();
        let heading = Heading::new(attrs.clone());
        prop_assert_eq!(heading.is_ok(), distinct.len() == attrs.len());
        if let Err(HeadingError::DuplicateAttribute { name }) = heading {
            let count = attrs.iter().filter(|(n, _)| *n == name).count();
            prop_assert!(count > 1);
        }
    }

    #[test]
    fn the_order_written_does_not_matter(
        (attrs, shuffled) in attributes().prop_flat_map(|a| {
            (Just(a.clone()), Just(a).prop_shuffle())
        }),
    ) {
        let a = Heading::new(attrs).ok();
        let b = Heading::new(shuffled).ok();
        prop_assert_eq!(a.is_some(), b.is_some());
        prop_assert_eq!(a, b);
    }

    #[test]
    fn attributes_are_sorted_and_found_where_they_sit(attrs in attributes()) {
        if let Ok(heading) = Heading::new(attrs.clone()) {
            let names: Vec<_> = heading.iter().map(|a| a.name.clone()).collect();
            prop_assert!(names.is_sorted());
            prop_assert_eq!(heading.len(), attrs.len());
            for (name, ty) in &attrs {
                let i = heading.position(name.as_str()).unwrap();
                prop_assert_eq!(&names[i], name);
                prop_assert_eq!(&heading.get(name.as_str()).unwrap().ty, ty);
            }
        }
    }
}
