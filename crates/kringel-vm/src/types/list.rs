//! `list`.

use std::ops::ControlFlow;

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorState, List, Str, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::types::int::IntRef;
use crate::types::slice::Sequence;
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{Comparison, Operator, Special, TypeSpec, iterators, methods, slice};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::GET_ITEM,
        &methods::SET_ITEM,
        &methods::DEL_ITEM,
        &methods::REPR,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::ADD,
        &methods::MUL,
        &methods::RMUL,
        &methods::IADD,
        &methods::IMUL,
        &NativeSpec::new(
            "__init__",
            Parameters::positional(&["self", "iterable"]).optional(1),
            init,
        ),
        &NativeSpec::new(
            "append",
            Parameters::positional(&["self", "object"]),
            |vm, args| {
                append(vm, args.receiver(vm), args.required(vm, 1))?;
                Ok(Value::NONE)
            },
        ),
    ],
    // `__init__` reads the arguments.
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        |vm, args| {
            let class = args.class(vm, TypeId::LIST)?;
            let (items, is_sorting) = (Vec::new(), false);
            Ok(vm.alloc_as(List { items, is_sorting }, class))
        },
    )),
    can_be_base: true,
    hashable: false,
    missing: "__class_getitem__ __reversed__ clear copy count extend index insert pop remove \
              reverse sort",
    ..TypeSpec::built_in(TypeId::LIST)
};

/// Creates a list. Get large vectors with `Vm::reserve` and `try_reserve`.
pub fn new(vm: &Vm, items: Vec<Value>) -> Value {
    let is_sorting = false;
    vm.heap.alloc(List { items, is_sorting })
}

/// `list.append(item)`. It counts the new memory of the list.
///
/// That can ask for a collection, but the collection waits for `fold` or `maybe_collect`.
/// So values in Rust variables are still there after this function.
pub fn append(vm: &mut Vm, list: Value, item: Value) -> Result<(), Raised> {
    let object = vm.object_mut::<List>(list)?;
    if object.items.len() == object.items.capacity() {
        make_room(vm, list, 1)?;
    }
    items_mut(vm, list)?.push(item);
    Ok(())
}

/// Gets memory for `more` items, and tells the heap about it.
fn make_room(vm: &mut Vm, list: Value, more: usize) -> Result<(), Raised> {
    let count = len(vm, list)?.saturating_add(more);
    vm.reserve(count.saturating_mul(size_of::<Value>()))?;
    let result = vm.change(list, |list: &mut List| list.items.try_reserve(more))?;
    result.map_err(|_| Raised::memory_error())
}

/// The items, to change them. Always use this, because a running `sort` must notice every
/// change.
pub fn items_mut(vm: &mut Vm, list: Value) -> Result<&mut Vec<Value>, Raised> {
    let list = vm.object_mut::<List>(list)?;
    list.is_sorting = false;
    Ok(&mut list.items)
}

/// `list.extend(iterable)`
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this. Both arguments must be roots.
pub fn extend(vm: &mut Vm, list: Value, iterable: Value) -> Result<(), Raised> {
    fill(vm, list, iterable).map(drop)
}

/// Adds the items for `[*iterable]`. Like [`extend`], but with the error of a display.
pub fn extend_display(vm: &mut Vm, list: Value, iterable: Value) -> Result<(), Raised> {
    extend(vm, list, iterable).map_err(|raised| {
        let has = |method| vm.special(iterable, method) != Value::UNSET;
        if !raised.is(ErrorKind::TypeError) || has(Special::Iter) || has(Special::GetItem) {
            return raised;
        }
        let name = vm.type_name(iterable);
        Raised::type_error(format!("Value after * must be an iterable, not {name}"))
    })
}

/// Adds all items and returns the list, which does not have to be a root here.
fn fill(vm: &mut Vm, list: Value, iterable: Value) -> Result<Value, Raised> {
    if let Some(items) = exact_items(vm, iterable) {
        let count = items.len();
        make_room(vm, list, count)?;
        let old = len(vm, list)?;
        // The list can be its own source, so the items cannot be copied at once.
        for index in 0..count {
            let item = exact_items(vm, iterable).and_then(|items| items.get(index).copied());
            if let Some(item) = item {
                items_mut(vm, list)?.push(item);
            }
        }
        debug_assert_eq!(len(vm, list)?, old.saturating_add(count));
        return Ok(list);
    }
    vm.fold(iterable, list, |vm, list, item| {
        append(vm, list, item)?;
        Ok(ControlFlow::Continue(list))
    })
}

