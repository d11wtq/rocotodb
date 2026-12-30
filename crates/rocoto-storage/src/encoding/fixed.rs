// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Fixed-width encodings: integers, decimals, dates and times.
//!
//! An unsigned integer written big-endian, most significant byte first,
//! already sorts as bytes the way it sorts as a number. A signed one, in
//! two's complement, nearly does: within the negatives and within the
//! non-negatives the order is right, but every negative has its top bit
//! set, so all of them sort *after* every positive. Flipping that one bit
//! moves the negatives below:
//!
//! ```text
//!   i8     two's complement    sign bit flipped
//!   -128   1000 0000           0000 0000         smallest
//!     -1   1111 1111           0111 1111
//!      0   0000 0000           1000 0000
//!    127   0111 1111           1111 1111         largest
//! ```
//!
//! Dates, times, timestamps and durations are signed counts (days, or
//! their precision's units), so they are encoded as signed integers too.
//! A width is fixed by the type, which makes every encoding here
//! prefix-free without a terminator.
//!
//! A decimal is its unscaled integer ([`rocoto_ir::values::DecimalValue`]),
//! written as a signed integer just wide enough for its precision:
//!
//! ```text
//!   p <= 18     8 bytes      10^18 < 2^63
//!   p <= 38    16 bytes      10^38 < 2^127
//!   p <= 76    32 bytes      10^76 < 2^255
//! ```
//!
//! Every value of one decimal type then has the same width, and a key on
//! `decimal<12, 2>` costs 8 bytes, not 32.

use rocoto_ir::types::{DecimalType, IntType};
use rocoto_ir::values::{DecimalValue, I256, IntValue};

use super::{DecodeError, take_bytes};

/// Appends the big-endian bytes of a signed integer, with its sign bit
/// flipped.
pub fn put_signed(be: &[u8], out: &mut Vec<u8>) {
    if let Some((first, rest)) = be.split_first() {
        out.push(first ^ 0x80);
        out.extend_from_slice(rest);
    }
}

/// Reads the bytes [`put_signed`] wrote, as big-endian two's complement.
pub fn take_signed<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], DecodeError> {
    let mut be = take_bytes::<N>(input)?;
    if let Some(first) = be.first_mut() {
        *first ^= 0x80;
    }
    Ok(be)
}

/// Appends an integer of any type: big-endian, sign bit flipped if
/// signed.
pub fn put_int(v: IntValue, out: &mut Vec<u8>) {
    match v {
        IntValue::I8(n) => put_signed(&n.to_be_bytes(), out),
        IntValue::I16(n) => put_signed(&n.to_be_bytes(), out),
        IntValue::I32(n) => put_signed(&n.to_be_bytes(), out),
        IntValue::I64(n) => put_signed(&n.to_be_bytes(), out),
        IntValue::U8(n) => out.extend_from_slice(&n.to_be_bytes()),
        IntValue::U16(n) => out.extend_from_slice(&n.to_be_bytes()),
        IntValue::U32(n) => out.extend_from_slice(&n.to_be_bytes()),
        IntValue::U64(n) => out.extend_from_slice(&n.to_be_bytes()),
    }
}

/// Reads an integer of type `ty`. Every bit pattern of the right width is
/// some integer, so only running out of input fails.
pub fn take_int(ty: IntType, input: &mut &[u8]) -> Result<IntValue, DecodeError> {
    Ok(match ty {
        IntType::I8 => IntValue::I8(i8::from_be_bytes(take_signed(input)?)),
        IntType::I16 => IntValue::I16(i16::from_be_bytes(take_signed(input)?)),
        IntType::I32 => IntValue::I32(i32::from_be_bytes(take_signed(input)?)),
        IntType::I64 => IntValue::I64(i64::from_be_bytes(take_signed(input)?)),
        IntType::U8 => IntValue::U8(u8::from_be_bytes(take_bytes(input)?)),
        IntType::U16 => IntValue::U16(u16::from_be_bytes(take_bytes(input)?)),
        IntType::U32 => IntValue::U32(u32::from_be_bytes(take_bytes(input)?)),
        IntType::U64 => IntValue::U64(u64::from_be_bytes(take_bytes(input)?)),
    })
}

/// How many bytes a decimal of type `ty` takes: 8, 16 or 32.
pub fn decimal_width(ty: DecimalType) -> usize {
    match ty.precision() {
        0..=18 => 8,
        19..=38 => 16,
        _ => 32,
    }
}

/// Appends a decimal's unscaled integer, as a signed integer of
/// [`decimal_width`] bytes.
pub fn put_decimal(v: DecimalValue, out: &mut Vec<u8>) {
    let be = v.unscaled().to_be_bytes();
    // The value has at most `p` digits, so it fits in the low `width`
    // bytes, and the bytes dropped are all copies of its sign.
    let width = decimal_width(v.ty());
    put_signed(&be[be.len() - width..], out);
}

/// Reads a decimal of type `ty`, or `None` if the integer has more digits
/// than the type allows, which no encoding of a value of it does.
pub fn take_decimal(
    ty: DecimalType,
    input: &mut &[u8],
) -> Result<Option<DecimalValue>, DecodeError> {
    let width = decimal_width(ty);
    let bytes = input.get(..width).ok_or(DecodeError::UnexpectedEnd)?;
    *input = &input[width..];
    // Undo the flip, then extend the sign to all 32 bytes.
    let negative = bytes[0] & 0x80 == 0;
    let mut be = [if negative { 0xff } else { 0 }; 32];
    be[32 - width..].copy_from_slice(bytes);
    be[32 - width] ^= 0x80;
    Ok(DecimalValue::new(ty, I256::from_be_bytes(be)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_integers_sort_with_the_negatives_first() {
        let enc = |n: i8| {
            let mut out = Vec::new();
            put_int(IntValue::I8(n), &mut out);
            out
        };
        assert_eq!(enc(-128), [0x00]);
        assert_eq!(enc(-1), [0x7f]);
        assert_eq!(enc(0), [0x80]);
        assert_eq!(enc(127), [0xff]);
    }

    #[test]
    fn nothing_to_flip_writes_nothing() {
        let mut out = Vec::new();
        put_signed(&[], &mut out);
        assert!(out.is_empty());
        assert_eq!(take_signed::<0>(&mut &[1u8][..]), Ok([]));
    }

    #[test]
    fn decimal_width_follows_the_precision() {
        let w = |p| decimal_width(DecimalType::new(p, 0).unwrap());
        assert_eq!(
            [w(1), w(18), w(19), w(38), w(39), w(76)],
            [8, 8, 16, 16, 32, 32]
        );
    }

    #[test]
    fn a_decimal_with_too_many_digits_is_refused() {
        // 10^5 as an 8-byte decimal<5, 0>: one digit too many.
        let ty = DecimalType::new(5, 0).unwrap();
        let mut bytes = 100_000_i64.to_be_bytes();
        bytes[0] ^= 0x80;
        assert_eq!(take_decimal(ty, &mut &bytes[..]), Ok(None));
        assert_eq!(
            take_decimal(ty, &mut &bytes[..7]),
            Err(DecodeError::UnexpectedEnd)
        );
    }
}
