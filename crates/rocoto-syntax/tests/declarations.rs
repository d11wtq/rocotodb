// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Declarations (§9): so far `const`, names that are paths (§12.1), a
//! `let` with a type and no value,
//! a relvar's keys and foreign keys, views, and `stored` before a `let`
//! or a `const`, which is a statement only at the top level of a script.

mod common;

use common::{refused, refused_script, script};
use rocoto_syntax::ast::{Stmt, StmtKind};
use rocoto_syntax::parser::MAX_DEPTH;
use rocoto_syntax::{parse_expr, parse_script, print};

#[test]
fn a_constant_is_declared_as_a_variable_is() {
    for (source, stmts) in [
        ("const MAX_MARK: i32 = 100", "(const MAX_MARK: i32 100)"),
        ("const N = 1; N + 1", "(const N 1) (; (+ N 1))"),
        (
            "const ORIGIN: tuple { x: i32 } = { x: 0 }",
            "(const ORIGIN: (tuple x: i32) (tuple (: x 0)))",
        ),
        ("const `max mark` = 1", "(const max mark 1)"),
        // A block's `const` is local to it.
        ("{ const N = 1; N }", "(; (block (const N 1) N))"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn stored_puts_a_declaration_in_the_catalog() {
    for (source, stmts) in [
        (
            "stored let order_count: i64 = 0",
            "(stored let order_count: i64 0)",
        ),
        ("stored const MAX_TAGS = 100", "(stored const MAX_TAGS 100)"),
        (
            "stored let a = 1; let b = 2; stored const C = 3",
            "(stored let a 1) (let b 2) (stored const C 3)",
        ),
        // `stored` is a contextual word (§2): a name, but before `let` or
        // `const`.
        ("stored + 1", "(; (+ stored 1))"),
        ("let stored = stored", "(let stored stored)"),
        ("stored := 1", "(:= stored 1)"),
        ("`stored`", "(; stored)"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn a_stored_declaration_goes_only_at_the_top_level() {
    // §9: anything declared in a block or a body is local to it, and a
    // stored object outlives them.
    for source in [
        "{ stored let x = 1; x }",
        "if a { stored const X = 1; }",
        "f(|t| { stored let x = t; x })",
        "while a { { stored let x = 1; } }",
        "let y = { stored let x = 1; x }",
    ] {
        assert_eq!(
            refused_script(source),
            ("syntax.not_at_top_level", "stored".into()),
            "{source}"
        );
    }
    assert_eq!(
        refused("{ stored let x = 1; x }"),
        ("syntax.not_at_top_level", "stored".into())
    );
    assert_eq!(
        parse_expr("{ stored const X = 1; X }")
            .unwrap_err()
            .to_string(),
        "a `stored` statement goes only at the top level of a script, not in a block or a body"
    );
}

#[test]
fn a_let_with_a_type_can_leave_out_its_value() {
    // §9: a relvar starts empty, and a sequence at its start.
    for (source, stmts) in [
        (
            "stored let order_ids: sequence<i64>;",
            "(stored let order_ids: (sequence<> i64))",
        ),
        ("let n: i32", "(let n: i32)"),
        ("let n: i32; n", "(let n: i32) (; n)"),
        ("{ let n: i32; n }", "(; (block (let n: i32) n))"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
    for (source, code, at) in [
        // A `let` with no type, and a constant, need a value.
        ("let n;", "syntax.unexpected_token", ";"),
        ("let n", "syntax.unexpected_end", ""),
        ("const N: i32;", "syntax.unexpected_token", ";"),
        ("stored const N: i32", "syntax.unexpected_end", ""),
        ("let n: i32 1", "syntax.unexpected_token", "1"),
        ("{ let n: i32 }", "syntax.unexpected_token", "}"),
    ] {
        assert_eq!(refused_script(source), (code, at.into()), "{source}");
    }
    assert_eq!(
        parse_script("let n;").unwrap_err().to_string(),
        "expected `=`"
    );
}

#[test]
fn what_a_declaration_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("const", "syntax.unexpected_end", ""),
        ("const N", "syntax.unexpected_end", ""),
        ("const N: = 1", "syntax.unexpected_token", "="),
        ("const N = ", "syntax.unexpected_end", ""),
        ("const 1 = 1", "syntax.unexpected_token", "1"),
        ("const a:: = 1", "syntax.unexpected_token", "="),
        ("let ::a = 1", "syntax.unexpected_token", "::"),
        ("let a::1 = 1", "syntax.unexpected_token", "1"),
        ("stored let", "syntax.unexpected_end", ""),
        (
            "stored stored let x = 1",
            "syntax.unexpected_token",
            "stored",
        ),
        ("stored x = 1", "syntax.unexpected_token", "x"),
        (
            "let x = 1 stored const y = 2",
            "syntax.unexpected_token",
            "stored",
        ),
        (
            "const N = 1 const M = 2",
            "syntax.unexpected_token",
            "const",
        ),
        ("{ const N = 1 }", "syntax.unexpected_token", "}"),
    ] {
        assert_eq!(refused_script(source), (code, at.into()), "{source}");
    }
}

#[test]
fn a_declaration_spans_from_its_first_word() {
    for source in [
        "stored const N: i32 = 1 + 2",
        "const N = 1 + 2",
        "stored let x = 1",
        "stored let ids: sequence<i64>",
        "let n: (i32)",
    ] {
        let s = parse_script(source).unwrap();
        assert_eq!(s.stmts[0].span.text(source), Some(source), "{source}");
    }
}

#[test]
fn a_declaration_is_the_same_shape_only_with_the_same_word_name_and_type() {
    fn one(source: &str) -> Stmt {
        parse_script(source).unwrap().stmts.remove(0)
    }
    assert!(one("let x: i32").same_shape(&one("let x: i32")));
    assert!(!one("let x: i32").same_shape(&one("let x: i32 = 1")));
    assert!(!one("let x: i32 = 1").same_shape(&one("let x: i32")));
    for source in ["let x: i32 = 1", "const X: i32 = 1"] {
        let s = one(source);
        assert!(
            s.same_shape(&one(&source.replace("= 1", "= 2"))),
            "{source}"
        );
        let stored = format!("stored {source}");
        assert!(one(&stored).same_shape(&one(&stored)), "{source}");
        for other in [
            stored.clone(),
            source.replace(": i32", ""),
            source.replace("i32", "i64"),
            source.replace('x', "y").replace('X', "Y"),
        ] {
            assert!(!s.same_shape(&one(&other)), "{source} against {other}");
            assert!(!one(&other).same_shape(&s), "{other} against {source}");
        }
    }
    assert!(!one("let x = 1").same_shape(&one("const x = 1")));
}

#[test]
fn a_relvar_declares_its_keys_after_its_type() {
    for (source, stmts) in [
        (
            "stored let sp: relation { sno: sno, pno: pno } key { sno, pno } \
             foreign key { sno } in s foreign key { pno } in p = r",
            "(stored let sp: (relation sno: sno pno: pno) (key sno pno) \
             (foreign key sno in s) (foreign key pno in p) r)",
        ),
        // §9: the value is optional, and the relvar starts empty.
        ("let t: R key { id }", "(let t: R (key id))"),
        (
            "let t: R key { a } key { b, c, }",
            "(let t: R (key a) (key b c))",
        ),
        // At most one tuple.
        ("let t: R key {}", "(let t: R (key))"),
        (
            "let t: R foreign key { role } in sys::roles",
            "(let t: R (foreign key role in sys::roles))",
        ),
        ("let t key { id } = r", "(let t (key id) r)"),
        // The words are contextual (§2).
        (
            "let key: key key { key } foreign key { in } in foreign",
            "(let key: key (key key) (foreign key in in foreign))",
        ),
        ("let foreign = key + in", "(let foreign (+ key in))"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn a_view_declares_its_keys_after_its_expression() {
    for (source, stmts) in [
        (
            "stored let london_suppliers = virtual (s where city = \"London\") key { sno }",
            "(stored let london_suppliers (virtual (where s (= city (str \"London\")))) (key sno))",
        ),
        (
            "stored let top = virtual above(10) key { sno }",
            "(stored let top (virtual (call above 10)) (key sno))",
        ),
        // A view's expression is a whole one, clauses and all, and ends
        // where its keys begin.
        (
            "let v = virtual s where p key { a }",
            "(let v (virtual (where s p)) (key a))",
        ),
        ("let v = virtual s", "(let v (virtual s))"),
        (
            "let v: R = virtual s foreign key { a } in t",
            "(let v: R (virtual s) (foreign key a in t))",
        ),
        // A `return` takes what follows as its value (§6.3).
        (
            "let v = virtual return key { a }",
            "(let v (virtual (return ({} key a))))",
        ),
        (
            "let v = virtual (return) key { a }",
            "(let v (virtual (return)) (key a))",
        ),
        // `virtual` at the start of a value is the view's, but for a longer
        // name that begins with it.
        ("let v = virtual virtual", "(let v (virtual virtual))"),
        ("let x = (virtual)(1)", "(let x (call virtual 1))"),
        ("let x = `virtual`", "(let x virtual)"),
        ("let x = virtual::y", "(let x virtual::y)"),
        ("let x = virtual? + 1", "(let x (+ virtual? 1))"),
        ("let x = virtual!(1)", "(let x (call virtual! 1))"),
        ("let x = 1 + virtual", "(let x (+ 1 virtual))"),
        ("const X = virtual(1)", "(const X (call virtual 1))"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn what_a_key_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("let t: R key", "syntax.unexpected_end", ""),
        ("let t: R key a", "syntax.unexpected_token", "a"),
        ("let t: R key { a + b }", "syntax.unexpected_token", "+"),
        (
            "let t: R foreign { a } in s",
            "syntax.unexpected_token",
            "{",
        ),
        ("let t: R foreign key { a }", "syntax.unexpected_end", ""),
        (
            "let t: R foreign key { a } s",
            "syntax.unexpected_token",
            "s",
        ),
        (
            "let t: R foreign key { a } in 1",
            "syntax.unexpected_token",
            "1",
        ),
        ("let t: R key { a } in s", "syntax.unexpected_token", "in"),
        // A `let` with no type still needs a value.
        ("let t key { a }", "syntax.unexpected_end", ""),
        ("let v = virtual", "syntax.unexpected_end", ""),
        ("let v = virtual;", "syntax.unexpected_token", ";"),
        // A `?` or a `!` is part of the name only directly after it.
        ("let x = virtual ? + 1", "syntax.unexpected_token", "?"),
        ("let x = virtual ?? 1", "syntax.unexpected_token", "??"),
        (
            "let v: R key { a } = virtual s",
            "syntax.unexpected_token",
            "virtual",
        ),
        ("let v = s key { a }", "syntax.unexpected_token", "key"),
        ("const X: R key { a } = 1", "syntax.unexpected_token", "key"),
    ] {
        assert_eq!(refused_script(source), (code, at.into()), "{source}");
    }
    for (source, message) in [
        ("let t: R foreign { a } in s", "expected `key`"),
        ("let t: R foreign key { a } s", "expected `in`"),
        (
            "let v: R key { a } = virtual s",
            "a view's keys go after its expression, as in `let v = virtual r key { k }`",
        ),
    ] {
        assert_eq!(
            parse_script(source).unwrap_err().to_string(),
            message,
            "{source}"
        );
    }
}

#[test]
fn a_relvar_spans_to_its_last_key() {
    for source in [
        "let t: R key { a }",
        "let t: R foreign key { a } in app::s",
        "let v = virtual s key { a }",
        "let v = virtual s foreign key { a } in t",
    ] {
        let s = parse_script(source).unwrap();
        assert_eq!(s.stmts[0].span.text(source), Some(source), "{source}");
    }
}

#[test]
fn a_relvar_is_the_same_shape_only_with_the_same_keys() {
    fn one(source: &str) -> Stmt {
        parse_script(source).unwrap().stmts.remove(0)
    }
    let s = one("let t: R key { a, b } foreign key { a } in s = x");
    assert!(s.same_shape(&one("let t: R key { a, b, } foreign key { a } in s = y")));
    for other in [
        "let t: R key { a } foreign key { a } in s = x",
        "let t: R key { a, c } foreign key { a } in s = x",
        "let t: R key { a, b } key { a } = x",
        "let t: R key { a, b } foreign key { a } in u = x",
        "let t: R key { a, b } foreign key { a } in s::t = x",
        "let t: R key { a, b } = x",
        "let t: R foreign key { a } in s key { a, b } = x",
    ] {
        assert!(!s.same_shape(&one(other)), "{other}");
        assert!(!one(other).same_shape(&s), "{other}");
    }
    let v = one("let v = virtual x key { a }");
    assert!(v.same_shape(&one("let v = virtual y key { a }")));
    assert!(!v.same_shape(&one("let v = x")));
    assert!(!one("let v = x").same_shape(&v));
    assert!(!v.same_shape(&one("let v = virtual x")));
    assert!(!one("let v = virtual x").same_shape(&one("let v = x")));
    assert!(!one("let v = x").same_shape(&one("let v = virtual x")));
}

#[test]
fn printing_a_declaration_keeps_what_each_word_is() {
    for (source, text) in [
        (
            "let v = virtual (return) key { a }",
            "let v = virtual (return) key { a }",
        ),
        ("let v = virtual (return)", "let v = virtual return"),
        (
            "let v = virtual (s where p) key { a }",
            "let v = virtual s where p key { a }",
        ),
        ("let x = (virtual)(1)", "let x = `virtual`(1)"),
        ("let x = (virtual) + 1", "let x = `virtual` + 1"),
        ("let x = (virtual) ?? 1", "let x = `virtual` ?? 1"),
        ("let x = `virtual`", "let x = `virtual`"),
        ("let x = (virtual.f)", "let x = `virtual`.f"),
        ("let x = virtual::y", "let x = virtual::y"),
        ("stored let app::`x y`: R", "stored let app::`x y`: R"),
        ("let x = virtual? + 1", "let x = virtual? + 1"),
        ("let x = 1 + virtual", "let x = 1 + virtual"),
        ("let v = virtual virtual", "let v = virtual virtual"),
        ("const X = virtual(1)", "const X = virtual(1)"),
        ("let t: R key { }", "let t: R key {}"),
        (
            "let t:R key{a,}foreign key{b}in `x y`",
            "let t: R key { a } foreign key { b } in `x y`",
        ),
    ] {
        let s = parse_script(source).unwrap();
        assert_eq!(print::script(&s), format!("{text};\n"), "{source}");
    }
}

#[test]
fn quoting_a_leading_virtual_adds_no_level() {
    // §6.3: parentheses are a level, so a value at the limit that begins
    // with the name `virtual` prints it quoted.
    let chain = " + a".repeat(MAX_DEPTH - 1);
    let source = format!("let x = `virtual`{chain}");
    let s = parse_script(&source).unwrap();
    assert!(parse_script(&format!("let x = (virtual){chain}")).is_err());
    let text = print::script(&s);
    assert_eq!(text, format!("{source};\n"));
    assert!(parse_script(&text).is_ok());
}

#[test]
fn a_declared_name_can_be_a_path_in_a_namespace() {
    // §12.1: a path names an object in a namespace.
    for (source, stmts) in [
        (
            "stored let app::users: relation { id: uuid } key { id }",
            "(stored let app::users: (relation id: uuid) (key id))",
        ),
        (
            "stored const app::limits::MAX = 1",
            "(stored const app::limits::MAX 1)",
        ),
        ("let `my app`::x = 1", "(let my app::x 1)"),
        // Only a stored object is in a namespace, which is for the checker.
        ("let a::b = 1", "(let a::b 1)"),
        ("let a::b? = 1", "(let a::b? 1)"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
    let source = "stored let app::users = r";
    let s = parse_script(source).unwrap();
    let StmtKind::Let(l) = &s.stmts[0].kind else {
        panic!()
    };
    assert_eq!(l.name_span.text(source), Some("app::users"));
    fn one(source: &str) -> Stmt {
        parse_script(source).unwrap().stmts.remove(0)
    }
    assert!(one("let a::b = 1").same_shape(&one("let a::b = 2")));
    assert!(!one("let a::b = 1").same_shape(&one("let a::c = 1")));
    assert!(!one("let a::b = 1").same_shape(&one("let b = 1")));
    assert!(!one("const a::b = 1").same_shape(&one("const b = 1")));
}
