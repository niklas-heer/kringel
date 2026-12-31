//! `dict` and its views.

use crate::error::Raised;
use crate::heap::{Dict, DictView, TypeId};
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
        methods::OR,
        methods::ROR,
        methods::IOR,
    ],
    new: Some(NEW_LATER),
    can_be_base: true,
    hashable: false,
    ..TypeSpec::built_in(TypeId::DICT)
};

pub static KEYS: TypeSpec = TypeSpec {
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
    ],
    hashable: false,
    ..TypeSpec::built_in(TypeId::DICT_KEYS)
};

pub static VALUES: TypeSpec = TypeSpec {
    methods: &[methods::LEN, methods::ITER, methods::REPR],
    ..TypeSpec::built_in(TypeId::DICT_VALUES)
};

pub static ITEMS: TypeSpec = TypeSpec {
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
    ],
    hashable: false,
    ..TypeSpec::built_in(TypeId::DICT_ITEMS)
};

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<Dict>(value)?.table.len())
}

pub fn view_len(vm: &Vm, view: Value) -> Result<usize, Raised> {
    len(vm, vm.object::<DictView>(view)?.dict)
}

/// Dictionaries have no order.
pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    let is_dict = |value| vm.heap.get::<Dict>(value).is_some();
    if !is_dict(left) || !is_dict(right) || !matches!(op, Comparison::Eq | Comparison::Ne) {
        return Ok(None);
    }
    Err(Raised::not_supported("comparing a 'dict'"))
}

/// `|` for two dictionaries.
pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let is_dict = |value| vm.heap.get::<Dict>(value).is_some();
    if op != Operator::Or || !is_dict(left) || !is_dict(right) {
        return Ok(None);
    }
    Err(Raised::not_supported("combining dictionaries"))
}

/// Changes the dictionary itself, for `|=`.
pub fn in_place(
    _vm: &mut Vm,
    op: Operator,
    _dict: Value,
    _other: Value,
) -> Result<Option<Value>, Raised> {
    if op != Operator::Or {
        return Ok(None);
    }
    Err(Raised::not_supported("combining dictionaries"))
}

/// The operators of sets, for the views that are like sets.
pub fn binary_views(
    _vm: &mut Vm,
    op: Operator,
    _left: Value,
    _right: Value,
) -> Result<Option<Value>, Raised> {
    if !matches!(
        op,
        Operator::And | Operator::Or | Operator::Sub | Operator::Xor
    ) {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with a view of a 'dict'"))
}

pub fn compare_views(
    _vm: &mut Vm,
    _op: Comparison,
    _left: Value,
    _right: Value,
) -> Result<Option<bool>, Raised> {
    Err(Raised::not_supported("comparing a view of a 'dict'"))
}

pub fn iter(_vm: &mut Vm, _dict: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("iterating over a 'dict'"))
}

pub fn repr(_vm: &mut Vm, _dict: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a 'dict'"))
}

pub fn contains(_vm: &mut Vm, _dict: Value, _key: Value) -> Result<bool, Raised> {
    Err(Raised::not_supported("searching in a 'dict'"))
}

pub fn get_item(_vm: &mut Vm, _dict: Value, _key: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("reading from a 'dict'"))
}

pub fn set_item(_vm: &mut Vm, _dict: Value, _key: Value, _item: Value) -> Result<(), Raised> {
    Err(Raised::not_supported("changing a 'dict'"))
}

pub fn delete_item(_vm: &mut Vm, _dict: Value, _key: Value) -> Result<(), Raised> {
    Err(Raised::not_supported("changing a 'dict'"))
}

pub fn view_iter(_vm: &mut Vm, _view: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("iterating over a view of a 'dict'"))
}

pub fn view_contains(_vm: &mut Vm, _view: Value, _item: Value) -> Result<bool, Raised> {
    Err(Raised::not_supported("searching in a view of a 'dict'"))
}

pub fn repr_view(_vm: &mut Vm, _view: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a view of a 'dict'"))
}
