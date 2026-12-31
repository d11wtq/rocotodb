// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Statements and blocks (§10, "Statements").
//!
//! ```text
//!   let total = 0;                    Let { total, 0 }
//!   f(x);                             Expr
//!   { let x = 1; x + 1 }              Block { [Let], value: x + 1 }
//! ```
//!
//! A block is an expression: its value is its last expression, if no `;`
//! follows it, and `{}` if one does.

use rocoto_ir::Span;

use super::{Expr, Ident};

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
    /// An expression, whose value a block drops.
    Expr(Expr),
}

/// `let name = value`.
#[derive(Clone, Debug, PartialEq)]
pub struct Let {
    /// The name declared.
    pub name: Ident,
    /// Its value.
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

impl Stmt {
    /// The expressions directly in this statement, in order.
    pub fn exprs(&self) -> Vec<&Expr> {
        match &self.kind {
            StmtKind::Let(l) => vec![&l.value],
            StmtKind::Expr(e) => vec![e],
        }
    }

    /// Whether `self` and `other` are the same, but for their expressions
    /// and where each was written.
    ///
    /// ```
    /// use rocoto_syntax::ast::{Block, ExprKind};
    /// use rocoto_syntax::parse_expr;
    ///
    /// let stmts = |source| match parse_expr(source).unwrap().kind {
    ///     ExprKind::Block(Block { stmts, .. }) => stmts,
    ///     _ => panic!(),
    /// };
    /// let s = stmts("{ let a = 1; a; }");
    /// assert!(s.iter().zip(&stmts("{ let a = 9; 9; }")).all(|(x, y)| x.same_shape(y)));
    /// assert!(!s[0].same_shape(&stmts("{ let b = 1; }")[0]));
    /// assert!(!s[0].same_shape(&s[1]) && !s[1].same_shape(&s[0]));
    /// ```
    pub fn same_shape(&self, other: &Stmt) -> bool {
        match (&self.kind, &other.kind) {
            (StmtKind::Let(a), StmtKind::Let(b)) => a.name.name == b.name.name,
            (StmtKind::Expr(_), StmtKind::Expr(_)) => true,
            _ => false,
        }
    }
}
