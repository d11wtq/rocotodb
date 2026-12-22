//! The engine side of type constraints: a function that passes a value of
//! a user-defined type through only where its constraint holds.
//!
//! ```text
//!   TYPE NAT POSSREP { N INTEGER CONSTRAINT N >= 0 };
//!
//!   NAT(x)  ──inline──▶  Checked { value: {N: x}, condition: x >= 0 }
//!           ──lower───▶  tbd_check_NAT(x >= 0, named_struct('N', x))
//! ```
//!
//! The condition is evaluated for every row, and the first row where it is
//! false fails the whole statement with [`TypeConstraintViolation`], which
//! the session turns into a user-facing error.
//!
//! [`after`] does the same job for arguments that an inlined operator's
//! body never uses: the engine evaluates them, and so finds any errors in
//! them, but discards their values.
//!
//! PoC shortcut: the value is built even for rows that fail, and its
//! arguments are computed again for the condition unless the engine notices
//! the common subexpression (as with user-defined operators).

use datafusion::arrow::array::{Array, AsArray};
use datafusion::arrow::datatypes::{DataType, FieldRef};
use datafusion::common::{Result, ScalarValue, exec_err};
use datafusion::error::DataFusionError;
use datafusion::logical_expr::{
    ColumnarValue, Expr, ReturnFieldArgs, ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature,
    Volatility,
};

/// A value of a user-defined type failed its type's constraint.
#[derive(Debug, thiserror::Error)]
#[error("a value of type {0} would violate the type's constraint")]
pub struct TypeConstraintViolation(pub String);

/// `value` (a possrep struct) where `condition` holds; an error otherwise.
pub fn checked(type_name: &str, condition: Expr, value: Expr) -> Expr {
    ScalarUDF::new_from_impl(Check {
        name: format!("tbd_check_{type_name}"),
        type_name: type_name.to_string(),
        signature: Signature::any(2, Volatility::Immutable),
    })
    .call(vec![condition, value])
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct Check {
    name: String,
    type_name: String,
    signature: Signature,
}

impl ScalarUDFImpl for Check {
    fn name(&self) -> &str {
        &self.name
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, args: &[DataType]) -> Result<DataType> {
        Ok(args[1].clone())
    }

    /// The value's field as it is: non-nullable, like every tbd value.
    fn return_field_from_args(&self, args: ReturnFieldArgs) -> Result<FieldRef> {
        Ok(args.arg_fields[1].clone())
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let holds = match &args.args[0] {
            ColumnarValue::Scalar(ScalarValue::Boolean(Some(b))) => *b,
            ColumnarValue::Array(a) => {
                let a = a.as_boolean();
                a.null_count() == 0 && a.true_count() == a.len()
            }
            other => return exec_err!("{} got a condition of {other:?}", self.name),
        };
        if !holds {
            let e = TypeConstraintViolation(self.type_name.clone());
            return Err(DataFusionError::External(Box::new(e)));
        }
        Ok(args.args[1].clone())
    }
}

/// `value`, once `first` have been evaluated: the engine evaluates every
/// argument of a function, so their errors surface even though their values
/// are discarded.
pub fn after(first: Vec<Expr>, value: Expr) -> Expr {
    let mut args = vec![value];
    args.extend(first);
    ScalarUDF::new_from_impl(After {
        signature: Signature::variadic_any(Volatility::Immutable),
    })
    .call(args)
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct After {
    signature: Signature,
}

impl ScalarUDFImpl for After {
    fn name(&self) -> &str {
        "tbd_after"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, args: &[DataType]) -> Result<DataType> {
        Ok(args[0].clone())
    }

    fn return_field_from_args(&self, args: ReturnFieldArgs) -> Result<FieldRef> {
        Ok(args.arg_fields[0].clone())
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        Ok(args.args[0].clone())
    }
}
