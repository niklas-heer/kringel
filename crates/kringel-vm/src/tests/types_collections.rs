//! How the main loop and built-in code fill lists, dictionaries and sets.
//! The messages come from `CPython` 3.12.

use super::*;
use crate::error::ErrorKind;
use crate::heap::{Dict, Set};
use crate::types::{dict, list, set, tuple};

/// Runs `body` with values that a collection must keep.
fn rooted<R>(
    vm: &mut Vm,
    values: &[Value],
    body: impl FnOnce(&mut Vm) -> Result<R, Raised>,
) -> Result<R, Raised> {
    vm.with_roots(values, body)
}

fn repr(vm: &mut Vm, value: Value) -> String {
    let text = vm.repr(value).unwrap();
    vm.heap.str(text).unwrap().as_str().to_owned()
}

fn tuple_of(vm: &Vm, items: &[Value]) -> Value {
    vm.heap.alloc_tuple(items).unwrap()
}

fn dict_of(vm: &mut Vm, pairs: &[(Value, Value)]) -> Value {
    let dict = dict::new(vm);
    for &(key, value) in pairs {
        dict::set_item(vm, dict, key, value).unwrap();
    }
    dict
}

fn failure<T>(vm: &mut Vm, result: Result<T, Raised>) -> String {
    show(vm, result.map(|_| Value::NONE))
}

/// Creates an object whose hash is 1. `equal` is its `__eq__`.
fn key(vm: &mut Vm, equal: &'static NativeSpec) -> Value {
    let hash = method(vm, native!("__hash__", ANY, |_, _| Ok(int(1))));
    let equal = method(vm, equal);
    object(vm, &[("__hash__", hash), ("__eq__", equal)])
}

fn give_owner(vm: &mut Vm, key: Value, owner: Value) {
    let name = vm.intern("owner").unwrap();
    vm.set_attr(key, name, owner).unwrap();
}

fn owner(vm: &mut Vm, args: Args) -> Value {
    let name = vm.intern("owner").unwrap();
    vm.get_attr(args.rest(vm, 0).unwrap(), name).unwrap()
}

#[test]
fn lists_grow_from_every_iterable() {
    let (mut vm, _) = new_vm(true);
    let items = list::new(&vm, vec![]);
    let text = text(&vm, "ab");
    let pair = tuple_of(&vm, &[int(1), int(2)]);
    let result = rooted(&mut vm, &[items, text, pair], |vm| {
        list::append(vm, items, int(0))?;
        list::extend(vm, items, text)?;
        list::extend(vm, items, pair)?;
        list::extend(vm, items, items)?;
        assert_eq!(vm.len(items), Ok(10));
        Ok(repr(vm, items))
    });
    assert_eq!(result.unwrap(), "[0, 'a', 'b', 1, 2, 0, 'a', 'b', 1, 2]");
    assert_at_rest(&vm);
}

#[test]
fn a_change_of_a_list_is_visible_to_sort() {
    type Change = fn(&mut Vm, Value) -> Result<(), Raised>;

    let (mut vm, _) = new_vm(false);
    let items = list(&vm, vec![int(1)]);
    let changes: [Change; 3] = [
        |vm, list| list::append(vm, list, int(1)),
        |vm, list| vm.set_item(list, int(0), int(2)),
        |vm, list| vm.delete_item(list, int(0)),
    ];
    for change in changes {
        vm.object_mut::<List>(items).unwrap().is_sorting = true;
        change(&mut vm, items).unwrap();
        assert!(!vm.object::<List>(items).unwrap().is_sorting);
    }
}

#[test]
fn a_growing_collection_reports_its_memory() {
    type Add = fn(&mut Vm, Value, Value) -> Result<(), Raised>;

    let (mut vm, _) = new_vm(false);
    let (items, table, members) = (list::new(&vm, vec![]), dict::new(&vm), set::new(&vm));
    let mut before = vm.heap.bytes();
    let count = if cfg!(miri) { 100 } else { 10_000 };
    let steps: [(Value, Add, usize); 3] = [
        (items, |vm, list, item| list::append(vm, list, item), 8),
        (
            table,
            |vm, dict, key| dict::set_item(vm, dict, key, key),
            24,
        ),
        (members, |vm, set, item| set::add(vm, set, item), 16),
    ];
    for (collection, step, bytes) in steps {
        for number in 0..count {
            step(&mut vm, collection, int(number)).unwrap();
        }
        let after = vm.heap.bytes();
        let least = usize::try_from(count).unwrap().strict_mul(bytes);
        assert!(
            after.strict_sub(before) >= least,
            "{bytes} bytes for each item"
        );
        before = after;
    }
}

