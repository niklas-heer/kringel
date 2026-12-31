//! `slice`.

use crate::error::Raised;
use crate::heap::{Slice, TypeId};
use crate::types::class::NEW_LATER;
use crate::types::{Comparison, TypeSpec, methods};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        methods::REPR,
        methods::EQ,
        methods::NE,
        methods::LT,
        methods::LE,
        methods::GT,
        methods::GE,
    ],
    new: Some(NEW_LATER),
    hashable: false,
    ..TypeSpec::built_in(TypeId::SLICE)
};

pub fn compare(
    vm: &mut Vm,
    _op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    if !(vm.heap.get::<Slice>(left).is_some() && vm.heap.get::<Slice>(right).is_some()) {
        return Ok(None);
    }
    Err(Raised::not_supported("comparing a 'slice'"))
}

pub fn hash(_vm: &mut Vm, _slice: Value) -> Result<i64, Raised> {
    Err(Raised::not_supported("the hash of a 'slice'"))
}

pub fn repr(_vm: &mut Vm, _slice: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a 'slice'"))
}
