//! What programs in `tests/cases` cannot show about lists, tuples, ranges and slices: their
//! state after an error, requests to stop, and limits that `CPython` does not have.

use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use super::*;
use crate::error::ErrorKind;
use crate::types::{Comparison, Operator};

fn items(vm: &Vm, list: Value) -> Vec<Value> {
    vm.heap.get::<List>(list).unwrap().items.clone()
}

/// Calls a method by its name.
fn call_method(
    vm: &mut Vm,
    object: Value,
    name: &str,
    arguments: &[Value],
) -> Result<Value, Raised> {
    let class = vm.layout_of(object);
    let name = vm.intern(name).unwrap();
    let method = vm.lookup_type(class, name).unwrap().into_option().unwrap();
    let arguments = [&[object], arguments].concat();
    vm.call(method, &arguments)
}

/// `list.sort(key=key)`
fn sort_by(vm: &mut Vm, list: Value, key: Value) -> Result<Value, Raised> {
    let name = vm.intern("sort").unwrap();
    let sort = vm.lookup_type(TypeId::LIST, name).unwrap();
    let dict = crate::types::dict::new(vm);
    let name = text(vm, "key");
    crate::types::dict::set_item(vm, dict, name, key).unwrap();
    vm.call_keywords(sort.into_option().unwrap(), &[list], dict)
}

/// The next number of a fixed sequence that looks random.
fn next_random(state: &AtomicU32) -> u32 {
    let next = state
        .load(Ordering::Relaxed)
        .wrapping_mul(1_103_515_245)
        .wrapping_add(12345);
    state.store(next, Ordering::Relaxed);
    next >> 16
}

#[test]
fn a_sort_with_random_answers_keeps_every_item() {
    static STATE: AtomicU32 = AtomicU32::new(1);
    let (mut vm, _) = new_vm(false);
    let less = native!("__lt__", ANY, |_, _| Ok(Value::bool(
        next_random(&STATE).is_multiple_of(2)
    )));
    let less = method(&vm, less);
    let class = class(&mut vm, "C", TypeId::OBJECT, &[("__lt__", less)]);
    let counts: &[usize] = if cfg!(miri) {
        &[2, 5, 70]
    } else {
        &[2, 3, 31, 63, 64, 65, 127, 128, 129, 500, 3000]
    };
    for &count in counts {
        for reverse in [false, true] {
            let all: Vec<Value> = (0..count).map(|_| instance(&vm, class)).collect();
            let list = list(&vm, all.clone());
            vm.with_roots(&[list], |vm| {
                let mut sorted = vm.sort(all.clone(), None, reverse)?;
                assert_eq!(sorted.len(), count);
                sorted.sort_by_key(|item| item.as_heap_pointer());
                sorted.dedup();
                assert_eq!(sorted.len(), count);
                Ok(())
            })
            .unwrap();
        }
    }
    assert_at_rest(&vm);
}

/// `nan` is neither smaller nor larger than any number.
#[test]
fn a_sort_with_nan_keeps_every_item() {
    static STATE: AtomicU32 = AtomicU32::new(7);
    let (mut vm, _) = new_vm(false);
    for count in [2, 10, 64, 100] {
        let all: Vec<Value> = (0..count)
            .map(|_| match next_random(&STATE) % 4 {
                0 => Value::float(f64::NAN),
                number => Value::float(f64::from(number)),
            })
            .collect();
        let sorted = vm.sort(all.clone(), None, false).unwrap();
        for item in &all {
            let count = |items: &[Value]| items.iter().filter(|&other| other == item).count();
            assert_eq!(count(&all), count(&sorted));
        }
    }
}

/// Long lists use several runs and merges. Each key is a new object, and a collection
/// happens at every possible place.
#[test]
fn keys_survive_collections_during_a_long_sort() {
    static STATE: AtomicU32 = AtomicU32::new(3);
    let (mut vm, _) = new_vm(true);
    let key = native!("key", ANY, |vm, args| {
        let item = args.rest(vm, 0).unwrap();
        let first = int(item.as_small_int().unwrap() / 10);
        vm.heap.alloc_tuple(&[first])
    });
    let key = function(&vm, key);
    let count = if cfg!(miri) { 70 } else { 400 };
    let numbers: Vec<i64> = (0..count)
        .map(|_| i64::from(next_random(&STATE) % 100))
        .collect();
    let mut expected = numbers.clone();
    // Rust's sort is stable too.
    expected.sort_by_key(|number| number / 10);
    let list = list(&vm, numbers.into_iter().map(int).collect());
    let result = vm.with_roots(&[list, key], |vm| {
        sort_by(vm, list, key)?;
        Ok(items(vm, list))
    });
    let expected: Vec<Value> = expected.into_iter().map(int).collect();
    assert_eq!(result, Ok(expected));
    assert_at_rest(&vm);
}

