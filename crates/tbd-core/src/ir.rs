//! The relational algebra IR.
//!
//! Every language frontend (Tutorial D today, maybe something else later)
//! lowers to these types. The type checker, the executor and the catalog all
//! work in terms of the IR, never in terms of any particular surface syntax.

use serde::{Deserialize, Serialize};

use crate::Span;
use crate::types::{Heading, ScalarType, UserType, Value};

/// The deepest expression tree that anything may hand to the type checker or
/// the engine, whether parsed or produced by [`crate::inline`]. Everything
/// downstream (type checking, lowering, DataFusion, even dropping the tree)
/// recurses over it, so this bound keeps hostile input from overflowing the
/// stack and taking the server down. DataFusion is the deepest recurser: in
/// a debug build on a 2 MiB thread stack it overflows somewhere past 100.
pub const MAX_DEPTH: usize = 64;

/// A relation-valued expression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelExpr {
    pub kind: RelExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RelExprKind {
    /// A reference to a relvar by name.
    Relvar(String),
    /// A relation literal: `RELATION { TUPLE { ... }, ... }`. Every tuple is
    /// a list of `(attribute, expression)` pairs in source order. The
    /// expressions refer to no attributes.
    Literal(Vec<Vec<(String, ScalarExpr)>>),
    /// `r WHERE p`
    Restrict(Box<RelExpr>, ScalarExpr),
    /// `r { a, b }` (or `r { ALL BUT c }` with `all_but` set).
    Project {
        input: Box<RelExpr>,
        attrs: Vec<String>,
        all_but: bool,
    },
    /// `r RENAME { a AS b, ... }`
    Rename(Box<RelExpr>, Vec<(String, String)>),
    /// `EXTEND r : { a := expr, ... }`
    Extend(Box<RelExpr>, Vec<(String, ScalarExpr)>),
    /// `SUMMARIZE r BY { a, ... } : { n := COUNT(), ... }`
    Summarize {
        input: Box<RelExpr>,
        by: Vec<String>,
        aggs: Vec<(String, Aggregate)>,
    },
    /// A dyadic operator such as `JOIN`, `UNION` or `MINUS`.
    Dyadic(DyadicOp, Box<RelExpr>, Box<RelExpr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DyadicOp {
    /// Natural join.
    Join,
    Union,
    Intersect,
    Minus,
    /// Semijoin: tuples of the left with a match on the right.
    Matching,
    /// Semidifference: tuples of the left with no match on the right.
    NotMatching,
}

impl DyadicOp {
    pub fn keyword(self) -> &'static str {
        match self {
            DyadicOp::Join => "JOIN",
            DyadicOp::Union => "UNION",
            DyadicOp::Intersect => "INTERSECT",
            DyadicOp::Minus => "MINUS",
            DyadicOp::Matching => "MATCHING",
            DyadicOp::NotMatching => "NOT MATCHING",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Aggregate {
    pub func: AggFunc,
    /// The attribute aggregated over; `None` only for `COUNT()`.
    pub arg: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AggFunc {
    Count,
    Sum,
    Min,
    Max,
}

/// A scalar-valued expression, evaluated per tuple.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScalarExpr {
    pub kind: ScalarExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ScalarExprKind {
    Attr(String),
    Literal(Value),
    Not(Box<ScalarExpr>),
    Neg(Box<ScalarExpr>),
    Binary(BinOp, Box<ScalarExpr>, Box<ScalarExpr>),
    /// A call of a read-only operator by name, e.g. `LENGTH(name)`.
    /// Resolved by the type checker; see [`crate::operators`]. Selectors
    /// (`POINT(1, 2)`) and component access (`THE_X(p)`) are calls too.
    Call(String, Vec<ScalarExpr>),
    /// A value of a user-defined type, built from its named components in
    /// declaration order. Only [`crate::inline`] produces this, from a
    /// selector call.
    Possrep(Vec<(String, ScalarExpr)>),
    /// One component of a value of a user-defined type. Only
    /// [`crate::inline`] produces this, from a `THE_` call.
    Component(Box<ScalarExpr>, String),
    /// A value of the named user-defined type, given only if the condition
    /// holds: evaluation fails otherwise. Only [`crate::inline`] produces
    /// this, from a selector call of a type with a constraint.
    Checked {
        value: Box<ScalarExpr>,
        condition: Box<ScalarExpr>,
        type_name: String,
    },
    /// `value`, once `first` have been evaluated for their errors alone.
    /// Only [`crate::inline`] produces this, from the arguments of a call
    /// that its operator's body never uses: a call evaluates them all.
    After {
        first: Vec<ScalarExpr>,
        value: Box<ScalarExpr>,
    },
}

impl ScalarExpr {
    /// The expressions directly inside this one.
    pub fn children(&self) -> Vec<&ScalarExpr> {
        match &self.kind {
            ScalarExprKind::Attr(_) | ScalarExprKind::Literal(_) => vec![],
            ScalarExprKind::Not(e) | ScalarExprKind::Neg(e) | ScalarExprKind::Component(e, _) => {
                vec![e]
            }
            ScalarExprKind::Binary(_, l, r) => vec![l, r],
            ScalarExprKind::Call(_, args) => args.iter().collect(),
            ScalarExprKind::Possrep(fields) => fields.iter().map(|(_, e)| e).collect(),
            ScalarExprKind::Checked {
                value, condition, ..
            } => vec![value, condition],
            ScalarExprKind::After { first, value } => {
                first.iter().chain(std::iter::once(&**value)).collect()
            }
        }
    }
}

/// A type as a declaration names it. The type checker resolves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TypeName {
    /// One of the built-in types (never [`ScalarType::User`]).
    Builtin(ScalarType),
    /// A user-defined type.
    Named(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Add,
    Sub,
    Mul,
    Div,
    /// `||`, string concatenation.
    Concat,
}

/// A database constraint: a named boolean condition that must hold after
/// every transaction commits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConstraintExpr {
    /// `IS_EMPTY(r)`: holds if `r` evaluates to the empty relation.
    IsEmpty(RelExpr),
}

/// The stored definition of a base relvar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelvarDef {
    pub name: String,
    /// Internal id used as the storage prefix. Assigned by the storage engine.
    pub id: u64,
    pub heading: Heading,
    /// The (single, for now) candidate key. Always non-empty in the PoC.
    pub key: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConstraintDef {
    pub name: String,
    pub expr: ConstraintExpr,
}

/// A user-defined, read-only operator as declared: its types are names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperatorDecl {
    pub name: String,
    pub params: Vec<(String, TypeName)>,
    pub returns: TypeName,
    pub body: ScalarExpr,
}

/// The stored definition of a user-defined type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypeDef {
    pub ty: UserType,
    /// Which possrep values are values of the type: a BOOLEAN expression
    /// that refers to the components as attributes, by name. Every
    /// selector call checks it.
    pub constraint: Option<ScalarExpr>,
}

/// The stored definition of a user-defined, read-only operator whose body
/// is a single expression over its parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperatorDef {
    pub name: String,
    /// Parameters in declaration order; calls pass arguments positionally.
    pub params: Vec<(String, ScalarType)>,
    pub returns: ScalarType,
    /// Refers to parameters as attributes, by name.
    pub body: ScalarExpr,
}

/// A statement: the unit a frontend hands to the executor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Statement {
    pub kind: StatementKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StatementKind {
    /// Evaluate a relational expression and return the result.
    Query(RelExpr),
    /// `VAR name REAL RELATION { ... } KEY { ... }`
    CreateRelvar {
        name: String,
        heading: Vec<(String, TypeName)>,
        key: Vec<String>,
    },
    /// `TYPE name POSSREP { component T, ... [CONSTRAINT expr] }`
    CreateType {
        name: String,
        components: Vec<(String, TypeName)>,
        /// Over the components, by name; must be BOOLEAN.
        constraint: Option<ScalarExpr>,
    },
    /// `CONSTRAINT name expr`
    CreateConstraint {
        name: String,
        expr: ConstraintExpr,
    },
    /// `OPERATOR name (p T, ...) RETURNS T; RETURN expr; END OPERATOR`
    CreateOperator(OperatorDecl),
    /// `INSERT r expr`
    Insert {
        relvar: String,
        source: RelExpr,
    },
    /// `DELETE r WHERE p` (`None` deletes everything).
    Delete {
        relvar: String,
        predicate: Option<ScalarExpr>,
    },
    /// `UPDATE r WHERE p : { a := expr, ... }`
    Update {
        relvar: String,
        predicate: Option<ScalarExpr>,
        assignments: Vec<(String, ScalarExpr)>,
    },
    Begin,
    Commit,
    Rollback,
}
