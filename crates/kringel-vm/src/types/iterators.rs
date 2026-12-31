//! All built-in iterators. They are one Rust type, see [`IteratorState`].

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorObject, IteratorState, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::types::class::NEW_LATER;
use crate::types::{
    Special, TypeSpec, bytes, dict, is_missing, list, methods, range, set, str, tuple,
};
use crate::value::Value;
use crate::vm::Vm;

const METHODS: &[&NativeSpec] = &[&methods::ITER, &methods::NEXT];

/// What most iterators do not have yet.
const HINT: &str = "__length_hint__";
const HINT_AND_STATE: &str = "__length_hint__ __setstate__";

/// `missing` is that of [`TypeSpec`].
const fn iterator(id: TypeId, missing: &'static str) -> TypeSpec {
    TypeSpec {
        methods: METHODS,
        missing,
        ..TypeSpec::built_in(id)
    }
}

/// An iterator that programs create by calling its type.
const fn named_iterator(id: TypeId, missing: &'static str) -> TypeSpec {
    TypeSpec {
        new: Some(NEW_LATER),
        ..iterator(id, missing)
    }
}

pub static LIST_ITERATOR: TypeSpec = iterator(TypeId::LIST_ITERATOR, HINT_AND_STATE);
pub static LIST_REVERSE_ITERATOR: TypeSpec =
    iterator(TypeId::LIST_REVERSE_ITERATOR, HINT_AND_STATE);
pub static TUPLE_ITERATOR: TypeSpec = iterator(TypeId::TUPLE_ITERATOR, HINT_AND_STATE);
pub static RANGE_ITERATOR: TypeSpec = iterator(TypeId::RANGE_ITERATOR, HINT_AND_STATE);
pub static LONG_RANGE_ITERATOR: TypeSpec = iterator(TypeId::LONG_RANGE_ITERATOR, HINT_AND_STATE);
pub static STR_ITERATOR: TypeSpec = iterator(TypeId::STR_ITERATOR, HINT_AND_STATE);
pub static BYTES_ITERATOR: TypeSpec = iterator(TypeId::BYTES_ITERATOR, HINT_AND_STATE);
pub static DICT_KEY_ITERATOR: TypeSpec = iterator(TypeId::DICT_KEY_ITERATOR, HINT);
pub static DICT_VALUE_ITERATOR: TypeSpec = iterator(TypeId::DICT_VALUE_ITERATOR, HINT);
pub static DICT_ITEM_ITERATOR: TypeSpec = iterator(TypeId::DICT_ITEM_ITERATOR, HINT);
pub static DICT_REVERSE_KEY_ITERATOR: TypeSpec = iterator(TypeId::DICT_REVERSE_KEY_ITERATOR, HINT);
pub static DICT_REVERSE_VALUE_ITERATOR: TypeSpec =
    iterator(TypeId::DICT_REVERSE_VALUE_ITERATOR, HINT);
pub static DICT_REVERSE_ITEM_ITERATOR: TypeSpec =
    iterator(TypeId::DICT_REVERSE_ITEM_ITERATOR, HINT);
pub static SET_ITERATOR: TypeSpec = iterator(TypeId::SET_ITERATOR, HINT);
pub static SEQUENCE_ITERATOR: TypeSpec = iterator(TypeId::SEQUENCE_ITERATOR, HINT_AND_STATE);
pub static CALLABLE_ITERATOR: TypeSpec = iterator(TypeId::CALLABLE_ITERATOR, "");

pub static REVERSED: TypeSpec = TypeSpec {
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "sequence"]).positional_only(2),
        new_reversed,
    )),
    can_be_base: true,
    ..iterator(TypeId::REVERSED, HINT_AND_STATE)
};
pub static ENUMERATE: TypeSpec = named_iterator(TypeId::ENUMERATE, "__class_getitem__");
pub static ZIP: TypeSpec = named_iterator(TypeId::ZIP, "__setstate__");
pub static MAP: TypeSpec = named_iterator(TypeId::MAP, "");
pub static FILTER: TypeSpec = named_iterator(TypeId::FILTER, "");

/// Whether a type has [`IteratorObject`] as its Rust type.
#[inline]
pub const fn is_iterator(id: TypeId) -> bool {
    TypeId::LIST_ITERATOR.0 <= id.0 && id.0 <= TypeId::FILTER.0
}

/// Whether a step of such an iterator can run a step of another one.
pub const fn can_nest(id: TypeId) -> bool {
    TypeId::SEQUENCE_ITERATOR.0 <= id.0 && id.0 <= TypeId::FILTER.0
}

