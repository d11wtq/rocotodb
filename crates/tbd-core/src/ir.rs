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

/// The most nodes an expression may have once the views it refers to are
/// expanded. Each view refers only to relvars that existed before it, so
/// expansion always ends, but views of views can double in size at each
/// level: `V2 = V1 JOIN V1`, `V3 = V2 JOIN V2`, ...
///
/// This counts the calls of user-defined operators as written, not their
/// inlined bodies, which [`crate::inline`] bounds one expression at a time.
/// PoC shortcut: so a statement, with or without views, can still inline to
/// more nodes in all than this; main should bound the whole statement.
pub const MAX_EXPANDED_SIZE: usize = 10_000;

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
    /// The depth of the tree. Only for trees already known to be within
    /// [`MAX_DEPTH`], so that its own recursion is bounded.
    pub fn depth(&self) -> usize {
        1 + self
            .children()
            .into_iter()
            .map(ScalarExpr::depth)
            .max()
            .unwrap_or(0)
    }

    /// The number of nodes in the tree. As for [`Self::depth`].
    pub fn size(&self) -> usize {
        1 + self
            .children()
            .into_iter()
            .map(ScalarExpr::size)
            .sum::<usize>()
    }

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

impl RelExpr {
    /// The depth and size of the tree once views are expanded: `view` gives
    /// the shape of each relvar that is a view. Scalar expressions inside
    /// count too. Only for trees already known to be within [`MAX_DEPTH`].
    pub fn shape(&self, view: &dyn Fn(&str) -> Option<Shape>) -> Shape {
        let scalars = |es: &mut dyn Iterator<Item = &ScalarExpr>| {
            es.fold(Shape { depth: 0, size: 0 }, |acc, e| {
                acc.max_depth_sum_size(Shape {
                    depth: e.depth(),
                    size: e.size(),
                })
            })
        };
        let inner = match &self.kind {
            // A view's stored shape is that of a reference to it, which
            // counts one level more than its expression: lowering takes a
            // step to follow it, so a chain of aliases (`V1 = V0`, ...) is
            // bounded by the depth limit.
            RelExprKind::Relvar(name) => return view(name).unwrap_or(Shape { depth: 1, size: 1 }),
            RelExprKind::Literal(tuples) => scalars(&mut tuples.iter().flatten().map(|(_, e)| e)),
            RelExprKind::Restrict(input, p) => input
                .shape(view)
                .max_depth_sum_size(scalars(&mut std::iter::once(p))),
            RelExprKind::Project { input, .. }
            | RelExprKind::Rename(input, _)
            | RelExprKind::Summarize { input, .. } => input.shape(view),
            RelExprKind::Extend(input, adds) => input
                .shape(view)
                .max_depth_sum_size(scalars(&mut adds.iter().map(|(_, e)| e))),
            RelExprKind::Dyadic(_, l, r) => l.shape(view).max_depth_sum_size(r.shape(view)),
        };
        Shape {
            depth: inner.depth.saturating_add(1),
            size: inner.size.saturating_add(1),
        }
    }
}

/// How deep and how large an expression is with its views expanded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    pub depth: usize,
    pub size: usize,
}

impl Shape {
    /// Two subtrees side by side: the deeper one's depth, both sizes.
    fn max_depth_sum_size(self, other: Shape) -> Shape {
        Shape {
            depth: self.depth.max(other.depth),
            size: self.size.saturating_add(other.size),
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

/// The stored definition of a relvar: a base (real) relvar, or a view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelvarDef {
    pub name: String,
    /// Internal id used as the storage prefix. Assigned by the storage engine.
    /// A view has one too, but stores nothing under it.
    pub id: u64,
    pub heading: Heading,
    /// The (single, for now) candidate key. Always non-empty in the PoC,
    /// but for a view with an empty heading.
    pub key: Vec<String>,
    /// For a virtual relvar (a view), what it is defined as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
}

/// A virtual relvar's definition: a relational expression over relvars
/// that existed when it was created, evaluated wherever the view is named.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub expr: RelExpr,
    /// `expr`'s shape with its own views expanded, so that expanding this
    /// one costs nothing to measure.
    pub shape: Shape,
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
    pub body: OperatorBody,
}

/// What an operator computes its result with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum OperatorBody {
    /// A single expression over the parameters, which refers to them as
    /// attributes, by name. Calls are inlined.
    Expr(ScalarExpr),
    /// A WebAssembly module, in the WASM text format, that meets the
    /// contract in `tbd_exec::wasm`: called once per batch of rows, in a
    /// sandbox.
    ///
    /// PoC shortcut: the text format only, written by hand. The end state
    /// is a module compiled from a procedural Tutorial D body on the
    /// server, or an uploaded binary.
    Wasm(String),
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

/// The stored definition of a user-defined, read-only operator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StoredOperator", into = "StoredOperator")]
pub struct OperatorDef {
    pub name: String,
    /// Parameters in declaration order; calls pass arguments positionally.
    pub params: Vec<(String, ScalarType)>,
    pub returns: ScalarType,
    pub body: OperatorBody,
}

/// How an [`OperatorDef`] is stored: an expression body where it always
/// was, so that operators stored before WASM bodies existed still load.
///
/// PoC shortcut: compatibility by hand, for want of a store format version.
#[derive(Serialize, Deserialize)]
struct StoredOperator {
    name: String,
    params: Vec<(String, ScalarType)>,
    returns: ScalarType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    body: Option<ScalarExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wasm: Option<String>,
}

impl TryFrom<StoredOperator> for OperatorDef {
    type Error = &'static str;

    fn try_from(s: StoredOperator) -> Result<Self, Self::Error> {
        let body = match (s.body, s.wasm) {
            (Some(e), None) => OperatorBody::Expr(e),
            (None, Some(w)) => OperatorBody::Wasm(w),
            _ => return Err("an operator needs exactly one of `body` and `wasm`"),
        };
        Ok(OperatorDef {
            name: s.name,
            params: s.params,
            returns: s.returns,
            body,
        })
    }
}

impl From<OperatorDef> for StoredOperator {
    fn from(d: OperatorDef) -> Self {
        let (body, wasm) = match d.body {
            OperatorBody::Expr(e) => (Some(e), None),
            OperatorBody::Wasm(w) => (None, Some(w)),
        };
        StoredOperator {
            name: d.name,
            params: d.params,
            returns: d.returns,
            body,
            wasm,
        }
    }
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
    /// `EXPLAIN [ANALYZE] expr`: describe how a query would be evaluated,
    /// or with ANALYZE evaluate it and describe how it went.
    Explain {
        analyze: bool,
        expr: RelExpr,
    },
    /// `VAR name REAL RELATION { ... } KEY { ... }`
    CreateRelvar {
        name: String,
        heading: Vec<(String, TypeName)>,
        key: Vec<String>,
    },
    /// `VAR name VIRTUAL ( expr )`: a view.
    CreateView {
        name: String,
        expr: RelExpr,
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
