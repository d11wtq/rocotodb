// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Type declarations checked into the catalog (§3.2): base types and
//! enums, names read in order, no type that holds itself, and what
//! following names costs, with each refusal's code and span.

use rocoto_check::{Catalog, check_script};
use rocoto_ir::QualifiedName;
use rocoto_ir::types::{MAX_TYPE_DEPTH, MAX_TYPE_SIZE};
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

/// The definition `name` has after `source`, as text.
fn def(source: &str, name: &str) -> String {
    let (catalog, errors) = check(source);
    assert_eq!(errors, [], "{source}");
    let path = name.split("::").map(Into::into);
    catalog
        .ty(&QualifiedName::new(path).unwrap())
        .unwrap()
        .def
        .to_string()
}

#[test]
fn a_declaration_adds_its_definition() {
    for (source, name, text) in [
        ("type qty = i32", "qty", "type qty = i32"),
        (
            "stored type app::qty = i32?",
            "app::qty",
            "type app::qty = i32?",
        ),
        (
            "type arrow = enum { flint, steel }",
            "arrow",
            "type arrow = enum { flint, steel }",
        ),
        (
            "type arrow = enum { flint }; type weapon = enum { crossbow(arrow), rifle { caliber: f32, auto: bool } }",
            "weapon",
            "type weapon = enum { crossbow(arrow), rifle { auto: bool, caliber: f32 } }",
        ),
        ("type never = enum {}", "never", "type never = enum {}"),
        (
            "type qty = i32; type bag = relation { q: qty }",
            "bag",
            "type bag = relation { q: qty }",
        ),
    ] {
        assert_eq!(def(source, name), text, "{source}");
    }
}

#[test]
fn what_is_refused_says_why_where() {
    for (source, code, at) in [
        // Names are read in order, so no two types can name each other.
        ("type a = b; type b = i32", "name.unknown", "b"),
        ("type a = i32; type a = str", "name.duplicate", "a"),
        ("type a = a", "type.cycle", "a"),
        (
            "type a = tuple { next: a }",
            "type.cycle",
            "tuple { next: a }",
        ),
        ("type a = a[]", "type.cycle", "a[]"),
        (
            "type e = enum { x, y, x(i32) }",
            "type.duplicate_variant",
            "x",
        ),
        (
            "type e = enum { x { a: i32, a: str } }",
            "type.duplicate_attribute",
            "a",
        ),
        ("type e = enum { x(nope) }", "name.unknown", "nope"),
        ("type e<T> = enum { x(T) }", "type.not_yet", "T"),
        ("type q = i32 where self >= 0", "type.not_yet", "self >= 0"),
        ("type q = i32 default q(0)", "type.not_yet", "q(0)"),
        ("type q = i32 derives { ordered }", "type.not_yet", "q"),
        (
            "type d = enum { km(i32 where self >= 0) }",
            "type.not_yet",
            "self >= 0",
        ),
        ("const X = 1", "type.not_yet", "const X = 1"),
    ] {
        let (_, errors) = check(source);
        assert_eq!(errors.last(), Some(&(code, at.to_owned())), "{source}");
    }
}

#[test]
fn the_messages_say_what_to_do() {
    let source = "type a = tuple { next: a }; type a = i32; type a = i32; type e = enum { x, x }";
    let script = parse_script(source).unwrap();
    let messages: Vec<_> = check_script(&script, &mut Catalog::new())
        .iter()
        .map(|e| e.to_string())
        .collect();
    assert_eq!(
        messages,
        [
            "`a` holds itself, and version 1 has no recursive types; \
             a tree is better as a relation, walked with `traverse`",
            "a type named `a` is already declared",
            "the variant `x` appears twice",
        ]
    );
}

#[test]
fn a_refused_declaration_adds_nothing_and_the_script_goes_on() {
    let (catalog, errors) = check("type a = nope; type b = a; type c = i32");
    assert_eq!(
        errors,
        [
            ("name.unknown", "nope".into()),
            ("name.unknown", "a".into())
        ]
    );
    assert!(catalog.ty(&"a".into()).is_none());
    assert!(catalog.ty(&"c".into()).is_some());
}

