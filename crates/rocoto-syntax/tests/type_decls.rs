// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Type declarations (§3.2, §3.5): a base type, with a `where`,
//! `derives` and a `default`, and type parameters. Enums come next.

mod common;

use common::{refused_script, script};
use rocoto_syntax::ast::{Stmt, StmtKind};
use rocoto_syntax::parser::MAX_DEPTH;
use rocoto_syntax::{parse_script, print};

#[test]
fn a_type_is_a_base_type_with_a_where_derives_and_a_default() {
    for (source, stmts) in [
        (
            "stored type qty = i32 where self >= 0 derives { ordered, numeric } default qty(0)",
            "(stored type qty i32 (where (>= self 0)) (derives ordered numeric) (default (call qty 0)))",
        ),
        (
            "stored type address = tuple { street: str, postcode: str } \
             where self.postcode.len() = 4",
            "(stored type address (tuple street: str postcode: str) \
             (where (= (.len() (.postcode self)) 4)))",
        ),
        ("type temp_id = i64", "(type temp_id i64)"),
        (
            "type money = decimal<12, 2>",
            "(type money (decimal<> #12 #2))",
        ),
        (
            "type stock = qty derives { discrete }",
            "(type stock qty (derives discrete))",
        ),
        ("type t = i32 derives {}", "(type t i32)"),
        ("type t = i32 default 0", "(type t i32 (default 0))"),
        // A default is a whole expression, clauses and all.
        (
            "type t = i32 default r where p",
            "(type t i32 (default (where r p)))",
        ),
        (
            "stored type shared::email = str",
            "(stored type shared::email str)",
        ),
        (
            "{ type t = i32; t(1) }",
            "(; (block (type t i32) (call t 1)))",
        ),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn a_type_can_take_parameters() {
    for (source, stmts) in [
        (
            "type pair<T> = tuple { left: T, right: T }",
            "(type pair<T> (tuple left: T right: T))",
        ),
        (
            "type bag<T: ordered + numeric, S: shape,> = relation { v: T, ...S }",
            "(type bag<T: ordered + numeric, S: shape> (relation v: T ...S))",
        ),
        ("type none<> = i32", "(type none i32)"),
        // The `>` closes them even where the lexer read `>=`.
        ("type p<T>= T", "(type p<T> T)"),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn type_begins_a_declaration_only_before_a_name_and_then_lt_or_eq() {
    // §2: `type` is a contextual word. An expression can begin with the
    // name `type` and then a clause, but no clause goes on with `<` or
    // `=`.
    for (source, stmts) in [
        ("type + 1", "(; (+ type 1))"),
        ("type", "(; type)"),
        ("type := 1", "(:= type 1)"),
        ("type order by { k }", "(; (order type [k]))"),
        ("type where p", "(; (where type p))"),
        ("let type = type", "(let type type)"),
        ("type type = type", "(type type type)"),
        ("type a::b? = i32", "(type a::b? i32)"),
        ("type `a b` = i32", "(type a b i32)"),
        // `where` is reserved, so it is never a type's name.
        (
            "type derives = i32 derives { default } default derives",
            "(type derives i32 (derives default) (default derives))",
        ),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
}

#[test]
fn a_where_takes_no_clause_so_derives_and_default_follow_it() {
    for (source, stmts) in [
        (
            "type t = i32 where a or b derives { x }",
            "(type t i32 (where (or a b)) (derives x))",
        ),
        (
            "type t = i32 where (r where p) default 1",
            "(type t i32 (where (where r p)) (default 1))",
        ),
        // A `return` takes what follows as its value (§6.3).
        (
            "type t = i32 where return default",
            "(type t i32 (where (return default)))",
        ),
    ] {
        assert_eq!(script(source), stmts, "{source}");
    }
    assert_eq!(
        refused_script("type t = i32 where a where b"),
        ("syntax.unexpected_token", "where".into())
    );
}

#[test]
fn what_a_type_is_missing_is_said_where_it_is_missing() {
    for (source, code, at) in [
        ("type t =", "syntax.unexpected_end", ""),
        ("type t = 1", "syntax.unexpected_token", "1"),
        ("type t<T = i32", "syntax.unexpected_token", "="),
        ("type t<1> = i32", "syntax.unexpected_token", "1"),
        ("type t<T:> = i32", "syntax.unexpected_token", ">"),
        ("type t<T: a +> = i32", "syntax.unexpected_token", ">"),
        ("type t = i32 where", "syntax.unexpected_end", ""),
        ("type t = i32 derives", "syntax.unexpected_end", ""),
        (
            "type t = i32 derives { a + b }",
            "syntax.unexpected_token",
            "+",
        ),
        ("type t = i32 default", "syntax.unexpected_end", ""),
        // In order: `where`, `derives`, `default`.
        (
            "type t = i32 derives { a } where p",
            "syntax.unexpected_token",
            "where",
        ),
        (
            "type t = i32 default 1 derives { a }",
            "syntax.unexpected_token",
            "derives",
        ),
        (
            "{ stored type t = i32; }",
            "syntax.not_at_top_level",
            "stored",
        ),
    ] {
        assert_eq!(refused_script(source), (code, at.into()), "{source}");
    }
}

#[test]
fn printing_a_type_gives_it_back() {
    for (source, text) in [
        (
            "stored type qty=i32 where self>=0 derives{ordered,}default qty(0)",
            "stored type qty = i32 where self >= 0 derives { ordered } default qty(0)",
        ),
        ("type p<T:a+b>=T", "type p<T: a + b> = T"),
        (
            "type t = i32 where (return) default 1",
            "type t = i32 where (return) default 1",
        ),
        ("type t = i32 where (return)", "type t = i32 where return"),
        (
            "type t = i32 where (a where b)",
            "type t = i32 where (a where b)",
        ),
        ("type t = i32 derives {}", "type t = i32"),
    ] {
        let s = parse_script(source).unwrap();
        assert_eq!(print::script(&s), format!("{text};\n"), "{source}");
    }
}

#[test]
fn a_type_spans_from_its_first_word_to_its_last_part() {
    for source in [
        "stored type t = i32",
        "type t<T> = tuple { a: T }",
        "type t = i32 where a + b",
        "type t = i32 derives { a }",
        "type t = i32 default a + b",
    ] {
        let s = parse_script(source).unwrap();
        assert_eq!(s.stmts[0].span.text(source), Some(source), "{source}");
        let StmtKind::Type(t) = &s.stmts[0].kind else {
            panic!()
        };
        assert_eq!(t.name_span.text(source), Some("t"), "{source}");
    }
}

#[test]
fn a_type_is_a_level_above_its_parts() {
    let deep = |k: usize| format!("{}a{}", "(".repeat(k), ")".repeat(k));
    let bound = |form: String| parse_script(&form).map(|_| ()).map_err(|e| e.code());
    for form in ["type t = i32 where X", "type t = i32 default X"] {
        assert_eq!(
            bound(form.replace('X', &deep(MAX_DEPTH - 1))),
            Ok(()),
            "{form}"
        );
        assert_eq!(
            bound(form.replace('X', &deep(MAX_DEPTH))),
            Err("syntax.too_deep"),
            "{form}"
        );
    }
}

#[test]
fn a_type_is_the_same_shape_only_with_the_same_parts() {
    fn one(source: &str) -> Stmt {
        parse_script(source).unwrap().stmts.remove(0)
    }
    let t = one("type t<T: a> = i32 where p derives { d } default x");
    assert!(t.same_shape(&one(
        "type t<T: a> = (i32) where q derives { d, } default y"
    )));
    for other in [
        "stored type t<T: a> = i32 where p derives { d } default x",
        "type u<T: a> = i32 where p derives { d } default x",
        "type t<U: a> = i32 where p derives { d } default x",
        "type t<T: b> = i32 where p derives { d } default x",
        "type t<T> = i32 where p derives { d } default x",
        "type t = i32 where p derives { d } default x",
        "type t<T: a> = i64 where p derives { d } default x",
        "type t<T: a> = i32 derives { d } default x",
        "type t<T: a> = i32 where p derives { e } default x",
        "type t<T: a> = i32 where p default x",
        "type t<T: a> = i32 where p derives { d }",
        "let t = 1",
    ] {
        assert!(!t.same_shape(&one(other)), "{other}");
        assert!(!one(other).same_shape(&t), "{other}");
    }
}
