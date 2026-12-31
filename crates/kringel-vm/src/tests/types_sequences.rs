//! What Task 11 adds to `list`, `tuple`, `range`, `slice` and `sorted`, and what is still missing until then.

use super::*;
use crate::types::{Comparison, Operator, slice};

/// Remove a line here when the engine supports it.
#[test]
fn missing_features_say_so() {
    let (mut vm, _) = new_vm(false);
    let items = list(&vm, vec![int(1), int(2)]);
    let pair = vm.heap.alloc_tuple(&[int(1), int(2)]).unwrap();
    let range = vm.type_object(TypeId::RANGE).value;
    let range = vm.call(range, &[int(3)]).unwrap();
    let part = slice::new(&vm, int(0), int(1), Value::NONE);
    let index = method(&vm, native!("__index__", ANY, |_, _| Ok(int(2))));
    let index = object(&mut vm, &[("__index__", index)]);
    let reversed = vm.type_object(TypeId::REVERSED).value;
    let cases = [
        (vm.call(reversed, &[items]), "reversing a 'list'"),
        (vm.call(reversed, &[range]), "reversing a 'range'"),
        (vm.get_item(items, part), "a slice of a sequence"),
        (vm.get_item(pair, part), "a slice of a sequence"),
        (vm.get_item(range, part), "a slice of a sequence"),
        (
            vm.binary(Operator::Add, items, items),
            "calculating with a 'list'",
        ),
        (
            vm.binary(Operator::Mul, index, items),
            "calculating with a 'list'",
        ),
        (
            vm.in_place(Operator::Mul, items, index),
            "changing a 'list' with an operator",
        ),
        (
            vm.binary(Operator::Add, pair, pair),
            "calculating with a 'tuple'",
        ),
        (
            vm.binary(Operator::Mul, pair, index),
            "calculating with a 'tuple'",
        ),
        (
            vm.compare(Comparison::Eq, range, range),
            "comparing a 'range'",
        ),
        (vm.hash(range).map(int), "the hash of a 'range'"),
        (
            vm.compare(Comparison::Lt, part, part),
            "comparing a 'slice'",
        ),
        (vm.hash(part).map(int), "the hash of a 'slice'"),
        (
            vm.sort(vec![int(1), Value::NONE], None, false)
                .map(|items| list(&vm, items)),
            "sorting these values",
        ),
        (
            vm.sort(vec![], Some(items), false)
                .map(|items| list(&vm, items)),
            "sorting with a 'key'",
        ),
    ];
    for (result, feature) in cases {
        assert_eq!(result, Err(Raised::not_supported(feature)));
    }
}
