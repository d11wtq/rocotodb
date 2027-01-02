// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Relvar definitions (§9): keys held as sets, the whole heading as the
//! default key, and each refusal at the key that has it.

use rocoto_ir::relvar::{KeyDecl, MAX_KEYS, RelvarDef, RelvarDefError, RelvarDefErrorKind};
use rocoto_ir::types::{Element, IntType};
use rocoto_ir::{Heading, Name, QualifiedName, ScalarType, Type};

fn int() -> Type {
    Type::Scalar(ScalarType::Int(IntType::I32))
}

/// `sp`: `{ sno: i32, pno: i32, qty: i32, rel: relation { x: i32 },
/// nested: tuple { r: relation { x: i32 } }, list: relation { x: i32 }[],
/// name: app::name }`.
fn heading() -> Heading {
    let rel = Type::Relation(Heading::new([("x".into(), int())]).unwrap());
    let nested = Type::Tuple(Heading::new([("r".into(), rel.clone())]).unwrap());
    let list = Type::Array(Element::new(rel.clone()).unwrap());
    let named = Type::Named(QualifiedName::new(["app".into(), "name".into()]).unwrap());
    Heading::new([
        ("sno".into(), int()),
        ("pno".into(), int()),
        ("qty".into(), int()),
        ("rel".into(), rel),
        ("nested".into(), nested),
        ("list".into(), list),
        ("name".into(), named),
    ])
    .unwrap()
}

/// A key declaration: `key { … }`, or `foreign key { … } in target`.
fn key(names: &str, foreign: Option<&str>) -> KeyDecl {
    KeyDecl {
        names: names.split_whitespace().map(Name::from).collect(),
        foreign: foreign.map(QualifiedName::from),
    }
}

fn def(keys: Vec<KeyDecl>) -> Result<RelvarDef, RelvarDefError> {
    RelvarDef::new("sp".into(), heading(), keys)
}

#[test]
fn keys_are_sets_and_the_default_is_the_whole_heading() {
    let sp = def(vec![
        key("sno pno", None),
        key("qty", None),
        key("sno", Some("s")),
    ])
    .unwrap();
    let keys: Vec<_> = sp.keys().iter().map(|k| k.to_string()).collect();
    assert_eq!(keys, ["{ pno, sno }", "{ qty }"]);
    assert_eq!(sp.foreign_keys()[0].key.to_string(), "{ sno }");
    assert_eq!(sp.foreign_keys()[0].target.to_string(), "s");
    assert_eq!(sp.name().to_string(), "sp");
    assert_eq!(sp.heading(), &heading());
    // The same set, written in another order.
    assert_eq!(
        def(vec![key("pno sno", None)]),
        def(vec![key("sno pno", None)])
    );

    // `key {}`: at most one tuple.
    let one = def(vec![key("", None)]).unwrap();
    assert_eq!(one.keys()[0].to_string(), "{}");
    assert!(one.to_string().ends_with(" key {}"));

    // No key declared: the whole heading, where no attribute holds one.
    let flat = Heading::new([("b".into(), int()), ("a".into(), int())]).unwrap();
    let all = RelvarDef::new("r".into(), flat.clone(), [key("a", Some("t"))]).unwrap();
    assert_eq!(
        all.to_string(),
        "let r: relation { a: i32, b: i32 } key { a, b } foreign key { a } in t"
    );
    let none = RelvarDef::new("r".into(), Heading::empty(), []).unwrap();
    assert_eq!(none.to_string(), "let r: relation {} key {}");
}

#[test]
fn what_a_key_cannot_be_is_refused_at_the_key() {
    use RelvarDefErrorKind::*;
    for (keys, at, kind) in [
        (
            vec![key("sno", None), key("nope", None)],
            1,
            UnknownAttribute {
                name: "nope".into(),
            },
        ),
        (
            vec![key("qty", Some("s")), key("nope", Some("s"))],
            1,
            UnknownAttribute {
                name: "nope".into(),
            },
        ),
        (
            vec![key("sno pno sno", None)],
            0,
            DuplicateAttribute { name: "sno".into() },
        ),
        (
            vec![key("sno rel", None)],
            0,
            RelationInKey { name: "rel".into() },
        ),
        (
            vec![key("nested", None)],
            0,
            RelationInKey {
                name: "nested".into(),
            },
        ),
        (
            vec![key("list", None)],
            0,
            RelationInKey {
                name: "list".into(),
            },
        ),
        (
            vec![key("rel", Some("s"))],
            0,
            RelationInKey { name: "rel".into() },
        ),
        (
            vec![key("sno pno", None), key("pno sno", None)],
            1,
            DuplicateKey,
        ),
        (
            vec![key("sno", Some("s")), key("sno", Some("s"))],
            1,
            DuplicateKey,
        ),
        // Reducible, either way round, at the larger, with foreign keys
        // counted in the places.
        (
            vec![key("sno", None), key("sno pno", None)],
            1,
            Reducible { smaller: 0 },
        ),
        (
            vec![
                key("qty", Some("s")),
                key("sno pno", None),
                key("sno", None),
            ],
            1,
            Reducible { smaller: 2 },
        ),
        (
            vec![key("sno", None), key("", None)],
            0,
            Reducible { smaller: 1 },
        ),
    ] {
        let written: Vec<_> = keys.iter().map(|k| k.names.clone()).collect();
        assert_eq!(
            def(keys),
            Err(RelvarDefError { at: Some(at), kind }),
            "{written:?}"
        );
    }
    // The same attributes, in two targets, are two foreign keys.
    assert!(
        def(vec![
            key("qty", None),
            key("sno", Some("s")),
            key("sno", Some("t"))
        ])
        .is_ok()
    );
    // A declared type's name is no relation, as far as the IR can see.
    assert!(def(vec![key("name", None)]).is_ok());
}

#[test]
fn the_default_key_cannot_hold_a_relation_either() {
    let err = def(vec![key("sno", Some("s"))]).unwrap_err();
    assert_eq!(err.at, None);
    assert!(matches!(err.kind, RelvarDefErrorKind::RelationInKey { .. }));
}

#[test]
fn a_relvar_has_at_most_max_keys() {
    let h = Heading::new((0..MAX_KEYS + 1).map(|i| (Name::new(format!("a{i}")), int()))).unwrap();
    let keys = |n: usize| {
        (0..n)
            .map(|i| key(&format!("a{i}"), None))
            .collect::<Vec<_>>()
    };
    assert!(RelvarDef::new("r".into(), h.clone(), keys(MAX_KEYS)).is_ok());
    let err = RelvarDef::new("r".into(), h, keys(MAX_KEYS + 1)).unwrap_err();
    assert_eq!(
        err,
        RelvarDefError {
            at: Some(MAX_KEYS),
            kind: RelvarDefErrorKind::TooMany
        }
    );
}

#[test]
fn each_refusal_says_why() {
    use RelvarDefErrorKind::*;
    let messages: Vec<_> = [
        UnknownAttribute { name: "x".into() },
        DuplicateAttribute { name: "x".into() },
        RelationInKey { name: "x".into() },
        DuplicateKey,
        Reducible { smaller: 0 },
        TooMany,
    ]
    .iter()
    .map(|k| k.to_string())
    .collect();
    assert_eq!(
        messages,
        [
            "the relvar has no attribute `x`",
            "`x` is named twice in one key",
            "`x` holds a relation, so it can't be part of a key",
            "this key is declared twice",
            "this key holds every attribute of a smaller one, which already tells tuples \
             apart; a key is irreducible",
            format!("a relvar can have at most {MAX_KEYS} keys").as_str(),
        ]
    );
}
