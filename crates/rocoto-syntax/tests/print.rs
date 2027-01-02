// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The printer: printing then parsing gives the same tree, with the
//! fewest parentheses that keep its shape (§6.3).

mod common;

use common::{same, sexp};
use proptest::prelude::*;
use rocoto_ir::{Name, Span};
use rocoto_syntax::ast::{
    Arm, Arrow, Assign, BinaryOp, Block, BraceForm, Branch, Call, Clause, ClauseKind, Closure,
    ClosureParam, Const, Entry, Expr, ExprKind, Field, FieldPattern, Fields, For, Group, Heading,
    HeadingEntry, Ident, If, Index, Key, Let, Match, MethodCall, NamedField, Number, NumberKind,
    Order, Path, Pattern, PatternKind, Rest, Script, ShapeSpread, SortKey, Spread, Stmt, StmtKind,
    Str, StrPart, Tuple, Type, TypeArg, TypeBody, TypeDecl, TypeKind, TypeParam, UnaryOp, Variant,
    VariantField, VariantFields, While,
};
use rocoto_syntax::lexer::{Punct, Radix, TokenKind};
use rocoto_syntax::parser::MAX_DEPTH;
use rocoto_syntax::{lex, parse_expr, parse_pattern, parse_script, parse_type, print};

fn reprinted(source: &str) -> String {
    print::expr(&parse_expr(source).unwrap_or_else(|e| panic!("{source:?}: {e}")))
}

