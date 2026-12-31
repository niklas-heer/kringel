//! All built-in iterators. They are one Rust type, see [`IteratorState`].

use crate::error::{ErrorKind, Raised};
use crate::heap::{Bytes, Dict, DictPart, IteratorObject, IteratorState, List, Set, TypeId};
use crate::native::NativeSpec;
use crate::types::class::NEW_LATER;
use crate::types::{Operator, TypeSpec, int, methods, str};
use crate::value::Value;
use crate::vm::Vm;

const METHODS: &[NativeSpec] = &[methods::ITER, methods::NEXT];

const fn iterator(id: TypeId) -> TypeSpec {
    TypeSpec {
        methods: METHODS,
        ..TypeSpec::built_in(id)
    }
}

/// An iterator that programs create by calling its type.
const fn named_iterator(id: TypeId) -> TypeSpec {
    TypeSpec {
        new: Some(NEW_LATER),
        ..iterator(id)
    }
}

pub static LIST_ITERATOR: TypeSpec = iterator(TypeId::LIST_ITERATOR);
pub static LIST_REVERSE_ITERATOR: TypeSpec = iterator(TypeId::LIST_REVERSE_ITERATOR);
pub static TUPLE_ITERATOR: TypeSpec = iterator(TypeId::TUPLE_ITERATOR);
pub static RANGE_ITERATOR: TypeSpec = iterator(TypeId::RANGE_ITERATOR);
pub static LONG_RANGE_ITERATOR: TypeSpec = iterator(TypeId::LONG_RANGE_ITERATOR);
pub static STR_ITERATOR: TypeSpec = iterator(TypeId::STR_ITERATOR);
pub static BYTES_ITERATOR: TypeSpec = iterator(TypeId::BYTES_ITERATOR);
pub static DICT_KEY_ITERATOR: TypeSpec = iterator(TypeId::DICT_KEY_ITERATOR);
pub static DICT_VALUE_ITERATOR: TypeSpec = iterator(TypeId::DICT_VALUE_ITERATOR);
pub static DICT_ITEM_ITERATOR: TypeSpec = iterator(TypeId::DICT_ITEM_ITERATOR);
pub static DICT_REVERSE_KEY_ITERATOR: TypeSpec = iterator(TypeId::DICT_REVERSE_KEY_ITERATOR);
pub static DICT_REVERSE_VALUE_ITERATOR: TypeSpec = iterator(TypeId::DICT_REVERSE_VALUE_ITERATOR);
pub static DICT_REVERSE_ITEM_ITERATOR: TypeSpec = iterator(TypeId::DICT_REVERSE_ITEM_ITERATOR);
pub static SET_ITERATOR: TypeSpec = iterator(TypeId::SET_ITERATOR);
pub static SEQUENCE_ITERATOR: TypeSpec = iterator(TypeId::SEQUENCE_ITERATOR);
pub static CALLABLE_ITERATOR: TypeSpec = iterator(TypeId::CALLABLE_ITERATOR);

pub static REVERSED: TypeSpec = named_iterator(TypeId::REVERSED);
pub static ENUMERATE: TypeSpec = named_iterator(TypeId::ENUMERATE);
pub static ZIP: TypeSpec = named_iterator(TypeId::ZIP);
pub static MAP: TypeSpec = named_iterator(TypeId::MAP);
pub static FILTER: TypeSpec = named_iterator(TypeId::FILTER);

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
pub fn next(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    match vm.object::<IteratorObject>(iterator)?.state {
        IteratorState::Done {} => Ok(None),
        IteratorState::List { list, index } => {
            let item = vm.object::<List>(list)?.items.get(index).copied();
            step(vm, iterator, item)
        }
        IteratorState::Tuple { tuple, index } => {
            let item = vm.tuple(tuple).and_then(|items| items.get(index)).copied();
            step(vm, iterator, item)
        }
        IteratorState::Range {
            next, remaining, ..
        } => {
            let item = (remaining > 0).then(|| vm.int(next));
            step(vm, iterator, item)
        }
        IteratorState::LongRange {
            next,
            step: width,
            remaining,
        } => {
            if !int::is_nonzero(vm, remaining) {
                return step(vm, iterator, None);
            }
            // These are exact integers, so no other code runs.
            let state = IteratorState::LongRange {
                next: vm.binary(Operator::Add, next, width)?,
                step: width,
                remaining: vm.binary(Operator::Sub, remaining, Value::from_i32(1))?,
            };
            set_state(vm, iterator, state)?;
            Ok(Some(next))
        }
        IteratorState::Str { text, offset } => {
            let rest = vm
                .heap
                .str(text)
                .and_then(|text| text.as_str().get(offset..));
            let Some(character) = rest.and_then(|rest| rest.chars().next()) else {
                return step(vm, iterator, None);
            };
            let offset = offset.saturating_add(character.len_utf8());
            set_state(vm, iterator, IteratorState::Str { text, offset })?;
            str::from_char(vm, character).map(Some)
        }
        IteratorState::Bytes { bytes, index } => {
            let byte = vm.object::<Bytes>(bytes)?.data.get(index);
            let item = byte.map(|&byte| Value::from_i32(byte.into()));
            step(vm, iterator, item)
        }
        IteratorState::Dict { .. } => next_in_dict(vm, iterator),
        IteratorState::Set { set, index, size } => {
            let table = &vm.object::<Set>(set)?.table;
            if table.len() != to_usize(size) {
                let size = SIZE_CHANGED;
                set_state(vm, iterator, IteratorState::Set { set, index, size })?;
                return Err(changed("Set changed size during iteration"));
            }
            let found = table.next_index(to_usize(index));
            let entry = found.and_then(|index| Some((index, table.entry(index)?.1)));
            let Some((index, item)) = entry else {
                return step(vm, iterator, None);
            };
            let index = index_after(index)?;
            set_state(vm, iterator, IteratorState::Set { set, index, size })?;
            Ok(Some(item))
        }
        IteratorState::Sequence { object, index } => {
            let key = vm.int(index);
            match vm.get_item_in_registers(object, key) {
                Ok(item) => step(vm, iterator, Some(item)),
                Err(raised)
                    if raised.is(ErrorKind::IndexError) || raised.is(ErrorKind::StopIteration) =>
                {
                    step(vm, iterator, None)
                }
                Err(raised) => Err(raised),
            }
        }
        _ => Err(Raised::not_supported("this iterator")),
    }
}

