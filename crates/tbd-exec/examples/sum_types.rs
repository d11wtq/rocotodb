//! Sum-types spike: how well does DataFusion 56 handle enum and `option`
//! values, in each representation we might choose for the engine?
//!
//! Run with `cargo run -p tbd-exec --example sum_types`. It prints one row
//! per operation and one column per representation: `ok`, `WRONG` (it ran
//! but gave the wrong answer) or `ERR` (DataFusion refused), followed by the
//! details of every failure.
//!
//! The enum under test is Rocoto's (declaration order matters for ordering):
//!
//! ```text
//! type weapon = enum { fists, crossbow(i64), rifle { caliber: f64, auto: bool } }
//! ```
//!
//! Representations of `weapon`:
//!
//! ```text
//!  union    Arrow dense union, one child per variant:
//!           Union[ fists: Struct{}, crossbow: Struct{0: i64},
//!                  rifle: Struct{caliber: f64, auto: bool} ]
//!
//!  tagged   Struct{ tag: u8, crossbow: Struct{0}?, rifle: Struct{...}? }
//!           children of the variants not taken are null (unit variants
//!           need no child at all)
//!
//!  filled   as tagged, but the children of the variants not taken hold
//!           zero values instead of nulls, so the struct holds no nulls
//! ```
//!
//! Representations of `option<i64>`:
//!
//! ```text
//!  union    Union[ none: Struct{}, some: i64 ]
//!  filled   Struct{ tag: u8, some: i64 }     none's `some` is 0
//!  nullable i64?                             none is an Arrow null
//! ```
//!
//! PoC shortcut: throwaway probe code; nothing here is meant to carry over.

use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, BooleanArray, Float64Array, Int64Array, RecordBatch, StringArray, StructArray,
    UInt8Array, UnionArray,
};
use datafusion::arrow::buffer::ScalarBuffer;
use datafusion::arrow::datatypes::{DataType, Field, Fields, Schema, UnionFields};
use datafusion::arrow::ipc::reader::StreamReader;
use datafusion::arrow::ipc::writer::StreamWriter;
use datafusion::common::{JoinType, NullEquality, ScalarValue};
use datafusion::functions::expr_fn::{get_field, union_extract, union_tag};
use datafusion::functions_aggregate::expr_fn::count;
use datafusion::logical_expr::{Expr, LogicalPlanBuilder, Operator, binary_expr, col, lit, when};
use datafusion::prelude::{DataFrame, SessionContext};

// ---------------------------------------------------------------------------
// Values

#[derive(Clone, Copy, Debug)]
enum Weapon {
    Fists,
    Crossbow(i64),
    Rifle { caliber: f64, auto: bool },
}

