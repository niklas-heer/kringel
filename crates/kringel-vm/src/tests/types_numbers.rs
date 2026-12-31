//! What Task 14 adds to `int`, `bool`, `float` and `bytes`, and what is still missing until then.

use super::*;
use crate::heap::{Bytes, Float};
use crate::types::{Operator, UnaryOperator, slice};

/// Remove a line here when the engine supports it.
#[test]
fn missing_features_say_so() {
    let (mut vm, _) = new_vm(false);
    let word = text(&vm, "ab");
    let half = Value::float(0.5);
    let own = class(&mut vm, "F", TypeId::FLOAT, &[]);
    let own = vm.alloc_as(Float { value: 1.0 }, own);
    let data = Box::from(*b"ab");
    let data = vm.heap.alloc(Bytes { data });
    let part = slice::new(&vm, int(0), int(1), Value::NONE);
    let index = method(&vm, native!("__index__", ANY, |_, _| Ok(int(2))));
    let index = object(&mut vm, &[("__index__", index)]);
    let [to_int, to_float, to_bytes] =
        [TypeId::INT, TypeId::FLOAT, TypeId::BYTES].map(|id| vm.type_object(id).value);
    let cases = [
        (vm.call(to_int, &[word]), "converting a value to 'int'"),
        (vm.call(to_float, &[word]), "converting a value to 'float'"),
        (vm.call(to_bytes, &[word]), "converting a value to 'bytes'"),
        (
            vm.binary(Operator::Add, half, int(1)),
            "calculating with a 'float'",
        ),
        (
            vm.binary(Operator::Sub, int(1), own),
            "calculating with a 'float'",
        ),
        (
            vm.unary(UnaryOperator::Neg, own),
            "calculating with a 'float'",
        ),
        (vm.binary(Operator::And, int(1), int(1)), "the operator '&'"),
        (vm.unary(UnaryOperator::Invert, int(1)), "the operator '~'"),
        (vm.format(int(1), word), "formatting an 'int'"),
        (vm.format(half, word), "formatting a 'float'"),
        (vm.get_item(data, part), "a slice of a sequence"),
        (
            vm.binary(Operator::Add, data, data),
            "calculating with 'bytes'",
        ),
        (
            vm.binary(Operator::Mul, index, data),
            "calculating with 'bytes'",
        ),
    ];
    for (result, feature) in cases {
        assert_eq!(result, Err(Raised::not_supported(feature)));
    }
}
