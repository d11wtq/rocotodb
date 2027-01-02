// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Relvar declarations checked into the catalog (§9): keys, foreign
//! keys and their targets, with each refusal's code and span.

use rocoto_check::{Catalog, check_script};
use rocoto_ir::QualifiedName;
use rocoto_syntax::parse_script;

/// Checks `source`, and gives the catalog and each error's code and text.
fn check(source: &str) -> (Catalog, Vec<(&'static str, String)>) {
    let script = parse_script(source).unwrap();
    let mut catalog = Catalog::new();
    let errors = check_script(&script, &mut catalog)
        .into_iter()
        .map(|e| (e.code(), e.span.text(source).unwrap_or_default().to_owned()))
        .collect();
    (catalog, errors)
}

/// The relvar `name` after `source`, as text.
fn relvar(source: &str, name: &str) -> String {
    let (catalog, errors) = check(source);
    assert_eq!(errors, [], "{source}");
    let path = name.split("::").map(Into::into);
    catalog
        .relvar(&QualifiedName::new(path).unwrap())
        .unwrap()
        .to_string()
}

const S: &str = "let s: relation { sno: i32, city: str } key { sno };";

#[test]
fn a_relvar_is_added_with_its_keys() {
    for (source, name, text) in [
        (
            S,
            "s",
            "let s: relation { city: str, sno: i32 } key { sno }",
        ),
        (
            "let r: relation { b: i32, a: str }",
            "r",
            "let r: relation { a: str, b: i32 } key { a, b }",
        ),
        (
            &format!(
                "{S} let sp: relation {{ sno: i32, pno: i32 }} key {{ sno, pno }} foreign key {{ sno }} in s"
            ),
            "sp",
            "let sp: relation { pno: i32, sno: i32 } key { pno, sno } foreign key { sno } in s",
        ),
        // A foreign key need only hold a key of its target (§9).
        (
            &format!(
                "{S} let sc: relation {{ sno: i32, city: str }} foreign key {{ sno, city }} in s"
            ),
            "sc",
            "let sc: relation { city: str, sno: i32 } key { city, sno } \
             foreign key { city, sno } in s",
        ),
        // Through a declared type, and in a namespace.
        (
            "type sno = i32; stored let app::s: relation { sno: sno } key { sno }",
            "app::s",
            "let app::s: relation { sno: sno } key { sno }",
        ),
        // A type and a relvar can share a name.
        (
            "type s = i32; let s: relation { a: s }",
            "s",
            "let s: relation { a: s } key { a }",
        ),
    ] {
        assert_eq!(relvar(source, name), text, "{source}");
    }
}

#[test]
fn what_is_refused_says_why_where() {
    let sp = |keys: &str| format!("{S} let sp: relation {{ sno: i32, pno: i32, qty: str }} {keys}");
    for (source, code, at) in [
        (sp("key { sno, nope }"), "type.key_unknown_attribute", "nope"),
        (sp("key { sno, pno, sno }"), "type.key_duplicate_attribute", "sno"),
        (sp("key { sno } key { sno }"), "type.key_duplicate", "key { sno }"),
        (sp("key { sno } key { pno, sno }"), "type.key_reducible", "key { pno, sno }"),
        (sp("key { sno } foreign key { sno } in nope"), "name.unknown", "foreign key { sno } in nope"),
        (sp("key { sno } foreign key { pno } in s"), "type.foreign_key_not_unique", "foreign key { pno } in s"),
        (sp("key { pno } foreign key { qty } in s"), "type.foreign_key_not_unique", "foreign key { qty } in s"),
        (
            format!("{S} let sp: relation {{ sno: str }} foreign key {{ sno }} in s"),
            "type.foreign_key_type",
            "sno",
        ),
        // The target must have been declared already, or be the relvar itself.
        (
            format!("let sp: relation {{ sno: i32 }} foreign key {{ sno }} in s; {S}"),
            "name.unknown",
            "foreign key { sno } in s",
        ),
        (
            "let r: relation { a: i32, t: relation { x: i32 } } key { a, t }".into(),
            "type.key_relation",
            "t",
        ),
        // A declared type that holds a relation, as the catalog says.
        (
            "type bag = enum { one(relation { x: i32 }) }; let r: relation { a: i32, b: bag } key { b }"
                .into(),
            "type.key_relation",
            "b",
        ),
        (
            "type bag = enum { none, some { r: relation { x: i32 } } }; \
             let r: relation { a: i32, b: bag[] } key { b }"
                .into(),
            "type.key_relation",
            "b",
        ),
        // With no key declared, the whole heading is one, and can't hold a
        // relation either.
        (
            "let r: relation { a: i32, t: relation { x: i32 }[] }".into(),
            "type.key_needed",
            "relation { a: i32, t: relation { x: i32 }[] }",
        ),
        (
            "type t = tuple { r: relation { x: i32 } }; let r: relation { a: t }".into(),
            "type.key_needed",
            "relation { a: t }",
        ),
        (format!("{S} {S}"), "name.duplicate", "s"),
        ("let n: i32 key { n } = 1".into(), "type.key_not_relation", "key { n }"),
        ("let n: i32 = 1".into(), "type.not_yet", "i32"),
        ("let r: relation { a: nope }".into(), "name.unknown", "nope"),
        ("let x = 1".into(), "type.not_yet", "x"),
        ("let r: _ key { a } = x".into(), "type.not_yet", "_"),
        ("virtual let v: _ key { a } = x".into(), "type.not_yet", "v"),
    ] {
        let (_, errors) = check(&source);
        assert_eq!(errors.last(), Some(&(code, at.to_owned())), "{source}");
    }
}

#[test]
fn a_relvar_with_a_value_is_added_and_its_value_is_not_yet() {
    let (catalog, errors) = check(
        "let r: relation { a: i32 } key { a } = r0; let t: relation { a: i32 } foreign key { a } in r",
    );
    assert_eq!(errors, [("type.not_yet", "r0".into())]);
    assert!(catalog.relvar(&"r".into()).is_some());
    assert!(catalog.relvar(&"t".into()).is_some());
}

#[test]
fn a_type_named_twice_is_followed_for_a_relation() {
    // `q` is reached twice, and holds no relation either time.
    let source =
        "type q = tuple { a: i32 }; type p = tuple { a: q, b: q }; let r: relation { t: p }";
    assert_eq!(relvar(source, "r"), "let r: relation { t: p } key { t }");
    // `rs` is reached twice, through an enum's variant, and is a relation.
    let (_, errors) = check(
        "type rs = relation { x: i32 }; type p = tuple { a: rs, b: rs }; \
         type e = enum { none, some(p) }; let r: relation { t: e }",
    );
    assert_eq!(
        errors,
        [("type.key_needed", "relation { t: e }".to_owned())]
    );
}

#[test]
fn the_messages_say_what_to_do() {
    let source = format!(
        "{S} let a: relation {{ t: relation {{ x: i32 }} }}; \
         let b: relation {{ sno: str }} foreign key {{ sno }} in s; \
         let c: relation {{ city: str }} foreign key {{ city }} in s; \
         let d: i32 key {{ d }}; let e: relation {{ a: i32 }} foreign key {{ a }} in nope; {S}"
    );
    let script = parse_script(&source).unwrap();
    let messages: Vec<_> = check_script(&script, &mut Catalog::new())
        .iter()
        .map(|e| e.to_string())
        .collect();
    assert_eq!(
        messages,
        [
            "`t` holds a relation, so the whole heading can't be the key; \
             declare one, as in `key { id }`",
            "`sno` is `str` here, but `i32` in `s`",
            "`{ city }` holds none of `s`'s keys, so it may name more than one of its tuples",
            "only a relation has keys",
            "no relvar is named `nope`",
            "a relvar named `s` is already declared",
        ]
    );
}

#[test]
fn a_name_given_twice_in_a_key_is_refused_at_the_second() {
    let source = "let r: relation { a: i32, b: i32 } key { a, b, a }";
    let script = parse_script(source).unwrap();
    let errors = check_script(&script, &mut Catalog::new());
    assert_eq!(errors[0].code(), "type.key_duplicate_attribute");
    assert_eq!(errors[0].span.start() as usize, source.rfind('a').unwrap());
}

#[test]
fn a_relvar_can_name_itself_or_a_declared_relation_type_and_namespaces_need_stored() {
    // A foreign key into the relvar itself, checked against its keys.
    let source = "let r: relation { a: i32 } key { a } foreign key { a } in r";
    assert_eq!(
        relvar(source, "r"),
        "let r: relation { a: i32 } key { a } foreign key { a } in r"
    );
    // Its type a declared one, whose base is a relation.
    let source = "type t = relation { b: i32, a: i32 }; type srel = t; let s: srel key { a }";
    assert_eq!(
        relvar(source, "s"),
        "let s: relation { a: i32, b: i32 } key { a }"
    );

    for (source, code, at) in [
        (
            "let r: relation { a: i32, b: i32 } key { a } foreign key { b } in r",
            "type.foreign_key_not_unique",
            "foreign key { b } in r",
        ),
        (
            "type e = enum { a }; let r: e key { a }",
            "type.key_not_relation",
            "key { a }",
        ),
        // Only a stored object is in a namespace (§12.1).
        (
            "let app::s: relation { a: i32 }",
            "name.not_stored",
            "app::s",
        ),
        ("type app::t = i32", "name.not_stored", "app::t"),
    ] {
        let (_, errors) = check(source);
        assert_eq!(errors.last(), Some(&(code, at.to_owned())), "{source}");
    }
    let script = parse_script("type app::t = i32").unwrap();
    assert_eq!(
        check_script(&script, &mut Catalog::new())[0].to_string(),
        "only a stored object is in a namespace; write `stored` before it, or a name without `::`"
    );
}
