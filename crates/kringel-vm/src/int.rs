//! Python integers, which have no size limit.
//!
//! A number that fits is stored as a small integer, and only larger ones become
//! objects on the heap. `bool` is a subclass of `int`, so everything here also
//! accepts `True` as 1 and `False` as 0.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "the i128 results of two i64 operands cannot overflow, and big integers grow"
)]

pub mod large;

use std::borrow::Cow;
use std::cmp::Ordering;

use num_bigint::{BigInt, BigUint, Sign};

use crate::error::{ErrorKind, Raised};
use crate::format::{FormatSpec, MAX_INT_DIGITS, format_int, too_many_digits};
use crate::heap::Heap;
use crate::types::BinaryOp;
use crate::types::float;
use crate::types::int::IntRef;
use crate::value::{MaybeValue, Value};
use crate::vm::Vm;

/// The largest result of `*`, `<<`, `**`, `int(text)` and `from_bytes`, in bits. That is
/// 128 MiB. `num-bigint` ends the process if there is not enough memory, so a program must not
/// get close to that. Tests need little memory with a lower limit.
pub const MAX_BITS: u64 = if cfg!(test) { 1 << 24 } else { 1 << 30 };

/// The largest power that needs real multiplications, in bits. A request to stop ends them,
/// but without one they take minutes at this size. A power of two is only a shift, so it can
/// have [`MAX_BITS`].
const MAX_POWER_BITS: u64 = 1 << 29;

impl<'heap> IntRef<'heap> {
    fn to_big(self) -> Cow<'heap, BigInt> {
        match self {
            Self::Small(number) => Cow::Owned(number.into()),
            Self::Big(number) => Cow::Borrowed(number),
        }
    }

    const fn is_zero(self) -> bool {
        matches!(self, Self::Small(0))
    }

    fn is_even(self) -> bool {
        match self {
            Self::Small(number) => number % 2 == 0,
            Self::Big(number) => !number.bit(0),
        }
    }

    /// The number of bits without the sign.
    pub fn bits(self) -> u64 {
        match self {
            Self::Small(number) => number.unsigned_abs().bit_width().into(),
            Self::Big(number) => number.bits(),
        }
    }

    fn compare(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Small(left), Self::Small(right)) => left.cmp(&right),
            (Self::Big(left), Self::Big(right)) => left.cmp(right),
            // A big number is beyond every small one, on the side of its sign.
            (Self::Small(_), Self::Big(_)) if other.is_negative() => Ordering::Greater,
            (Self::Small(_), Self::Big(_)) => Ordering::Less,
            (Self::Big(_), Self::Small(_)) if self.is_negative() => Ordering::Less,
            (Self::Big(_), Self::Small(_)) => Ordering::Greater,
        }
    }

    /// Calculates with `i128` if both operands are small.
    fn calculate(
        self,
        other: Self,
        small: fn(i128, i128) -> i128,
        big: fn(&BigInt, &BigInt) -> BigInt,
    ) -> Number {
        match (self, other) {
            (Self::Small(left), Self::Small(right)) => {
                Number::Small(small(left.into(), right.into()))
            }
            _ => Number::Big(big(&self.to_big(), &other.to_big())),
        }
    }
}

/// Operators for two small integers, which the interpreter tries first.
///
/// `None` means that [`int_slot`](super::int_slot) must decide, because an
/// operand or the result is not a small integer, or because of an error.
///
/// The numbers are multiplied by 2^16, see [`Value::shifted_small_ints`].
pub mod small {
    use crate::value::Value;

    #[inline]
    pub fn add(left: Value, right: Value) -> Option<Value> {
        let (left, right) = left.shifted_small_ints(right)?;
        left.checked_add(right).map(Value::from_shifted_small_int)
    }

    #[inline]
    pub fn sub(left: Value, right: Value) -> Option<Value> {
        let (left, right) = left.shifted_small_ints(right)?;
        left.checked_sub(right).map(Value::from_shifted_small_int)
    }

    #[inline]
    pub fn mul(left: Value, right: Value) -> Option<Value> {
        let (left, right) = left.shifted_small_ints(right)?;
        // Only one factor may be multiplied, or the product would be too large.
        (left >> 16)
            .checked_mul(right)
            .map(Value::from_shifted_small_int)
    }

    /// Rounds down like [`floor_divide`](super::floor_divide).
    #[inline]
    pub fn floor_div(left: Value, right: Value) -> Option<Value> {
        let (left, right) = left.shifted_small_ints(right)?;
        // Both numbers have the same factor, so the quotient has none.
        let quotient = left.checked_div(right)?;
        let remainder = left % right;
        let rounds_up = remainder != 0 && (remainder < 0) != (right < 0);
        Value::small_int(quotient - i64::from(rounds_up))
    }

    #[inline]
    pub fn modulo(left: Value, right: Value) -> Option<Value> {
        let (left, right) = left.shifted_small_ints(right)?;
        let remainder = left.checked_rem(right)?;
        let has_wrong_sign = remainder != 0 && (remainder < 0) != (right < 0);
        let correction = if has_wrong_sign { right } else { 0 };
        Some(Value::from_shifted_small_int(remainder + correction))
    }

    #[inline]
    pub fn pow(left: Value, right: Value) -> Option<Value> {
        let exponent = u32::try_from(right.as_small_int()?).ok()?;
        let power = left.as_small_int()?.checked_pow(exponent)?;
        Value::small_int(power)
    }