use Weapon::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rep {
    Union,
    Tagged,
    Filled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum OptRep {
    Union,
    Filled,
    Nullable,
}

fn tag(w: &Weapon) -> u8 {
    match w {
        Fists => 0,
        Crossbow(_) => 1,
        Rifle { .. } => 2,
    }
}

fn crossbow_fields() -> Fields {
    Fields::from(vec![Field::new("0", DataType::Int64, false)])
}

fn rifle_fields() -> Fields {
    Fields::from(vec![
        Field::new("caliber", DataType::Float64, false),
        Field::new("auto", DataType::Boolean, false),
    ])
}

fn struct_of(fields: Fields, cols: Vec<ArrayRef>, nulls: Option<Vec<bool>>) -> StructArray {
    StructArray::new(fields, cols, nulls.map(|v| v.into()))
}

/// The array for `ws` in representation `rep`.
fn weapons(rep: Rep, ws: &[Weapon]) -> ArrayRef {
    match rep {
        Rep::Union => {
            // Dense: each child holds only the values of its own variant.
            let mut ids = vec![];
            let mut offsets = vec![];
            let (mut fists, mut bolts, mut cal, mut auto) = (0usize, vec![], vec![], vec![]);
            for w in ws {
                ids.push(tag(w) as i8);
                match *w {
                    Fists => {
                        offsets.push(fists as i32);
                        fists += 1;
                    }
                    Crossbow(b) => {
                        offsets.push(bolts.len() as i32);
                        bolts.push(b);
                    }
                    Rifle { caliber, auto: a } => {
                        offsets.push(cal.len() as i32);
                        cal.push(caliber);
                        auto.push(a);
                    }
                }
            }
            let children: Vec<ArrayRef> = vec![
                Arc::new(StructArray::new_empty_fields(fists, None)),
                Arc::new(struct_of(
                    crossbow_fields(),
                    vec![Arc::new(Int64Array::from(bolts))],
                    None,
                )),
                Arc::new(struct_of(
                    rifle_fields(),
                    vec![
                        Arc::new(Float64Array::from(cal)),
                        Arc::new(BooleanArray::from(auto)),
                    ],
                    None,
                )),
            ];
            Arc::new(
                UnionArray::try_new(
                    weapon_union_fields(),
                    ScalarBuffer::from(ids),
                    Some(ScalarBuffer::from(offsets)),
                    children,
                )
                .unwrap(),
            )
        }
        Rep::Tagged | Rep::Filled => {
            // Sparse: every child has a slot for every row.
            let tags: Vec<u8> = ws.iter().map(tag).collect();
            let bolts: Vec<i64> = ws
                .iter()
                .map(|w| if let Crossbow(b) = w { *b } else { 0 })
                .collect();
            let (cal, auto): (Vec<f64>, Vec<bool>) = ws
                .iter()
                .map(|w| match w {
                    Rifle { caliber, auto } => (*caliber, *auto),
                    _ => (0.0, false),
                })
                .unzip();
            let nulls =
                |t: u8| (rep == Rep::Tagged).then(|| tags.iter().map(|x| *x == t).collect());
            let crossbow = struct_of(
                crossbow_fields(),
                vec![Arc::new(Int64Array::from(bolts))],
                nulls(1),
            );
            let rifle = struct_of(
                rifle_fields(),
                vec![
                    Arc::new(Float64Array::from(cal)),
                    Arc::new(BooleanArray::from(auto)),
                ],
                nulls(2),
            );
            let nullable = rep == Rep::Tagged;
            Arc::new(struct_of(
                Fields::from(vec![
                    Field::new("tag", DataType::UInt8, false),
                    Field::new("crossbow", DataType::Struct(crossbow_fields()), nullable),
                    Field::new("rifle", DataType::Struct(rifle_fields()), nullable),
                ]),
                vec![
                    Arc::new(UInt8Array::from(tags)),
                    Arc::new(crossbow),
                    Arc::new(rifle),
                ],
                None,
            ))
        }
    }
}

fn weapon_union_fields() -> UnionFields {
    UnionFields::try_new(
        vec![0, 1, 2],
        vec![
            Field::new("fists", DataType::Struct(Fields::empty()), false),
            Field::new("crossbow", DataType::Struct(crossbow_fields()), false),
            Field::new("rifle", DataType::Struct(rifle_fields()), false),
        ],
    )
    .unwrap()
}

fn option_union_fields() -> UnionFields {
    UnionFields::try_new(
        vec![0, 1],
        vec![
            Field::new("none", DataType::Struct(Fields::empty()), false),
            Field::new("some", DataType::Int64, false),
        ],
    )
    .unwrap()
}

fn options(rep: OptRep, vs: &[Option<i64>]) -> ArrayRef {
    match rep {
        OptRep::Nullable => Arc::new(Int64Array::from(vs.to_vec())),
        OptRep::Filled => Arc::new(struct_of(
            option_filled_fields(),
            vec![
                Arc::new(UInt8Array::from_iter_values(
                    vs.iter().map(|v| v.is_some() as u8),
                )),
                Arc::new(Int64Array::from_iter_values(
                    vs.iter().map(|v| v.unwrap_or(0)),
                )),
            ],
            None,
        )),
        OptRep::Union => {
            let mut ids = vec![];
            let mut offsets = vec![];
            let (mut nones, mut somes) = (0usize, vec![]);
            for v in vs {
                match v {
                    None => {
                        ids.push(0i8);
                        offsets.push(nones as i32);
                        nones += 1;
                    }
                    Some(x) => {
                        ids.push(1);
                        offsets.push(somes.len() as i32);
                        somes.push(*x);
                    }
                }
            }
            Arc::new(
                UnionArray::try_new(
                    option_union_fields(),
                    ScalarBuffer::from(ids),
                    Some(ScalarBuffer::from(offsets)),
                    vec![
                        Arc::new(StructArray::new_empty_fields(nones, None)),
                        Arc::new(Int64Array::from(somes)),
                    ],
                )
                .unwrap(),
            )
        }
    }
}

fn option_filled_fields() -> Fields {
    Fields::from(vec![
        Field::new("tag", DataType::UInt8, false),
        Field::new("some", DataType::Int64, false),
    ])
}

fn batch(cols: Vec<(&str, ArrayRef)>) -> RecordBatch {
    let schema = Schema::new(
        cols.iter()
            .map(|(n, a)| {
                Field::new(
                    *n,
                    a.data_type().clone(),
                    a.null_count() > 0 || a.is_nullable(),
                )
            })
            .collect::<Vec<_>>(),
    );
    RecordBatch::try_new(Arc::new(schema), cols.into_iter().map(|(_, a)| a).collect()).unwrap()
}

/// One weapon value as a literal, in `rep`.
fn weapon_lit(rep: Rep, w: Weapon) -> Expr {
    lit(ScalarValue::try_from_array(&weapons(rep, &[w]), 0).unwrap())
}

// ---------------------------------------------------------------------------
// Data
//
//   items:  id  weapon                     owners: owner  weapon
//           1   fists                              ann    crossbow(10)
//           2   crossbow(10)                       bob    fists
//           3   rifle { 7.62, true }              cy     rifle { 7.62, true }
//           4   rifle { 12.7, false }               dee    crossbow(99)
//           5   crossbow(10)
//           6   fists
//
//   stock:  id  maybe        (option<i64>)
//           1   none
//           2   some(5)
//           3   some(5)
//           4   none
//           5   some(-1)

// Caliber order and `auto` order disagree, so ordering by weapon shows
// whether fields are compared in declaration order.
const R762: Weapon = Rifle {
    caliber: 7.62,
    auto: true,
};
const R127: Weapon = Rifle {
    caliber: 12.7,
    auto: false,
};

fn items(rep: Rep) -> RecordBatch {
    let ws = [Fists, Crossbow(10), R762, R127, Crossbow(10), Fists];
    batch(vec![
        ("id", Arc::new(Int64Array::from_iter_values(1..=6))),
        ("weapon", weapons(rep, &ws)),
    ])
}

fn owners(rep: Rep) -> RecordBatch {
    let ws = [Crossbow(10), Fists, R762, Crossbow(99)];
    batch(vec![
        (
            "owner",
            Arc::new(StringArray::from(vec!["ann", "bob", "cy", "dee"])),
        ),
        ("w2", weapons(rep, &ws)),
    ])
}

fn stock(rep: OptRep) -> RecordBatch {
    let vs = [None, Some(5), Some(5), None, Some(-1)];
    batch(vec![
        ("id", Arc::new(Int64Array::from_iter_values(1..=5))),
        ("maybe", options(rep, &vs)),
    ])
}

// ---------------------------------------------------------------------------
// Checks

/// What a check expects from the result.
enum Expect {
    /// The `id` column, in this order.
    Ids(Vec<i64>),
    /// The `id` column, in any order.
    IdSet(Vec<i64>),
    /// This many rows.
    Rows(usize),
    /// The `n` column, in this order.
    Counts(Vec<i64>),
}

type Outcome = Result<(), String>;

async fn check(df: datafusion::error::Result<DataFrame>, expect: Expect) -> Outcome {
    let batches = df
        .map_err(|e| format!("ERR plan: {e}"))?
        .collect()
        .await
        .map_err(|e| format!("ERR run: {e}"))?;
    let rows: usize = batches.iter().map(|b| b.num_rows()).sum();
    let column = |name: &str| -> Vec<i64> {
        batches
            .iter()
            .flat_map(|b| {
                let a = b.column_by_name(name).expect("no such column");
                let a = a.as_any().downcast_ref::<Int64Array>().unwrap();
                a.values().to_vec()
            })
            .collect()
    };
    let ids = || column("id");
    match expect {
        Expect::Counts(want) => {
            let got = column("n");
            if got == want {
                Ok(())
            } else {
                Err(format!("WRONG: counts {got:?}, expected {want:?}"))
            }
        }
        Expect::Rows(n) if rows == n => Ok(()),
        Expect::Rows(n) => Err(format!("WRONG: {rows} rows, expected {n}")),
        Expect::Ids(want) => {
            let got = ids();
            if got == want {
                Ok(())
            } else {
                Err(format!("WRONG: ids {got:?}, expected {want:?}"))
            }
        }
        Expect::IdSet(mut want) => {
            let mut got = ids();
            got.sort();
            want.sort();
            if got == want {
                Ok(())
            } else {
                Err(format!("WRONG: ids {got:?}, expected {want:?}"))
            }
        }
    }
}

fn join(
    ctx: &SessionContext,
    l: DataFrame,
    r: DataFrame,
    kind: JoinType,
    keys: (&str, &str),
    nulls: NullEquality,
) -> datafusion::error::Result<DataFrame> {
    let plan = LogicalPlanBuilder::from(l.into_unoptimized_plan())
        .join_detailed(
            r.into_unoptimized_plan(),
            kind,
            (vec![keys.0], vec![keys.1]),
            None,
            nulls,
        )?
        .build()?;
    Ok(DataFrame::new(ctx.state(), plan))
}

/// Every pair of rows from `l` and `r`.
fn cross(ctx: &SessionContext, l: DataFrame, r: DataFrame) -> datafusion::error::Result<DataFrame> {
    let plan = LogicalPlanBuilder::from(l.into_unoptimized_plan())
        .cross_join(r.into_unoptimized_plan())?
        .build()?;
    Ok(DataFrame::new(ctx.state(), plan))
}

/// Is `weapon` the variant with this tag and name?
fn is_variant(rep: Rep, e: Expr, tag: u8, name: &str) -> Expr {
    match rep {
        Rep::Union => union_tag(e).eq(lit(name)),
        Rep::Tagged | Rep::Filled => get_field(e, "tag").eq(lit(tag)),
    }
}

/// The struct of `weapon`'s fields for the variant `name`.
fn variant_fields(rep: Rep, e: Expr, name: &str) -> Expr {
    match rep {
        Rep::Union => union_extract(e, name),
        Rep::Tagged | Rep::Filled => get_field(e, name),
    }
}

async fn enum_checks(rep: Rep) -> Vec<(&'static str, Outcome)> {
    let ctx = SessionContext::new();
    ctx.register_batch("items", items(rep)).unwrap();
    ctx.register_batch("owners", owners(rep)).unwrap();
    let items = || async { ctx.table("items").await.unwrap() };
    let owners = || async { ctx.table("owners").await.unwrap() };
    let weapons = || async { items().await.select(vec![col("weapon")]).unwrap() };
    let owned = || async {
        owners()
            .await
            .select(vec![col("w2").alias("weapon")])
            .unwrap()
    };
    let mut out = vec![];

    out.push((
        "scan",
        check(Ok(items().await), Expect::Ids(vec![1, 2, 3, 4, 5, 6])).await,
    ));
    out.push((
        "is rifle (tag test)",
        check(
            items()
                .await
                .filter(is_variant(rep, col("weapon"), 2, "rifle")),
            Expect::IdSet(vec![3, 4]),
        )
        .await,
    ));
    out.push((
        "rifle { caliber > 10 } (field read)",
        check(
            items()
                .await
                .filter(is_variant(rep, col("weapon"), 2, "rifle").and(
                    get_field(variant_fields(rep, col("weapon"), "rifle"), "caliber").gt(lit(10.0)),
                )),
            Expect::IdSet(vec![4]),
        )
        .await,
    ));
    out.push((
        "= crossbow(10) (literal)",
        check(
            items()
                .await
                .filter(col("weapon").eq(weapon_lit(rep, Crossbow(10)))),
            Expect::IdSet(vec![2, 5]),
        )
        .await,
    ));
    out.push((
        "= fists (unit literal)",
        check(
            items()
                .await
                .filter(col("weapon").eq(weapon_lit(rep, Fists))),
            Expect::IdSet(vec![1, 6]),
        )
        .await,
    ));
    out.push((
        "= rifle { 7.62, true } (literal)",
        check(
            items()
                .await
                .filter(col("weapon").eq(weapon_lit(rep, R762))),
            Expect::IdSet(vec![3]),
        )
        .await,
    ));
    out.push((
        "weapon = w2 in a filter",
        check(
            cross(&ctx, items().await, owners().await)
                .and_then(|d| d.filter(col("weapon").eq(col("w2")))),
            Expect::IdSet(vec![1, 2, 3, 5, 6]),
        )
        .await,
    ));
    out.push((
        "distinct (projection to a set)",
        check(weapons().await.distinct(), Expect::Rows(4)).await,
    ));
    out.push((
        "join on weapon",
        check(
            join(
                &ctx,
                items().await,
                owners().await,
                JoinType::Inner,
                ("weapon", "w2"),
                NullEquality::NullEqualsNull,
            ),
            Expect::IdSet(vec![1, 2, 3, 5, 6]),
        )
        .await,
    ));
    out.push((
        "semi join (matching)",
        check(
            join(
                &ctx,
                items().await,
                owners().await,
                JoinType::LeftSemi,
                ("weapon", "w2"),
                NullEquality::NullEqualsNull,
            ),
            Expect::IdSet(vec![1, 2, 3, 5, 6]),
        )
        .await,
    ));
    out.push((
        "anti join (not matching)",
        check(
            join(
                &ctx,
                items().await,
                owners().await,
                JoinType::LeftAnti,
                ("weapon", "w2"),
                NullEquality::NullEqualsNull,
            ),
            Expect::IdSet(vec![4]),
        )
        .await,
    ));
    out.push((
        "group by weapon",
        check(
            items()
                .await
                .aggregate(vec![col("weapon")], vec![count(col("id")).alias("n")])
                .and_then(|d| d.sort(vec![col("weapon").sort(true, true)])),
            // fists, crossbow(10), rifle 7.62, rifle 12.7
            Expect::Counts(vec![2, 2, 1, 1]),
        )
        .await,
    ));
    // Declaration order, then fields: fists, crossbow(10), rifle 7.62,
    // rifle 12.7; ties broken by id.
    out.push((
        "order by weapon",
        check(
            items().await.sort(vec![
                col("weapon").sort(true, true),
                col("id").sort(true, true),
            ]),
            Expect::Ids(vec![1, 6, 2, 5, 3, 4]),
        )
        .await,
    ));
    out.push((
        "union (set)",
        check(
            weapons()
                .await
                .union(owned().await)
                .and_then(|d| d.distinct()),
            Expect::Rows(5),
        )
        .await,
    ));
    out.push((
        "intersect",
        check(
            weapons().await.intersect_distinct(owned().await),
            Expect::Rows(3),
        )
        .await,
    ));
    out.push((
        "except",
        check(
            weapons().await.except_distinct(owned().await),
            Expect::Rows(1),
        )
        .await,
    ));
    out.push(("IPC round trip", ipc_round_trip(&self::items(rep))));
    out
}

async fn option_checks(rep: OptRep) -> Vec<(&'static str, Outcome)> {
    let ctx = SessionContext::new();
    ctx.register_batch("stock", stock(rep)).unwrap();
    let stock = || async { ctx.table("stock").await.unwrap() };
    let maybe = || async { stock().await.select(vec![col("maybe")]).unwrap() };
    let is_some = |e: Expr| match rep {
        OptRep::Union => union_tag(e).eq(lit("some")),
        OptRep::Filled => get_field(e, "tag").eq(lit(1u8)),
        OptRep::Nullable => e.is_not_null(),
    };
    let value = |e: Expr| match rep {
        OptRep::Union => union_extract(e, "some"),
        OptRep::Filled => get_field(e, "some"),
        OptRep::Nullable => e,
    };
    let mut out = vec![];

    out.push((
        "is some(v) and v > 0",
        check(
            stock()
                .await
                .filter(is_some(col("maybe")).and(value(col("maybe")).gt(lit(0i64)))),
            Expect::IdSet(vec![2, 3]),
        )
        .await,
    ));
    out.push((
        "distinct (none = none)",
        check(maybe().await.distinct(), Expect::Rows(3)).await,
    ));
    out.push((
        "group by (none = none)",
        check(
            stock()
                .await
                .aggregate(vec![col("maybe")], vec![count(col("id")).alias("n")])
                .and_then(|d| d.sort(vec![col("maybe").sort(true, true)])),
            // none, some(-1), some(5)
            Expect::Counts(vec![2, 1, 2]),
        )
        .await,
    ));
    // Self-join on maybe: none matches none (2 x 2), some(5) matches
    // some(5) (2 x 2), some(-1) matches itself: 9 rows.
    let ctx = &ctx;
    let self_join = |nulls| async move {
        let r = stock()
            .await
            .select(vec![col("id").alias("id2"), col("maybe").alias("m2")])
            .unwrap();
        join(
            ctx,
            stock().await,
            r,
            JoinType::Inner,
            ("maybe", "m2"),
            nulls,
        )
    };
    out.push((
        "join, null-equals-null",
        check(
            self_join(NullEquality::NullEqualsNull).await,
            Expect::Rows(9),
        )
        .await,
    ));
    out.push((
        "join, default null handling",
        check(
            self_join(NullEquality::NullEqualsNothing).await,
            Expect::Rows(9),
        )
        .await,
    ));
    let pairs = || async {
        let r = stock()
            .await
            .select(vec![col("id").alias("id2"), col("maybe").alias("m2")])
            .unwrap();
        cross(ctx, stock().await, r)
    };
    out.push((
        "maybe = m2 in a filter",
        check(
            pairs()
                .await
                .and_then(|d| d.filter(col("maybe").eq(col("m2")))),
            Expect::Rows(9),
        )
        .await,
    ));
    out.push((
        "maybe is not distinct from m2",
        check(
            pairs().await.and_then(|d| {
                d.filter(binary_expr(
                    col("maybe"),
                    Operator::IsNotDistinctFrom,
                    col("m2"),
                ))
            }),
            Expect::Rows(9),
        )
        .await,
    ));
    out.push((
        "= none (literal)",
        check(
            stock().await.filter(col("maybe").eq(lit(
                ScalarValue::try_from_array(&options(rep, &[None]), 0).unwrap(),
            ))),
            Expect::IdSet(vec![1, 4]),
        )
        .await,
    ));
    // `enum { none, some(T) }`: none sorts first, then some by value.
    out.push((
        "order by (none first)",
        check(
            stock().await.sort(vec![
                col("maybe").sort(true, true),
                col("id").sort(true, true),
            ]),
            Expect::Ids(vec![1, 4, 5, 2, 3]),
        )
        .await,
    ));
    out.push((
        "except (none = none)",
        check(
            maybe().await.except_distinct(
                stock()
                    .await
                    .filter(col("id").eq(lit(1i64)))
                    .unwrap()
                    .select(vec![col("maybe")])
                    .unwrap(),
            ),
            Expect::Rows(2),
        )
        .await,
    ));
    out.push((
        "left join builds an option",
        left_join_option(ctx, rep).await,
    ));
    out.push(("IPC round trip", ipc_round_trip(&self::stock(rep))));
    out
}

/// `s left join sp`: a supplier with no shipments gets `none`. DataFusion
/// gives an Arrow null there; the representation has to be built from it.
async fn left_join_option(ctx: &SessionContext, rep: OptRep) -> Outcome {
    let s = batch(vec![("id", Arc::new(Int64Array::from(vec![1, 2, 3])))]);
    let sp = batch(vec![
        ("sid", Arc::new(Int64Array::from(vec![1, 3]))),
        ("qty", Arc::new(Int64Array::from(vec![10, 30]))),
    ]);
    ctx.register_batch("s", s).unwrap();
    ctx.register_batch("sp", sp).unwrap();
    let joined = join(
        ctx,
        ctx.table("s").await.unwrap(),
        ctx.table("sp").await.unwrap(),
        JoinType::Left,
        ("id", "sid"),
        NullEquality::NullEqualsNothing,
    )
    .map_err(|e| format!("ERR plan: {e}"))?;
    let qty = col("qty");
    let built = match rep {
        OptRep::Nullable => qty,
        OptRep::Filled => datafusion::functions::expr_fn::named_struct(vec![
            lit("tag"),
            when(qty.clone().is_null(), lit(0u8))
                .otherwise(lit(1u8))
                .unwrap(),
            lit("some"),
            datafusion::functions::expr_fn::coalesce(vec![qty, lit(0i64)]),
        ]),
        // There is no built-in function that makes a union value from an
        // expression; the nearest is a CASE over union literals, which only
        // works for constants.
        OptRep::Union => return Err("ERR: no expression builds a union; needs a UDF".into()),
    };
    let df = joined
        .select(vec![col("id"), built.alias("maybe")])
        .map_err(|e| format!("ERR plan: {e}"))?;
    // Supplier 2 gets none; 1 and 3 get some(10) and some(30).
    let (nones, somes) = match rep {
        OptRep::Nullable => (
            df.clone().filter(col("maybe").is_null()),
            df.filter(col("maybe").eq(col("id") * lit(10i64))),
        ),
        OptRep::Filled => (
            df.clone()
                .filter(get_field(col("maybe"), "tag").eq(lit(0u8))),
            df.filter(
                get_field(col("maybe"), "tag")
                    .eq(lit(1u8))
                    .and(get_field(col("maybe"), "some").eq(col("id") * lit(10i64))),
            ),
        ),
        OptRep::Union => unreachable!(),
    };
    check(nones, Expect::IdSet(vec![2])).await?;
    check(somes, Expect::IdSet(vec![1, 3])).await
}

fn ipc_round_trip(b: &RecordBatch) -> Outcome {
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
        Ok(())
    } else {
        Err("WRONG: batch changed".into())
    }
}