#[test]
fn following_names_is_bounded_as_the_type_written_out_would_be() {
    // Each type holds the one before twice, so its size about doubles,
    // while each definition stays small (ARCHITECTURE.md).
    let mut source = String::from("type t0 = tuple { a: i8 };");
    let mut k = 0;
    let (catalog, errors) = loop {
        k += 1;
        source += &format!("type t{k} = tuple {{ a: t{}, b: t{} }};", k - 1, k - 1);
        let (catalog, errors) = check(&source);
        if !errors.is_empty() {
            break (catalog, errors);
        }
    };
    assert_eq!(errors, [("type.too_large", format!("t{k}"))]);
    let last = catalog.ty(&format!("t{}", k - 1).as_str().into()).unwrap();
    assert!(last.size <= MAX_TYPE_SIZE && last.size * 2 > MAX_TYPE_SIZE);
    assert!(last.def.size() < 10);
    let t1 = catalog.ty(&"t1".into()).unwrap();
    // Each attribute follows `t0`, a level deeper: 1 + 2 × (1 + 1 + 3).
    assert_eq!((t1.depth, t1.size), (3, 11));

    // A chain of aliases: following each name is a level, so the chain is
    // bounded as a type nested that deep would be.
    let mut source = String::from("type q0 = i8;");
    for k in 1..=MAX_TYPE_DEPTH + 1 {
        source += &format!("type q{k} = q{};", k - 1);
    }
    let (catalog, errors) = check(&source);
    assert_eq!(
        errors,
        [("type.too_deep", format!("q{}", MAX_TYPE_DEPTH + 1))]
    );
    let deepest = catalog
        .ty(&format!("q{MAX_TYPE_DEPTH}").as_str().into())
        .unwrap();
    assert_eq!(deepest.depth, MAX_TYPE_DEPTH);
}

#[test]
fn a_chain_of_enums_is_bounded_in_depth() {
    // Each wraps the one before: the enum, its variant's fields, and the
    // name followed are a level each.
    let mut source = String::from("type e0 = enum { a(i8) };");
    let mut k = 0;
    let (catalog, errors) = loop {
        k += 1;
        source += &format!("type e{k} = enum {{ a(e{}) }};", k - 1);
        let (catalog, errors) = check(&source);
        if !errors.is_empty() {
            break (catalog, errors);
        }
    };
    assert_eq!(errors, [("type.too_deep", format!("e{k}"))]);
    assert_eq!(catalog.ty(&"e0".into()).unwrap().depth, 2);
    assert_eq!(catalog.ty(&"e1".into()).unwrap().depth, 5);
    assert_eq!(k, (MAX_TYPE_DEPTH - 2) / 3 + 1);
}

#[test]
fn an_enum_counts_its_variants() {
    let (catalog, errors) = check("type d = i8; type e = enum { a, b(d, i32), c { x: i32 } }");
    assert_eq!(errors, []);
    let e = catalog.ty(&"e".into()).unwrap();
    // 1, then a: 1; b: 1 + `d`'s 1 + 1 (its name) + 1; c: 1 + a heading
    // of 1 + 1 + 1. The enum is a level, and so are `b`'s and `c`'s
    // fields, and `d` is a level more below `b`'s.
    assert_eq!((e.depth, e.size), (3, 1 + 1 + 4 + 4));
}

#[test]
fn no_type_holds_itself() {
    // Version 1 has no recursive types (§3.5): not in a base type, and
    // not in an enum's variant, positional or named, however deep.
    for (source, at) in [
        ("type a = tuple { next: a }", "tuple { next: a }"),
        ("type a = a[]", "a[]"),
        (
            "type tree = enum { leaf(i32), node { left: tree, right: tree } }",
            "tree",
        ),
        ("type e = enum { a, b(i32, e?) }", "e?"),
        (
            "type e = enum { a(relation { x: e }) }",
            "relation { x: e }",
        ),
    ] {
        let (catalog, errors) = check(source);
        assert_eq!(errors, [("type.cycle", at.to_owned())], "{source}");
        let name = source.split_whitespace().nth(1).unwrap();
        assert!(catalog.ty(&name.into()).is_none(), "{source}");
    }
}
