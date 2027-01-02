//! `float`.

use std::cmp::Ordering;

use num_bigint::{BigInt, Sign};

use crate::error::{ErrorKind, Raised};
use crate::format::{FormatSpec, float_repr, format_float, parse_float};
use crate::heap::{Float, TypeId};
use crate::int::round_to_tens;
use crate::native::{Args, NativeSpec, Parameters};
use crate::protocol::{avoid_minus_one, identity_hash};
use crate::types::int::{IntRef, number_text};
use crate::types::str::{TextBuilder, format_without_spec};
use crate::types::{Comparison, Operator, PropertySpec, Special, TypeSpec, UnaryOperator, methods};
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
        &NativeSpec::new("__pow__", POWER, |vm, args| power_method(vm, args, false)),
        &NativeSpec::new("__rpow__", POWER, |vm, args| power_method(vm, args, true)),
        &NativeSpec::new("__divmod__", OTHER, |vm, args| {
            divmod(vm, args.receiver(vm), args.required(vm, 1))
        }),
        &NativeSpec::new("__rdivmod__", OTHER, |vm, args| {
            divmod(vm, args.required(vm, 1), args.receiver(vm))
        }),
        &methods::NEG,
        &methods::POS,
        &NativeSpec::new("__abs__", Parameters::SELF, |vm, args| {
            Ok(Value::float(receiver(vm, args).abs()))
        }),
        &NativeSpec::new(
            "__round__",
            Parameters::positional(&["self", "ndigits"]).optional(1),
            round,
        ),
        &NativeSpec::new("is_integer", Parameters::SELF, |vm, args| {
            let number = receiver(vm, args);
            Ok(Value::bool(number.is_finite() && number.fract() == 0.0))
        }),
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "x"]).optional(1),
        |vm, args| {
            let class = args.class(vm, TypeId::FLOAT)?;
            let value = match args.get(vm, 1) {
                Some(value) => convert(vm, value)?,
                None => 0.0,
            };
            Ok(if class == TypeId::FLOAT {
                Value::float(value)
            } else {
                vm.try_alloc_as(Float { value }, class)?
            })
        },
    )),
    properties: &[
        PropertySpec::new(
            "real",
            |vm, args| Ok(Value::float(receiver(vm, args))),
            None,
        ),
        PropertySpec::new("imag", |_, _| Ok(Value::float(0.0)), None),
    ],
    can_be_base: true,
    missing: "__ceil__ __floor__ __getformat__ __getnewargs__ __trunc__ as_integer_ratio \
              conjugate fromhex hex",
    ..TypeSpec::built_in(TypeId::FLOAT)
};

const OTHER: Parameters = Parameters::positional(&["self", "other"]);

const POWER: Parameters = Parameters::positional(&["self", "other", "modulus"]).optional(1);

fn receiver(vm: &Vm, args: Args) -> f64 {
    vm.as_float(args.receiver(vm)).unwrap_or_default()
}

/// `float(value)`
fn convert(vm: &mut Vm, value: Value) -> Result<f64, Raised> {
    // A subclass of `str` can have these methods.
    if !vm.has_special(value, Special::Float) && !vm.has_special(value, Special::Index) {
        let number = number_text(vm, value).map(|text| parse_float(&text));
        if let Some(number) = number {
            return number.map_or_else(|| Err(no_number(vm, value)), Ok);
        }
    }
    vm.to_float(value)
}

#[cold]
fn no_number(vm: &mut Vm, text: Value) -> Raised {
    let text = match vm.repr(text) {
        Ok(text) => vm.heap.str(text).map_or("", |text| text.as_str()),
        Err(raised) => return raised,
    };
    Raised::value_error(format!("could not convert string to float: {text}"))
}

/// Reads two numbers. Returns `None` if one of the values is something else.
fn numbers(vm: &Vm, left: Value, right: Value) -> Result<Option<(f64, f64)>, Raised> {
    let is_number = |value| vm.as_float(value).is_some() || vm.as_int(value).is_some();
    if !is_number(left) || !is_number(right) {
        return Ok(None);
    }
    let read = |value| {
        vm.as_float(value)
            .map_or_else(|| vm.int_to_float(value), Ok)
    };
    Ok(Some((read(left)?, read(right)?)))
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

/// The integer part of the absolute value, and whether something is left of it. The number
/// must be finite.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "large integers do not overflow, and a float has at most 1024 bits"
)]
fn whole_part(value: f64) -> (BigInt, bool) {
    let (mantissa, exponent) = decode(value);
    let shift = exponent.unsigned_abs();
    if exponent >= 0 {
        return (BigInt::from(mantissa) << shift, false);
    }
    let whole = mantissa.checked_shr(shift).unwrap_or(0);
    let back = whole.checked_shl(shift).unwrap_or(0);
    (BigInt::from(whole), back != mantissa)
}