/// The size in the state of an iterator whose collection got another size. No collection is
/// that large, so every later step fails too, as in `CPython`.
const SIZE_CHANGED: u32 = u32::MAX;

#[cold]
fn changed(message: &str) -> Raised {
    Raised::new(ErrorKind::RuntimeError, message)
}

fn to_usize(number: u32) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

/// A table never has more entries than fit.
fn index_after(index: usize) -> Result<u32, Raised> {
    u32::try_from(index.saturating_add(1)).map_err(|_| Raised::memory_error())
}

fn next_in_dict(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::Dict {
        dict,
        index,
        size,
        remaining,
        part,
    } = &vm.object::<IteratorObject>(iterator)?.state
    else {
        return Ok(None);
    };
    let table = &vm.object::<Dict>(dict)?.table;
    if table.len() != to_usize(size) {
        let state = IteratorState::Dict {
            dict,
            index,
            size: SIZE_CHANGED,
            remaining,
            part,
        };
        set_state(vm, iterator, state)?;
        return Err(changed("dictionary changed size during iteration"));
    }
    let found = table.next_index(to_usize(index));
    let entry = found.and_then(|index| Some((index, table.entry(index)?)));
    let Some((index, (_, key, value))) = entry else {
        return step(vm, iterator, None);
    };
    let Some(remaining) = remaining.checked_sub(1) else {
        step(vm, iterator, None)?;
        return Err(changed("dictionary keys changed during iteration"));
    };
    let state = IteratorState::Dict {
        dict,
        index: index_after(index)?,
        size,
        remaining,
        part,
    };
    set_state(vm, iterator, state)?;
    Ok(Some(match part {
        DictPart::Keys => key,
        DictPart::Values => value,
        DictPart::Items => vm.heap.alloc_tuple(&[key, value])?,
    }))
}

fn set_state(vm: &mut Vm, iterator: Value, state: IteratorState) -> Result<(), Raised> {
    vm.object_mut::<IteratorObject>(iterator)?.state = state;
    Ok(())
}

/// Moves an iterator behind the item that it returns now, or ends it.
fn step(vm: &mut Vm, iterator: Value, item: Option<Value>) -> Result<Option<Value>, Raised> {
    let state = &mut vm.object_mut::<IteratorObject>(iterator)?.state;
    if item.is_none() {
        *state = IteratorState::Done {};
        return Ok(None);
    }
    match state {
        IteratorState::List { index, .. }
        | IteratorState::Tuple { index, .. }
        | IteratorState::Bytes { index, .. } => *index = index.saturating_add(1),
        IteratorState::Range {
            next,
            step,
            remaining,
        } => {
            // After the last item, this number can be outside of 64 bits. Nobody reads it.
            *next = next.wrapping_add(*step);
            *remaining = remaining.saturating_sub(1);
        }
        // Code that ran in between can have ended the iterator.
        IteratorState::Sequence { index, .. } => *index = index.saturating_add(1),
        _ => {}
    }
    Ok(item)
}