#[test]
fn a_star_in_a_display_has_its_own_error() {
    let (mut vm, _) = new_vm(true);
    let items = list::new(&vm, vec![]);
    let table = dict::new(&vm);
    let members = set::new(&vm);
    let fail = native!("__iter__", ANY, |_, _| Err(Raised::type_error("no items")));
    let fail = method(&vm, fail);
    let broken = object(&mut vm, &[("__iter__", fail)]);
    let result = rooted(&mut vm, &[items, table, members, broken], |vm| {
        let result = list::extend_display(vm, items, int(5));
        assert_eq!(
            failure(vm, result),
            "TypeError: Value after * must be an iterable, not int"
        );
        let result = dict::merge_display(vm, table, int(5));
        assert_eq!(
            failure(vm, result),
            "TypeError: 'int' object is not a mapping"
        );
        let result = set::update(vm, members, int(5));
        assert_eq!(
            failure(vm, result),
            "TypeError: 'int' object is not iterable"
        );
        // An error of the iterable itself stays as it is.
        let result = list::extend_display(vm, items, broken);
        assert_eq!(failure(vm, result), "TypeError: no items");
        Ok(())
    });
    assert_eq!(result, Ok(()));
}

#[test]
fn a_tuple_from_an_iterable() {
    let (mut vm, _) = new_vm(true);
    let exact = tuple_of(&vm, &[int(1)]);
    let items = list(&vm, vec![int(1), int(2)]);
    let text = text(&vm, "ab");
    let class = class(&mut vm, "T", TypeId::TUPLE, &[]);
    let result = rooted(&mut vm, &[exact, items, text], |vm| {
        assert_eq!(tuple::from_iterable(vm, exact, TypeId::TUPLE), Ok(exact));
        let copy = tuple::from_iterable(vm, exact, class)?;
        assert_eq!(vm.type_of(copy), class);
        assert_eq!(repr(vm, copy), "(1,)");
        let copy = tuple::from_iterable(vm, items, TypeId::TUPLE)?;
        assert_eq!(repr(vm, copy), "(1, 2)");
        let copy = tuple::from_iterable(vm, text, TypeId::TUPLE)?;
        Ok(repr(vm, copy))
    });
    assert_eq!(result.unwrap(), "('a', 'b')");
}

/// The first key stays, and the last value wins.
#[test]
fn equal_keys_of_different_types_share_an_entry() {
    let (mut vm, _) = new_vm(true);
    let pairs = [
        (int(1), int(10)),
        (Value::TRUE, int(20)),
        (Value::float(1.0), int(30)),
        (Value::float(1.5), int(40)),
        (Value::NONE, int(50)),
    ];
    let table = dict_of(&mut vm, &pairs);
    assert_eq!(repr(&mut vm, table), "{1: 30, 1.5: 40, None: 50}");
    let members = set::new(&vm);
    for (key, _) in pairs {
        set::add(&mut vm, members, key).unwrap();
    }
    assert_eq!(repr(&mut vm, members), "{1, 1.5, None}");
    let (first, second) = (text(&vm, "key"), text(&vm, "key"));
    dict::set_item(&mut vm, table, first, int(1)).unwrap();
    assert_eq!(dict::get(&mut vm, table, second), Ok(Some(int(1))));
    let missing = text(&vm, "other");
    assert_eq!(dict::get(&mut vm, table, missing), Ok(None));
}

#[test]
fn keys_must_have_a_hash() {
    let (mut vm, _) = new_vm(true);
    let (table, members) = (dict::new(&vm), set::new(&vm));
    let items = list(&vm, vec![]);
    for result in [
        dict::set_item(&mut vm, table, items, int(1)),
        dict::get(&mut vm, table, items).map(drop),
        vm.delete_item(table, items),
        set::add(&mut vm, members, items),
        vm.contains(members, items).map(drop),
    ] {
        let expected = "TypeError: unhashable type: 'list'";
        assert_eq!(failure(&mut vm, result), expected);
    }
    // A damaged file can use a register without a value.
    assert!(dict::set_item(&mut vm, table, Value::UNSET, int(1)).is_err());
    assert!(set::add(&mut vm, members, Value::UNSET).is_err());
    assert_eq!(vm.len(table), Ok(0));
}

