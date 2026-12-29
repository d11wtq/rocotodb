//! Aggregate spike: can Rocoto's `aggregate` protocol (docs/rocoto.md §7.5)
//! run as a DataFusion user-defined aggregate, in parallel, with a tuple as
//! its state?
//!
//! ```text
//! protocol aggregate<T, R> {
//!   fn init() -> self;
//!   fn step(acc: self, v: T) -> self;
//!   fn merge(a: self, b: self) -> self;
//!   fn finish(acc: self) -> R;
//! }
//!
//! type mean = tuple { total: i64, n: i64 };
//! impl aggregate<i64, f64?> for mean { ... }
//! ```
//!
//! `Protocol` below adapts any such implementation (as four Rust functions,
//! standing in for compiled Rocoto) to DataFusion's `AggregateUDFImpl`:
//!
//! ```text
//!  rows ──► update_batch: step per row ──► state() as Struct{total, n}
//!                                              │  (one per partition)
//!                                              ▼
//!                     merge_batch: merge per state ──► evaluate: finish
//! ```
//!
//! The result, `f64?`, is a filled struct `Struct{tag: u8, some: f64}`,
//! the representation chosen by the sum-types spike (ARCHITECTURE.md).
//!
//! Run with `cargo run -p tbd-exec --example aggregates`; `BENCH=1` (with
//! `--release`) also times it against DataFusion's own `avg`.
//!
//! PoC shortcut: throwaway probe code; nothing here is meant to carry over.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, BooleanArray, Float64Array, Int64Array, RecordBatch, StructArray,
    UInt8Array,
};
use datafusion::arrow::datatypes::{DataType, Field, FieldRef, Fields, Int64Type, Schema};
use datafusion::common::{Result, ScalarValue};
use datafusion::datasource::MemTable;
use datafusion::functions_aggregate::expr_fn::avg;
use datafusion::logical_expr::function::{AccumulatorArgs, StateFieldsArgs};
use datafusion::logical_expr::{
    Accumulator, AggregateUDF, AggregateUDFImpl, EmitTo, GroupsAccumulator, Signature, Volatility,
    col,
};
use datafusion::prelude::{SessionConfig, SessionContext};

// ---------------------------------------------------------------------------
// The Rocoto side: `mean`, as its four functions.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Mean {
    total: i64,
    n: i64,
}

fn init() -> Mean {
    Mean { total: 0, n: 0 }
}

fn step(acc: Mean, v: i64) -> Mean {
    Mean {
        total: acc.total + v,
        n: acc.n + 1,
    }
}

static MERGES: AtomicUsize = AtomicUsize::new(0);
/// Off while timing: eight threads incrementing one counter would cost more
/// than `merge` itself.
static COUNTING: AtomicBool = AtomicBool::new(true);

fn merge(a: Mean, b: Mean) -> Mean {
    if COUNTING.load(Ordering::Relaxed) {
        MERGES.fetch_add(1, Ordering::Relaxed);
    }
    Mean {
        total: a.total + b.total,
        n: a.n + b.n,
    }
}

fn finish(acc: Mean) -> Option<f64> {
    if acc.n == 0 {
        None
    } else {
        Some(acc.total as f64 / acc.n as f64)
    }
}

// ---------------------------------------------------------------------------
// The adapter.

#[derive(Debug, PartialEq, Eq, Hash)]
struct Protocol {
    signature: Signature,
    /// Whether to offer DataFusion a `GroupsAccumulator`: every group's
    /// state in one `Vec`, not one boxed `Accumulator` per group.
    grouped: bool,
}

fn state_fields() -> Fields {
    Fields::from(vec![
        Field::new("total", DataType::Int64, false),
        Field::new("n", DataType::Int64, false),
    ])
}

fn option_f64() -> DataType {
    DataType::Struct(Fields::from(vec![
        Field::new("tag", DataType::UInt8, false),
        Field::new("some", DataType::Float64, false),
    ]))
}

