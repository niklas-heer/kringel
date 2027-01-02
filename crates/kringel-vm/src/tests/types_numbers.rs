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
use crate::types::{Comparison, Operator, UnaryOperator, dict};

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
        assert!(vm.is_error(&error, ErrorKind::MemoryError), "{op:?}");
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
    assert!(vm.is_error(&error, ErrorKind::MemoryError));
    // `bytes.replace` must check the memory limit before allocating the result.
    let many_a = bytes(&vm, &b"a".repeat(5_000));
    let one_a = bytes(&vm, b"a");
    let empty_b = bytes(&vm, b"");
    let one_mb = bytes(&vm, &b"b".repeat(1 << 20));
    let replace_sym = vm.intern("replace").unwrap();
    let replace = vm.get_attr(many_a, replace_sym).unwrap();
    for needle in [one_a, empty_b] {
        let error = vm.call(replace, &[needle, one_mb]).unwrap_err();
        assert!(vm.is_error(&error, ErrorKind::MemoryError));
    }
    // Miri needs longer for everything.
    assert!(cfg!(miri) || start.elapsed() < Duration::from_secs(1));
}

#[test]
fn unchanged_bytes_replace_is_not_copied() {
    let (mut vm, _) = new_vm(false);
    let sample = bytes(&vm, b"hello world");
    let missing = bytes(&vm, b"z");
    let h = bytes(&vm, b"h");
    let x = bytes(&vm, b"x");
    let empty = bytes(&vm, b"");
    let longer = bytes(&vm, b"longer than sample bytes");
    let replace_sym = vm.intern("replace").unwrap();
    let replace = vm.get_attr(sample, replace_sym).unwrap();
    for arguments in [
        vec![missing, x],
        vec![h, x, int(0)],
        vec![empty, empty],
        vec![longer, x],
    ] {
        assert_eq!(vm.call(replace, &arguments), Ok(sample));
    }
    let sub = class(&mut vm, "OwnBytes", TypeId::BYTES, &[]);
    let sub_cls = vm.type_value(sub);
    let sub_val = vm.call(sub_cls, &[sample]).unwrap();
    let sub_replace = vm.get_attr(sub_val, replace_sym).unwrap();
    let plain = vm.call(sub_replace, &[missing, x]).unwrap();
    assert_eq!(vm.heap.type_of(plain), TypeId::BYTES);
    assert_at_rest(&vm);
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
    // The pieces are small in tests, so the first two are large numbers. The others are not,
    // but a program can use many of them without a loop.
    let [long, short, medium, other] =
        [700, 350, 80, 40].map(|count| big(&vm, &random.digits(count)));
    let data = bytes(&vm, &b"ab".repeat(50));
    let long_bytes = bytes(&vm, &b"ab".repeat(300));
    let part = bytes(&vm, b"b");
    let pair = bytes(&vm, b"ab");
    let empty_bytes = bytes(&vm, b"");
    let binary = [
        Operator::Add,
        Operator::Sub,
        Operator::Mul,
        Operator::TrueDiv,
        Operator::FloorDiv,
        Operator::Mod,
        Operator::Pow,
        Operator::LShift,
        Operator::RShift,
        Operator::And,
    ];
    let [ones, nines] = ["1", "9"].map(|digit| text(&vm, &digit.repeat(5_000)));
    let [b, o, x] = ["b", "+_o", "#x"].map(|spec| text(&vm, spec));
    let big_endian = text(&vm, "big");
    let to_int = vm.type_value(TypeId::INT);
    let methods: Vec<(&str, Value, Vec<Value>)> = vec![
        ("__divmod__", long, vec![short]),
        ("__divmod__", medium, vec![other]),
        ("__round__", long, vec![int(-200)]),
        ("__pow__", int(3), vec![int(100), int(7)]),
        ("__pow__", int(3), vec![int(-1), short]),
        ("__neg__", medium, vec![]),
        ("__format__", long, vec![b]),
        ("__format__", long, vec![o]),
        ("__format__", long, vec![x]),
        ("to_bytes", int(5), vec![int(1000), big_endian]),
        ("from_bytes", to_int, vec![data]),
        ("__call__", to_int, vec![ones, int(2)]),
        ("__call__", to_int, vec![nines]),
        ("find", data, vec![part]),
        ("split", data, vec![part]),
        ("replace", data, vec![part, data]),
        ("replace", long_bytes, vec![pair, part]),
        ("replace", long_bytes, vec![empty_bytes, part]),
    ];
    for is_stopped in [false, true] {
        for (left, right) in [(long, short), (medium, other)] {
            for op in binary {
                let is_count = matches!(op, Operator::Pow | Operator::LShift | Operator::RShift);
                let right = if is_count { int(4) } else { right };
                if is_stopped {
                    vm.interrupt().request_stop();
                }
                let result = vm.binary(op, left, right);
                assert_eq!(result == Err(Raised::Stopped), is_stopped, "{op:?}");
                assert_eq!(vm.take_stop_request(), is_stopped);
            }
        }
        for (name, receiver, arguments) in &methods {
            let symbol = vm.intern(name).unwrap();
            let method = if *name == "__call__" {
                *receiver
            } else {
                vm.get_attr(*receiver, symbol).unwrap()
            };
            if is_stopped {
                vm.interrupt().request_stop();
            }
            let result = vm.call(method, arguments);
            assert_eq!(result == Err(Raised::Stopped), is_stopped, "{name}");
            assert_eq!(vm.take_stop_request(), is_stopped);
        }
    }
}

