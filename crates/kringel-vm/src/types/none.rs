//! The types that have one value each: `None`, `...` and `NotImplemented`.

use crate::error::Raised;
use crate::heap::TypeId;
use crate::native::{NativeSpec, Parameters};
use crate::types::str::TextBuilder;
use crate::types::{TypeSpec, methods};
use crate::value::Value;
use crate::vm::Vm;

/// The type of registers without a value. Programs never see it.
pub static UNSET: TypeSpec = TypeSpec::built_in(TypeId::UNSET);

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[&methods::REPR, &methods::BOOL],
    new: Some(NEW),
    ..TypeSpec::built_in(TypeId::NONE)
};

pub static ELLIPSIS: TypeSpec = TypeSpec {
    methods: &[&methods::REPR],
    new: Some(NEW),
    ..TypeSpec::built_in(TypeId::ELLIPSIS)
};

pub static NOT_IMPLEMENTED: TypeSpec = TypeSpec {
    methods: &[&methods::REPR],
    new: Some(NEW),
    missing: "__bool__",
    ..TypeSpec::built_in(TypeId::NOT_IMPLEMENTED)
};

/// `type(None)()` returns `None` itself.
const NEW: NativeSpec = NativeSpec::new(
    "__new__",
    Parameters::positional(&["cls"]).rest().extra_keywords(),
    |vm, args| {
        let class = args.class(vm, TypeId::OBJECT)?;
        if args.rest_len() > 0 || args.extra_keywords(vm).is_some() {
            let name = &vm.type_object(class).name;
            return Err(Raised::type_error(format!("{name} takes no arguments")));
        }
        Ok(match class {
            TypeId::ELLIPSIS => Value::ELLIPSIS,
            TypeId::NOT_IMPLEMENTED => Value::NOT_IMPLEMENTED,
            _ => Value::NONE,
        })
    },
);

pub fn repr(vm: &Vm, value: Value) -> Result<Value, Raised> {
    vm.heap.alloc_str_ascii(name(value))
}

pub fn write_repr(vm: &Vm, text: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    text.push(vm, name(value))
}

fn name(value: Value) -> &'static str {
    match value {
        Value::ELLIPSIS => "Ellipsis",
        Value::NOT_IMPLEMENTED => "NotImplemented",
        _ => "None",
    }
}
