//! `tuple`.

use crate::error::Raised;
use crate::heap::{IteratorState, TypeId};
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
    ],
    new: Some(NEW_LATER),
    can_be_base: true,
    ..TypeSpec::built_in(TypeId::TUPLE)
};

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.tuple(value).map_or(0, <[Value]>::len))
}

pub fn iter(vm: &Vm, tuple: Value) -> Result<Value, Raised> {
    let state = IteratorState::Tuple { tuple, index: 0 };
    Ok(vm.heap.alloc_iterator(state))
}

pub fn compare(
    vm: &mut Vm,
    _op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    if !(vm.tuple(left).is_some() && vm.tuple(right).is_some()) {
        return Ok(None);
    }
    Err(Raised::not_supported("comparing a 'tuple'"))
}

/// Returns `None` where `CPython` does not support the operands either.
pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let is_own = |value| vm.tuple(value).is_some();
    let is_int = |value| vm.as_int(value).is_some();
    let is_known = match op {
        Operator::Add => is_own(left) && is_own(right),
        Operator::Mul => is_own(left) && is_int(right) || is_int(left) && is_own(right),
        _ => false,
    };
    if !is_known {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with a 'tuple'"))
}

pub fn hash(_vm: &mut Vm, _tuple: Value) -> Result<i64, Raised> {
    Err(Raised::not_supported("the hash of a 'tuple'"))
}

pub fn repr(_vm: &mut Vm, _tuple: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a 'tuple'"))
}

pub fn contains(_vm: &mut Vm, _tuple: Value, _item: Value) -> Result<bool, Raised> {
    Err(Raised::not_supported("searching in a 'tuple'"))
}

pub fn get_item(_vm: &mut Vm, _tuple: Value, _key: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("reading from a 'tuple'"))
}
