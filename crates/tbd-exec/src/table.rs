//! A DataFusion table backed by a relvar, streamed from storage.
//!
//! [`RelvarTable`] reads from a [`Snapshot`], so a plan sees the
//! transaction's state as of when it was lowered, however long the plan
//! takes to run and whatever the transaction writes meanwhile.
//!
//! Scanning runs on a blocking thread (fjall reads are synchronous) and
//! hands record batches to the async side through a small bounded channel.
//! The channel is the backpressure: storage reads at most a couple of
//! batches ahead of the consumer, and stops as soon as the consumer goes
//! away (a satisfied `LIMIT`, an error elsewhere, a cancelled request).

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::datatypes::SchemaRef;
use datafusion::arrow::record_batch::RecordBatch;
use datafusion::catalog::{Session, TableProvider};
use datafusion::common::tree_node::TreeNodeRecursion;
use datafusion::error::{DataFusionError, Result};
use datafusion::execution::{SendableRecordBatchStream, TaskContext};
use datafusion::logical_expr::{Expr, TableType};
use datafusion::physical_expr::{EquivalenceProperties, PhysicalExpr};
use datafusion::physical_plan::execution_plan::{Boundedness, EmissionType};
use datafusion::physical_plan::stream::RecordBatchStreamAdapter;
use datafusion::physical_plan::{
    DisplayAs, DisplayFormatType, ExecutionPlan, Partitioning, PlanProperties,
    ReplaceChildrenOptions,
};
use tbd_core::ir::RelvarDef;
use tbd_storage::Snapshot;

use crate::convert::{BatchBuilder, schema_for};

/// How many finished batches the storage thread may get ahead by.
const READ_AHEAD: usize = 2;

/// A relvar as a DataFusion table.
pub struct RelvarTable {
    snapshot: Snapshot,
    def: RelvarDef,
    schema: SchemaRef,
}

impl RelvarTable {
    pub fn new(snapshot: Snapshot, def: RelvarDef) -> Self {
        let schema = schema_for(&def.heading);
        RelvarTable {
            snapshot,
            def,
            schema,
        }
    }
}

impl fmt::Debug for RelvarTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RelvarTable")
            .field("relvar", &self.def.name)
            .finish()
    }
}

#[async_trait]
impl TableProvider for RelvarTable {
    fn schema(&self) -> SchemaRef {
        self.schema.clone()
    }

    fn table_type(&self) -> TableType {
        TableType::Base
    }

    /// Projection and limit are applied while reading. Filters are not
    /// pushed down yet, so DataFusion applies them above the scan.
    async fn scan(
        &self,
        _state: &dyn Session,
        projection: Option<&[usize]>,
        _filters: &[Expr],
        limit: Option<usize>,
    ) -> Result<Arc<dyn ExecutionPlan>> {
        Ok(Arc::new(RelvarScanExec::new(
            self.snapshot.clone(),
            self.def.clone(),
            projection.map(<[usize]>::to_vec),
            limit,
        )))
    }
}

/// The physical scan of one relvar. A single partition, in key order.
#[derive(Debug)]
pub struct RelvarScanExec {
    snapshot: Snapshot,
    def: RelvarDef,
    projection: Option<Vec<usize>>,
    limit: Option<usize>,
    properties: Arc<PlanProperties>,
}

impl RelvarScanExec {
    fn new(
        snapshot: Snapshot,
        def: RelvarDef,
        projection: Option<Vec<usize>>,
        limit: Option<usize>,
    ) -> Self {
        let schema = BatchBuilder::new(&def.heading, projection.as_deref(), 0).schema();
        let properties = Arc::new(PlanProperties::new(
            EquivalenceProperties::new(schema),
            Partitioning::UnknownPartitioning(1),
            EmissionType::Incremental,
            Boundedness::Bounded,
        ));
        RelvarScanExec {
            snapshot,
            def,
            projection,
            limit,
            properties,
        }
    }
}

impl DisplayAs for RelvarScanExec {
    fn fmt_as(&self, _t: DisplayFormatType, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RelvarScanExec: relvar={}", self.def.name)?;
        if let Some(p) = &self.projection {
            write!(f, ", projection={p:?}")?;
        }
        if let Some(l) = self.limit {
            write!(f, ", limit={l}")?;
        }
        Ok(())
    }
}

impl ExecutionPlan for RelvarScanExec {
    fn name(&self) -> &str {
        "RelvarScanExec"
    }

    fn properties(&self) -> &Arc<PlanProperties> {
        &self.properties
    }

    fn children(&self) -> Vec<&Arc<dyn ExecutionPlan>> {
        vec![]
    }

    fn apply_expressions(
        &self,
        _f: &mut dyn FnMut(&Arc<dyn PhysicalExpr>) -> Result<TreeNodeRecursion>,
    ) -> Result<TreeNodeRecursion> {
        Ok(TreeNodeRecursion::Continue)
    }

