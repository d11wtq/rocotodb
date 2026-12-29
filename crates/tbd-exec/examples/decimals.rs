//! Decimal spike: does DataFusion 56 support Rocoto's `decimal<p, s>` up to
//! precision 76 (Arrow's `Decimal256`) as well as up to 38 (`Decimal128`)?
//!
//! Run with `cargo run -p tbd-exec --example decimals`. Each check runs at
//! both widths and prints `ok`, `WRONG` (it ran but the value differs from
//! what the spec says, docs/rocoto.md §3.1) or `ERR` (DataFusion refused),
//! then the details of every failure:
//!
//! ```text
//!                         d128              d256
//!   column a, b           decimal<20, 2>    decimal<60, 2>
//!   wide                  decimal<38, 0>    decimal<76, 0>   (for overflow)
//! ```
//!
//! The spec's result types (§3.1) are not DataFusion's, so each arithmetic
//! check also reports the type DataFusion chose; lowering would cast to
//! the spec's type.
//!
//! PoC shortcut: throwaway probe code; nothing here is meant to carry over.

use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, Decimal128Array, Decimal256Array, RecordBatch};
use datafusion::arrow::datatypes::{DataType, Field, Schema, i256};
use datafusion::arrow::ipc::reader::StreamReader;
use datafusion::arrow::ipc::writer::StreamWriter;
use datafusion::arrow::util::display::array_value_to_string;
use datafusion::common::{JoinType, ScalarValue};
use datafusion::functions::expr_fn::{abs, round};
use datafusion::functions_aggregate::expr_fn::{avg, count, max, min, sum};
use datafusion::logical_expr::{Expr, cast, col, lit};
use datafusion::prelude::{DataFrame, SessionContext};

#[derive(Clone, Copy, PartialEq)]
enum Width {
    D128,
    D256,
}

impl Width {
    fn ty(self, p: u8, s: i8) -> DataType {
        match self {
            Width::D128 => DataType::Decimal128(p, s),
            Width::D256 => DataType::Decimal256(p, s),
        }
    }

    /// The precision of the `a`/`b` columns at this width.
    fn p(self) -> u8 {
        match self {
            Width::D128 => 20,
            Width::D256 => 60,
        }
    }

    /// The widest precision at this width.
    fn max_p(self) -> u8 {
        match self {
            Width::D128 => 38,
            Width::D256 => 76,
        }
    }

    /// An array of `values` (unscaled integers) of type `decimal<p, s>`.
    fn array(self, p: u8, s: i8, values: &[i128]) -> ArrayRef {
        match self {
            Width::D128 => Arc::new(
                Decimal128Array::from(values.to_vec())
                    .with_precision_and_scale(p, s)
                    .unwrap(),
            ),
            Width::D256 => Arc::new(
                Decimal256Array::from(
                    values
                        .iter()
                        .map(|v| i256::from_i128(*v))
                        .collect::<Vec<_>>(),
                )
                .with_precision_and_scale(p, s)
                .unwrap(),
            ),
        }
    }

    /// A literal of type `decimal<p, s>` holding `unscaled`.
    fn lit(self, p: u8, s: i8, unscaled: i128) -> Expr {
        self.lit_str(p, s, &unscaled.to_string())
    }

    /// A literal of type `decimal<p, s>` holding the unscaled digits `v`.
    fn lit_str(self, p: u8, s: i8, v: &str) -> Expr {
        lit(match self {
            Width::D128 => ScalarValue::Decimal128(Some(v.parse().unwrap()), p, s),
            Width::D256 => ScalarValue::Decimal256(Some(i256::from_string(v).unwrap()), p, s),
        })
    }
}

// ---------------------------------------------------------------------------
// Data
//
//   t:  id  k  a        b       (a, b: decimal<p, 2>)
//       1   x  1.00     3.00
//       2   x  -7.00    2.00
//       3   y  2.50     0.40
//       4   y  2.50     -0.40
//       5   z  0.05     1.00

fn table(w: Width) -> RecordBatch {
    let p = w.p();
    let cols: Vec<(&str, ArrayRef)> = vec![
        (
            "id",
            Arc::new(datafusion::arrow::array::Int64Array::from(vec![
                1, 2, 3, 4, 5,
            ])),
        ),
        (
            "k",
            Arc::new(datafusion::arrow::array::StringArray::from(vec![
                "x", "x", "y", "y", "z",
            ])),
        ),
        ("a", w.array(p, 2, &[100, -700, 250, 250, 5])),
        ("b", w.array(p, 2, &[300, 200, 40, -40, 100])),
    ];
    let schema = Schema::new(
        cols.iter()
            .map(|(n, a)| Field::new(*n, a.data_type().clone(), false))
            .collect::<Vec<_>>(),
    );
    RecordBatch::try_new(Arc::new(schema), cols.into_iter().map(|(_, a)| a).collect()).unwrap()
}