#[test]
fn a_list_has_its_items_again_after_a_failed_sort() {
    let (mut vm, _) = new_vm(false);
    let all = vec![int(3), int(1), int(0), int(2)];
    let sorted = vec![int(0), int(1), int(2), int(3)];
    let list = list(&vm, all.clone());
    let name = vm.intern("x").unwrap();
    vm.interpreter.set_global(name, list).unwrap();

    let fails = native!("key", ANY, |vm, args| {
        let item = args.rest(vm, 0).unwrap();
        if item == int(0) {
            return Err(Raised::value_error("wrong"));
        }
        Ok(item)
    });
    let stops = native!("key", ANY, |vm, _| {
        vm.interrupt().request_stop();
        Ok(Value::NONE)
    });
    let changes = native!("key", ANY, |vm, args| {
        let name = vm.intern("x").unwrap();
        let list = vm.interpreter.global(name);
        assert_eq!(items(vm, list).len(), 0);
        crate::types::list::append(vm, list, Value::NONE)?;
        call_method(vm, list, "pop", &[])?;
        Ok(args.rest(vm, 0).unwrap())
    });
    let changes_and_fails = native!("key", ANY, |vm, _| {
        let name = vm.intern("x").unwrap();
        let list = vm.interpreter.global(name);
        crate::types::list::append(vm, list, Value::NONE)?;
        Err(Raised::value_error("wrong"))
    });

    let key = function(&vm, fails);
    assert_eq!(
        sort_by(&mut vm, list, key),
        Err(Raised::value_error("wrong"))
    );
    assert_eq!(items(&vm, list), all);

    let key = function(&vm, changes_and_fails);
    assert_eq!(
        sort_by(&mut vm, list, key),
        Err(Raised::value_error("wrong"))
    );
    assert_eq!(items(&vm, list), all);

    let key = function(&vm, stops);
    assert_eq!(sort_by(&mut vm, list, key), Err(Raised::Stopped));
    assert!(vm.take_stop_request());
    assert_eq!(items(&vm, list), all);

    // As in `CPython`, the list is sorted here, and the change is gone.
    let key = function(&vm, changes);
    assert_eq!(
        sort_by(&mut vm, list, key),
        Err(Raised::value_error("list modified during sort"))
    );
    assert_eq!(items(&vm, list), sorted);
    assert!(!vm.heap.get::<List>(list).unwrap().is_sorting);
    assert_at_rest(&vm);
}

/// A failed comparison comes after some items have moved.
#[test]
fn a_failed_comparison_loses_no_item() {
    static LEFT: AtomicU32 = AtomicU32::new(0);
    let (mut vm, _) = new_vm(false);
    let less = native!("__lt__", ANY, |_, _| {
        let left = LEFT.load(Ordering::Relaxed);
        if left == 0 {
            return Err(Raised::value_error("wrong"));
        }
        LEFT.store(left.strict_sub(1), Ordering::Relaxed);
        Ok(Value::bool(left.is_multiple_of(3)))
    });
    let less = method(&vm, less);
    let class = class(&mut vm, "C", TypeId::OBJECT, &[("__lt__", less)]);
    let all: Vec<Value> = (0..70).map(|_| instance(&vm, class)).collect();
    let list = list(&vm, all.clone());
    for comparisons in [0, 1, 50, 200, 300] {
        LEFT.store(comparisons, Ordering::Relaxed);
        let result = call_method(&mut vm, list, "sort", &[]);
        assert_eq!(result, Err(Raised::value_error("wrong")));
        assert_eq!(items(&vm, list), all);
    }
}

/// A `pop` that fails changes nothing, so a key function can catch its error.
#[test]
fn a_failed_pop_does_not_count_as_a_change_during_a_sort() {
    let (mut vm, _) = new_vm(false);
    let list = list(&vm, vec![int(2), int(1)]);
    let name = vm.intern("x").unwrap();
    vm.interpreter.set_global(name, list).unwrap();
    let key = native!("key", ANY, |vm, args| {
        let name = vm.intern("x").unwrap();
        let list = vm.interpreter.global(name);
        let result = call_method(vm, list, "pop", &[]);
        assert!(vm.is_error(&result.unwrap_err(), ErrorKind::IndexError));
        Ok(args.rest(vm, 0).unwrap())
    });
    let key = function(&vm, key);
    assert_eq!(sort_by(&mut vm, list, key), Ok(Value::NONE));
    assert_eq!(items(&vm, list), [int(1), int(2)]);
}

