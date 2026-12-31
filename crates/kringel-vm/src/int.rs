//! Python integers, which have no size limit.
//!
//! A number that fits is stored as a small integer, and only larger ones become
//! objects on the heap. `bool` is a subclass of `int`, so everything here also
//! accepts `True` as 1 and `False` as 0.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "the i128 results of two i64 operands cannot overflow, and big integers grow"
)]

use std::borrow::Cow;
use std::cmp::Ordering;

use num_bigint::{BigInt, Sign};

use crate::error::{ErrorKind, Raised};
use crate::heap::Heap;
use crate::types::{BinaryOp, TypeTable};
use crate::value::{MaybeValue, Value};

/// `CPython` refuses to write longer numbers, because that takes too long.
const MAX_STRING_DIGITS: usize = 4300;

/// The size of the largest number with [`MAX_STRING_DIGITS`] digits, in bits.
const MAX_STRING_BITS: u64 = 14_285;

/// An operand.
enum Int<'heap> {
    /// Any number that fits, even if it is too large for a small integer.
    Small(i64),
    /// A number that does not fit into an `i64`.
    Big(&'heap BigInt),
}

impl<'heap> Int<'heap> {
    /// Returns `None` if `value` is not an integer.
    fn read(heap: &'heap Heap, value: Value) -> Option<Self> {
        if let Some(number) = value.as_small_int() {
            return Some(Self::Small(number));
        }
        if let Some(number) = heap.get::<BigInt>(value) {
            return Some(i64::try_from(number).map_or(Self::Big(number), Self::Small));
        }
        match value {
            Value::FALSE => Some(Self::Small(0)),
            Value::TRUE => Some(Self::Small(1)),
            _ => None,
        }
    }

    fn to_big(&self) -> Cow<'heap, BigInt> {
        match *self {
            Self::Small(number) => Cow::Owned(number.into()),
            Self::Big(number) => Cow::Borrowed(number),
        }
    }

    const fn is_zero(&self) -> bool {
        matches!(self, Self::Small(0))
    }

    fn is_negative(&self) -> bool {
        match self {
            Self::Small(number) => *number < 0,
            Self::Big(number) => number.sign() == Sign::Minus,
        }
    }

    fn is_even(&self) -> bool {
        match self {
            Self::Small(number) => number % 2 == 0,
            Self::Big(number) => !number.bit(0),
        }
    }

    fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Small(left), Self::Small(right)) => left.cmp(right),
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
        &self,
        other: &Self,
        small: fn(i128, i128) -> i128,
        big: fn(&BigInt, &BigInt) -> BigInt,
    ) -> Number {
        match (self, other) {
            (&Self::Small(left), &Self::Small(right)) => {
                Number::Small(small(left.into(), right.into()))
            }
            _ => Number::Big(big(&self.to_big(), &other.to_big())),
        }
    }
}

/// Operators for two small integers, which the interpreter tries first.
///
/// `None` means that [`binary`](crate::types::binary) must decide, because an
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
    fn store(self, heap: &Heap) -> Value {
        let small = match &self {
            Self::Small(number) => i64::try_from(*number).ok(),
            Self::Big(number) => i64::try_from(number).ok(),
        };
        small.and_then(Value::small_int).unwrap_or_else(|| {
            heap.alloc(match self {
                Self::Small(number) => number.into(),
                Self::Big(number) => number,
            })
        })
    }
}