// ---------------------------------------------------------------------------
// Checks

type Outcome = Result<String, String>;

/// Runs `df` and renders column `c` of every row, in order, as
/// `"v1, v2, ..."`, then compares with `want`. On success, returns a note
/// (such as the result type).
async fn values(df: datafusion::error::Result<DataFrame>, c: &str, want: &str) -> Outcome {
    let df = df.map_err(|e| format!("ERR plan: {e}"))?;
    let ty = df
        .schema()
        .field_with_unqualified_name(c)
        .map(|f| f.data_type().to_string())
        .unwrap_or_default();
    let batches = df.collect().await.map_err(|e| format!("ERR run: {e}"))?;
    let mut got = vec![];
    for b in &batches {
        let a = b.column_by_name(c).expect("no such column");
        for i in 0..a.len() {
            got.push(array_value_to_string(a, i).unwrap());
        }
    }
    let got = got.join(", ");
    if got == want {
        Ok(ty)
    } else {
        Err(format!("WRONG: got {got} ({ty}), expected {want}"))
    }
}

async fn checks(w: Width) -> Vec<(&'static str, Outcome)> {
    let ctx = SessionContext::new();
    ctx.register_batch("t", table(w)).unwrap();
    let t = || async { ctx.table("t").await.unwrap() };
    let by_id = |df: DataFrame| df.sort(vec![col("id").sort(true, true)]);
    let calc = |e: Expr| async move {
        t().await
            .select(vec![col("id"), e.alias("r")])
            .and_then(by_id)
    };
    let (p, mp) = (w.p(), w.max_p());
    let mut out = vec![];

    out.push((
        "a + b",
        values(
            calc(col("a") + col("b")).await,
            "r",
            "4.00, -5.00, 2.90, 2.10, 1.05",
        )
        .await,
    ));
    out.push((
        "a - b",
        values(
            calc(col("a") - col("b")).await,
            "r",
            "-2.00, -9.00, 2.10, 2.90, -0.95",
        )
        .await,
    ));
    out.push((
        "a * b",
        values(
            calc(col("a") * col("b")).await,
            "r",
            "3.0000, -14.0000, 1.0000, -1.0000, 0.0500",
        )
        .await,
    ));
    // The spec: scale max(s1, s2), truncating toward zero.
    out.push((
        "a / b, at the spec's scale",
        values(
            calc(cast(
                datafusion::functions::expr_fn::trunc(vec![col("a") / col("b"), lit(2i64)]),
                w.ty(mp, 2),
            ))
            .await,
            "r",
            "0.33, -3.50, 6.25, -6.25, 0.05",
        )
        .await,
    ));
    // DataFusion's division truncates, at its own scale (6 here), but a
    // cast to a smaller scale rounds. Truncating first makes the cast exact.
    out.push((
        "2.00 / 3.00 cast to scale 2 (rounds)",
        values(
            calc(cast(w.lit(p, 2, 200) / w.lit(p, 2, 300), w.ty(mp, 2))).await,
            "r",
            "0.66, 0.66, 0.66, 0.66, 0.66",
        )
        .await,
    ));
    out.push((
        "2.00 / 3.00 with trunc, then cast",
        values(
            calc(cast(
                datafusion::functions::expr_fn::trunc(vec![
                    w.lit(p, 2, 200) / w.lit(p, 2, 300),
                    lit(2i64),
                ]),
                w.ty(mp, 2),
            ))
            .await,
            "r",
            "0.66, 0.66, 0.66, 0.66, 0.66",
        )
        .await,
    ));
    // Unequal scales: the spec gives scale max(0, 6) = 6, so 1 / 3.000000
    // is 0.333333. DataFusion divides at a scale of its own choosing,
    // which can be below 6; digits lost there cannot be recovered.
    let tdiv = |e: Expr, s: i64, ty: DataType| {
        cast(datafusion::functions::expr_fn::trunc(vec![e, lit(s)]), ty)
    };
    out.push((
        "1 / 3.000000, DataFusion's own type",
        values(
            calc(w.lit(10, 0, 1) / w.lit(10, 6, 3_000_000)).await,
            "r",
            "0.333333, 0.333333, 0.333333, 0.333333, 0.333333",
        )
        .await,
    ));
    out.push((
        "1 / 3.000000 with trunc, then cast",
        values(
            calc(tdiv(
                w.lit(10, 0, 1) / w.lit(10, 6, 3_000_000),
                6,
                w.ty(mp, 6),
            ))
            .await,
            "r",
            "0.333333, 0.333333, 0.333333, 0.333333, 0.333333",
        )
        .await,
    ));
    // Widening the dividend to the result's scale first keeps the digits.
    out.push((
        "1 / 3.000000, dividend widened to scale 6",
        values(
            calc(tdiv(
                cast(w.lit(10, 0, 1), w.ty(16, 6)) / w.lit(10, 6, 3_000_000),
                6,
                w.ty(mp, 6),
            ))
            .await,
            "r",
            "0.333333, 0.333333, 0.333333, 0.333333, 0.333333",
        )
        .await,
    ));
    out.push((
        "2.00 / 3.00, DataFusion's own type",
        values(
            calc(w.lit(p, 2, 200) / w.lit(p, 2, 300)).await,
            "r",
            "0.666666, 0.666666, 0.666666, 0.666666, 0.666666",
        )
        .await,
    ));
    out.push((
        "cast 0.666 to scale 2 (rounds)",
        values(
            calc(cast(w.lit(p, 3, 666), w.ty(p, 2))).await,
            "r",
            "0.66, 0.66, 0.66, 0.66, 0.66",
        )
        .await,
    ));
    out.push((
        "trunc(0.666, 2) keeps decimal<p, 3>",
        values(
            calc(datafusion::functions::expr_fn::trunc(vec![
                w.lit(p, 3, 666),
                lit(2i64),
            ]))
            .await,
            "r",
            "0.660, 0.660, 0.660, 0.660, 0.660",
        )
        .await,
    ));
    out.push((
        "a / 0 is an error",
        match values(calc(col("a") / w.lit(p, 2, 0)).await, "r", "").await {
            Err(e) if e.starts_with("ERR run") => Ok("errors".into()),
            Err(e) => Err(e),
            Ok(_) => Err("WRONG: no error".into()),
        },
    ));
    // Overflow must be a run-time error (§3.1). Two kinds: past the
    // integer that holds the value (i128 or i256), and past the precision
    // but still inside that integer: 6 * 10^(max-1) doubled needs one
    // digit more than the widest precision allows.
    let six = format!("6{}", "0".repeat(mp as usize - 1));
    let nines = "9".repeat(mp as usize);
    let errors = |o: Outcome| match o {
        Err(e) if e.starts_with("ERR") => Ok("errors".into()),
        Err(e) => Err(e),
        Ok(_) => Err("WRONG: no error".into()),
    };
    out.push((
        "overflow past the integer is an error",
        errors(
            values(
                calc(w.lit_str(mp, 0, &nines) * w.lit_str(mp, 0, &nines)).await,
                "r",
                "",
            )
            .await,
        ),
    ));
    out.push((
        "overflow past the precision is an error",
        errors(
            values(
                calc(w.lit_str(mp, 0, &six) + w.lit_str(mp, 0, &six)).await,
                "r",
                "",
            )
            .await,
        ),
    ));
    out.push((
        "sum past the precision is an error",
        errors(
            values(
                t().await
                    .select(vec![w.lit_str(mp, 0, &six).alias("v")])
                    .and_then(|d| d.aggregate(vec![], vec![sum(col("v")).alias("r")])),
                "r",
                "",
            )
            .await,
        ),
    ));
    out.push((
        "round(a * b, 2)",
        values(
            calc(round(vec![col("a") * col("b"), lit(2i64)])).await,
            "r",
            "3.00, -14.00, 1.00, -1.00, 0.05",
        )
        .await,
    ));
    out.push((
        "round half away from zero (0.125, -0.125)",
        values(
            calc(round(vec![
                datafusion::logical_expr::when(col("id").eq(lit(1i64)), w.lit(p, 3, 125))
                    .otherwise(w.lit(p, 3, -125))
                    .unwrap(),
                lit(2i64),
            ]))
            .await,
            "r",
            "0.13, -0.13, -0.13, -0.13, -0.13",
        )
        .await,
    ));
    out.push((
        "abs(a)",
        values(
            calc(abs(col("a"))).await,
            "r",
            "1.00, 7.00, 2.50, 2.50, 0.05",
        )
        .await,
    ));
    out.push((
        "a < b",
        values(
            calc(col("a").lt(col("b"))).await,
            "r",
            "true, true, false, false, true",
        )
        .await,
    ));
    out.push((
        "decimal<p,2> = decimal<p,3> (widening)",
        values(
            calc(col("a").eq(cast(col("a"), w.ty(p + 1, 3)))).await,
            "r",
            "true, true, true, true, true",
        )
        .await,
    ));
    out.push((
        "mixed with decimal<10, 4>",
        values(
            calc(
                col("a")
                    + cast(
                        lit(ScalarValue::Decimal128(Some(12345), 10, 4)),
                        DataType::Decimal128(10, 4),
                    ),
            )
            .await,
            "r",
            "2.2345, -5.7655, 3.7345, 3.7345, 1.2845",
        )
        .await,
    ));
    out.push((
        "sum(a) by k",
        values(
            t().await
                .aggregate(vec![col("k")], vec![sum(col("a")).alias("r")])
                .and_then(|d| d.sort(vec![col("k").sort(true, true)])),
            "r",
            "-6.00, 5.00, 0.05",
        )
        .await,
    ));
    out.push((
        "avg(b) by k",
        values(
            t().await
                .aggregate(vec![col("k")], vec![avg(col("b")).alias("r")])
                .and_then(|d| d.sort(vec![col("k").sort(true, true)])),
            "r",
            "2.500000, 0.000000, 1.000000",
        )
        .await,
    ));
    out.push((
        "min(a)",
        values(
            t().await.aggregate(vec![], vec![min(col("a")).alias("r")]),
            "r",
            "-7.00",
        )
        .await,
    ));
    out.push((
        "max(a)",
        values(
            t().await.aggregate(vec![], vec![max(col("a")).alias("r")]),
            "r",
            "2.50",
        )
        .await,
    ));
    out.push((
        "group by a",
        values(
            t().await
                .aggregate(vec![col("a")], vec![count(col("id")).alias("r")])
                .and_then(|d| d.sort(vec![col("a").sort(true, true)])),
            "r",
            "1, 1, 1, 2",
        )
        .await,
    ));
    out.push((
        "distinct a",
        values(
            t().await
                .select(vec![col("a")])
                .and_then(|d| d.distinct())
                .and_then(|d| d.sort(vec![col("a").sort(true, true)])),
            "a",
            "-7.00, 0.05, 1.00, 2.50",
        )
        .await,
    ));
    out.push((
        "order by a",
        values(
            t().await
                .sort(vec![col("a").sort(true, true), col("id").sort(true, true)]),
            "id",
            "2, 5, 1, 3, 4",
        )
        .await,
    ));
    out.push((
        "join on a",
        values(
            t().await
                .join(
                    t().await
                        .select(vec![col("a").alias("a2"), col("id").alias("id2")])
                        .unwrap(),
                    JoinType::Inner,
                    &["a"],
                    &["a2"],
                    None,
                )
                .and_then(|d| d.aggregate(vec![], vec![count(col("id")).alias("r")])),
            "r",
            "7",
        )
        .await,
    ));
    out.push((
        "cast to decimal<max, 4>",
        values(
            calc(cast(col("a"), w.ty(mp, 4))).await,
            "r",
            "1.0000, -7.0000, 2.5000, 2.5000, 0.0500",
        )
        .await,
    ));
    out.push(("IPC round trip", ipc(&table(w))));
    out
}

