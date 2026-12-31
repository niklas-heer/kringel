//! `float`.

use std::cmp::Ordering;

use num_bigint::BigInt;

use crate::error::Raised;
use crate::format::float_repr;
use crate::heap::{Float, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::protocol::{avoid_minus_one, identity_hash};
use crate::types::int::IntRef;
use crate::types::str::{TextBuilder, format_without_spec};
use crate::types::{Comparison, Operator, TypeSpec, UnaryOperator, methods};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &methods::REPR,
        &methods::FORMAT,
        &methods::BOOL,
        &methods::INT,
        &methods::FLOAT,
        &methods::HASH,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::ADD,
        &methods::RADD,
        &methods::SUB,
        &methods::RSUB,
        &methods::MUL,
        &methods::RMUL,
        &methods::TRUE_DIV,
        &methods::RTRUE_DIV,
        &methods::FLOOR_DIV,
        &methods::RFLOOR_DIV,
        &methods::MOD,
        &methods::RMOD,
        &methods::POW,
        &methods::RPOW,
        &methods::NEG,
        &methods::POS,
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "x"]).optional(1),
        |vm, args| {
            let class = args.class(vm, TypeId::FLOAT)?;
            if args.get(vm, 1).is_some() {
                return Err(Raised::not_supported("converting a value to 'float'"));
            }
            Ok(if class == TypeId::FLOAT {
                Value::float(0.0)
            } else {
                vm.alloc_as(Float { value: 0.0 }, class)
            })
        },
    )),
    can_be_base: true,
    missing: "__abs__ __ceil__ __divmod__ __floor__ __getformat__ __getnewargs__ __rdivmod__ \
              __round__ __trunc__ as_integer_ratio conjugate fromhex hex imag is_integer real",
    ..TypeSpec::built_in(TypeId::FLOAT)
};

fn are_numbers(vm: &Vm, left: Value, right: Value) -> bool {
    let is_number = |value| vm.as_float(value).is_some() || vm.as_int(value).is_some();
    is_number(left) && is_number(right)
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    if let (Some(left), Some(right)) = (vm.as_float(left), vm.as_float(right)) {
        return Ok(MaybeBool::some(
            op.accepts_partial(left.partial_cmp(&right)),
        ));
    }
    let order = if let (Some(left), Some(right)) = (vm.as_float(left), vm.as_int(right)) {
        compare_with_int(left, right)
    } else if let (Some(left), Some(right)) = (vm.as_int(left), vm.as_float(right)) {
        compare_with_int(right, left).map(Ordering::reverse)
    } else {
        return Ok(MaybeBool::NONE);
    };
    Ok(MaybeBool::some(op.accepts_partial(order)))
}

/// A finite float as `mantissa * 2^exponent`, without its sign.
fn decode(value: f64) -> (u64, i32) {
    const FRACTION_BITS: u32 = f64::MANTISSA_DIGITS - 1;
    let bits = value.abs().to_bits();
    let fraction = bits & ((1 << FRACTION_BITS) - 1);
    let exponent = i32::try_from(bits >> FRACTION_BITS).unwrap_or_default();
    // Very small numbers have no hidden bit.
    let hidden = u64::from(exponent > 0) << FRACTION_BITS;
    (fraction | hidden, exponent.max(1).saturating_sub(1075))
}

/// Compares exactly, or returns `None` for `nan`. A conversion of the integer to a float could round it.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "large integers do not overflow, and a float has at most 1024 bits"
)]
fn compare_with_int(float: f64, int: IntRef) -> Option<Ordering> {
    if !float.is_finite() {
        return float.partial_cmp(&0.0);
    }
    if let IntRef::Small(int) = int
        && let Ok(int) = i32::try_from(int)
    {
        return float.partial_cmp(&f64::from(int));
    }
    let (mantissa, exponent) = decode(float);
    let shift = exponent.unsigned_abs();
    // The integer part of the absolute value, and whether something is left of it.
    let (whole, has_rest) = if exponent >= 0 {
        (BigInt::from(mantissa) << shift, false)
    } else {
        let whole = mantissa.checked_shr(shift).unwrap_or(0);
        let back = whole.checked_shl(shift).unwrap_or(0);
        (BigInt::from(whole), back != mantissa)
    };
    let is_negative = float < 0.0;
    let whole = if is_negative { -whole } else { whole };
    let order = match int {
        IntRef::Small(int) => whole.cmp(&BigInt::from(int)),
        IntRef::Big(int) => whole.cmp(int),
    };
    Some(match order {
        Ordering::Equal if has_rest && is_negative => Ordering::Less,
        Ordering::Equal if has_rest => Ordering::Greater,
        order => order,
    })
}

pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let is_known = !matches!(
        op,
        Operator::MatMul
            | Operator::LShift
            | Operator::RShift
            | Operator::And
            | Operator::Or
            | Operator::Xor
    );
    if !is_known || !are_numbers(vm, left, right) {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("calculating with a 'float'"))
}

pub fn unary(_vm: &mut Vm, op: UnaryOperator, _value: Value) -> Result<MaybeValue, Raised> {
    if op == UnaryOperator::Invert {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("calculating with a 'float'"))
}

/// The number modulo 2^61 - 1, as for integers. So `1.0` has the hash of `1`.
pub fn hash(vm: &mut Vm, value: Value) -> Result<i64, Raised> {
    const BITS: u32 = 61;
    const MODULUS: u64 = (1 << BITS) - 1;
    let number = vm.as_float(value).unwrap_or_default();
    if number.is_nan() {
        return Ok(identity_hash(value));
    }
    let hash = if number.is_infinite() {
        314_159
    } else {
        let (mantissa, exponent) = decode(number);
        // 2^61 is 1 here, so multiplying with a power of two rotates 61 bits.
        let shift = exponent.rem_euclid(61).unsigned_abs();
        let high = mantissa.wrapping_shl(shift) & MODULUS;
        let low = mantissa.wrapping_shr(BITS.saturating_sub(shift));
        // Only a mantissa of 61 ones would give the modulus itself.
        (high | low).cast_signed()
    };
    let hash = if number < 0.0 {
        hash.saturating_neg()
    } else {
        hash
    };
    Ok(avoid_minus_one(hash))
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let number = vm.as_float(value).unwrap_or_default();
    vm.heap.alloc_str_ascii(&float_repr(number))
}

pub fn write_repr(vm: &Vm, text: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    text.push(vm, &float_repr(vm.as_float(value).unwrap_or_default()))
}

pub fn format(vm: &mut Vm, value: Value, spec: Value) -> Result<Value, Raised> {
    let text = format_without_spec(vm, value, spec)?;
    text.ok_or_else(|| Raised::not_supported("formatting a 'float'"))
}
