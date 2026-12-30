// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Float encodings: IEEE 754 bits, transformed to sort as numbers.
//!
//! An IEEE float is a sign bit, then an exponent, then a fraction. For
//! two positive floats, comparing those bits as an unsigned integer
//! already gives the numeric order, because a larger exponent is a larger
//! number. Negatives are the problem: their sign bit makes them sort
//! after the positives, and among themselves a larger magnitude must sort
//! *lower*. So:
//!
//! ```text
//!   positive (sign bit 0):   set the sign bit       ─▶ above every negative
//!   negative (sign bit 1):   flip every bit         ─▶ larger magnitude, lower
//!
//!   -inf   <  -1.0   <  -0.5   <  0.0    <  0.5    <  1.0    <  +inf     as numbers
//!   000f…  <  400f…  <  401f…  <  8000…  <  bfe0…  <  bff0…  <  fff0…    as f64 bytes
//! ```
//!
//! NaN and `-0.0` are never values (§4), so the bit patterns they would
//! encode to never occur in a valid key. Decoding refuses them, which
//! keeps every value's encoding unique.

use rocoto_ir::types::FloatType;
use rocoto_ir::values::FloatValue;

use super::{DecodeError, take_bytes};

/// Appends a float's transformed bits: 4 bytes for an `f32`, 8 for an
/// `f64`.
pub fn put(v: FloatValue, out: &mut Vec<u8>) {
    match v.as_f32() {
        Some(x) => {
            let bits = x.to_bits();
            let key = if bits >> 31 == 1 {
                !bits
            } else {
                bits | 1 << 31
            };
            out.extend_from_slice(&key.to_be_bytes());
        }
        None => {
            let bits = v.as_f64().to_bits();
            let key = if bits >> 63 == 1 {
                !bits
            } else {
                bits | 1 << 63
            };
            out.extend_from_slice(&key.to_be_bytes());
        }
    }
}

/// Reads a float of type `ty`, or `None` if the bytes are those of NaN or
/// `-0.0`, which no value encodes to.
pub fn take(ty: FloatType, input: &mut &[u8]) -> Result<Option<FloatValue>, DecodeError> {
    Ok(match ty {
        FloatType::F32 => {
            let key = u32::from_be_bytes(take_bytes(input)?);
            let bits = if key >> 31 == 1 {
                key & !(1 << 31)
            } else {
                !key
            };
            let x = f32::from_bits(bits);
            (!is_negative_zero(x.into()))
                .then(|| FloatValue::f32(x).ok())
                .flatten()
        }
        FloatType::F64 => {
            let key = u64::from_be_bytes(take_bytes(input)?);
            let bits = if key >> 63 == 1 {
                key & !(1 << 63)
            } else {
                !key
            };
            let x = f64::from_bits(bits);
            (!is_negative_zero(x))
                .then(|| FloatValue::f64(x).ok())
                .flatten()
        }
    })
}

fn is_negative_zero(x: f64) -> bool {
    x == 0.0 && x.is_sign_negative()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(x: f64) -> Vec<u8> {
        let mut out = Vec::new();
        put(FloatValue::f64(x).unwrap(), &mut out);
        out
    }

    #[test]
    fn zero_is_the_sign_bit_alone() {
        assert_eq!(enc(0.0), [0x80, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(enc(-0.0), enc(0.0));
    }

    #[test]
    fn nan_and_negative_zero_are_refused() {
        for x in [f64::NAN, -0.0] {
            let bits = x.to_bits();
            let key = if bits >> 63 == 1 {
                !bits
            } else {
                bits | 1 << 63
            };
            let bytes = key.to_be_bytes();
            assert_eq!(take(FloatType::F64, &mut &bytes[..]), Ok(None), "{x}");
        }
        let nan32 = (f32::NAN.to_bits() | 1 << 31).to_be_bytes();
        assert_eq!(take(FloatType::F32, &mut &nan32[..]), Ok(None));
    }
}