    fn replace_children(
        self: Arc<Self>,
        children: Vec<Arc<dyn ExecutionPlan>>,
        _options: ReplaceChildrenOptions,
    ) -> Result<Arc<dyn ExecutionPlan>> {
        leaf(self, children)
    }

    fn with_new_children(
        self: Arc<Self>,
        children: Vec<Arc<dyn ExecutionPlan>>,
    ) -> Result<Arc<dyn ExecutionPlan>> {
        leaf(self, children)
    }

    fn execute(
        &self,
        partition: usize,
        context: Arc<TaskContext>,
    ) -> Result<SendableRecordBatchStream> {
        if partition != 0 {
            return Err(DataFusionError::Internal(format!(
                "RelvarScanExec has one partition, not {partition}"
            )));
        }
        let batch_size = context.session_config().batch_size();
        let mut builder = BatchBuilder::new(&self.def.heading, self.projection.as_deref(), 0);
        let schema = builder.schema();
        let mut tuples = self.snapshot.scan(&self.def);
        let mut remaining = self.limit.unwrap_or(usize::MAX);

        Ok(blocking_stream(schema, move |tx| {
            // Each send blocks while the channel is full, and fails once the
            // consumer has gone; either way storage stops reading. Checking
            // before each read also stops a scan whose consumer left before
            // the first batch was full.
            let send = |batch: Result<RecordBatch>| tx.blocking_send(batch).is_ok();
            while remaining > 0 && !tx.is_closed() {
                match tuples.next() {
                    None => break,
                    Some(Ok(tuple)) => {
                        builder.push(&tuple);
                        remaining -= 1;
                        if builder.len() == batch_size && !send(finish(&mut builder)) {
                            return;
                        }
                    }
                    Some(Err(e)) => {
                        send(Err(DataFusionError::External(Box::new(e))));
                        return;
                    }
                }
            }
            if !builder.is_empty() {
                send(finish(&mut builder));
            }
        }))
    }
}

type BatchSender = tokio::sync::mpsc::Sender<Result<RecordBatch>>;

/// Runs `produce` on a blocking thread and streams the batches it sends.
///
/// The stream ends when `produce` returns. If it panics instead, its sender
/// is dropped just the same, which on its own would look like a normal end
/// of stream and silently truncate the result. So at the end the thread's
/// outcome is checked, and a panic becomes the stream's last item, an error.
fn blocking_stream(
    schema: SchemaRef,
    produce: impl FnOnce(&BatchSender) + Send + 'static,
) -> SendableRecordBatchStream {
    let (tx, rx) = tokio::sync::mpsc::channel(READ_AHEAD);
    let worker = tokio::task::spawn_blocking(move || produce(&tx));
    let stream = futures::stream::unfold((rx, Some(worker)), |(mut rx, worker)| async move {
        if let Some(batch) = rx.recv().await {
            return Some((batch, (rx, worker)));
        }
        match worker?.await {
            Ok(()) => None,
            Err(e) => {
                let e = DataFusionError::Execution(format!("relvar scan failed: {e}"));
                Some((Err(e), (rx, None)))
            }
        }
    });
    Box::pin(RecordBatchStreamAdapter::new(schema, stream))
}

fn finish(builder: &mut BatchBuilder) -> Result<RecordBatch> {
    builder
        .finish()
        .map_err(|e| DataFusionError::External(Box::new(e)))
}

