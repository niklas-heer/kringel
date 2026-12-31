//! `bool`, which is a subclass of `int`.

use crate::error::Raised;
use crate::heap::TypeId;
use crate::native::{NativeSpec, Parameters};
use crate::types::str::TextBuilder;
use crate::types::{Operator, TypeSpec, int, methods};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    base: Some(TypeId::INT),
    methods: &[methods::REPR],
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

/// `&`, `|` and `^` of two truth values will not be the same as those of `int`.
pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    int::binary_operator(vm, op, left, right)
}
