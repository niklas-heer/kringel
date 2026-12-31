//! `float`.

use crate::error::Raised;
use crate::heap::TypeId;
use crate::types::class::NEW_LATER;
use crate::types::{Comparison, Operator, TypeSpec, UnaryOperator};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    new: Some(NEW_LATER),
    can_be_base: true,
    ..TypeSpec::built_in(TypeId::FLOAT)
};

fn are_numbers(vm: &Vm, left: Value, right: Value) -> bool {
    let is_number = |value| vm.as_float(value).is_some() || vm.as_int(value).is_some();
    is_number(left) && is_number(right)
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    if let (Some(left), Some(right)) = (vm.as_float(left), vm.as_float(right)) {
        return Ok(Some(op.accepts_partial(left.partial_cmp(&right))));
    }
    if !are_numbers(vm, left, right) {
        return Ok(None);
    }
    Err(Raised::not_supported("comparing a 'float' with an 'int'"))
}

pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let is_known = !matches!(
        op,
        Operator::MatMul
            | Operator::LShift
            | Operator::RShift
            | Operator::And
            | Operator::Or
            | Operator::Xor
    );
    if !is_known || !are_numbers(vm, left, right) {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with a 'float'"))
}

pub fn unary(_vm: &mut Vm, op: UnaryOperator, _value: Value) -> Result<Option<Value>, Raised> {
    if op == UnaryOperator::Invert {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with a 'float'"))
}

pub fn hash(_vm: &mut Vm, _value: Value) -> Result<i64, Raised> {
    Err(Raised::not_supported("the hash of a 'float'"))
}

pub fn repr(_vm: &mut Vm, _value: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a 'float'"))
}

pub fn format(_vm: &mut Vm, _value: Value, _spec: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("formatting a 'float'"))
}
