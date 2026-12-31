//! Numbers and `bytes`: what programs in `tests/cases` cannot show, or not as well.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "a test fails if its numbers get too large"
)]

use std::time::{Duration, Instant};

use num_bigint::BigInt;

use super::types_values::compare_with_cpython;
use super::*;
use crate::error::ErrorKind;
use crate::heap::Bytes;
use crate::types::testing::Random;
use crate::types::{Comparison, Operator, UnaryOperator};

const OPERATORS: [Operator; 7] = [
    Operator::Add,
    Operator::Sub,
    Operator::Mul,
    Operator::TrueDiv,
    Operator::FloorDiv,
    Operator::Mod,
    Operator::Pow,
];

const COMPARISONS: [Comparison; 6] = [
    Comparison::Eq,
    Comparison::Ne,
    Comparison::Lt,
    Comparison::Le,
    Comparison::Gt,
    Comparison::Ge,
];

fn big(vm: &Vm, digits: &str) -> Value {
    vm.big_int(digits.parse().unwrap())
}

fn bytes(vm: &Vm, data: &[u8]) -> Value {
    vm.heap.alloc(Bytes { data: data.into() })
}

/// Remove a line here when the engine supports it.
#[test]
fn missing_features_say_so() {
    let (mut vm, _) = new_vm(false);
    let (minus_one, half) = (int(-1), Value::float(0.5));
    let data = bytes(&vm, b"%d");
    let truncate = method(&vm, native!("__trunc__", ANY, |_, _| Ok(int(2))));
    let truncate = object(&mut vm, &[("__trunc__", truncate)]);
    let to_int = vm.type_value(TypeId::INT);
    let cases = [
        (
            vm.binary(Operator::Pow, minus_one, half),
            "a complex result of '**'",
        ),
        (
            vm.binary(Operator::Mod, data, int(1)),
            "the operator '%' of 'bytes'",
        ),
        (
            vm.call(to_int, &[truncate]),
            "'int' of an object with '__trunc__'",
        ),
    ];
    for (result, feature) in cases {
        assert_eq!(result, Err(Raised::not_supported(feature)));
    }
}

/// These would need gigabytes or minutes. `CPython` really computes some of them, so the
/// results are not compared.
#[test]
fn numbers_that_are_too_large_raise_at_once() {
    let (mut vm, _) = new_vm(false);
    let large = big(&vm, &format!("1{}", "0".repeat(400)));
    let two_pow_40 = int(1 << 40);
    let trillion = int(1_000_000_000_000);
    let data = bytes(&vm, b"ab");
    let start = Instant::now();
    for (left, op, right) in [
        (int(1), Operator::LShift, two_pow_40),
        (int(1), Operator::LShift, trillion),
        (int(-3), Operator::LShift, large),
        (large, Operator::LShift, int(1 << 30)),
        (int(10), Operator::Pow, int(1_000_000_000)),
        (int(10), Operator::Pow, int(10_000_000_000)),
        (int(2), Operator::Pow, int(1 << 30)),
        (int(-6), Operator::Pow, large),
        (large, Operator::Pow, large),
        (data, Operator::Mul, trillion),
        (trillion, Operator::Mul, data),
    ] {
        let error = vm.binary(op, left, right).unwrap_err();
        assert_eq!(error.kind, ErrorKind::MemoryError, "{op:?}");
    }
    // Nothing has to be computed for these.
    for (left, op, right, expected) in [
        (int(0), Operator::LShift, large, 0),
        (int(5), Operator::RShift, large, 0),
        (int(-5), Operator::RShift, large, -1),
        (int(1), Operator::Pow, large, 1),
        (int(-1), Operator::Pow, large, 1),
        (int(0), Operator::Pow, large, 0),
    ] {
        assert_eq!(vm.binary(op, left, right), Ok(int(expected)), "{op:?}");
    }
    let to_bytes = vm.type_value(TypeId::BYTES);
    let error = vm.call(to_bytes, &[trillion]).unwrap_err();
    assert_eq!(error.kind, ErrorKind::MemoryError);
    // Miri needs longer for everything.
    assert!(cfg!(miri) || start.elapsed() < Duration::from_secs(1));
}

