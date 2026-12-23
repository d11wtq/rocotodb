//! Static type checking of the IR.
//!
//! The checker infers the heading of every relational expression and the
//! type of every scalar expression, against a [`Catalog`] that knows the
//! relvars visible to the current transaction. It runs *before* the IR is
//! handed to the execution engine, so users only ever see errors phrased in
//! relational terms, never errors from the engine underneath.
//!
//! Declarations name their types; [`resolve_type`] and its kin turn the
//! names into [`ScalarType`]s, and the executor stores what they return.

use std::collections::BTreeSet;

use thiserror::Error;

use crate::Span;
use crate::ir::*;
use crate::operators;
use crate::types::{Heading, ScalarType, UserType};

/// Read access to relvar definitions, as of some transaction's snapshot.
pub trait Catalog {
    fn relvar(&self, name: &str) -> Option<RelvarDef>;

    /// A user-defined operator. Built-ins are not in the catalog.
    fn operator(&self, _name: &str) -> Option<OperatorDef> {
        None
    }

    /// A user-defined type's definition, with its constraint.
    fn type_def(&self, _name: &str) -> Option<TypeDef> {
        None
    }

    /// A user-defined type.
    fn user_type(&self, name: &str) -> Option<UserType> {
        self.type_def(name).map(|d| d.ty)
    }
}

/// The most components, counted through nested types, that one type may
/// hold. A type carries its components' definitions (see
/// [`crate::types`]), so without a limit each declaration with two
/// components of the previous type would double what is stored.
pub const MAX_TYPE_SIZE: usize = 1024;

/// Resolves a declared type.
pub fn resolve_type(t: &TypeName, span: Span, cat: &dyn Catalog) -> Result<ScalarType> {
    match t {
        TypeName::Builtin(t) => Ok(t.clone()),
        TypeName::Named(name) => match cat.user_type(name) {
            Some(t) => Ok(ScalarType::User(Box::new(t))),
            None => err(span, format!("no type named `{name}`")),
        },
    }
}

/// Resolves declared attributes, parameters or components: `what` names
/// them in errors.
fn resolve_attrs(
    attrs: &[(String, TypeName)],
    what: &str,
    span: Span,
    cat: &dyn Catalog,
) -> Result<Vec<(String, ScalarType)>> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(attrs.len());
    for (name, t) in attrs {
        if !seen.insert(name) {
            return err(span, format!("{what} `{name}` is declared twice"));
        }
        out.push((name.clone(), resolve_type(t, span, cat)?));
    }
    Ok(out)
}

/// Resolves a relvar's declared heading.
pub fn resolve_heading(
    attrs: &[(String, TypeName)],
    span: Span,
    cat: &dyn Catalog,
) -> Result<Heading> {
    Ok(resolve_attrs(attrs, "attribute", span, cat)?
        .into_iter()
        .collect())
}

/// Resolves a new type and checks its constraint. Its selector is an
/// operator named after it, so the name must be free as an operator too.
pub fn resolve_user_type(
    name: &str,
    components: &[(String, TypeName)],
    constraint: Option<&ScalarExpr>,
    span: Span,
    cat: &dyn Catalog,
) -> Result<TypeDef> {
    if cat.user_type(name).is_some()
        || matches!(
            name,
            "INTEGER" | "INT" | "CHAR" | "CHARACTER" | "BOOLEAN" | "BOOL"
        )
    {
        return err(span, format!("type `{name}` already exists"));
    }
    if name.starts_with("THE_") {
        return err(span, "names starting with THE_ are for possrep components");
    }
    if operators::resolve(name, cat).is_some() {
        return err(span, format!("operator `{name}` already exists"));
    }
    if components.is_empty() {
        return err(span, "a possrep needs at least one component");
    }
    let t = UserType {
        name: name.to_string(),
        components: resolve_attrs(components, "component", span, cat)?,
    };
    // Every stored type is within the limit, so resolving the components
    // above loaded at most that much per component.
    if t.size() > MAX_TYPE_SIZE {
        return err(
            span,
            format!("type `{name}` nests more than {MAX_TYPE_SIZE} components in all"),
        );
    }
    if let Some(c) = constraint {
        let components: Heading = t.components.iter().cloned().collect();
        let got = check_scalar(c, &components, cat)?;
        if got != ScalarType::Boolean {
            return err(
                c.span,
                format!("a type constraint must be BOOLEAN, found {got}"),
            );
        }
    }
    Ok(TypeDef {
        ty: t,
        constraint: constraint.cloned(),
    })
}

