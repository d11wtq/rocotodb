// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Helpers for the parser's tests. Each test binary uses some of them.

#![allow(dead_code)]

use rocoto_syntax::ast::{
    Arrow, ClauseKind, Entry, Expr, ExprKind, Fields, HeadingEntry, Key, Path, Pattern,
    PatternKind, Stmt, StmtKind, StrPart, Type, TypeArg, TypeBody, TypeKind, Variant, VariantField,
    VariantFields,
};
use rocoto_syntax::{parse_expr, parse_pattern, parse_script, parse_type};

/// A tree as an S-expression, which shows its grouping and nothing else.
pub(crate) fn sexp(e: &Expr) -> String {
    let all = |es: &[&Expr]| es.iter().map(|e| sexp(e)).collect::<Vec<_>>().join(" ");
    match &e.kind {
        ExprKind::Path(p) => p
            .segments
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("::"),
        ExprKind::Number(n) => format!("{}{}", if n.negative { "-" } else { "" }, n.text),
        ExprKind::Param(name) => format!("${}", name.as_str()),
        ExprKind::SelfValue => "self".into(),
        // Marked, so as not to read as a name quoted `` `true` ``.
        ExprKind::Bool(b) => format!("#{b}"),
        ExprKind::Str(s) => {
            let mut out = "(str".to_owned();
            for part in &s.parts {
                match part {
                    StrPart::Text(t) => out += &format!(" {t:?}"),
                    StrPart::Interp(e) => out += &format!(" {}", sexp(e)),
                }
            }
            out + ")"
        }
        ExprKind::Bytes(b) => format!("(bytes {:?})", String::from_utf8_lossy(b)),
        ExprKind::Block(b) => {
            let mut out = "(block".to_owned();
            for st in &b.stmts {
                out += &format!(" {}", stmt(st));
            }
            if let Some(value) = &b.value {
                out += &format!(" {}", sexp(value));
            }
            out + ")"
        }
        ExprKind::Unary { op, .. } => format!("({} {})", op.as_str(), all(&e.children())),
        ExprKind::Binary { op, .. } => format!("({} {})", op.as_str(), all(&e.children())),
        ExprKind::Field(f) => format!("(.{} {})", f.field.name.as_str(), all(&e.children())),
        ExprKind::Call(_) => format!("(call {})", all(&e.children())),
        ExprKind::MethodCall(m) => {
            format!("(.{}() {})", m.method.name.as_str(), all(&e.children()))
        }
        ExprKind::Index(_) => format!("([] {})", all(&e.children())),
        ExprKind::BraceForm(b) => format!("({{}} {}{})", sexp(&b.base), entries(&b.entries)),
        ExprKind::Tuple(t) => format!("(tuple{})", entries(&t.entries)),
        ExprKind::If(i) => {
            let mut out = "(if".to_owned();
            for b in &i.branches {
                out += &format!(" {} {}", sexp(&b.cond), sexp(&b.body));
            }
            if let Some(otherwise) = &i.otherwise {
                out += &format!(" (else {})", sexp(otherwise));
            }
            out + ")"
        }
        ExprKind::While(_) => format!("(while {})", all(&e.children())),
        ExprKind::Break => "break".into(),
        ExprKind::Continue => "continue".into(),
        ExprKind::Return(None) => "(return)".into(),
        ExprKind::Return(Some(v)) => format!("(return {})", sexp(v)),
        // `(|| (x: i32) {} body)`: each parameter, with its type if it
        // has one.
        ExprKind::Closure(c) => {
            let mut out = "(||".to_owned();
            for param in &c.params {
                out += &match &param.ty {
                    Some(t) => format!(" ({}: {})", pattern(&param.pattern), ty(t)),
                    None => format!(" {}", pattern(&param.pattern)),
                };
            }
            format!("{out} {})", sexp(&c.body))
        }
        ExprKind::Clause(c) => match &c.kind {
            ClauseKind::Where(p) => format!("(where {} {})", sexp(&c.base), sexp(p)),
            // `(order r [a desc, b] (offset m) (limit n))`.
            ClauseKind::Order(o) => {
                let keys: Vec<_> = o
                    .keys
                    .iter()
                    .map(|k| match k.descending {
                        true => format!("{} desc", k.name.name.as_str()),
                        false => k.name.name.as_str().to_owned(),
                    })
                    .collect();
                let mut out = format!("(order {} [{}]", sexp(&c.base), keys.join(", "));
                if let Some(m) = &o.offset {
                    out += &format!(" (offset {})", sexp(m));
                }
                if let Some(n) = &o.limit {
                    out += &format!(" (limit {})", sexp(n));
                }
                out + ")"
            }
            // `(group r x [a, b])` and `(ungroup r x)`.
            ClauseKind::Group(g) => {
                let keys: Vec<_> = g.keys.iter().map(|k| k.name.as_str()).collect();
                let (base, x) = (sexp(&c.base), g.name.name.as_str());
                format!("(group {base} {x} [{}])", keys.join(", "))
            }
            ClauseKind::Ungroup(x) => format!("(ungroup {} {})", sexp(&c.base), x.name.as_str()),
            // `(rename r [a -> b, c -> d])` and `(traverse r a -> b)`.
            ClauseKind::Rename(arrows) => {
                let arrows: Vec<_> = arrows.iter().map(arrow).collect();
                format!("(rename {} [{}])", sexp(&c.base), arrows.join(", "))
            }
            ClauseKind::Traverse(a) => format!("(traverse {} {})", sexp(&c.base), arrow(a)),
        },
        ExprKind::For(f) => format!(
            "(for {} {} {})",
            pattern(&f.pattern),
            sexp(&f.iter),
            sexp(&f.body)
        ),
        ExprKind::Match(m) => {
            let mut out = format!("(match {}", sexp(&m.scrutinee));
            for arm in &m.arms {
                out += &format!(" (=> {}", pattern(&arm.pattern));
                if let Some(guard) = &arm.guard {
                    out += &format!(" (where {})", sexp(guard));
                }
                out += &format!(" {})", sexp(&arm.body));
            }
            out + ")"
        }
        ExprKind::Is { value, pattern: p } => format!("(is {} {})", sexp(value), pattern(p)),
    }
}