/// Compares exactly, or returns `None` for `nan`. A conversion of the integer to a float could round it.
fn compare_with_int(float: f64, int: IntRef) -> Option<Ordering> {
    if !float.is_finite() {
        return float.partial_cmp(&0.0);
    }
    if let IntRef::Small(int) = int
        && let Ok(int) = i32::try_from(int)
    {
        return float.partial_cmp(&f64::from(int));
    }
    let (whole, has_rest) = whole_part(float);
    let is_negative = float < 0.0;
    let sign = if is_negative { Sign::Minus } else { Sign::Plus };
    let whole = BigInt::from_biguint(sign, whole.into_parts().1);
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

/// The main loop has a shorter way for some of these in `interpreter/numbers.rs`. The cases
/// in `numbers.py` compare both.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    if matches!(
        op,
        Operator::MatMul
            | Operator::LShift
            | Operator::RShift
            | Operator::And
            | Operator::Or
            | Operator::Xor
    ) {
        return Ok(MaybeValue::NONE);
    }
    let Some((left, right)) = numbers(vm, left, right)? else {
        return Ok(MaybeValue::NONE);
    };
    let result = match op {
        Operator::Add => left + right,
        Operator::Sub => left - right,
        Operator::Mul => left * right,
        Operator::Pow => power(left, right)?,
        _ if right == 0.0 => {
            return Err(division_by_zero(match op {
                Operator::TrueDiv => "float division by zero",
                Operator::FloorDiv => "float floor division by zero",
                _ => "float modulo",
            }));
        }
        Operator::TrueDiv => left / right,
        Operator::FloorDiv => floor_quotient(left, right),
        _ => modulo(left, right),
    };
    Ok(MaybeValue::some(Value::float(result)))
}

#[cold]
fn division_by_zero(message: &str) -> Raised {
    Raised::new(ErrorKind::ZeroDivisionError, message)
}

