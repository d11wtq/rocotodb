//! Lowering tbd IR to DataFusion logical plans.
//!
//! Invariant: every plan produced here has unqualified output columns whose
//! names are exactly the attribute names of the expression's heading. Each
//! operator re-establishes that, which keeps the lowering of every operator
//! local and independent of its inputs' shape.
//!
//! The IR must already be type checked; lowering does not re-validate it.

use std::collections::HashMap;
use std::sync::Arc;

use datafusion::arrow::datatypes::DataType;
use datafusion::catalog::TableProvider;
use datafusion::common::{Column, JoinType};
use datafusion::datasource::provider_as_source;
use datafusion::functions::expr_fn::{coalesce, get_field, named_struct};
use datafusion::functions_aggregate::expr_fn::{count, max, min, sum};
use datafusion::logical_expr::{
    Expr, LogicalPlan, LogicalPlanBuilder, Operator, ScalarUDF, binary_expr, cast, lit,
};
use tbd_core::ir::*;
use tbd_core::operators::{self, Builtin};
use tbd_core::{Heading, Value};
use tbd_storage::Transaction;

use crate::table::RelvarTable;

use crate::session::ExecError;

type Result<T> = std::result::Result<T, ExecError>;

pub struct Lowerer<'a> {
    txn: &'a Transaction,
    next_alias: usize,
}

/// An unqualified column reference.
pub fn attr(name: &str) -> Expr {
    Expr::Column(Column::new_unqualified(name))
}

fn qualified(alias: &str, name: &str) -> Expr {
    Expr::Column(Column::new(Some(alias), name))
}

fn names(plan: &LogicalPlan) -> Vec<String> {
    plan.schema()
        .fields()
        .iter()
        .map(|f| f.name().clone())
        .collect()
}

impl<'a> Lowerer<'a> {
    pub fn new(txn: &'a Transaction) -> Self {
        Lowerer { txn, next_alias: 0 }
    }

    /// Lowers a type-checked scalar expression, inlining any calls of
    /// user-defined operators first. Calls of WASM operators remain, and
    /// become calls of their compiled modules.
    pub fn scalar(&self, e: &ScalarExpr) -> Result<Expr> {
        let e = tbd_core::inline::inline(e, self.txn)?;
        let mut foreign = Foreign::new();
        self.compile(&e, &mut foreign)?;
        Ok(scalar(&e, &foreign))
    }

    /// The compiled WASM operators that `e` calls.
    fn compile(&self, e: &ScalarExpr, foreign: &mut Foreign) -> Result<()> {
        if let ScalarExprKind::Call(name, _) = &e.kind
            && operators::builtin(name).is_none()
            && !foreign.contains_key(name)
        {
            let def = self
                .txn
                .operator(name)?
                .ok_or_else(|| ExecError::Internal(format!("no operator `{name}`")))?;
            let op = crate::wasm::operator(&def)?;
            foreign.insert(name.clone(), crate::wasm::udf(op));
        }
        e.children()
            .into_iter()
            .try_for_each(|c| self.compile(c, foreign))
    }

    fn alias(&mut self) -> String {
        self.next_alias += 1;
        format!("t{}", self.next_alias)
    }

    /// Scans `table`, re-establishing the unqualified-columns invariant.
    fn scan(&mut self, heading: &Heading, table: Arc<dyn TableProvider>) -> Result<LogicalPlan> {
        let alias = self.alias();
        let plan = LogicalPlanBuilder::scan(&alias, provider_as_source(table), None)?
            .project(heading.names().map(|n| qualified(&alias, n).alias(n)))?
            .build()?;
        Ok(plan)
    }

