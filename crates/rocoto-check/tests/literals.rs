// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Literals, checked against the type expected (§2, "Literals"): the
//! type each takes, its default, each refusal's code and message, and
//! what isn't checked yet.

use rocoto_check::check_expr;
use rocoto_ir::expr::ExprKind;
use rocoto_ir::types::Type;
use rocoto_ir::values::{DecimalValue, FloatValue, ScalarValue, Value};
use rocoto_syntax::{parse_expr, parse_type};

/// The type written as `ty`, resolved, with no declared types.
fn ty(ty: &str) -> Type {
    let scope = rocoto_check::Catalog::new();
    rocoto_check::resolve_type(&parse_type(ty).unwrap(), &scope).unwrap()
}

/// `source` checked, expecting `expected` if it isn't empty: its type and
/// its value's text, or the error's code and message.
fn check(source: &str, expected: &str) -> Result<(String, String), (&'static str, String)> {
    let expected = (!expected.is_empty()).then(|| ty(expected));
    let e = parse_expr(source).unwrap();
    match check_expr(&e, expected.as_ref()) {
        Ok(e) => {
            let ExprKind::Value(v) = e.kind() else {
                panic!("{source}: {e:?}");
            };
            assert_eq!(e.span(), rocoto_ir::Span::new(0, source.len()), "{source}");
            Ok((e.ty().to_string(), text(v)))
        }
        Err(err) => Err((err.code(), err.to_string())),
    }
}

/// A scalar's value, as a test can read it.
fn text(v: &Value) -> String {
    let Value::Scalar(s) = v else {
        panic!("{v:?}");
    };
    match s {
        ScalarValue::Int(i) => i.get().to_string(),
        ScalarValue::Decimal(d) => DecimalValue::to_string(d),
        // A whole number with all its digits, else the shortest text
        // that reads back as it.
        ScalarValue::Float(f) => match FloatValue::as_f64(*f) {
            x if x.fract() == 0.0 => format!("{x:.0}"),
            x => x.to_string(),
        },
        ScalarValue::Bool(b) => b.to_string(),
        ScalarValue::Str(s) => format!("{s:?}"),
        ScalarValue::Bytes(b) => format!("{b:?}"),
        other => panic!("{other:?}"),
    }
}

fn ok(ty: &str, value: &str) -> Result<(String, String), (&'static str, String)> {
    Ok((ty.to_owned(), value.to_owned()))
}

#[test]
fn a_literal_takes_the_type_expected() {
    for (source, expected, gives) in [
        // Integers, in every radix, with underscores and a sign.
        ("300", "i32", ok("i32", "300")),
        ("0xff", "u8", ok("u8", "255")),
        ("0o17", "i16", ok("i16", "15")),
        ("0b1010", "u64", ok("u64", "10")),
        ("1_000_000", "i32", ok("i32", "1000000")),
        ("-128", "i8", ok("i8", "-128")),
        (
            "18446744073709551615",
            "u64",
            ok("u64", "18446744073709551615"),
        ),
        // An integer in a decimal, scaled to its scale.
        ("300", "decimal<5, 2>", ok("decimal<5, 2>", "300.00")),
        ("-7", "decimal<1, 0>", ok("decimal<1, 0>", "-7")),
        // And in a float, where it is exact.
        ("300", "f64", ok("f64", "300")),
        ("16777216", "f32", ok("f32", "16777216")),
        ("9007199254740992", "f64", ok("f64", "9007199254740992")),
        // 2^127, past any integer type but exact in a float, and 2^300,
        // past an I256 too.
        (
            "170141183460469231731687303715884105728",
            "f32",
            ok("f32", "170141183460469231731687303715884105728"),
        ),
        (
            "2037035976334486086268445688409378161051468393665936250636140449354381299763336706183397376",
            "f64",
            ok(
                "f64",
                "2037035976334486086268445688409378161051468393665936250636140449354381299763336706183397376",
            ),
        ),
        ("-0", "f64", ok("f64", "0")),
        // A point literal in a decimal, scaled up, or in a float, rounded.
        ("12.50", "decimal<6, 3>", ok("decimal<6, 3>", "12.500")),
        ("-0.5", "decimal<2, 1>", ok("decimal<2, 1>", "-0.5")),
        ("1_000.25", "decimal<6, 2>", ok("decimal<6, 2>", "1000.25")),
        ("12.50", "f64", ok("f64", "12.5")),
        // An f32 is read back through f64, exactly.
        ("0.1", "f32", ok("f32", "0.10000000149011612")),
        ("2.5e-3", "f32", ok("f32", "0.0024999999441206455")),
        ("-1e6", "f64", ok("f64", "-1000000")),
    ] {
        assert_eq!(check(source, expected), gives, "{source} as {expected}");
    }
}

