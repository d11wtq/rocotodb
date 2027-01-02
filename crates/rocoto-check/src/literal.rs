// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Number literals, given their types (§2, "Literals"; §3.1).
//!
//! A number has no type of its own. It takes the type expected where it
//! is written, if it can, and otherwise a default:
//!
//! ```text
//!   written    expected        gives
//!   300        u8              type.literal_range: 300 doesn't fit
//!   300        i32             i32
//!   300        decimal<5, 2>   300.00
//!   300        f64             300.0, as f64 holds it exactly
//!   300        (nothing)       i64
//!   12.50      decimal<6, 3>   12.500
//!   12.50      f32             12.5, rounded to the nearest f32
//!   12.50      (nothing)       decimal<4, 2>, the digits as written
//!   2.5e-3     (nothing)       f64
//! ```
//!
//! Where the type expected is one a literal can't take, as `str` for
//! `300`, it takes its default, and the caller reports the mismatch.
//! A `-` written before a literal is part of it, so `-128` fits an `i8`.

use rocoto_ir::types::{DecimalType, FloatType, IntType, ScalarType, Type};
use rocoto_ir::values::{DecimalValue, FloatValue, I256, IntValue, ScalarValue};
use rocoto_ir::{Span, expr::Expr};
use rocoto_syntax::ast::{Number, NumberKind};

use crate::error::{CheckError, CheckErrorKind};

/// The literal `n`, written at `span`, of the type `expected` if it can
/// take it, and of its default type if not.
pub(crate) fn number(n: &Number, expected: Option<&Type>, span: Span) -> Result<Expr, CheckError> {
    let scalar = match expected {
        Some(Type::Scalar(t)) => Some(*t),
        _ => None,
    };
    let out_of_range = |ty: String| CheckError {
        kind: CheckErrorKind::LiteralRange {
            literal: text(n),
            ty,
        },
        span,
    };
    let value: ScalarValue = match (n.kind, scalar) {
        (NumberKind::Int(_), Some(ScalarType::Int(t))) => int(n, t)
            .ok_or_else(|| out_of_range(format!("`{t}`")))?
            .into(),
        (NumberKind::Int(_), Some(ScalarType::Decimal(d))) => scaled(whole(n), 0, d)
            .ok_or_else(|| out_of_range(format!("`{d}`")))?
            .into(),
        (NumberKind::Int(_), Some(ScalarType::Float(f))) => {
            let exact = exact_float(n, f);
            exact.ok_or_else(|| out_of_range(format!("`{f}`")))?.into()
        }
        (NumberKind::Int(_), _) => int(n, IntType::I64)
            .ok_or_else(|| out_of_range("`i64`".into()))?
            .into(),
        (NumberKind::Decimal, Some(ScalarType::Decimal(d))) => {
            let (unscaled, scale) = decimal_digits(n);
            scaled(unscaled, scale, d)
                .ok_or_else(|| out_of_range(format!("`{d}`")))?
                .into()
        }
        (NumberKind::Decimal | NumberKind::Float, Some(ScalarType::Float(f))) => float(n, f)
            .ok_or_else(|| out_of_range(format!("`{f}`")))?
            .into(),
        (NumberKind::Decimal, _) => {
            let (unscaled, scale) = decimal_digits(n);
            let digits = digits(n).len() as u32;
            let ty = DecimalType::new(digits.max(1), scale).ok();
            let v = ty.and_then(|d| scaled(unscaled, scale, d));
            v.ok_or_else(|| out_of_range("any decimal type".into()))?
                .into()
        }
        (NumberKind::Float, _) => float(n, FloatType::F64)
            .ok_or_else(|| out_of_range("`f64`".into()))?
            .into(),
    };
    Ok(Expr::value(value.into(), span))
}

/// The literal as written, with its `-`, for messages.
fn text(n: &Number) -> String {
    match n.negative {
        true => format!("-{}", n.text),
        false => n.text.clone(),
    }
}

