//! `list`.

use crate::error::Raised;
use crate::heap::{IteratorState, List, TypeId};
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
        methods::SET_ITEM,
        methods::DEL_ITEM,
        methods::REPR,
        methods::EQ,
        methods::NE,
        methods::LT,
        methods::LE,
        methods::GT,
        methods::GE,
        methods::ADD,
        methods::MUL,
        methods::RMUL,
        methods::IADD,
        methods::IMUL,
    ],
    new: Some(NEW_LATER),
    can_be_base: true,
    hashable: false,
    ..TypeSpec::built_in(TypeId::LIST)
};

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<List>(value)?.items.len())
}

pub fn iter(vm: &Vm, list: Value) -> Result<Value, Raised> {
    let state = IteratorState::List { list, index: 0 };
    Ok(vm.heap.alloc_iterator(state))
}

pub fn compare(
    vm: &mut Vm,
    _op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    if !(vm.heap.get::<List>(left).is_some() && vm.heap.get::<List>(right).is_some()) {
        return Ok(None);
    }
    Err(Raised::not_supported("comparing a 'list'"))
}

/// Returns `None` where `CPython` does not support the operands either.
pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let is_own = |value| vm.heap.get::<List>(value).is_some();
    let is_int = |value| vm.as_int(value).is_some();
    let is_known = match op {
        Operator::Add => is_own(left) && is_own(right),
        Operator::Mul => is_own(left) && is_int(right) || is_int(left) && is_own(right),
        _ => false,
    };
    if !is_known {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with a 'list'"))
}

/// Changes the list itself, for `+=` and `*=`.
pub fn in_place(
    _vm: &mut Vm,
    op: Operator,
    _list: Value,
    _other: Value,
) -> Result<Option<Value>, Raised> {
    if !matches!(op, Operator::Add | Operator::Mul) {
        return Ok(None);
    }
    Err(Raised::not_supported("changing a 'list' with an operator"))
}

pub fn repr(_vm: &mut Vm, _list: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a 'list'"))
}

pub fn contains(_vm: &mut Vm, _list: Value, _item: Value) -> Result<bool, Raised> {
    Err(Raised::not_supported("searching in a 'list'"))
}

pub fn get_item(_vm: &mut Vm, _list: Value, _key: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("reading from a 'list'"))
}

pub fn set_item(_vm: &mut Vm, _list: Value, _key: Value, _item: Value) -> Result<(), Raised> {
    Err(Raised::not_supported("changing a 'list'"))
}

pub fn delete_item(_vm: &mut Vm, _list: Value, _key: Value) -> Result<(), Raised> {
    Err(Raised::not_supported("changing a 'list'"))
}