// ---------------------------------------------------------------------------
// Storage keys
//
// An enum key is its variant's tag byte (declaration order), then the
// variant's fields, each in its own order-preserving, prefix-free encoding:
//
//   fists                    00
//   crossbow(10)             01 | 80 00 00 00 00 00 00 0A
//   rifle { 7.62, true }    02 | <f64 7.62> | 00
//
// Given the tag, the rest is a fixed sequence of types, so the whole is
// prefix-free; and bytes compare tag first, then fields in order, which is
// the derived ordering. `option<T>` is the same with none = 00, some = 01.

fn key_i64(v: i64, out: &mut Vec<u8>) {
    out.extend_from_slice(&((v as u64) ^ (1 << 63)).to_be_bytes());
}

/// IEEE order as unsigned bytes: flip the sign bit of a positive, every bit
/// of a negative. (NaN is excluded by the language; -0.0 is stored as 0.0.)
fn key_f64(v: f64, out: &mut Vec<u8>) {
    let v = if v == 0.0 { 0.0 } else { v };
    let b = v.to_bits();
    let b = if b >> 63 == 0 { b ^ (1 << 63) } else { !b };
    out.extend_from_slice(&b.to_be_bytes());
}

fn key_weapon(w: &Weapon, out: &mut Vec<u8>) {
    out.push(tag(w));
    match *w {
        Fists => {}
        Crossbow(b) => key_i64(b, out),
        Rifle { caliber, auto } => {
            key_f64(caliber, out);
            out.push(auto as u8);
        }
    }
}

