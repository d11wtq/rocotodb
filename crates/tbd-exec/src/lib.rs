//! Execution for tbd.
//!
//! DataFusion is used purely as a physical execution engine. We never use
//! its SQL frontend: the type-checked tbd IR is lowered directly to a
//! DataFusion `LogicalPlan` ([`lower`]), with relational semantics enforced
//! during lowering:
//!
//! - every relation is a set, so projections and unions are made distinct;
//! - there are no nulls, so all fields are non-nullable and a null in any
//!   result is reported as an internal error;
//! - attributes are matched by name, never by position, so dyadic operators
//!   align their operands' columns by name before combining them.
//!
//! Relvars are read through the caller's [`tbd_storage::Transaction`], so
//! every query sees exactly that transaction's snapshot plus its own writes.
//!
//! [`Session`] executes statements: autocommit or explicit transactions, DML
//! and DDL, and constraint checking.

mod convert;
mod lower;
mod session;

pub use convert::{batches_to_tuples, schema_for, tuples_to_batch};
pub use session::{ExecError, Outcome, Session};

/// Re-exported so downstream crates use the same arrow version as DataFusion.
pub use datafusion::arrow;
