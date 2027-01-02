// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types as written, resolved to IR types (§3): the built-in ones, with
//! their arguments, headings, arrays, options and declared types, and
//! what each refuses, with its code and span.

use rocoto_check::{CheckError, resolve_type};
use rocoto_ir::Name;
use rocoto_ir::QualifiedName;
use rocoto_ir::types::{MAX_TYPE_DEPTH, Type};
use rocoto_syntax::parse_type;

/// A scope where `qty` and `app::weapon` are declared.
fn declared(path: &[Name]) -> Option<QualifiedName> {
    let names: Vec<&str> = path.iter().map(|n| n.as_str()).collect();
    matches!(names[..], ["qty"] | ["app", "weapon"] | ["str"])
        .then(|| QualifiedName::new(path.iter().cloned()).unwrap())
}

fn resolve(source: &str) -> Result<Type, CheckError> {
    resolve_type(&parse_type(source).unwrap(), &declared)
}

/// The code, the span's text and the message for a type refused.
fn refused(source: &str) -> (&'static str, String, String) {
    let e = resolve(source).unwrap_err();
    let at = e.span.text(source).unwrap_or_default().to_owned();
    (e.code(), at, e.to_string())
}

#[test]
fn built_in_types_resolve_and_print_as_written() {
    for (source, ir) in [
        ("bool", "bool"),
        ("bytes", "bytes"),
        ("date", "date"),
        ("uuid", "uuid"),
        ("i8", "i8"),
        ("u64", "u64"),
        ("f32", "f32"),
        ("f64", "f64"),
        ("decimal<12, 2>", "decimal<12, 2>"),
        ("decimal<0x4c, 0b0>", "decimal<76, 0>"),
        ("decimal<1_2, 0o2>", "decimal<12, 2>"),
        // §3.1: a time type's precision defaults to 6.
        ("timestamp", "timestamp<6>"),
        ("time<0>", "time<0>"),
        ("duration<9>", "duration<9>"),
        ("option<i32>", "i32?"),
        ("i32?[]", "i32?[]"),
        ("option<i32[]>", "i32[]?"),
        ("tuple {}", "tuple {}"),
        (
            "relation { b: i32, a: tuple { c: date } }",
            "relation { a: tuple { c: date }, b: i32 }",
        ),
    ] {
        assert_eq!(resolve(source).unwrap().to_string(), ir, "{source}");
    }
}

#[test]
fn a_declared_type_is_its_name_and_comes_first() {
    for (source, ir) in [
        ("qty", "qty"),
        ("app::weapon", "app::weapon"),
        ("qty[]", "qty[]"),
        ("relation { w: app::weapon }", "relation { w: app::weapon }"),
    ] {
        assert_eq!(resolve(source).unwrap().to_string(), ir, "{source}");
    }
    // A declared type is found before a built-in one, as §12.1 looks in
    // the namespace before the standard library.
    assert!(matches!(resolve("str").unwrap(), Type::Named(_)));
}

