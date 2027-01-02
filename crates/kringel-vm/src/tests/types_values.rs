//! What the built-in types have in common: text, hashes, comparison, length and items.
//! Most tests ask `CPython` for the right results.

use std::fmt::Write;

use num_bigint::BigInt;

use super::*;
use crate::builtins::BUILT_INS;
use crate::error::ErrorKind;
use crate::heap::{Bytes, Float, Set};
use crate::types::str::characters::{decimal_digit, is_number_space, is_space, is_space_byte};
use crate::types::testing::cpython;
use crate::types::{Comparison, dict, list as lists, set, slice};

/// A value that both Python and this engine can create.
#[derive(Debug, Clone)]
enum Literal {
    None,
    Bool(bool),
    /// Decimal digits.
    Int(&'static str),
    Float(f64),
    Str(&'static str),
    Bytes(&'static [u8]),
    List(Vec<Self>),
    Tuple(Vec<Self>),
    Set(Vec<Self>),
    Dict(Vec<(Self, Self)>),
    Range([&'static str; 3]),
    Slice([Box<Self>; 3]),
}

impl Literal {
    fn python(&self) -> String {
        let join = |items: &[Self]| {
            let items: Vec<String> = items.iter().map(Self::python).collect();
            items.join(", ")
        };
        match self {
            Self::None => "None".to_owned(),
            Self::Bool(true) => "True".to_owned(),
            Self::Bool(false) => "False".to_owned(),
            Self::Int(digits) => format!("({digits})"),
            Self::Float(number) => format!("float('{number:?}')"),
            Self::Str(text) => {
                let mut result = "'".to_owned();
                for character in text.chars() {
                    write!(result, "\\U{:08x}", u32::from(character)).unwrap();
                }
                result + "'"
            }
            Self::Bytes(data) => {
                let mut result = "b'".to_owned();
                for byte in *data {
                    write!(result, "\\x{byte:02x}").unwrap();
                }
                result + "'"
            }
            Self::List(items) => format!("[{}]", join(items)),
            Self::Tuple(items) => format!("tuple([{}])", join(items)),
            Self::Set(items) => format!("set([{}])", join(items)),
            Self::Dict(items) => {
                let mut result = "{".to_owned();
                for (key, value) in items {
                    write!(result, "{}: {}, ", key.python(), value.python()).unwrap();
                }
                result + "}"
            }
            Self::Range(numbers) => format!("range({})", numbers.join(", ")),
            Self::Slice(parts) => {
                let parts = parts.each_ref().map(|part| part.python());
                format!("slice({})", parts.join(", "))
            }
        }
    }

    fn build(&self, vm: &mut Vm) -> Value {
        match self {
            Self::None => Value::NONE,
            Self::Bool(value) => Value::bool(*value),
            Self::Int(digits) => number(vm, digits),
            Self::Float(number) => Value::float(*number),
            Self::Str(value) => text(vm, value),
            Self::Bytes(data) => {
                let data = (*data).into();
                vm.heap.alloc(Bytes { data })
            }
            Self::List(items) => {
                let items = items.iter().map(|item| item.build(vm)).collect();
                list(vm, items)
            }
            Self::Tuple(items) => {
                let items: Vec<Value> = items.iter().map(|item| item.build(vm)).collect();
                vm.heap.alloc_tuple(&items).unwrap()
            }
            Self::Set(items) => {
                let result = set::new(vm);
                for item in items {
                    let item = item.build(vm);
                    set::add(vm, result, item).unwrap();
                }
                result
            }
            Self::Dict(items) => {
                let result = dict::new(vm);
                for (key, value) in items {
                    let (key, value) = (key.build(vm), value.build(vm));
                    dict::set_item(vm, result, key, value).unwrap();
                }
                result
            }
            Self::Range(numbers) => {
                let numbers = numbers.map(|digits| number(vm, digits));
                let class = vm.type_value(TypeId::RANGE);
                vm.call(class, &numbers).unwrap()
            }
            Self::Slice(parts) => {
                let parts = parts.each_ref().map(|part| part.build(vm));
                slice::new(vm, parts[0], parts[1], parts[2])
            }
        }
    }
}

fn number(vm: &Vm, digits: &str) -> Value {
    vm.big_int(digits.parse::<BigInt>().unwrap())
}

const LARGE: &str = "100000000000000000000000000000";

#[allow(clippy::too_many_lines, reason = "this is a list")]
fn literals() -> Vec<Literal> {
    use Literal::{Bool, Dict, Int, List, None, Range, Str, Tuple};

    let mut all = vec![None, Bool(false), Bool(true)];
    all.extend(
        [
            "0",
            "1",
            "-1",
            "2",
            "255",
            "256",
            "9007199254740993",
            "2305843009213693951",
            "9223372036854775807",
            "-9223372036854775808",
            "9223372036854775808",
            "1180591620717411303424",
            "1180591620717411303425",
            "-1180591620717411303425",
            LARGE,
        ]
        .map(Int),
    );
    all.extend(
        [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.1,
            -1.5,
            255.0,
            1e16,
            1e-5,
            5e-324,
            1.797_693_134_862_315_7e308,
            9_007_199_254_740_992.0,
            9_223_372_036_854_775_808.0,
            1_180_591_620_717_411_303_424.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ]
        .map(Literal::Float),
    );
    all.extend(
        [
            "",
            "a",
            "b",
            "ab",
            "it's",
            "\"",
            "'\"",
            "\\\n\r\t\0\u{1b}\u{7f}",
            "äöü",
            "aäb",
            "€😀",
            // Characters without a form of their own.
            "\u{85}\u{a0}\u{ad}\u{300}e\u{301}\u{200b}\u{2028}\u{e000}\u{ffff}\u{e0001}",
        ]
        .map(Str),
    );
    all.extend(
        [
            b"".as_slice(),
            b"a",
            b"ab",
            b"it's",
            b"'\"",
            b"\\\n\r\t\0\x7f\xff",
        ]
        .map(Literal::Bytes),
    );
    let one = || Int("1");
    let two = || Int("2");
    let nested = || Tuple(vec![one(), List(vec![Str("a"), None])]);
    all.extend([
        List(vec![]),
        List(vec![one()]),
        List(vec![one(), two()]),
        List(vec![two()]),
        List(vec![Literal::Float(1.0), Str("a")]),
        List(vec![nested(), Bool(true)]),
        Tuple(vec![]),
        Tuple(vec![one()]),
        Tuple(vec![one(), two()]),
        Tuple(vec![Int("-1"), Int(LARGE), Literal::Float(0.5)]),
        Tuple(vec![Tuple(vec![one()]), Bool(false)]),
        nested(),
        Literal::Set(vec![]),
        Literal::Set(vec![one()]),
        Literal::Set(vec![Literal::Float(1.0)]),
        Literal::Set(vec![Str("a")]),
        Dict(vec![]),
        Dict(vec![(one(), two())]),
        Dict(vec![(Bool(true), Literal::Float(2.0))]),
        Dict(vec![(Str("a"), nested()), (None, Dict(vec![]))]),
        Range(["0", "0", "1"]),
        Range(["0", "3", "1"]),
        Range(["5", "0", "-2"]),
        Range(["-3", LARGE, "7"]),
        Literal::Slice([Box::new(None), Box::new(one()), Box::new(Str("a"))]),
    ]);
    all
}

/// Compares results with those of `CPython`. Returns how many cases it skipped because this
/// engine does not support them yet.
///
/// Do not check what is missing here, because several tasks work on that at the same time.
/// Each has a file of its own for it.
pub fn compare_with_cpython(
    vm: &mut Vm,
    cases: impl IntoIterator<Item = (String, Result<Value, Raised>)>,
) -> usize {
    let mut skipped = 0_usize;
    let (mut expressions, mut results) = (Vec::new(), Vec::new());
    for (expression, result) in cases {
        let result = show(vm, result);
        if result.starts_with("NotImplementedError: ") {
            skipped = skipped.strict_add(1);
        } else {
            expressions.push(expression);
            results.push(result);
        }
    }
    let expected = cpython(&expressions);
    for ((expression, result), expected) in expressions.iter().zip(results).zip(expected) {
        // `show` puts quotes around a string.
        assert_eq!(
            result.trim_matches('\''),
            expected.trim_matches('\''),
            "{expression}"
        );
    }
    skipped
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn text_length_and_truth_match_cpython() {
    let (mut vm, _) = new_vm(false);
    let mut cases = Vec::new();
    for literal in literals() {
        let python = literal.python();
        let value = literal.build(&mut vm);
        // `ascii` keeps the results on one line each.
        for (name, text) in [("repr", vm.repr(value)), ("str", vm.str(value))] {
            let text = text.and_then(|text| vm.ascii(text));
            cases.push((format!("ascii({name}({python}))"), text));
        }
        let truth = vm.truth(value).map(Value::bool);
        cases.push((format!("bool({python})"), truth));
        let length = vm.len(value).map(|length| vm.int(length));
        cases.push((format!("len({python})"), length));
    }
    assert_eq!(compare_with_cpython(&mut vm, cases), 0);
}

/// Whether the hash is the same in every run of `CPython` and in this engine.
fn has_known_hash(literal: &Literal) -> bool {
    match literal {
        Literal::Tuple(items) => items.iter().all(has_known_hash),
        Literal::Str(_)
        | Literal::Bytes(_)
        | Literal::None
        | Literal::Range(_)
        | Literal::Slice(_) => false,
        _ => true,
    }
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn hashes_match_cpython() {
    let (mut vm, _) = new_vm(false);
    let mut cases = Vec::new();
    for literal in literals().into_iter().filter(has_known_hash) {
        let value = literal.build(&mut vm);
        let hash = vm.hash(value).map(|hash| vm.int(hash));
        cases.push((format!("hash({})", literal.python()), hash));
    }
    assert_eq!(compare_with_cpython(&mut vm, cases), 0);
}

/// Equal values must have equal hashes, or a dictionary does not find its keys.
#[test]
fn equal_values_have_equal_hashes() {
    let (mut vm, _) = new_vm(false);
    let values: Vec<Value> = literals()
        .iter()
        .map(|literal| literal.build(&mut vm))
        .collect();
    let hashed: Vec<(Value, i64)> = values
        .into_iter()
        .filter_map(|value| Some((value, vm.hash(value).ok()?)))
        .collect();
    assert!(hashed.len() > 50);
    for &(left, left_hash) in &hashed {
        for &(right, right_hash) in &hashed {
            if vm.equal(left, right).is_ok_and(|is_equal| is_equal) {
                assert_eq!(left_hash, right_hash);
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn comparisons_match_cpython() {
    let (mut vm, _) = new_vm(false);
    let literals = literals();
    let mut cases = Vec::new();
    for left in &literals {
        for right in &literals {
            let (left_value, right_value) = (left.build(&mut vm), right.build(&mut vm));
            let (left, right) = (left.python(), right.python());
            for op in [
                Comparison::Eq,
                Comparison::Ne,
                Comparison::Lt,
                Comparison::Ge,
            ] {
                let result = vm.compare(op, left_value, right_value);
                cases.push((format!("{left} {} {right}", op.symbol()), result));
            }
            // Python looks at every item of a range if the other value is no integer.
            let is_endless = right.contains(LARGE) && right.starts_with("range");
            if !is_endless || vm.try_exact_int(left_value).unwrap().is_some() {
                let result = vm.contains(right_value, left_value).map(Value::bool);
                cases.push((format!("{left} in {right}"), result));
            }
        }
    }
    compare_with_cpython(&mut vm, cases);
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn items_match_cpython() {
    let (mut vm, _) = new_vm(false);
    let literals = literals();
    let mut cases = Vec::new();
    for container in &literals {
        for key in &literals {
            let (value, key_value) = (container.build(&mut vm), key.build(&mut vm));
            let (container, key) = (container.python(), key.python());
            let result = vm
                .get_item(value, key_value)
                .and_then(|item| vm.ascii(item));
            cases.push((format!("ascii({container}[{key}])"), result));
        }
    }
    compare_with_cpython(&mut vm, cases);
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn iteration_matches_cpython() {
    let (mut vm, _) = new_vm(false);
    let mut cases = Vec::new();
    for literal in literals() {
        let python = literal.python();
        let value = literal.build(&mut vm);
        // The first items are enough for a very long range.
        let take = |vm: &mut Vm, value: Value| {
            let iterator = vm.iter(value)?;
            let items = lists::new(vm, vec![]);
            while vm.len(items)? < 10
                && let Some(item) = vm.next(iterator)?
            {
                lists::append(vm, items, item)?;
            }
            vm.ascii(items)
        };
        let take_python = "list(__import__('itertools').islice";
        let result = take(&mut vm, value);
        cases.push((format!("ascii({take_python}({python}, 10)))"), result));
        if let Literal::Dict(_) = literal {
            for name in ["keys", "values", "items"] {
                let symbol = vm.intern(name).unwrap();
                let view = vm.get_attr(value, symbol).unwrap();
                let view = vm.call(view, &[]).unwrap();
                let result = take(&mut vm, view);
                cases.push((format!("ascii(list({python}.{name}()))"), result));
                let result = vm.ascii(view);
                cases.push((format!("ascii({python}.{name}())"), result));
            }
        }
    }
    assert_eq!(compare_with_cpython(&mut vm, cases), 0);
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn slices_choose_the_same_items_as_cpython() {
    let (mut vm, _) = new_vm(false);
    let parts = [
        None,
        Some(0),
        Some(1),
        Some(2),
        Some(5),
        Some(-1),
        Some(-2),
        Some(-6),
        Some(i64::MAX),
        Some(i64::MIN),
    ];
    let python =
        |part: Option<i64>| part.map_or_else(|| "None".to_owned(), |part| part.to_string());
    let value = |vm: &Vm, part: Option<i64>| part.map_or(Value::NONE, |part| vm.int(part));
    let mut cases = Vec::new();
    for length in [0, 1, 5] {
        for start in parts {
            for stop in parts {
                for step in parts {
                    let numbers = [start, stop, step].map(|part| value(&vm, part));
                    let slice = slice::new(&vm, numbers[0], numbers[1], numbers[2]);
                    let result = slice::indices(&mut vm, slice, length).and_then(|indices| {
                        let positions: Vec<Value> = indices
                            .positions()
                            .map(|position| vm.int(position))
                            .collect();
                        assert_eq!(positions.len(), indices.count);
                        let positions = list(&vm, positions);
                        vm.repr(positions)
                    });
                    let slice = [start, stop, step].map(python).join(":");
                    let slice = slice.replace("None", "");
                    let expression = format!("list(range({length}))[{slice}]");
                    cases.push((expression, result));
                }
                // An empty text is found at the start of the range.
                let (first, last) = (value(&vm, start), value(&vm, stop));
                let result = slice::search_range(&mut vm, Some(first), Some(last), length);
                let result =
                    result.map(|range| range.map_or_else(|| int(-1), |range| vm.int(range.start)));
                let (start, stop) = (python(start), python(stop));
                cases.push((
                    format!("('a' * {length}).find('', {start}, {stop})"),
                    result,
                ));
            }
        }
    }
    assert_eq!(compare_with_cpython(&mut vm, cases), 0);
}

#[test]
fn a_part_of_a_slice_can_be_any_index() {
    let (mut vm, _) = new_vm(true);
    let index = method(&vm, native!("__index__", ANY, |_, _| Ok(int(-2))));
    let index = object(&mut vm, &[("__index__", index)]);
    let slice = slice::new(&vm, index, number(&vm, LARGE), Value::NONE);
    let indices = slice::indices(&mut vm, slice, 5).unwrap();
    assert_eq!((indices.start, indices.step, indices.count), (3, 1, 2));
    let wrong = slice::new(&vm, Value::float(1.5), Value::NONE, Value::NONE);
    let result = slice::indices(&mut vm, wrong, 5).map(|_| Value::NONE);
    assert_eq!(
        show(&mut vm, result),
        "TypeError: slice indices must be integers or None or have an __index__ method"
    );
}

/// The differences are characters that are newer than `CPython` 3.12.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn printable_characters_match_cpython() {
    let (mut vm, _) = new_vm(false);
    let mut printable = Vec::new();
    for number in 0x80..=0x10_FFFF {
        let Some(character) = char::from_u32(number) else {
            continue;
        };
        let value = text(&vm, character.encode_utf8(&mut [0; 4]));
        let repr = vm.repr(value).unwrap();
        if vm.heap.str(repr).unwrap().char_len() == 3 {
            printable.push(number);
        }
    }
    let ranges = |numbers: &[u32]| {
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for &number in numbers {
            match ranges.last_mut() {
                Some((_, end)) if *end == number => *end = number.strict_add(1),
                _ => ranges.push((number, number.strict_add(1))),
            }
        }
        ranges
    };
    let ours = ranges(&printable);
    let setup = format!(
        "[(ours := {{n for a, b in {ours:?} for n in range(a, b)}}), \
         (theirs := {{n for n in range(128, 0x110000) if chr(n).isprintable()}}), \
         (category := __import__('unicodedata').category)]"
    );
    let checks = [
        format!("{setup} and len(theirs - ours)"),
        format!("{setup} and {{category(chr(n)) for n in ours - theirs}} <= {{'Cn'}}"),
    ];
    assert_eq!(cpython(&checks), ["0", "True"]);
}

/// Python 3.12 knows the digits and spaces. Rust has other rules or none.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn spaces_and_digits_match_cpython() {
    let characters = || (0..=0x10_FFFF).filter_map(char::from_u32);
    let spaces: Vec<u32> = characters()
        .filter(|&character| is_space(character))
        .map(u32::from)
        .collect();
    let number_spaces: Vec<u32> = characters()
        .filter(|&character| is_number_space(character))
        .map(u32::from)
        .collect();
    let space_bytes: Vec<u8> = (0..=255).filter(|&byte| is_space_byte(byte)).collect();
    let digits: Vec<(u32, u32)> = characters()
        .filter_map(|character| Some((u32::from(character), decimal_digit(character)?)))
        .collect();
    let checks = [
        format!("[n for n in range(0x110000) if chr(n).isspace()] == {spaces:?}"),
        format!("[n for n in range(256) if bytes([n]).isspace()] == {space_bytes:?}"),
        accepts(
            "int",
            "chr(n) + '1'",
            "0x110000",
            &format!("{number_spaces:?}"),
        ),
        accepts(
            "float",
            "chr(n) + '1'",
            "0x110000",
            &format!("{number_spaces:?}"),
        ),
        accepts(
            "int",
            "bytes([n]) + b'1'",
            "256",
            &format!("{space_bytes:?}"),
        ),
        accepts(
            "float",
            "bytes([n]) + b'1'",
            "256",
            &format!("{space_bytes:?}"),
        ),
        format!("[(n, int(chr(n))) for n in range(0x110000) if chr(n).isdecimal()] == {digits:?}"),
    ];
    assert_eq!(cpython(&checks), ["True"; 7]);
}

/// Checks which characters the constructor of a number accepts before a digit. Digits and
/// signs are no spaces, and a dot makes another number.
fn accepts(function: &str, text: &str, end: &str, expected: &str) -> String {
    format!(
        "[(ns := {{'n': 0, 'f': {function}}}), exec('''def ok(n):\\n try: return f({text}) == 1 \
         and not chr(n).isdecimal() and chr(n) != '+'\\n except ValueError: return False''', ns), \
         [n for n in range({end}) if ns['ok'](n)]][-1] == {expected}"
    )
}

/// An error and an empty result need no memory, so every count is fine.
#[test]
fn a_repeated_sequence_has_a_limit() {
    let (vm, _) = new_vm(false);
    let text = Some("repeated string is too long");
    let too_long = Raised::new(ErrorKind::OverflowError, "repeated string is too long");
    for (size, count, message, expected) in [
        ((2, 2), 3, text, Ok(3)),
        ((2, 2), 0, text, Ok(0)),
        ((2, 2), -1, text, Ok(0)),
        ((0, 0), isize::MAX, text, Ok(0)),
        ((2, 2), isize::MAX, text, Err(too_long)),
        ((2, 16), isize::MAX, None, Err(Raised::memory_error())),
        // The number of items is fine here, but not the number of bytes.
        ((1, 8), isize::MAX, text, Err(Raised::memory_error())),
    ] {
        assert_eq!(slice::repetitions(&vm, size, count, message), expected);
    }
}

/// A list that contains another one twice has a text that is much larger than the lists.
/// It must not keep the text of every part.
#[test]
fn a_nested_text_needs_little_memory() {
    let (mut vm, _) = new_vm(false);
    let depth = if cfg!(miri) { 4 } else { 14 };
    let kinds: [fn(&mut Vm, Value) -> Value; 5] = [
        |vm, item| list(vm, vec![item, item]),
        // A subclass that inherits `__repr__`. Every level has a class of its own.
        |vm, item| {
            let class = class(vm, "L", TypeId::LIST, &[]);
            let (items, is_sorting) = (vec![item, item], false);
            vm.alloc_as(List { items, is_sorting }, class)
        },
        |vm, item| vm.heap.alloc_tuple(&[item, item]).unwrap(),
        |vm, item| {
            let table = dict::new(vm);
            dict::set_item(vm, table, int(1), item).unwrap();
            dict::set_item(vm, table, int(2), item).unwrap();
            table
        },
        |vm, item| slice::new(vm, item, item, Value::NONE),
    ];
    for nest in kinds {
        let mut value = text(&vm, "it's");
        for _ in 0..depth {
            value = nest(&mut vm, value);
        }
        let before = vm.heap.bytes();
        let length = repr(&mut vm, value).len();
        let used = vm.heap.bytes().strict_sub(before);
        assert!(used < length.strict_add(200), "{used} bytes for {length}");
    }
}

fn repr(vm: &mut Vm, value: Value) -> String {
    let text = vm.repr(value).unwrap();
    vm.heap.str(text).unwrap().as_str().to_owned()
}

#[test]
fn a_collection_that_contains_itself_has_a_short_text() {
    let (mut vm, _) = new_vm(true);
    let items = list(&vm, vec![]);
    lists::append(&mut vm, items, items).unwrap();
    assert_eq!(repr(&mut vm, items), "[[...]]");
    let result = vm.compare(Comparison::Eq, items, items);
    assert_eq!(result, Ok(Value::TRUE));

    let table = dict::new(&vm);
    dict::set_item(&mut vm, table, int(1), table).unwrap();
    assert_eq!(repr(&mut vm, table), "{1: {...}}");

    let table = dict::new(&vm);
    let values = vm.intern("values").unwrap();
    let values = vm.get_attr(table, values).unwrap();
    let values = vm.call(values, &[]).unwrap();
    dict::set_item(&mut vm, table, int(1), values).unwrap();
    assert_eq!(repr(&mut vm, table), "{1: dict_values([...])}");

    let inner = list(&vm, vec![]);
    let tuple = vm.heap.alloc_tuple(&[inner]).unwrap();
    lists::append(&mut vm, inner, tuple).unwrap();
    assert_eq!(repr(&mut vm, tuple), "([(...)],)");
    assert_at_rest(&vm);
}

#[test]
fn two_endless_structures_cannot_be_compared() {
    let (mut vm, _) = new_vm(false);
    let [left, right] = [0; 2].map(|_| list(&vm, vec![]));
    lists::append(&mut vm, left, right).unwrap();
    lists::append(&mut vm, right, left).unwrap();
    let result = vm.compare(Comparison::Eq, left, right);
    assert_eq!(
        show(&mut vm, result),
        "RecursionError: maximum recursion depth exceeded in comparison"
    );
    assert_at_rest(&vm);
}

/// The text of a small object can be huge. A stop request must end it.
#[test]
fn a_text_that_grows_without_an_end_can_be_stopped() {
    let (mut vm, _) = new_vm(false);
    let mut items = list(&vm, vec![int(1)]);
    for _ in 0..40 {
        items = list(&vm, vec![items, items]);
    }
    let stop = native!("__repr__", ANY, |vm, _| {
        vm.interrupt().request_stop();
        vm.heap.alloc_str("stop")
    });
    let stop = method(&vm, stop);
    let stop = object(&mut vm, &[("__repr__", stop)]);
    let all = list(&vm, vec![stop, items]);
    assert_eq!(vm.repr(all), Err(Raised::Stopped));
    assert_at_rest(&vm);
}

#[test]
fn constructors_without_arguments_also_work_for_subclasses() {
    let (mut vm, _) = new_vm(true);
    for (base, expected) in [
        (TypeId::INT, "0"),
        (TypeId::FLOAT, "0.0"),
        (TypeId::STR, "''"),
        (TypeId::BYTES, "b''"),
        (TypeId::LIST, "[]"),
        (TypeId::TUPLE, "()"),
        (TypeId::DICT, "{}"),
        (TypeId::SET, "set()"),
        (TypeId::FROZEN_SET, "frozenset()"),
        (TypeId::BOOL, "False"),
    ] {
        let callee = vm.type_value(base);
        let result = vm.call(callee, &[]).unwrap();
        assert_eq!(vm.type_of(result), base);
        assert_eq!(repr(&mut vm, result), expected);
        if base == TypeId::BOOL {
            continue;
        }
        let class = class(&mut vm, "C", base, &[]);
        let callee = vm.type_value(class);
        let result = vm.call(callee, &[]).unwrap();
        assert_eq!(vm.type_of(result), class);
        let expected = expected.replace("frozenset", "C").replace("set", "C");
        assert_eq!(repr(&mut vm, result), expected);
        assert_eq!(vm.truth(result), Ok(false));
        // An instance of a class can have attributes.
        let name = vm.intern("name").unwrap();
        vm.set_attr(result, name, int(1)).unwrap();
        assert_eq!(vm.get_attr(result, name), Ok(int(1)));
    }
}

#[test]
fn constructors_read_an_iterable() {
    let (mut vm, _) = new_vm(true);
    let word = text(&vm, "aba");
    let pair = vm.heap.alloc_tuple(&[int(1), int(2)]).unwrap();
    let pairs = list(&vm, vec![pair, pair]);
    let result = vm.with_roots(&[word, pairs], |vm| {
        for (base, argument, expected, subclass) in [
            (TypeId::LIST, word, "['a', 'b', 'a']", "['a', 'b', 'a']"),
            (TypeId::TUPLE, word, "('a', 'b', 'a')", "('a', 'b', 'a')"),
            (TypeId::SET, word, "{'a', 'b'}", "C({'a', 'b'})"),
            (
                TypeId::FROZEN_SET,
                word,
                "frozenset({'a', 'b'})",
                "C({'a', 'b'})",
            ),
            (TypeId::DICT, pairs, "{1: 2}", "{1: 2}"),
        ] {
            let callee = vm.type_value(base);
            // `types_collections.rs` fills these types while collections happen. A call from
            // Rust forbids them.
            let result = vm.call(callee, &[argument])?;
            assert_eq!(repr(vm, result), expected);
            let class = class(vm, "C", base, &[]);
            let callee = vm.type_value(class);
            let result = vm.call(callee, &[argument])?;
            assert_eq!(repr(vm, result), subclass);
            let result = vm.call(callee, &[int(5)]);
            assert_eq!(show(vm, result), "TypeError: 'int' object is not iterable");
        }
        Ok(())
    });
    assert_eq!(result, Ok(()));
    assert_at_rest(&vm);
}

#[test]
fn wrong_arguments_of_constructors() {
    let (mut vm, _) = new_vm(false);
    for (id, count, expected) in [
        (TypeId::LIST, 2, "list expected at most 1 argument, got 2"),
        (TypeId::TUPLE, 2, "tuple expected at most 1 argument, got 2"),
        (TypeId::SET, 2, "set expected at most 1 argument, got 2"),
        (TypeId::DICT, 2, "dict expected at most 1 argument, got 2"),
        (
            TypeId::FROZEN_SET,
            2,
            "frozenset expected at most 1 argument, got 2",
        ),
        (
            TypeId::RANGE,
            0,
            "range expected at least 1 argument, got 0",
        ),
        (
            TypeId::RANGE,
            4,
            "range expected at most 3 arguments, got 4",
        ),
        (
            TypeId::SLICE,
            0,
            "slice expected at least 1 argument, got 0",
        ),
        (
            TypeId::SLICE,
            4,
            "slice expected at most 3 arguments, got 4",
        ),
        (TypeId::FLOAT, 2, "float expected at most 1 argument, got 2"),
        (TypeId::INT, 3, "int() takes at most 2 arguments (3 given)"),
        (
            TypeId::BYTES,
            4,
            "bytes() takes at most 3 arguments (4 given)",
        ),
    ] {
        let callee = vm.type_value(id);
        let result = vm.call(callee, &vec![int(1); count]);
        assert_eq!(show(&mut vm, result), format!("TypeError: {expected}"));
    }
    let range = vm.type_value(TypeId::RANGE);
    let result = vm.call(range, &[int(1), int(2), int(0)]);
    assert_eq!(
        show(&mut vm, result),
        "ValueError: range() arg 3 must not be zero"
    );
    let keywords = dict::new(&vm);
    let name = text(&vm, "self");
    dict::set_item(&mut vm, keywords, name, int(1)).unwrap();
    let dict = vm.type_value(TypeId::DICT);
    let result = vm.call_keywords(dict, &[], keywords).unwrap();
    assert_eq!(repr(&mut vm, result), "{'self': 1}");
}

#[test]
fn values_of_subclasses_work_like_plain_ones() {
    let (mut vm, _) = new_vm(false);
    let text_class = class(&mut vm, "S", TypeId::STR, &[]);
    let key = vm.alloc_str_as("a", text_class).unwrap();
    let plain = text(&vm, "a");
    let table = dict::new(&vm);
    dict::set_item(&mut vm, table, key, int(1)).unwrap();
    assert_eq!(dict::get(&mut vm, table, plain), Ok(Some(int(1))));
    assert_eq!(repr(&mut vm, key), "'a'");

    let float_class = class(&mut vm, "F", TypeId::FLOAT, &[]);
    let float = vm.alloc_as(Float { value: 1.0 }, float_class);
    assert_eq!(repr(&mut vm, float), "1.0");
    assert_eq!(vm.equal(float, int(1)), Ok(true));
    assert_eq!(vm.hash(float), Ok(1));
    assert_eq!(vm.truth(float), Ok(true));

    let list_class = class(&mut vm, "L", TypeId::LIST, &[]);
    let (items, is_sorting) = (vec![int(1)], false);
    let items = vm.alloc_as(List { items, is_sorting }, list_class);
    let other = list(&vm, vec![int(1)]);
    assert_eq!(vm.equal(items, other), Ok(true));
    assert_eq!(vm.get_item(items, int(-1)), Ok(int(1)));
    assert_eq!(vm.contains(items, int(1)), Ok(true));

    let set = vm.heap.alloc_with_type(
        Set {
            table: crate::table::Table::new(),
        },
        TypeId::FROZEN_SET,
    );
    let plain = set::new(&vm);
    assert_eq!(vm.equal(set, plain), Ok(true));
}

fn method_of(vm: &mut Vm, value: Value, name: &str, arguments: &[Value]) -> Result<Value, Raised> {
    let name = vm.intern(name).unwrap();
    let method = vm.get_attr(value, name)?;
    vm.call(method, arguments)
}

/// `CPython` allows changes that keep the size, as long as no key is unexpected.
#[test]
fn a_dictionary_can_change_during_iteration() {
    let (mut vm, _) = new_vm(false);
    let new = |vm: &mut Vm| {
        let table = dict::new(vm);
        for key in 0..4 {
            dict::set_item(vm, table, int(key), int(key)).unwrap();
        }
        (table, vm.iter(table).unwrap())
    };
    let (table, iterator) = new(&mut vm);
    assert_eq!(vm.next(iterator), Ok(Some(int(0))));
    dict::set_item(&mut vm, table, int(4), int(4)).unwrap();
    // The error stays, even if the size is right again.
    for _ in 0..2 {
        let result = vm.next(iterator).map(|_| Value::NONE);
        assert_eq!(
            show(&mut vm, result),
            "RuntimeError: dictionary changed size during iteration"
        );
        vm.delete_item(table, int(4)).ok();
    }

    // Replacing the last entry is fine.
    let (table, iterator) = new(&mut vm);
    assert_eq!(vm.next(iterator), Ok(Some(int(0))));
    vm.delete_item(table, int(3)).unwrap();
    dict::set_item(&mut vm, table, int(4), int(4)).unwrap();
    for expected in [Some(int(1)), Some(int(2)), Some(int(4)), None] {
        assert_eq!(vm.next(iterator), Ok(expected));
    }

    // Here, one more key comes than the iterator expects.
    let (table, iterator) = new(&mut vm);
    assert_eq!(vm.next(iterator), Ok(Some(int(0))));
    vm.delete_item(table, int(0)).unwrap();
    dict::set_item(&mut vm, table, int(0), int(0)).unwrap();
    for expected in [1, 2, 3] {
        assert_eq!(vm.next(iterator), Ok(Some(int(expected))));
    }
    let result = vm.next(iterator).map(|_| Value::NONE);
    assert_eq!(
        show(&mut vm, result),
        "RuntimeError: dictionary keys changed during iteration"
    );
    assert_eq!(vm.next(iterator), Ok(None));

    let members = set::new(&vm);
    set::add(&mut vm, members, int(1)).unwrap();
    let iterator = vm.iter(members).unwrap();
    set::add(&mut vm, members, int(2)).unwrap();
    for _ in 0..2 {
        let result = vm.next(iterator).map(|_| Value::NONE);
        assert_eq!(
            show(&mut vm, result),
            "RuntimeError: Set changed size during iteration"
        );
    }
}

#[test]
fn sorted_knows_integers_and_strings() {
    let (mut vm, _) = new_vm(true);
    let numbers = list(&vm, vec![int(3), int(-1), Value::TRUE, int(1), int(2)]);
    let words = ["b", "ä", "", "a"].map(|word| text(&vm, word));
    let words = list(&vm, words.to_vec());
    let mut built_ins = BUILT_INS.iter();
    let sorted = function(&vm, built_ins.find(|spec| spec.name == "sorted").unwrap());
    let result = vm.with_roots(&[numbers, words], |vm| {
        let result = vm.call(sorted, &[numbers])?;
        assert_eq!(repr(vm, result), "[-1, True, 1, 2, 3]");
        let result = vm.call(sorted, &[words])?;
        assert_eq!(repr(vm, result), "['', 'a', 'b', 'ä']");
        let keywords = dict::new(vm);
        let name = text(vm, "reverse");
        dict::set_item(vm, keywords, name, Value::TRUE)?;
        let result = vm.call_keywords(sorted, &[numbers], keywords)?;
        // Equal items keep their order.
        assert_eq!(repr(vm, result), "[3, 2, True, 1, -1]");
        Ok(())
    });
    assert_eq!(result, Ok(()));
}

#[test]
fn methods_of_collections() {
    let (mut vm, _) = new_vm(true);
    let items = list(&vm, vec![int(1)]);
    assert_eq!(
        method_of(&mut vm, items, "append", &[int(2)]),
        Ok(Value::NONE)
    );
    assert_eq!(repr(&mut vm, items), "[1, 2]");
    let table = dict::new(&vm);
    let result = method_of(&mut vm, items, "append", &[]);
    assert_eq!(
        show(&mut vm, result),
        "TypeError: list.append() takes exactly one argument (0 given)"
    );
    let result = method_of(&mut vm, table, "items", &[int(1)]);
    assert_eq!(
        show(&mut vm, result),
        "TypeError: dict.items() takes no arguments (1 given)"
    );
    assert_eq!(dict::insert(&mut vm, table, int(1), int(2)), Ok(None));
    assert_eq!(
        dict::insert(&mut vm, table, int(1), int(3)),
        Ok(Some(int(2)))
    );
    assert_eq!(dict::remove(&mut vm, table, int(1)), Ok(Some(int(3))));
    assert_eq!(dict::remove(&mut vm, table, int(1)), Ok(None));
    let result = vm.delete_item(table, int(1)).map(|()| Value::NONE);
    assert_eq!(show(&mut vm, result), "KeyError: 1");
}

#[test]
fn nested_aliases_survive_collection_through_a_union() {
    use crate::types::Operator;

    let (mut vm, _) = new_vm(true);
    let list_type = vm.type_value(TypeId::LIST);
    let dict_type = vm.type_value(TypeId::DICT);
    let name = text(&vm, "Node");
    let inner = vm.get_item(list_type, name).unwrap();
    let pair = vm
        .heap
        .alloc_tuple(&[vm.type_value(TypeId::STR), inner])
        .unwrap();
    let alias = vm.get_item(dict_type, pair).unwrap();
    let union = vm.binary(Operator::Or, alias, Value::NONE).unwrap();

    vm.with_roots(&[union], |vm| {
        vm.collect();
        assert_eq!(repr(vm, union), "dict[str, list['Node']] | None");
        let args = vm.get_attr_str(union, "__args__")?;
        let first = vm.get_item(args, int(0))?;
        let reversed = vm.binary(Operator::Or, Value::NONE, first)?;
        vm.with_roots(&[reversed], |vm| {
            assert_eq!(
                vm.compare_in_registers(Comparison::Eq, union, reversed)?,
                Value::TRUE
            );
            assert_eq!(
                vm.hash_in_registers(union)?,
                vm.hash_in_registers(reversed)?
            );
            Ok(())
        })
    })
    .unwrap();
}