/// The items of an exact `list` or `tuple`. No program can change how it is iterated.
pub fn exact_items(vm: &Vm, value: Value) -> Option<&[Value]> {
    let list = vm.heap.get_exact::<List>(value);
    list.map(|list| list.items.as_slice())
        .or_else(|| vm.heap.tuple_exact(value))
}

impl Vm {
    /// `list(iterable)`
    ///
    /// **A collection can happen inside.** Values that only a Rust variable holds are lost
    /// after this, except for the result. The iterable must be a root.
    pub fn list_from(&mut self, iterable: Value) -> Result<Value, Raised> {
        let list = new(self, Vec::new());
        fill(self, list, iterable)
    }
}

/// `list.__init__`, which drops the old items.
fn init(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let list = args.receiver(vm);
    *items_mut(vm, list)? = Vec::new();
    if let Some(iterable) = args.get(vm, 1) {
        extend(vm, list, iterable)?;
    }
    Ok(Value::NONE)
}

impl Vm {
    /// Sorts items like `sorted`. Equal items keep their order, also with `reverse`.
    ///
    /// So far it knows integers and strings, and no `key`.
    pub fn sort(
        &mut self,
        mut items: Vec<Value>,
        key: Option<Value>,
        reverse: bool,
    ) -> Result<Vec<Value>, Raised> {
        if key.is_some() {
            return Err(Raised::not_supported("sorting with a 'key'"));
        }
        // Equal items must keep their order after the second change of direction.
        if reverse {
            items.reverse();
        }
        let is_exact = |item: &Value| matches!(self.type_of(*item), TypeId::INT | TypeId::BOOL);
        let small = |item: &Value| match self.as_int(*item) {
            Some(IntRef::Small(number)) if is_exact(item) => Some(number),
            _ => None,
        };
        let text = |item: &Value| self.heap.str_exact(*item).map(Str::as_str);
        if items.iter().all(|item| small(item).is_some()) {
            items.sort_by_key(small);
        } else if items.iter().all(|item| text(item).is_some()) {
            items.sort_by(|left, right| text(left).cmp(&text(right)));
        } else if items.len() > 1 {
            return Err(Raised::not_supported("sorting these values"));
        }
        if reverse {
            items.reverse();
        }
        Ok(items)
    }
}

/// Reads the items of a value whose type the caller has checked.
pub type ReadItems = fn(&Vm, Value) -> &[Value];

pub fn items(vm: &Vm, list: Value) -> &[Value] {
    vm.heap
        .get::<List>(list)
        .map_or(&[], |list| list.items.as_slice())
}

/// Compares two lists or two tuples: the first items that differ decide.
///
/// The comparison of two items can change a list, so this reads each item again.
pub fn compare_items(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
    items: ReadItems,
) -> Result<bool, Raised> {
    let pair = |vm: &Vm, index: usize| {
        let left = items(vm, left).get(index)?;
        Some((*left, *items(vm, right).get(index)?))
    };
    let mut index = 0_usize;
    while let Some((left_item, right_item)) = pair(vm, index) {
        vm.check_stop()?;
        if !vm.equal(left_item, right_item)? {
            // The comparison can have removed or replaced the items.
            let Some((left_item, right_item)) = pair(vm, index) else {
                break;
            };
            return match op {
                Comparison::Eq => Ok(false),
                Comparison::Ne => Ok(true),
                _ => {
                    let answer = vm.compare(op, left_item, right_item)?;
                    vm.truth(answer)
                }
            };
        }
        index = index.saturating_add(1);
    }
    let order = items(vm, left).len().cmp(&items(vm, right).len());
    Ok(op.accepts(order))
}

/// `item in container` for a list or a tuple.
pub fn contains_item(
    vm: &mut Vm,
    container: Value,
    item: Value,
    items: ReadItems,
) -> Result<bool, Raised> {
    let mut index = 0_usize;
    while let Some(&candidate) = items(vm, container).get(index) {
        vm.check_stop()?;
        if vm.equal(candidate, item)? {
            return Ok(true);
        }
        index = index.saturating_add(1);
    }
    Ok(false)
}