/// Resolves and checks a new operator (see [`check_operator`]).
pub fn resolve_operator(decl: &OperatorDecl, span: Span, cat: &dyn Catalog) -> Result<OperatorDef> {
    let def = OperatorDef {
        name: decl.name.clone(),
        params: resolve_attrs(&decl.params, "parameter", span, cat)?,
        returns: resolve_type(&decl.returns, span, cat)?,
        body: decl.body.clone(),
    };
    check_operator(&def, span, cat)?;
    Ok(def)
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct TypeError {
    pub message: String,
    pub span: Span,
}

fn err<T>(span: Span, message: impl Into<String>) -> Result<T> {
    Err(TypeError {
        message: message.into(),
        span,
    })
}

pub type Result<T> = std::result::Result<T, TypeError>;

/// Checks a statement. For queries, returns the heading of the result.
pub fn check_statement(stmt: &Statement, cat: &dyn Catalog) -> Result<Option<Heading>> {
    match &stmt.kind {
        StatementKind::Query(expr) => check_query(expr, cat).map(Some),
        StatementKind::Explain { expr, .. } => {
            check_query(expr, cat)?;
            Ok(None)
        }
        StatementKind::CreateView { name, expr } => {
            resolve_view(name, expr, stmt.span, cat)?;
            Ok(None)
        }
        StatementKind::CreateRelvar { name, heading, key } => {
            if cat.relvar(name).is_some() {
                return err(stmt.span, format!("relvar `{name}` already exists"));
            }
            let h = resolve_heading(heading, stmt.span, cat)?;
            if key.is_empty() {
                return err(stmt.span, "a relvar needs a non-empty KEY in this version");
            }
            let mut seen = BTreeSet::new();
            for k in key {
                if !h.contains(k) {
                    return err(
                        stmt.span,
                        format!("KEY attribute `{k}` is not in the heading"),
                    );
                }
                if !seen.insert(k) {
                    return err(stmt.span, format!("KEY attribute `{k}` is listed twice"));
                }
            }
            Ok(None)
        }
        StatementKind::CreateOperator(decl) => {
            resolve_operator(decl, stmt.span, cat)?;
            Ok(None)
        }
        StatementKind::CreateType {
            name,
            components,
            constraint,
        } => {
            resolve_user_type(name, components, constraint.as_ref(), stmt.span, cat)?;
            Ok(None)
        }
        StatementKind::CreateConstraint { expr, .. } => {
            check_constraint(expr, cat)?;
            Ok(None)
        }
        StatementKind::Insert { relvar, source } => {
            let def = lookup_base(relvar, stmt.span, cat)?;
            let src = check_query(source, cat)?;
            if src != def.heading {
                return err(
                    source.span,
                    format!(
                        "cannot insert a relation with heading {src} into `{relvar}`, whose heading is {}",
                        def.heading
                    ),
                );
            }
            Ok(None)
        }
        StatementKind::Delete { relvar, predicate } => {
            let def = lookup_base(relvar, stmt.span, cat)?;
            if let Some(p) = predicate {
                expect_type(p, &def.heading, ScalarType::Boolean, cat)?;
            }
            Ok(None)
        }
        StatementKind::Update {
            relvar,
            predicate,
            assignments,
        } => {
            let def = lookup_base(relvar, stmt.span, cat)?;
            if let Some(p) = predicate {
                expect_type(p, &def.heading, ScalarType::Boolean, cat)?;
            }
            let mut seen = BTreeSet::new();
            for (attr, expr) in assignments {
                let Some(ty) = def.heading.get(attr) else {
                    return err(expr.span, format!("`{relvar}` has no attribute `{attr}`"));
                };
                if !seen.insert(attr) {
                    return err(expr.span, format!("attribute `{attr}` is assigned twice"));
                }
                expect_type(expr, &def.heading, ty.clone(), cat)?;
            }
            Ok(None)
        }
        StatementKind::Begin | StatementKind::Commit | StatementKind::Rollback => Ok(None),
    }
}

/// Checks a new operator: its name is free, its parameters are distinct,
/// and its body has the declared type given only the parameters. A WASM
/// body is opaque here: the executor checks it against its signature.
///
/// The body can call only operators that already exist, and an operator
/// cannot be redefined, so calls between operators can never form a cycle.
fn check_operator(def: &OperatorDef, span: Span, cat: &dyn Catalog) -> Result<()> {
    let name = &def.name;
    if operators::resolve(name, cat).is_some() {
        return err(span, format!("operator `{name}` already exists"));
    }
    if name.starts_with("THE_") {
        return err(span, "names starting with THE_ are for possrep components");
    }
    let body = match &def.body {
        OperatorBody::Expr(body) => body,
        OperatorBody::Wasm(_) => {
            // PoC shortcut: the types that the WASM contract can carry.
            let carried = |t: &ScalarType| matches!(t, ScalarType::Integer | ScalarType::Char);
            if !def.params.iter().all(|(_, t)| carried(t)) || def.returns != ScalarType::Integer {
                return err(
                    span,
                    "a WASM operator takes INTEGER and CHAR parameters and returns INTEGER",
                );
            }
            return Ok(());
        }
    };
    let params: Heading = def.params.iter().cloned().collect();
    let got = check_scalar(body, &params, cat)?;
    if got != def.returns {
        return err(
            body.span,
            format!("`{name}` returns {}, but its body is {got}", def.returns),
        );
    }
    Ok(())
}

pub fn check_constraint(expr: &ConstraintExpr, cat: &dyn Catalog) -> Result<()> {
    match expr {
        ConstraintExpr::IsEmpty(r) => check_query(r, cat).map(|_| ()),
    }
}

/// Checks a whole relational expression, as a statement holds it: its
/// heading, and its size once the views it names are expanded.
pub fn check_query(expr: &RelExpr, cat: &dyn Catalog) -> Result<Heading> {
    let heading = check_rel(expr, cat)?;
    expanded(expr, 0, cat)?;
    Ok(heading)
}

/// The shape of `expr` with its views expanded and `levels` more on top,
/// within the limits.
fn expanded(expr: &RelExpr, levels: usize, cat: &dyn Catalog) -> Result<Shape> {
    let mut shape = expr.shape(&|name| cat.relvar(name).and_then(|d| d.view).map(|v| v.shape));
    shape.depth = shape.depth.saturating_add(levels);
    if shape.depth > MAX_DEPTH {
        return err(
            expr.span,
            format!(
                "expression is nested too deeply once views are expanded (the limit is {MAX_DEPTH} levels)"
            ),
        );
    }
    if shape.size > MAX_EXPANDED_SIZE {
        return err(
            expr.span,
            format!(
                "expression is too large once views are expanded ({} nodes, the limit is {MAX_EXPANDED_SIZE})",
                shape.size
            ),
        );
    }
    Ok(shape)
}

/// Resolves a new view: its name is free, and its expression checks.
///
/// PoC shortcut: a view's key is its whole heading, which is always a key
/// of a relation. Tutorial D infers keys from the expression (a projection
/// that keeps a key keeps it), or lets the definition declare them.
pub fn resolve_view(
    name: &str,
    expr: &RelExpr,
    span: Span,
    cat: &dyn Catalog,
) -> Result<(Heading, View)> {
    if cat.relvar(name).is_some() {
        return err(span, format!("relvar `{name}` already exists"));
    }
    let heading = check_rel(expr, cat)?;
    // The shape of a reference to the view, one level above its expression,
    // so a view is only accepted if naming it stays within the limits.
    let shape = expanded(expr, 1, cat)?;
    Ok((
        heading,
        View {
            expr: expr.clone(),
            shape,
        },
    ))
}

fn lookup(name: &str, span: Span, cat: &dyn Catalog) -> Result<RelvarDef> {
    match cat.relvar(name) {
        Some(def) => Ok(def),
        None => err(span, format!("no relvar named `{name}`")),
    }
}

/// A relvar that can be updated: a base relvar, not a view.
///
/// PoC shortcut: views are read-only. Tutorial D lets a view be updated
/// wherever the update can be translated into updates of the relvars it
/// is defined over (insert into a restriction inserts into its input, if
/// the tuple satisfies the condition).
fn lookup_base(name: &str, span: Span, cat: &dyn Catalog) -> Result<RelvarDef> {
    let def = lookup(name, span, cat)?;
    if def.view.is_some() {
        return err(
            span,
            format!("`{name}` is a view, and views cannot be updated yet"),
        );
    }
    Ok(def)
}

/// Infers the heading of a relational expression.
pub fn check_rel(expr: &RelExpr, cat: &dyn Catalog) -> Result<Heading> {
    let span = expr.span;
    match &expr.kind {
        RelExprKind::Relvar(name) => lookup(name, span, cat).map(|d| d.heading),

        RelExprKind::Literal(tuples) => {
            let Some(first) = tuples.first() else {
                return err(span, "empty relation literals are not supported yet");
            };
            // The expressions see no attributes: a literal has no input.
            let tuple_heading = |t: &[(String, ScalarExpr)]| -> Result<Heading> {
                let mut h = Heading::new();
                for (attr, e) in t {
                    if !h.insert(attr.clone(), check_scalar(e, &Heading::new(), cat)?) {
                        return err(span, format!("attribute `{attr}` appears twice in a tuple"));
                    }
                }
                Ok(h)
            };
            let heading = tuple_heading(first)?;
            for t in &tuples[1..] {
                let h = tuple_heading(t)?;
                if h != heading {
                    return err(
                        span,
                        format!(
                            "tuples in a relation literal must share a heading: {heading} vs {h}"
                        ),
                    );
                }
            }
            Ok(heading)
        }

        RelExprKind::Restrict(input, pred) => {
            let h = check_rel(input, cat)?;
            expect_type(pred, &h, ScalarType::Boolean, cat)?;
            Ok(h)
        }

        RelExprKind::Project {
            input,
            attrs,
            all_but,
        } => {
            let h = check_rel(input, cat)?;
            for a in attrs {
                if !h.contains(a) {
                    return err(span, format!("cannot project on `{a}`: not in heading {h}"));
                }
            }
            Ok(if *all_but {
                h.iter()
                    .filter(|(n, _)| !attrs.iter().any(|a| a == n))
                    .map(|(n, t)| (n.to_string(), t.clone()))
                    .collect()
            } else {
                h.iter()
                    .filter(|(n, _)| attrs.iter().any(|a| a == n))
                    .map(|(n, t)| (n.to_string(), t.clone()))
                    .collect()
            })
        }

        RelExprKind::Rename(input, pairs) => {
            let h = check_rel(input, cat)?;
            let mut out = h.clone();
            for (from, _) in pairs {
                if out.remove(from).is_none() {
                    return err(span, format!("cannot rename `{from}`: not in heading {h}"));
                }
            }
            for (from, to) in pairs {
                let ty = h.get(from).expect("checked above").clone();
                if !out.insert(to.clone(), ty) {
                    return err(
                        span,
                        format!("cannot rename to `{to}`: attribute already exists"),
                    );
                }
            }
            Ok(out)
        }

        RelExprKind::Extend(input, adds) => {
            let mut h = check_rel(input, cat)?;
            for (name, e) in adds {
                // Each new attribute may refer to the ones added before it.
                let ty = check_scalar(e, &h, cat)?;
                if !h.insert(name.clone(), ty) {
                    return err(
                        e.span,
                        format!("cannot EXTEND with `{name}`: attribute already exists"),
                    );
                }
            }
            Ok(h)
        }

        RelExprKind::Summarize { input, by, aggs } => {
            let h = check_rel(input, cat)?;
            let mut out = Heading::new();
            for a in by {
                let Some(ty) = h.get(a) else {
                    return err(
                        span,
                        format!("cannot summarize by `{a}`: not in heading {h}"),
                    );
                };
                out.insert(a.clone(), ty.clone());
            }
            for (name, agg) in aggs {
                let ty = check_aggregate(agg, &h)?;
                if !out.insert(name.clone(), ty) {
                    return err(agg.span, format!("attribute `{name}` is defined twice"));
                }
            }
            Ok(out)
        }

        RelExprKind::Dyadic(op, l, r) => {
            let lh = check_rel(l, cat)?;
            let rh = check_rel(r, cat)?;
            match op {
                DyadicOp::Union | DyadicOp::Intersect | DyadicOp::Minus => {
                    if lh != rh {
                        return err(
                            span,
                            format!(
                                "{} needs operands with the same heading: {lh} vs {rh}",
                                op.keyword()
                            ),
                        );
                    }
                    Ok(lh)
                }
                DyadicOp::Join | DyadicOp::Matching | DyadicOp::NotMatching => {
                    let mut out = lh.clone();
                    for (name, ty) in rh.iter() {
                        match lh.get(name) {
                            Some(lty) if lty != ty => {
                                return err(
                                    span,
                                    format!(
                                        "common attribute `{name}` is {lty} on the left but {ty} on the right"
                                    ),
                                );
                            }
                            Some(_) => {}
                            None => {
                                out.insert(name, ty.clone());
                            }
                        }
                    }
                    Ok(if *op == DyadicOp::Join { out } else { lh })
                }
            }
        }
    }
}

fn check_aggregate(agg: &Aggregate, h: &Heading) -> Result<ScalarType> {
    let arg_ty = match &agg.arg {
        None => None,
        Some(a) => match h.get(a) {
            Some(t) => Some(t),
            None => return err(agg.span, format!("no attribute `{a}` in heading {h}")),
        },
    };
    match (agg.func, arg_ty) {
        (AggFunc::Count, None) => Ok(ScalarType::Integer),
        (AggFunc::Count, Some(_)) => err(agg.span, "COUNT takes no argument: use COUNT()"),
        (_, None) => err(agg.span, "this aggregate needs an attribute argument"),
        (AggFunc::Sum, Some(ScalarType::Integer)) => Ok(ScalarType::Integer),
        (AggFunc::Sum, Some(t)) => {
            err(agg.span, format!("SUM needs an INTEGER attribute, not {t}"))
        }
        (AggFunc::Min | AggFunc::Max, Some(t @ ScalarType::User(_))) => err(agg.span, unordered(t)),
        (AggFunc::Min | AggFunc::Max, Some(t)) => Ok(t.clone()),
    }
}

fn expect_type(e: &ScalarExpr, h: &Heading, want: ScalarType, cat: &dyn Catalog) -> Result<()> {
    let got = check_scalar(e, h, cat)?;
    if got != want {
        return err(e.span, format!("expected a {want} expression, found {got}"));
    }
    Ok(())
}

/// Infers the type of a scalar expression in the context of a heading.
pub fn check_scalar(e: &ScalarExpr, h: &Heading, cat: &dyn Catalog) -> Result<ScalarType> {
    match &e.kind {
        ScalarExprKind::Attr(name) => match h.get(name) {
            Some(t) => Ok(t.clone()),
            None => err(e.span, format!("no attribute `{name}` in heading {h}")),
        },
        ScalarExprKind::Literal(v) => match v.literal_type() {
            Some(t) => Ok(t),
            None => err(e.span, "a value of a user-defined type is not a literal"),
        },
        ScalarExprKind::Possrep(_)
        | ScalarExprKind::Component(..)
        | ScalarExprKind::Checked { .. }
        | ScalarExprKind::After { .. } => err(e.span, "these nodes come only from inlining"),
        ScalarExprKind::Not(inner) => {
            expect_type(inner, h, ScalarType::Boolean, cat)?;
            Ok(ScalarType::Boolean)
        }
        ScalarExprKind::Neg(inner) => {
            expect_type(inner, h, ScalarType::Integer, cat)?;
            Ok(ScalarType::Integer)
        }
        ScalarExprKind::Binary(op, l, r) => {
            use BinOp::*;
            match op {
                And | Or => {
                    expect_type(l, h, ScalarType::Boolean, cat)?;
                    expect_type(r, h, ScalarType::Boolean, cat)?;
                    Ok(ScalarType::Boolean)
                }
                Add | Sub | Mul | Div => {
                    expect_type(l, h, ScalarType::Integer, cat)?;
                    expect_type(r, h, ScalarType::Integer, cat)?;
                    Ok(ScalarType::Integer)
                }
                Concat => {
                    expect_type(l, h, ScalarType::Char, cat)?;
                    expect_type(r, h, ScalarType::Char, cat)?;
                    Ok(ScalarType::Char)
                }
                Eq | Ne | Lt | Le | Gt | Ge => {
                    let lt = check_scalar(l, h, cat)?;
                    let rt = check_scalar(r, h, cat)?;
                    if lt != rt {
                        return err(e.span, format!("cannot compare {lt} with {rt}"));
                    }
                    if matches!(lt, ScalarType::User(_)) && !matches!(op, Eq | Ne) {
                        return err(e.span, unordered(&lt));
                    }
                    Ok(ScalarType::Boolean)
                }
            }
        }
        ScalarExprKind::Call(name, args) => check_call(e.span, name, args, h, cat),
    }
}

fn check_call(
    span: Span,
    name: &str,
    args: &[ScalarExpr],
    h: &Heading,
    cat: &dyn Catalog,
) -> Result<ScalarType> {
    let Some(op) = operators::resolve(name, cat) else {
        if let Some(component) = name.strip_prefix("THE_") {
            return check_the(span, name, component, args, h, cat);
        }
        if matches!(name, "COUNT" | "SUM" | "MIN" | "MAX") {
            return err(span, format!("{name} is an aggregate: use it in SUMMARIZE"));
        }
        return err(span, format!("no operator named `{name}`"));
    };
    let sig = op.signature();
    if args.len() != sig.params.len() {
        let n = sig.params.len();
        let s = if n == 1 { "" } else { "s" };
        return err(
            span,
            format!(
                "{name} takes {n} argument{s}, but {} were given",
                args.len()
            ),
        );
    }
    for (i, (arg, want)) in args.iter().zip(&sig.params).enumerate() {
        let got = check_scalar(arg, h, cat)?;
        if got != *want {
            return err(
                arg.span,
                format!("argument {} of {name} must be {want}, found {got}", i + 1),
            );
        }
    }
    Ok(sig.returns)
}

/// `THE_C(v)`: component `C` of `v`, whose type must have one.
///
/// PoC shortcut: `THE_` operators are resolved here by argument type,
/// rather than by overloading, which does not exist yet.
fn check_the(
    span: Span,
    name: &str,
    component: &str,
    args: &[ScalarExpr],
    h: &Heading,
    cat: &dyn Catalog,
) -> Result<ScalarType> {
    let [arg] = args else {
        return err(
            span,
            format!("{name} takes 1 argument, but {} were given", args.len()),
        );
    };
    match check_scalar(arg, h, cat)? {
        ScalarType::User(t) => match t.component(component) {
            Some(c) => Ok(c.clone()),
            None => err(
                arg.span,
                format!("{} has no component `{component}`", t.name),
            ),
        },
        t => err(arg.span, format!("{t} has no components")),
    }
}

/// PoC shortcut: values of user-defined types can be compared only for
/// equality. Ordering would need a user-defined `<`.
fn unordered(t: &ScalarType) -> String {
    format!("values of {t} have no order")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Value;
    use std::collections::HashMap;

    struct Cat(HashMap<String, RelvarDef>);
    impl Catalog for Cat {
        fn relvar(&self, name: &str) -> Option<RelvarDef> {
            self.0.get(name).cloned()
        }
    }

    fn cat() -> Cat {
        let mut m = HashMap::new();
        let users: Heading = [
            ("user_id".to_string(), ScalarType::Integer),
            ("name".to_string(), ScalarType::Char),
        ]
        .into_iter()
        .collect();
        let orders: Heading = [
            ("order_id".to_string(), ScalarType::Integer),
            ("user_id".to_string(), ScalarType::Integer),
            ("total".to_string(), ScalarType::Integer),
        ]
        .into_iter()
        .collect();
        m.insert(
            "Users".into(),
            RelvarDef {
                name: "Users".into(),
                id: 16,
                heading: users,
                key: vec!["user_id".into()],
                view: None,
            },
        );
        m.insert(
            "Orders".into(),
            RelvarDef {
                name: "Orders".into(),
                id: 17,
                heading: orders,
                key: vec!["order_id".into()],
                view: None,
            },
        );
        Cat(m)
    }

    fn rel(kind: RelExprKind) -> RelExpr {
        RelExpr {
            kind,
            span: Span::NONE,
        }
    }
    fn rv(name: &str) -> RelExpr {
        rel(RelExprKind::Relvar(name.into()))
    }
    fn sc(kind: ScalarExprKind) -> ScalarExpr {
        ScalarExpr {
            kind,
            span: Span::NONE,
        }
    }

    #[test]
    fn join_merges_headings() {
        let e = rel(RelExprKind::Dyadic(
            DyadicOp::Join,
            Box::new(rv("Users")),
            Box::new(rv("Orders")),
        ));
        let h = check_rel(&e, &cat()).unwrap();
        assert_eq!(
            h.names().collect::<Vec<_>>(),
            ["name", "order_id", "total", "user_id"]
        );
    }

    #[test]
    fn union_requires_same_heading() {
        let e = rel(RelExprKind::Dyadic(
            DyadicOp::Union,
            Box::new(rv("Users")),
            Box::new(rv("Orders")),
        ));
        let e = check_rel(&e, &cat()).unwrap_err();
        assert!(e.message.contains("same heading"), "{}", e.message);
    }

    #[test]
    fn restrict_needs_boolean() {
        let e = rel(RelExprKind::Restrict(
            Box::new(rv("Orders")),
            sc(ScalarExprKind::Attr("total".into())),
        ));
        assert!(
            check_rel(&e, &cat())
                .unwrap_err()
                .message
                .contains("BOOLEAN")
        );
    }

    #[test]
    fn comparison_types_must_match() {
        let pred = sc(ScalarExprKind::Binary(
            BinOp::Eq,
            Box::new(sc(ScalarExprKind::Attr("name".into()))),
            Box::new(sc(ScalarExprKind::Literal(Value::Integer(1)))),
        ));
        let e = rel(RelExprKind::Restrict(Box::new(rv("Users")), pred));
        assert_eq!(
            check_rel(&e, &cat()).unwrap_err().message,
            "cannot compare CHAR with INTEGER"
        );
    }

    #[test]
    fn summarize_heading() {
        let e = rel(RelExprKind::Summarize {
            input: Box::new(rv("Orders")),
            by: vec!["user_id".into()],
            aggs: vec![
                (
                    "n".into(),
                    Aggregate {
                        func: AggFunc::Count,
                        arg: None,
                        span: Span::NONE,
                    },
                ),
                (
                    "spent".into(),
                    Aggregate {
                        func: AggFunc::Sum,
                        arg: Some("total".into()),
                        span: Span::NONE,
                    },
                ),
            ],
        });
        let h = check_rel(&e, &cat()).unwrap();
        assert_eq!(
            h.to_string(),
            "{ n INTEGER, spent INTEGER, user_id INTEGER }"
        );
    }

    #[test]
    fn rename_detects_clash() {
        let e = rel(RelExprKind::Rename(
            Box::new(rv("Users")),
            vec![("name".into(), "user_id".into())],
        ));
        assert!(
            check_rel(&e, &cat())
                .unwrap_err()
                .message
                .contains("already exists")
        );
    }

    fn call(name: &str, args: Vec<ScalarExpr>) -> ScalarExpr {
        sc(ScalarExprKind::Call(name.into(), args))
    }
    fn attr(name: &str) -> ScalarExpr {
        sc(ScalarExprKind::Attr(name.into()))
    }

    #[test]
    fn operator_calls_are_checked_against_their_signatures() {
        let users = cat().relvar("Users").unwrap().heading;
        let check = |e: ScalarExpr| check_scalar(&e, &users, &cat()).map_err(|e| e.message);

        assert_eq!(
            check(call("LENGTH", vec![attr("name")])),
            Ok(ScalarType::Integer)
        );
        assert_eq!(
            check(call("UPPER", vec![call("LOWER", vec![attr("name")])])),
            Ok(ScalarType::Char)
        );
        assert_eq!(
            check(call("LENGTH", vec![attr("user_id")])).unwrap_err(),
            "argument 1 of LENGTH must be CHAR, found INTEGER"
        );
        assert_eq!(
            check(call("ABS", vec![])).unwrap_err(),
            "ABS takes 1 argument, but 0 were given"
        );
        assert_eq!(
            check(call("FROB", vec![])).unwrap_err(),
            "no operator named `FROB`"
        );
        assert_eq!(
            check(call("COUNT", vec![])).unwrap_err(),
            "COUNT is an aggregate: use it in SUMMARIZE"
        );
        // Arguments are checked too, even when the operator is known.
        assert!(
            check(call("LENGTH", vec![attr("nope")]))
                .unwrap_err()
                .contains("no attribute `nope`")
        );
    }
}
