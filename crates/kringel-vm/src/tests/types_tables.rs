//! What Task 12 adds to `dict`, its views, `set` and `frozenset`, and what is still missing until then.

use super::*;
use crate::types::{Comparison, Operator, dict, set};

/// Remove a line here when the engine supports it.
#[test]
fn missing_features_say_so() {
    let (mut vm, _) = new_vm(false);
    let table = dict::new(&vm);
    let members = set::new(&vm);
    let frozen = vm.type_object(TypeId::FROZEN_SET).value;
    let frozen = vm.call(frozen, &[]).unwrap();
    let keys = vm.intern("keys");
    let keys = vm.get_attr(table, keys).unwrap();
    let keys = vm.call(keys, &[]).unwrap();
    let missing = method(&vm, native!("__missing__", ANY, |_, _| Ok(int(7))));
    let with_default = class(&mut vm, "D", TypeId::DICT, &[("__missing__", missing)]);
    let with_default = vm.type_object(with_default).value;
    let with_default = vm.call(with_default, &[]).unwrap();
    let reversed = vm.type_object(TypeId::REVERSED).value;
    let cases = [
        (vm.call(reversed, &[table]), "reversing a 'dict'"),
        (vm.call(reversed, &[keys]), "reversing a 'dict_keys'"),
        (vm.get_item(with_default, int(1)), "'__missing__'"),
        (
            vm.binary(Operator::Or, table, table),
            "combining dictionaries",
        ),
        (
            vm.in_place(Operator::Or, table, table),
            "combining dictionaries",
        ),
        (
            vm.compare(Comparison::Eq, keys, keys),
            "comparing a view of a 'dict'",
        ),
        (
            vm.binary(Operator::And, keys, keys),
            "calculating with a view of a 'dict'",
        ),
        (
            vm.compare(Comparison::Lt, members, members),
            "the order of two sets",
        ),
        (
            vm.binary(Operator::And, members, members),
            "calculating with a 'set'",
        ),
        (
            vm.in_place(Operator::And, members, members),
            "changing a 'set' with an operator",
        ),
        (vm.hash(frozen).map(int), "the hash of a 'frozenset'"),
        (
            vm.contains(members, members).map(Value::bool),
            "the hash of a 'frozenset'",
        ),
    ];
    for (result, feature) in cases {
        assert_eq!(result, Err(Raised::not_supported(feature)));
    }
}
