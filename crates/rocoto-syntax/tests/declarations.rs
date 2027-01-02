// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Declarations (§9): so far `const`, names that are paths (§12.1), a
//! `let` with a type and no value,
//! a relvar's keys and foreign keys, views, and `stored` before a `let`
//! or a `const`, which is a statement only at the top level of a script.

mod common;

use common::{refused, refused_script, script};
use rocoto_syntax::ast::{Stmt, StmtKind};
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
        // `_` is a type to infer, for keys to follow (§9).
        ("let t: _ key { id } = r", "(let t: _ (key id) r)"),
        ("let t: _ = r", "(let t: _ r)"),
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
fn a_view_is_a_let_with_virtual_before_it() {
    for (source, stmts) in [
        (
            "stored virtual let london_suppliers: _ key { sno } = s where city = \"London\"",
            "(stored virtual let london_suppliers: _ (key sno) (where s (= city (str \"London\"))))",
        ),
        (
            "stored virtual let top: _ key { sno } = above(10)",
            "(stored virtual let top: _ (key sno) (call above 10))",
        ),
        ("virtual let v = s", "(virtual let v s)"),
        // Unlike a stored one, a view can be declared in a block.
        (
            "{ virtual let v = s; v }",
            "(; (block (virtual let v s) v))",
        ),
        (
            "virtual let v: R foreign key { a } in t = s",
            "(virtual let v: R (foreign key a in t) s)",
        ),
        // A view's value ends it, so a `return` there is a whole one.
        (
            "virtual let v: _ key { a } = return",
            "(virtual let v: _ (key a) (return))",
        ),
        // `virtual` is a contextual word (§2): a prefix only before `let`.
        ("let virtual = virtual(1)", "(let virtual (call virtual 1))"),
        ("virtual + 1", "(; (+ virtual 1))"),
        ("virtual := 1", "(:= virtual 1)"),
        ("virtual::x", "(; virtual::x)"),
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
        // Keys follow a type.
        ("let t key { a } = r", "syntax.unexpected_token", "key"),
        (
            "let t foreign key { a } in s = r",
            "syntax.unexpected_token",
            "foreign",
        ),
        ("let v = s key { a }", "syntax.unexpected_token", "key"),
        ("const X: R key { a } = 1", "syntax.unexpected_token", "key"),
        ("const X key { a } = 1", "syntax.unexpected_token", "key"),
        // `_` is a whole type, for a value to infer it from.
        ("let t: _", "syntax.unexpected_end", ""),
        ("let t: _ key { a }", "syntax.unexpected_end", ""),
        ("let t: _[] = r", "syntax.unexpected_token", "["),
        ("let t: _? = r", "syntax.unexpected_token", "?"),
        ("let t: R<_> = r", "syntax.unexpected_token", "_"),
        (
            "let t: relation { a: _ } = r",
            "syntax.unexpected_token",
            "_",
        ),
        ("const X: _ = 1", "syntax.unexpected_token", "_"),
        // A view has a value, its definition.
        ("virtual let v: R key { a }", "syntax.unexpected_end", ""),
        ("virtual let v: R;", "syntax.unexpected_token", ";"),
        ("virtual const X = 1", "syntax.unexpected_token", "const"),
        (
            "virtual stored let x = 1",
            "syntax.unexpected_token",
            "stored",
        ),
    ] {
        assert_eq!(refused_script(source), (code, at.into()), "{source}");
    }
    let help = "keys follow a type; write `_` for one inferred from the value, \
                as in `let r: _ key { k } = …`";
    for (source, message) in [
        ("let t: R foreign { a } in s", "expected `key`"),
        ("let t: R foreign key { a } s", "expected `in`"),
        ("let t key { a } = r", help),
        ("virtual let t foreign key { a } in s = r", help),
    ] {
        assert_eq!(
            parse_script(source).unwrap_err().to_string(),
            message,
            "{source}"
        );
    }
}

#[test]
fn a_relvar_spans_from_its_first_word() {
    for source in [
        "let t: R key { a }",
        "let t: R foreign key { a } in app::s",
        "virtual let v: _ key { a } = s",
        "stored virtual let v = s",
        "let t: _ = s",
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
        "let t: _ key { a, b } foreign key { a } in s = x",
    ] {
        assert!(!s.same_shape(&one(other)), "{other}");
        assert!(!one(other).same_shape(&s), "{other}");
    }
    let v = one("virtual let v: _ key { a } = x");
    assert!(v.same_shape(&one("virtual let v: _ key { a } = y")));
    for other in [
        "let v: _ key { a } = x",
        "virtual let v: _ = x",
        "virtual let v: R key { a } = x",
    ] {
        assert!(!v.same_shape(&one(other)), "{other}");
        assert!(!one(other).same_shape(&v), "{other}");
    }
}

#[test]
fn printing_a_declaration_gives_it_back() {
    for (source, text) in [
        (
            "stored virtual let v:_ key{a}=(s where p)",
            "stored virtual let v: _ key { a } = s where p",
        ),
        ("virtual let v = (return)", "virtual let v = return"),
        ("let x = virtual(1)", "let x = virtual(1)"),
        ("stored let app::`x y`: R", "stored let app::`x y`: R"),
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

#[test]
fn each_key_says_where_it_was_written() {
    let source = "let sp: relation { s: i32, p: i32 } key { s, p } foreign key { s } in app::s = r";
    let s = parse_script(source).unwrap();
    let StmtKind::Let(l) = &s.stmts[0].kind else {
        panic!()
    };
    let spans: Vec<_> = l.keys.iter().map(|k| k.span.text(source)).collect();
    assert_eq!(
        spans,
        [Some("key { s, p }"), Some("foreign key { s } in app::s")]
    );
    // A key's span is not part of its shape.
    let one = |source: &str| parse_script(source).unwrap().stmts.remove(0);
    assert!(one("let r: _ key {a} = x").same_shape(&one("let r: _ key { a } = x")));
}