/// Entries, each after a space: `a`, `(: a 1)`, `(... a)`, `(... except b)`.
fn entries(entries: &[Entry]) -> String {
    let mut out = String::new();
    for entry in entries {
        out.push(' ');
        match entry {
            Entry::Pun(n) => out.push_str(n.name.as_str()),
            Entry::Named { name, value } => {
                out += &format!("(: {} {})", name.name.as_str(), sexp(value));
            }
            Entry::Spread(s) => {
                out.push_str("(...");
                if let Some(value) = &s.value {
                    out += &format!(" {}", sexp(value));
                }
                if !s.except.is_empty() {
                    out.push_str(" except");
                    for n in &s.except {
                        out += &format!(" {}", n.name.as_str());
                    }
                }
                out.push(')');
            }
        }
    }
    out
}

/// Whether `a` and `b` are the same tree, wherever each was written.
pub(crate) fn same(a: &Expr, b: &Expr) -> bool {
    a.same_tree(b)
}

/// `source`, parsed and shown as an S-expression.
pub(crate) fn parsed(source: &str) -> String {
    match parse_expr(source) {
        Ok(e) => sexp(&e),
        Err(e) => panic!("{source:?}: {e}"),
    }
}

/// The code of the error `source` gives, and the text it covers.
pub(crate) fn refused(source: &str) -> (&'static str, String) {
    match parse_expr(source) {
        Ok(e) => panic!("{source:?} parsed as {}", sexp(&e)),
        Err(e) => (e.code(), e.span.text(source).unwrap_or_default().to_owned()),
    }
}

