//! `str`: single characters, limits, and what a program in `tests/cases` cannot show.

use super::types_values::compare_with_cpython;
use super::*;
use crate::error::ErrorKind;
use crate::heap::Bytes;
use crate::types::testing::cpython;
use crate::types::{Operator, TypeSpec, slice};

/// Calls a method of a string.
fn call(vm: &mut Vm, receiver: Value, name: &str, arguments: &[Value]) -> Result<Value, Raised> {
    let name = vm.intern(name).unwrap();
    let method = vm.get_attr(receiver, name)?;
    vm.call(method, arguments)
}

/// The characters for which each method differs from `CPython` 3.12, as ranges.
///
/// All of them come from the newer Unicode version of Rust. `cpython_knows` leaves out the
/// characters that did not exist in Unicode 15.0.
const NEWER_THAN_CPYTHON: &[(&str, &str)] = &[
    // The letter ʕ is no small letter anymore.
    ("islower", "[661]"),
    // These letters got large forms in Unicode 15.1 to 18.
    ("upper", "[411, 612, 631, 636, 42963, 42965, 43851, 43852]"),
    ("title", "[411, 612, 631, 636, 42963, 42965, 43851, 43852]"),
    (
        "capitalize",
        "[411, 612, 631, 636, 42963, 42965, 43851, 43852]",
    ),
    (
        "swapcase",
        "[411, 612, 631, 636, 42963, 42965, 43851, 43852]",
    ),
];