fn leaf(
    plan: Arc<RelvarScanExec>,
    children: Vec<Arc<dyn ExecutionPlan>>,
) -> Result<Arc<dyn ExecutionPlan>> {
    if children.is_empty() {
        Ok(plan)
    } else {
        Err(DataFusionError::Internal(
            "RelvarScanExec has no children".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use datafusion::physical_plan::displayable;
    use datafusion::prelude::{SessionConfig, SessionContext};
    use tbd_core::{Heading, ScalarType, Tuple, Value};
    use tbd_storage::{Engine, StorageError, Transaction};

    use crate::convert::batches_to_tuples;

    fn user(id: i64) -> Tuple {
        Tuple(vec![Value::Integer(id), Value::Char(format!("user{id}"))])
    }

    /// An engine with `Users { id INTEGER, name CHAR } KEY { id }` holding
    /// ids `0..n`.
    async fn users(n: i64) -> (tempfile::TempDir, Arc<Engine>, RelvarDef) {
        let dir = tempfile::tempdir().unwrap();
        let e = Engine::open(dir.path()).unwrap();
        let heading: Heading = [
            ("id".to_string(), ScalarType::Integer),
            ("name".to_string(), ScalarType::Char),
        ]
        .into_iter()
        .collect();
        let mut t = e.begin();
        let def = t
            .create_relvar("Users", heading, vec!["id".into()])
            .unwrap();
        for id in 0..n {
            t.insert(&def, &user(id)).unwrap();
        }
        e.commit(t, async |_: &Transaction| Ok::<(), StorageError>(()))
            .await
            .unwrap();
        (dir, e, def)
    }

    /// A context with a tiny batch size, so scans span several batches.
    fn ctx() -> SessionContext {
        SessionContext::new_with_config(SessionConfig::new().with_batch_size(3))
    }

    fn table(t: &Transaction, def: &RelvarDef) -> Arc<RelvarTable> {
        Arc::new(RelvarTable::new(t.snapshot(), def.clone()))
    }

    #[tokio::test]
    async fn streams_a_relvar_in_batches() {
        let (_d, e, def) = users(10).await;
        let batches = ctx()
            .read_table(table(&e.begin(), &def))
            .unwrap()
            .collect()
            .await
            .unwrap();
        let sizes: Vec<usize> = batches.iter().map(|b| b.num_rows()).collect();
        assert_eq!(sizes, vec![3, 3, 3, 1]);
        let tuples = batches_to_tuples(&def.heading, &batches).unwrap();
        assert_eq!(tuples, (0..10).map(user).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn reads_only_the_projected_attributes() {
        let (_d, e, def) = users(4).await;
        let df = ctx()
            .read_table(table(&e.begin(), &def))
            .unwrap()
            .select_columns(&["name"])
            .unwrap();
        let plan = df.clone().create_physical_plan().await.unwrap();
        let shown = displayable(plan.as_ref()).indent(true).to_string();
        assert!(
            shown.contains("RelvarScanExec: relvar=Users, projection=[1]"),
            "{shown}"
        );
        let batches = df.collect().await.unwrap();
        assert!(batches.iter().all(|b| b.num_columns() == 1));
        assert_eq!(batches.iter().map(|b| b.num_rows()).sum::<usize>(), 4);
    }

    #[tokio::test]
    async fn counts_with_no_attributes_projected() {
        let (_d, e, def) = users(7).await;
        let n = ctx()
            .read_table(table(&e.begin(), &def))
            .unwrap()
            .count()
            .await
            .unwrap();
        assert_eq!(n, 7);
    }

    #[tokio::test]
    async fn stops_reading_at_the_limit() {
        let (_d, e, def) = users(1000).await;
        let df = ctx()
            .read_table(table(&e.begin(), &def))
            .unwrap()
            .limit(0, Some(5))
            .unwrap();
        let plan = df.clone().create_physical_plan().await.unwrap();
        let shown = displayable(plan.as_ref()).indent(true).to_string();
        assert!(shown.contains("limit=5"), "{shown}");
        let batches = df.collect().await.unwrap();
        let tuples = batches_to_tuples(&def.heading, &batches).unwrap();
        assert_eq!(tuples, (0..5).map(user).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn plans_read_the_snapshot_they_were_built_from() {
        let (_d, e, def) = users(2).await;
        let mut t = e.begin();
        let df = ctx().read_table(table(&t, &def)).unwrap();

        // Writes after the plan was built must not show through it.
        t.insert(&def, &user(2)).unwrap();
        t.delete(&def, &user(0)).unwrap();

        let batches = df.collect().await.unwrap();
        let tuples = batches_to_tuples(&def.heading, &batches).unwrap();
        assert_eq!(tuples, vec![user(0), user(1)]);
    }

    fn one_row_batch() -> (SchemaRef, RecordBatch) {
        use datafusion::arrow::array::Int64Array;
        use datafusion::arrow::datatypes::{DataType, Field, Schema};
        let schema = Arc::new(Schema::new(vec![Field::new("n", DataType::Int64, false)]));
        let batch = RecordBatch::try_new(schema.clone(), vec![Arc::new(Int64Array::from(vec![1]))])
            .unwrap();
        (schema, batch)
    }

    #[tokio::test]
    async fn blocking_stream_ends_when_the_producer_returns() {
        use futures::TryStreamExt;
        let (schema, batch) = one_row_batch();
        let out: Vec<RecordBatch> = blocking_stream(schema, move |tx| {
            tx.blocking_send(Ok(batch.clone())).unwrap();
            tx.blocking_send(Ok(batch)).unwrap();
        })
        .try_collect()
        .await
        .unwrap();
        assert_eq!(out.len(), 2);
    }

    #[tokio::test]
    async fn a_producer_panic_is_an_error_not_a_short_result() {
        use futures::StreamExt;
        let (schema, batch) = one_row_batch();
        let items: Vec<Result<RecordBatch>> = blocking_stream(schema, move |tx| {
            tx.blocking_send(Ok(batch)).unwrap();
            panic!("storage thread failed");
        })
        .collect()
        .await;
        assert_eq!(items.len(), 2, "the batch, then the error");
        assert!(items[0].is_ok());
        let err = items[1].as_ref().unwrap_err().to_string();
        assert!(err.contains("relvar scan failed"), "{err}");
    }
}