/// The limit for the size is lower in tests.
#[test]
#[cfg_attr(miri, ignore = "it is slow and uses no unsafe code")]
fn reading_a_number_that_is_too_large_raises_at_once() {
    let (mut vm, _) = new_vm(false);
    let to_int = vm.type_value(TypeId::INT);
    let from_bytes = vm.intern("from_bytes").unwrap();
    let from_bytes = vm.get_attr(to_int, from_bytes).unwrap();
    let limit = 1 << 21;
    for (extra, is_too_large) in [(0, false), (1, true)] {
        let data = bytes(&vm, &vec![1; limit + extra]);
        let digits = text(&vm, &"f".repeat(2 * limit + extra));
        // Zeros in front do not count.
        let zeros = text(&vm, &format!("{}1", "0".repeat(2 * limit + extra)));
        for result in [
            vm.call(from_bytes, &[data]),
            vm.call(to_int, &[digits, int(16)]),
        ] {
            let error = result.err();
            let is_memory_error =
                error.is_some_and(|error| vm.is_error(&error, ErrorKind::MemoryError));
            assert_eq!(is_memory_error, is_too_large);
        }
        assert_eq!(vm.call(to_int, &[zeros, int(16)]), Ok(int(1)));
    }
}

/// The formats and bases that are powers of two have code of their own for large numbers.
#[test]
fn conversions_are_the_same_as_those_of_num_bigint() {
    let (mut vm, _) = new_vm(false);
    let mut random = Random(16);
    let to_int = vm.type_value(TypeId::INT);
    for _ in 0..if cfg!(miri) { 2 } else { 500 } {
        let bits = 1 + random.below(3_000);
        let digits = random.digits(bits / 4 + 1);
        let shift = random.below(200);
        let number = digits.parse::<BigInt>().unwrap() << shift;
        let value = vm.big_int(number.clone());
        let (sign, magnitude) = (
            if digits.starts_with('-') { "-" } else { "" },
            number.magnitude(),
        );
        for (spec, radix) in [("b", 2), ("o", 8), ("x", 16)] {
            let spec = text(&vm, spec);
            let result = vm.format(value, spec).unwrap();
            let expected = format!("{sign}{}", magnitude.to_str_radix(radix));
            assert_eq!(vm.heap.str(result).unwrap().as_str(), expected);
        }
        for base in [2, 4, 8, 16, 32] {
            let mut digits = magnitude.to_str_radix(base);
            if random.below(2) == 0 {
                digits.make_ascii_uppercase();
            }
            digits.insert_str(0, &"0".repeat(usize::try_from(random.below(90)).unwrap()));
            for position in (1..digits.len()).rev() {
                if random.below(50) == 0 {
                    digits.insert(position, '_');
                }
            }
            let digits = text(&vm, &format!("{sign}{digits}"));
            let result = vm.call(to_int, &[digits, int(base.into())]).unwrap();
            assert_eq!(vm.compare(Comparison::Eq, result, value), Ok(Value::TRUE));
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn conversions_of_large_integers_match_cpython() {
    let (mut vm, _) = new_vm(false);
    let mut random = Random(61);
    let to_int = vm.type_value(TypeId::INT);
    let [to_bytes, from_bytes] = ["to_bytes", "from_bytes"].map(|name| vm.intern(name).unwrap());
    let from_bytes = vm.get_attr(to_int, from_bytes).unwrap();
    let signed = text(&vm, "signed");
    let signed_as = [Value::FALSE, Value::TRUE].map(|is_signed| {
        let keywords = dict::new(&vm);
        vm.add_keyword(keywords, signed, is_signed).unwrap();
        keywords
    });
    let mut cases = Vec::new();
    for round in 0..600_u64 {
        // Numbers next to a power of two have many equal bits.
        let count = 1 + random.below(300);
        let number: BigInt = if round % 3 == 0 {
            let power = BigInt::from(1) << (8 * random.below(130) + random.below(2) * 7);
            let sign = if round % 2 == 0 { 1 } else { -1 };
            (power + random.below(3) - 1_u32) * sign
        } else {
            random.digits(count).parse().unwrap()
        };
        let value = vm.big_int(number.clone());
        let specs = [
            "#x", "_b", "+#_o", "X", "#050X", "_x", " b", "<9000b", "*^3000_b", "05000_x", ".3x",
            ",b", "zx",
        ];
        let spec = specs[usize::try_from(random.below(13)).unwrap()];
        let format = text(&vm, spec);
        let result = vm.format(value, format);
        cases.push((format!("format({number}, '{spec}')"), result));
        cases.push((
            format!("hash({number})"),
            vm.hash(value).map(|hash| vm.int(hash)),
        ));

        let length = number.bits() / 8 + random.below(3);
        let order = if random.below(2) == 0 {
            "big"
        } else {
            "little"
        };
        let signed = random.below(3) > 0;
        let arguments = format!(
            "'{order}', signed={}",
            if signed { "True" } else { "False" }
        );
        let arguments = arguments.as_str();
        let signed = signed_as[usize::from(signed)];
        let order = text(&vm, order);
        let method = vm.get_attr(value, to_bytes).unwrap();
        let length_value = vm.int(length);
        let data = vm.call_keywords(method, &[length_value, order], signed);
        if let Ok(data) = data {
            let back = vm.call_keywords(from_bytes, &[data, order], signed);
            let expression = format!("({number}).to_bytes({length}, {arguments})");
            cases.push((format!("int.from_bytes({expression}, {arguments})"), back));
        }
        cases.push((format!("({number}).to_bytes({length}, {arguments})"), data));
    }
    assert_eq!(compare_with_cpython(&mut vm, cases), 0);
}
