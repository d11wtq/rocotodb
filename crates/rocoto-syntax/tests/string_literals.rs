// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! String and bytes literals as operands (§2, "Literals"): their values,
//! interpolations, and where an error in one is reported.

mod common;

use common::{parsed, refused};
use rocoto_syntax::ast::{ExprKind, StrPart};
use rocoto_syntax::parse_expr;
use rocoto_syntax::parser::{MAX_DEPTH, ParseErrorKind};

#[test]
fn a_string_is_its_value() {
    for (source, tree) in [
        (r#""""#, "(str)"),
        (r#""abc""#, r#"(str "abc")"#),
        (r#""a\tb\n""#, r#"(str "a\tb\n")"#),
        (r#""\u{61}b""#, r#"(str "ab")"#),
        (r#""say \"hi\" \\ \#{x}""#, r#"(str "say \"hi\" \\ #{x}")"#),
        ("\"two\nlines\"", r#"(str "two\nlines")"#),
        (r#"r"C:\temp""#, r#"(str "C:\\temp")"#),
        (r##"r#"a "b" c"#"##, r#"(str "a \"b\" c")"#),
        (r#"r"""#, "(str)"),
        (r#""°C ✓""#, r#"(str "°C ✓")"#),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn an_interpolation_is_any_expression() {
    for (source, tree) in [
        (r##""#{x}""##, "(str x)"),
        (r##""total: #{n + 1}!""##, r#"(str "total: " (+ n 1) "!")"#),
        (r##""#{a}#{b}""##, "(str a b)"),
        (r##""a#{b}c#{d}""##, r#"(str "a" b "c" d)"#),
        (r##""#{ f(x, "y") }""##, r#"(str (call f x (str "y")))"#),
        (r##""#{"#{x}"}""##, "(str (str x))"),
        (r##""#{ { a: 1 } }""##, "(str (tuple (: a 1)))"),
        (r##""#{s { a }}""##, "(str ({} s a))"),
        (r##""#{not a or b}""##, "(str (or (not a) b))"),
        // An escape between text runs joins them.
        (r#""a\#{b""#, r##"(str "a#{b")"##),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn bytes_are_their_value() {
    for (source, tree) in [
        (r#"b"""#, r#"(bytes "")"#),
        (r#"b"ELF""#, r#"(bytes "ELF")"#),
        (r#"b"\x41\n#{x}""#, r##"(bytes "A\n#{x}")"##),
        (r#"br"\d""#, r#"(bytes "\\d")"#),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
    let ExprKind::Bytes(b) = parse_expr(r#"b"\x7f\xff\0""#).unwrap().into_kind() else {
        panic!()
    };
    assert_eq!(b, [0x7f, 0xff, 0]);
}

#[test]
fn a_literal_is_an_operand_like_any_other() {
    for (source, tree) in [
        (r#""a" + "b""#, r#"(+ (str "a") (str "b"))"#),
        (r#""abc".len()"#, r#"(.len() (str "abc"))"#),
        (r#"-"a""#, r#"(- (str "a"))"#),
        (r#"f("a", b"b")"#, r#"(call f (str "a") (bytes "b"))"#),
        (r#"{ name: "x" }"#, r#"(tuple (: name (str "x")))"#),
    ] {
        assert_eq!(parsed(source), tree, "{source}");
    }
}

#[test]
fn what_is_wrong_is_said_where_it_is() {
    for (source, code, at) in [
        (r##""#{}""##, "syntax.unexpected_token", "}"),
        (r##""#{a b}""##, "syntax.unexpected_token", "b"),
        (r##""#{a"##, "syntax.unterminated_interpolation", ""),
        (r#""abc"#, "syntax.unterminated_string", ""),
        (r#""\q""#, "syntax.invalid_escape", r"\q"),
        (r#""a" "b""#, "syntax.unexpected_token", "\""),
    ] {
        assert_eq!(refused(source), (code, at.into()), "{source}");
    }
    assert_eq!(
        parse_expr(r##""#{a b}""##).unwrap_err().to_string(),
        "expected `}` to close the interpolation"
    );
}

#[test]
fn a_span_runs_from_the_opening_quote_to_the_closing_one() {
    for source in [r#""a#{b}c""#, r#"b"x""#, r###"r#"x"#"###, r#""""#] {
        assert_eq!(parse_expr(source).unwrap().span.text(source), Some(source));
    }
    let source = r#""a#{ b + c }""#;
    let ExprKind::Str(s) = parse_expr(source).unwrap().into_kind() else {
        panic!()
    };
    let StrPart::Interp(e) = &s.parts[1] else {
        panic!()
    };
    assert_eq!(e.span.text(source), Some("b + c"));
}

#[test]
fn an_interpolation_counts_towards_the_depth() {
    // The string is a level, so what it holds may be one less deep.
    let held = |n: usize| format!("\"#{{{}a{}}}\"", "(".repeat(n), ")".repeat(n));
    assert!(parse_expr(&held(MAX_DEPTH - 2)).is_ok());
    let deeper = held(MAX_DEPTH - 1);
    assert_eq!(
        parse_expr(&deeper).unwrap_err().kind,
        ParseErrorKind::TooDeep
    );
}

#[test]
fn interpolations_side_by_side_are_not_nested() {
    // Leaving an interpolation gives its level back.
    let strings = vec![r##""#{a}#{b}""##; 2000].join(", ");
    let e = parse_expr(&format!("f({strings})")).unwrap();
    assert_eq!(e.children().len(), 2001);
}
