// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Scalar expressions, typed and resolved (§6).
//!
//! The checker turns each expression of the AST into an [`Expr`], and
//! everything after it reads only that. So every node already knows
//! what it is, with no names left to look up, and its type:
//!
//! ```text
//!   qty + 1       (qty: i32)
//!
//!   Binary(Add)              i32
//!   ├── Local(qty)           i32
//!   └── Value(1)             i32    the literal took the type expected
//! ```
//!
//! A name is resolved to what it means: a variable in scope
//! ([`ExprKind::Local`]), such as a parameter or the `self` of a type's
//! `where`; a constant ([`ExprKind::Const`]); or a relvar
//! ([`ExprKind::Relvar`]). A literal is already a [`Value`] of its type.
//! An operator on built-in types ([`UnaryOp`], [`BinaryOp`]) keeps only
//! the operator, as its operands' types say which of its meanings it
//! is: `+` on two `i32`s is `i32`'s addition. An operator that a
//! protocol's `impl` gives (§3.6) will be a call to that function.
//!
//! **The IR records types; the checker decides them.** A constructor
//! takes the type the checker worked out, and checks only what holds of
//! every tree, so a tree from the catalog is as safe to walk as one from
//! a script.
//!
//! **Depth.** A tree is at most [`MAX_EXPR_DEPTH`] deep, the same limit
//! the parser has (§6.3), so any expression the parser accepts fits.
//! Each node records its depth as it is made, and a constructor refuses
//! one deeper. Every walk over a tree goes through
//! [`crate::stack::guard`] at each level: cloning, comparing, printing
//! for debugging and dropping, which are written by hand here for that
//! reason. So no tree within the limit can overflow the stack.
//!
//! **Not yet:** relation literals and relational operators (§7), calls,
//! conditionals and the rest of §6, each added with what checks it.

use std::fmt;
use std::mem;

use crate::name::Name;
use crate::qualified::QualifiedName;
use crate::span::Span;
use crate::stack;
use crate::types::{Heading, HeadingError, Type};
use crate::values::{ScalarValue, Value};

/// The deepest an expression may be, counting each node on the way down
/// from its root, the root included. The parser's limit (§6.3).
pub const MAX_EXPR_DEPTH: u32 = 256;

/// An expression: what it is, its type, and where it was written.
pub struct Expr {
    kind: ExprKind,
    ty: Type,
    span: Span,
    depth: u32,
}

/// What an expression is.
#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    /// A literal, already a value of its type: `42`, `"S1"`.
    Value(Value),
    /// A variable in scope: a parameter, a `let` in a body, or the
    /// value a `where` is about, `self` or a field (§3.2).
    Local(Name),
    /// A constant's value (§9).
    Const(QualifiedName),
    /// A relvar's value (§9).
    Relvar(QualifiedName),
    /// `-a` or `not a`.
    Unary {
        /// Which.
        op: UnaryOp,
        /// What it applies to.
        operand: Box<Expr>,
    },
    /// `a op b`.
    Binary {
        /// Which.
        op: BinaryOp,
        /// The left operand.
        lhs: Box<Expr>,
        /// The right operand.
        rhs: Box<Expr>,
    },
    /// `a.f`: a tuple's attribute, or a declared type's field (§6).
    Field {
        /// The tuple or value it is read from.
        of: Box<Expr>,
        /// The attribute or field.
        name: Name,
    },
    /// `{ a: x, b: y }`, its attributes sorted by name, as its
    /// heading's are (§3.3).
    Tuple(Vec<(Name, Expr)>),
}

/// A prefix operator on built-in types (§6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    /// `-a`.
    Neg,
    /// `not a`.
    Not,
}

/// An infix operator on built-in scalar types (§6). The relational
/// meanings of `-`, `^` and the comparisons (§7.1) are not these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    /// `+`.
    Add,
    /// `-`.
    Sub,
    /// `*`.
    Mul,
    /// `/`, which truncates toward zero on integers (§3.1).
    Div,
    /// `=`.
    Eq,
    /// `!=`.
    Ne,
    /// `<`.
    Lt,
    /// `<=`.
    Le,
    /// `>`.
    Gt,
    /// `>=`.
    Ge,
    /// `and`.
    And,
    /// `or`.
    Or,
    /// `^`: exclusive or, true when exactly one side is.
    Xor,
}

/// Why an expression could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExprError {
    /// It would be deeper than [`MAX_EXPR_DEPTH`].
    TooDeep {
        /// How deep.
        depth: u32,
    },
    /// A tuple's attributes don't make a heading, as when a name appears
    /// twice.
    Heading(HeadingError),
}

impl Expr {
    fn leaf(kind: ExprKind, ty: Type, span: Span) -> Self {
        Expr {
            kind,
            ty,
            span,
            depth: 1,
        }
    }

    /// A literal: `v`, of its own type.
    ///
    /// ```
    /// use rocoto_ir::expr::Expr;
    /// use rocoto_ir::types::{IntType, Type};
    /// use rocoto_ir::values::IntValue;
    /// use rocoto_ir::Span;
    ///
    /// let e = Expr::value(IntValue::I32(1).into(), Span::new(0, 1));
    /// assert_eq!(e.ty(), &Type::from(IntType::I32));
    /// ```
    pub fn value(v: Value, span: Span) -> Self {
        let ty = v.ty();
        Expr::leaf(ExprKind::Value(v), ty, span)
    }