    #[inline]
    pub fn compare(left: Value, right: Value, test: fn(&i64, &i64) -> bool) -> Option<Value> {
        let (left, right) = left.shifted_small_ints(right)?;
        Some(Value::bool(test(&left, &right)))
    }

    #[inline]
    pub fn negate(value: Value) -> Option<Value> {
        // The operand order also keeps the smallest number out.
        sub(Value::from_i32(0), value)
    }
}

/// A result that is not a [`Value`] yet.
enum Number {
    Small(i128),
    Big(BigInt),
}

impl Number {
    /// Creates a small integer if the number fits.
    fn store(self, heap: &Heap) -> Result<Value, Raised> {
        let small = match &self {
            Self::Small(number) => i64::try_from(*number).ok(),
            Self::Big(number) => i64::try_from(number).ok(),
        };
        small.and_then(Value::small_int).map_or_else(
            || {
                heap.try_alloc(match self {
                    Self::Small(number) => number.into(),
                    Self::Big(number) => number,
                })
            },
            Ok,
        )
    }
}

#[cold]
fn division_by_zero(message: &str) -> Raised {
    Raised::new(ErrorKind::ZeroDivisionError, message)
}

/// The error of `//` and `divmod`.
const NO_QUOTIENT: &str = "integer division or modulo by zero";

/// The operators of `int` and `bool`.
pub fn int_slot(vm: &Vm, op: BinaryOp, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let operands = (left, right);
    let (Some(left), Some(right)) = (vm.as_int(left), vm.as_int(right)) else {
        return Ok(MaybeValue::NONE);
    };
    // The main loop checks only at jumps and calls, and there can be many operators between.
    if large::is_slow(left) || large::is_slow(right) {
        vm.check_stop()?;
    }
    let compare = |expected: fn(Ordering) -> bool| {
        let result = expected(left.compare(right));
        Ok(MaybeValue::some(Value::bool(result)))
    };
    let number = match op {
        BinaryOp::Eq => return compare(Ordering::is_eq),
        BinaryOp::Ne => return compare(Ordering::is_ne),
        BinaryOp::Lt => return compare(Ordering::is_lt),
        BinaryOp::Le => return compare(Ordering::is_le),
        BinaryOp::Gt => return compare(Ordering::is_gt),
        BinaryOp::Ge => return compare(Ordering::is_ge),
        BinaryOp::Add => left.calculate(right, |a, b| a + b, |a, b| a + b),
        BinaryOp::Sub => left.calculate(right, |a, b| a - b, |a, b| a - b),
        BinaryOp::Mul => {
            // The product has this many bits, or one less.
            let bits = left.bits().saturating_add(right.bits());
            check_size(bits, MAX_BITS)?;
            if bits > large::PIECE_BITS {
                Number::Big(multiply_big(vm, &left.to_big(), &right.to_big())?)
            } else {
                left.calculate(right, |a, b| a * b, |a, b| a * b)
            }
        }
        BinaryOp::TrueDiv => {
            let quotient = divide(vm, left, right)?;
            return Ok(MaybeValue::some(Value::float(quotient)));
        }
        BinaryOp::FloorDiv if right.is_zero() => return Err(division_by_zero(NO_QUOTIENT)),
        BinaryOp::FloorDiv | BinaryOp::Mod
            if left.bits() > large::DIVISION_BITS && !right.is_zero() =>
        {
            let (quotient, rest) = divide_big(vm, &left.to_big(), &right.to_big())?;
            Number::Big(if op == BinaryOp::Mod { rest } else { quotient })
        }
        BinaryOp::FloorDiv => left.calculate(
            right,
            |a, b| floor_divide(a, b).0,
            |a, b| floor_divide_big(a, b).0,
        ),
        BinaryOp::Mod if right.is_zero() => {
            return Err(division_by_zero("integer modulo by zero"));
        }
        BinaryOp::Mod => left.calculate(
            right,
            |a, b| floor_divide(a, b).1,
            |a, b| floor_divide_big(a, b).1,
        ),
        BinaryOp::Pow if right.is_negative() => {
            let (base, exponent) = operands;
            let power = float::power(vm.int_to_float(base)?, vm.int_to_float(exponent)?)?;
            return Ok(MaybeValue::some(Value::float(power)));
        }
        BinaryOp::Pow => power(vm, left, right)?,
        BinaryOp::LShift | BinaryOp::RShift if right.is_negative() => {
            return Err(Raised::value_error("negative shift count"));
        }
        BinaryOp::LShift => shift_left(left, right)?,
        BinaryOp::RShift => shift_right(left, right),
        BinaryOp::And => left.calculate(right, |a, b| a & b, |a, b| a & b),
        BinaryOp::Or => left.calculate(right, |a, b| a | b, |a, b| a | b),
        BinaryOp::Xor => left.calculate(right, |a, b| a ^ b, |a, b| a ^ b),
    };
    Ok(MaybeValue::some(number.store(&vm.heap)?))
}

/// Raises `MemoryError` before a calculation whose result would be too large.
pub fn check_size(bits: u64, limit: u64) -> Result<(), Raised> {
    if bits > limit {
        return Err(Raised::memory_error());
    }
    Ok(())
}

