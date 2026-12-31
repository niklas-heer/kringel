//! `str`.

use crate::error::Raised;
use crate::heap::{IteratorState, Str, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::types::class::NEW_LATER;
use crate::types::{Comparison, Operator, TypeSpec, methods};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        methods::LEN,
        methods::ITER,
        methods::CONTAINS,
        methods::GET_ITEM,
        methods::REPR,
        methods::FORMAT,
        methods::HASH,
        methods::EQ,
        methods::NE,
        methods::LT,
        methods::LE,
        methods::GT,
        methods::GE,
        methods::ADD,
        methods::MUL,
        methods::RMUL,
        methods::MOD,
        methods::RMOD,
        NativeSpec::new("__str__", Parameters::SELF, |vm, args| {
            let value = args.receiver(vm);
            if vm.type_of(value) == TypeId::STR {
                return Ok(value);
            }
            let text = vm.heap.str(value).map_or("", |text| text.as_str());
            vm.heap.alloc_str(text)
        }),
    ],
    new: Some(NEW_LATER),
    can_be_base: true,
    ..TypeSpec::built_in(TypeId::STR)
};

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.heap.str(value).map_or(0, Str::char_len))
}

pub fn hash(vm: &Vm, value: Value) -> i64 {
    vm.heap.str(value).map_or(0, Str::hash)
}

pub fn iter(vm: &Vm, text: Value) -> Result<Value, Raised> {
    let state = IteratorState::Str { text, offset: 0 };
    Ok(vm.heap.alloc_iterator(state))
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    let (Some(left), Some(right)) = (vm.heap.str(left), vm.heap.str(right)) else {
        return Ok(None);
    };
    // The order of the bytes in UTF-8 is that of the characters.
    let order = left.as_str().cmp(right.as_str());
    Ok(Some(op.accepts(order)))
}

/// Returns `None` where `CPython` does not support the operands either.
pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let is_str = |value| vm.heap.str(value).is_some();
    let is_int = |value| vm.as_int(value).is_some();
    let is_known = match op {
        Operator::Add => is_str(left) && is_str(right),
        Operator::Mul => is_str(left) && is_int(right) || is_int(left) && is_str(right),
        Operator::Mod => is_str(left),
        _ => false,
    };
    if !is_known {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with a 'str'"))
}

pub fn format(vm: &mut Vm, value: Value, spec: Value) -> Result<Value, Raised> {
    let is_empty = vm
        .heap
        .str(spec)
        .is_none_or(|spec| spec.as_str().is_empty());
    if is_empty {
        return vm.str(value);
    }
    Err(Raised::not_supported("formatting a 'str'"))
}

pub fn repr(_vm: &mut Vm, _value: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a 'str'"))
}

pub fn contains(_vm: &mut Vm, _text: Value, _part: Value) -> Result<bool, Raised> {
    Err(Raised::not_supported("searching in a 'str'"))
}

pub fn get_item(_vm: &mut Vm, _text: Value, _key: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("reading from a 'str'"))
}
