//! `bytes`.

use crate::error::Raised;
use crate::heap::{Bytes, IteratorState, TypeId};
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
        methods::MOD,
        methods::RMOD,
    ],
    new: Some(NEW_LATER),
    can_be_base: true,
    ..TypeSpec::built_in(TypeId::BYTES)
};

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<Bytes>(value)?.data.len())
}

pub fn iter(vm: &Vm, bytes: Value) -> Result<Value, Raised> {
    let state = IteratorState::Bytes { bytes, index: 0 };
    Ok(vm.heap.alloc_iterator(state))
}

pub fn compare(
    vm: &mut Vm,
    _op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    if !(vm.heap.get::<Bytes>(left).is_some() && vm.heap.get::<Bytes>(right).is_some()) {
        return Ok(None);
    }
    Err(Raised::not_supported("comparing 'bytes'"))
}

/// Returns `None` where `CPython` does not support the operands either.
pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let is_own = |value| vm.heap.get::<Bytes>(value).is_some();
    let is_int = |value| vm.as_int(value).is_some();
    let is_known = match op {
        Operator::Add => is_own(left) && is_own(right),
        Operator::Mul => is_own(left) && is_int(right) || is_int(left) && is_own(right),
        _ => false,
    };
    if !is_known {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with 'bytes'"))
}

pub fn hash(_vm: &mut Vm, _value: Value) -> Result<i64, Raised> {
    Err(Raised::not_supported("the hash of 'bytes'"))
}

pub fn repr(_vm: &mut Vm, _value: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of 'bytes'"))
}

pub fn contains(_vm: &mut Vm, _bytes: Value, _part: Value) -> Result<bool, Raised> {
    Err(Raised::not_supported("searching in 'bytes'"))
}

pub fn get_item(_vm: &mut Vm, _bytes: Value, _key: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("reading from 'bytes'"))
}
