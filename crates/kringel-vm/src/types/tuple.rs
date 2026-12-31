//! `tuple`.

use crate::error::Raised;
use crate::heap::{IteratorState, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::types::slice::Sequence;
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{Comparison, Operator, TypeSpec, iterators, list, methods, slice};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::GET_ITEM,
        &methods::REPR,
        &methods::HASH,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::ADD,
        &methods::MUL,
        &methods::RMUL,
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "iterable"]).optional(1),
        |vm, args| {
            let class = args.class(vm, TypeId::TUPLE)?;
            match args.get(vm, 1) {
                Some(iterable) => from_iterable(vm, iterable, class),
                None => new(vm, &[], class),
            }
        },
    )),
    can_be_base: true,
    missing: "__class_getitem__ __getnewargs__ count index",
    ..TypeSpec::built_in(TypeId::TUPLE)
};

/// Creates a tuple with the type `tuple` or with a subclass of it.
pub fn new(vm: &Vm, items: &[Value], class: TypeId) -> Result<Value, Raised> {
    if let Some(root_shape) = vm.type_object(class).root_shape {
        return vm.heap.alloc_tuple_subclass(items, class, root_shape);
    }
    vm.heap.alloc_tuple(items)
}

/// `tuple(iterable)`. The class is `tuple` or a subclass of it.
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this, except for the result. The iterable must be a root.
pub fn from_iterable(vm: &mut Vm, iterable: Value, class: TypeId) -> Result<Value, Raised> {
    if class == TypeId::TUPLE && vm.heap.tuple_exact(iterable).is_some() {
        return Ok(iterable);
    }
    if let Some(items) = list::exact_items(vm, iterable) {
        return new(vm, items, class);
    }
    let list = vm.list_from(iterable)?;
    new(vm, list::exact_items(vm, list).unwrap_or_default(), class)
}

fn items(vm: &Vm, tuple: Value) -> &[Value] {
    vm.tuple(tuple).unwrap_or_default()
}

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.tuple(value).map_or(0, <[Value]>::len))
}

pub fn iter(vm: &Vm, tuple: Value) -> Result<Value, Raised> {
    let state = IteratorState::Tuple { tuple, index: 0 };
    Ok(vm.heap.alloc_iterator(state))
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    if !(vm.tuple(left).is_some() && vm.tuple(right).is_some()) {
        return Ok(MaybeBool::NONE);
    }
    list::compare_items(vm, op, left, right, items).map(MaybeBool::some)
}

/// Returns [`MaybeValue::NONE`] where `CPython` does not support the operands either.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let is_own = |vm: &Vm, value| vm.tuple(value).is_some();
    let is_known = match op {
        Operator::Add => is_own(vm, left) && is_own(vm, right),
        Operator::Mul if is_own(vm, left) => vm.repeat_count(right)?.is_some(),
        Operator::Mul if is_own(vm, right) => vm.repeat_count(left)?.is_some(),
        _ => false,
    };
    if !is_known {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("calculating with a 'tuple'"))
}

/// The hash of `CPython`, which mixes the hashes of the items as `xxHash` does.
pub fn hash(vm: &mut Vm, tuple: Value) -> Result<i64, Raised> {
    const PRIME_1: u64 = 0x9E37_79B1_85EB_CA87;
    const PRIME_2: u64 = 0xC2B2_AE3D_27D4_EB4F;
    const PRIME_5: u64 = 0x27D4_EB2F_1656_67C5;

    let mut state = PRIME_5;
    let mut length = 0_u64;
    let mut index = 0_usize;
    while let Some(&item) = items(vm, tuple).get(index) {
        vm.check_stop()?;
        let hash = vm.hash(item)?.cast_unsigned();
        state = state
            .wrapping_add(hash.wrapping_mul(PRIME_2))
            .rotate_left(31)
            .wrapping_mul(PRIME_1);
        length = length.wrapping_add(1);
        index = index.saturating_add(1);
    }
    state = state.wrapping_add(length ^ PRIME_5 ^ 0x0035_D373);
    // `CPython` uses -1 for errors.
    Ok(if state == u64::MAX {
        1_546_275_796
    } else {
        state.cast_signed()
    })
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, tuple: Value) -> Result<(), Raised> {
    if !vm.enter_repr(tuple) {
        return text.push(vm, "(...)");
    }
    let end = if items(vm, tuple).len() == 1 {
        ",)"
    } else {
        ")"
    };
    let result = text
        .push(vm, "(")
        .and_then(|()| list::write_items(vm, text, tuple, items))
        .and_then(|()| text.push(vm, end));
    vm.leave_repr(tuple);
    result
}

pub fn contains(vm: &mut Vm, tuple: Value, item: Value) -> Result<bool, Raised> {
    list::contains_item(vm, tuple, item, items)
}

const READ: Sequence = Sequence {
    kind: "tuple",
    out_of_range: "tuple index out of range",
    len,
};

pub fn get_item(vm: &mut Vm, tuple: Value, key: Value) -> Result<Value, Raised> {
    let position = slice::item_position(vm, tuple, key, &READ)?;
    let item = items(vm, tuple).get(position).copied();
    Ok(item.unwrap_or(Value::NONE))
}

/// The next item of an iterator over a tuple, or `None` at the end.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::Tuple { tuple, index } = iterators::state(vm, iterator)? else {
        return Ok(None);
    };
    let Some(&item) = items(vm, tuple).get(index) else {
        return iterators::end(vm, iterator);
    };
    let index = index.saturating_add(1);
    iterators::set_state(vm, iterator, IteratorState::Tuple { tuple, index })?;
    Ok(Some(item))
}
