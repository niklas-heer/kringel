//! Short ways to read and change items, for the collections that most programs use.
//!
//! They look only at exact built-in types, which no program can change. Everything else
//! goes to `protocol.rs`.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "a position in a collection is below isize::MAX"
)]

use crate::error::Raised;
use crate::heap::{Dict, IteratorObject, IteratorState, List};
use crate::types::dict::{self, Found, find_simple};
use crate::value::Value;
use crate::vm::Vm;

/// Iterating.
impl Vm {
    #[inline(never)]
    pub(super) fn get_iter(&mut self, value: Value) -> Result<Value, Raised> {
        check_set(value)?;
        self.iter_in_registers(value)
    }

    /// Returns the next item of the iterators that most loops use. `None` means that
    /// [`Vm::next_other`] must do it, also at the end.
    #[inline]
    pub(super) fn next_known(&mut self, iterator: Value) -> Option<Value> {
        let state = &mut self.heap.get_mut::<IteratorObject>(iterator)?.state;
        if let IteratorState::Range {
            next,
            step,
            remaining,
        } = state
        {
            let item = Value::small_int(*next)?;
            *remaining = remaining.checked_sub(1)?;
            // After the last number, this can leave the limits. Nothing uses it then.
            *next = next.wrapping_add(*step);
            return Some(item);
        }
        self.next_in_sequence(iterator)
    }

    #[inline(never)]
    fn next_in_sequence(&mut self, iterator: Value) -> Option<Value> {
        let item = match self.heap.get::<IteratorObject>(iterator)?.state {
            IteratorState::List { list, index } => {
                self.heap.get::<List>(list)?.items.get(index).copied()?
            }
            IteratorState::Tuple { tuple, index } => self.heap.tuple(tuple)?.get(index).copied()?,
            _ => return None,
        };
        if let IteratorState::List { index, .. } | IteratorState::Tuple { index, .. } =
            &mut self.heap.get_mut::<IteratorObject>(iterator)?.state
        {
            *index += 1;
        }
        Some(item)
    }

    /// Returns [`Value::UNSET`] at the end.
    #[inline(never)]
    pub(super) fn next_other(&mut self, iterator: Value) -> Result<Value, Raised> {
        check_set(iterator)?;
        let item = self.next_in_registers(iterator)?;
        Ok(item.unwrap_or(Value::UNSET))
    }
}

/// Subscripts.
impl Vm {
    /// Returns an item of an exact list with a small integer as the index.
    #[inline]
    pub(super) fn list_item(&self, object: Value, key: Value) -> Option<Value> {
        let items = &self.heap.get_exact::<List>(object)?.items;
        items.get(position(key, items.len())?).copied()
    }

    /// Returns any item that [`Vm::list_item`] does not find.
    #[inline(never)]
    pub(super) fn other_item(&mut self, object: Value, key: Value) -> Result<Value, Raised> {
        if let Some(items) = self.heap.tuple_exact(object)
            && let Some(&item) = position(key, items.len()).and_then(|index| items.get(index))
        {
            return Ok(item);
        }
        if let Some(dict) = self.heap.get_exact::<Dict>(object) {
            match find_simple(&self.heap, &dict.table, key) {
                Found::Entry(index) => {
                    if let Some((_, _, value)) = dict.table.entry(index) {
                        return Ok(value);
                    }
                }
                Found::Missing(_) => return Err(Raised::key_error(self, key)),
                Found::Unknown => {
                    check_set(key)?;
                    return dict::get_item_slow(self, object, key);
                }
            }
        }
        check_set(object)?;
        check_set(key)?;
        self.get_item_in_registers(object, key)
    }

    /// `list.append(item)` for a list that has room for the item. Returns `false` if the
    /// method itself must do it.
    #[inline]
    pub(super) fn push_to_list(&mut self, list: Value, item: Value) -> bool {
        let Some(list) = self.heap.get_exact_mut::<List>(list) else {
            return false;
        };
        if item == Value::UNSET || list.items.len() == list.items.capacity() {
            return false;
        }
        list.is_sorting = false;
        list.items.push(item);
        true
    }

    /// `dict.get(key, default)` for an exact dictionary. Returns [`Value::UNSET`] if the method
    /// itself must do it.
    #[inline(never)]
    pub(super) fn get_from_dict(&self, dict: Value, key: Value, default: Value) -> Value {
        let Some(dict) = self.heap.get_exact::<Dict>(dict) else {
            return Value::UNSET;
        };
        match find_simple(&self.heap, &dict.table, key) {
            Found::Entry(index) => {
                let entry = dict.table.entry(index);
                entry.map_or(Value::UNSET, |(_, _, value)| value)
            }
            Found::Missing(_) => default,
            Found::Unknown => Value::UNSET,
        }
    }

    /// Changes an item of an exact list. Returns `false` if [`Vm::set_other_item`] must
    /// do it.
    #[inline]
    pub(super) fn set_list_item(&mut self, object: Value, key: Value, value: Value) -> bool {
        let Some(list) = self.heap.get_exact_mut::<List>(object) else {
            return false;
        };
        let index = position(key, list.items.len());
        let Some(item) = index.and_then(|index| list.items.get_mut(index)) else {
            return false;
        };
        if value == Value::UNSET {
            return false;
        }
        *item = value;
        list.is_sorting = false;
        true
    }

    /// Returns the object.
    #[inline(never)]
    pub(super) fn set_other_item(
        &mut self,
        object: Value,
        key: Value,
        value: Value,
    ) -> Result<Value, Raised> {
        check_set(object)?;
        check_set(key)?;
        check_set(value)?;
        if let Some(dict) = self.heap.get_exact::<Dict>(object) {
            let found = find_simple(&self.heap, &dict.table, key);
            if let Some(dict) = self.heap.get_exact_mut::<Dict>(object) {
                let table = &mut dict.table;
                match found {
                    Found::Entry(index) => {
                        table.set(index, value);
                        return Ok(object);
                    }
                    Found::Missing(hash) => {
                        if table.has_room() {
                            // This is faster, because the memory stays the same.
                            let added = table.insert_new(hash, key, value);
                            added.map_err(|_| Raised::memory_error())?;
                            return Ok(object);
                        }
                        let before = table.owned_bytes();
                        let added = table.insert_new(hash, key, value);
                        let grown = table.owned_bytes().saturating_sub(before);
                        self.heap.grew(grown);
                        return added.map_or_else(|_| Err(Raised::memory_error()), |()| Ok(object));
                    }
                    Found::Unknown => {}
                }
            }
        }
        self.set_item_in_registers(object, key, value)?;
        Ok(object)
    }
}

/// Returns the position of an index, which can count from the end.
#[inline]
fn position(index: Value, length: usize) -> Option<usize> {
    let index = index.as_small_int()?;
    if let Ok(index) = usize::try_from(index) {
        return Some(index);
    }
    length.checked_sub(usize::try_from(index.unsigned_abs()).ok()?)
}

/// Only a damaged file uses a register without a value.
pub(super) fn check_set(value: Value) -> Result<(), Raised> {
    if value == Value::UNSET {
        return Err(Raised::unset());
    }
    Ok(())
}