#[test]
fn what_is_refused_says_why_where() {
    for (source, code, at, message) in [
        ("nope", "name.unknown", "nope", "no type is named `nope`"),
        (
            "app::qty",
            "name.unknown",
            "app::qty",
            "no type is named `app::qty`",
        ),
        (
            "relation { a: nope }",
            "name.unknown",
            "nope",
            "no type is named `nope`",
        ),
        (
            "i32<3>",
            "type.arguments",
            "i32<3>",
            "`i32` takes no arguments",
        ),
        (
            "bool<str>",
            "type.arguments",
            "bool<str>",
            "`bool` takes no arguments",
        ),
        (
            "decimal",
            "type.arguments",
            "decimal",
            "`decimal` takes a precision and a scale, as in `decimal<12, 2>`",
        ),
        (
            "decimal<12>",
            "type.arguments",
            "decimal<12>",
            "`decimal` takes a precision and a scale, as in `decimal<12, 2>`",
        ),
        (
            "decimal<12, 2.5>",
            "type.arguments",
            "decimal<12, 2.5>",
            "`decimal` takes a precision and a scale, as in `decimal<12, 2>`",
        ),
        (
            "decimal<-1, 2>",
            "type.arguments",
            "decimal<-1, 2>",
            "`decimal` takes a precision and a scale, as in `decimal<12, 2>`",
        ),
        (
            "decimal<77, 2>",
            "type.arguments",
            "decimal<77, 2>",
            "a decimal holds from 1 to 76 digits, not 77",
        ),
        (
            "decimal<99999999999, 2>",
            "type.arguments",
            "decimal<99999999999, 2>",
            "a decimal holds from 1 to 76 digits, not 4294967295",
        ),
        (
            "timestamp<4>",
            "type.arguments",
            "timestamp<4>",
            "a time precision must be 0, 3, 6 or 9 digits, not 4",
        ),
        (
            "time<3, 3>",
            "type.arguments",
            "time<3, 3>",
            "`time` takes at most a precision, as in `timestamp<3>`",
        ),
        (
            "duration<str>",
            "type.arguments",
            "duration<str>",
            "`duration` takes at most a precision, as in `timestamp<3>`",
        ),
        (
            "option",
            "type.arguments",
            "option",
            "`option` takes one type, as in `option<str>`",
        ),
        (
            "option<1>",
            "type.arguments",
            "option<1>",
            "`option` takes one type, as in `option<str>`",
        ),
        (
            "tuple { a: i32, b: str, a: str }",
            "type.duplicate_attribute",
            "a",
            "the attribute `a` appears twice",
        ),
        (
            "qty<i32>",
            "type.not_yet",
            "qty<i32>",
            "a declared type with type arguments can't be checked yet",
        ),
        (
            "fn(i32) -> i32",
            "type.not_yet",
            "fn(i32) -> i32",
            "a function type can't be checked yet",
        ),
        (
            "relation { a: i32, ...S }",
            "type.not_yet",
            "...S",
            "a shape spread can't be checked yet",
        ),
        // §3.5: a const parameter can be given a constant.
        (
            "decimal<12, SCALE>",
            "type.not_yet",
            "SCALE",
            "a constant as a type argument can't be checked yet",
        ),
        (
            "timestamp<app::P>",
            "type.not_yet",
            "app::P",
            "a constant as a type argument can't be checked yet",
        ),
        // A name that is a type is no constant, and nor is one with
        // arguments, known or not.
        (
            "decimal<12, Missing<i32>>",
            "type.arguments",
            "decimal<12, Missing<i32>>",
            "`decimal` takes a precision and a scale, as in `decimal<12, 2>`",
        ),
        (
            "decimal<12, qty>",
            "type.arguments",
            "decimal<12, qty>",
            "`decimal` takes a precision and a scale, as in `decimal<12, 2>`",
        ),
        (
            "decimal<12, nope[]>",
            "type.arguments",
            "decimal<12, nope[]>",
            "`decimal` takes a precision and a scale, as in `decimal<12, 2>`",
        ),
        (
            "decimal<12, str[]>",
            "type.arguments",
            "decimal<12, str[]>",
            "`decimal` takes a precision and a scale, as in `decimal<12, 2>`",
        ),
    ] {
        let (c, a, m) = refused(source);
        assert_eq!((c, a.as_str(), m.as_str()), (code, at, message), "{source}");
    }
}

#[test]
fn a_duplicate_is_the_second_of_the_two() {
    let source = "tuple { a: i32, a: str }";
    let e = resolve(source).unwrap_err();
    let at = source.rfind("a: str").unwrap();
    assert_eq!(e.span.start(), at);
}

#[test]
fn a_type_past_the_ir_limits_is_refused_at_the_whole_type() {
    // Within the parser's depth, but past the IR's.
    let deep = format!("i32{}", "[]".repeat(MAX_TYPE_DEPTH as usize));
    assert!(resolve(&deep).is_ok());
    let deeper = format!("i32{}", "[]".repeat(MAX_TYPE_DEPTH as usize + 1));
    let (code, at, _) = refused(&deeper);
    assert_eq!((code, at), ("type.too_deep", deeper.clone()));
    let nested = format!(
        "{}i32{}",
        "tuple { a: ".repeat(MAX_TYPE_DEPTH as usize + 1),
        " }".repeat(MAX_TYPE_DEPTH as usize + 1)
    );
    let (code, _, _) = refused(&nested);
    assert_eq!(code, "type.too_deep");
    let options = format!(
        "{}i32{}",
        "option<".repeat(MAX_TYPE_DEPTH as usize + 1),
        ">".repeat(MAX_TYPE_DEPTH as usize + 1)
    );
    let (code, _, _) = refused(&options);
    assert_eq!(code, "type.too_deep");
}

#[test]
fn a_type_too_large_is_refused() {
    // Each attribute costs 2, so this heading is past 2^16.
    let attrs: Vec<String> = (0..1 << 15).map(|i| format!("a{i}: i8")).collect();
    let source = format!("tuple {{ {} }}", attrs.join(", "));
    let (code, at, _) = refused(&source);
    assert_eq!((code, at), ("type.too_large", source.clone()));
}

#[test]
fn built_in_names_are_found_when_nothing_is_declared() {
    let none = |_: &[Name]| -> Option<QualifiedName> { None };
    let ty = parse_type("tuple { s: str, q: qty }").unwrap();
    let e = resolve_type(&ty, &none).unwrap_err();
    assert_eq!(e.code(), "name.unknown");
    assert_eq!(
        resolve_type(&parse_type("str").unwrap(), &none)
            .unwrap()
            .to_string(),
        "str"
    );
}

#[test]
fn an_inferred_type_is_a_lets_to_handle() {
    let ty = rocoto_syntax::ast::Type {
        kind: rocoto_syntax::ast::TypeKind::Inferred,
        span: rocoto_ir::Span::empty(0),
    };
    let e = resolve_type(&ty, &declared).unwrap_err();
    assert_eq!(e.code(), "type.not_yet");
    assert_eq!(
        e.to_string(),
        "`_` other than as a `let`'s type can't be checked yet"
    );
}
