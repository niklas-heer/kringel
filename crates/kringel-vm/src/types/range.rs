//! `range`.

use crate::error::{ErrorKind, Raised};
use crate::heap::{Range, TypeId};
use crate::types::class::NEW_LATER;
use crate::types::{Comparison, TypeSpec, methods};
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
    ],
    new: Some(NEW_LATER),
    ..TypeSpec::built_in(TypeId::RANGE)
};

pub fn len(vm: &mut Vm, value: Value) -> Result<usize, Raised> {
    let length = vm.object::<Range>(value)?.length;
    let length = vm.index_or(length, ErrorKind::OverflowError)?;
    Ok(usize::try_from(length).unwrap_or(0))
}

/// Ranges have no order.
pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    let is_range = |value| vm.heap.get::<Range>(value).is_some();
    if !is_range(left) || !is_range(right) || !matches!(op, Comparison::Eq | Comparison::Ne) {
        return Ok(None);
    }
    Err(Raised::not_supported("comparing a 'range'"))
}

pub fn iter(_vm: &mut Vm, _range: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("iterating over a 'range'"))
}

pub fn hash(_vm: &mut Vm, _range: Value) -> Result<i64, Raised> {
    Err(Raised::not_supported("the hash of a 'range'"))
}

pub fn repr(_vm: &mut Vm, _range: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a 'range'"))
}

pub fn contains(_vm: &mut Vm, _range: Value, _item: Value) -> Result<bool, Raised> {
    Err(Raised::not_supported("searching in a 'range'"))
}

pub fn get_item(_vm: &mut Vm, _range: Value, _key: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("reading from a 'range'"))
}
