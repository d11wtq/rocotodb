// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Statements, blocks and scripts (§10, "Statements"; §13).
//!
//! ```text
//!   let total = 0;                    Let { total, 0 }
//!   let n: i64 = 0;                   Let { n, i64, 0 }
//!   stored let ids: sequence<i64>;    Let { stored, ids, sequence<i64> }
//!   let r: R key { a } = [];          Let { r, R, keys [{ a }], [] }
//!   virtual let v: _ key { a } = r;   Let { view, v, _, keys [{ a }], r }
//!   stored const MAX: i32 = 100;      Const { stored, MAX, i32, 100 }
//!   total := total + 1;               Assign [total := total + 1]
//!   a := b, b := a;                   Assign [a := b, b := a]
//!   f(x);                             Expr
//!   { let x = 1; x + 1 }              Block { [Let], value: x + 1 }
//! ```
//!
//! A block is an expression: its value is its last expression, if no `;`
//! follows it, and `{}` if one does. A script is the statements at the
//! top level, where `;` only separates them and every value is a result
//! (§13), so it has no value of its own.

use rocoto_ir::Span;

use super::{Expr, Ident, Path, Type, TypeDecl};

/// A statement, and where it was written, without its `;`.
#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    /// What it is.
    pub kind: StmtKind,
    /// Where it was written.
    pub span: Span,
}

/// What a statement is.
#[derive(Clone, Debug, PartialEq)]
pub enum StmtKind {
    /// `let name = value`.
    Let(Let),
    /// `const NAME = value`, which nothing can assign to (§9).
    Const(Const),
    /// `type name = base`, a user-defined type (§3.2).
    Type(TypeDecl),
    /// `a := x`, or `a := x, b := y`: every value is found first, then
    /// all are assigned (§8).
    Assign(Vec<Assign>),
    /// An expression, whose value a block drops and a script returns.
    Expr(Expr),
}

/// `let name = value`.
#[derive(Clone, Debug, PartialEq)]
pub struct Let {
    /// Whether it was written `stored`: in the catalog, and durable (§9).
    pub stored: bool,
    /// The name declared: a path, such as `app::users`, in a namespace
    /// (§12.1). Only a stored object is in one, which the checker checks.
    pub name: Path,
    /// Where the name was written.
    pub name_span: Span,
    /// Its type, if written: `let n: i32 = 0`.
    pub ty: Option<Type>,
    /// Its value, if written. Only a `let` with a type written out, not
    /// `_`, can leave it out, as a relvar that starts empty or a
    /// sequence does, and a view never does (§9).
    pub value: Option<Expr>,
    /// Whether it is a view, `virtual let v = e`: a named expression,
    /// evaluated each time it is read (§9). A view has a value.
    pub view: bool,
    /// Its keys and foreign keys, in order, after its type.
    pub keys: Vec<Key>,
}

/// `key { a, b }`, or `foreign key { a } in r` (§9).
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    /// The attributes, which are names.
    pub names: Vec<Ident>,
    /// For a foreign key, the relvar its values must be found in.
    pub foreign: Option<Path>,
    /// Where it was written, from `key` or `foreign` to its last token.
    pub span: Span,
}

/// `const NAME = value`: a value fixed when it is declared (§9).
#[derive(Clone, Debug, PartialEq)]
pub struct Const {
    /// Whether it was written `stored`: in the catalog, where `alter`
    /// changes it (§9.1).
    pub stored: bool,
    /// The name declared, a path as a `let`'s is.
    pub name: Path,
    /// Where the name was written.
    pub name_span: Span,
    /// Its type, if written: `const MAX: i32 = 100`.
    pub ty: Option<Type>,
    /// Its value.
    pub value: Expr,
}

/// `target := value`.
#[derive(Clone, Debug, PartialEq)]
pub struct Assign {
    /// What is assigned to: a name or a path, never another expression.
    pub target: Path,
    /// Where the target was written.
    pub target_span: Span,
    /// The value assigned.
    pub value: Expr,
}