/// `(key a b)`, or `(foreign key a b in r)`.
fn key(k: &Key) -> String {
    let mut out = match k.foreign {
        Some(_) => "(foreign key".to_owned(),
        None => "(key".to_owned(),
    };
    for n in &k.names {
        out += &format!(" {}", n.name.as_str());
    }
    if let Some(r) = &k.foreign {
        let r: Vec<_> = r.segments.iter().map(|n| n.as_str()).collect();
        out += &format!(" in {}", r.join("::"));
    }
    out + ")"
}

/// A variant as an S-expression, as in `(enum …)`.
fn variant(v: &Variant) -> String {
    let field = |f: &VariantField| match &f.restriction {
        Some(e) => format!("{} (where {})", ty(&f.ty), sexp(e)),
        None => ty(&f.ty),
    };
    let name = v.name.name.as_str();
    match &v.fields {
        VariantFields::Unit => name.to_owned(),
        VariantFields::Positional(fields) => {
            let fields: Vec<_> = fields.iter().map(field).collect();
            format!("({name}() {})", fields.join(" "))
        }
        VariantFields::Named(fields) => {
            let fields: Vec<_> = fields
                .iter()
                .map(|f| format!("{}: {}", f.name.name.as_str(), field(&f.field)))
                .collect();
            format!("({name}{{}} {})", fields.join(", "))
        }
    }
}

/// A path's names, joined by `::`.
fn path(p: &Path) -> String {
    p.segments
        .iter()
        .map(|n| n.as_str())
        .collect::<Vec<_>>()
        .join("::")
}

/// `(let x v)`, `(const X: T v)`, `(stored let x v)` or `(let x: T)`.
fn declaration(
    stored: bool,
    word: &str,
    name: &Path,
    t: Option<&Type>,
    value: Option<&Expr>,
) -> String {
    let stored = if stored { "stored " } else { "" };
    let mut out = format!("({stored}{word} {}", path(name));
    if let Some(t) = t {
        out += &format!(": {}", ty(t));
    }
    if let Some(v) = value {
        out += &format!(" {}", sexp(v));
    }
    out + ")"
}

/// A statement as an S-expression: `(let x v)`, `(:= a v b w)`, or
/// `(; e)` for an expression.
pub(crate) fn stmt(s: &Stmt) -> String {
    match &s.kind {
        StmtKind::Let(l) => {
            let stored = if l.stored { "stored " } else { "" };
            let mut out = format!("({stored}let {}", path(&l.name));
            if let Some(t) = &l.ty {
                out += &format!(": {}", ty(t));
            }
            let keys = l.keys.iter().map(key).collect::<Vec<_>>().join(" ");
            if !l.view && !keys.is_empty() {
                out += &format!(" {keys}");
            }
            match (&l.value, l.view) {
                (Some(v), true) => out += &format!(" (virtual {})", sexp(v)),
                (Some(v), false) => out += &format!(" {}", sexp(v)),
                (None, _) => {}
            }
            if l.view && !keys.is_empty() {
                out += &format!(" {keys}");
            }
            out + ")"
        }
        StmtKind::Const(c) => {
            declaration(c.stored, "const", &c.name, c.ty.as_ref(), Some(&c.value))
        }
        // `(type pair<T: ordered> base (where e) (derives p) (default d))`.
        StmtKind::Type(t) => {
            let stored = if t.stored { "stored " } else { "" };
            let mut out = format!("({stored}type {}", path(&t.name));
            let params: Vec<_> = t
                .params
                .iter()
                .map(|p| {
                    let bounds: Vec<_> = p.bounds.iter().map(path).collect();
                    match bounds.is_empty() {
                        true => p.name.name.as_str().to_owned(),
                        false => format!("{}: {}", p.name.name.as_str(), bounds.join(" + ")),
                    }
                })
                .collect();
            if !params.is_empty() {
                out += &format!("<{}>", params.join(", "));
            }
            match &t.base {
                TypeBody::Type(base) => out += &format!(" {}", ty(base)),
                // `(enum flint (bow() arrow) (rifle{} caliber: f32 (where e)))`.
                TypeBody::Enum(variants) => {
                    out += " (enum";
                    for v in variants {
                        out += &format!(" {}", variant(v));
                    }
                    out += ")";
                }
            }
            if let Some(e) = &t.restriction {
                out += &format!(" (where {})", sexp(e));
            }
            if !t.derives.is_empty() {
                let derives: Vec<_> = t.derives.iter().map(path).collect();
                out += &format!(" (derives {})", derives.join(" "));
            }
            if let Some(e) = &t.default {
                out += &format!(" (default {})", sexp(e));
            }
            out + ")"
        }
        StmtKind::Assign(assigns) => {
            let mut out = "(:=".to_owned();
            for a in assigns {
                let target: Vec<_> = a.target.segments.iter().map(|n| n.as_str()).collect();
                out += &format!(" {} {}", target.join("::"), sexp(&a.value));
            }
            out + ")"
        }
        StmtKind::Expr(e) => format!("(; {})", sexp(e)),
    }
}