#[test]
fn a_stop_request_ends_a_sort() {
    let (mut vm, _) = new_vm(false);
    let pairs: Vec<Value> = (0..3)
        .map(|number| vm.heap.alloc_tuple(&[int(number)]).unwrap())
        .collect();
    vm.interrupt().request_stop();
    let result = vm.sort(pairs, None, false);
    assert_eq!(result, Err(Raised::Stopped));
    assert!(vm.take_stop_request());
}

/// `__eq__` of a program can leave garbage. A long loop over the items has to free it.
#[test]
#[cfg_attr(miri, ignore = "this needs many objects")]
fn long_searches_and_comparisons_free_garbage() {
    let (mut vm, _) = new_vm(false);
    let leaves_garbage = native!("__eq__", ANY, |vm, args| {
        list(vm, vec![int(0); 100]);
        Ok(Value::bool(args.rest(vm, 1) == Some(Value::NONE)))
    });
    let equal = method(&vm, leaves_garbage);
    let item = object(&mut vm, &[("__eq__", equal)]);
    let count = 20_000;
    let all = list(&vm, vec![item; count]);
    let same = list(&vm, vec![Value::NONE; count]);
    let tuple = vm.heap.alloc_tuple(&vec![item; count]).unwrap();
    vm.with_reserved_registers(3, &[all, same, tuple], |vm, _| {
        let is_small = |vm: &Vm| {
            let bytes = vm.heap.bytes();
            assert!(bytes < 4 << 20, "heap grew to {bytes} bytes");
        };
        for container in [all, tuple] {
            let found = vm.contains_in_registers(container, int(5));
            assert_eq!(found, Ok(crate::value::Truth::FALSE));
            is_small(vm);
        }
        let result = vm.compare_in_registers(Comparison::Eq, all, same);
        assert_eq!(result, Ok(Value::TRUE));
        is_small(vm);
    })
    .unwrap();
    assert_at_rest(&vm);
}

/// A search stops now and then to look for a request. It must not miss an item there.
#[test]
fn a_search_finds_items_at_every_position() {
    let (mut vm, _) = new_vm(false);
    let count = 2 * 4096 + 2;
    let numbers = list(&vm, (0..count).map(int).collect());
    for position in [0, 1, 4095, 4096, 4097, 8191, 8192, 8193] {
        let item = int(position);
        assert_eq!(vm.contains(numbers, item), Ok(true));
        assert_eq!(call_method(&mut vm, numbers, "index", &[item]), Ok(item));
        assert_eq!(call_method(&mut vm, numbers, "count", &[item]), Ok(int(1)));
        let result = call_method(&mut vm, numbers, "index", &[item, int(0), item]);
        assert!(vm.is_error(&result.unwrap_err(), ErrorKind::ValueError));
    }
    for count in [4095, 4096, 4097, 8192] {
        let numbers = list(&vm, vec![int(1); count]);
        assert_eq!(vm.contains(numbers, int(2)), Ok(false));
        let count = int(i64::try_from(count).unwrap());
        assert_eq!(call_method(&mut vm, numbers, "count", &[int(1)]), Ok(count));
    }
    vm.interrupt().request_stop();
    assert_eq!(vm.contains(numbers, int(-1)), Err(Raised::Stopped));
    assert!(vm.take_stop_request());
}

/// `CPython` tries to get the memory, so no program in `tests/cases` can do this.
#[test]
fn a_result_above_4_gib_is_a_memory_error() {
    let (mut vm, _) = new_vm(false);
    let one = list(&vm, vec![int(0)]);
    let two = list(&vm, vec![int(0), int(1)]);
    let tuple = vm.heap.alloc_tuple(&[int(0)]).unwrap();
    for count in [1 << 29, 1 << 40, 1 << 46] {
        for sequence in [one, two, tuple] {
            let result = vm.binary(Operator::Mul, sequence, int(count));
            assert_eq!(result, Err(Raised::memory_error()));
        }
        let result = vm.in_place(Operator::Mul, two, int(count));
        assert_eq!(result, Err(Raised::memory_error()));
        assert_eq!(items(&vm, two), [int(0), int(1)]);
    }
}

