//! Sessions: statement execution, transactions and constraint checking.

use std::sync::Arc;

use datafusion::arrow::error::ArrowError;
use datafusion::arrow::record_batch::RecordBatch;
use datafusion::error::DataFusionError;

use crate::check::TypeConstraintViolation;
use crate::wasm::WasmError;
use datafusion::logical_expr::{Expr, LogicalPlan, LogicalPlanBuilder};
use datafusion::physical_plan::display::DisplayableExecutionPlan;
use datafusion::physical_plan::{displayable, execute_stream};
use datafusion::prelude::SessionContext;
use futures::StreamExt;
use tbd_core::ir::*;
use tbd_core::typecheck::{self, TypeError};
use tbd_core::{Heading, Span};
use tbd_storage::{Engine, StorageError, Transaction};
use thiserror::Error;

use crate::convert::{batches_to_tuples, normalize_batch};
use crate::lower::{Lowerer, attr};

#[derive(Debug, Error)]
pub enum ExecError {
    #[error(transparent)]
    Type(#[from] TypeError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("constraint `{0}` would be violated")]
    ConstraintViolation(String),
    #[error("{message}")]
    Transaction { message: String, span: Span },
    /// An error from the execution engine. Type checking should rule out
    /// most of these; those that remain (e.g. division by zero) are
    /// reported without exposing engine internals in the message.
    #[error("evaluation failed: {0}")]
    Evaluation(String),
    #[error(transparent)]
    TypeConstraint(#[from] TypeConstraintViolation),
    /// A WASM operator failed: a trap, or out of steps.
    #[error(transparent)]
    Wasm(#[from] WasmError),
    #[error("internal error: {0}")]
    Internal(String),
}

impl ExecError {
    /// The source location the error refers to, when there is one.
    pub fn span(&self) -> Option<Span> {
        match self {
            ExecError::Type(e) => Some(e.span),
            ExecError::Transaction { span, .. } => Some(*span),
            _ => None,
        }
    }
}

impl From<DataFusionError> for ExecError {
    fn from(e: DataFusionError) -> Self {
        // Strip DataFusion's context wrappers and keep the root message.
        let root = e.find_root();
        if let DataFusionError::External(e) = root
            && let Some(v) = e.downcast_ref::<TypeConstraintViolation>()
        {
            return TypeConstraintViolation(v.0.clone()).into();
        }
        if let DataFusionError::External(e) = root
            && let Some(e) = e.downcast_ref::<WasmError>()
        {
            return ExecError::Wasm(e.clone());
        }
        ExecError::Evaluation(root.message().to_string())
    }
}

impl From<ArrowError> for ExecError {
    fn from(e: ArrowError) -> Self {
        ExecError::Evaluation(e.to_string())
    }
}

/// The result of executing one statement.
#[derive(Debug)]
pub enum Outcome {
    /// A query result. Batches use the canonical schema for `heading`.
    Relation {
        heading: Heading,
        batches: Vec<RecordBatch>,
    },
    /// A command completed; the message describes what happened.
    Done(String),
}

/// A client session. Executes statements one at a time, either in
/// autocommit mode or inside an explicit transaction.
pub struct Session {
    engine: Arc<Engine>,
    txn: Option<Transaction>,
    ctx: SessionContext,
}

impl Session {
    pub fn new(engine: Arc<Engine>) -> Self {
        let ctx = SessionContext::new();
        // These rules push struct field access (THE_X) towards the scans,
        // for sources that can read one field of a struct column. Ours
        // read whole tuples, so they gain nothing, and in DataFusion 56
        // they push field access through the projection that renames a
        // join's columns, leaving references to a column that is
        // ambiguous below it.
        ctx.remove_optimizer_rule("extract_leaf_expressions");
        ctx.remove_optimizer_rule("push_down_leaf_projections");
        Session {
            engine,
            txn: None,
            ctx,
        }
    }

    pub fn in_transaction(&self) -> bool {
        self.txn.is_some()
    }

    pub async fn execute(&mut self, stmt: &Statement) -> Result<Outcome, ExecError> {
        let span = stmt.span;
        let tx_err = |message: &str| ExecError::Transaction {
            message: message.to_string(),
            span,
        };
        match &stmt.kind {
            StatementKind::Begin => {
                if self.txn.is_some() {
                    return Err(tx_err("a transaction is already in progress"));
                }
                self.txn = Some(self.engine.begin());
                Ok(Outcome::Done("transaction started".into()))
            }
            StatementKind::Commit => {
                let txn = self
                    .txn
                    .take()
                    .ok_or_else(|| tx_err("no transaction in progress"))?;
                self.commit(txn).await?;
                Ok(Outcome::Done("committed".into()))
            }
            StatementKind::Rollback => {
                self.txn
                    .take()
                    .ok_or_else(|| tx_err("no transaction in progress"))?;
                Ok(Outcome::Done("rolled back".into()))
            }
            _ => match &self.txn {
                // Explicit transaction: the statement runs against a working
                // copy, which replaces the transaction only on success. A
                // failed statement, or one whose future is dropped part way
                // (e.g. a cancelled request), leaves the transaction as it
                // was before the statement.
                Some(txn) => {
                    let mut working = txn.clone();
                    let out = self.run(&mut working, stmt).await?;
                    self.txn = Some(working);
                    Ok(out)
                }
                // Autocommit: the statement is its own transaction.
                None => {
                    let mut txn = self.engine.begin();
                    let out = self.run(&mut txn, stmt).await?;
                    self.commit(txn).await?;
                    Ok(out)
                }
            },
        }
    }

    async fn commit(&self, txn: Transaction) -> Result<u64, ExecError> {
        let ctx = &self.ctx;
        self.engine
            .commit(txn, async |view: &Transaction| {
                check_constraints(ctx, view).await
            })
            .await
    }

    async fn run(&self, txn: &mut Transaction, stmt: &Statement) -> Result<Outcome, ExecError> {
        let span = stmt.span;
        let heading = typecheck::check_statement(stmt, &*txn)?;
        let outcome = match &stmt.kind {
            StatementKind::Query(expr) => {
                let heading = heading.expect("queries have a heading");
                let batches = self.collect(txn, expr).await?;
                let batches = batches
                    .iter()
                    .map(|b| normalize_batch(&heading, b))
                    .collect::<Result<_, _>>()?;
                return Ok(Outcome::Relation { heading, batches });
            }

            StatementKind::CreateRelvar { name, heading, key } => {
                let h = typecheck::resolve_heading(heading, span, &*txn)?;
                txn.create_relvar(name, h, key.clone())?;
                format!("relvar {name} created")
            }

            StatementKind::Explain { analyze, expr } => {
                return Ok(Outcome::Done(self.explain(txn, expr, *analyze).await?));
            }

            StatementKind::CreateView { name, expr } => {
                let (heading, view) = typecheck::resolve_view(name, expr, span, &*txn)?;
                txn.create_view(name, heading, view)?;
                format!("view {name} created")
            }

            StatementKind::CreateOperator(decl) => {
                let def = typecheck::resolve_operator(decl, span, &*txn)?;
                if let OperatorBody::Wasm(_) = def.body {
                    // Compiled now, so that a module that doesn't meet the
                    // contract is refused here rather than at its first call.
                    crate::wasm::operator(&def).map_err(|e| TypeError {
                        message: e.to_string(),
                        span,
                    })?;
                }
                txn.create_operator(def)?;
                format!("operator {} created", decl.name)
            }

            StatementKind::CreateType {
                name,
                components,
                constraint,
            } => {
                let def = typecheck::resolve_user_type(
                    name,
                    components,
                    constraint.as_ref(),
                    span,
                    &*txn,
                )?;
                txn.create_type(def)?;
                format!("type {name} created")
            }

            StatementKind::CreateConstraint { name, expr } => {
                txn.create_constraint(ConstraintDef {
                    name: name.clone(),
                    expr: expr.clone(),
                })?;
                format!("constraint {name} created")
            }

            StatementKind::Insert { relvar, source } => {
                let def = txn.relvar(relvar)?.expect("type checked");
                let batches = self.collect(txn, source).await?;
                let tuples = batches_to_tuples(&def.heading, &batches)?;
                let mut inserted = 0;
                for t in &tuples {
                    if txn.insert(&def, t)? {
                        inserted += 1;
                    }
                }
                plural(inserted, "inserted")
            }

            StatementKind::Delete { relvar, predicate } => {
                let def = txn.relvar(relvar)?.expect("type checked");
                let plan = Lowerer::new(txn).rel(&restricted(relvar, predicate))?;
                let batches = self.ctx.execute_logical_plan(plan).await?.collect().await?;
                let tuples = batches_to_tuples(&def.heading, &batches)?;
                for t in &tuples {
                    txn.delete(&def, t)?;
                }
                plural(tuples.len(), "deleted")
            }

            StatementKind::Update {
                relvar,
                predicate,
                assignments,
            } => {
                let def = txn.relvar(relvar)?.expect("type checked");
                // One plan yields each matching tuple's old and new values
                // side by side: `a` (old) and `{prefix}a` (new). The prefix
                // is chosen so that no new name collides with an attribute,
                // and is the same for every attribute so canonical order is
                // preserved.
                let mut prefix = String::from("__new_");
                while def.heading.names().any(|n| n.starts_with(&prefix)) {
                    prefix.push('_');
                }
                let input = Lowerer::new(txn).rel(&restricted(relvar, predicate))?;
                let mut exprs: Vec<Expr> = def.heading.names().map(attr).collect();
                for (name, _) in def.heading.iter() {
                    let new = match assignments.iter().find(|(a, _)| a == name) {
                        Some((_, e)) => Lowerer::new(txn).scalar(e)?,
                        None => attr(name),
                    };
                    exprs.push(new.alias(format!("{prefix}{name}")));
                }
                let plan = LogicalPlanBuilder::from(input).project(exprs)?.build()?;
                let batches = self.ctx.execute_logical_plan(plan).await?.collect().await?;
                let old = batches_to_tuples(&def.heading, &batches)?;
                let new_heading: Heading = def
                    .heading
                    .iter()
                    .map(|(n, t)| (format!("{prefix}{n}"), t.clone()))
                    .collect();
                let new = batches_to_tuples(&new_heading, &batches)?;
                // Delete everything first so that updates which permute key
                // values (e.g. swapping two ids) are not spurious violations.
                for t in &old {
                    txn.delete(&def, t)?;
                }
                for t in &new {
                    txn.insert(&def, t)?;
                }
                plural(old.len(), "updated")
            }

            StatementKind::Begin | StatementKind::Commit | StatementKind::Rollback => {
                unreachable!("handled by execute")
            }
        };
        // Tutorial D checks constraints at the end of every statement, not
        // just at commit. Commit checks again against the latest state.
        check_constraints(&self.ctx, txn).await?;
        Ok(Outcome::Done(outcome))
    }

    /// The plans for `expr`, as DataFusion prints them: as lowered, as
    /// optimised, and the physical plan, run first with `analyze` so that
    /// it shows what each step did. The rows are thrown away.
    ///
    /// PoC shortcut: this is the one place DataFusion's internals reach
    /// users, deliberately, as a debugging aid. Main should describe plans
    /// in relational terms, from the plan trees and their metrics.
    async fn explain(
        &self,
        txn: &Transaction,
        expr: &RelExpr,
        analyze: bool,
    ) -> Result<String, ExecError> {
        let plan = Lowerer::new(txn).rel(expr)?;
        let state = self.ctx.state();
        let optimized = state.optimize(&plan)?;
        let physical = state
            .query_planner()
            .create_physical_plan(&optimized, &state)
            .await?;
        let physical = if analyze {
            // Drain the rows without keeping them: only the metrics matter.
            let mut rows = execute_stream(physical.clone(), self.ctx.task_ctx())?;
            while let Some(batch) = rows.next().await {
                batch?;
            }
            DisplayableExecutionPlan::with_metrics(physical.as_ref())
                .indent(true)
                .to_string()
        } else {
            displayable(physical.as_ref()).indent(true).to_string()
        };
        Ok(format!(
            "logical plan:\n{}\n\noptimised logical plan:\n{}\n\nphysical plan:\n{}",
            plan.display_indent(),
            optimized.display_indent(),
            physical.trim_end(),
        ))
    }

    async fn collect(
        &self,
        txn: &Transaction,
        expr: &RelExpr,
    ) -> Result<Vec<RecordBatch>, ExecError> {
        let plan = Lowerer::new(txn).rel(expr)?;
        Ok(self.ctx.execute_logical_plan(plan).await?.collect().await?)
    }
}

/// `relvar` or `relvar WHERE predicate`, as IR.
fn restricted(relvar: &str, predicate: &Option<ScalarExpr>) -> RelExpr {
    let base = RelExpr {
        kind: RelExprKind::Relvar(relvar.to_string()),
        span: Span::NONE,
    };
    match predicate {
        None => base,
        Some(p) => RelExpr {
            kind: RelExprKind::Restrict(Box::new(base), p.clone()),
            span: Span::NONE,
        },
    }
}

fn plural(n: usize, verb: &str) -> String {
    format!("{n} tuple{} {verb}", if n == 1 { "" } else { "s" })
}

/// Checks every database constraint against `txn`'s view of the data.
///
/// PoC shortcut: all constraints are re-evaluated in full. A real
/// implementation would only check constraints that mention relvars the
/// transaction wrote, and would check them incrementally against the delta.
async fn check_constraints(ctx: &SessionContext, txn: &Transaction) -> Result<(), ExecError> {
    if !txn.has_writes() {
        return Ok(());
    }
    for c in txn.constraints()? {
        match &c.expr {
            ConstraintExpr::IsEmpty(expr) => {
                let plan: LogicalPlan = Lowerer::new(txn).rel(expr)?;
                let plan = LogicalPlanBuilder::from(plan).limit(0, Some(1))?.build()?;
                let batches = ctx.execute_logical_plan(plan).await?.collect().await?;
                if batches.iter().any(|b| b.num_rows() > 0) {
                    return Err(ExecError::ConstraintViolation(c.name));
                }
            }
        }
    }
    Ok(())
}