/// `source`, parsed as a script, its statements shown one after another.
pub(crate) fn script(source: &str) -> String {
    match parse_script(source) {
        Ok(s) => s.stmts.iter().map(stmt).collect::<Vec<_>>().join(" "),
        Err(e) => panic!("{source:?}: {e}"),
    }
}

/// The code of the error `source` gives as a script, and the text it
/// covers.
pub(crate) fn refused_script(source: &str) -> (&'static str, String) {
    match parse_script(source) {
        Ok(s) => panic!(
            "{source:?} parsed as {:?}",
            s.stmts.iter().map(stmt).collect::<Vec<_>>()
        ),
        Err(e) => (e.code(), e.span.text(source).unwrap_or_default().to_owned()),
    }
}

/// A type as an S-expression: `a::b`, `(option<> str)`, `(decimal<> #12)`,
/// `(tuple a: i32 ...s)`, `(fn i32 -> str)`, `([] i32)`, `(? i32)`.
pub(crate) fn ty(t: &Type) -> String {
    let path = |p: &rocoto_syntax::ast::Path| {
        let names: Vec<_> = p.segments.iter().map(|n| n.as_str()).collect();
        names.join("::")
    };
    let heading = |word: &str, h: &rocoto_syntax::ast::Heading| {
        let mut out = format!("({word}");
        for e in &h.entries {
            match e {
                HeadingEntry::Attr { name, ty: t } => {
                    out += &format!(" {}: {}", name.name.as_str(), ty(t));
                }
                HeadingEntry::Spread(s) => {
                    out += " ...";
                    out += &s.shape.as_ref().map(path).unwrap_or_default();
                    let except: Vec<_> = s.except.iter().map(|n| n.name.as_str()).collect();
                    if !except.is_empty() {
                        out += &format!(" except {}", except.join(" "));
                    }
                }
            }
        }
        out + ")"
    };
    match &t.kind {
        TypeKind::Named { path: p, args } if args.is_empty() => path(p),
        TypeKind::Named { path: p, args } => {
            let mut out = format!("({}<>", path(p));
            for a in args {
                match a {
                    TypeArg::Type(t) => out += &format!(" {}", ty(t)),
                    TypeArg::Const(n, _) => {
                        let sign = if n.negative { "-" } else { "" };
                        out += &format!(" #{sign}{}", n.text);
                    }
                }
            }
            out + ")"
        }
        TypeKind::Tuple(h) => heading("tuple", h),
        TypeKind::Relation(h) => heading("relation", h),
        TypeKind::Fn { params, result } => {
            let mut out = "(fn".to_owned();
            for p in params {
                out += &format!(" {}", ty(p));
            }
            if let Some(r) = result {
                out += &format!(" -> {}", ty(r));
            }
            out + ")"
        }
        TypeKind::Array(t) => format!("([] {})", ty(t)),
        TypeKind::Optional(t) => format!("(? {})", ty(t)),
    }
}