impl AggregateUDFImpl for Protocol {
    fn name(&self) -> &str {
        if self.grouped { "mean_grouped" } else { "mean" }
    }
    fn groups_accumulator_supported(&self, _: AccumulatorArgs) -> bool {
        self.grouped
    }
    fn create_groups_accumulator(&self, _: AccumulatorArgs) -> Result<Box<dyn GroupsAccumulator>> {
        Ok(Box::new(Groups(vec![])))
    }
    fn signature(&self) -> &Signature {
        &self.signature
    }
    fn return_type(&self, _: &[DataType]) -> Result<DataType> {
        Ok(option_f64())
    }
    fn accumulator(&self, _: AccumulatorArgs) -> Result<Box<dyn Accumulator>> {
        Ok(Box::new(Acc(init())))
    }
    // The tuple state crosses partitions as one struct column.
    fn state_fields(&self, _: StateFieldsArgs) -> Result<Vec<FieldRef>> {
        Ok(vec![Arc::new(Field::new(
            "state",
            DataType::Struct(state_fields()),
            false,
        ))])
    }
}

#[derive(Debug)]
struct Acc(Mean);

impl Accumulator for Acc {
    fn update_batch(&mut self, values: &[ArrayRef]) -> Result<()> {
        for v in values[0].as_primitive::<Int64Type>().values() {
            self.0 = step(self.0, *v);
        }
        Ok(())
    }

    fn merge_batch(&mut self, states: &[ArrayRef]) -> Result<()> {
        let s = states[0].as_struct();
        let total = s.column(0).as_primitive::<Int64Type>();
        let n = s.column(1).as_primitive::<Int64Type>();
        for i in 0..s.len() {
            self.0 = merge(
                self.0,
                Mean {
                    total: total.value(i),
                    n: n.value(i),
                },
            );
        }
        Ok(())
    }

    fn state(&mut self) -> Result<Vec<ScalarValue>> {
        let s = StructArray::new(
            state_fields(),
            vec![
                Arc::new(Int64Array::from(vec![self.0.total])),
                Arc::new(Int64Array::from(vec![self.0.n])),
            ],
            None,
        );
        Ok(vec![ScalarValue::Struct(Arc::new(s))])
    }

    fn evaluate(&mut self) -> Result<ScalarValue> {
        let r = finish(self.0);
        let DataType::Struct(fields) = option_f64() else {
            unreachable!()
        };
        let s = StructArray::new(
            fields,
            vec![
                Arc::new(UInt8Array::from(vec![r.is_some() as u8])),
                Arc::new(Float64Array::from(vec![r.unwrap_or(0.0)])),
            ],
            None,
        );
        Ok(ScalarValue::Struct(Arc::new(s)))
    }

    fn size(&self) -> usize {
        size_of::<Self>()
    }
}

/// Every group's state, indexed by group. The state type is `Mean` here,
/// but nothing else about `mean` is: the state is only ever touched
/// through `init`, `step`, `merge` and `finish`, so main can make this
/// generic over the protocol's state type.
#[derive(Debug)]
struct Groups(Vec<Mean>);

impl Groups {
    fn grow(&mut self, n: usize) {
        if self.0.len() < n {
            self.0.resize(n, init());
        }
    }
}

fn states_array(states: &[Mean]) -> ArrayRef {
    Arc::new(StructArray::new(
        state_fields(),
        vec![
            Arc::new(Int64Array::from_iter_values(states.iter().map(|m| m.total))),
            Arc::new(Int64Array::from_iter_values(states.iter().map(|m| m.n))),
        ],
        None,
    ))
}

impl GroupsAccumulator for Groups {
    fn update_batch(
        &mut self,
        values: &[ArrayRef],
        groups: &[usize],
        filter: Option<&BooleanArray>,
        total: usize,
    ) -> Result<()> {
        assert!(filter.is_none(), "PoC shortcut: no FILTER clauses");
        self.grow(total);
        let v = values[0].as_primitive::<Int64Type>().values();
        for (g, v) in groups.iter().zip(v) {
            self.0[*g] = step(self.0[*g], *v);
        }
        Ok(())
    }

    fn merge_batch(&mut self, values: &[ArrayRef], groups: &[usize], total: usize) -> Result<()> {
        self.grow(total);
        let s = values[0].as_struct();
        let t = s.column(0).as_primitive::<Int64Type>();
        let n = s.column(1).as_primitive::<Int64Type>();
        for (i, g) in groups.iter().enumerate() {
            self.0[*g] = merge(
                self.0[*g],
                Mean {
                    total: t.value(i),
                    n: n.value(i),
                },
            );
        }
        Ok(())
    }

    fn state(&mut self, emit: EmitTo) -> Result<Vec<ArrayRef>> {
        Ok(vec![states_array(&emit.take_needed(&mut self.0))])
    }

