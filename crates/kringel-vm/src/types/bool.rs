//! `bool`, which is a subclass of `int`.

use crate::error::Raised;
use crate::heap::TypeId;
use crate::native::{NativeSpec, Parameters};
use crate::types::str::TextBuilder;
use crate::types::{Operator, TypeSpec, int, methods};
use crate::value::{MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    base: Some(TypeId::INT),
    methods: &[
        &methods::REPR,
        &methods::AND,
        &methods::RAND,
        &methods::OR,
        &methods::ROR,
        &methods::XOR,
        &methods::RXOR,
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "object"]).optional(1),
        |vm, args| {
            args.class(vm, TypeId::BOOL)?;
            // Without an argument, the result is `False`.
            let value = args.get(vm, 1).unwrap_or(Value::FALSE);
            vm.truth(value).map(Value::bool)
        },
    )),
    ..TypeSpec::built_in(TypeId::BOOL)
};

pub fn repr(vm: &Vm, value: Value) -> Result<Value, Raised> {
    vm.heap.alloc_str_ascii(name(value))
}

pub fn write_repr(vm: &Vm, text: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    text.push(vm, name(value))
}

fn name(value: Value) -> &'static str {
    if value == Value::TRUE {
        "True"
    } else {
        "False"
    }
}

pub fn format(vm: &mut Vm, value: Value, spec: Value) -> Result<Value, Raised> {
    int::format(vm, value, spec)
}

/// `&`, `|` and `^` of two truth values give a truth value. All others are those of `int`.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let answer = int::binary_operator(vm, op, left, right)?;
    let is_bool = |value| matches!(value, Value::TRUE | Value::FALSE);
    let keeps_type = matches!(op, Operator::And | Operator::Or | Operator::Xor);
    if keeps_type && is_bool(left) && is_bool(right) {
        let is_true = answer.into_option() == Some(Value::from_i32(1));
        return Ok(MaybeValue::some(Value::bool(is_true)));
    }
    Ok(answer)
}
