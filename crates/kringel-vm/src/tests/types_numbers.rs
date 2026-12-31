//! What Task 14 adds to `int`, `bool`, `float` and `bytes`, and what is still missing until then.

use super::*;
use crate::heap::{Bytes, Float};
use crate::types::{Operator, UnaryOperator};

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
    let [to_int, to_float] = [TypeId::INT, TypeId::FLOAT].map(|id| vm.type_value(id));
    let cases = [
        (vm.call(to_int, &[word]), "converting a value to 'int'"),
        (vm.call(to_float, &[word]), "converting a value to 'float'"),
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
        (
            vm.binary(Operator::Mod, data, int(1)),
            "the operator '%' of 'bytes'",
        ),
        (vm.format(int(1), word), "formatting an 'int'"),
        (vm.format(half, word), "formatting a 'float'"),
    ];
    for (result, feature) in cases {
        assert_eq!(result, Err(Raised::not_supported(feature)));
    }
}