/// `divmod(left, right)` for two integers.
pub fn divide_with_rest(
    vm: &Vm,
    left: IntRef<'_>,
    right: IntRef<'_>,
) -> Result<[Value; 2], Raised> {
    if right.is_zero() {
        return Err(division_by_zero(NO_QUOTIENT));
    }
    let (quotient, rest) = if let (IntRef::Small(left), IntRef::Small(right)) = (left, right) {
        let (quotient, rest) = floor_divide(left.into(), right.into());
        (Number::Small(quotient), Number::Small(rest))
    } else {
        let (left, right) = (left.to_big(), right.to_big());
        let (quotient, rest) = if left.bits() > large::DIVISION_BITS {
            divide_big(vm, &left, &right)?
        } else {
            floor_divide_big(&left, &right)
        };
        (Number::Big(quotient), Number::Big(rest))
    };
    Ok([quotient.store(&vm.heap)?, rest.store(&vm.heap)?])
}

/// Returns the quotient and the remainder. `right` must not be zero.
///
/// Python rounds the quotient down, so the remainder has the sign of `right`.
/// Rust rounds it toward zero.
const fn floor_divide(left: i128, right: i128) -> (i128, i128) {
    let quotient = left / right;
    let remainder = left % right;
    if remainder != 0 && (remainder < 0) != (right < 0) {
        (quotient - 1, remainder + right)
    } else {
        (quotient, remainder)
    }
}

/// Like [`floor_divide`], for big integers that are not too large. Others need
/// [`divide_big`].
fn floor_divide_big(left: &BigInt, right: &BigInt) -> (BigInt, BigInt) {
    let quotient = left / right;
    // This is faster than a second division.
    let remainder = left - &quotient * right;
    round_down(quotient, remainder, right)
}

fn round_down(quotient: BigInt, remainder: BigInt, right: &BigInt) -> (BigInt, BigInt) {
    if remainder.sign() != Sign::NoSign && remainder.sign() != right.sign() {
        (quotient - 1, remainder + right)
    } else {
        (quotient, remainder)
    }
}

/// Like [`floor_divide_big`], but a request to stop ends it.
fn divide_big(vm: &Vm, left: &BigInt, right: &BigInt) -> Result<(BigInt, BigInt), Raised> {
    vm.check_stop()?;
    if left.bits() <= large::DIVISION_BITS {
        return Ok(floor_divide_big(left, right));
    }
    let (quotient, remainder) = large::divide(vm, left.magnitude(), right.magnitude())?;
    let quotient = BigInt::from_biguint(left.sign() * right.sign(), quotient);
    let remainder = BigInt::from_biguint(left.sign(), remainder);
    Ok(round_down(quotient, remainder, right))
}

/// `left * right`, which a request to stop ends.
fn multiply_big(vm: &Vm, left: &BigInt, right: &BigInt) -> Result<BigInt, Raised> {
    vm.check_stop()?;
    if left.bits().max(right.bits()) <= large::PIECE_BITS {
        return Ok(left * right);
    }
    let product = large::multiply(vm, left.magnitude(), right.magnitude())?;
    Ok(BigInt::from_biguint(left.sign() * right.sign(), product))
}

/// `left / right`, rounded once. Both numbers can be too large for a float.
fn divide(vm: &Vm, left: IntRef<'_>, right: IntRef<'_>) -> Result<f64, Raised> {
    /// A float has room for 53 bits.
    const EXACT_BITS: u64 = 53;

    if right.is_zero() {
        return Err(division_by_zero("division by zero"));
    }
    if let (IntRef::Small(left), IntRef::Small(right)) = (left, right)
        && left.unsigned_abs() >> EXACT_BITS == 0
        && right.unsigned_abs() >> EXACT_BITS == 0
    {
        return Ok(exact_float(left) / exact_float(right));
    }
    let is_negative = left.is_negative() != right.is_negative();
    let (left, right) = (left.to_big(), right.to_big());
    let (left, right) = (left.magnitude(), right.magnitude());
    // The quotient gets 64 or 65 bits, so that rounding needs nothing else than whether
    // something is left.
    let shift = 64 + i128::from(right.bits()) - i128::from(left.bits());
    let distance = u64::try_from(shift.unsigned_abs()).unwrap_or(u64::MAX);
    let (quotient, has_rest) = if shift >= 0 {
        // A quotient this small is 0, and the shift would only need memory.
        if left.bits() == 0 || distance > 2 * MAX_FLOAT_BITS {
            return Ok(if is_negative { -0.0 } else { 0.0 });
        }
        divide_magnitudes(vm, &(left << distance), right)?
    } else {
        divide_magnitudes(vm, left, &(right << distance))?
    };
    let float = round_to_float(quotient, has_rest, -shift).ok_or_else(|| {
        let message = "integer division result too large for a float";
        Raised::new(ErrorKind::OverflowError, message)
    })?;
    Ok(if is_negative { -float } else { float })
}

/// More than the number of bits before the point of the largest float, and after the point
/// of the smallest.
const MAX_FLOAT_BITS: u64 = 1100;

/// The quotient, which must fit, and whether something is left.
fn divide_magnitudes(vm: &Vm, left: &BigUint, right: &BigUint) -> Result<(u128, bool), Raised> {
    let (quotient, has_rest) = if left.bits() > large::DIVISION_BITS {
        let (quotient, rest) = large::divide(vm, left, right)?;
        (quotient, rest != BigUint::ZERO)
    } else {
        let quotient = left / right;
        let has_rest = &quotient * right != *left;
        (quotient, has_rest)
    };
    Ok((u128::try_from(quotient).unwrap_or_default(), has_rest))
}