fn key_option(v: &Option<Weapon>, out: &mut Vec<u8>) {
    match v {
        None => out.push(0),
        Some(w) => {
            out.push(1);
            key_weapon(w, out);
        }
    }
}

/// The derived ordering: variants in declaration order, then fields.
fn cmp_weapon(a: &Weapon, b: &Weapon) -> std::cmp::Ordering {
    match (a, b) {
        (Crossbow(x), Crossbow(y)) => x.cmp(y),
        (
            Rifle {
                caliber: c1,
                auto: a1,
            },
            Rifle {
                caliber: c2,
                auto: a2,
            },
        ) => (c1 + 0.0).total_cmp(&(c2 + 0.0)).then(a1.cmp(a2)),
        _ => tag(a).cmp(&tag(b)),
    }
}

fn cmp_option(a: &Option<Weapon>, b: &Option<Weapon>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(x), Some(y)) => cmp_weapon(x, y),
        _ => a.is_some().cmp(&b.is_some()),
    }
}

/// Every pair of sample values: byte order matches the derived order, and
/// no key is a proper prefix of another.
fn key_checks() -> Vec<(&'static str, Outcome)> {
    let mut ws = vec![Fists];
    for b in [i64::MIN, -1, 0, 1, 10, i64::MAX] {
        ws.push(Crossbow(b));
    }
    for c in [
        f64::NEG_INFINITY,
        -12.7,
        -0.0,
        0.0,
        7.62,
        12.7,
        f64::INFINITY,
    ] {
        for a in [false, true] {
            ws.push(Rifle {
                caliber: c,
                auto: a,
            });
        }
    }
    let mut opts: Vec<Option<Weapon>> = vec![None];
    opts.extend(ws.iter().copied().map(Some));

    fn pairs<T>(
        vs: &[T],
        key: impl Fn(&T, &mut Vec<u8>),
        cmp: impl Fn(&T, &T) -> std::cmp::Ordering,
    ) -> (Outcome, Outcome) {
        let keys: Vec<Vec<u8>> = vs
            .iter()
            .map(|v| {
                let mut k = vec![];
                key(v, &mut k);
                k
            })
            .collect();
        let (mut order, mut prefix) = (Ok(()), Ok(()));
        for i in 0..vs.len() {
            for j in 0..vs.len() {
                if keys[i].cmp(&keys[j]) != cmp(&vs[i], &vs[j]) && order.is_ok() {
                    order = Err(format!("WRONG: pair {i}, {j} sorts differently"));
                }
                if keys[i] != keys[j] && keys[j].starts_with(&keys[i]) && prefix.is_ok() {
                    prefix = Err(format!("WRONG: key {i} is a prefix of key {j}"));
                }
            }
        }
        (order, prefix)
    }
    let (wo, wp) = pairs(&ws, key_weapon, cmp_weapon);
    let (oo, op) = pairs(&opts, key_option, cmp_option);
    vec![
        ("weapon: byte order = derived order", wo),
        ("weapon: prefix-free", wp),
        ("option<weapon>: byte order = derived order", oo),
        ("option<weapon>: prefix-free", op),
    ]
}