    pub fn rel(&mut self, e: &RelExpr) -> Result<LogicalPlan> {
        match &e.kind {
            RelExprKind::Relvar(name) => {
                let def = self
                    .txn
                    .relvar(name)?
                    .ok_or_else(|| ExecError::Internal(format!("relvar `{name}` vanished")))?;
                // A view is its expression, expanded in place: the type
                // checker has bounded the expansion's depth and size.
                if let Some(view) = def.view {
                    return self.rel(&view.expr);
                }
                let heading = def.heading.clone();
                let table = RelvarTable::new(self.txn.snapshot(), def);
                self.scan(&heading, Arc::new(table))
            }

            RelExprKind::Literal(rows) => {
                // VALUES names its columns `column1`, `column2`, ... in the
                // order of the first tuple; the others follow that order.
                let names: Vec<&String> = rows[0].iter().map(|(n, _)| n).collect();
                if names.is_empty() {
                    // VALUES needs a column; this is one tuple with none.
                    return Ok(LogicalPlanBuilder::empty(true).build()?);
                }
                let values = rows
                    .iter()
                    .map(|row| {
                        names
                            .iter()
                            .map(|n| self.scalar(&row.iter().find(|(a, _)| a == *n).unwrap().1))
                            .collect::<Result<Vec<_>>>()
                    })
                    .collect::<Result<Vec<_>>>()?;
                let columns = names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| attr(&format!("column{}", i + 1)).alias(*n));
                Ok(LogicalPlanBuilder::values(values)?
                    .project(columns)?
                    .distinct()?
                    .build()?)
            }

            RelExprKind::Restrict(..) => {
                // Consecutive restrictions, through views too, become one
                // filter. DataFusion's `push_down_filter` merges stacked
                // filters by recursing once per filter, without the stack
                // protection it has elsewhere, and a few dozen overflow a
                // debug build's stack.
                let mut predicates = Vec::new();
                let mut input = e.clone();
                loop {
                    match input.kind {
                        RelExprKind::Restrict(inner, p) => {
                            predicates.push(self.scalar(&p)?);
                            input = *inner;
                        }
                        RelExprKind::Relvar(ref name) => match self.txn.relvar(name)? {
                            Some(RelvarDef {
                                view: Some(view), ..
                            }) => input = view.expr,
                            _ => break,
                        },
                        _ => break,
                    }
                }
                let input = self.rel(&input)?;
                Ok(LogicalPlanBuilder::from(input)
                    .filter(all(predicates))?
                    .build()?)
            }

            RelExprKind::Project {
                input,
                attrs,
                all_but,
            } => {
                let input = self.rel(input)?;
                let keep: Vec<Expr> = names(&input)
                    .iter()
                    .filter(|n| attrs.contains(n) != *all_but)
                    .map(|n| attr(n))
                    .collect();
                // Projection can produce duplicates; relations are sets.
                Ok(LogicalPlanBuilder::from(input)
                    .project(keep)?
                    .distinct()?
                    .build()?)
            }

            RelExprKind::Rename(input, pairs) => {
                let input = self.rel(input)?;
                let exprs: Vec<Expr> = names(&input)
                    .iter()
                    .map(|n| match pairs.iter().find(|(from, _)| from == n) {
                        Some((_, to)) => attr(n).alias(to),
                        None => attr(n),
                    })
                    .collect();
                Ok(LogicalPlanBuilder::from(input).project(exprs)?.build()?)
            }

            RelExprKind::Extend(input, adds) => {
                let mut plan = self.rel(input)?;
                // One projection per new attribute, so later ones can refer
                // to earlier ones.
                for (name, e) in adds {
                    let mut exprs: Vec<Expr> = names(&plan).iter().map(|n| attr(n)).collect();
                    exprs.push(self.scalar(e)?.alias(name));
                    plan = LogicalPlanBuilder::from(plan).project(exprs)?.build()?;
                }
                Ok(plan)
            }

            RelExprKind::Summarize { input, by, aggs } => {
                let input = self.rel(input)?;
                let group: Vec<Expr> = by.iter().map(|n| attr(n)).collect();
                let aggr: Vec<Expr> = aggs
                    .iter()
                    .map(|(name, a)| {
                        let arg = a.arg.as_deref().map(attr);
                        match a.func {
                            AggFunc::Count => count(lit(1i64)),
                            AggFunc::Sum => sum(arg.unwrap()),
                            AggFunc::Min => min(arg.unwrap()),
                            AggFunc::Max => max(arg.unwrap()),
                        }
                        .alias(name)
                    })
                    .collect();
                let plan = LogicalPlanBuilder::from(input)
                    .aggregate(group, aggr)?
                    .build()?;
                // SUM over no tuples is 0, not null.
                let exprs: Vec<Expr> = by
                    .iter()
                    .map(|n| attr(n))
                    .chain(aggs.iter().map(|(name, a)| match a.func {
                        AggFunc::Sum => coalesce(vec![attr(name), lit(0i64)]).alias(name),
                        _ => attr(name),
                    }))
                    .collect();
                Ok(LogicalPlanBuilder::from(plan).project(exprs)?.build()?)
            }

            RelExprKind::Dyadic(op, l, r) => {
                let l = self.rel(l)?;
                let r = self.rel(r)?;
                match op {
                    DyadicOp::Join => self.join(l, r, JoinType::Inner),
                    DyadicOp::Matching => self.join(l, r, JoinType::LeftSemi),
                    DyadicOp::NotMatching => self.join(l, r, JoinType::LeftAnti),
                    DyadicOp::Union => {
                        let r = align(r, &names(&l))?;
                        Ok(LogicalPlanBuilder::from(l).union(r)?.distinct()?.build()?)
                    }
                    DyadicOp::Intersect => {
                        let r = align(r, &names(&l))?;
                        Ok(LogicalPlanBuilder::intersect(l, r, false)?)
                    }
                    DyadicOp::Minus => {
                        let r = align(r, &names(&l))?;
                        Ok(LogicalPlanBuilder::except(l, r, false)?)
                    }
                }
            }
        }
    }

    /// Natural join (or semijoin/antijoin) on all common attributes.
    fn join(&mut self, l: LogicalPlan, r: LogicalPlan, kind: JoinType) -> Result<LogicalPlan> {
        let ln = names(&l);
        let rn = names(&r);
        let common: Vec<&String> = ln.iter().filter(|n| rn.contains(n)).collect();
        let (la, ra) = (self.alias(), self.alias());
        let l = LogicalPlanBuilder::from(l).alias(&la)?;
        let r = LogicalPlanBuilder::from(r).alias(&ra)?.build()?;

        let joined = if common.is_empty() {
            match kind {
                JoinType::Inner => l.cross_join(r)?,
                // With no common attributes, a semijoin keeps everything if
                // the right side is non-empty, and an antijoin nothing.
                _ => l.join_on(r, kind, [lit(true)])?,
            }
        } else {
            let lkeys: Vec<Column> = common.iter().map(|n| Column::new(Some(&la), *n)).collect();
            let rkeys: Vec<Column> = common.iter().map(|n| Column::new(Some(&ra), *n)).collect();
            l.join(r, kind, (lkeys, rkeys), None)?
        };

        let mut out: Vec<Expr> = ln.iter().map(|n| qualified(&la, n).alias(n)).collect();
        if kind == JoinType::Inner {
            out.extend(
                rn.iter()
                    .filter(|n| !ln.contains(n))
                    .map(|n| qualified(&ra, n).alias(n)),
            );
        }
        Ok(joined.project(out)?.build()?)
    }
}