/// The largest result of a power of two that is allowed does not take long.
#[test]
#[cfg_attr(miri, ignore = "it is slow and uses no unsafe code")]
fn large_powers_of_two_are_shifts() {
    let (mut vm, _) = new_vm(false);
    let exponent = 10_000_000;
    let power = vm.binary(Operator::Pow, int(2), int(exponent)).unwrap();
    let shifted = vm.binary(Operator::LShift, int(1), int(exponent)).unwrap();
    let is_equal = vm.compare(Comparison::Eq, power, shifted);
    assert_eq!(is_equal, Ok(Value::TRUE));
    let bits = vm.heap.get::<BigInt>(power).unwrap().bits();
    assert_eq!(bits, 10_000_001);
}

/// A float as a value and as Python code.
fn float(number: f64) -> (Value, String) {
    let python = if number.is_finite() {
        format!("{number:?}")
    } else {
        format!("float('{number}')")
    };
    (Value::float(number), python)
}

/// A float or an integer, often one where rounding or a limit matters.
fn number(vm: &Vm, random: &mut Random) -> (Value, String) {
    let special = [
        0.0,
        -0.0,
        0.5,
        1.0,
        -1.0,
        2.5,
        1e16,
        9_007_199_254_740_993.0,
        1e300,
        -1e308,
        5e-324,
        2.2e-308,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    match random.below(8) {
        0 | 1 => {
            let index = usize::try_from(random.below(16)).unwrap();
            float(special[index])
        }
        // Every pattern of bits is a float.
        2 => float(f64::from_bits(random.next())),
        3 | 4 => {
            let number = i32::try_from(random.below(20_001)).unwrap();
            float((f64::from(number) - 10_000.0) / 64.0)
        }
        5 => {
            let small = i64::try_from(random.below(41)).unwrap() - 20;
            (int(small), small.to_string())
        }
        6 => {
            let digits = random.integer();
            (big(vm, &digits), digits)
        }
        _ => {
            // Some of these do not fit into a float.
            let count = 300 + random.below(20);
            let digits = random.digits(count);
            (big(vm, &digits), digits)
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn random_float_arithmetic_matches_cpython() {
    let (mut vm, _) = new_vm(false);
    let mut random = Random(14);
    let mut cases = Vec::new();
    for round in 0..4_000 {
        let (left, left_text) = number(&vm, &mut random);
        let (right, right_text) = number(&vm, &mut random);
        if vm.as_float(left).is_none() && vm.as_float(right).is_none() {
            continue;
        }
        let op = OPERATORS[round % OPERATORS.len()];
        // The symbol of the power is `** or pow()`.
        let symbol = op.symbol().split(' ').next().unwrap();
        let expression = format!("({left_text}) {symbol} ({right_text})");
        let result = vm.binary(op, left, right);
        cases.push((expression, result));
        let op = COMPARISONS[round % COMPARISONS.len()];
        let expression = format!("({left_text}) {} ({right_text})", op.symbol());
        let result = vm.compare(op, left, right);
        cases.push((expression, result));
    }
    assert!(cases.len() > 5_000);
    let skipped = compare_with_cpython(&mut vm, cases);
    // These have complex results.
    assert!((1..100).contains(&skipped), "{skipped}");
}

/// The quotient must be the float that is closest to the exact result.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn quotients_of_large_integers_match_cpython() {
    let (mut vm, _) = new_vm(false);
    let mut random = Random(400);
    let mut texts = Vec::new();
    for _ in 0..1_000 {
        let (left, right) = (1 + random.below(400), 1 + random.below(400));
        texts.push((random.digits(left), random.digits(right)));
    }
    // The result is in the middle of two floats, or very close to it. The last ones are
    // around the smallest and the largest float.
    for exponent in [0_u32, 10, 100, 900] {
        for change in [-1_i64, 0, 1] {
            for odd in [1_i64, 3] {
                let half: BigInt = (BigInt::from((1_i64 << 53) + odd) << exponent) + change;
                texts.push((half.to_string(), (BigInt::from(1) << exponent).to_string()));
            }
        }
    }
    for exponent in 1070..1080_u32 {
        let divisor = BigInt::from(1) << exponent;
        for number in [1, 2, 3, 5, 7] {
            texts.push((number.to_string(), divisor.to_string()));
        }
    }
    let limit = (BigInt::from(1) << 1024_u32) - (BigInt::from(1) << 970_u32);
    for change in [-1_i64, 0, 1] {
        let number: BigInt = &limit + change;
        let triple: BigInt = &number * 3;
        texts.push((number.to_string(), "1".to_owned()));
        texts.push((triple.to_string(), "-3".to_owned()));
    }
    let mut cases = Vec::new();
    for (left, right) in texts {
        let result = vm.binary(Operator::TrueDiv, big(&vm, &left), big(&vm, &right));
        cases.push((format!("({left}) / ({right})"), result));
    }
    assert_eq!(compare_with_cpython(&mut vm, cases), 0);
}

/// Subclasses can live on the heap, but the results have the built-in type.
#[test]
fn operators_of_subclasses_give_built_in_types() {
    let (mut vm, _) = new_vm(false);
    let types = [TypeId::INT, TypeId::FLOAT, TypeId::BYTES];
    let sources = [int(3), Value::float(1.5), bytes(&vm, b"ab")];
    let mut own = Vec::new();
    for (id, source) in types.into_iter().zip(sources) {
        let class = class(&mut vm, "Own", id, &[]);
        let class = vm.type_value(class);
        own.push(vm.call(class, &[source]).unwrap());
    }
    let [number, real, data] = own[..] else {
        panic!("there are three values");
    };
    let results = [
        (vm.unary(UnaryOperator::Pos, number), TypeId::INT),
        (vm.binary(Operator::Add, number, int(0)), TypeId::INT),
        (vm.binary(Operator::Mul, number, real), TypeId::FLOAT),
        (vm.unary(UnaryOperator::Pos, real), TypeId::FLOAT),
        (vm.binary(Operator::Add, data, data), TypeId::BYTES),
        (vm.binary(Operator::Mul, data, number), TypeId::BYTES),
    ];
    for (result, expected) in results {
        assert_eq!(vm.heap.type_of(result.unwrap()), expected);
    }
}

/// Large numbers and long texts take seconds or minutes, and a time limit must work there.
#[test]
fn a_stop_request_ends_long_calculations() {
    let (mut vm, _) = new_vm(false);
    let mut random = Random(9);
    // The pieces are small in tests, so both are large numbers.
    let [long, short] = [700, 350].map(|count| big(&vm, &random.digits(count)));
    let data = bytes(&vm, &b"ab".repeat(50));
    let part = bytes(&vm, b"b");
    let half = int(-200);
    let binary = [
        Operator::Mul,
        Operator::TrueDiv,
        Operator::FloorDiv,
        Operator::Mod,
        Operator::Pow,
    ];
    let methods: [(&str, Value, Vec<Value>); 7] = [
        ("__divmod__", long, vec![short]),
        ("__round__", long, vec![half]),
        ("__pow__", int(3), vec![int(100), int(7)]),
        ("__pow__", int(3), vec![int(-1), short]),
        ("find", data, vec![part]),
        ("split", data, vec![part]),
        ("replace", data, vec![part, data]),
    ];
    for is_stopped in [false, true] {
        for op in binary {
            let right = if op == Operator::Pow { int(4) } else { short };
            if is_stopped {
                vm.interrupt().request_stop();
            }
            let result = vm.binary(op, long, right);
            assert_eq!(result == Err(Raised::Stopped), is_stopped, "{op:?}");
            assert_eq!(vm.take_stop_request(), is_stopped);
        }
        for (name, receiver, arguments) in &methods {
            let method = vm.intern(name);
            let method = vm.get_attr(*receiver, method).unwrap();
            if is_stopped {
                vm.interrupt().request_stop();
            }
            let result = vm.call(method, arguments);
            assert_eq!(result == Err(Raised::Stopped), is_stopped, "{name}");
            assert_eq!(vm.take_stop_request(), is_stopped);
        }
    }
}