/// `left // right`. The divisor must not be 0. These are the steps of `CPython`, so that the
/// last bit is the same. The main loop calls this too.
#[inline]
pub fn floor_quotient(left: f64, right: f64) -> f64 {
    let remainder = left % right;
    let mut quotient = (left - remainder) / right;
    if remainder != 0.0 && (right < 0.0) != (remainder < 0.0) {
        quotient -= 1.0;
    }
    if quotient == 0.0 {
        return 0.0_f64.copysign(left / right);
    }
    let floor = quotient.floor();
    if quotient - floor > 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// `left % right`, which has the sign of `right`. The rules are those of [`floor_quotient`].
#[inline]
pub fn modulo(left: f64, right: f64) -> f64 {
    let remainder = left % right;
    if remainder == 0.0 {
        0.0_f64.copysign(right)
    } else if (right < 0.0) != (remainder < 0.0) {
        remainder + right
    } else {
        remainder
    }
}

/// `divmod(left, right)`
fn divmod(vm: &Vm, left: Value, right: Value) -> Result<Value, Raised> {
    let Some((left, right)) = numbers(vm, left, right)? else {
        return Ok(Value::NOT_IMPLEMENTED);
    };
    if right == 0.0 {
        return Err(division_by_zero("float divmod()"));
    }
    let (quotient, remainder) = (floor_quotient(left, right), modulo(left, right));
    vm.heap
        .alloc_tuple(&[Value::float(quotient), Value::float(remainder)])
}

/// `base ** exponent`
///
/// The special numbers follow `CPython` and are the same everywhere. The rest is `powf`,
/// which calls the `pow` of the platform, as `CPython` does. So the last bit can differ
/// between platforms, and Rust does not promise it either.
#[allow(clippy::float_cmp, reason = "only exactly 1 and -1 are special")]
pub fn power(base: f64, exponent: f64) -> Result<f64, Raised> {
    let is_whole = exponent.fract() == 0.0;
    let is_odd = is_whole && exponent % 2.0 != 0.0;
    if exponent == 0.0 || base == 1.0 {
        return Ok(1.0);
    }
    if base.is_nan() || exponent.is_nan() {
        return Ok(f64::NAN);
    }
    if exponent.is_infinite() {
        let base = base.abs();
        return Ok(if base == 1.0 {
            1.0
        } else if (exponent > 0.0) == (base > 1.0) {
            f64::INFINITY
        } else {
            0.0
        });
    }
    if base == 0.0 && exponent < 0.0 {
        return Err(division_by_zero("0.0 cannot be raised to a negative power"));
    }
    if base == 0.0 || base.is_infinite() {
        let size = if (base == 0.0) == (exponent > 0.0) {
            0.0
        } else {
            f64::INFINITY
        };
        return Ok(if is_odd { size.copysign(base) } else { size });
    }
    if base < 0.0 && !is_whole {
        return Err(Raised::not_supported("a complex result of '**'"));
    }
    let size = if base == -1.0 {
        1.0
    } else {
        base.abs().powf(exponent)
    };
    if size.is_infinite() {
        // `CPython` shows the error of the platform.
        let message = if cfg!(any(target_vendor = "apple", windows)) {
            "(34, 'Result too large')"
        } else {
            "(34, 'Numerical result out of range')"
        };
        return Err(Raised::new(ErrorKind::OverflowError, message));
    }
    Ok(if is_odd && base < 0.0 { -size } else { size })
}

/// `__pow__` and `__rpow__`. They have a third argument, but it must be `None`.
fn power_method(vm: &mut Vm, args: Args, is_reflected: bool) -> Result<Value, Raised> {
    if args
        .get(vm, 2)
        .is_some_and(|modulus| modulus != Value::NONE)
    {
        return Err(Raised::type_error(
            "pow() 3rd argument not allowed unless all arguments are integers",
        ));
    }
    let method = if is_reflected {
        &methods::RPOW
    } else {
        &methods::POW
    };
    (method.code)(vm, args)
}

/// `float.__round__(ndigits=None)`. Without digits, the result is an integer.
fn round(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let number = receiver(vm, args);
    let Some(digits) = args.get(vm, 1).filter(|&digits| digits != Value::NONE) else {
        return vm.float_to_int(number.round_ties_even());
    };
    let digits = vm.index(digits)?;
    let digits = match vm.as_int(digits) {
        Some(IntRef::Small(digits)) => digits,
        Some(digits) if digits.is_negative() => i64::MIN,
        _ => i64::MAX,
    };
    // No float has a digit after the 323rd that matters, and none has 309 before the point.
    if !number.is_finite() || digits > 323 {
        return Ok(Value::float(number));
    }
    if digits < -308 {
        return Ok(Value::float(0.0_f64.copysign(number)));
    }
    let rounded = if let Ok(digits) = usize::try_from(digits) {
        // Rust writes and reads the digits exactly.
        format!("{:.digits$}", number.abs()).parse().ok()
    } else {
        let (whole, has_rest) = whole_part(number);
        let whole = round_to_tens(vm, &whole, has_rest, digits.unsigned_abs())?;
        vm.int_to_float(vm.try_big_int(whole)?).ok()
    };
    let rounded = rounded.ok_or_else(|| {
        let message = "rounded value too large to represent";
        Raised::new(ErrorKind::OverflowError, message)
    })?;
    Ok(Value::float(rounded.copysign(number)))
}

pub fn unary(vm: &mut Vm, op: UnaryOperator, value: Value) -> Result<MaybeValue, Raised> {
    let Some(number) = vm.as_float(value) else {
        return Ok(MaybeValue::NONE);
    };
    Ok(MaybeValue::some(Value::float(match op {
        UnaryOperator::Neg => -number,
        UnaryOperator::Pos => number,
        UnaryOperator::Invert => return Ok(MaybeValue::NONE),
    })))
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
    if let Some(text) = format_without_spec(vm, value, spec)? {
        return Ok(text);
    }
    let text = vm.heap.str(spec).map_or("", |spec| spec.as_str());
    let spec = FormatSpec::parse(text)?;
    let number = vm.as_float(value).unwrap_or_default();
    let text = format_float(number, &spec, vm.type_name(value))?;
    vm.heap.alloc_str(&text)
}