#[test]
fn parentheses_are_written_only_where_the_tree_needs_them() {
    for (source, printed) in [
        ("((a))", "a"),
        ("(a + b) * c", "(a + b) * c"),
        ("a + (b * c)", "a + b * c"),
        ("(a - b) - c", "a - b - c"),
        ("a - (b - c)", "a - (b - c)"),
        ("(a ?? b) ?? c", "(a ?? b) ?? c"),
        ("a ?? (b ?? c)", "a ?? b ?? c"),
        ("(a < b) = c", "(a < b) = c"),
        ("a = (b < c)", "a = (b < c)"),
        ("(1..2)..3", "(1..2)..3"),
        ("a .. -1", "a..-1"),
        ("1.5 ..< n ?? 10", "1.5..<n ?? 10"),
        ("(a or b) and c", "(a or b) and c"),
        ("a or (b and c)", "a or b and c"),
        ("not (a = b)", "not a = b"),
        ("(not a) and b", "not a and b"),
        ("a = (not b)", "a = (not b)"),
        ("a and (not b)", "a and not b"),
        ("not (not a)", "not not a"),
        ("-(a + b)", "-(a + b)"),
        ("(-a) * b", "-a * b"),
        ("-(not a)", "-(not a)"),
        ("- (- a)", "--a"),
        ("- -1", "--1"),
        ("- 1", "- 1"),
        ("-(1)", "- 1"),
        ("a*-b", "a * -b"),
        ("(a left join b) full join c", "a left join b full join c"),
        ("a join (b compose c)", "a join (b compose c)"),
        ("$p+self", "$p + self"),
        (
            "`a b` :: `where` + type + empty?",
            "`a b`::`where` + type + empty?",
        ),
        ("(a + b).c", "(a + b).c"),
        ("(a.b).c", "a.b.c"),
        ("(-x).abs()", "(-x).abs()"),
        ("-(x.abs())", "-x.abs()"),
        ("(-1).abs()", "-1.abs()"),
        ("(- 1).abs()", "(- 1).abs()"),
        ("(not a).b", "(not a).b"),
        ("f ( a , (b) , )", "f(a, b)"),
        ("x . `where` ( )", "x.`where`()"),
        ("(t.f)(x)", "(t.f)(x)"),
        ("t.f(x)", "t.f(x)"),
        ("(t.f(x))(y)", "t.f(x)(y)"),
        ("(f(a))[(i + 1)]", "f(a)[i + 1]"),
        ("(a..b)[0]", "(a..b)[0]"),
        ("1 . e5", "1.e5"),
        ("-(0x7f(a))", "- 0x7f(a)"),
        ("-(1.abs().b[0])", "- 1.abs().b[0]"),
        ("-((1).abs())", "- 1.abs()"),
        // A literal inside parentheses is apart from the `-`.
        ("-(1 + 2)", "-(1 + 2)"),
        ("-(1 + 2).a", "-(1 + 2).a"),
        // A block begins a statement only where it is not in parentheses.
        ("{ (({ a; }) or b) and c }", "{ ({ a; } or b) and c }"),
        ("{ ({ a; }) + b }", "{ ({ a; }) + b }"),
        ("{ (({ a; }) + b) }", "{ ({ a; }) + b }"),
        ("{ (({ a; }) + b) * c }", "{ ({ a; } + b) * c }"),
        ("{ ({ ({ a; }) + b; }) - c }", "{ ({ ({ a; }) + b; }) - c }"),
        ("{ ({ a; }).f }", "{ ({ a; }).f }"),
        // A statement that begins with a block, then a clause.
        ("{ ({ a; }) where p }", "{ ({ a; }) where p }"),
        (
            "{ (({ a; }) order by { k }) { b } }",
            "{ ({ a; }) order by { k } { b } }",
        ),
        ("-((-1).abs())", "--1.abs()"),
        ("-((a + 1).abs())", "-(a + 1).abs()"),
        ("-((1.a)())", "-(1.a)()"),
        ("s{sno,city:c,}", "s { sno, city: c }"),
        ("(s join sp) { qty }", "(s join sp) { qty }"),
        ("s join (sp { qty })", "s join sp { qty }"),
        ("(t { a }).a", "t { a }.a"),
        ("(-t) { a }", "(-t) { a }"),
        ("-(1 { a })", "- 1 { a }"),
        ("s { }", "s {}"),
        ("tuple { a: 1 }", "{ a: 1 }"),
        ("tuple{}", "{}"),
        ("{ a } { b }", "{ a } { b }"),
        ("`tuple` { a }", "`tuple` { a }"),
        ("(tuple) { a }", "`tuple` { a }"),
        ("{ ...{ a }, b: { } }", "{ ...{ a }, b: {} }"),
        (
            "t { `where`, `a b`: 1, ready? }",
            "t { `where`, `a b`: 1, ready? }",
        ),
        (
            "t { ..., ...t, ...(t), ...t.u, ...-t }",
            "t { ..., ...t, ...t, ...t.u, ...-t }",
        ),
        (
            "t { ...(a ?? b), ...(not a) }",
            "t { ...(a ?? b), ...(not a) }",
        ),
        (
            "t { ...except{a,}, ...s except {b} }",
            "t { ... except { a }, ...s except { b } }",
        ),
        ("t { ...`except` { a } }", "t { ...`except` { a } }"),
        ("t { ...(except { a }).b }", "t { ...`except` { a }.b }"),
        (
            "t { ...(except { a } ?? b) }",
            "t { ...(except { a } ?? b) }",
        ),
        (
            "t { ...except, ...except.a }",
            "t { ...except, ...except.a }",
        ),
        ("t { ... except {} }", "t { ... }"),
        ("t { ...((except {}).a)().a }", "t { ...(except {}.a)().a }"),
        ("t { ...(except.a) { b } }", "t { ...except.a { b } }"),
        (
            "t { ...`except` { except } }",
            "t { ...`except` { except } }",
        ),
        ("t { ...(except { a })[0] }", "t { ...`except` { a }[0] }"),
        ("t { ...(except { a }).f() }", "t { ...`except` { a }.f() }"),
        ("t { ...(except { a })(x) }", "t { ...`except` { a }(x) }"),
        (
            "t { ...(except { a }) { b } }",
            "t { ...`except` { a } { b } }",
        ),
        (r#"r"a\b""#, r#""a\\b""#),
        (r##"r#"say "hi""#"##, r#""say \"hi\"""#),
        (r#""a\#{b} \u{202E}\u{7}#""#, r#""a\#{b} \u{202e}\u{7}#""#),
        ("\"tab\there\nand\r\0\"", r#""tab\there\nand\r\0""#),
        (r##""#{ x }#{"#{y}"}""##, r##""#{x}#{"#{y}"}""##),
        (r##""#{{ a }}""##, r##""#{{ a }}""##),
        (r###""##{x}""###, r###""##{x}""###),
        (r#"br"\d""#, r#"b"\\d""#),
        (r#"b"\x7f\"\x41\n\x00\r\t""#, r#"b"\x7f\"A\n\0\r\t""#),
        (r#""é ✓".len()"#, r#""é ✓".len()"#),
        // A body is a block, so its name alone needs no parentheses.
        (
            "if a{b}else if c{d}else{e}",
            "if a { b } else if c { d } else { e }",
        ),
        ("while a{b;}", "while a { b; }"),
        // In a head, what would write a `{` at its level is in parentheses,
        // and only that (§6.1).
        ("if (t { b }) = k { c }", "if (t { b }) = k { c }"),
        ("if (t { b }).ok { c }", "if (t { b }).ok { c }"),
        ("if ({ a }) = k { c }", "if ({ a }) = k { c }"),
        ("if ({ a; }) { c }", "if ({ a; }) { c }"),
        ("if (tuple { a }) { c }", "if ({ a }) { c }"),
        ("if f({ a }) { c }", "if f({ a }) { c }"),
        ("if a[(t { b })] { c }", "if a[t { b }] { c }"),
        ("if \"#{ (t { b }) }\" { c }", "if \"#{t { b }}\" { c }"),
        ("if (a + (t { b })) { c }", "if a + (t { b }) { c }"),
        (
            "if (if a { b } else { c }) { d }",
            "if if a { b } else { c } { d }",
        ),
        (
            "if a { t { b } } else { u { c } }",
            "if a { t { b } } else { u { c } }",
        ),
        ("while (t { b }) = k { c }", "while (t { b }) = k { c }"),
        // After an `if` in a head, the head goes on.
        (
            "if (if a { b } else { c }) = (t { d }) { e }",
            "if if a { b } else { c } = (t { d }) { e }",
        ),
        // An `if` or `while` begins a statement only where it is not in
        // parentheses, as a block does.
        ("{ (if a { b }) - 1 }", "{ (if a { b }) - 1 }"),
        ("{ (while a { b; }).f }", "{ (while a { b; }).f }"),
        ("{ x - if a { b } }", "{ x - if a { b } }"),
        ("(if a { b }) - 1", "if a { b } - 1"),
        // `is` is a comparison, whose pattern reaches as far as it can.
        ("(x is a) and b", "x is a and b"),
        ("(x is a) = b", "(x is a) = b"),
        ("(a = b) is c", "(a = b) is c"),
        ("(a + b) is c", "a + b is c"),
        ("-(x is a)", "-(x is a)"),
        ("not (x is a)", "not x is a"),
        ("(x is a).f", "(x is a).f"),
        ("{ ({ a; }) is b }", "{ ({ a; }) is b }"),
        // In a head, named fields are in parentheses, and only they.
        ("(x is a) - 1", "(x is a) - 1"),
        // A match's arms are on one line, with commas between them.
        (
            "match x{a=>{b;}c where d=>e,}",
            "match x { a => { b; }, c where d => e }",
        ),
        ("match x{}", "match x {}"),
        ("match (t { a }) { _ => 1 }", "match (t { a }) { _ => 1 }"),
        ("match x { w { a } => 1 }", "match x { w { a } => 1 }"),
        ("match x { _ => { a } }", "match x { _ => { a } }"),
        ("match x { _ => { (a) } }", "match x { _ => { (a) } }"),
        // A body that begins with a block is in parentheses where it goes
        // on, as a statement's is.
        (
            "match x { _ => (if a { b }) - 1 }",
            "match x { _ => (if a { b }) - 1 }",
        ),
        ("match x { _ => ({ a; }).f }", "match x { _ => ({ a; }).f }"),
        (
            "match x { _ => 1 - (if a { b }) }",
            "match x { _ => 1 - if a { b } }",
        ),
        ("(match x { _ => 1 }) - 1", "match x { _ => 1 } - 1"),
        // A `return`'s value reaches to the right, so one that something
        // follows is in parentheses, and only that one (§6.3).
        ("(return a) + b", "(return a) + b"),
        ("a + (return b)", "a + return b"),
        ("(a * return b) + c", "a * (return b) + c"),
        ("(a + return b) * c", "(a + return b) * c"),
        ("(- return a) + b", "-(return a) + b"),
        ("(not return a) and b", "not (return a) and b"),
        ("(return a) is p", "(return a) is p"),
        ("(a + return b) is p", "a + (return b) is p"),
        ("(return a).f", "(return a).f"),
        ("f((return a))", "f(return a)"),
        ("(return (a + b))", "return a + b"),
        ("(return a) ?? b", "(return a) ?? b"),
        ("a ?? (return b)", "a ?? return b"),
        // A bare one only where the token after it could begin a value.
        ("(return) + 1", "return + 1"),
        ("(return) - 1", "(return) - 1"),
        ("(return) join a", "(return) join a"),
        ("(a + return) - 1", "a + (return) - 1"),
        ("(return) is _", "return is _"),
        ("(return).f", "(return).f"),
        ("(break) - 1", "break - 1"),
        ("(continue).f", "(continue).f"),
        ("-(break)", "-break"),
        // A closure's body reaches to the right, as a `return`'s value
        // does, and its parameters are in no head.
        ("(|x| x) + 1", "(|x| x) + 1"),
        ("a + (|x| x)", "a + |x| x"),
        ("(a * |x| x) + 1", "a * (|x| x) + 1"),
        ("(|x| x)(1)", "(|x| x)(1)"),
        ("(return) | a", "(return) | a"),
        ("{ ...(|x| x) except { a } }", "{ ...|x| x except { a } }"),
        ("|(a | b), c: (i32)| (d)", "|(a | b), c: i32| d"),
        ("|| 0", "|| 0"),
        // A clause groups from the left, and binds more loosely than any
        // operator, but not than a `return` or a closure (§6.3).
        ("(r where a) where b", "r where a where b"),
        ("r where (a where b)", "r where (a where b)"),
        ("(r where p) + 1", "(r where p) + 1"),
        ("a + (r where p)", "a + (r where p)"),
        ("(a + b) where (c or d)", "a + b where c or d"),
        ("(return r) where p", "(return r) where p"),
        ("(|x| x) where p", "(|x| x) where p"),
        ("r where (return (s where p))", "r where return s where p"),
        ("(r where (return a)) where b", "r where (return a) where b"),
        (
            "(r where a + (return b)) where c",
            "r where a + (return b) where c",
        ),
        ("-(r where p)", "-(r where p)"),
        ("(r where p).f", "(r where p).f"),
        ("(return) where p", "return where p"),
        (
            "match x { n where (a where b) => c }",
            "match x { n where (a where b) => c }",
        ),
        (
            "match x { n where (return a where b) => c }",
            "match x { n where return a where b => c }",
        ),
        ("f((r where p))", "f(r where p)"),
        ("if (r where p) { a }", "if r where p { a }"),
        ("if r where (t { a }) { b }", "if r where (t { a }) { b }"),
        // A bare `return` would take `order` or `limit` as its value.
        ("(return) order by { k }", "(return) order by { k }"),
        (
            "(r where (return)) order by { k }",
            "r where (return) order by { k }",
        ),
        (
            "r order by { k } offset (return) limit 1",
            "r order by { k } offset (return) limit 1",
        ),
        (
            "r order by { k } offset (a + (return)) limit 1",
            "r order by { k } offset a + (return) limit 1",
        ),
        (
            "r order by { k } offset (return)",
            "r order by { k } offset return",
        ),
        ("(return r) order by { k }", "(return r) order by { k }"),
        (
            "r order by { k } limit (return a)",
            "r order by { k } limit return a",
        ),
        (
            "(r order by { k } limit (return a)) where b",
            "r order by { k } limit (return a) where b",
        ),
        (
            "(r order by { k } offset (a where b))",
            "r order by { k } offset (a where b)",
        ),
        ("(r order by { k }) where b", "r order by { k } where b"),
        ("(r order by { k }) + 1", "(r order by { k }) + 1"),
        (
            "for t in (r order by { k }) { t }",
            "for t in r order by { k } { t }",
        ),
        ("r order by { a asc, b desc, }", "r order by { a, b desc }"),
        ("r order by { }", "r order by {}"),
        (
            "r order by {} offset (return (a order by {})) limit n",
            "r order by {} offset return (a order by {}) limit n",
        ),
        (
            "r order by {} offset (return (a order by {} offset m)) limit n",
            "r order by {} offset return (a order by {} offset m) limit n",
        ),
        (
            "r order by {} offset (return (a order by {} limit m)) limit n",
            "r order by {} offset return a order by {} limit m limit n",
        ),
        (
            "(return (x order by { k })) > y",
            "(return x order by { k }) > y",
        ),
        // A brace form applies to a clause that ends in its own `}`.
        ("(r order by { k }) { a }", "r order by { k } { a }"),
        (
            "((r order by { k }) { a }) { b }",
            "r order by { k } { a } { b }",
        ),
        ("((r order by { k }) { a }).f", "(r order by { k } { a }).f"),
        (
            "x + ((r order by { k }) { a })",
            "x + (r order by { k } { a })",
        ),
        (
            "((r order by { k } limit n) { a })",
            "(r order by { k } limit n) { a }",
        ),
        ("((r where p) { a })", "(r where p) { a }"),
        (
            "for t in ((r order by { k }) { a }) { t }",
            "for t in (r order by { k } { a }) { t }",
        ),
        // `group` and `ungroup` end in a `}` or a name of their own (§7.4).
        ("(sp group x by { k,}) { k }", "sp group x by { k } { k }"),
        ("r group x by { }", "r group x by {}"),
        ("(r ungroup x) { a }", "r ungroup x { a }"),
        ("((r ungroup x) { a }).f", "(r ungroup x { a }).f"),
        ("(r ungroup x) ungroup y", "r ungroup x ungroup y"),
        ("r where (a ungroup x)", "r where (a ungroup x)"),
        ("(return) ungroup x", "(return) ungroup x"),
        ("(return) group x by { k }", "(return) group x by { k }"),
        ("(return r) ungroup x", "(return r) ungroup x"),
        ("r ungroup `group`", "r ungroup group"),
        ("for t in (r ungroup x) { t }", "for t in r ungroup x { t }"),
        (
            "for t in ((r group x by { k }) { k }) { t }",
            "for t in (r group x by { k } { k }) { t }",
        ),
        (
            "r order by {} offset (return (a ungroup x)) limit n",
            "r order by {} offset return a ungroup x limit n",
        ),
        (
            "{ (({ a; }) ungroup x) { b } }",
            "{ ({ a; }) ungroup x { b } }",
        ),
        // So do `rename` and `traverse` (§7.3, §7.8).
        ("(r rename { a -> b,}) { b }", "r rename { a -> b } { b }"),
        ("r rename { }", "r rename {}"),
        ("(return) rename { a -> b }", "(return) rename { a -> b }"),
        (
            "(return) traverse { a -> b }",
            "(return) traverse { a -> b }",
        ),
        (
            "(r traverse { a -> b }) { a }",
            "r traverse { a -> b } { a }",
        ),
        (
            "for t in (r traverse { a -> b }) { t }",
            "for t in r traverse { a -> b } { t }",
        ),
        (
            "{ ...|x| (return) except { a } }",
            "{ ...|x| (return) except { a } }",
        ),
        ("if |(w { a })| a { b }", "if |w { a }| a { b }"),
        // `except` is a word, which a bare `return` would take.
        (
            "{ ...(return) except { a } }",
            "{ ...(return) except { a } }",
        ),
        ("{ ...(return), a }", "{ ...return, a }"),
        (
            "{ ...(return a) except { b } }",
            "{ ...return a except { b } }",
        ),
        (
            "{ ...return (return) except { a } }",
            "{ ...return (return) except { a } }",
        ),
        (
            "{ ...(not (return)) except { a } }",
            "{ ...(not return) except { a } }",
        ),
        // A `return` in brackets already is not marked.
        ("(a * (b + return c)) + d", "a * (b + return c) + d"),
        ("(-(a + return b)) + c", "-(a + return b) + c"),
        // Only the marked `return` is in parentheses, whatever comes
        // before it.
        (
            "(if a { return } else { b }) * (return c) + d",
            "if a { return } else { b } * (return c) + d",
        ),
        // A `for`'s pattern is in the head, so a variant's named fields
        // there are in parentheses; a tuple pattern's braces are not.
        ("for(w{a})in r{b;}", "for (w { a }) in r { b; }"),
        ("for{a,...}in(r{a}){}", "for { a, ... } in (r { a }) { }"),
        ("for x in r { a }", "for x in r { a }"),
        ("for x in r { (w { a }); }", "for x in r { w { a }; }"),
        ("{ (for x in r {}) + 1 }", "{ (for x in r { }) + 1 }"),
        (
            "{ (match x { _ => 1 }) - 1 }",
            "{ (match x { _ => 1 }) - 1 }",
        ),
        ("if x is w { a }", "if x is w { a }"),
        ("if x is (w { a }) { b }", "if x is (w { a }) { b }"),
        (
            "if x is (s @ (w { a })) { b }",
            "if x is s @ (w { a }) { b }",
        ),
        (
            "if x is ((w { a }) | b) { c }",
            "if x is (w { a }) | b { c }",
        ),
        (
            "if x is some((w { a })) { b }",
            "if x is some(w { a }) { b }",
        ),
        (
            "if x is { a: (w { b }) } { c }",
            "if x is { a: w { b } } { c }",
        ),
        (
            "if x is ((s @ w { a }) | b) { c }",
            "if x is s @ (w { a }) | b { c }",
        ),
    ] {
        assert_eq!(reprinted(source), printed, "{source}");
    }
}

#[test]
fn types_are_written_with_the_fewest_parentheses_and_quotes() {
    let reprinted = |source| print::ty(&parse_type(source).unwrap());
    for (source, printed) in [
        ("((i32))", "i32"),
        ("(i32?)[]", "i32?[]"),
        ("str ? ?", "str??"),
        ("a :: b", "a::b"),
        // Quoted where a bare name would read differently.
        ("`ready?`", "`ready?`"),
        ("`save!`[]", "`save!`[]"),
        ("`where`", "`where`"),
        ("a::`b?`", "a::`b?`"),
        ("`tuple`", "`tuple`"),
        ("`relation`?", "`relation`?"),
        ("tuple::`tuple`", "tuple::tuple"),
        ("tuple{a:(fn()->b)}", "tuple { a: fn() -> b }"),
        ("tuple{}", "tuple {}"),
        (
            "relation { ... except{a,b} }",
            "relation { ... except { a, b } }",
        ),
        (
            "tuple { `ready?`: bool, ...`a?` }",
            "tuple { ready?: bool, ...`a?` }",
        ),
        ("(fn(i32) -> i32)[]", "(fn(i32) -> i32)[]"),
        ("(fn(i32) -> i32)?", "(fn(i32) -> i32)?"),
        ("(fn(i32))[]", "fn(i32)[]"),
        ("fn(i32) -> (i32[])", "fn(i32) -> i32[]"),
        (
            "fn((fn() -> a)) -> (fn() -> b)",
            "fn(fn() -> a) -> fn() -> b",
        ),
        ("a<(fn() -> b)>", "a<fn() -> b>"),
        ("decimal< 12 ,-2 >", "decimal<12, -2>"),
        ("a<>", "a"),
    ] {
        assert_eq!(reprinted(source), printed, "{source}");
    }
}

#[test]
fn patterns_are_written_with_the_fewest_parentheses() {
    let reprinted = |source| print::pattern(&parse_pattern(source).unwrap());
    for (source, printed) in [
        ("((a))", "a"),
        ("s@x", "s @ x"),
        ("s @ (a | b)", "s @ (a | b)"),
        ("(s @ a) | b", "s @ a | b"),
        ("a | (s @ b)", "a | s @ b"),
        ("a @ (b @ c)", "a @ b @ c"),
        ("(a | b) | c", "(a | b) | c"),
        ("a | (b | c)", "a | (b | c)"),
        ("a :: b", "a::b"),
        ("_", "_"),
        // Quoted where a bare name would read differently.
        ("`_`", "`_`"),
        ("`where` @ `a b`", "`where` @ `a b`"),
        ("ready?", "ready?"),
        ("0 ..< 18", "0..<18"),
        ("65 ..", "65.."),
        (".. -1", "..-1"),
        ("a@1..|..<2", "a @ 1.. | ..<2"),
        ("r\"a\\b\"", "\"a\\\\b\""),
        ("br\"x\"", "b\"x\""),
        ("\"\\#{\"", "\"\\#{\""),
        ("some( (a|b) , )", "some(a | b)"),
        ("a()", "a()"),
        ("w::r{c,d:(1),...}", "w::r { c, d: 1, ... }"),
        ("a {}", "a {}"),
        ("{...r}", "{ ...r }"),
        ("{ `a b`: _, ...`c d` }", "{ `a b`: _, ...`c d` }"),
        ("{ a: (b | c) }", "{ a: b | c }"),
        ("s @ {}", "s @ {}"),
    ] {
        assert_eq!(reprinted(source), printed, "{source}");
    }
}

#[test]
fn printed_text_is_no_deeper_than_the_tree() {
    // Each spread is quoted, not parenthesised, so this prints as deep as
    // it parsed, right up to the limit.
    let n = MAX_DEPTH - 1;
    let source = format!("{}a{}", "`except` { ...".repeat(n), " }".repeat(n));
    let e = parse_expr(&source).unwrap();
    let text = print::expr(&e);
    let again = parse_expr(&text).unwrap_or_else(|err| panic!("{err}"));
    assert!(same(&e, &again));
    // Only the block a statement begins with is parenthesised, so the
    // operand beside it gains no level.
    let source = format!("{{ ({{ a; }}) + {}x }}", "- ".repeat(MAX_DEPTH - 3));
    let e = parse_expr(&source).unwrap();
    let text = print::expr(&e);
    let again = parse_expr(&text).unwrap_or_else(|err| panic!("{err}"));
    assert!(same(&e, &again));
    // Likewise in a head: only what would write a `{` there.
    let source = format!("if ({{ a }}) = {}x {{ b }}", "- ".repeat(MAX_DEPTH - 3));
    let e = parse_expr(&source).unwrap();
    let text = print::expr(&e);
    let again = parse_expr(&text).unwrap_or_else(|err| panic!("{err}"));
    assert!(same(&e, &again));
}

/// `a -> b`.
fn arrow(a: Name, b: Name) -> Arrow {
    Arrow {
        from: ident(a),
        to: ident(b),
    }
}

/// A name, which may need quoting.
fn name() -> impl Strategy<Value = Name> + Clone {
    prop_oneof![
        "[a-z_][a-z0-9_]{0,3}[?!]?",
        Just("where".to_owned()),
        Just("join".to_owned()),
        // Contextual words (§2): of the clauses, and of declarations.
        prop::sample::select(
            &[
                "order", "by", "desc", "asc", "offset", "limit", "group", "ungroup", "rename",
                "traverse", "virtual", "key", "foreign", "in", "type", "derives", "default",
                "shape", "stored", "enum"
            ][..]
        )
        .prop_map(str::to_owned),
        Just("_".to_owned()),
        Just("where?".to_owned()),
        Just("except".to_owned()),
        Just("tuple".to_owned()),
        "[a-z]( [a-z]{1,2})?[`\\\\°]?",
    ]
    .prop_map(Name::new)
}

/// A name a parameter can have: the lexer reads only bare ones.
fn param() -> impl Strategy<Value = Name> {
    "[a-z][a-z0-9_]{0,3}[?!]?".prop_map(Name::new)
}

fn number() -> impl Strategy<Value = Number> + Clone {
    let kind = prop_oneof![
        ("0|[1-9][0-9]{0,3}", Just(NumberKind::Int(Radix::Decimal))),
        ("0x[0-9a-f]{1,3}", Just(NumberKind::Int(Radix::Hex))),
        ("[0-9]\\.[0-9]{1,2}", Just(NumberKind::Decimal)),
        ("[0-9]e-?[0-9]", Just(NumberKind::Float)),
    ];
    (kind, any::<bool>()).prop_map(|((text, kind), negative)| Number {
        kind,
        negative,
        text,
    })
}

fn ident(name: Name) -> Ident {
    Ident {
        name,
        span: Span::empty(0),
    }
}

fn node(kind: ExprKind) -> Expr {
    Expr {
        kind,
        span: Span::empty(0),
    }
}

/// Any type the parser could give.
fn ty() -> impl Strategy<Value = Type> + Clone {
    let path = prop::collection::vec(name(), 1..3).prop_map(|segments| Path { segments });
    let named = path.clone().prop_map(|path| TypeKind::Named {
        path,
        args: Vec::new(),
    });
    named
        .prop_map(type_node)
        .prop_recursive(6, 64, 3, move |inner| {
            let arg = prop_oneof![
                inner.clone().prop_map(TypeArg::Type),
                number().prop_map(|n| TypeArg::Const(n, Span::empty(0))),
            ];
            let entry = prop_oneof![
                (name(), inner.clone())
                    .prop_map(|(n, ty)| HeadingEntry::Attr { name: ident(n), ty }),
                (
                    prop::option::of(path.clone()),
                    prop::collection::vec(name().prop_map(ident), 0..3)
                )
                    .prop_map(|(shape, except)| HeadingEntry::Spread(
                        ShapeSpread {
                            shape,
                            except,
                            span: Span::empty(0),
                        }
                    )),
            ];
            let heading =
                prop::collection::vec(entry, 0..3).prop_map(|entries| Heading { entries });
            prop_oneof![
                (any::<bool>(), heading).prop_map(|(tuple, h)| match tuple {
                    true => TypeKind::Tuple(h),
                    false => TypeKind::Relation(h),
                }),
                (path.clone(), prop::collection::vec(arg, 1..3))
                    .prop_map(|(path, args)| TypeKind::Named { path, args }),
                (
                    prop::collection::vec(inner.clone(), 0..3),
                    prop::option::of(inner.clone())
                )
                    .prop_map(|(params, result)| TypeKind::Fn {
                        params,
                        result: result.map(Box::new),
                    }),
                (any::<bool>(), inner).prop_map(|(array, t)| match array {
                    true => TypeKind::Array(Box::new(t)),
                    false => TypeKind::Optional(Box::new(t)),
                }),
            ]
            .prop_map(type_node)
        })
}

/// Any pattern the parser could give.
fn pattern() -> impl Strategy<Value = Pattern> {
    let path = prop::collection::vec(name(), 1..3).prop_map(|segments| Path { segments });
    let paths = path.clone();
    // A literal: a number, bytes, or a string with no interpolation.
    let literal = prop_oneof![
        number().prop_map(|n| node(ExprKind::Number(n))),
        any::<bool>().prop_map(|b| node(ExprKind::Bool(b))),
        prop::collection::vec(any::<u8>(), 0..4).prop_map(|b| node(ExprKind::Bytes(b))),
        prop::option::of(text()).prop_map(|t| node(ExprKind::Str(Str {
            // The parser gives no parts for `""`, not one empty one.
            parts: t
                .into_iter()
                .filter(|t| !t.is_empty())
                .map(StrPart::Text)
                .collect(),
        }))),
    ];
    let end = prop::option::of(literal.clone().prop_map(Box::new));
    let range = (end.clone(), end, any::<bool>()).prop_filter_map(
        "a range has an end",
        |(start, end, inclusive)| {
            (start.is_some() || end.is_some()).then_some(PatternKind::Range {
                start,
                end,
                inclusive,
            })
        },
    );
    let leaf = prop_oneof![
        Just(PatternKind::Wildcard),
        paths.prop_map(PatternKind::Path),
        literal.prop_map(PatternKind::Literal),
        range,
    ];
    leaf.prop_map(pattern_node)
        .prop_recursive(6, 64, 3, move |inner| {
            let field =
                (name(), prop::option::of(inner.clone())).prop_map(|(n, pattern)| FieldPattern {
                    name: ident(n),
                    pattern,
                });
            let rest = prop::option::of(prop::option::of(name()).prop_map(|name| Rest {
                name: name.map(ident),
                span: Span::empty(0),
            }));
            let fields = (prop::collection::vec(field, 0..3), rest)
                .prop_map(|(fields, rest)| Fields { fields, rest });
            prop_oneof![
                (path.clone(), prop::collection::vec(inner.clone(), 0..3))
                    .prop_map(|(path, fields)| PatternKind::Positional { path, fields }),
                (path.clone(), fields.clone())
                    .prop_map(|(path, fields)| PatternKind::Named { path, fields }),
                fields.prop_map(PatternKind::Tuple),
                (name(), inner.clone()).prop_map(|(n, p)| PatternKind::Bind {
                    name: ident(n),
                    pattern: Box::new(p),
                }),
                prop::collection::vec(inner, 2..4).prop_map(PatternKind::Or),
            ]
            .prop_map(pattern_node)
        })
}

fn pattern_node(kind: PatternKind) -> Pattern {
    Pattern {
        kind,
        span: Span::empty(0),
    }
}

fn type_node(kind: TypeKind) -> Type {
    Type {
        kind,
        span: Span::empty(0),
    }
}

/// Any tree the parser could give.
fn tree() -> impl Strategy<Value = Expr> + Clone {
    let leaf = prop_oneof![
        prop::collection::vec(name(), 1..3)
            .prop_map(|segments| node(ExprKind::Path(Path { segments }))),
        number().prop_map(|n| node(ExprKind::Number(n))),
        param().prop_map(|p| node(ExprKind::Param(p))),
        Just(node(ExprKind::SelfValue)),
        any::<bool>().prop_map(|b| node(ExprKind::Bool(b))),
        prop::collection::vec(any::<u8>(), 0..4).prop_map(|b| node(ExprKind::Bytes(b))),
        Just(node(ExprKind::Break)),
        Just(node(ExprKind::Continue)),
        Just(node(ExprKind::Return(None))),
    ];
    leaf.prop_recursive(8, 128, 2, |inner| {
        prop_oneof![
            inner
                .clone()
                .prop_map(|v| node(ExprKind::Return(Some(Box::new(v))))),
            (inner.clone(), inner.clone()).prop_map(|(base, p)| node(ExprKind::Clause(Clause {
                base: Box::new(base),
                kind: ClauseKind::Where(Box::new(p)),
            }))),
            (
                inner.clone(),
                prop::collection::vec((name(), prop::bool::ANY), 0..3),
                prop::option::of(inner.clone()),
                prop::option::of(inner.clone()),
            )
                .prop_map(|(base, keys, offset, limit)| node(ExprKind::Clause(
                    Clause {
                        base: Box::new(base),
                        kind: ClauseKind::Order(Order {
                            keys: keys
                                .into_iter()
                                .map(|(name, descending)| SortKey {
                                    name: ident(name),
                                    descending,
                                })
                                .collect(),
                            offset: offset.map(Box::new),
                            limit: limit.map(Box::new),
                        }),
                    }
                ))),
            (inner.clone(), name(), prop::collection::vec(name(), 0..3)).prop_map(
                |(base, x, keys)| node(ExprKind::Clause(Clause {
                    base: Box::new(base),
                    kind: ClauseKind::Group(Group {
                        name: ident(x),
                        keys: keys.into_iter().map(ident).collect(),
                    }),
                }))
            ),
            (inner.clone(), name()).prop_map(|(base, x)| node(ExprKind::Clause(Clause {
                base: Box::new(base),
                kind: ClauseKind::Ungroup(ident(x)),
            }))),
            (inner.clone(), prop::collection::vec((name(), name()), 0..3)).prop_map(
                |(base, arrows)| node(ExprKind::Clause(Clause {
                    base: Box::new(base),
                    kind: ClauseKind::Rename(
                        arrows.into_iter().map(|(a, b)| arrow(a, b)).collect()
                    ),
                }))
            ),
            (inner.clone(), name(), name()).prop_map(|(base, a, b)| node(ExprKind::Clause(
                Clause {
                    base: Box::new(base),
                    kind: ClauseKind::Traverse(arrow(a, b)),
                }
            ))),
            (
                prop::collection::vec((pattern(), prop::option::of(ty())), 0..3),
                inner.clone()
            )
                .prop_map(|(params, body)| node(ExprKind::Closure(Closure {
                    params: params
                        .into_iter()
                        .map(|(pattern, ty)| ClosureParam { pattern, ty })
                        .collect(),
                    body: Box::new(body),
                }))),
            (any::<prop::sample::Index>(), inner.clone(), inner.clone()).prop_map(
                |(i, lhs, rhs)| node(ExprKind::Binary {
                    op: BinaryOp::ALL[i.index(BinaryOp::ALL.len())],
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                })
            ),
            (any::<bool>(), inner.clone()).prop_map(|(neg, operand)| node(ExprKind::Unary {
                op: if neg { UnaryOp::Neg } else { UnaryOp::Not },
                operand: Box::new(operand),
            })),
            (inner.clone(), name()).prop_map(|(base, field)| node(ExprKind::Field(Field {
                base: Box::new(base),
                field: ident(field),
            }))),
            (inner.clone(), prop::collection::vec(inner.clone(), 0..3)).prop_map(
                |(callee, args)| node(ExprKind::Call(Call {
                    callee: Box::new(callee),
                    args,
                }))
            ),
            (
                inner.clone(),
                name(),
                prop::collection::vec(inner.clone(), 0..3)
            )
                .prop_map(|(receiver, method, args)| node(ExprKind::MethodCall(
                    MethodCall {
                        receiver: Box::new(receiver),
                        method: ident(method),
                        args,
                    }
                ))),
            (inner.clone(), inner.clone()).prop_map(|(base, index)| node(ExprKind::Index(Index {
                base: Box::new(base),
                index: Box::new(index),
            }))),
            (inner.clone(), entries(inner.clone())).prop_map(|(base, entries)| node(
                ExprKind::BraceForm(BraceForm {
                    base: Box::new(base),
                    entries,
                })
            )),
            entries(inner.clone()).prop_map(|entries| node(ExprKind::Tuple(Tuple { entries }))),
            prop::collection::vec(
                prop_oneof![
                    text().prop_map(StrPart::Text),
                    inner.clone().prop_map(StrPart::Interp)
                ],
                0..4
            )
            .prop_map(|parts| node(ExprKind::Str(Str {
                parts: one_form(parts)
            }))),
            block(inner.clone()),
            (inner.clone(), pattern()).prop_map(|(value, p)| node(ExprKind::Is {
                value: Box::new(value),
                pattern: Box::new(p),
            })),
            (
                prop::collection::vec((inner.clone(), block(inner.clone())), 1..3),
                prop::option::of(block(inner.clone()))
            )
                .prop_map(|(branches, otherwise)| node(ExprKind::If(If {
                    branches: branches
                        .into_iter()
                        .map(|(cond, body)| Branch { cond, body })
                        .collect(),
                    otherwise: otherwise.map(Box::new),
                }))),
            (inner.clone(), block(inner.clone())).prop_map(|(cond, body)| node(ExprKind::While(
                While {
                    cond: Box::new(cond),
                    body: Box::new(body),
                }
            ))),
            (pattern(), inner.clone(), block(inner.clone())).prop_map(|(pattern, iter, body)| {
                node(ExprKind::For(For {
                    pattern: Box::new(pattern),
                    iter: Box::new(iter),
                    body: Box::new(body),
                }))
            }),
            (
                inner.clone(),
                prop::collection::vec(
                    (
                        pattern(),
                        prop::option::of(inner.clone()),
                        prop_oneof![inner.clone(), block(inner)]
                    ),
                    0..3
                )
            )
                .prop_map(|(scrutinee, arms)| node(ExprKind::Match(Match {
                    scrutinee: Box::new(scrutinee),
                    arms: arms
                        .into_iter()
                        .map(|(pattern, guard, body)| Arm {
                            pattern,
                            guard,
                            body
                        })
                        .collect(),
                }))),
        ]
    })
}

/// A block, with expressions from `e`.
fn block(e: impl Strategy<Value = Expr> + Clone) -> impl Strategy<Value = Expr> {
    (
        prop::collection::vec(stmt(e.clone()), 0..3),
        prop::option::of(e.clone()),
        e,
    )
        .prop_map(|(stmts, value, or)| {
            // Never empty: `{}` is a tuple.
            let value = match (&stmts[..], value) {
                ([], None) => Some(or),
                (_, value) => value,
            };
            node(ExprKind::Block(Block {
                stmts,
                value: value.map(Box::new),
            }))
        })
}

/// A statement at the top level of a script, which may be `stored`
/// (§9), with expressions from `e`.
fn top_stmt(e: impl Strategy<Value = Expr> + Clone) -> impl Strategy<Value = Stmt> {
    (stmt(e), any::<bool>()).prop_map(|(mut s, stored)| {
        match &mut s.kind {
            StmtKind::Let(l) => l.stored = stored,
            StmtKind::Const(c) => c.stored = stored,
            StmtKind::Type(t) => t.stored = stored,
            _ => {}
        }
        s
    })
}

/// A declared name: a name, or a path in a namespace (§12.1).
fn declared() -> impl Strategy<Value = Path> {
    prop::collection::vec(name(), 1..3).prop_map(|segments| Path { segments })
}

/// A base type, or an enum's variants (§3.2), with `where`s from `e`.
fn type_body(e: impl Strategy<Value = Expr> + Clone) -> impl Strategy<Value = TypeBody> {
    let field =
        (ty(), prop::option::of(e)).prop_map(|(ty, restriction)| VariantField { ty, restriction });
    let fields = prop_oneof![
        Just(VariantFields::Unit),
        prop::collection::vec(field.clone(), 1..3).prop_map(VariantFields::Positional),
        prop::collection::vec((name(), field), 1..3).prop_map(|fields| VariantFields::Named(
            fields
                .into_iter()
                .map(|(n, field)| NamedField {
                    name: ident(n),
                    field
                })
                .collect()
        )),
    ];
    let variant = (name(), fields).prop_map(|(n, fields)| Variant {
        name: ident(n),
        fields,
    });
    prop_oneof![
        ty().prop_map(TypeBody::Type),
        prop::collection::vec(variant, 0..3).prop_map(TypeBody::Enum),
    ]
}

/// A type parameter, with any bounds (§3.5).
fn type_param() -> impl Strategy<Value = TypeParam> {
    (name(), prop::collection::vec(declared(), 0..3)).prop_map(|(n, bounds)| TypeParam {
        name: ident(n),
        bounds,
    })
}

/// A key, or a foreign key (§9).
fn key() -> impl Strategy<Value = Key> {
    let target = prop::collection::vec(name(), 1..3).prop_map(|segments| Path { segments });
    (
        prop::collection::vec(name(), 0..3),
        prop::option::of(target),
    )
        .prop_map(|(names, foreign)| Key {
            names: names.into_iter().map(ident).collect(),
            foreign,
            span: Span::empty(0),
        })
}

/// A `let`'s type: `_`, or one written out.
fn declared_type() -> impl Strategy<Value = Type> {
    prop_oneof![
        1 => Just(Type {
            kind: TypeKind::Inferred,
            span: Span::empty(0),
        }),
        3 => ty(),
    ]
}

/// A statement, with expressions from `e`.
fn stmt(e: impl Strategy<Value = Expr> + Clone) -> impl Strategy<Value = Stmt> {
    let target = prop::collection::vec(name(), 1..3).prop_map(|segments| Path { segments });
    let assign = (target, e.clone()).prop_map(|(target, value)| Assign {
        target,
        target_span: Span::empty(0),
        value,
    });
    prop_oneof![
        // Keys follow a type, `_` or one written out. Only a `let` whose
        // type is written out can have no value, and a view has one.
        (
            (
                declared(),
                prop::option::of(declared_type()),
                prop::option::of(e.clone())
            ),
            (any::<bool>(), prop::collection::vec(key(), 0..3)),
        )
            .prop_map(|((n, ty, value), (view, keys))| {
                let written = ty.as_ref().is_some_and(|t| t.kind != TypeKind::Inferred);
                let value = match value {
                    None if view || !written => Some(node(ExprKind::Bool(true))),
                    value => value,
                };
                let keys = if ty.is_some() { keys } else { Vec::new() };
                StmtKind::Let(Let {
                    stored: false,
                    name: n,
                    name_span: Span::empty(0),
                    ty,
                    value,
                    view,
                    keys,
                })
            }),
        (declared(), prop::option::of(ty()), e.clone()).prop_map(|(n, ty, value)| StmtKind::Const(
            Const {
                stored: false,
                name: n,
                name_span: Span::empty(0),
                ty,
                value
            }
        )),
        (
            (
                declared(),
                prop::collection::vec(type_param(), 0..3),
                type_body(e.clone())
            ),
            (
                prop::option::of(e.clone()),
                prop::collection::vec(declared(), 0..3),
                prop::option::of(e.clone())
            ),
        )
            .prop_map(|((name, params, base), (restriction, derives, default))| {
                StmtKind::Type(TypeDecl {
                    stored: false,
                    name,
                    name_span: Span::empty(0),
                    params,
                    base,
                    restriction,
                    derives,
                    default,
                })
            }),
        prop::collection::vec(assign, 1..3).prop_map(StmtKind::Assign),
        e.prop_map(StmtKind::Expr),
    ]
    .prop_map(|kind| Stmt {
        kind,
        span: Span::empty(0),
    })
}

/// A string's text: characters it must escape, and some it needn't.
fn text() -> impl Strategy<Value = String> {
    "[a #{}\"\\\\\n\r\t\u{0}\u{7}\u{202e}\u{200b}é]{0,4}"
}

/// `parts`, with texts side by side joined and empty ones dropped, as the
/// parser gives them.
fn one_form(parts: Vec<StrPart>) -> Vec<StrPart> {
    let mut out: Vec<StrPart> = Vec::new();
    for part in parts {
        match (part, out.last_mut()) {
            (StrPart::Text(t), _) if t.is_empty() => {}
            (StrPart::Text(t), Some(StrPart::Text(last))) => last.push_str(&t),
            (part, _) => out.push(part),
        }
    }
    out
}

/// A brace form's entries, with values from `value`.
fn entries(value: impl Strategy<Value = Expr> + Clone) -> impl Strategy<Value = Vec<Entry>> {
    let entry = prop_oneof![
        name().prop_map(|n| Entry::Pun(ident(n))),
        (name(), value.clone()).prop_map(|(n, value)| Entry::Named {
            name: ident(n),
            value,
        }),
        (
            prop::option::of(value),
            prop::collection::vec(name().prop_map(ident), 0..3)
        )
            .prop_map(|(value, except)| Entry::Spread(Spread {
                value: value.map(Box::new),
                except,
                span: Span::empty(0),
            })),
    ];
    prop::collection::vec(entry, 0..3)
}

proptest! {
    #[test]
    fn printing_then_parsing_a_type_gives_the_same_type(t in ty()) {
        let text = print::ty(&t);
        let again = parse_type(&text).unwrap_or_else(|err| panic!("{text:?}: {err}"));
        prop_assert!(t.same_tree(&again), "{:?}", text);
        prop_assert_eq!(print::ty(&again), text);
    }

    #[test]
    fn printing_then_parsing_a_pattern_gives_the_same_pattern(p in pattern()) {
        let text = print::pattern(&p);
        let again = parse_pattern(&text).unwrap_or_else(|err| panic!("{text:?}: {err}"));
        prop_assert!(p.same_tree(&again), "{:?}", text);
        prop_assert_eq!(print::pattern(&again), text);
    }

    #[test]
    fn a_parsed_tree_prints_no_deeper_than_its_source(
        source in "[a-c1 ()+*?<.=-]{0,40}|(not |and |- |\\( |\\) |a |1 |< |\\?\\? |\\* ){0,16}",
    ) {
        if let Ok(e) = parse_expr(&source) {
            let text = print::expr(&e);
            let again = parse_expr(&text).unwrap_or_else(|err| panic!("{source:?} printed as {text:?}: {err}"));
            prop_assert!(same(&e, &again));
            prop_assert_eq!(print::expr(&again), text);
        }
    }
}

// The trees' generator nests proptest's strategies deeply, and in a debug
// build their value trees are large, so generating one can take more
// stack than a test thread has. These run on a thread of their own with
// more. The parser and printer need no such room: tests/stack.rs runs
// them on small stacks.

/// The default config, with the file whose regressions to replay and
/// record, which the closure form of `proptest!` leaves out.
fn config() -> ProptestConfig {
    ProptestConfig {
        source_file: Some(file!()),
        ..ProptestConfig::default()
    }
}

/// Runs `f` on a thread with a large stack, and panics as it does.
fn on_a_large_stack(f: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(f)
        .unwrap();
    if let Err(panic) = thread.join() {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn printing_then_parsing_a_script_gives_the_same_statements() {
    on_a_large_stack(|| {
        proptest!(config(), |(stmts in prop::collection::vec(top_stmt(tree()), 0..4))| {
            let text = print::script(&Script { stmts: stmts.clone() });
            let again = parse_script(&text).unwrap_or_else(|err| panic!("{text:?}: {err}"));
            prop_assert_eq!(stmts.len(), again.stmts.len(), "{:?}", text);
            for (a, b) in stmts.iter().zip(&again.stmts) {
                prop_assert!(a.same_shape(b), "{:?}", text);
                let (xs, ys) = (a.exprs(), b.exprs());
                prop_assert!(xs.iter().zip(&ys).all(|(x, y)| same(x, y)), "{:?}", text);
            }
        });
    });
}

#[test]
fn printing_then_parsing_gives_the_same_tree() {
    on_a_large_stack(|| {
        proptest!(config(), |(e in tree())| {
            let text = print::expr(&e);
            let again = parse_expr(&text).unwrap_or_else(|err| panic!("{text:?}: {err}"));
            prop_assert!(same(&e, &again), "{} printed as {text:?}, read as {}", sexp(&e), sexp(&again));
        });
    });
}

#[test]
fn printing_needs_no_parenthesis_it_leaves_out() {
    on_a_large_stack(|| {
        proptest!(config(), |(e in tree())| {
            // Each pair it writes is needed: without it, the tree changes.
            let text = print::expr(&e);
            for (open, close) in pairs(&text) {
                let without = format!("{}{}{}", &text[..open], &text[open + 1..close], &text[close + 1..]);
                if let Ok(other) = parse_expr(&without) {
                    prop_assert!(!same(&e, &other), "{text:?}: the pair at {open} is not needed");
                }
            }
        });
    });
}

/// The offsets of each pair of parentheses in `text`, as tokens: a `(`
/// in a string or a quoted name is not one.
fn pairs(text: &str) -> Vec<(usize, usize)> {
    let mut open = Vec::new();
    let mut pairs = Vec::new();
    for token in lex(text) {
        let token = token.unwrap_or_else(|e| panic!("{text:?}: {e}"));
        match token.kind {
            TokenKind::Punct(Punct::LParen) => open.push(token.span.start()),
            TokenKind::Punct(Punct::RParen) => {
                let start = open.pop().unwrap_or_else(|| panic!("unbalanced {text:?}"));
                pairs.push((start, token.span.start()));
            }
            _ => {}
        }
    }
    pairs
}
