//! Operators for two numbers of which at least one is a float.
//!
//! The main loop tries them after those for small integers. `None` means that the operands
//! are something else, or that the operator raises an error.

use crate::types::float;
use crate::value::Value;

/// Returns both numbers if one is a float and the other one a float or a small integer.
///
/// Every small integer is exact as a float, so comparing the results is exact too.
#[inline]
fn floats(left: Value, right: Value) -> Option<(f64, f64)> {
    match (left.as_float(), right.as_float()) {
        (Some(left), Some(right)) => Some((left, right)),
        (Some(left), None) => Some((left, small(right)?)),
        (None, Some(right)) => Some((small(left)?, right)),
        (None, None) => None,
    }
}

#[inline]
#[allow(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a small integer has 48 bits, and a float has room for 53"
)]
fn small(value: Value) -> Option<f64> {
    value.as_small_int().map(|number| number as f64)
}

#[inline]
pub fn add(left: Value, right: Value) -> Option<Value> {
    let (left, right) = floats(left, right)?;
    Some(Value::float(left + right))
}

#[inline]
pub fn sub(left: Value, right: Value) -> Option<Value> {
    let (left, right) = floats(left, right)?;
    Some(Value::float(left - right))
}

#[inline]
pub fn mul(left: Value, right: Value) -> Option<Value> {
    let (left, right) = floats(left, right)?;
    Some(Value::float(left * right))
}

/// Also divides two small integers. The quotient is rounded once, so it is exact.
#[inline]
pub fn true_div(left: Value, right: Value) -> Option<Value> {
    let (left, right) = match floats(left, right) {
        Some(numbers) => numbers,
        None => (small(left)?, small(right)?),
    };
    (right != 0.0).then(|| Value::float(left / right))
}

#[inline(never)]
pub fn floor_div(left: Value, right: Value) -> Option<Value> {
    let (left, right) = floats(left, right)?;
    (right != 0.0).then(|| Value::float(float::floor_quotient(left, right)))
}

#[inline(never)]
pub fn modulo(left: Value, right: Value) -> Option<Value> {
    let (left, right) = floats(left, right)?;
    (right != 0.0).then(|| Value::float(float::modulo(left, right)))
}

#[inline]
pub fn compare(left: Value, right: Value, test: fn(&f64, &f64) -> bool) -> Option<Value> {
    let (left, right) = floats(left, right)?;
    Some(Value::bool(test(&left, &right)))
}
