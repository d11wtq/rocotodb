// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Order-preserving, prefix-free key encodings.
//!
//! fjall keeps keys sorted by their bytes, compared like strings: the
//! first byte that differs decides, and a key that runs out first is the
//! smaller. A relvar's tuples are stored under their key attributes, so
//! for a scan in key order to be a scan in *value* order, encoding must
//! keep the order:
//!
//! ```text
//!   a < b   exactly when   encode(a) < encode(b), as bytes
//! ```
//!
//! Plain little-endian integers break that at once: 256 is `00 01` and
//! 1 is `01 00`, so 1 would sort after 256. Each type here is encoded so
//! that it does not.
//!
//! A key may be several attributes, and their encodings are simply
//! written one after another, in the heading's order. That keeps the
//! order only if no encoding is a *prefix* of another of its type.
//! Otherwise a short first attribute could run into the second:
//!
//! ```text
//!   without an end marker:   ("ab", "c") ─▶ "abc"     the same bytes,
//!                            ("a", "bc") ─▶ "abc"     two different keys
//!   with one:                ("ab", "c") ─▶ "ab␀␀c␀␀"
//!                            ("a", "bc") ─▶ "a␀␀bc␀␀"  "a␀␀" < "ab"
//! ```
//!
//! So every encoding is either a fixed width for its type, or ends with a
//! marker no value's bytes can contain. Then the first attribute decides
//! the order of two keys, and the second decides only between keys whose
//! first attributes are equal, which is exactly how tuples order
//! ([`rocoto_ir::values::Tuple`]).
//!
//! | Type | Bytes |
//! |---|---|
//! | `bool` | `00` or `01` |
//! | integers | big-endian, with a signed type's sign bit flipped ([`fixed`]) |
//! | `f32`, `f64` | the IEEE bits, transformed ([`float`]) |
//! | `decimal<p, s>` | the unscaled integer as a signed one of 8, 16 or 32 bytes, by `p` ([`fixed`]) |
//! | `str`, `bytes` | each `00` escaped as `00 FF`, then `00 00` ([`text`]) |
//! | `date` | its day count, as an `i32` |
//! | `time`, `timestamp`, `duration` | their unit count, as an `i64` |
//! | `uuid` | its 16 bytes |
//! | a tuple | its attributes' encodings, in its heading's order |
//!
//! A relation-valued attribute cannot be part of a key: it has no key
//! encoding, and encoding one is an error. Attributes outside the key are
//! stored with [`stored`], which extends these encodings to relations.
//!
//! **Decoding reads from disk,** so it trusts nothing. Bytes that no value
//! encodes to, such as a `bool` of `02`, a bad escape, or the encoding of
//! `-0.0`, are a [`DecodeError`], never a panic. Every value has exactly
//! one encoding, so a decoded value always encodes back to the same bytes.
//!
//! These encodings are stored, so they can never change. A new one would
//! need a new format version (ARCHITECTURE.md).

use rocoto_ir::types::{Heading, ScalarType, Type};
use rocoto_ir::values::{ScalarValue, Tuple, Uuid, Value};

pub mod error;
pub mod fixed;
pub mod float;
pub mod stored;
pub mod text;

pub use error::{DecodeError, EncodeError};
pub use stored::{decode_stored, decode_stored_tuple, encode_stored};

/// Appends the key encoding of `value` to `out`.
///
/// ```
/// use rocoto_ir::values::{IntValue, Value};
/// use rocoto_storage::encoding::encode;
///
/// let (mut one, mut big) = (Vec::new(), Vec::new());
/// encode(&Value::from(IntValue::I32(1)), &mut one).unwrap();
/// encode(&Value::from(IntValue::I32(256)), &mut big).unwrap();
/// assert_eq!(one, [0x80, 0, 0, 1]);
/// assert!(one < big);
/// ```
pub fn encode(value: &Value, out: &mut Vec<u8>) -> Result<(), EncodeError> {
    match value {
        Value::Scalar(v) => {
            encode_scalar(v, out);
            Ok(())
        }
        Value::Tuple(t) => t.row().iter().try_for_each(|v| encode(v, out)),
        Value::Relation(_) => Err(EncodeError::NotKeyable { ty: value.ty() }),
    }
}

pub(crate) fn encode_scalar(value: &ScalarValue, out: &mut Vec<u8>) {
    match value {
        ScalarValue::Bool(b) => out.push(u8::from(*b)),
        ScalarValue::Int(v) => fixed::put_int(*v, out),
        ScalarValue::Float(v) => float::put(*v, out),
        ScalarValue::Decimal(v) => fixed::put_decimal(*v, out),
        ScalarValue::Str(s) => text::put(s.as_bytes(), out),
        ScalarValue::Bytes(b) => text::put(b, out),
        ScalarValue::Date(v) => fixed::put_signed(&v.days().to_be_bytes(), out),
        ScalarValue::Time(v) => fixed::put_signed(&v.units().to_be_bytes(), out),
        ScalarValue::Timestamp(v) => fixed::put_signed(&v.units().to_be_bytes(), out),
        ScalarValue::Duration(v) => fixed::put_signed(&v.units().to_be_bytes(), out),
        ScalarValue::Uuid(v) => out.extend_from_slice(v.as_bytes()),
    }
}

/// Reads one value of type `ty` from the front of `input`, and moves
/// `input` past it. Use [`decode_all`] when the value should be all of it.
pub fn decode(ty: &Type, input: &mut &[u8]) -> Result<Value, DecodeError> {
    match ty {
        Type::Scalar(t) => decode_scalar(*t, input).map(Value::Scalar),
        Type::Tuple(heading) => decode_tuple(heading, input).map(Value::Tuple),
        Type::Relation(_) => Err(DecodeError::NotKeyable { ty: ty.clone() }),
        Type::Array(_) | Type::Option(_) | Type::Named(_) => {
            Err(DecodeError::NotYet { ty: ty.clone() })
        }
    }
}