/// Reorders `plan`'s columns to match `order` (for positional set operators).
fn align(plan: LogicalPlan, order: &[String]) -> Result<LogicalPlan> {
    Ok(LogicalPlanBuilder::from(plan)
        .project(order.iter().map(|n| attr(n)))?
        .build()?)
}

/// The conjunction of `predicates` (at least one), as a balanced tree, so
/// that its depth grows with the log of their number.
fn all(mut predicates: Vec<Expr>) -> Expr {
    if predicates.len() == 1 {
        return predicates.pop().expect("one");
    }
    let right = predicates.split_off(predicates.len() / 2);
    all(predicates).and(all(right))
}

/// The DataFusion functions for the WASM operators an expression calls.
type Foreign = HashMap<String, ScalarUDF>;

/// Lowers an inlined scalar expression, which calls only built-in and WASM
/// operators (see [`Lowerer::scalar`]). Attribute references are
/// unqualified.
fn scalar(e: &ScalarExpr, foreign: &Foreign) -> Expr {
    let scalar = |e: &ScalarExpr| scalar(e, foreign);
    match &e.kind {
        ScalarExprKind::Attr(n) => attr(n),
        ScalarExprKind::Literal(v) => match v {
            Value::Integer(i) => lit(*i),
            Value::Char(s) => lit(s.clone()),
            Value::Boolean(b) => lit(*b),
            Value::Possrep(_) => unreachable!("the type checker rejects possrep literals"),
        },
        ScalarExprKind::Not(inner) => !scalar(inner),
        ScalarExprKind::Neg(inner) => Expr::Negative(Box::new(scalar(inner))),
        ScalarExprKind::Binary(op, l, r) => {
            let (l, r) = (scalar(l), scalar(r));
            match op {
                BinOp::Eq => l.eq(r),
                BinOp::Ne => l.not_eq(r),
                BinOp::Lt => l.lt(r),
                BinOp::Le => l.lt_eq(r),
                BinOp::Gt => l.gt(r),
                BinOp::Ge => l.gt_eq(r),
                BinOp::And => l.and(r),
                BinOp::Or => l.or(r),
                BinOp::Add => l + r,
                BinOp::Sub => l - r,
                BinOp::Mul => l * r,
                BinOp::Div => l / r,
                BinOp::Concat => binary_expr(l, Operator::StringConcat, r),
            }
        }
        ScalarExprKind::Call(name, args) => {
            let args = args.iter().map(scalar).collect();
            match foreign.get(name) {
                Some(udf) => udf.call(args),
                None => call(name, args),
            }
        }
        // A possrep is an Arrow struct whose fields are its components.
        ScalarExprKind::Possrep(fields) => named_struct(
            fields
                .iter()
                .flat_map(|(c, e)| [lit(c.clone()), scalar(e)])
                .collect(),
        ),
        ScalarExprKind::Component(e, c) => get_field(scalar(e), c.clone()),
        ScalarExprKind::Checked {
            value,
            condition,
            type_name,
        } => crate::check::checked(type_name, scalar(condition), scalar(value)),
        ScalarExprKind::After { first, value } => {
            crate::check::after(first.iter().map(scalar).collect(), scalar(value))
        }
    }
}

/// Lowers a call of an operator that the type checker has resolved.
fn call(name: &str, mut args: Vec<Expr>) -> Expr {
    use datafusion::functions::expr_fn::{abs, character_length, lower, upper};
    let Some(op) = operators::builtin(name) else {
        unreachable!("`{name}` was inlined or rejected by the type checker")
    };
    let mut arg = || args.remove(0);
    match op {
        // DataFusion counts characters as Int32; INTEGER is Int64.
        Builtin::Length => cast(character_length(arg()), DataType::Int64),
        Builtin::Upper => upper(arg()),
        Builtin::Lower => lower(arg()),
        Builtin::Abs => abs(arg()),
    }
}