/// `CPython` starts the search again. The key is then missing, or it is found.
#[test]
fn a_comparison_can_change_the_dictionary() {
    let (mut vm, _) = new_vm(true);
    let clear = native!("__eq__", ANY, |vm, args| {
        let owner = owner(vm, args);
        vm.object_mut::<Dict>(owner)?.table.clear();
        Ok(Value::TRUE)
    });
    let stored = key(&mut vm, clear);
    let table = dict_of(&mut vm, &[(stored, int(5)), (int(2), int(6))]);
    give_owner(&mut vm, stored, table);
    assert_eq!(dict::get(&mut vm, table, int(1)), Ok(None));
    assert_eq!(vm.len(table), Ok(0));

    // The new value goes into the changed dictionary.
    dict::set_item(&mut vm, table, stored, int(5)).unwrap();
    dict::set_item(&mut vm, table, int(1), int(7)).unwrap();
    assert_eq!(repr(&mut vm, table), "{1: 7}");

    let clear = native!("__eq__", ANY, |vm, args| {
        let owner = owner(vm, args);
        vm.object_mut::<Set>(owner)?.table.clear();
        Ok(Value::TRUE)
    });
    let stored = key(&mut vm, clear);
    let members = set::new(&vm);
    set::add(&mut vm, members, stored).unwrap();
    give_owner(&mut vm, stored, members);
    assert_eq!(vm.contains(members, int(1)), Ok(false));
}

/// A table whose compared entry changes on every comparison keeps the search busy until
/// somebody stops it.
#[test]
fn a_search_without_an_end_can_be_stopped() {
    let (mut vm, _) = new_vm(false);
    let change = native!("__eq__", ANY, |vm, args| {
        let owner = owner(vm, args);
        let count = vm.intern("count").unwrap();
        let itself = args.rest(vm, 0).unwrap();
        let number = vm.get_attr(itself, count)?;
        let number = vm.binary(crate::types::Operator::Add, number, int(1))?;
        vm.set_attr(itself, count, number)?;
        if number == int(20) {
            vm.interrupt().request_stop();
        }
        let table = &mut vm.object_mut::<Dict>(owner)?.table;
        table.clear();
        table.insert_new(1, itself, int(5)).unwrap();
        Ok(Value::TRUE)
    });
    let stored = key(&mut vm, change);
    let count = vm.intern("count").unwrap();
    vm.set_attr(stored, count, int(0)).unwrap();
    let table = dict_of(&mut vm, &[(stored, int(5))]);
    give_owner(&mut vm, stored, table);
    let result = dict::get(&mut vm, table, int(1));
    assert_eq!(result, Err(Raised::Stopped));
}

/// Changing an unrelated key inside `__eq__` without rebuilding does not restart the lookup,
/// matching `CPython` 3.12 for both dicts and sets.
#[test]
fn a_lookup_keeps_going_when_eq_changes_an_unrelated_key() {
    let (mut vm, _) = new_vm(true);

    // Adding an unrelated key on each `__eq__` ends after one comparison instead of looping.
    let add_unrelated = native!("__eq__", ANY, |vm, args| {
        let owner = owner(vm, args);
        let table = &mut vm.object_mut::<Dict>(owner)?.table;
        let next = i64::try_from(table.len()).unwrap().saturating_add(10);
        table.insert_new(next, int(next), int(1)).unwrap();
        Ok(Value::FALSE)
    });
    let stored = key(&mut vm, add_unrelated);
    let table = dict_of(&mut vm, &[(stored, int(5))]);
    give_owner(&mut vm, stored, table);
    assert_eq!(dict::get(&mut vm, table, int(1)), Ok(None));
    assert_eq!(vm.len(table), Ok(2));

    // Removing an unrelated key while returning True keeps that match.
    let remove_unrelated = native!("__eq__", ANY, |vm, args| {
        let owner = owner(vm, args);
        let count = vm.intern("count").unwrap();
        let itself = args.rest(vm, 0).unwrap();
        let number = vm.get_attr(itself, count)?;
        let number = vm.binary(crate::types::Operator::Add, number, int(1))?;
        vm.set_attr(itself, count, number)?;
        let table = &mut vm.object_mut::<Dict>(owner)?.table;
        if let Some(last) = table.last_index().filter(|&index| index > 0) {
            table.remove(last);
        }
        Ok(Value::bool(number == int(1)))
    });
    let stored = key(&mut vm, remove_unrelated);
    let count = vm.intern("count").unwrap();
    vm.set_attr(stored, count, int(0)).unwrap();
    let table = dict_of(&mut vm, &[(stored, int(5)), (int(7), int(70))]);
    give_owner(&mut vm, stored, table);
    assert_eq!(dict::get(&mut vm, table, int(1)), Ok(Some(int(5))));
    assert_eq!(vm.len(table), Ok(1));

    // The same rule applies to sets.
    let add_to_set = native!("__eq__", ANY, |vm, args| {
        let owner = owner(vm, args);
        let table = &mut vm.object_mut::<Set>(owner)?.table;
        let next = i64::try_from(table.len()).unwrap().saturating_add(10);
        table.insert_new(next, int(next), ()).unwrap();
        Ok(Value::FALSE)
    });
    let stored = key(&mut vm, add_to_set);
    let members = set::new(&vm);
    set::add(&mut vm, members, stored).unwrap();
    give_owner(&mut vm, stored, members);
    assert_eq!(vm.contains(members, int(1)), Ok(false));
    assert_eq!(vm.len(members), Ok(2));
}