/// Reads a tuple of `heading` from the front of `input`, and moves `input`
/// past it.
pub fn decode_tuple(heading: &Heading, input: &mut &[u8]) -> Result<Tuple, DecodeError> {
    let values = heading
        .iter()
        .map(|a| decode(&a.ty, input))
        .collect::<Result<Vec<_>, _>>()?;
    // Each value decoded as its attribute's type, so only a tuple too
    // large to hold can fail here.
    Tuple::new(heading.clone(), values).map_err(|_| invalid(&Type::Tuple(heading.clone())))
}

/// Reads one value of type `ty` that is all of `input`.
///
/// ```
/// use rocoto_ir::types::{IntType, Type};
/// use rocoto_ir::values::{IntValue, Value};
/// use rocoto_storage::encoding::{decode_all, DecodeError};
///
/// let i32_ty = Type::from(IntType::I32);
/// let v = decode_all(&i32_ty, &[0x80, 0, 0, 1]).unwrap();
/// assert_eq!(v, Value::from(IntValue::I32(1)));
/// assert_eq!(decode_all(&i32_ty, &[0x80, 0, 1]), Err(DecodeError::UnexpectedEnd));
/// ```
pub fn decode_all(ty: &Type, mut input: &[u8]) -> Result<Value, DecodeError> {
    let value = decode(ty, &mut input)?;
    if !input.is_empty() {
        return Err(DecodeError::TrailingBytes { count: input.len() });
    }
    Ok(value)
}

pub(crate) fn decode_scalar(ty: ScalarType, input: &mut &[u8]) -> Result<ScalarValue, DecodeError> {
    let bad = || invalid(&Type::Scalar(ty));
    Ok(match ty {
        ScalarType::Bool => match take_bytes::<1>(input)? {
            [0] => false.into(),
            [1] => true.into(),
            _ => return Err(bad()),
        },
        ScalarType::Int(t) => fixed::take_int(t, input)?.into(),
        ScalarType::Float(t) => float::take(t, input)?.ok_or_else(bad)?.into(),
        ScalarType::Decimal(t) => fixed::take_decimal(t, input)?.ok_or_else(bad)?.into(),
        ScalarType::Str => {
            let bytes = text::take(input)?;
            let s = String::from_utf8(bytes).map_err(|_| DecodeError::InvalidUtf8)?;
            ScalarValue::Str(s.into())
        }
        ScalarType::Bytes => ScalarValue::Bytes(text::take(input)?.into()),
        ScalarType::Date => {
            let days = i32::from_be_bytes(fixed::take_signed(input)?);
            rocoto_ir::values::DateValue::from_days(days).into()
        }
        ScalarType::Time(p) => {
            let units = i64::from_be_bytes(fixed::take_signed(input)?);
            rocoto_ir::values::TimeValue::new(p, units)
                .ok_or_else(bad)?
                .into()
        }
        ScalarType::Timestamp(p) => {
            let units = i64::from_be_bytes(fixed::take_signed(input)?);
            rocoto_ir::values::TimestampValue::new(p, units).into()
        }
        ScalarType::Duration(p) => {
            let units = i64::from_be_bytes(fixed::take_signed(input)?);
            rocoto_ir::values::DurationValue::new(p, units).into()
        }
        ScalarType::Uuid => Uuid::from_bytes(take_bytes::<16>(input)?).into(),
    })
}

/// The first `N` bytes of `input`, moving `input` past them.
pub(crate) fn take_bytes<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], DecodeError> {
    let (head, rest) = input
        .split_first_chunk::<N>()
        .ok_or(DecodeError::UnexpectedEnd)?;
    *input = rest;
    Ok(*head)
}

pub(crate) fn invalid(ty: &Type) -> DecodeError {
    DecodeError::Invalid { ty: ty.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::stored::decode_stored;
    use rocoto_ir::types::{Element, Heading, IntType};
    use rocoto_ir::values::{IntValue, Relation};

    #[test]
    fn arrays_options_and_declared_types_have_none_yet() {
        let i = Element::new(IntType::I32.into()).unwrap();
        for ty in [
            Type::Array(i.clone()),
            Type::Option(i),
            Type::Named("qty".into()),
        ] {
            assert_eq!(
                decode_all(&ty, &[]),
                Err(DecodeError::NotYet { ty: ty.clone() })
            );
            let mut input = &[][..];
            assert_eq!(
                decode_stored(&ty, &mut input),
                Err(DecodeError::NotYet { ty })
            );
        }
    }

    #[test]
    fn relations_have_no_key_encoding() {
        let dum = Relation::dum();
        let ty = Type::Relation(Heading::empty());
        let err = encode(&dum.into(), &mut Vec::new()).unwrap_err();
        assert_eq!(err, EncodeError::NotKeyable { ty: ty.clone() });
        assert_eq!(decode_all(&ty, &[]), Err(DecodeError::NotKeyable { ty }));
    }

    #[test]
    fn decode_all_refuses_bytes_left_over() {
        let ty = Type::from(IntType::U8);
        assert_eq!(decode_all(&ty, &[7]), Ok(IntValue::U8(7).into()));
        assert_eq!(
            decode_all(&ty, &[7, 8, 9]),
            Err(DecodeError::TrailingBytes { count: 2 })
        );
    }

    #[test]
    fn a_bool_is_one_byte_and_only_two_values() {
        let ty = Type::from(ScalarType::Bool);
        assert_eq!(decode_all(&ty, &[1]), Ok(true.into()));
        assert_eq!(decode_all(&ty, &[2]), Err(invalid(&ty)));
    }
}