/// Writes the items of a list or a tuple with commas in between.
pub fn write_items(
    vm: &mut Vm,
    text: &mut TextBuilder,
    container: Value,
    items: ReadItems,
) -> Result<(), Raised> {
    let mut index = 0_usize;
    while let Some(&item) = items(vm, container).get(index) {
        vm.check_stop()?;
        if index > 0 {
            text.push(vm, ", ")?;
        }
        text.push_repr(vm, item)?;
        index = index.saturating_add(1);
    }
    Ok(())
}

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<List>(value)?.items.len())
}

pub fn iter(vm: &Vm, list: Value) -> Result<Value, Raised> {
    let state = IteratorState::List { list, index: 0 };
    Ok(vm.heap.alloc_iterator(state))
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    if !(vm.heap.get::<List>(left).is_some() && vm.heap.get::<List>(right).is_some()) {
        return Ok(MaybeBool::NONE);
    }
    let has_other_length = len(vm, left)? != len(vm, right)?;
    match op {
        Comparison::Eq if has_other_length => Ok(MaybeBool::FALSE),
        Comparison::Ne if has_other_length => Ok(MaybeBool::TRUE),
        _ => compare_items(vm, op, left, right, items).map(MaybeBool::some),
    }
}

/// Returns [`MaybeValue::NONE`] where `CPython` does not support the operands either.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let is_own = |vm: &Vm, value| vm.heap.get::<List>(value).is_some();
    let is_known = match op {
        Operator::Add => is_own(vm, left) && is_own(vm, right),
        Operator::Mul if is_own(vm, left) => vm.repeat_count(right)?.is_some(),
        Operator::Mul if is_own(vm, right) => vm.repeat_count(left)?.is_some(),
        _ => false,
    };
    if !is_known {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("calculating with a 'list'"))
}

/// Changes the list itself, for `+=` and `*=`.
pub fn in_place(
    vm: &mut Vm,
    op: Operator,
    _list: Value,
    other: Value,
) -> Result<MaybeValue, Raised> {
    let is_known = match op {
        Operator::Add => true,
        Operator::Mul => vm.repeat_count(other)?.is_some(),
        _ => false,
    };
    if !is_known {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("changing a 'list' with an operator"))
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, list: Value) -> Result<(), Raised> {
    if !vm.enter_repr(list) {
        return text.push(vm, "[...]");
    }
    let result = text
        .push(vm, "[")
        .and_then(|()| write_items(vm, text, list, items))
        .and_then(|()| text.push(vm, "]"));
    vm.leave_repr(list);
    result
}

pub fn contains(vm: &mut Vm, list: Value, item: Value) -> Result<bool, Raised> {
    contains_item(vm, list, item, items)
}

const READ: Sequence = Sequence {
    kind: "list",
    out_of_range: "list index out of range",
    len,
};

/// `CPython` has another message for changes, also for `del`.
const CHANGE: Sequence = Sequence {
    out_of_range: "list assignment index out of range",
    ..READ
};

pub fn get_item(vm: &mut Vm, list: Value, key: Value) -> Result<Value, Raised> {
    let position = slice::item_position(vm, list, key, &READ)?;
    let item = items(vm, list).get(position).copied();
    Ok(item.unwrap_or(Value::NONE))
}

pub fn set_item(vm: &mut Vm, list: Value, key: Value, item: Value) -> Result<(), Raised> {
    let position = slice::item_position(vm, list, key, &CHANGE)?;
    if let Some(place) = items_mut(vm, list)?.get_mut(position) {
        *place = item;
    }
    Ok(())
}

pub fn delete_item(vm: &mut Vm, list: Value, key: Value) -> Result<(), Raised> {
    // The position is inside the list, so this does not panic.
    let position = slice::item_position(vm, list, key, &CHANGE)?;
    items_mut(vm, list)?.remove(position);
    Ok(())
}

/// The next item of an iterator over a list, or `None` at the end.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::List { list, index } = iterators::state(vm, iterator)? else {
        return Err(Raised::not_supported("iterating over a 'list' backwards"));
    };
    let Some(&item) = items(vm, list).get(index) else {
        return iterators::end(vm, iterator);
    };
    let index = index.saturating_add(1);
    iterators::set_state(vm, iterator, IteratorState::List { list, index })?;
    Ok(Some(item))
}
