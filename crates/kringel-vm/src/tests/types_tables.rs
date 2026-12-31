//! `dict`, its views, `set` and `frozenset`, where a program cannot see enough. The rules of
//! Python are in `tests/cases/dicts.py` and `tests/cases/sets.py`.

use super::*;
use crate::heap::{Dict, Set};
use crate::types::{Comparison, Operator, dict, set};

fn call_method(vm: &mut Vm, object: Value, name: &str, arguments: &[Value]) -> Value {
    let name = vm.intern(name);
    let method = vm.get_attr(object, name).unwrap();
    vm.call(method, arguments).unwrap()
}

fn set_of(vm: &mut Vm, items: impl IntoIterator<Item = i64>) -> Value {
    let set = set::new(vm);
    for item in items {
        set::add(vm, set, int(item)).unwrap();
    }
    set
}

fn dict_of(vm: &mut Vm, keys: impl IntoIterator<Item = i64>) -> Value {
    let dict = dict::new(vm);
    for key in keys {
        dict::set_item(vm, dict, int(key), int(key)).unwrap();
    }
    dict
}

/// A lookup that is running trusts the version, so it must never go back.
#[test]
fn every_change_of_a_whole_table_changes_the_version() {
    let (mut vm, _) = new_vm(false);
    let members = set_of(&mut vm, 0..20);
    let other = set_of(&mut vm, 10..30);
    let version = |vm: &Vm| vm.object::<Set>(members).unwrap().table.version();
    let mut last = version(&vm);
    for op in [Operator::And, Operator::Or, Operator::Sub, Operator::Xor] {
        vm.in_place(op, members, other).unwrap();
        assert!(version(&vm) > last, "{}", op.symbol());
        last = version(&vm);
    }
    call_method(&mut vm, members, "clear", &[]);
    assert!(version(&vm) > last);
    last = version(&vm);
    call_method(&mut vm, members, "update", &[other]);
    assert!(version(&vm) > last);

    let table = dict::new(&vm);
    let other = dict_of(&mut vm, 0..20);
    dict::set_item(&mut vm, table, int(1), int(1)).unwrap();
    call_method(&mut vm, table, "clear", &[]);
    let last = vm.object::<Dict>(table).unwrap().table.version();
    call_method(&mut vm, table, "update", &[other]);
    assert!(vm.object::<Dict>(table).unwrap().table.version() > last);
    assert_eq!(vm.len(table), Ok(20));
}

/// Updating with keys that are there already must not make the table larger.
#[test]
fn known_keys_need_no_more_memory() {
    let (mut vm, _) = new_vm(false);
    let (table, more) = (dict_of(&mut vm, 0..40), dict_of(&mut vm, 0..40));
    let (members, others) = (set_of(&mut vm, 0..40), set_of(&mut vm, 0..40));
    let bytes = |vm: &Vm| {
        let table = &vm.object::<Dict>(table).unwrap().table;
        let members = &vm.object::<Set>(members).unwrap().table;
        (table.owned_bytes(), members.owned_bytes())
    };
    let before = bytes(&vm);
    for _ in 0..10 {
        vm.in_place(Operator::Or, table, more).unwrap();
        vm.in_place(Operator::Or, members, others).unwrap();
    }
    assert_eq!(bytes(&vm), before);
}

/// The memory of a table that comes from a copy counts too.
#[test]
fn a_copied_table_reports_its_memory() {
    let (mut vm, _) = new_vm(false);
    let count = if cfg!(miri) { 100 } else { 10_000 };
    let (table, members) = (dict_of(&mut vm, 0..count), set_of(&mut vm, 0..count));
    let (new_table, new_members) = (dict::new(&vm), set::new(&vm));
    let least = usize::try_from(count).unwrap().strict_mul(16);
    for (new, old) in [(new_table, table), (new_members, members)] {
        let before = vm.heap.bytes();
        call_method(&mut vm, new, "update", &[old]);
        assert!(vm.heap.bytes().strict_sub(before) >= least);
        let before = vm.heap.bytes();
        call_method(&mut vm, new, "copy", &[]);
        assert!(vm.heap.bytes().strict_sub(before) >= least);
    }
}

/// A long loop in Rust must end when the host wants it, also without Python code in it.
#[test]
fn long_operations_can_be_stopped() {
    type Run = fn(&mut Vm, Value, Value) -> Result<Value, Raised>;

    let (mut vm, _) = new_vm(false);
    let (left, right) = (set_of(&mut vm, 0..20), set_of(&mut vm, 0..30));
    let (first, second) = (dict_of(&mut vm, 0..20), dict_of(&mut vm, 0..20));
    let keys = call_method(&mut vm, first, "keys", &[]);
    let other_keys = call_method(&mut vm, second, "keys", &[]);
    let runs: [(Run, Value, Value); 7] = [
        (|vm, a, b| vm.binary(Operator::And, a, b), left, right),
        (|vm, a, b| vm.binary(Operator::Sub, a, b), left, right),
        (|vm, a, b| vm.binary(Operator::Xor, a, b), left, right),
        (|vm, a, b| vm.compare(Comparison::Lt, a, b), left, right),
        (|vm, a, b| vm.binary(Operator::Or, a, b), first, second),
        (|vm, a, b| vm.binary(Operator::And, a, b), keys, other_keys),
        (
            |vm, a, b| vm.compare(Comparison::Eq, a, b),
            keys,
            other_keys,
        ),
    ];
    for (run, left, right) in runs {
        assert!(run(&mut vm, left, right).is_ok());
        vm.interrupt().request_stop();
        assert_eq!(run(&mut vm, left, right), Err(Raised::Stopped));
        assert!(vm.take_stop_request());
        assert_at_rest(&vm);
    }
}

/// A view gives its dictionary to `mappingproxy`, which Task 15 completes.
#[test]
fn a_view_knows_its_dictionary() {
    let (mut vm, _) = new_vm(false);
    let table = dict_of(&mut vm, 0..2);
    let name = vm.intern("mapping");
    for view in ["keys", "values", "items"] {
        let view = call_method(&mut vm, table, view, &[]);
        let proxy = vm.get_attr(view, name).unwrap();
        assert_eq!(vm.type_of(proxy), TypeId::MAPPING_PROXY);
        let proxy = vm.object::<crate::heap::MappingProxy>(proxy).unwrap();
        assert_eq!(proxy.object, table);
    }
}