/// `{ statements; value }`.
///
/// Never empty: `{}` is the empty tuple (§5), and so is `{ a }`, a
/// tuple holding `a`.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// The statements, in order.
    pub stmts: Vec<Stmt>,
    /// The last expression, if no `;` follows it: the block's value.
    pub value: Option<Box<Expr>>,
}

/// The statements of a script, in order (§13).
#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    /// The statements.
    pub stmts: Vec<Stmt>,
}

impl Stmt {
    /// The expressions directly in this statement, in order.
    pub fn exprs(&self) -> Vec<&Expr> {
        match &self.kind {
            StmtKind::Let(l) => l.value.iter().collect(),
            StmtKind::Const(c) => vec![&c.value],
            StmtKind::Type(t) => t.exprs(),
            StmtKind::Assign(assigns) => assigns.iter().map(|a| &a.value).collect(),
            StmtKind::Expr(e) => vec![e],
        }
    }

    /// Whether `self` and `other` are the same, but for their expressions
    /// and where each was written. A `let` with a value is not the same
    /// as one without.
    ///
    /// ```
    /// use rocoto_syntax::parse_script;
    ///
    /// let s = parse_script("let a = 1; a := 1, b := 2; a; c := 3").unwrap().stmts;
    /// let t = parse_script("let a = 9; a := 9, b := 9; 9; c := 9").unwrap().stmts;
    /// assert!(s.iter().zip(&t).all(|(x, y)| x.same_shape(y)));
    /// // A different name, target, or number of targets.
    /// let u = parse_script("let b = 1; a := 1, c := 2; c := 3, d := 4").unwrap().stmts;
    /// assert!([(0, 0), (1, 1), (3, 2)].iter().all(|&(i, j)| !s[i].same_shape(&u[j])));
    /// assert!(!s[0].same_shape(&s[1]) && !s[1].same_shape(&s[2]) && !s[2].same_shape(&s[0]));
    /// // A different type, or a type against none.
    /// let typed = |source| parse_script(source).unwrap().stmts.remove(0);
    /// assert!(typed("let a: i32 = 1").same_shape(&typed("let a: (i32) = 2")));
    /// assert!(!typed("let a: i32 = 1").same_shape(&typed("let a: i64 = 1")));
    /// assert!(!typed("let a: i32 = 1").same_shape(&s[0]) && !s[0].same_shape(&typed("let a: i32 = 1")));
    /// // `stored`, or `const` for `let`.
    /// assert!(!typed("stored let a = 1").same_shape(&s[0]) && !s[0].same_shape(&typed("stored let a = 1")));
    /// assert!(!typed("const a = 1").same_shape(&s[0]) && !s[0].same_shape(&typed("const a = 1")));
    /// ```
    pub fn same_shape(&self, other: &Stmt) -> bool {
        match (&self.kind, &other.kind) {
            (StmtKind::Let(a), StmtKind::Let(b)) => {
                a.stored == b.stored
                    && a.name == b.name
                    && same_type(&a.ty, &b.ty)
                    && a.value.is_some() == b.value.is_some()
                    && a.view == b.view
                    && a.keys.len() == b.keys.len()
                    && a.keys.iter().zip(&b.keys).all(|(x, y)| x.same(y))
            }
            (StmtKind::Const(a), StmtKind::Const(b)) => {
                a.stored == b.stored && a.name == b.name && same_type(&a.ty, &b.ty)
            }
            (StmtKind::Type(a), StmtKind::Type(b)) => a.same_shape(b),
            (StmtKind::Assign(a), StmtKind::Assign(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.target == y.target)
            }
            (StmtKind::Expr(_), StmtKind::Expr(_)) => true,
            _ => false,
        }
    }
}

/// Whether two declarations' types, if written, are the same.
fn same_type(a: &Option<Type>, b: &Option<Type>) -> bool {
    match (a, b) {
        (Some(s), Some(t)) => s.same_tree(t),
        (None, None) => true,
        _ => false,
    }
}

impl Key {
    /// Whether `other` has the same names and target, wherever each was
    /// written.
    fn same(&self, other: &Key) -> bool {
        self.foreign == other.foreign
            && self.names.len() == other.names.len()
            && self
                .names
                .iter()
                .zip(&other.names)
                .all(|(a, b)| a.name == b.name)
    }
}