#[test]
fn with_nothing_expected_a_literal_takes_its_default() {
    for (source, gives) in [
        ("5", ok("i64", "5")),
        ("-9223372036854775808", ok("i64", "-9223372036854775808")),
        // The decimal its digits spell.
        ("12.50", ok("decimal<4, 2>", "12.50")),
        ("0.5", ok("decimal<2, 1>", "0.5")),
        ("-100.0", ok("decimal<4, 1>", "-100.0")),
        ("1e6", ok("f64", "1000000")),
        ("true", ok("bool", "true")),
        ("false", ok("bool", "false")),
        (r#""S1""#, ok("str", r#""S1""#)),
        (r#""""#, ok("str", r#""""#)),
        (r#"r"C:\temp""#, ok("str", r#""C:\\temp""#)),
        (r#"b"\x7fE""#, ok("bytes", "[127, 69]")),
    ] {
        assert_eq!(check(source, ""), gives, "{source}");
    }
}

#[test]
fn a_literal_that_does_not_fit_says_so() {
    let refused = |literal: &str, ty: &str| {
        Err((
            "type.literal_range",
            format!("`{literal}` doesn't fit {ty}"),
        ))
    };
    for (source, expected, gives) in [
        ("300", "u8", refused("300", "`u8`")),
        ("-1", "u32", refused("-1", "`u32`")),
        ("128", "i8", refused("128", "`i8`")),
        ("0x1_0000_0000", "u32", refused("0x1_0000_0000", "`u32`")),
        (
            "9223372036854775808",
            "",
            refused("9223372036854775808", "`i64`"),
        ),
        // More digits than any integer holds.
        (&"9".repeat(100), "i64", refused(&"9".repeat(100), "`i64`")),
        // Too many digits before the point, or after it.
        ("1000", "decimal<5, 2>", refused("1000", "`decimal<5, 2>`")),
        (
            "1.234",
            "decimal<6, 2>",
            refused("1.234", "`decimal<6, 2>`"),
        ),
        // Not exact in the float.
        ("16777217", "f32", refused("16777217", "`f32`")),
        (
            "9007199254740993",
            "f64",
            refused("9007199254740993", "`f64`"),
        ),
        // i128::MAX, whose nearest float is 2^127, one more.
        (
            "170141183460469231731687303715884105727",
            "f64",
            refused("170141183460469231731687303715884105727", "`f64`"),
        ),
        ("0xffff_ffff", "f32", refused("0xffff_ffff", "`f32`")),
        // Past the largest float.
        ("1e39", "f32", refused("1e39", "`f32`")),
        ("1e309", "", refused("1e309", "`f64`")),
        // More digits than a decimal may have.
        (
            &format!("0.{}", "1".repeat(76)),
            "",
            refused(&format!("0.{}", "1".repeat(76)), "any decimal type"),
        ),
    ] {
        assert_eq!(check(source, expected), gives, "{source} as {expected}");
    }
}

#[test]
fn a_literal_of_another_type_is_a_mismatch() {
    let mismatch = |expected: &str, found: &str| {
        Err((
            "type.mismatch",
            format!("expected `{expected}`, found `{found}`"),
        ))
    };
    for (source, expected, gives) in [
        ("100", "str", mismatch("str", "i64")),
        ("1.5", "i32", mismatch("i32", "decimal<2, 1>")),
        ("1e3", "decimal<5, 0>", mismatch("decimal<5, 0>", "f64")),
        ("true", "i32", mismatch("i32", "bool")),
        (r#""1""#, "i32", mismatch("i32", "str")),
        (r#"b"1""#, "str", mismatch("str", "bytes")),
        (
            "1",
            "relation { a: i32 }",
            mismatch("relation { a: i32 }", "i64"),
        ),
    ] {
        assert_eq!(check(source, expected), gives, "{source} as {expected}");
    }
}

#[test]
fn what_is_not_yet_checked_says_so() {
    for (source, what) in [
        (r#""n: #{n}""#, "an interpolated string"),
        ("n", "this expression"),
        ("1 + 2", "this expression"),
    ] {
        let err = check_expr(&parse_expr(source).unwrap(), None).unwrap_err();
        assert_eq!(
            (err.code(), err.to_string()),
            ("type.not_yet", format!("{what} can't be checked yet")),
            "{source}"
        );
    }
}