    fn evaluate(&mut self, emit: EmitTo) -> Result<ArrayRef> {
        let rs: Vec<Option<f64>> = emit
            .take_needed(&mut self.0)
            .into_iter()
            .map(finish)
            .collect();
        let DataType::Struct(fields) = option_f64() else {
            unreachable!()
        };
        Ok(Arc::new(StructArray::new(
            fields,
            vec![
                Arc::new(UInt8Array::from_iter_values(
                    rs.iter().map(|r| r.is_some() as u8),
                )),
                Arc::new(Float64Array::from_iter_values(
                    rs.iter().map(|r| r.unwrap_or(0.0)),
                )),
            ],
            None,
        )))
    }

    /// Each row as its own group: `step(init(), v)`. DataFusion uses this
    /// when partial aggregation is not reducing the rows enough.
    fn convert_to_state(
        &self,
        values: &[ArrayRef],
        filter: Option<&BooleanArray>,
    ) -> Result<Vec<ArrayRef>> {
        assert!(filter.is_none(), "PoC shortcut: no FILTER clauses");
        let v = values[0].as_primitive::<Int64Type>().values();
        let states: Vec<Mean> = v.iter().map(|v| step(init(), *v)).collect();
        Ok(vec![states_array(&states)])
    }

    fn size(&self) -> usize {
        self.0.capacity() * size_of::<Mean>()
    }
}

fn mean_udaf() -> AggregateUDF {
    udaf(false)
}

fn udaf(grouped: bool) -> AggregateUDF {
    AggregateUDF::from(Protocol {
        signature: Signature::exact(vec![DataType::Int64], Volatility::Immutable),
        grouped,
    })
}

// ---------------------------------------------------------------------------
// Data: `rows` rows in `parts` partitions, key i % keys, value
// (i * 7919) % 1001 - 500.

fn table(rows: usize, keys: i64, parts: usize) -> (MemTable, Vec<(i64, i64, i64)>) {
    let k: Vec<i64> = (0..rows as i64).map(|i| i % keys).collect();
    let v: Vec<i64> = (0..rows as i64).map(|i| (i * 7919) % 1001 - 500).collect();
    let mut expect = vec![(0i64, 0i64, 0i64); keys as usize];
    for (k, v) in k.iter().zip(&v) {
        let e = &mut expect[*k as usize];
        e.0 = *k;
        e.1 += v;
        e.2 += 1;
    }
    let schema = Arc::new(Schema::new(vec![
        Field::new("k", DataType::Int64, false),
        Field::new("v", DataType::Int64, false),
    ]));
    let batch = RecordBatch::try_new(
        schema.clone(),
        vec![Arc::new(Int64Array::from(k)), Arc::new(Int64Array::from(v))],
    )
    .unwrap();
    // Each partition gets its share in 8192-row batches.
    let per = rows.div_ceil(parts);
    let partitions: Vec<Vec<RecordBatch>> = (0..parts)
        .map(|p| {
            let (start, end) = (p * per, ((p + 1) * per).min(rows));
            (start..end)
                .step_by(8192)
                .map(|o| batch.slice(o, 8192.min(end - o)))
                .collect()
        })
        .collect();
    (MemTable::try_new(schema, partitions).unwrap(), expect)
}

fn ctx(partitions: usize) -> SessionContext {
    let ctx =
        SessionContext::new_with_config(SessionConfig::new().with_target_partitions(partitions));
    ctx.register_udaf(mean_udaf());
    ctx
}

