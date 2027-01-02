// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Stored encodings: the attributes outside a relvar's key.
//!
//! Only key attributes are ever compared as bytes, so the rest need only
//! decode back to what was written. They use the key encodings where
//! there is one, so a scalar is written the same way in a key and out of
//! it. What keys can't hold is a relation-valued attribute, and here one
//! is written as its count of tuples, then each tuple's values:
//!
//! ```text
//!   relation { pno: str, qty: i32 } [ {P1, 300}, {P2, 200} ]
//!
//!   00 00 00 00 00 00 00 02     count, a u64, big-endian
//!   P1 00 00 │ 80 00 01 2C      the first tuple, as in a key
//!   P2 00 00 │ 80 00 00 C8      the second
//! ```
//!
//! The tuples are written in the relation's canonical order, and decoding
//! insists on it: each tuple must be strictly greater than the one
//! before. That keeps one encoding per value, as for keys. It also means
//! a corrupt count can't make decoding loop: a heading with no attributes
//! has one tuple of no bytes, which can appear only once, and every other
//! tuple uses up at least one byte, so decoding runs out of input first.

use rocoto_ir::types::{Heading, Type};
use rocoto_ir::values::{Relation, Tuple, Value};

use super::{DecodeError, decode_scalar, encode_scalar, invalid, take_bytes};

/// Appends the stored encoding of `value`. Every value has one.
///
/// ```
/// use rocoto_ir::values::{Relation, Value};
/// use rocoto_storage::encoding::encode_stored;
///
/// let mut out = Vec::new();
/// encode_stored(&Value::from(Relation::dee()), &mut out);
/// assert_eq!(out, [0, 0, 0, 0, 0, 0, 0, 1]);   // one tuple, of no attributes
/// ```
pub fn encode_stored(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Scalar(v) => encode_scalar(v, out),
        Value::Tuple(t) => t.row().iter().for_each(|v| encode_stored(v, out)),
        Value::Relation(r) => {
            out.extend_from_slice(&(r.len() as u64).to_be_bytes());
            for t in r.iter() {
                t.row().iter().for_each(|v| encode_stored(v, out));
            }
        }
    }
}

/// Reads one stored value of type `ty` from the front of `input`, and
/// moves `input` past it.
pub fn decode_stored(ty: &Type, input: &mut &[u8]) -> Result<Value, DecodeError> {
    match ty {
        Type::Scalar(t) => decode_scalar(*t, input).map(Value::Scalar),
        Type::Tuple(heading) => decode_stored_tuple(heading, input).map(Value::Tuple),
        Type::Relation(heading) => {
            let count = u64::from_be_bytes(take_bytes(input)?);
            let mut relation = Relation::empty(heading.clone());
            let mut last: Option<Tuple> = None;
            for _ in 0..count {
                let t = decode_stored_tuple(heading, input)?;
                if last.as_ref().is_some_and(|prev| *prev >= t) {
                    return Err(invalid(ty));
                }
                // Too large to hold in memory is a value no write made.
                relation.insert(t.clone()).map_err(|_| invalid(ty))?;
                last = Some(t);
            }
            Ok(Value::Relation(relation))
        }
        Type::Array(_) | Type::Option(_) | Type::Named(_) => {
            Err(DecodeError::NotYet { ty: ty.clone() })
        }
    }
}

/// Reads a stored tuple of `heading` from the front of `input`, and moves
/// `input` past it.
pub fn decode_stored_tuple(heading: &Heading, input: &mut &[u8]) -> Result<Tuple, DecodeError> {
    let values = heading
        .iter()
        .map(|a| decode_stored(&a.ty, input))
        .collect::<Result<Vec<_>, _>>()?;
    // Each value decoded as its attribute's type, so only a tuple too
    // large to hold can fail here.
    Tuple::new(heading.clone(), values).map_err(|_| invalid(&Type::Tuple(heading.clone())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rocoto_ir::types::{Heading, IntType};
    use rocoto_ir::values::IntValue;

    fn n_relation(ns: &[i64]) -> Relation {
        let t = |n| Tuple::from_pairs([("n".into(), Value::from(IntValue::I64(n)))]).unwrap();
        Relation::new(t(0).heading().clone(), ns.iter().map(|&n| t(n))).unwrap()
    }

    fn rel_type() -> Type {
        Type::Relation(Heading::new([("n".into(), IntType::I64.into())]).unwrap())
    }

    #[test]
    fn a_relation_is_its_count_then_its_tuples_in_order() {
        let mut out = Vec::new();
        encode_stored(&n_relation(&[2, 1]).into(), &mut out);
        assert_eq!(out.len(), 8 + 2 * 8);
        assert_eq!(out[..8], [0, 0, 0, 0, 0, 0, 0, 2]);
        assert_eq!(
            decode_stored(&rel_type(), &mut &out[..]),
            Ok(n_relation(&[1, 2]).into())
        );
    }

    #[test]
    fn tuples_out_of_order_or_repeated_are_refused() {
        for ns in [[2, 1], [1, 1]] {
            let mut out = 2u64.to_be_bytes().to_vec();
            for n in ns {
                encode_stored(&IntValue::I64(n).into(), &mut out);
            }
            let err = decode_stored(&rel_type(), &mut &out[..]).unwrap_err();
            assert_eq!(err, invalid(&rel_type()), "{ns:?}");
        }
    }

    #[test]
    fn a_huge_count_of_empty_tuples_stops_at_the_second() {
        let ty = Type::Relation(Heading::empty());
        let bytes = u64::MAX.to_be_bytes();
        assert_eq!(decode_stored(&ty, &mut &bytes[..]), Err(invalid(&ty)));
    }
}