/// The float nearest to `number * 2^exponent`, and an even one in the middle. `has_rest`
/// stands for a bit after the last one of `number`, which needs at least 54 bits.
///
/// Returns `None` if the result is too large.
fn round_to_float(number: u128, has_rest: bool, exponent: i128) -> Option<f64> {
    /// The exponent of the last bit of the smallest float.
    const LOWEST: i128 = -1074;

    let bits = i128::from(number.bit_width());
    // Very small numbers have fewer bits than others.
    let dropped = (bits - 53).max(LOWEST - exponent);
    if dropped > 127 {
        return Some(0.0);
    }
    let last = 1_u128 << dropped;
    let (kept, rest) = (number / last, number % last);
    let half = last / 2;
    let rounds_up = rest > half || (rest == half && (has_rest || kept % 2 == 1));
    let kept = i64::try_from(kept).ok()? + i64::from(rounds_up);
    let exponent = exponent + dropped;
    if exponent > 1023 {
        return None;
    }
    // Both factors are exact, and so is the product unless it is too large.
    let float = exact_float(kept) * power_of_two(i32::try_from(exponent).ok()?);
    float.is_finite().then_some(float)
}

/// `2^exponent` for -1074 to 1023. `powi` is no choice, because Rust does not promise its
/// last bit.
fn power_of_two(exponent: i32) -> f64 {
    f64::from_bits(if exponent < -1022 {
        1 << (exponent + 1074)
    } else {
        u64::from((exponent + 1023).unsigned_abs()) << 52
    })
}

/// The number has at most 54 bits, and with 54 it is even. So the result is exact.
#[allow(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "see above"
)]
const fn exact_float(number: i64) -> f64 {
    number as f64
}

/// Returns the nearest `float`, or an even one in the middle.
#[allow(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "this rounds as Python does, and `shift` is smaller than the number of bits"
)]
pub fn big_int_to_float(number: &BigInt) -> Result<f64, Raised> {
    let too_large = || {
        let message = "int too large to convert to float";
        Raised::new(ErrorKind::OverflowError, message)
    };
    let magnitude = number.magnitude();
    // The first 64 bits decide the result. The last of them also stands for all others, so
    // a number just above the middle is not rounded to an even one.
    let shift = magnitude.bits().saturating_sub(64);
    let has_more = magnitude
        .trailing_zeros()
        .is_some_and(|zeros| zeros < shift);
    let first = u64::try_from(magnitude >> shift).map_err(|_| too_large())? | u64::from(has_more);
    // The bits of 2^shift. `powi` is no choice, because Rust does not promise its last bit.
    let exponent = shift.saturating_add(1023);
    if exponent >= 2047 {
        return Err(too_large());
    }
    let float = first as f64 * f64::from_bits(exponent << 52);
    let float = if number.sign() == Sign::Minus {
        -float
    } else {
        float
    };
    float.is_finite().then_some(float).ok_or_else(too_large)
}

fn shift_left(left: IntRef<'_>, right: IntRef<'_>) -> Result<Number, Raised> {
    if left.is_zero() {
        return Ok(Number::Small(0));
    }
    let shift = as_u64(right).unwrap_or(u64::MAX);
    check_size(left.bits().saturating_add(shift), MAX_BITS)?;
    Ok(match left {
        // 64 bits with a sign and 63 more still fit.
        IntRef::Small(number) if shift < 64 => Number::Small(i128::from(number) << shift),
        _ => Number::Big(&*left.to_big() << shift),
    })
}

/// Rounds down, so `-1 >> 5` is -1.
fn shift_right(left: IntRef<'_>, right: IntRef<'_>) -> Number {
    let shift = as_u64(right).unwrap_or(u64::MAX);
    match left {
        IntRef::Small(number) => Number::Small(i128::from(number) >> shift.min(127)),
        IntRef::Big(number) if shift > number.bits() => {
            Number::Small(if left.is_negative() { -1 } else { 0 })
        }
        IntRef::Big(number) => Number::Big(number >> shift),
    }
}

/// Returns `None` for a negative number and for one that is too large.
fn as_u64(number: IntRef<'_>) -> Option<u64> {
    match number {
        IntRef::Small(number) => u64::try_from(number).ok(),
        IntRef::Big(number) => u64::try_from(number).ok(),
    }
}

/// `base ** exponent`. The exponent must not be negative.
fn power(vm: &Vm, base: IntRef<'_>, exponent: IntRef<'_>) -> Result<Number, Raised> {
    // These bases have a result for every exponent, however large it is.
    match base {
        IntRef::Small(0) => return Ok(Number::Small(i128::from(exponent.is_zero()))),
        IntRef::Small(1) => return Ok(Number::Small(1)),
        IntRef::Small(-1) => return Ok(Number::Small(if exponent.is_even() { 1 } else { -1 })),
        _ => {}
    }
    let is_negative = base.is_negative() && !exponent.is_even();
    let exponent = as_u64(exponent).ok_or_else(Raised::memory_error)?;
    let base = base.to_big();
    // Only the odd factor needs multiplications.
    let zeros = base.trailing_zeros().unwrap_or(0);
    let odd = base.magnitude() >> zeros;
    let shift = zeros.saturating_mul(exponent);
    let mut result = BigUint::from(1_u32);
    if odd != result {
        let bits = odd.bits().saturating_mul(exponent);
        check_size(bits, MAX_POWER_BITS)?;
        check_size(bits.saturating_add(shift), MAX_BITS)?;
        for bit in (0..exponent.bit_width()).rev() {
            vm.check_stop()?;
            let is_large = result.bits() > large::PIECE_BITS / 2;
            result = if is_large {
                large::multiply(vm, &result, &result)?
            } else {
                &result * &result
            };
            if exponent >> bit & 1 == 1 {
                if is_large {
                    result = large::multiply(vm, &result, &odd)?;
                } else {
                    result *= &odd;
                }
            }
        }
    }
    check_size(shift.saturating_add(1), MAX_BITS)?;
    let sign = if is_negative { Sign::Minus } else { Sign::Plus };
    Ok(Number::Big(BigInt::from_biguint(sign, result << shift)))
}