/// Groups by `k` and checks every group's mean against `expect`.
async fn check(
    rows: usize,
    keys: i64,
    parts: usize,
    grouped: bool,
) -> std::result::Result<String, String> {
    let ctx = ctx(parts);
    let (t, expect) = table(rows, keys, parts);
    ctx.register_table("t", Arc::new(t)).unwrap();
    MERGES.store(0, Ordering::Relaxed);
    let df = ctx
        .table("t")
        .await
        .unwrap()
        .aggregate(
            vec![col("k")],
            vec![udaf(grouped).call(vec![col("v")]).alias("m")],
        )
        .map_err(|e| format!("ERR plan: {e}"))?;
    let batches = df.collect().await.map_err(|e| format!("ERR run: {e}"))?;
    let mut seen = std::collections::HashSet::new();
    for b in &batches {
        let k = b.column(0).as_primitive::<Int64Type>();
        let m = b.column(1).as_struct();
        let tag = m
            .column(0)
            .as_primitive::<datafusion::arrow::datatypes::UInt8Type>();
        let some = m
            .column(1)
            .as_primitive::<datafusion::arrow::datatypes::Float64Type>();
        for i in 0..b.num_rows() {
            let (_, total, n) = expect[k.value(i) as usize];
            let want = total as f64 / n as f64;
            if tag.value(i) != 1 || some.value(i) != want {
                return Err(format!(
                    "WRONG: key {} gave ({}, {}), expected (1, {want})",
                    k.value(i),
                    tag.value(i),
                    some.value(i)
                ));
            }
            if !seen.insert(k.value(i)) {
                return Err(format!("WRONG: key {} returned twice", k.value(i)));
            }
        }
    }
    if seen.len() as i64 != keys {
        return Err(format!("WRONG: {} groups, expected {keys}", seen.len()));
    }
    Ok(format!("{} merges", MERGES.load(Ordering::Relaxed)))
}

/// An empty relation's mean is `none`.
async fn empty() -> std::result::Result<String, String> {
    let ctx = ctx(4);
    let (t, _) = table(0, 1, 1);
    ctx.register_table("t", Arc::new(t)).unwrap();
    let batches = ctx
        .table("t")
        .await
        .unwrap()
        .aggregate(vec![], vec![mean_udaf().call(vec![col("v")]).alias("m")])
        .map_err(|e| format!("ERR plan: {e}"))?
        .collect()
        .await
        .map_err(|e| format!("ERR run: {e}"))?;
    let m = batches[0].column(0).as_struct();
    let tag = m
        .column(0)
        .as_primitive::<datafusion::arrow::datatypes::UInt8Type>();
    if batches[0].num_rows() == 1 && tag.value(0) == 0 {
        Ok(String::new())
    } else {
        Err("WRONG: expected one row holding none".into())
    }
}

async fn bench() {
    COUNTING.store(false, Ordering::Relaxed);
    let rows = 4_000_000;
    println!("\n{rows} rows, 8 partitions (ms, best of 5)\n");
    println!(
        "{:<12}{:>14}{:>14}{:>14}",
        "groups", "protocol", "grouped", "built-in avg"
    );
    for keys in [1i64, 1_000, 100_000] {
        let ctx = ctx(8);
        let (t, _) = table(rows, keys, 8);
        ctx.register_table("t", Arc::new(t)).unwrap();
        let mut times = vec![];
        for which in 0..3 {
            let mut best = f64::MAX;
            for _ in 0..5 {
                let agg = match which {
                    0 => udaf(false).call(vec![col("v")]),
                    1 => udaf(true).call(vec![col("v")]),
                    _ => avg(col("v")),
                };
                let df = ctx
                    .table("t")
                    .await
                    .unwrap()
                    .aggregate(vec![col("k")], vec![agg.alias("m")])
                    .unwrap();
                let t = std::time::Instant::now();
                df.collect().await.unwrap();
                best = best.min(t.elapsed().as_secs_f64() * 1000.0);
            }
            times.push(best);
        }
        println!(
            "{keys:<12}{:>14.1}{:>14.1}{:>14.1}",
            times[0], times[1], times[2]
        );
    }
}

#[tokio::main]
async fn main() {
    if std::env::var("BENCH").is_ok() {
        bench().await;
        return;
    }
    let checks = [
        (
            "one partition, 10 groups",
            check(100_000, 10, 1, false).await,
        ),
        (
            "8 partitions, 10 groups",
            check(100_000, 10, 8, false).await,
        ),
        (
            "8 partitions, 50k groups",
            check(200_000, 50_000, 8, false).await,
        ),
        ("8 partitions, 1 group", check(100_000, 1, 8, false).await),
        (
            "grouped: 8 partitions, 10 groups",
            check(100_000, 10, 8, true).await,
        ),
        (
            "grouped: 8 partitions, 50k groups",
            check(200_000, 50_000, 8, true).await,
        ),
        ("empty relation gives none", empty().await),
    ];
    println!();
    for (name, r) in checks {
        match r {
            Ok(note) => println!("{name:<32}ok     {note}"),
            Err(e) => println!("{name:<32}{e}"),
        }
    }
}