fn ipc(b: &RecordBatch) -> Outcome {
    let mut buf = vec![];
    {
        let mut w =
            StreamWriter::try_new(&mut buf, &b.schema()).map_err(|e| format!("ERR: {e}"))?;
        w.write(b).map_err(|e| format!("ERR: {e}"))?;
        w.finish().map_err(|e| format!("ERR: {e}"))?;
    }
    let r = StreamReader::try_new(buf.as_slice(), None).map_err(|e| format!("ERR: {e}"))?;
    let back: Vec<RecordBatch> = r
        .collect::<Result<_, _>>()
        .map_err(|e| format!("ERR: {e}"))?;
    if back.len() == 1 && &back[0] == b {
        Ok(String::new())
    } else {
        Err("WRONG: batch changed".into())
    }
}

#[tokio::main]
async fn main() {
    let d128 = checks(Width::D128).await;
    let d256 = checks(Width::D256).await;
    println!("\n{:<44}{:<10}{:<10}", "", "d128", "d256");
    let cell = |o: &Outcome| match o {
        Ok(_) => "ok",
        Err(e) if e.starts_with("WRONG") => "WRONG",
        Err(_) => "ERR",
    };
    for ((name, a), (_, b)) in d128.iter().zip(&d256) {
        println!("{name:<44}{:<10}{:<10}", cell(a), cell(b));
    }
    println!();
    for (w, r) in [("d128", &d128), ("d256", &d256)] {
        for (name, o) in r {
            match o {
                Err(e) => {
                    let e: String = e.lines().next().unwrap_or("").chars().take(200).collect();
                    println!("  [{w}] {name}: {e}");
                }
                Ok(ty) if !ty.is_empty() && name.starts_with('a') => {
                    println!("  [{w}] {name}: result type {ty}")
                }
                Ok(_) => {}
            }
        }
    }
}
