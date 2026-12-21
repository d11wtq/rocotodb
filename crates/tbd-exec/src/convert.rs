//! Conversion between tbd tuples and Arrow record batches.

use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, BooleanArray, BooleanBuilder, Int64Array, Int64Builder, StringArray,
    StringBuilder,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, Schema, SchemaRef};
use datafusion::arrow::record_batch::RecordBatch;
use tbd_core::{Heading, ScalarType, Tuple, Value};

use crate::session::ExecError;

pub fn arrow_type(ty: ScalarType) -> DataType {
    match ty {
        ScalarType::Integer => DataType::Int64,
        ScalarType::Char => DataType::Utf8,
        ScalarType::Boolean => DataType::Boolean,
    }
}

/// The Arrow schema for a heading: canonical attribute order, no nulls.
pub fn schema_for(heading: &Heading) -> SchemaRef {
    Arc::new(Schema::new(
        heading
            .iter()
            .map(|(name, ty)| Field::new(name, arrow_type(ty), false))
            .collect::<Vec<_>>(),
    ))
}

/// Builds a record batch from tuples in canonical attribute order.
pub fn tuples_to_batch(heading: &Heading, tuples: &[Tuple]) -> Result<RecordBatch, ExecError> {
    let columns: Vec<ArrayRef> = heading
        .iter()
        .enumerate()
        .map(|(i, (_, ty))| -> ArrayRef {
            match ty {
                ScalarType::Integer => {
                    let mut b = Int64Builder::with_capacity(tuples.len());
                    for t in tuples {
                        let Value::Integer(v) = &t.0[i] else {
                            unreachable!("type checked")
                        };
                        b.append_value(*v);
                    }
                    Arc::new(b.finish())
                }
                ScalarType::Char => {
                    let mut b = StringBuilder::new();
                    for t in tuples {
                        let Value::Char(v) = &t.0[i] else {
                            unreachable!("type checked")
                        };
                        b.append_value(v);
                    }
                    Arc::new(b.finish())
                }
                ScalarType::Boolean => {
                    let mut b = BooleanBuilder::with_capacity(tuples.len());
                    for t in tuples {
                        let Value::Boolean(v) = &t.0[i] else {
                            unreachable!("type checked")
                        };
                        b.append_value(*v);
                    }
                    Arc::new(b.finish())
                }
            }
        })
        .collect();
    let schema = schema_for(heading);
    if columns.is_empty() {
        let opts = datafusion::arrow::record_batch::RecordBatchOptions::new()
            .with_row_count(Some(tuples.len()));
        return Ok(RecordBatch::try_new_with_options(schema, columns, &opts)?);
    }
    Ok(RecordBatch::try_new(schema, columns)?)
}

/// Normalises engine output to the canonical schema for `heading`: columns
/// selected by name, cast to tbd's Arrow types, and checked for nulls.
pub fn normalize_batch(heading: &Heading, batch: &RecordBatch) -> Result<RecordBatch, ExecError> {
    let schema = schema_for(heading);
    let mut columns = Vec::with_capacity(heading.len());
    for field in schema.fields() {
        let col = batch.column_by_name(field.name()).ok_or_else(|| {
            ExecError::Internal(format!(
                "engine output is missing attribute `{}`",
                field.name()
            ))
        })?;
        if col.null_count() > 0 {
            return Err(ExecError::Internal(format!(
                "engine produced a null for attribute `{}`",
                field.name()
            )));
        }
        columns.push(cast(col, field.data_type())?);
    }
    if columns.is_empty() {
        let opts = datafusion::arrow::record_batch::RecordBatchOptions::new()
            .with_row_count(Some(batch.num_rows()));
        return Ok(RecordBatch::try_new_with_options(schema, columns, &opts)?);
    }
    Ok(RecordBatch::try_new(schema, columns)?)
}

/// Reads tuples (in canonical order for `heading`) out of record batches.
pub fn batches_to_tuples(
    heading: &Heading,
    batches: &[RecordBatch],
) -> Result<Vec<Tuple>, ExecError> {
    let mut out = Vec::new();
    for batch in batches {
        let batch = normalize_batch(heading, batch)?;
        let mut rows: Vec<Vec<Value>> = (0..batch.num_rows())
            .map(|_| Vec::with_capacity(heading.len()))
            .collect();
        for (col, (_, ty)) in batch.columns().iter().zip(heading.iter()) {
            match ty {
                ScalarType::Integer => {
                    let a = col.as_any().downcast_ref::<Int64Array>().expect("cast");
                    for (r, v) in rows.iter_mut().zip(a.values()) {
                        r.push(Value::Integer(*v));
                    }
                }
                ScalarType::Char => {
                    let a = col.as_any().downcast_ref::<StringArray>().expect("cast");
                    for (i, r) in rows.iter_mut().enumerate() {
                        r.push(Value::Char(a.value(i).to_string()));
                    }
                }
                ScalarType::Boolean => {
                    let a = col.as_any().downcast_ref::<BooleanArray>().expect("cast");
                    for (i, r) in rows.iter_mut().enumerate() {
                        r.push(Value::Boolean(a.value(i)));
                    }
                }
            }
        }
        out.extend(rows.into_iter().map(Tuple));
    }
    Ok(out)
}
