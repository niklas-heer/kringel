//! `set` and `frozenset`.

use crate::error::Raised;
use crate::heap::{Set, TypeId};
use crate::types::class::NEW_LATER;
use crate::types::{Comparison, Operator, TypeSpec, methods};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        methods::LEN,
        methods::ITER,
        methods::CONTAINS,
        methods::REPR,
        methods::EQ,
        methods::NE,
        methods::LT,
        methods::LE,
        methods::GT,
        methods::GE,
        methods::AND,
        methods::RAND,
        methods::OR,
        methods::ROR,
        methods::SUB,
        methods::RSUB,
        methods::XOR,
        methods::RXOR,
        methods::IAND,
        methods::IOR,
        methods::ISUB,
        methods::IXOR,
    ],
    new: Some(NEW_LATER),
    can_be_base: true,
    hashable: false,
    ..TypeSpec::built_in(TypeId::SET)
};

pub static FROZEN_SET: TypeSpec = TypeSpec {
    methods: &[
        methods::LEN,
        methods::ITER,
        methods::CONTAINS,
        methods::REPR,
        methods::HASH,
        methods::EQ,
        methods::NE,
        methods::LT,
        methods::LE,
        methods::GT,
        methods::GE,
        methods::AND,
        methods::RAND,
        methods::OR,
        methods::ROR,
        methods::SUB,
        methods::RSUB,
        methods::XOR,
        methods::RXOR,
    ],
    new: Some(NEW_LATER),
    can_be_base: true,
    ..TypeSpec::built_in(TypeId::FROZEN_SET)
};

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<Set>(value)?.table.len())
}

pub fn compare(
    vm: &mut Vm,
    _op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    if !(vm.heap.get::<Set>(left).is_some() && vm.heap.get::<Set>(right).is_some()) {
        return Ok(None);
    }
    Err(Raised::not_supported("comparing a 'set'"))
}

const fn is_set_operator(op: Operator) -> bool {
    matches!(
        op,
        Operator::And | Operator::Or | Operator::Sub | Operator::Xor
    )
}

/// Unlike the methods with the same meaning, the operators need two sets.
pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let is_set = |value| vm.heap.get::<Set>(value).is_some();
    if !is_set_operator(op) || !is_set(left) || !is_set(right) {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with a 'set'"))
}

/// Changes the set itself, for `|=` and the others.
pub fn in_place(
    vm: &mut Vm,
    op: Operator,
    _set: Value,
    other: Value,
) -> Result<Option<Value>, Raised> {
    if !is_set_operator(op) || vm.heap.get::<Set>(other).is_none() {
        return Ok(None);
    }
    Err(Raised::not_supported("changing a 'set' with an operator"))
}

pub fn iter(_vm: &mut Vm, _set: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("iterating over a 'set'"))
}

pub fn hash(_vm: &mut Vm, _set: Value) -> Result<i64, Raised> {
    Err(Raised::not_supported("the hash of a 'frozenset'"))
}

pub fn repr(_vm: &mut Vm, _set: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a 'set'"))
}

pub fn contains(_vm: &mut Vm, _set: Value, _item: Value) -> Result<bool, Raised> {
    Err(Raised::not_supported("searching in a 'set'"))
}