/// `pow(base, exponent, modulus)`. The result has the sign of the modulus.
pub fn power_modulo(
    vm: &Vm,
    base: IntRef<'_>,
    exponent: IntRef<'_>,
    modulus: IntRef<'_>,
) -> Result<Value, Raised> {
    if modulus.is_zero() {
        return Err(Raised::value_error("pow() 3rd argument cannot be 0"));
    }
    let signed = modulus.to_big();
    let modulus = BigInt::from(signed.magnitude().clone());
    let mut base = divide_big(vm, &base.to_big(), &modulus)?.1;
    if exponent.is_negative() && modulus != BigInt::from(1) {
        base = inverse(vm, &base, &modulus)?
            .ok_or_else(|| Raised::value_error("base is not invertible for the given modulus"))?;
    }
    let exponent = exponent.to_big();
    let mut result = BigInt::from(1) % &modulus;
    let is_large = modulus.bits() > large::DIVISION_BITS / 2;
    for bit in (0..exponent.bits()).rev() {
        vm.check_stop()?;
        if is_large {
            let square = multiply_big(vm, &result, &result)?;
            result = divide_big(vm, &square, &modulus)?.1;
            if exponent.magnitude().bit(bit) {
                let product = multiply_big(vm, &result, &base)?;
                result = divide_big(vm, &product, &modulus)?.1;
            }
            continue;
        }
        result = &result * &result % &modulus;
        if exponent.magnitude().bit(bit) {
            result = result * &base % &modulus;
        }
    }
    if signed.sign() == Sign::Minus && result.sign() != Sign::NoSign {
        result -= modulus;
    }
    vm.try_big_int(result)
}

/// The number whose product with `number` has the remainder 1, with Euclid's algorithm.
fn inverse(vm: &Vm, number: &BigInt, modulus: &BigInt) -> Result<Option<BigInt>, Raised> {
    let (mut old_rest, mut rest) = (modulus.clone(), number.clone());
    let (mut old_factor, mut factor) = (BigInt::ZERO, BigInt::from(1));
    while rest.sign() != Sign::NoSign {
        vm.check_stop()?;
        let (quotient, next) = divide_big(vm, &old_rest, &rest)?;
        old_rest = std::mem::replace(&mut rest, next);
        let next = &old_factor - multiply_big(vm, &quotient, &factor)?;
        old_factor = std::mem::replace(&mut factor, next);
    }
    if old_rest != BigInt::from(1) {
        return Ok(None);
    }
    Ok(Some(divide_big(vm, &old_factor, modulus)?.1))
}

/// Rounds to a multiple of `10^digits`, and to an even one in the middle. `has_rest` means
/// that the real number is a bit larger, but by less than 1.
pub fn round_to_tens(
    vm: &Vm,
    number: &BigInt,
    has_rest: bool,
    digits: u64,
) -> Result<BigInt, Raised> {
    // Then half of the power is larger than the number. A digit has more than three bits.
    if digits.saturating_mul(3) > number.bits().saturating_add(3) {
        return Ok(BigInt::ZERO);
    }
    let digits = IntRef::Small(i64::try_from(digits).unwrap_or(i64::MAX));
    let unit = match power(vm, IntRef::Small(10), digits)? {
        Number::Small(unit) => unit.into(),
        Number::Big(unit) => unit,
    };
    let (quotient, rest) = divide_big(vm, number, &unit)?;
    let rounds_up = match (&rest * 2_u32).cmp(&unit) {
        Ordering::Less => false,
        Ordering::Equal => has_rest || quotient.bit(0),
        Ordering::Greater => true,
    };
    multiply_big(vm, &(quotient + u32::from(rounds_up)), &unit)
}

/// Evaluates `-value`.
pub fn negate(vm: &Vm, value: Value) -> Result<Option<Value>, Raised> {
    let Some(number) = vm.as_int(value) else {
        return Ok(None);
    };
    let number = match number {
        IntRef::Small(number) => Number::Small(-i128::from(number)),
        IntRef::Big(number) => Number::Big(-number),
    };
    Ok(Some(number.store(&vm.heap)?))
}

/// Evaluates `~value`.
pub fn invert(vm: &Vm, value: Value) -> Result<Option<Value>, Raised> {
    let Some(number) = vm.as_int(value) else {
        return Ok(None);
    };
    let number = match number {
        IntRef::Small(number) => Number::Small(!i128::from(number)),
        IntRef::Big(number) => Number::Big(!number),
    };
    Ok(Some(number.store(&vm.heap)?))
}

