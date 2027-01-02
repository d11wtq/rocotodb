// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Constant declarations checked into the catalog (§9): the value each
//! keeps and its type, the names constants share with relvars, and each
//! refusal's code and span.

use rocoto_check::{Catalog, check_script};
use rocoto_ir::QualifiedName;
use rocoto_ir::values::{ScalarValue, Value};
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

/// The name written as `name`, split at each `::`.
fn name(name: &str) -> QualifiedName {
    QualifiedName::new(name.split("::").map(Into::into)).unwrap()
}

/// The type of the constant `name` that `source` declares.
fn ty(source: &str, n: &str) -> String {
    let (catalog, errors) = check(source);
    assert_eq!(errors, [], "{source}");
    catalog.constant(&name(n)).unwrap().ty().to_string()
}

#[test]
fn a_constant_keeps_its_value_and_type() {
    for (source, n, t) in [
        ("const MAX_MARK: i32 = 100", "MAX_MARK", "i32"),
        // Nothing gives a type, so each literal takes its default.
        ("const LIMIT = 100", "LIMIT", "i64"),
        ("const PRICE = 12.50", "PRICE", "decimal<4, 2>"),
        ("const RATE = 1e-3", "RATE", "f64"),
        ("const ON = true", "ON", "bool"),
        (r#"const GREETING = "hello""#, "GREETING", "str"),
        // A namespace, for a stored one.
        ("stored const app::MAX: u8 = 255", "app::MAX", "u8"),
    ] {
        assert_eq!(ty(source, n), t, "{source}");
    }
    let (catalog, _) = check("const MAX_MARK: i32 = 100");
    let v = catalog.constant(&name("MAX_MARK")).unwrap();
    let Value::Scalar(ScalarValue::Int(i)) = v else {
        panic!("{v:?}");
    };
    assert_eq!(i.get(), 100);
}

#[test]
fn what_is_refused_says_why_where() {
    for (source, code, at) in [
        ("const NAME: str = 100", "type.mismatch", "100"),
        ("const SMALL: u8 = 300", "type.literal_range", "300"),
        ("const Q: nope = 1", "name.unknown", "nope"),
        ("const app::MAX = 1", "name.not_stored", "app::MAX"),
        ("const M = 1; const M = 2", "name.duplicate", "M"),
        // Constants and relvars share names, either way round.
        (
            "let s: relation { a: i32 }; const s = 1",
            "name.duplicate",
            "s",
        ),
        (
            "const s = 1; let s: relation { a: i32 }",
            "name.duplicate",
            "s",
        ),
        // A value that needs working out isn't checked yet.
        ("const M = 1 + 1", "type.not_yet", "1 + 1"),
        (r##"const M = "#{1}""##, "type.not_yet", r##""#{1}""##),
    ] {
        let (_, errors) = check(source);
        assert_eq!(errors, [(code, at.to_owned())], "{source}");
    }
}

#[test]
fn a_constant_can_share_a_types_name() {
    assert_eq!(ty("type M = i32; const M = 1", "M"), "i64");
}

#[test]
fn the_messages_say_what_to_do() {
    let source = "const M = 1; const M = 2; let M: relation { a: i32 }; \
                  let r: relation { a: i32 }; const r = 1";
    let script = parse_script(source).unwrap();
    let messages: Vec<_> = check_script(&script, &mut Catalog::new())
        .iter()
        .map(|e| e.to_string())
        .collect();
    assert_eq!(
        messages,
        [
            "a constant named `M` is already declared",
            "a constant named `M` is already declared",
            "a relvar named `r` is already declared",
        ]
    );
}

#[test]
fn a_refused_constant_adds_nothing() {
    let (catalog, errors) = check("const M: str = 1; const N = 2");
    assert_eq!(errors.len(), 1);
    assert!(catalog.constant(&name("M")).is_none());
    assert!(catalog.constant(&name("N")).is_some());
}