/// The operators of `int` and `bool`.
pub fn int_slot(
    heap: &mut Heap,
    op: BinaryOp,
    left: Value,
    right: Value,
) -> Result<MaybeValue, Raised> {
    let (Some(left), Some(right)) = (Int::read(heap, left), Int::read(heap, right)) else {
        return Ok(MaybeValue::NONE);
    };
    let compare = |expected: fn(Ordering) -> bool| {
        let result = expected(left.compare(&right));
        Ok(MaybeValue::some(Value::bool(result)))
    };
    let number = match op {
        BinaryOp::Eq => return compare(Ordering::is_eq),
        BinaryOp::Ne => return compare(Ordering::is_ne),
        BinaryOp::Lt => return compare(Ordering::is_lt),
        BinaryOp::Le => return compare(Ordering::is_le),
        BinaryOp::Gt => return compare(Ordering::is_gt),
        BinaryOp::Ge => return compare(Ordering::is_ge),
        BinaryOp::Add => left.calculate(&right, |a, b| a + b, |a, b| a + b),
        BinaryOp::Sub => left.calculate(&right, |a, b| a - b, |a, b| a - b),
        BinaryOp::Mul => left.calculate(&right, |a, b| a * b, |a, b| a * b),
        BinaryOp::FloorDiv if right.is_zero() => {
            return Err(Raised::new(
                ErrorKind::ZeroDivisionError,
                "integer division or modulo by zero",
            ));
        }
        BinaryOp::FloorDiv => left.calculate(
            &right,
            |a, b| floor_divide(a, b).0,
            |a, b| floor_divide_big(a, b).0,
        ),
        BinaryOp::Mod if right.is_zero() => {
            return Err(Raised::new(
                ErrorKind::ZeroDivisionError,
                "integer modulo by zero",
            ));
        }
        BinaryOp::Mod => left.calculate(
            &right,
            |a, b| floor_divide(a, b).1,
            |a, b| floor_divide_big(a, b).1,
        ),
        BinaryOp::Pow => power(&left, &right)?,
    };
    Ok(MaybeValue::some(number.store(heap)))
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

/// Like [`floor_divide`], for big integers.
fn floor_divide_big(left: &BigInt, right: &BigInt) -> (BigInt, BigInt) {
    let quotient = left / right;
    // This is faster than a second division.
    let remainder = left - &quotient * right;
    if remainder.sign() != Sign::NoSign && remainder.sign() != right.sign() {
        (quotient - 1, remainder + right)
    } else {
        (quotient, remainder)
    }
}

fn power(base: &Int<'_>, exponent: &Int<'_>) -> Result<Number, Raised> {
    if exponent.is_negative() {
        return Err(if base.is_zero() {
            Raised::new(
                ErrorKind::ZeroDivisionError,
                "0.0 cannot be raised to a negative power",
            )
        } else {
            Raised::new(
                ErrorKind::NotImplementedError,
                "float results are not supported yet",
            )
        });
    }
    // These bases have a result for every exponent, however large it is.
    match base {
        Int::Small(0) => return Ok(Number::Small(i128::from(exponent.is_zero()))),
        Int::Small(1) => return Ok(Number::Small(1)),
        Int::Small(-1) => return Ok(Number::Small(if exponent.is_even() { 1 } else { -1 })),
        _ => {}
    }
    let small_exponent = match exponent {
        Int::Small(number) => u32::try_from(*number).ok(),
        Int::Big(_) => None,
    };
    // CPython calculates until its memory is full. The result would have more
    // than 500 MB.
    let exponent = small_exponent
        .ok_or_else(|| Raised::new(ErrorKind::ValueError, "the exponent is too large"))?;
    Ok(Number::Big(base.to_big().pow(exponent)))
}

/// Evaluates `-value`.
pub fn negate(types: &TypeTable, heap: &Heap, value: Value) -> Result<Value, Raised> {
    let number = match Int::read(heap, value) {
        Some(Int::Small(number)) => Number::Small(-i128::from(number)),
        Some(Int::Big(number)) => Number::Big(-number),
        None => {
            let name = &types.get(heap.type_of(value)).name;
            return Err(Raised::new(
                ErrorKind::TypeError,
                format!("bad operand type for unary -: '{name}'"),
            ));
        }
    };
    Ok(number.store(heap))
}

/// Whether `value` is an integer other than 0.
pub fn is_nonzero_int(heap: &Heap, value: Value) -> bool {
    Int::read(heap, value).is_some_and(|number| !number.is_zero())
}

/// Writes an integer in decimal. A `bool` becomes `1` or `0`.
pub fn int_to_string(heap: &Heap, value: Value) -> Result<String, Raised> {
    let number = match Int::read(heap, value) {
        Some(Int::Small(number)) => return Ok(number.to_string()),
        Some(Int::Big(number)) => number,
        None => return Err(Raised::new(ErrorKind::TypeError, "an integer is required")),
    };
    // The time to convert a number grows with the square of its size, so check
    // the size first. A number of exactly this size can have one digit too many.
    if number.bits() <= MAX_STRING_BITS {
        let text = number.to_string();
        if text.trim_start_matches('-').len() <= MAX_STRING_DIGITS {
            return Ok(text);
        }
    }
    Err(Raised::new(
        ErrorKind::ValueError,
        format!(
            "Exceeds the limit ({MAX_STRING_DIGITS} digits) for integer string conversion; \
             use sys.set_int_max_str_digits() to increase the limit"
        ),
    ))
}

/// Reads hexadecimal digits with an optional `-`, of any length.
///
/// The caller must check the format, as the loader of compiled programs does.
/// Other text gives 0.
pub fn parse_int(heap: &Heap, digits: &str) -> Value {
    let number = BigInt::parse_bytes(digits.as_bytes(), 16);
    debug_assert!(number.is_some(), "{digits:?} is not an integer");
    Number::Big(number.unwrap_or_default()).store(heap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::binary;
    use crate::types::testing::{ALL_OPS, Sandbox, cpython, expression};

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
        let mut sandbox = Sandbox::new();
        let types = &sandbox.types;
        let heap = &mut sandbox.heap;
        let mut fast_results = 0;
        for left in numbers {
            let left_value = Value::small_int(left).unwrap();
            if let Some(result) = small::negate(left_value) {
                assert_eq!(Ok(result), negate(types, heap, left_value), "-({left})");
            } else {
                assert_eq!(left, -LIMIT);
            }
            for right in numbers {
                let right_value = Value::small_int(right).unwrap();
                for op in ALL_OPS {
                    // These powers are too large to compute here.
                    if op == BinaryOp::Pow && right > 100 {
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
                    };
                    let slow = binary(types, heap, op, left_value, right_value);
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
        let mut sandbox = Sandbox::new();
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
        let mut sandbox = Sandbox::new();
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
                "2",
                BinaryOp::Pow,
                "-1",
                "NotImplementedError: float results are not supported yet",
            ),
            (
                "1",
                BinaryOp::Pow,
                "-1",
                "NotImplementedError: float results are not supported yet",
            ),
        ] {
            assert_eq!(sandbox.binary(left, op, right), expected);
        }
    }

    #[test]
    fn huge_exponents_do_not_panic() {
        const ODD: &str = "1267650600228229401496703205377";
        let mut sandbox = Sandbox::new();
        for (base, exponent, expected) in [
            ("0", TWO_POW_100, "0"),
            ("1", TWO_POW_100, "1"),
            ("-1", TWO_POW_100, "1"),
            ("-1", ODD, "-1"),
            ("-1", "4294967296", "1"),
            ("-1", "4294967297", "-1"),
            ("2", "4294967296", "ValueError: the exponent is too large"),
            ("-2", TWO_POW_100, "ValueError: the exponent is too large"),
            (TWO_POW_100, ODD, "ValueError: the exponent is too large"),
        ] {
            assert_eq!(
                sandbox.binary(base, BinaryOp::Pow, exponent),
                expected,
                "{base} ** {exponent}"
            );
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
            (
                "None",
                "TypeError: bad operand type for unary -: 'NoneType'",
            ),
            ("'a'", "TypeError: bad operand type for unary -: 'str'"),
        ] {
            assert_eq!(sandbox.negate(operand), expected);
        }
    }

    #[test]
    fn a_number_that_fits_is_always_a_small_int() {
        let mut sandbox = Sandbox::new();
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
        let types = &sandbox.types;
        let heap = &mut sandbox.heap;
        let big = binary(types, heap, BinaryOp::Add, largest, one).unwrap();
        assert!(big.is_heap());
        let back = binary(types, heap, BinaryOp::Sub, big, one);
        assert_eq!(back, Ok(largest));
        // `-(2 ** 47)` fits, although `2 ** 47` does not.
        assert!(negate(types, heap, big).unwrap().as_small_int().is_some());
        let zero = binary(types, heap, BinaryOp::Sub, big, big);
        assert_eq!(zero, Ok(Value::small_int(0).unwrap()));
    }

    #[test]
    fn equal_numbers_are_equal_in_every_representation() {
        let mut sandbox = Sandbox::new();
        let small = sandbox.value("1");
        let object = sandbox.heap.alloc(BigInt::from(1));
        for (left, right) in [(small, object), (object, small), (Value::TRUE, object)] {
            for (op, expected) in [
                (BinaryOp::Eq, Value::TRUE),
                (BinaryOp::Ne, Value::FALSE),
                (BinaryOp::Lt, Value::FALSE),
                (BinaryOp::Le, Value::TRUE),
            ] {
                let result = binary(&sandbox.types, &mut sandbox.heap, op, left, right);
                assert_eq!(result, Ok(expected));
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "it takes over a minute and uses no unsafe code")]
    fn strings_have_at_most_4300_digits() {
        const LIMIT: &str = "ValueError: Exceeds the limit (4300 digits) for integer string \
                             conversion; use sys.set_int_max_str_digits() to increase the limit";
        let mut sandbox = Sandbox::new();
        let nines = "9".repeat(4300);
        // The smallest number with 4,301 digits has as many bits as `nines`, and
        // the others have more.
        let one_more = format!("1{}", "0".repeat(4300));
        let more_bits = "9".repeat(4301);
        for sign in ["", "-"] {
            let largest = format!("{sign}{nines}");
            let value = sandbox.value(&largest);
            assert_eq!(int_to_string(&sandbox.heap, value), Ok(largest));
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
            let error = int_to_string(&sandbox.heap, value).unwrap_err();
            assert_eq!(error.kind, ErrorKind::TypeError);
        }
    }

    /// The splitmix64 generator, which is enough for test data.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut bits = self.0;
            bits = (bits ^ (bits >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            bits = (bits ^ (bits >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            bits ^ (bits >> 31)
        }

        fn below(&mut self, limit: u64) -> u64 {
            self.next() % limit
        }

        fn operand(&mut self) -> String {
            let center: i128 = match self.below(8) {
                0 | 1 => 0,
                2 => 1 << 47,
                3 => -(1 << 47),
                4 => 1 << 63,
                5 => -(1 << 63),
                _ => {
                    let sign = if self.below(2) == 0 { "" } else { "-" };
                    let first = self.below(9) + 1;
                    let rest: String = (0..39).map(|_| self.below(10).to_string()).collect();
                    return format!("{sign}{first}{rest}");
                }
            };
            (center + i128::from(self.below(21)) - 10).to_string()
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn random_arithmetic_matches_cpython() {
        let mut random = Random(20_261_231);
        let mut sandbox = Sandbox::new();
        let mut expressions = Vec::new();
        let mut results = Vec::new();
        for op in ALL_OPS.into_iter().cycle().take(2_000) {
            let left = random.operand();
            let right = if op == BinaryOp::Pow {
                // This keeps every result below 4,300 digits.
                random.below(100).to_string()
            } else {
                random.operand()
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
