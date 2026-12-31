//! All built-in iterators. They are one Rust type, see [`IteratorState`].

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorObject, IteratorState, List, TypeId};
use crate::native::NativeSpec;
use crate::types::class::NEW_LATER;
use crate::types::{TypeSpec, methods};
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

/// Moves an iterator behind the item that it returns now, or ends it.
fn step(vm: &mut Vm, iterator: Value, item: Option<Value>) -> Result<Option<Value>, Raised> {
    let state = &mut vm.object_mut::<IteratorObject>(iterator)?.state;
    if item.is_none() {
        *state = IteratorState::Done {};
        return Ok(None);
    }
    match state {
        IteratorState::List { index, .. } | IteratorState::Tuple { index, .. } => {
            *index = index.saturating_add(1);
        }
        // Code that ran in between can have ended the iterator.
        IteratorState::Sequence { index, .. } => *index = index.saturating_add(1),
        _ => {}
    }
    Ok(item)
}