#[test]
fn a_mapping_gives_its_entries() {
    let (mut vm, _) = new_vm(true);
    let keys = native!("keys", ANY, |vm, _| vm.heap.alloc_str("ab"));
    let get_item = native!("__getitem__", ANY, |vm, args| {
        let key = argument(vm, args);
        vm.repr(key)
    });
    let (keys, get_item) = (method(&vm, keys), method(&vm, get_item));
    let mapping = object(&mut vm, &[("keys", keys), ("__getitem__", get_item)]);
    let a = text(&vm, "a");
    let table = dict_of(&mut vm, &[(a, int(1)), (int(5), int(6))]);
    let other = dict_of(&mut vm, &[(int(5), int(7)), (int(8), int(9))]);
    let result = rooted(&mut vm, &[mapping, table, other], |vm| {
        assert!(dict::merge_unique(vm, table, mapping)?.is_some());
        assert_eq!(dict::merge_unique(vm, table, other), Ok(Some(int(5))));
        assert_eq!(repr(vm, table), "{'a': 1, 5: 6}");
        dict::merge(vm, table, mapping)?;
        dict::merge_display(vm, table, other)?;
        dict::merge(vm, table, table)?;
        let empty = dict::new(vm);
        vm.with_roots(&[empty], |vm| {
            assert_eq!(dict::merge_unique(vm, empty, table), Ok(None));
            assert_eq!(vm.equal(empty, table), Ok(true));
            Ok(())
        })?;
        Ok(repr(vm, table))
    });
    assert_eq!(result.unwrap(), "{'a': \"'a'\", 5: 7, 'b': \"'b'\", 8: 9}");
    assert_at_rest(&vm);
}

#[test]
fn pairs_give_a_dictionary() {
    let (mut vm, _) = new_vm(true);
    let table = dict::new(&vm);
    let word = text(&vm, "ab");
    let pair = tuple_of(&vm, &[int(1), int(2)]);
    let short = tuple_of(&vm, &[int(1)]);
    let right = list(&vm, vec![word, pair]);
    let number = list(&vm, vec![int(1)]);
    let wrong = list(&vm, vec![word, short]);
    let result = rooted(&mut vm, &[table, right, number, wrong], |vm| {
        dict::update(vm, table, right)?;
        assert_eq!(repr(vm, table), "{'a': 'b', 1: 2}");
        for (pairs, expected) in [
            (
                number,
                "TypeError: cannot convert dictionary update sequence element #0 to a sequence",
            ),
            (
                wrong,
                "ValueError: dictionary update sequence element #1 has length 1; 2 is required",
            ),
            (int(5), "TypeError: 'int' object is not iterable"),
        ] {
            let result = dict::update(vm, table, pairs);
            assert_eq!(failure(vm, result), expected);
        }
        Ok(())
    });
    assert_eq!(result, Ok(()));
    assert_at_rest(&vm);
}

/// The other dictionary changes while its keys are compared.
#[test]
fn a_dictionary_must_not_grow_during_an_update() {
    let (mut vm, _) = new_vm(false);
    let grow = native!("__eq__", ANY, |vm, args| {
        let owner = owner(vm, args);
        dict::set_item(vm, owner, int(9), int(9))?;
        Ok(Value::FALSE)
    });
    let stored = key(&mut vm, grow);
    let table = dict_of(&mut vm, &[(stored, int(5))]);
    let other = dict_of(&mut vm, &[(int(1), int(1))]);
    give_owner(&mut vm, stored, other);
    let result = dict::merge(&mut vm, table, other);
    assert!(
        result
            .as_ref()
            .is_err_and(|raised| vm.is_error(raised, ErrorKind::RuntimeError))
    );
    let expected = "RuntimeError: dict mutated during update";
    assert_eq!(failure(&mut vm, result), expected);
}