/// `source`, parsed as a type, as an S-expression.
pub(crate) fn parsed_type(source: &str) -> String {
    match parse_type(source) {
        Ok(t) => ty(&t),
        Err(e) => panic!("{source:?}: {e}"),
    }
}

/// The code of the error `source` gives as a type, and the text it
/// covers.
pub(crate) fn refused_type(source: &str) -> (&'static str, String) {
    match parse_type(source) {
        Ok(t) => panic!("{source:?} parsed as {}", ty(&t)),
        Err(e) => (e.code(), e.span.text(source).unwrap_or_default().to_owned()),
    }
}

/// A pattern as an S-expression: `_`, `a::b`, `#-1`, `"s"`, `(.. #1 #2)`,
/// `(..< _ #2)`, `(@ s p)`, `(| p q)`, `(some() n)`, `(w::r{} a b: p ...)`,
/// `({} a ...rest)`.
pub(crate) fn pattern(p: &Pattern) -> String {
    let end = |e: &Option<Box<Expr>>| e.as_ref().map_or("_".to_owned(), |e| sexp(e));
    let path = |p: &rocoto_syntax::ast::Path| {
        let names: Vec<_> = p.segments.iter().map(|n| n.as_str()).collect();
        names.join("::")
    };
    let fields = |head: String, f: &Fields| {
        let mut out = format!("({head}{{}}");
        for field in &f.fields {
            out += &format!(" {}", field.name.name.as_str());
            if let Some(p) = &field.pattern {
                out += &format!(": {}", pattern(p));
            }
        }
        if let Some(rest) = &f.rest {
            out += " ...";
            out += rest.name.as_ref().map_or("", |n| n.name.as_str());
        }
        out + ")"
    };
    match &p.kind {
        PatternKind::Positional { path: p, fields } => {
            let mut out = format!("({}()", path(p));
            for f in fields {
                out += &format!(" {}", pattern(f));
            }
            out + ")"
        }
        PatternKind::Named { path: p, fields: f } => fields(path(p), f),
        PatternKind::Tuple(f) => fields(String::new(), f),
        PatternKind::Literal(e) => sexp(e),
        PatternKind::Range {
            start,
            end: last,
            inclusive,
        } => {
            let dots = if *inclusive { ".." } else { "..<" };
            format!("({dots} {} {})", end(start), end(last))
        }
        PatternKind::Wildcard => "_".to_owned(),
        PatternKind::Path(p) => {
            let names: Vec<_> = p.segments.iter().map(|n| n.as_str()).collect();
            names.join("::")
        }
        PatternKind::Bind { name, pattern: p } => {
            format!("(@ {} {})", name.name.as_str(), pattern(p))
        }
        PatternKind::Or(alts) => {
            let alts: Vec<_> = alts.iter().map(pattern).collect();
            format!("(| {})", alts.join(" "))
        }
    }
}

/// `source`'s tree as a pattern, as an S-expression.
pub(crate) fn parsed_pattern(source: &str) -> String {
    match parse_pattern(source) {
        Ok(p) => pattern(&p),
        Err(e) => panic!("{source:?}: {e}"),
    }
}

/// The code of the error `source` gives as a pattern, and the text it
/// covers.
pub(crate) fn refused_pattern(source: &str) -> (&'static str, String) {
    match parse_pattern(source) {
        Ok(p) => panic!("{source:?} parsed as {}", pattern(&p)),
        Err(e) => (e.code(), e.span.text(source).unwrap_or_default().to_owned()),
    }
}

fn arrow(a: &Arrow) -> String {
    format!("{} -> {}", a.from.name.as_str(), a.to.name.as_str())
}