    /// A variable in scope, of type `ty`.
    pub fn local(name: Name, ty: Type, span: Span) -> Self {
        Expr::leaf(ExprKind::Local(name), ty, span)
    }

    /// The constant `name`, of type `ty`.
    pub fn constant(name: QualifiedName, ty: Type, span: Span) -> Self {
        Expr::leaf(ExprKind::Const(name), ty, span)
    }

    /// The relvar `name`, whose heading is `heading`.
    pub fn relvar(name: QualifiedName, heading: Heading, span: Span) -> Self {
        Expr::leaf(ExprKind::Relvar(name), Type::Relation(heading), span)
    }

    /// `op operand`, of type `ty`.
    pub fn unary(op: UnaryOp, operand: Expr, ty: Type, span: Span) -> Result<Self, ExprError> {
        let depth = operand_depth(&[&operand]);
        let kind = || ExprKind::Unary {
            op,
            operand: Box::new(operand),
        };
        Expr::checked(depth, kind, ty, span)
    }

    /// `lhs op rhs`, of type `ty`.
    pub fn binary(
        op: BinaryOp,
        lhs: Expr,
        rhs: Expr,
        ty: Type,
        span: Span,
    ) -> Result<Self, ExprError> {
        let depth = operand_depth(&[&lhs, &rhs]);
        let kind = || ExprKind::Binary {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        };
        Expr::checked(depth, kind, ty, span)
    }

    /// `of.name`, of type `ty`.
    pub fn field(of: Expr, name: Name, ty: Type, span: Span) -> Result<Self, ExprError> {
        let depth = operand_depth(&[&of]);
        let kind = || ExprKind::Field {
            of: Box::new(of),
            name,
        };
        Expr::checked(depth, kind, ty, span)
    }

    /// The tuple of `attributes`, whose heading is their names and
    /// types, if they make one.
    ///
    /// ```
    /// use rocoto_ir::expr::Expr;
    /// use rocoto_ir::values::IntValue;
    /// use rocoto_ir::Span;
    ///
    /// let one = || Expr::value(IntValue::I64(1).into(), Span::new(0, 1));
    /// let t = Expr::tuple(vec![("b".into(), one()), ("a".into(), one())], Span::new(0, 14));
    /// assert_eq!(t.unwrap().ty().to_string(), "tuple { a: i64, b: i64 }");
    /// ```
    pub fn tuple(mut attributes: Vec<(Name, Expr)>, span: Span) -> Result<Self, ExprError> {
        let heading = Heading::new(attributes.iter().map(|(n, e)| (n.clone(), e.ty.clone())))
            .map_err(ExprError::Heading)?;
        attributes.sort_by(|a, b| a.0.cmp(&b.0));
        let depth = attributes.iter().map(|(_, e)| e.depth).max();
        Expr::checked(
            depth.unwrap_or(0),
            || ExprKind::Tuple(attributes),
            Type::Tuple(heading),
            span,
        )
    }

    /// `kind`, a node whose deepest part is `deepest` deep, if it is
    /// within the depth limit. `kind` is made only then, so a refused
    /// node's parts are dropped with it.
    fn checked(
        deepest: u32,
        kind: impl FnOnce() -> ExprKind,
        ty: Type,
        span: Span,
    ) -> Result<Self, ExprError> {
        let depth = deepest.saturating_add(1);
        if depth > MAX_EXPR_DEPTH {
            return Err(ExprError::TooDeep { depth });
        }
        Ok(Expr {
            kind: kind(),
            ty,
            span,
            depth,
        })
    }

    /// What it is.
    pub fn kind(&self) -> &ExprKind {
        &self.kind
    }

    /// Its type.
    pub fn ty(&self) -> &Type {
        &self.ty
    }

    /// Where it was written.
    pub fn span(&self) -> Span {
        self.span
    }

    /// How deep it is: 1 for a leaf, and 1 more than its deepest part
    /// for any other node.
    pub fn depth(&self) -> u32 {
        self.depth
    }
}

/// The depth of the deepest of `operands`.
fn operand_depth(operands: &[&Expr]) -> u32 {
    operands.iter().map(|e| e.depth).max().unwrap_or(0)
}

impl Clone for Expr {
    fn clone(&self) -> Self {
        stack::guard(|| Expr {
            kind: self.kind.clone(),
            ty: self.ty.clone(),
            span: self.span,
            depth: self.depth,
        })
    }
}

/// Two expressions are equal when they are the same tree, with the same
/// types and spans.
impl PartialEq for Expr {
    fn eq(&self, other: &Self) -> bool {
        stack::guard(|| {
            self.depth == other.depth
                && self.span == other.span
                && self.ty == other.ty
                && self.kind == other.kind
        })
    }
}

impl fmt::Debug for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        stack::guard(|| {
            f.debug_struct("Expr")
                .field("kind", &self.kind)
                .field("ty", &self.ty)
                .field("span", &self.span)
                .finish()
        })
    }
}

/// Frees its parts inside the guard, since dropping a tree recurses.
impl Drop for Expr {
    fn drop(&mut self) {
        let kind = mem::replace(
            &mut self.kind,
            ExprKind::Value(ScalarValue::Bool(false).into()),
        );
        stack::guard(move || drop(kind));
    }
}

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExprError::TooDeep { depth } => write!(
                f,
                "an expression {depth} deep is deeper than the {MAX_EXPR_DEPTH} allowed"
            ),
            ExprError::Heading(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ExprError {}