// These are several tests, so they run at the same time.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn tests_of_letters_match_cpython() {
    compare_characters(
        &["isalpha", "isalnum", "islower", "isupper", "istitle"],
        &[],
    );
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn tests_of_other_characters_match_cpython() {
    let tests = [
        "isdecimal",
        "isdigit",
        "isnumeric",
        "isspace",
        "isascii",
        "isprintable",
        "isidentifier",
    ];
    compare_characters(&tests, &[]);
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn upper_and_lower_match_cpython() {
    compare_characters(&[], &["upper", "lower"]);
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn other_changes_of_case_match_cpython() {
    compare_characters(&[], &["title", "capitalize", "swapcase"]);
}

/// Compares methods for each character alone.
fn compare_characters(tests: &[&str], changes: &[&str]) {
    let (mut vm, _) = new_vm(false);
    let mut checks = Vec::new();
    let known = |name: &str| {
        let known = NEWER_THAN_CPYTHON.iter().find(|(other, _)| *other == name);
        known.map_or("[]", |&(_, numbers)| numbers)
    };
    // The character alone, and behind a letter for the second character of a name.
    let in_a_name = tests.iter().filter(|name| **name == "isidentifier");
    let in_a_name = in_a_name.map(|name| ("a", *name));
    let tests: Vec<_> = tests
        .iter()
        .map(|name| ("", *name))
        .chain(in_a_name)
        .collect();
    for &(prefix, name) in &tests {
        let ours = characters(&mut vm, prefix, name, |vm, result| {
            let _ = vm;
            (result == Value::TRUE).then(|| "1".to_owned())
        });
        let ours: Vec<u32> = ours.into_iter().map(|(number, _)| number).collect();
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for number in ours {
            match ranges.last_mut() {
                Some((_, end)) if *end == number => *end = number.strict_add(1),
                _ => ranges.push((number, number.strict_add(1))),
            }
        }
        checks.push(format!(
            "[(ours := {{n for a, b in {ranges:?} for n in range(a, b)}}), \
             (known := __import__('unicodedata').category), \
             [n for n in range(0x110000) if not 0xD800 <= n < 0xE000 \
              and ('{prefix}' + chr(n)).{name}() != (n in ours) and known(chr(n)) != 'Cn']\
             ][-1]"
        ));
    }
    for name in changes {
        let ours = characters(&mut vm, "", name, |vm, result| {
            Some(vm.heap.str(result).unwrap().as_str().to_owned())
        });
        let different: Vec<String> = ours
            .iter()
            .filter(|&(number, text)| {
                let same = char::from_u32(*number).unwrap();
                *text != same.to_string()
            })
            .map(|(number, text)| {
                let numbers: Vec<u32> = text.chars().map(u32::from).collect();
                format!("{number}:{numbers:?}")
            })
            .collect();
        checks.push(format!(
            "[(ours := {{{}}}), (known := __import__('unicodedata').category), \
             [n for n in range(0x110000) if not 0xD800 <= n < 0xE000 \
              and list(map(ord, chr(n).{name}())) != ours.get(n, [n]) and known(chr(n)) != 'Cn']\
             ][-1]",
            different.join(",")
        ));
    }
    let results = cpython(&checks);
    let names = tests.iter().map(|(_, name)| name).chain(changes);
    let wrong: Vec<_> = names
        .zip(&results)
        .filter(|(name, result)| *result != known(name))
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
    assert_eq!(results.len(), checks.len());
}

/// Calls a method for every character and keeps the results that `read` returns.
fn characters(
    vm: &mut Vm,
    prefix: &str,
    name: &str,
    read: fn(&mut Vm, Value) -> Option<String>,
) -> Vec<(u32, String)> {
    let class = vm.type_value(TypeId::STR);
    let name = vm.intern(name).unwrap();
    let method = vm.get_attr(class, name).unwrap();
    let mut results = Vec::new();
    // No version of Unicode uses the numbers between these, so the comparison ignores them.
    for character in (0..0x4_0000)
        .chain(0xE_0000..=0x10_FFFF)
        .filter_map(char::from_u32)
    {
        let value = text(vm, &format!("{prefix}{character}"));
        let result = vm.call(method, &[value]).unwrap();
        if let Some(result) = read(vm, result) {
            results.push((u32::from(character), result));
        }
        if u32::from(character).is_multiple_of(0x1_0000) {
            vm.collect();
        }
    }
    results
}

/// Each result has more than `u32::MAX` bytes, so nothing of it is created. Do not use smaller
/// sizes: the test would fill gigabytes. `CPython` would do that too, so it is not asked.
#[test]
fn a_text_that_is_too_large_raises_an_error_first() {
    let (mut vm, _) = new_vm(false);
    let letter = text(&vm, "a");
    let wide = text(&vm, "\u{1f600}");
    // Few long texts, because Miri needs minutes for many short ones.
    let tabs = text(&vm, &"\t".repeat(5000));
    let long = text(&vm, &"b".repeat(1 << 20));
    let tab = text(&vm, "\t");
    let empty = text(&vm, "");
    let huge = int(1_000_000_000_000);
    let items = list(&vm, vec![letter; 5000]);
    let format = text(&vm, "%1000000000000d");
    let percent = text(&vm, "%*s");
    let pair = vm.heap.alloc_tuple(&[huge, letter]).unwrap();
    let field = text(&vm, "{:1000000000000}");
    let spec = text(&vm, ">1000000000000");
    let results = [
        vm.binary(Operator::Mul, letter, huge),
        // Only the bytes are too many here.
        vm.binary(Operator::Mul, wide, int(1 << 31)),
        call(&mut vm, letter, "center", &[huge]),
        call(&mut vm, letter, "ljust", &[int(1 << 31), wide]),
        call(&mut vm, letter, "rjust", &[huge]),
        call(&mut vm, letter, "zfill", &[huge]),
        call(&mut vm, tabs, "expandtabs", &[int(1 << 20)]),
        call(&mut vm, tabs, "replace", &[tab, long]),
        call(&mut vm, tabs, "replace", &[empty, long]),
        call(&mut vm, long, "join", &[items]),
        vm.binary(Operator::Mod, format, int(1)),
        vm.binary(Operator::Mod, percent, pair),
        call(&mut vm, field, "format", &[letter]),
        vm.format(letter, spec),
    ];
    for (index, result) in results.into_iter().enumerate() {
        assert_eq!(result, Err(Raised::memory_error()), "{index}");
    }
    assert_at_rest(&vm);
}

/// `CPython` returns the same object when nothing changes. That also saves memory.
#[test]
fn an_unchanged_text_is_not_copied() {
    let (mut vm, _) = new_vm(false);
    let word = text(&vm, "Ab é");
    let empty = text(&vm, "");
    let all = slice::new(&vm, Value::NONE, Value::NONE, Value::NONE);
    let items = list(&vm, vec![word]);
    let x = text(&vm, "x");
    let ab = text(&vm, "Ab");
    let longer = text(&vm, "longer than word");
    let results = [
        call(&mut vm, word, "strip", &[]),
        call(&mut vm, word, "replace", &[x, word]),
        call(&mut vm, word, "replace", &[ab, x, int(0)]),
        call(&mut vm, word, "replace", &[ab, ab]),
        call(&mut vm, word, "replace", &[empty, empty]),
        call(&mut vm, word, "replace", &[longer, x]),
        call(&mut vm, word, "ljust", &[int(2)]),
        call(&mut vm, word, "zfill", &[int(2)]),
        call(&mut vm, word, "expandtabs", &[]),
        call(&mut vm, word, "removeprefix", &[x]),
        call(&mut vm, x, "join", &[items]),
        vm.get_item(word, all),
        vm.binary(Operator::Add, word, empty),
        vm.binary(Operator::Add, empty, word),
        vm.binary(Operator::Mul, word, int(1)),
    ];
    for (index, result) in results.into_iter().enumerate() {
        assert_eq!(result, Ok(word), "{index}");
    }
}

/// The digits of `str(number)` come from a buffer with a fixed size.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn small_integers_become_text() {
    let (mut vm, _) = new_vm(false);
    let class = vm.type_value(TypeId::STR);
    let limit = (1_i64 << 47).strict_sub(1);
    let mut numbers = vec![0, 9, 10, limit, limit.strict_neg()];
    for power in 1..15 {
        let number = 10_i64.strict_pow(power).min(limit);
        numbers.extend([number, number.strict_sub(1), number.strict_neg()]);
    }
    let cases: Vec<_> = numbers
        .into_iter()
        .map(|number| (format!("str({number})"), vm.call(class, &[int(number)])))
        .collect();
    assert_eq!(compare_with_cpython(&mut vm, cases), 0);
    for (number, expected) in [
        (i64::MIN, "-9223372036854775808"),
        (i64::MAX, "9223372036854775807"),
    ] {
        let value = crate::types::str::from_small_int(&vm, number).unwrap();
        assert_eq!(vm.heap.str(value).unwrap().as_str(), expected);
    }
}

/// `alloc_str_with_chars` can store a wrong number of characters. Then results can be wrong,
/// but nothing may panic.
#[test]
fn a_wrong_number_of_characters_does_no_harm() {
    let (mut vm, _) = new_vm(false);
    let part = text(&vm, "é");
    let whole = "aé中\u{1f600}b";
    for chars in [0, 1, 4, whole.len(), 99] {
        let value = vm.heap.alloc_str_with_chars(whole, chars).unwrap();
        for start in -6..6 {
            for step in [1, 2, -1, -3] {
                let key = slice::new(&vm, int(start), Value::NONE, int(step));
                let _ = vm.get_item(value, key);
            }
            let _ = vm.get_item(value, int(start));
            let _ = call(&mut vm, value, "find", &[part, int(start)]);
            let _ = call(&mut vm, value, "rfind", &[part, int(-3), int(start)]);
            let _ = call(&mut vm, value, "center", &[int(start.strict_add(6))]);
            let _ = call(&mut vm, value, "replace", &[part, value, int(start)]);
        }
        let _ = call(&mut vm, value, "split", &[part]);
        let _ = call(&mut vm, value, "expandtabs", &[]);
        let _ = call(&mut vm, value, "title", &[]);
    }
    assert_at_rest(&vm);
}

/// A collection can happen while `join` reads an iterator.
#[test]
fn join_keeps_its_items_during_a_collection() {
    let (mut vm, _) = new_vm(true);
    let class = vm.type_value(TypeId::STR);
    let builtins = vm.intern("join").unwrap();
    let join = vm.get_attr(class, builtins).unwrap();
    let separator = text(&vm, "-");
    let word = text(&vm, "aé中");
    let iterator = vm.iter(word).unwrap();
    let result = vm.call(join, &[separator, iterator]).unwrap();
    assert_eq!(vm.heap.str(result).unwrap().as_str(), "a-é-中");
}

/// Without surrogates, `%c` cannot create one.
#[test]
fn surrogates_are_not_supported() {
    let (mut vm, _) = new_vm(false);
    let format = text(&vm, "%c");
    let error = vm.binary(Operator::Mod, format, int(0xD800)).unwrap_err();
    assert!(vm.is_error(&error, ErrorKind::NotImplementedError));
}

thread_local! {
    /// What [`stop_first`] calls.
    static METHOD: std::cell::Cell<Option<&'static NativeSpec>> = const { std::cell::Cell::new(None) };
}

/// Keeps the wrappers of [`call_and_stop`], so that Miri does not report them as lost memory.
static WRAPPERS: std::sync::Mutex<Vec<&'static NativeSpec>> = std::sync::Mutex::new(Vec::new());

/// Requests a stop like another thread would, and then runs a method.
fn stop_first(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    vm.interrupt().request_stop();
    (METHOD.get().unwrap().code)(vm, args)
}

/// Calls a method of `str` or `bytes`. The request to stop comes after the last check of
/// `Vm::call`, so only the loops of the method can see it.
fn call_and_stop(
    vm: &mut Vm,
    class: &'static TypeSpec,
    name: &str,
    arguments: &[Value],
) -> Result<Value, Raised> {
    let mut specs = class.methods.iter().copied().chain(class.class_methods);
    let spec: &'static NativeSpec = specs.find(|spec| spec.name == name).unwrap();
    METHOD.set(Some(spec));
    let parameters = spec.parameters;
    let wrapper: &'static NativeSpec =
        Box::leak(Box::new(NativeSpec::new("stop", parameters, stop_first)));
    WRAPPERS.lock().unwrap().push(wrapper);
    let wrapper = method(vm, wrapper);
    let result = vm.call(wrapper, arguments);
    assert!(vm.take_stop_request(), "{name}");
    result
}

/// The work of these loops grows with more than one length, or each step is slow.
#[test]
fn a_request_to_stop_ends_every_long_loop() {
    let (mut vm, _) = new_vm(false);
    let new = |part: &str| text(&vm, &part.repeat(3000));
    let (letters, wide) = (new("ab"), new("é"));
    let (lines, tabs, spaces) = (new("a\n"), new("a\t"), new("a "));
    let (percent, fields) = (new("%%"), new("{0}"));
    let small = |part: &str| text(&vm, part);
    // Even for one character, a set of this size needs a table.
    let (long_set, wide_set) = (small(&"ab".repeat(40_000)), small(&"é".repeat(40_000)));
    let (a, b, ab, x, empty) = (small("a"), small("b"), small("ab"), small("x"), small(""));
    let items = list(&vm, vec![a; 3000]);
    let affixes = vm.heap.alloc_tuple(&vec![x; 3000]).unwrap();
    let calls: &[(&str, &[Value])] = &[
        ("count", &[letters, ab]),
        ("strip", &[letters, ab]),
        ("lstrip", &[letters, ab]),
        ("rstrip", &[letters, ab]),
        ("strip", &[spaces]),
        ("strip", &[x, long_set]),
        ("strip", &[x, wide_set]),
        ("split", &[letters, a]),
        ("split", &[letters, ab]),
        ("split", &[spaces]),
        ("rsplit", &[letters, a]),
        ("rsplit", &[letters, ab]),
        ("rsplit", &[spaces]),
        ("splitlines", &[lines]),
        ("join", &[ab, items]),
        ("replace", &[letters, a, x]),
        ("replace", &[letters, ab, x]),
        ("replace", &[letters, empty, x]),
        ("startswith", &[letters, affixes]),
        ("endswith", &[letters, affixes]),
        ("lower", &[wide]),
        ("upper", &[wide]),
        ("title", &[letters]),
        ("swapcase", &[letters]),
        ("capitalize", &[wide]),
        ("expandtabs", &[tabs]),
        ("center", &[a, int(5000)]),
        ("ljust", &[a, int(5000)]),
        ("rjust", &[a, int(5000)]),
        ("zfill", &[a, int(5000)]),
        ("format", &[fields, a]),
        ("__repr__", &[wide]),
    ];
    for (index, &(name, arguments)) in calls.iter().enumerate() {
        let result = call_and_stop(&mut vm, &crate::types::str::TYPE, name, arguments);
        assert_eq!(result, Err(Raised::Stopped), "{name}, call {index}");
    }

    let every_second = slice::new(&vm, Value::NONE, Value::NONE, int(2));
    let backwards = slice::new(&vm, Value::NONE, Value::NONE, int(-1));
    let nothing = vm.heap.alloc_tuple(&[]).unwrap();
    let padded = text(&vm, "%5000s");
    vm.interrupt().request_stop();
    let results = [
        crate::types::str::binary(&mut vm, Operator::Mul, b, int(5000)).map(drop),
        crate::types::str::binary(&mut vm, Operator::Mod, percent, nothing).map(drop),
        crate::types::str::binary(&mut vm, Operator::Mod, padded, a).map(drop),
        crate::types::str::get_item(&mut vm, letters, every_second).map(drop),
        crate::types::str::get_item(&mut vm, letters, backwards).map(drop),
        crate::types::str::get_item(&mut vm, wide, every_second).map(drop),
        crate::types::str::get_item(&mut vm, wide, backwards).map(drop),
    ];
    for (index, result) in results.into_iter().enumerate() {
        assert_eq!(result, Err(Raised::Stopped), "{index}");
    }
    assert!(vm.take_stop_request());
    assert_at_rest(&vm);
}

/// The time must not grow with both lengths. This took minutes before.
#[test]
#[cfg_attr(miri, ignore = "too slow for Miri")]
fn strip_with_a_long_set_is_fast() {
    let (mut vm, _) = new_vm(false);
    for (letter, other) in [("a", "b"), ("é", "中"), ("a", "中")] {
        let long = text(&vm, &letter.repeat(400_000));
        let set = text(&vm, &(other.repeat(400_000) + letter));
        let start = std::time::Instant::now();
        let result = call(&mut vm, long, "strip", &[set]).unwrap();
        assert_eq!(vm.heap.str(result).unwrap().as_str(), "");
        let seconds = start.elapsed().as_secs();
        assert!(seconds < 5, "{letter}: {seconds} seconds");
    }
}

/// `str.replace` looks for many matches in several batches, and each one checks for a stop.
#[test]
#[cfg_attr(miri, ignore = "uses a thread")]
fn replace_with_many_matches_can_be_stopped() {
    let (mut vm, _) = new_vm(false);
    let many_ascii = text(&vm, &"a ".repeat(70_000));
    let many_cats = text(&vm, &"cat ".repeat(70_000));
    let many_wide = text(&vm, &"é ".repeat(70_000));
    let [a, b, bb, cat, dog, horse, e_acute, e] =
        ["a", "b", "bb", "cat", "dog", "horse", "é", "e"].map(|part| text(&vm, part));
    for (index, args) in [
        [many_ascii, a, b],
        [many_ascii, a, bb],
        [many_cats, cat, dog],
        [many_cats, cat, horse],
        [many_wide, e_acute, e],
    ]
    .into_iter()
    .enumerate()
    {
        let result = call_and_stop(&mut vm, &crate::types::str::TYPE, "replace", &args);
        assert_eq!(result, Err(Raised::Stopped), "case {index}");
    }

    // Request a stop from another thread while streaming a large replacement.
    let huge = text(&vm, &"cat ".repeat(1_000_000));
    let interrupt = std::sync::Arc::clone(vm.interrupt());
    let thread = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(5));
        interrupt.request_stop();
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let stopped = vm
        .with_roots(&[huge, cat, horse], |vm| {
            while std::time::Instant::now() < deadline {
                match call(vm, huge, "replace", &[cat, horse]) {
                    Err(Raised::Stopped) => return Ok(true),
                    Ok(_) => {}
                    Err(other) => return Err(other),
                }
            }
            Ok(false)
        })
        .unwrap();
    thread.join().unwrap();
    assert!(stopped);
    assert!(vm.take_stop_request());
    assert_at_rest(&vm);
}