/// Returns the next item, or `None` at the end.
///
/// A collection can happen inside. The caller keeps the iterator alive, but nothing else.
/// A step that makes several calls needs [`Vm::without_collection`].
///
/// Each type has its rules for one step in its own file.
pub fn next(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    match *state(vm, iterator)? {
        IteratorState::Done {} => Ok(None),
        IteratorState::List { .. } | IteratorState::ListReversed { .. } => list::step(vm, iterator),
        IteratorState::Tuple { .. } => tuple::step(vm, iterator),
        IteratorState::Range { .. } | IteratorState::LongRange { .. } => range::step(vm, iterator),
        IteratorState::Str { .. } => str::step(vm, iterator),
        IteratorState::Bytes { .. } => bytes::step(vm, iterator),
        IteratorState::Dict { .. } | IteratorState::DictReversed { .. } => dict::step(vm, iterator),
        IteratorState::Set { .. } => set::step(vm, iterator),
        IteratorState::Sequence { object, index } => next_in_sequence(vm, iterator, object, index),
        IteratorState::SequenceReversed { object, index } => {
            next_in_reverse(vm, iterator, object, index)
        }
        _ => Err(Raised::not_supported("this iterator")),
    }
}

/// Where an iterator is.
pub fn state(vm: &Vm, iterator: Value) -> Result<&IteratorState, Raised> {
    Ok(&vm.object::<IteratorObject>(iterator)?.state)
}

pub fn set_state(vm: &mut Vm, iterator: Value, state: IteratorState) -> Result<(), Raised> {
    vm.object_mut::<IteratorObject>(iterator)?.state = state;
    Ok(())
}

/// Ends an iterator for good, also if its collection grows again.
pub fn end(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    set_state(vm, iterator, IteratorState::Done {})?;
    Ok(None)
}

/// The size in the state of an iterator over a dictionary or a set that has got another
/// size. No table is that large, so every later step fails too, as in `CPython`.
pub const SIZE_CHANGED: u32 = u32::MAX;

/// The size of a table, or an index in it, for the state of an iterator. A table never has
/// more entries than fit.
pub fn to_u32(number: usize) -> Result<u32, Raised> {
    u32::try_from(number).map_err(|_| Raised::memory_error())
}

pub fn to_usize(number: u32) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

/// `reversed(sequence)`, which returns what `__reversed__` gives. A type without that method
/// needs `__len__` and `__getitem__`.
fn new_reversed(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::REVERSED)?;
    let sequence = args.required(vm, 1);
    let not_reversible = |vm: &Vm| {
        let name = vm.type_name(sequence);
        Raised::type_error(format!("'{name}' object is not reversible"))
    };
    // With `None`, a class says that it has no order.
    if vm.special_value_of(vm.type_of(sequence), Special::Reversed)? == Value::NONE {
        return Err(not_reversible(vm));
    }
    if let Some(iterator) = vm
        .call_special(sequence, Special::Reversed, &[])?
        .into_option()
    {
        return Ok(iterator);
    }
    let layout = vm.layout_of(sequence);
    if is_missing(layout, "__reversed__") {
        // `CPython` calls it here, and the result has a type of its own.
        let name = &vm.type_object(layout).name;
        return Err(Raised::not_supported(&format!("reversing a '{name}'")));
    }
    if !vm.has_special(sequence, Special::GetItem) {
        return Err(not_reversible(vm));
    }
    let length = i64::try_from(vm.len(sequence)?).unwrap_or(i64::MAX);
    let state = IteratorState::SequenceReversed {
        object: sequence,
        index: length.saturating_sub(1),
    };
    Ok(vm.alloc_as(IteratorObject { state }, class))
}

/// Calls `__getitem__` with the last position, the one before it and so on.
fn next_in_reverse(
    vm: &mut Vm,
    iterator: Value,
    object: Value,
    index: i64,
) -> Result<Option<Value>, Raised> {
    if index < 0 {
        return end(vm, iterator);
    }
    let key = vm.int(index);
    match vm.get_item_in_registers(object, key) {
        Ok(item) => {
            // The code in between can have moved or ended the iterator.
            let state = &mut vm.object_mut::<IteratorObject>(iterator)?.state;
            if let IteratorState::SequenceReversed { index, .. } = state {
                *index = index.saturating_sub(1);
            }
            Ok(Some(item))
        }
        Err(raised) => {
            // Unlike for a `for` loop over `__getitem__`, every error ends this iterator.
            end(vm, iterator)?;
            if raised.is(ErrorKind::IndexError) || raised.is(ErrorKind::StopIteration) {
                return Ok(None);
            }
            Err(raised)
        }
    }
}

/// Calls `__getitem__` with 0, 1 and so on.
fn next_in_sequence(
    vm: &mut Vm,
    iterator: Value,
    object: Value,
    index: i64,
) -> Result<Option<Value>, Raised> {
    let key = vm.int(index);
    match vm.get_item_in_registers(object, key) {
        Ok(item) => {
            // The code in between can have moved or ended the iterator.
            let state = &mut vm.object_mut::<IteratorObject>(iterator)?.state;
            if let IteratorState::Sequence { index, .. } = state {
                *index = index.saturating_add(1);
            }
            Ok(Some(item))
        }
        Err(raised) if raised.is(ErrorKind::IndexError) || raised.is(ErrorKind::StopIteration) => {
            end(vm, iterator)
        }
        Err(raised) => Err(raised),
    }
}