/// Its digits, without underscores, a radix prefix, a sign or a point.
fn digits(n: &Number) -> String {
    let body = match n.kind {
        NumberKind::Int(radix) if radix.base() != 10 => &n.text[2..],
        _ => &n.text[..],
    };
    body.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// The integer literal `n`'s value, if it fits an `I256`, which holds
/// more than any type a literal can take: 76 decimal digits.
fn whole(n: &Number) -> Option<I256> {
    let NumberKind::Int(radix) = n.kind else {
        return None;
    };
    let v = I256::from_str_radix(&digits(n), radix.base()).ok()?;
    match n.negative {
        true => v.checked_neg(),
        false => Some(v),
    }
}

/// The integer literal `n` as a `t`, if it fits.
fn int(n: &Number, t: IntType) -> Option<IntValue> {
    IntValue::new(t, i128::try_from(whole(n)?).ok()?)
}

/// The integer literal `n` as a float of type `f`, if that holds it
/// exactly. The float nearest it is exact when its digits, all of them,
/// as `{:.0}` prints them, are the literal's.
fn exact_float(n: &Number, f: FloatType) -> Option<FloatValue> {
    let NumberKind::Int(radix) = n.kind else {
        return None;
    };
    // The magnitude's decimal digits. Past an I256, only a decimal
    // literal has them at hand; no float holds such a number in another
    // radix that fits 76 digits of any type a literal can take anyway.
    let magnitude = match whole(n) {
        Some(v) => v.unsigned_abs().to_string(),
        None if radix.base() == 10 => {
            let d = digits(n);
            let d = d.trim_start_matches('0');
            if d.is_empty() { "0" } else { d }.to_owned()
        }
        None => return None,
    };
    let text = format!("{}{magnitude}", if n.negative { "-" } else { "" });
    match f {
        FloatType::F32 => {
            let x: f32 = text.parse().ok()?;
            (x.is_finite() && format!("{:.0}", x.abs()) == magnitude)
                .then(|| FloatValue::f32(x).ok())?
        }
        FloatType::F64 => {
            let x: f64 = text.parse().ok()?;
            (x.is_finite() && format!("{:.0}", x.abs()) == magnitude)
                .then(|| FloatValue::f64(x).ok())?
        }
    }
}

/// A point literal's digits as a whole number, with how many follow the
/// point: `12.50` is (1250, 2).
fn decimal_digits(n: &Number) -> (Option<I256>, u32) {
    let scale = n.text.split_once('.').map_or(0, |(_, frac)| {
        frac.chars().filter(char::is_ascii_digit).count()
    });
    let unscaled = I256::from_str_radix(&digits(n), 10).ok();
    let unscaled = unscaled.map(|v| if n.negative { -v } else { v });
    (unscaled, u32::try_from(scale).unwrap_or(u32::MAX))
}

/// `unscaled / 10^scale` as a value of `d`, if `d` has the digits for it:
/// at least `scale` after the point, and `p` in all.
fn scaled(unscaled: Option<I256>, scale: u32, d: DecimalType) -> Option<DecimalValue> {
    let up = d.scale().checked_sub(scale)?;
    let v = unscaled?.checked_mul(I256::new(10).checked_pow(up)?)?;
    DecimalValue::new(d, v)
}

/// The literal `n` rounded to the nearest float of type `f`, if it is
/// finite there.
fn float(n: &Number, f: FloatType) -> Option<FloatValue> {
    let body: String = n.text.chars().filter(|c| *c != '_').collect();
    let text = format!("{}{body}", if n.negative { "-" } else { "" });
    match f {
        FloatType::F32 => text
            .parse::<f32>()
            .ok()
            .filter(|x| x.is_finite())
            .and_then(|x| FloatValue::f32(x).ok()),
        FloatType::F64 => text
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .and_then(|x| FloatValue::f64(x).ok()),
    }
}
