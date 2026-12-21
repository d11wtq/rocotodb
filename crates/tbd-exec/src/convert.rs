//! Conversion between tbd tuples and Arrow record batches.

use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, BooleanArray, BooleanBuilder, Int64Array, Int64Builder, StringArray,
    StringBuilder,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, Schema, SchemaRef};
use datafusion::arrow::record_batch::{RecordBatch, RecordBatchOptions};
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
    let mut b = BatchBuilder::new(heading, None, tuples.len());
    for t in tuples {
        b.push(t);
    }
    b.finish()
}

/// Accumulates tuples into a record batch, keeping only some attributes.
///
/// Tuples are in canonical attribute order for the heading; `projection`
/// picks attributes by index into that order (all of them when `None`).
pub struct BatchBuilder {
    schema: SchemaRef,
    columns: Vec<(usize, ColumnBuilder)>,
    rows: usize,
}

enum ColumnBuilder {
    Integer(Int64Builder),
    Char(StringBuilder),
    Boolean(BooleanBuilder),
}

impl BatchBuilder {
    pub fn new(heading: &Heading, projection: Option<&[usize]>, capacity: usize) -> Self {
        let full = schema_for(heading);
        let indices: Vec<usize> = match projection {
            Some(p) => p.to_vec(),
            None => (0..heading.len()).collect(),
        };
        let types: Vec<ScalarType> = heading.iter().map(|(_, t)| t).collect();
        let columns = indices
            .iter()
            .map(|&i| {
                let col = match types[i] {
                    ScalarType::Integer => {
                        ColumnBuilder::Integer(Int64Builder::with_capacity(capacity))
                    }
                    ScalarType::Char => ColumnBuilder::Char(StringBuilder::new()),
                    ScalarType::Boolean => {
                        ColumnBuilder::Boolean(BooleanBuilder::with_capacity(capacity))
                    }
                };
                (i, col)
            })
            .collect();
        let schema = Arc::new(full.project(&indices).expect("indices are in the heading"));
        BatchBuilder {
            schema,
            columns,
            rows: 0,
        }
    }

    pub fn schema(&self) -> SchemaRef {
        self.schema.clone()
    }

    pub fn len(&self) -> usize {
        self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    pub fn push(&mut self, tuple: &Tuple) {
        for (i, col) in &mut self.columns {
            match (col, &tuple.0[*i]) {
                (ColumnBuilder::Integer(b), Value::Integer(v)) => b.append_value(*v),
                (ColumnBuilder::Char(b), Value::Char(v)) => b.append_value(v),
                (ColumnBuilder::Boolean(b), Value::Boolean(v)) => b.append_value(*v),
                _ => unreachable!("tuple matches its heading"),
            }
        }
        self.rows += 1;
    }

    /// The batch of everything pushed so far. The builder is left empty,
    /// ready for the next batch.
    pub fn finish(&mut self) -> Result<RecordBatch, ExecError> {
        let columns: Vec<ArrayRef> = self
            .columns
            .iter_mut()
            .map(|(_, col)| -> ArrayRef {
                match col {
                    ColumnBuilder::Integer(b) => Arc::new(b.finish()),
                    ColumnBuilder::Char(b) => Arc::new(b.finish()),
                    ColumnBuilder::Boolean(b) => Arc::new(b.finish()),
                }
            })
            .collect();
        // A batch with no columns (e.g. for `COUNT()`) still has a row count.
        let opts = RecordBatchOptions::new().with_row_count(Some(self.rows));
        self.rows = 0;
        Ok(RecordBatch::try_new_with_options(
            self.schema.clone(),
            columns,
            &opts,
        )?)
    }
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
        let opts = RecordBatchOptions::new().with_row_count(Some(batch.num_rows()));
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