// ---------------------------------------------------------------------------
// Report

fn print_table(title: &str, cols: &[&str], results: &[Vec<(&'static str, Outcome)>]) {
    println!("\n{title}\n");
    print!("{:<40}", "");
    for c in cols {
        print!("{c:<10}");
    }
    println!();
    for (i, (name, _)) in results[0].iter().enumerate() {
        print!("{name:<40}");
        for r in results {
            let cell = match &r[i].1 {
                Ok(()) => "ok",
                Err(e) if e.starts_with("WRONG") => "WRONG",
                Err(_) => "ERR",
            };
            print!("{cell:<10}");
        }
        println!();
    }
    println!();
    for (c, r) in cols.iter().zip(results) {
        for (name, o) in r {
            if let Err(e) = o {
                let e: String = e.lines().next().unwrap_or("").chars().take(220).collect();
                println!("  [{c}] {name}: {e}");
            }
        }
    }
}

/// Rough timings for `option<i64>` at scale: group by, and a join against a
/// small table, in each representation. `BENCH=1`, release mode.
async fn bench() {
    let n = 4_000_000usize;
    let vs: Vec<Option<i64>> = (0..n)
        .map(|i| {
            let x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
            x.is_multiple_of(2).then_some((x % 1000) as i64)
        })
        .collect();
    let small: Vec<Option<i64>> = (0..100).map(|i| (i % 10 != 0).then_some(i * 10)).collect();
    println!("\noption<i64>, {n} rows (ms, best of 5)\n");
    println!(
        "{:<12}{:>12}{:>12}{:>12}",
        "", "group by", "join", "distinct"
    );
    for rep in [OptRep::Union, OptRep::Filled, OptRep::Nullable] {
        let ctx = SessionContext::new();
        let big = batch(vec![
            ("id", Arc::new(Int64Array::from_iter_values(0..n as i64))),
            ("maybe", options(rep, &vs)),
        ]);
        // Split into 8192-row batches, as a scan would produce.
        let parts: Vec<RecordBatch> = (0..n)
            .step_by(8192)
            .map(|o| big.slice(o, 8192.min(n - o)))
            .collect();
        let schema = parts[0].schema();
        let table = datafusion::datasource::MemTable::try_new(schema, vec![parts]).unwrap();
        ctx.register_table("big", Arc::new(table)).unwrap();
        ctx.register_batch(
            "small",
            batch(vec![
                ("id2", Arc::new(Int64Array::from_iter_values(0..100))),
                ("m2", options(rep, &small)),
            ]),
        )
        .unwrap();
        let mut times = vec![];
        for op in 0..3 {
            let mut best = f64::MAX;
            for _ in 0..5 {
                let big = ctx.table("big").await.unwrap();
                let df = match op {
                    0 => big.aggregate(vec![col("maybe")], vec![count(col("id")).alias("n")]),
                    1 => join(
                        &ctx,
                        big,
                        ctx.table("small").await.unwrap(),
                        JoinType::Inner,
                        ("maybe", "m2"),
                        NullEquality::NullEqualsNull,
                    ),
                    _ => big.select(vec![col("maybe")]).and_then(|d| d.distinct()),
                };
                let t = std::time::Instant::now();
                let r = df.unwrap().collect().await;
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                if r.is_ok() {
                    best = best.min(ms);
                }
            }
            times.push(if best == f64::MAX {
                "err".to_string()
            } else {
                format!("{best:.1}")
            });
        }
        println!(
            "{:<12}{:>12}{:>12}{:>12}",
            format!("{rep:?}"),
            times[0],
            times[1],
            times[2]
        );
    }

    // Flat: the filled struct's fields as separate top-level columns, so
    // `maybe` is two columns, `maybe.tag` and `maybe.some`.
    let ctx = SessionContext::new();
    let tags = |v: &[Option<i64>]| -> ArrayRef {
        Arc::new(UInt8Array::from_iter_values(
            v.iter().map(|x| x.is_some() as u8),
        ))
    };
    let vals = |v: &[Option<i64>]| -> ArrayRef {
        Arc::new(Int64Array::from_iter_values(
            v.iter().map(|x| x.unwrap_or(0)),
        ))
    };
    let big = batch(vec![
        ("id", Arc::new(Int64Array::from_iter_values(0..n as i64))),
        ("tag", tags(&vs)),
        ("some", vals(&vs)),
    ]);
    let parts: Vec<RecordBatch> = (0..n)
        .step_by(8192)
        .map(|o| big.slice(o, 8192.min(n - o)))
        .collect();
    let table = datafusion::datasource::MemTable::try_new(parts[0].schema(), vec![parts]).unwrap();
    ctx.register_table("big", Arc::new(table)).unwrap();
    ctx.register_batch(
        "small",
        batch(vec![
            ("id2", Arc::new(Int64Array::from_iter_values(0..100))),
            ("tag2", tags(&small)),
            ("some2", vals(&small)),
        ]),
    )
    .unwrap();
    let mut times = vec![];
    for op in 0..3 {
        let mut best = f64::MAX;
        for _ in 0..5 {
            let big = ctx.table("big").await.unwrap();
            let df = match op {
                0 => big.aggregate(
                    vec![col("tag"), col("some")],
                    vec![count(col("id")).alias("n")],
                ),
                1 => {
                    let plan = LogicalPlanBuilder::from(big.into_unoptimized_plan())
                        .join_detailed(
                            ctx.table("small").await.unwrap().into_unoptimized_plan(),
                            JoinType::Inner,
                            (vec!["tag", "some"], vec!["tag2", "some2"]),
                            None,
                            NullEquality::NullEqualsNull,
                        )
                        .unwrap()
                        .build()
                        .unwrap();
                    Ok(DataFrame::new(ctx.state(), plan))
                }
                _ => big
                    .select(vec![col("tag"), col("some")])
                    .and_then(|d| d.distinct()),
            };
            let t = std::time::Instant::now();
            let r = df.unwrap().collect().await;
            if r.is_ok() {
                best = best.min(t.elapsed().as_secs_f64() * 1000.0);
            }
        }
        times.push(format!("{best:.1}"));
    }
    println!(
        "{:<12}{:>12}{:>12}{:>12}",
        "Flat", times[0], times[1], times[2]
    );
}

#[tokio::main]
async fn main() {
    if std::env::var("BENCH").is_ok() {
        bench().await;
        return;
    }
    if std::env::var("EXPLAIN_UNION_JOIN").is_ok() {
        let ctx = SessionContext::new();
        ctx.register_batch("items", items(Rep::Union)).unwrap();
        ctx.register_batch("owners", owners(Rep::Union)).unwrap();
        let df = join(
            &ctx,
            ctx.table("items").await.unwrap(),
            ctx.table("owners").await.unwrap(),
            JoinType::Inner,
            ("weapon", "w2"),
            NullEquality::NullEqualsNull,
        )
        .unwrap();
        df.explain(false, false).unwrap().show().await.unwrap();
        return;
    }
    let mut enums = vec![];
    for rep in [Rep::Union, Rep::Tagged, Rep::Filled] {
        enums.push(enum_checks(rep).await);
    }
    print_table("weapon (enum)", &["union", "tagged", "filled"], &enums);

    let mut opts = vec![];
    for rep in [OptRep::Union, OptRep::Filled, OptRep::Nullable] {
        opts.push(option_checks(rep).await);
    }
    print_table("option<i64>", &["union", "filled", "nullable"], &opts);

    print_table("storage keys", &["keys"], &[key_checks()]);
}