fn bytes(vm: &Vm, data: &[u8]) -> Value {
    vm.heap.alloc(Bytes { data: data.into() })
}

/// The same for `bytes`.
#[test]
fn a_request_to_stop_ends_every_long_loop_over_bytes() {
    let (mut vm, _) = new_vm(false);
    let new = |part: &str| bytes(&vm, part.repeat(3000).as_bytes());
    let (letters, spaces) = (new("ab"), new("a "));
    let digits = text(&vm, &"6a ".repeat(3000));
    let [a, ab, x, empty] = ["a", "ab", "x", ""].map(|part| bytes(&vm, part.as_bytes()));
    let items = list(&vm, vec![a; 3000]);
    let affixes = vm.heap.alloc_tuple(&vec![x; 3000]).unwrap();
    let class = vm.type_value(TypeId::BYTES);
    let calls: &[(&str, &[Value])] = &[
        ("find", &[letters, x]),
        ("strip", &[letters, ab]),
        ("strip", &[new(" ")]),
        ("strip", &[x, letters]),
        ("split", &[letters, a]),
        ("split", &[spaces]),
        ("join", &[ab, items]),
        ("replace", &[letters, a, x]),
        ("replace", &[letters, empty, x]),
        ("startswith", &[letters, affixes]),
        ("endswith", &[letters, affixes]),
        ("hex", &[letters]),
        ("fromhex", &[class, digits]),
    ];
    for (index, &(name, arguments)) in calls.iter().enumerate() {
        let result = call_and_stop(&mut vm, &crate::types::bytes::TYPE, name, arguments);
        assert_eq!(result, Err(Raised::Stopped), "{name}, call {index}");
    }

    let every_second = slice::new(&vm, Value::NONE, Value::NONE, int(2));
    vm.interrupt().request_stop();
    let results = [
        crate::types::bytes::binary(&mut vm, Operator::Mul, a, int(5000)).map(drop),
        crate::types::bytes::get_item(&mut vm, letters, every_second).map(drop),
        crate::types::bytes::contains(&mut vm, letters, x).map(drop),
        crate::types::bytes::repr(&mut vm, letters).map(drop),
    ];
    for (index, result) in results.into_iter().enumerate() {
        assert_eq!(result, Err(Raised::Stopped), "{index}");
    }
    assert!(vm.take_stop_request());
    assert_at_rest(&vm);
}

/// This took minutes before, as for `str`.
#[test]
#[cfg_attr(miri, ignore = "too slow for Miri")]
fn strip_of_bytes_with_a_long_set_is_fast() {
    let (mut vm, _) = new_vm(false);
    let long = bytes(&vm, &b"a".repeat(400_000));
    let set = bytes(&vm, &[b"b".repeat(400_000), b"a".to_vec()].concat());
    let start = std::time::Instant::now();
    let result = call(&mut vm, long, "strip", &[set]).unwrap();
    assert_eq!(vm.len(result), Ok(0));
    let seconds = start.elapsed().as_secs();
    assert!(seconds < 5, "{seconds} seconds");
}
