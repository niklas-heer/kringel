//! Functions, methods and the cells that functions share.

use crate::error::Raised;
use crate::heap::{BoundMethod, Function, NativeFunction, NativeKind, TypeId};
use crate::types::class::address;
use crate::types::{Comparison, TypeSpec, methods};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[methods::REPR],
    ..TypeSpec::built_in(TypeId::FUNCTION)
};

pub static BUILT_IN_FUNCTION: TypeSpec = TypeSpec {
    methods: &[methods::REPR],
    ..TypeSpec::built_in(TypeId::BUILT_IN_FUNCTION)
};

pub static METHOD_DESCRIPTOR: TypeSpec = TypeSpec {
    methods: &[methods::REPR],
    ..TypeSpec::built_in(TypeId::METHOD_DESCRIPTOR)
};

pub static BOUND_METHOD: TypeSpec = TypeSpec {
    methods: &[methods::REPR, methods::EQ, methods::NE, methods::HASH],
    ..TypeSpec::built_in(TypeId::BOUND_METHOD)
};

pub static CELL: TypeSpec = TypeSpec::built_in(TypeId::CELL);

/// `repr` of everything that is called directly.
pub fn repr(vm: &Vm, value: Value) -> Result<Value, Raised> {
    if let Some(function) = vm.heap.get::<Function>(value) {
        let name = vm.interpreter.qualified_name(function.code);
        let address = address(value);
        return vm
            .heap
            .alloc_str(&format!("<function {name} at {address:#x}>"));
    }
    let function = vm.object::<NativeFunction>(value)?;
    let name = function.function.name;
    let text = match function.kind {
        NativeKind::Method(class) => {
            let class = &vm.type_object(class).name;
            let kind = if name.starts_with("__") {
                "slot wrapper"
            } else {
                "method"
            };
            format!("<{kind} '{name}' of '{class}' objects>")
        }
        _ => format!("<built-in function {name}>"),
    };
    vm.heap.alloc_str(&text)
}

pub fn repr_method(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let method = vm.object::<BoundMethod>(value)?;
    let (function, receiver) = (method.function, method.receiver);
    if let Some(function) = vm.heap.get::<NativeFunction>(function) {
        let name = function.function.name;
        let class = vm.type_name(receiver);
        let address = address(receiver);
        let text = format!("<built-in method {name} of {class} object at {address:#x}>");
        return vm.heap.alloc_str(&text);
    }
    let receiver = vm.repr(receiver)?;
    let receiver = vm.heap.str(receiver).map_or("", |text| text.as_str());
    let name = match vm.heap.get::<Function>(function) {
        Some(function) => vm.interpreter.qualified_name(function.code),
        None => "?",
    };
    vm.heap
        .alloc_str(&format!("<bound method {name} of {receiver}>"))
}

/// Two methods are equal if they have the same function and the same object.
pub fn compare_methods(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    let method = |value| vm.heap.get::<BoundMethod>(value);
    let (Some(left), Some(right)) = (method(left), method(right)) else {
        return Ok(None);
    };
    let is_equal = left.function == right.function && left.receiver == right.receiver;
    Ok(match op {
        Comparison::Eq => Some(is_equal),
        Comparison::Ne => Some(!is_equal),
        _ => None,
    })
}

pub fn hash_method(vm: &mut Vm, value: Value) -> Result<i64, Raised> {
    let method = vm.object::<BoundMethod>(value)?;
    let (function, receiver) = (method.function, method.receiver);
    let hash = vm.hash(function)?;
    Ok(hash ^ crate::protocol::identity_hash(receiver))
}