/// The heap must know about all memory of a list, or collections come too late.
#[test]
fn the_heap_counts_the_memory_of_a_list_that_grows() {
    let (mut vm, _) = new_vm(false);
    let list = list(&vm, vec![int(1), int(2)]);
    let pair = vm.heap.alloc_tuple(&[int(1), int(2)]).unwrap();
    let all = crate::types::slice::new(&vm, Value::NONE, Value::NONE, Value::NONE);
    vm.with_roots(&[list, pair, all], |vm| {
        // The first call by name creates the text of the name.
        call_method(vm, list, "copy", &[])?;
        call_method(vm, pair, "count", &[pair])?;
        vm.collect();
        let before = vm.heap.bytes();
        vm.in_place(Operator::Mul, list, int(1000))?;
        assert!(vm.heap.bytes() >= before + 1998 * size_of::<Value>());
        vm.in_place(Operator::Add, list, list)?;
        assert!(vm.heap.bytes() >= before + 3998 * size_of::<Value>());
        vm.set_item(list, all, pair)?;
        call_method(vm, list, "clear", &[])?;
        vm.collect();
        // The memory is free again.
        assert!(vm.heap.bytes() <= before);
        Ok(())
    })
    .unwrap();
}

fn nested(vm: &Vm, depth: usize, wrap: fn(&Vm, Value) -> Value) -> Value {
    (0..depth).fold(int(1), |inner, _| wrap(vm, inner))
}

#[test]
fn very_deep_collections_raise_a_recursion_error() {
    let run = || {
        let (mut vm, _) = new_vm(false);
        let depth = if cfg!(miri) { 60 } else { 50_000 };
        let wraps: [fn(&Vm, Value) -> Value; 3] = [
            |vm, item| list(vm, vec![item]),
            |vm, item| vm.heap.alloc_tuple(&[item]).unwrap(),
            |vm, item| crate::types::slice::new(vm, item, Value::NONE, Value::NONE),
        ];
        for wrap in wraps {
            let (left, right) = (nested(&vm, depth, wrap), nested(&vm, depth, wrap));
            let results = [
                vm.compare(Comparison::Eq, left, right),
                vm.compare(Comparison::Lt, left, right),
                vm.repr(left),
                vm.sort(vec![left, right], None, false).map(|_| Value::NONE),
                vm.contains(right, left).map(Value::bool),
            ];
            for result in results {
                // The answer to `in` for a slice is another error.
                let raised = result.unwrap_err();
                assert!(
                    vm.is_error(&raised, ErrorKind::RecursionError)
                        || vm.is_error(&raised, ErrorKind::TypeError)
                );
            }
            assert_at_rest(&vm);
        }
        let tuple = nested(&vm, depth, wraps[1]);
        let error = vm.hash(tuple).unwrap_err();
        assert!(vm.is_error(&error, ErrorKind::RecursionError));
        assert_at_rest(&vm);
    };
    // This is the default size for threads of Rust.
    let small = thread::Builder::new().stack_size(2 << 20);
    small.spawn(run).unwrap().join().unwrap();
}

/// Only the size of the Rust stack ends these.
#[test]
fn endless_recursion_through_a_sort_raises_an_error_in_a_small_thread() {
    let run = || {
        let (mut vm, _) = new_vm(false);
        // The key sorts again with the same key.
        let key = native!("key", ANY, |vm, _| {
            let name = vm.intern("key").unwrap();
            let key = vm.interpreter.global(name);
            let all = list(vm, vec![Value::NONE, int(1)]);
            sort_by(vm, all, key)
        });
        let key = function(&vm, key);
        let name = vm.intern("key").unwrap();
        vm.interpreter.set_global(name, key).unwrap();
        let result = vm.sort(vec![int(1), int(2)], Some(key), false);
        assert!(vm.is_error(&result.unwrap_err(), ErrorKind::RecursionError));
        assert_at_rest(&vm);

        // The comparison sorts the same objects again.
        let less = native!("__lt__", ANY, |vm, args| {
            let all = vec![args.rest(vm, 0).unwrap(), args.rest(vm, 1).unwrap()];
            vm.sort(all, None, false).map(|_| Value::TRUE)
        });
        let less = method(&vm, less);
        let class = class(&mut vm, "C", TypeId::OBJECT, &[("__lt__", less)]);
        let all = vec![instance(&vm, class), instance(&vm, class)];
        let result = vm.sort(all, None, false);
        assert!(vm.is_error(&result.unwrap_err(), ErrorKind::RecursionError));
        assert_at_rest(&vm);
    };
    let small = thread::Builder::new().stack_size(2 << 20);
    small.spawn(run).unwrap().join().unwrap();
}