/// Whether `value` is an integer other than 0.
pub fn is_nonzero_int(heap: &Heap, value: Value) -> bool {
    IntRef::read(heap, value).is_some_and(|number| !number.is_zero())
}

/// Writes an integer in decimal. A `bool` becomes `1` or `0`.
pub fn int_to_string(heap: &Heap, value: Value) -> Result<String, Raised> {
    match IntRef::read(heap, value) {
        Some(IntRef::Small(number)) => Ok(number.to_string()),
        // This checks the number of digits.
        Some(IntRef::Big(number)) => format_int(number, &FormatSpec::default(), "int"),
        None => Err(Raised::type_error("an integer is required")),
    }
}

/// Reads hexadecimal digits with an optional `-`, of any length.
///
/// The caller must check the format, as the loader of compiled programs does.
/// Other text gives 0.
pub fn parse_int(heap: &Heap, digits: &str) -> Result<Value, Raised> {
    let number = BigInt::parse_bytes(digits.as_bytes(), 16);
    debug_assert!(number.is_some(), "{digits:?} is not an integer");
    Number::Big(number.unwrap_or_default()).store(heap)
}

/// Reads the text of `int(text, base)` without spaces around it. The base is 0 or from 2 to
/// 36. Returns `None` if the text is no number.
pub fn read_int(vm: &Vm, text: &str, base: u32) -> Result<Option<Value>, Raised> {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let prefix = unsigned.get(..2).unwrap_or_default();
    let prefix_base = match prefix {
        "0x" | "0X" => 16,
        "0o" | "0O" => 8,
        "0b" | "0B" => 2,
        _ => 0,
    };
    let has_prefix = prefix_base != 0 && (base == 0 || base == prefix_base);
    let digits = if has_prefix {
        unsigned.get(2..).unwrap_or_default()
    } else {
        unsigned
    };
    let radix = match base {
        0 if has_prefix => prefix_base,
        0 => 10,
        _ => base,
    };

    let mut count = 0_usize;
    // The size of the number, if the base is a power of two.
    let digit_bits = radix.trailing_zeros();
    let mut bits = 0_u64;
    let mut small = Some(0_i64);
    // An underscore stands between two digits, or between the prefix and a digit.
    let mut can_separate = has_prefix;
    for character in digits.chars() {
        if character == '_' && can_separate {
            can_separate = false;
            continue;
        }
        let Some(digit) = character.to_digit(radix) else {
            return Ok(None);
        };
        can_separate = true;
        if count.is_multiple_of(large::DIGITS) {
            vm.check_stop()?;
        }
        count += 1;
        let is_first = bits == 0;
        bits += u64::from(if is_first {
            digit.bit_width()
        } else {
            digit_bits
        });
        small = small.and_then(|number| {
            let number = number.checked_mul(radix.into())?;
            number.checked_add(digit.into())
        });
    }
    // In a program, `07` is no number, but `00` is.
    let is_old_octal = base == 0 && !has_prefix && digits.starts_with('0') && small != Some(0);
    if count == 0 || !can_separate || is_old_octal {
        return Ok(None);
    }
    if count > MAX_INT_DIGITS && !radix.is_power_of_two() {
        return Err(too_many_digits(&format!(": value has {count} digits")));
    }
    let is_negative = text.starts_with('-');
    let number = if let Some(number) = small {
        Number::Small(number.into())
    } else if radix.is_power_of_two() {
        check_size(bits, MAX_BITS)?;
        Number::Big(large::read_digits(vm, digits, digit_bits)?.into())
    } else {
        // This skips underscores, except for one at the start.
        let digits = digits.strip_prefix('_').unwrap_or(digits);
        Number::Big(BigInt::parse_bytes(digits.as_bytes(), radix).unwrap_or_default())
    };
    let number = match number {
        Number::Small(number) if is_negative => Number::Small(-number),
        Number::Big(number) if is_negative => Number::Big(-number),
        number => number,
    };
    Ok(Some(number.store(&vm.heap)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::binary;
    use crate::types::testing::{ALL_OPS, Random, Sandbox, cpython, expression};

    /// The fast paths must give the same results as the operators for all integers.
    #[test]
    fn fast_paths_agree_with_the_operators() {
        const LIMIT: i64 = 1 << 47;
        let numbers = [
            0,
            1,
            -1,
            2,
            -2,
            3,
            7,
            -7,
            46,
            47,
            1 << 23,
            1 << 24,
            -(1 << 24),
            LIMIT - 2,
            LIMIT - 1,
            1 - LIMIT,
            -LIMIT,
        ];
        let vm = Sandbox::new().vm;
        let mut fast_results = 0;
        for left in numbers {
            let left_value = Value::small_int(left).unwrap();
            if let Some(result) = small::negate(left_value) {
                assert_eq!(Some(result), negate(&vm, left_value).unwrap(), "-({left})");
            } else {
                assert_eq!(left, -LIMIT);
            }
            for right in numbers {
                let right_value = Value::small_int(right).unwrap();
                for op in ALL_OPS {
                    // These powers are too large to compute here.
                    if op == BinaryOp::Pow && !(0..=100).contains(&right) {
                        continue;
                    }
                    let fast = match op {
                        BinaryOp::Add => small::add(left_value, right_value),
                        BinaryOp::Sub => small::sub(left_value, right_value),
                        BinaryOp::Mul => small::mul(left_value, right_value),
                        BinaryOp::FloorDiv => small::floor_div(left_value, right_value),
                        BinaryOp::Mod => small::modulo(left_value, right_value),
                        BinaryOp::Pow => small::pow(left_value, right_value),
                        BinaryOp::Eq => small::compare(left_value, right_value, i64::eq),
                        BinaryOp::Ne => small::compare(left_value, right_value, i64::ne),
                        BinaryOp::Lt => small::compare(left_value, right_value, i64::lt),
                        BinaryOp::Le => small::compare(left_value, right_value, i64::le),
                        BinaryOp::Gt => small::compare(left_value, right_value, i64::gt),
                        BinaryOp::Ge => small::compare(left_value, right_value, i64::ge),
                        // These have no short way.
                        _ => continue,
                    };
                    let slow = binary(&vm, op, left_value, right_value);
                    if let Some(fast) = fast {
                        assert_eq!(Ok(fast), slow, "{left} {op:?} {right}");
                        fast_results += 1;
                    } else {
                        // The fast path gives up only if there is a reason.
                        let is_small = slow.is_ok_and(|slow| slow.as_small_int().is_some());
                        let is_hard = op == BinaryOp::Pow && matches!(left, -1..=1);
                        assert!(!is_small || is_hard, "{left} {op:?} {right}");
                    }
                }
            }
        }
        assert!(fast_results > 2500, "only {fast_results} fast results");
    }

    const SMALLEST: &str = "-140737488355328";
    const LARGEST: &str = "140737488355327";
    const TWO_POW_100: &str = "1267650600228229401496703205376";

    #[test]
    fn arithmetic_gives_python_results() {
        let sandbox = Sandbox::new();
        for (left, op, right, expected) in [
            ("-7", BinaryOp::FloorDiv, "2", "-4"),
            ("-7", BinaryOp::Mod, "3", "2"),
            ("7", BinaryOp::Mod, "-3", "-2"),
            ("-3", BinaryOp::Pow, "3", "-27"),
            ("0", BinaryOp::Pow, "0", "1"),
            ("2", BinaryOp::Pow, "100", TWO_POW_100),
            (LARGEST, BinaryOp::Add, "1", "140737488355328"),
            ("140737488355328", BinaryOp::Sub, "1", LARGEST),
            (SMALLEST, BinaryOp::FloorDiv, "-1", "140737488355328"),
            (
                LARGEST,
                BinaryOp::Mul,
                LARGEST,
                "19807040628565802923409276929",
            ),
            (
                "-9223372036854775808",
                BinaryOp::FloorDiv,
                "-1",
                "9223372036854775808",
            ),
            ("True", BinaryOp::Add, "True", "2"),
            ("True", BinaryOp::Lt, "2", "True"),
            (TWO_POW_100, BinaryOp::Eq, TWO_POW_100, "True"),
            (TWO_POW_100, BinaryOp::Ne, TWO_POW_100, "False"),
        ] {
            assert_eq!(
                sandbox.binary(left, op, right),
                expected,
                "{}",
                expression(left, op, right)
            );
        }
    }

    #[test]
    fn invalid_arithmetic_raises() {
        let sandbox = Sandbox::new();
        for (left, op, right, expected) in [
            (
                "1",
                BinaryOp::FloorDiv,
                "0",
                "ZeroDivisionError: integer division or modulo by zero",
            ),
            (
                TWO_POW_100,
                BinaryOp::FloorDiv,
                "False",
                "ZeroDivisionError: integer division or modulo by zero",
            ),
            (
                "1",
                BinaryOp::Mod,
                "0",
                "ZeroDivisionError: integer modulo by zero",
            ),
            (
                "0",
                BinaryOp::Pow,
                "-1",
                "ZeroDivisionError: 0.0 cannot be raised to a negative power",
            ),
            (
                "0",
                BinaryOp::Pow,
                "-1267650600228229401496703205376",
                "ZeroDivisionError: 0.0 cannot be raised to a negative power",
            ),
            (
                "3",
                BinaryOp::LShift,
                "-1",
                "ValueError: negative shift count",
            ),
            (
                TWO_POW_100,
                BinaryOp::TrueDiv,
                "0",
                "ZeroDivisionError: division by zero",
            ),
        ] {
            assert_eq!(sandbox.binary(left, op, right), expected);
        }
    }

    #[test]
    fn huge_exponents_do_not_panic() {
        const ODD: &str = "1267650600228229401496703205377";
        let sandbox = Sandbox::new();
        for (base, exponent, expected) in [
            ("0", TWO_POW_100, "0"),
            ("1", TWO_POW_100, "1"),
            ("-1", TWO_POW_100, "1"),
            ("-1", ODD, "-1"),
            ("-1", "4294967296", "1"),
            ("-1", "4294967297", "-1"),
            ("2", "1073741824", "MemoryError: "),
            ("-2", TWO_POW_100, "MemoryError: "),
            (TWO_POW_100, ODD, "MemoryError: "),
            // The real multiplications have a lower limit.
            ("10", "10000000000", "MemoryError: "),
            ("10", "1000000000", "MemoryError: "),
            ("3", "268435457", "MemoryError: "),
        ] {
            assert_eq!(
                sandbox.binary(base, BinaryOp::Pow, exponent),
                expected,
                "{base} ** {exponent}"
            );
        }
    }

    /// The signs of large numbers, which `large` does not know.
    #[test]
    fn large_numbers_have_the_signs_of_small_ones() {
        let vm = Sandbox::new().vm;
        let factor = BigInt::from(1) << (3 * large::PIECE_BITS);
        for left in [-7, 7, -6, 6, 0] {
            for right in [-3, 3, -2, 2] {
                let quotient = BigInt::from(left).checked_div(&right.into());
                let quotient = quotient.unwrap() - i32::from(left % right != 0 && left * right < 0);
                let rest = (left - i32::try_from(&quotient * right).unwrap()) * &factor;
                let (left, right) = (left * &factor, right * &factor);
                assert_eq!(divide_big(&vm, &left, &right), Ok((quotient, rest)));
                assert_eq!(multiply_big(&vm, &left, &right), Ok(&left * &right));
            }
        }
    }

    #[test]
    fn negation() {
        let sandbox = Sandbox::new();
        for (operand, expected) in [
            ("5", "-5"),
            ("0", "0"),
            ("True", "-1"),
            (SMALLEST, "140737488355328"),
            ("140737488355328", SMALLEST),
            (TWO_POW_100, "-1267650600228229401496703205376"),
        ] {
            assert_eq!(sandbox.negate(operand), expected);
        }
    }

    #[test]
    fn a_number_that_fits_is_always_a_small_int() {
        let sandbox = Sandbox::new();
        for (literal, small) in [
            ("0", Some(0)),
            ("-0", Some(0)),
            ("007", Some(7)),
            (LARGEST, Some((1 << 47) - 1)),
            (SMALLEST, Some(-(1 << 47))),
            ("140737488355328", None),
            ("-140737488355329", None),
        ] {
            assert_eq!(sandbox.value(literal).as_small_int(), small, "{literal}");
        }

        let largest = sandbox.value(LARGEST);
        let one = sandbox.value("1");
        let vm = &sandbox.vm;
        let big = binary(vm, BinaryOp::Add, largest, one).unwrap();
        assert!(big.is_heap());
        let back = binary(vm, BinaryOp::Sub, big, one);
        assert_eq!(back, Ok(largest));
        // `-(2 ** 47)` fits, although `2 ** 47` does not.
        assert!(negate(vm, big).unwrap().unwrap().as_small_int().is_some());
        let zero = binary(vm, BinaryOp::Sub, big, big);
        assert_eq!(zero, Ok(Value::small_int(0).unwrap()));
    }

    #[test]
    fn equal_numbers_are_equal_in_every_representation() {
        let sandbox = Sandbox::new();
        let small = sandbox.value("1");
        let object = sandbox.vm.heap.alloc(BigInt::from(1));
        for (left, right) in [(small, object), (object, small), (Value::TRUE, object)] {
            for (op, expected) in [
                (BinaryOp::Eq, Value::TRUE),
                (BinaryOp::Ne, Value::FALSE),
                (BinaryOp::Lt, Value::FALSE),
                (BinaryOp::Le, Value::TRUE),
            ] {
                let result = binary(&sandbox.vm, op, left, right);
                assert_eq!(result, Ok(expected));
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "it takes over a minute and uses no unsafe code")]
    fn strings_have_at_most_4300_digits() {
        const LIMIT: &str = "ValueError: Exceeds the limit (4300 digits) for integer string \
                             conversion; use sys.set_int_max_str_digits() to increase the limit";
        let sandbox = Sandbox::new();
        let nines = "9".repeat(4300);
        // The smallest number with 4,301 digits has as many bits as `nines`, and
        // the others have more.
        let one_more = format!("1{}", "0".repeat(4300));
        let more_bits = "9".repeat(4301);
        for sign in ["", "-"] {
            let largest = format!("{sign}{nines}");
            let value = sandbox.value(&largest);
            assert_eq!(int_to_string(&sandbox.vm.heap, value), Ok(largest));
            for digits in [&one_more, &more_bits] {
                let value = sandbox.value(&format!("{sign}{digits}"));
                assert_eq!(sandbox.show(Ok(value)), LIMIT);
            }
        }
        assert_eq!(sandbox.binary("2", BinaryOp::Pow, "20000"), LIMIT);
    }

    #[test]
    fn int_to_string_rejects_other_types() {
        let sandbox = Sandbox::new();
        let text = sandbox.value("'1'");
        for value in [Value::NONE, Value::UNSET, text] {
            let error = int_to_string(&sandbox.vm.heap, value).unwrap_err();
            assert_eq!(error.native().0, ErrorKind::TypeError);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn random_arithmetic_matches_cpython() {
        let mut random = Random(20_261_231);
        let sandbox = Sandbox::new();
        let mut expressions = Vec::new();
        let mut results = Vec::new();
        for op in ALL_OPS.into_iter().cycle().take(3_000) {
            let left = random.integer();
            let right = match op {
                // This keeps every result below 4,300 digits. A negative exponent gives a
                // float.
                BinaryOp::Pow => (i128::from(random.below(103)) - 3).to_string(),
                BinaryOp::LShift | BinaryOp::RShift => {
                    (i128::from(random.below(203)) - 3).to_string()
                }
                _ => random.integer(),
            };
            expressions.push(expression(&left, op, &right));
            results.push(sandbox.binary(&left, op, &right));
        }
        let expected = cpython(&expressions);
        for ((expression, result), expected) in expressions.iter().zip(results).zip(expected) {
            assert_eq!(result, expected, "{expression}");
        }
    }
}
