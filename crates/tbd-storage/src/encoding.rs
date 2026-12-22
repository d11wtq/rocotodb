//! Order-preserving, prefix-free binary encoding of values.
//!
//! Keys must sort in fjall (bytewise) the same way their values sort, and no
//! encoded key tuple may be a prefix of another, so that the 8-byte version
//! suffix we append can always be split off unambiguously.
//!
//! - INTEGER: 8 bytes big-endian with the sign bit flipped.
//! - CHAR: UTF-8 bytes with `00` escaped as `00 FF`, terminated by `00 00`.
//! - BOOLEAN: one byte, `00` or `01`.
//! - A user-defined type: its components in declaration order, each
//!   encoded by its own type. A concatenation of prefix-free encodings of
//!   a fixed sequence of types is prefix-free too.
//!
//! Tuple *values* (the non-key payload) use the same encoding; it is not
//! the most compact choice, but one codec is simpler while we iterate.

use tbd_core::{ScalarType, Tuple, Value};

use crate::StorageError;

pub fn encode_value(v: &Value, out: &mut Vec<u8>) {
    match v {
        Value::Integer(i) => out.extend_from_slice(&((*i as u64) ^ (1 << 63)).to_be_bytes()),
        Value::Char(s) => {
            for &b in s.as_bytes() {
                out.push(b);
                if b == 0 {
                    out.push(0xFF);
                }
            }
            out.extend_from_slice(&[0, 0]);
        }
        Value::Boolean(b) => out.push(*b as u8),
        Value::Possrep(vs) => encode_values(vs, out),
    }
}

pub fn encode_values<'a>(vals: impl IntoIterator<Item = &'a Value>, out: &mut Vec<u8>) {
    for v in vals {
        encode_value(v, out);
    }
}

/// Decodes one value of type `ty` from the front of `buf`, advancing it.
pub fn decode_value(ty: &ScalarType, buf: &mut &[u8]) -> Result<Value, StorageError> {
    let corrupt = || StorageError::Corrupt(format!("truncated {ty} value"));
    match ty {
        ScalarType::Integer => {
            let (head, rest) = buf.split_first_chunk::<8>().ok_or_else(corrupt)?;
            *buf = rest;
            Ok(Value::Integer(
                (u64::from_be_bytes(*head) ^ (1 << 63)) as i64,
            ))
        }
        ScalarType::Boolean => {
            let (&b, rest) = buf.split_first().ok_or_else(corrupt)?;
            *buf = rest;
            Ok(Value::Boolean(b != 0))
        }
        ScalarType::Char => {
            let mut bytes = Vec::new();
            let mut i = 0;
            loop {
                match (buf.get(i), buf.get(i + 1)) {
                    (Some(0), Some(0)) => break,
                    (Some(0), Some(0xFF)) => {
                        bytes.push(0);
                        i += 2;
                    }
                    (Some(&b), _) if b != 0 => {
                        bytes.push(b);
                        i += 1;
                    }
                    _ => return Err(corrupt()),
                }
            }
            *buf = &buf[i + 2..];
            String::from_utf8(bytes)
                .map(Value::Char)
                .map_err(|_| StorageError::Corrupt("invalid UTF-8 in CHAR".into()))
        }
        ScalarType::User(t) => t
            .components
            .iter()
            .map(|(_, ty)| decode_value(ty, buf))
            .collect::<Result<_, _>>()
            .map(Value::Possrep),
    }
}

pub fn decode_tuple(types: &[ScalarType], mut buf: &[u8]) -> Result<Tuple, StorageError> {
    let vals = types
        .iter()
        .map(|t| decode_value(t, &mut buf))
        .collect::<Result<_, _>>()?;
    Ok(Tuple(vals))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(v: &Value) -> Vec<u8> {
        let mut out = Vec::new();
        encode_value(v, &mut out);
        out
    }

    #[test]
    fn integers_sort_like_values() {
        let vals = [i64::MIN, -5, -1, 0, 1, 42, i64::MAX];
        let encoded: Vec<_> = vals.iter().map(|&i| enc(&Value::Integer(i))).collect();
        assert!(encoded.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn strings_sort_and_are_prefix_free() {
        let vals = ["", "a", "a\0", "a\0b", "ab", "b"];
        let encoded: Vec<_> = vals
            .iter()
            .map(|s| enc(&Value::Char(s.to_string())))
            .collect();
        assert!(encoded.windows(2).all(|w| w[0] < w[1]), "{encoded:?}");
        for (i, a) in encoded.iter().enumerate() {
            for (j, b) in encoded.iter().enumerate() {
                assert!(i == j || !b.starts_with(a), "{a:?} prefixes {b:?}");
            }
        }
    }

    #[test]
    fn round_trip() {
        let t = Tuple(vec![
            Value::Integer(-7),
            Value::Char("x\0y".into()),
            Value::Boolean(true),
        ]);
        let mut buf = Vec::new();
        encode_values(&t.0, &mut buf);
        let types = [ScalarType::Integer, ScalarType::Char, ScalarType::Boolean];
        assert_eq!(decode_tuple(&types, &buf).unwrap(), t);
    }

    #[test]
    fn possreps_round_trip_and_sort_by_components() {
        let point = ScalarType::User(Box::new(tbd_core::types::UserType {
            name: "POINT".into(),
            components: vec![
                ("X".into(), ScalarType::Char),
                ("Y".into(), ScalarType::Integer),
            ],
        }));
        let p = |x: &str, y| Value::Possrep(vec![Value::Char(x.into()), Value::Integer(y)]);
        let vals = [p("", 5), p("a", -1), p("a", 0), p("ab", -9)];
        let encoded: Vec<_> = vals.iter().map(enc).collect();
        assert!(encoded.windows(2).all(|w| w[0] < w[1]), "{encoded:?}");
        for (v, e) in vals.iter().zip(&encoded) {
            let t = decode_tuple(std::slice::from_ref(&point), e).unwrap();
            assert_eq!(&t.0[0], v);
        }
    }
}
