//! The operations that every Python value takes part in, such as `len(x)`, `x + y` and
//! `for item in x`.
//!
//! Most operations have two functions:
//!
//! - Built-in code calls the one with the short name, such as [`Vm::len`]. No collection
//!   happens while it runs, so the caller can hold any values.
//! - The main loop calls the one with `_in_registers`. **A collection can happen inside**, so
//!   the operands must be in registers. It is only for an instruction that makes one such
//!   call, or that keeps everything it needs in registers. Two operands are needed again
//!   after the first of two calls, as in `x + y`. Copying them for each operation would cost
//!   time, so this is left to the caller. The functions that do not need their operands
//!   again say so with [`Vm::can_collect_but_keeps`].
//!
//! Exact built-in types come first: a `match` calls the function in the file of the type.
//! These functions get only values that the caller keeps alive, because **a collection can
//! happen inside** of many of them. The same is true for the functions here whose name starts
//! with `built_in_`. All other types have a table of special methods.

use num_bigint::BigInt;

use crate::error::{ErrorKind, Raised};
use crate::heap::{Float, IteratorState, Type, TypeId};
use crate::int::big_int_to_float;
use crate::interpreter::{ResumeInput, ResumeResult};
use crate::types::int::IntRef;
use crate::types::str::TextBuilder;
use crate::types::{
    Comparison, Operator, Special, UnaryOperator, annotations, bool, bytes, class, code, dict,
    float, function, int, is_built_in, iterators, list, none, proxy, range, set, slice, str,
    super_type, tuple,
};
use crate::value::{MaybeBool, MaybeLen, MaybeValue, Truth, Value};
use crate::vm::Vm;

/// The `CPython` suffix for a `RecursionError` while formatting a nested collection.
pub const REPR_RECURSION: &str = " while getting the repr of an object";

/// The `CPython` suffix for a `RecursionError` while comparing nested collections.
const COMPARE_RECURSION: &str = " in comparison";

/// Defines the functions that built-in code calls.
macro_rules! without_collection {
    ($(
        $(#[$doc:meta])*
        $name:ident($($argument:ident: $type:ty),*) -> $result:ty = $inner:ident;
    )+) => {
        #[allow(clippy::iter_not_returning_iterator, reason = "this is `iter` of Python")]
        impl Vm {
            $(
                $(#[$doc])*
                #[inline]
                pub fn $name(&mut self, $($argument: $type),*) -> Result<$result, Raised> {
                    self.without_collection(|vm| vm.$inner($($argument),*))
                }
            )+
        }
    };
}

without_collection! {
    /// `len(value)`
    len(value: Value) -> usize = len_in_registers;
    /// `iter(value)`
    iter(value: Value) -> Value = iter_in_registers;
    /// Whether collections treat two values as the same: identical values always are, and
    /// others if `==` says so. The operators `==` and `!=` are [`Vm::compare`].
    equal(left: Value, right: Value) -> bool = equal_in_steps;
    /// `left < right` as a condition.
    less(left: Value, right: Value) -> bool = less_in_steps;
    /// `hash(value)`
    hash(value: Value) -> i64 = hash_in_registers;
    /// `repr(value)`. The result is a string, maybe of a subclass.
    repr(value: Value) -> Value = repr_in_registers;
    /// `str(value)`. The result is a string, maybe of a subclass.
    str(value: Value) -> Value = str_in_registers;
    /// `ascii(value)`
    ascii(value: Value) -> Value = ascii_in_steps;
    /// `object[key]`
    get_item(object: Value, key: Value) -> Value = get_item_in_registers;
    /// `object[key] = value`
    set_item(object: Value, key: Value, value: Value) -> () = set_item_in_registers;
    /// `del object[key]`
    delete_item(object: Value, key: Value) -> () = delete_item_in_registers;
    /// `left op right`
    binary(op: Operator, left: Value, right: Value) -> Value = binary_in_registers;
    /// The new value of `left` after `left op= right`.
    #[cfg(test)]
    in_place(op: Operator, left: Value, right: Value) -> Value = in_place_in_registers;
    /// `left op right`. The result can be any value.
    compare(op: Comparison, left: Value, right: Value) -> Value = compare_in_registers;
    /// `op value`
    unary(op: UnaryOperator, value: Value) -> Value = unary_in_registers;
    /// `format(value, spec)`. The result is a string, maybe of a subclass.
    format(value: Value, spec: Value) -> Value = format_in_steps;
    /// `value.__index__()`, which works for every kind of integer. The result is an
    /// exact `int`.
    index(value: Value) -> Value = index_in_registers;
}

/// Truth, length and iteration.
impl Vm {
    /// Whether a condition treats the value as true.
    #[inline]
    pub fn truth(&mut self, value: Value) -> Result<bool, Raised> {
        self.without_collection(|vm| vm.truth_in_registers(value))
            .map(Truth::as_bool)
    }

    /// `next(iterator)`, or `None` at the end.
    #[inline]
    pub fn next(&mut self, iterator: Value) -> Result<Option<Value>, Raised> {
        self.without_collection(|vm| vm.next_in_registers(iterator))
            .map(MaybeValue::into_option)
    }

    /// `item in container`
    #[inline]
    pub fn contains(&mut self, container: Value, item: Value) -> Result<bool, Raised> {
        self.without_collection(|vm| vm.contains_in_registers(container, item))
            .map(Truth::as_bool)
    }

    pub fn truth_in_registers(&mut self, value: Value) -> Result<Truth, Raised> {
        self.can_collect_but_keeps(&[value]);
        let id = self.type_of(value);
        if is_built_in(id) {
            return self.built_in_truth(id, value);
        }
        if let Some(result) = self
            .call_special_with_type(id, value, Special::Bool, &[])?
            .into_option()
        {
            return match result {
                Value::TRUE => Ok(Truth::TRUE),
                Value::FALSE => Ok(Truth::FALSE),
                _ => Err(self.bad_bool_return(result)),
            };
        }
        let length = self.call_len(id, value)?;
        Ok(Truth::from_bool(
            length.into_option().is_none_or(|length| length > 0),
        ))
    }

    #[cold]
    #[inline(never)]
    fn bad_bool_return(&self, result: Value) -> Raised {
        let name = self.type_name(result);
        Raised::type_error(format!("__bool__ should return bool, returned {name}"))
    }

    /// Every object without a rule of its own is true.
    pub fn built_in_truth(&mut self, id: TypeId, value: Value) -> Result<Truth, Raised> {
        match id {
            TypeId::UNSET => Err(Raised::unset()),
            TypeId::NONE => Ok(Truth::FALSE),
            TypeId::BOOL | TypeId::INT => Ok(Truth::from_bool(int::is_nonzero(self, value))),
            TypeId::FLOAT => Ok(Truth::from_bool(
                self.as_float(value).is_none_or(|number| number != 0.0),
            )),
            TypeId::RANGE => range::is_nonempty(self, value).map(Truth::from_bool),
            _ => {
                let length = self.built_in_len(id, value)?;
                Ok(Truth::from_bool(
                    length.into_option().is_none_or(|length| length > 0),
                ))
            }
        }
    }

    pub fn len_in_registers(&mut self, value: Value) -> Result<usize, Raised> {
        self.can_collect_but_keeps(&[value]);
        let id = self.type_of(value);
        let length = if is_built_in(id) {
            self.built_in_len(id, value)?
        } else {
            self.call_len(id, value)?
        };
        length.ok_or_else(|| self.no_len(value))
    }

    #[cold]
    #[inline(never)]
    fn no_len(&self, value: Value) -> Raised {
        let name = self.type_name(value);
        Raised::type_error(format!("object of type '{name}' has no len()"))
    }

    pub fn built_in_len(&mut self, id: TypeId, value: Value) -> Result<MaybeLen, Raised> {
        let length = match id {
            TypeId::STR => str::len(self, value),
            TypeId::BYTES => bytes::len(self, value),
            TypeId::LIST => list::len(self, value),
            TypeId::TUPLE => tuple::len(self, value),
            TypeId::RANGE => range::len(self, value),
            TypeId::DICT => dict::len(self, value),
            TypeId::SET | TypeId::FROZEN_SET => set::len(self, value),
            TypeId::DICT_KEYS | TypeId::DICT_VALUES | TypeId::DICT_ITEMS => {
                dict::view_len(self, value)
            }
            TypeId::MAPPING_PROXY => proxy::proxy_len(self, value),
            _ => return Ok(MaybeLen::NONE),
        };
        length.map(MaybeLen::some)
    }

    fn call_len(&mut self, id: TypeId, value: Value) -> Result<MaybeLen, Raised> {
        let Some(result) = self
            .call_special_with_type(id, value, Special::Len, &[])?
            .into_option()
        else {
            return Ok(MaybeLen::NONE);
        };
        // This can run code again, so the result must not be freed.
        let length = self.index(result)?;
        let is_negative = self.as_int(length).is_some_and(IntRef::is_negative);
        if is_negative {
            return Err(Raised::value_error("__len__() should return >= 0"));
        }
        match self.as_int(length) {
            Some(IntRef::Small(length)) => Ok(usize::try_from(length)
                .ok()
                .map_or(MaybeLen::NONE, MaybeLen::some)),
            _ => Err(self.too_large(length, ErrorKind::OverflowError)),
        }
    }

    pub fn iter_in_registers(&mut self, value: Value) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[value]);
        let id = self.type_of(value);
        if is_built_in(id) {
            let iterator = self.built_in_iter(id, value)?;
            return iterator.ok_or_else(|| self.not_iterable(value));
        }
        let entry = self.special_value_of(id, Special::Iter)?;
        match entry {
            Value::NONE => return Err(self.not_iterable(value)),
            Value::UNSET => {
                if !self.has_special_of(id, Special::GetItem) {
                    return Err(self.not_iterable(value));
                }
                let state = IteratorState::Sequence {
                    object: value,
                    index: 0,
                };
                return self.heap.try_alloc_iterator(state);
            }
            _ => {}
        }
        let iterator = self.call_special_entry(id, value, entry, &[])?;
        if !self.has_special(iterator, Special::Next) {
            return Err(self.non_iterator_returned(iterator));
        }
        Ok(iterator)
    }

    #[cold]
    #[inline(never)]
    fn non_iterator_returned(&self, iterator: Value) -> Raised {
        let name = self.type_name(iterator);
        Raised::type_error(format!("iter() returned non-iterator of type '{name}'"))
    }

    pub fn built_in_iter(&mut self, id: TypeId, value: Value) -> Result<MaybeValue, Raised> {
        let iterator = match id {
            TypeId::GENERIC_ALIAS => Err(Raised::not_supported("unpacking a generic alias")),
            TypeId::STR => str::iter(self, value),
            TypeId::BYTES => bytes::iter(self, value),
            TypeId::LIST => list::iter(self, value),
            TypeId::TUPLE => tuple::iter(self, value),
            TypeId::RANGE => range::iter(self, value),
            TypeId::DICT => dict::iter(self, value),
            TypeId::SET | TypeId::FROZEN_SET => set::iter(self, value),
            TypeId::DICT_KEYS | TypeId::DICT_VALUES | TypeId::DICT_ITEMS => {
                dict::view_iter(self, value)
            }
            TypeId::MAPPING_PROXY => proxy::proxy_iter(self, value),
            TypeId::GENERATOR | TypeId::COROUTINE_WRAPPER => Ok(value),
            _ if iterators::is_iterator(id) => Ok(value),
            _ => return Ok(MaybeValue::NONE),
        };
        iterator.map(MaybeValue::some)
    }

    #[cold]
    #[inline(never)]
    fn not_iterable(&self, value: Value) -> Raised {
        let name = self.type_name(value);
        Raised::type_error(format!("'{name}' object is not iterable"))
    }

    /// Advance without consuming a Python exception or losing a return value.
    pub fn step_in_registers(&mut self, iterator: Value) -> Result<ResumeResult, Raised> {
        self.can_collect(&[iterator]);
        let id = self.type_of(iterator);
        if id == TypeId::GENERATOR {
            let result = self.resume(iterator, ResumeInput::Send(Value::NONE))?;
            if matches!(result, ResumeResult::Yielded(_)) {
                self.charge_step()?;
            }
            return Ok(result);
        }
        if iterators::is_iterator(id) {
            let item = self.built_in_next(id, iterator)?;
            return Ok(item
                .into_option()
                .map_or(ResumeResult::Returned(Value::NONE), ResumeResult::Yielded));
        }
        let entry = self.special_value_of(id, Special::Next)?;
        if entry == Value::UNSET {
            return Err(self.not_iterator(iterator));
        }
        // A subclass can inherit the built-in __next__. Its source has
        // already paid for the item, just as on the direct path above.
        let layout = self.layout_of(iterator);
        let inherited = iterators::is_iterator(layout)
            && entry == self.special_value_of(layout, Special::Next)?;
        let item = self.call_special_entry(id, iterator, entry, &[])?;
        if !inherited {
            self.charge_step()?;
        }
        Ok(ResumeResult::Yielded(item))
    }

    /// Loops consume all forms of exhaustion.
    pub fn next_in_registers(&mut self, iterator: Value) -> Result<MaybeValue, Raised> {
        match self.step_in_registers(iterator) {
            Ok(ResumeResult::Yielded(item)) => Ok(MaybeValue::some(item)),
            Ok(ResumeResult::Returned(_)) => Ok(MaybeValue::NONE),
            Err(error) => end_of_step(self, error),
        }
    }

    /// An iterator forwarding its input must preserve an explicit `StopIteration`.
    pub fn forward_next(&mut self, iterator: Value) -> Result<Option<Value>, Raised> {
        match self.step_in_registers(iterator)? {
            ResumeResult::Yielded(item) => Ok(Some(item)),
            ResumeResult::Returned(Value::NONE) => Ok(None),
            ResumeResult::Returned(value) => Err(self.exhausted(value)),
        }
    }

    pub fn exhausted(&self, value: Value) -> Raised {
        if value == Value::NONE {
            Raised::new(ErrorKind::StopIteration, "")
        } else {
            self.structured_error(ErrorKind::StopIteration, &[value], |object| {
                object.value = value;
            })
        }
    }

    #[cold]
    #[inline(never)]
    fn not_iterator(&self, iterator: Value) -> Raised {
        let name = self.type_name(iterator);
        Raised::type_error(format!("'{name}' object is not an iterator"))
    }

    /// **A collection can happen inside.** The iterator must be a root.
    pub fn built_in_next(&mut self, id: TypeId, iterator: Value) -> Result<MaybeValue, Raised> {
        self.can_collect(&[iterator]);
        let item = if iterators::can_nest(id) {
            self.with_stack(|vm| iterators::next(vm, iterator))?
        } else {
            iterators::next(self, iterator)?
        };
        Ok(MaybeValue::from_option(item))
    }

    /// Like [`Vm::contains`], but allows collections. Both values must be roots.
    pub fn contains_in_registers(
        &mut self,
        container: Value,
        item: Value,
    ) -> Result<Truth, Raised> {
        self.can_collect(&[container, item]);
        let id = self.type_of(container);
        // The most common search. The search in other types needs a larger frame.
        let known = match id {
            _ if self.step_limit.is_some() => None,
            TypeId::LIST => list::contains_simple(self, list::items(self, container), item),
            TypeId::TUPLE => list::contains_simple(self, tuple::items(self, container), item),
            _ => None,
        };
        if let Some(is_there) = known {
            return Ok(Truth::from_bool(is_there));
        }
        if is_built_in(id)
            && let Some(result) = self.built_in_contains(id, container, item)?.into_option()
        {
            return Ok(Truth::from_bool(result));
        }
        let entry = self.special_value_of(id, Special::Contains)?;
        if entry == Value::NONE {
            return Err(self.not_container(container));
        }
        if entry != Value::UNSET {
            let result = self.call_special_entry(id, container, entry, &[item])?;
            return self.truth(result).map(Truth::from_bool);
        }
        self.contains_by_iteration(container, item)
            .map(Truth::from_bool)
    }

    #[cold]
    #[inline(never)]
    fn not_container(&self, container: Value) -> Raised {
        let name = self.type_name(container);
        Raised::type_error(format!("'{name}' object is not a container"))
    }

    /// **A collection can happen inside.** Both values must be roots.
    pub fn built_in_contains(
        &mut self,
        id: TypeId,
        container: Value,
        item: Value,
    ) -> Result<MaybeBool, Raised> {
        self.can_collect(&[container, item]);
        let result = match id {
            TypeId::STR => str::contains(self, container, item),
            TypeId::BYTES => bytes::contains(self, container, item),
            TypeId::LIST => list::contains(self, container, item),
            TypeId::TUPLE => tuple::contains(self, container, item),
            TypeId::RANGE => range::contains(self, container, item),
            TypeId::DICT => dict::contains(self, container, item),
            TypeId::SET | TypeId::FROZEN_SET => set::contains(self, container, item),
            TypeId::DICT_KEYS | TypeId::DICT_ITEMS => dict::view_contains(self, container, item),
            TypeId::MAPPING_PROXY => proxy::proxy_contains(self, container, item),
            _ => return Ok(MaybeBool::NONE),
        };
        result.map(MaybeBool::some)
    }

    /// Searches for an item, for a container without `__contains__`.
    ///
    /// **A collection can happen inside.** This function keeps both values alive as long as it
    /// needs them.
    pub fn contains_by_iteration(&mut self, container: Value, item: Value) -> Result<bool, Raised> {
        self.can_collect_but_keeps(&[container, item]);
        self.with_registers(3, &[container, item], |vm, position| {
            let iterator = vm
                .iter_in_registers(container)
                .map_err(|raised| vm.not_iterable_for_in(container, raised))?;
            let place = position.saturating_add(2);
            vm.interpreter.set_register(place, iterator);
            loop {
                vm.check_stop()?;
                vm.maybe_collect();
                let Some(candidate) = vm.next_in_registers(iterator)?.into_option() else {
                    return Ok(false);
                };
                if vm.equal(candidate, item)? {
                    return Ok(true);
                }
            }
        })
    }

    #[cold]
    #[inline(never)]
    fn not_iterable_for_in(&self, container: Value, raised: Raised) -> Raised {
        if !self.is_error(&raised, ErrorKind::TypeError) {
            return raised;
        }
        let name = self.type_name(container);
        Raised::type_error(format!("argument of type '{name}' is not iterable"))
    }
}

/// Comparison and hashing.
impl Vm {
    fn equal_in_steps(&mut self, left: Value, right: Value) -> Result<bool, Raised> {
        if left == right {
            return Ok(true);
        }
        let result = self.compare(Comparison::Eq, left, right)?;
        self.truth(result)
    }

    fn less_in_steps(&mut self, left: Value, right: Value) -> Result<bool, Raised> {
        let result = self.compare(Comparison::Lt, left, right)?;
        self.truth(result)
    }

    pub fn compare_in_registers(
        &mut self,
        op: Comparison,
        left: Value,
        right: Value,
    ) -> Result<Value, Raised> {
        self.can_collect(&[left, right]);
        let left_type = self.type_of(left);
        let right_type = self.type_of(right);
        let answer = if is_built_in(left_type) && is_built_in(right_type) {
            let mut answer = self.built_in_compare(left_type, op, left, right)?;
            if answer.is_none() && left_type != right_type {
                answer = self.built_in_compare(right_type, op.reflected(), right, left)?;
            }
            answer.into_maybe_value()
        } else {
            self.compare_with_methods(op, left, right, left_type, right_type)?
        };
        match (answer.into_option(), op) {
            (Some(answer), _) => Ok(answer),
            (None, Comparison::Eq) => Ok(Value::bool(left == right)),
            (None, Comparison::Ne) => Ok(Value::bool(left != right)),
            (None, _) => Err(self.unsupported_compare(op, left, right)),
        }
    }

    #[cold]
    #[inline(never)]
    fn unsupported_compare(&self, op: Comparison, left: Value, right: Value) -> Raised {
        let symbol = op.symbol();
        let left = self.type_name(left);
        let right = self.type_name(right);
        Raised::type_error(format!(
            "'{symbol}' not supported between instances of '{left}' and '{right}'"
        ))
    }

    /// Compares two objects if the type of the left one knows how. [`MaybeBool::NONE`]
    /// stands for `NotImplemented`.
    ///
    /// **A collection can happen inside.** Both values must be roots.
    pub fn built_in_compare(
        &mut self,
        id: TypeId,
        op: Comparison,
        left: Value,
        right: Value,
    ) -> Result<MaybeBool, Raised> {
        self.can_collect(&[left, right]);
        match id {
            TypeId::BOOL | TypeId::INT => int::compare(self, op, left, right),
            TypeId::FLOAT => float::compare(self, op, left, right),
            TypeId::STR => str::compare(self, op, left, right),
            TypeId::BYTES => bytes::compare(self, op, left, right),
            TypeId::RANGE => range::compare(self, op, left, right),
            TypeId::BOUND_METHOD | TypeId::BUILT_IN_METHOD | TypeId::METHOD_WRAPPER => {
                function::compare_methods(self, op, left, right)
            }
            // These compare their items, which can be collections too.
            TypeId::UNION
            | TypeId::GENERIC_ALIAS
            | TypeId::LIST
            | TypeId::TUPLE
            | TypeId::SLICE
            | TypeId::DICT
            | TypeId::SET
            | TypeId::FROZEN_SET
            | TypeId::DICT_KEYS
            | TypeId::DICT_ITEMS
            | TypeId::MAPPING_PROXY => self.with_stack_in(COMPARE_RECURSION, |vm| match id {
                TypeId::UNION | TypeId::GENERIC_ALIAS => annotations::compare(vm, op, left, right),
                TypeId::LIST => list::compare(vm, op, left, right),
                TypeId::TUPLE => tuple::compare(vm, op, left, right),
                TypeId::SLICE => slice::compare(vm, op, left, right),
                TypeId::DICT => dict::compare(vm, op, left, right),
                TypeId::SET | TypeId::FROZEN_SET => set::compare(vm, op, left, right),
                TypeId::DICT_KEYS | TypeId::DICT_ITEMS => dict::compare_views(vm, op, left, right),
                _ => proxy::compare_proxies(vm, op, left, right),
            }),
            _ => Ok(MaybeBool::NONE),
        }
    }

    #[inline(never)]
    fn compare_with_methods(
        &mut self,
        op: Comparison,
        left: Value,
        right: Value,
        left_type: TypeId,
        right_type: TypeId,
    ) -> Result<MaybeValue, Raised> {
        let reflected = op.reflected().method();
        let right_goes_first = left_type != right_type && self.is_subclass(right_type, left_type);
        if right_goes_first {
            let answer = self.attempt_with_type(right, right_type, reflected, left)?;
            if answer.is_some() {
                return Ok(answer);
            }
        }
        let answer = self.attempt_with_type(left, left_type, op.method(), right)?;
        if answer.is_some() {
            return Ok(answer);
        }
        // This is also right for two objects of one type, unlike for `+`.
        if right_goes_first {
            return Ok(MaybeValue::NONE);
        }
        self.attempt_with_type(right, right_type, reflected, left)
    }

    /// Calls a special method with one argument when the caller already computed `owner`.
    /// Returns [`MaybeValue::NONE`] if the type does not have it or returns `NotImplemented`.
    fn attempt_with_type(
        &mut self,
        value: Value,
        owner: TypeId,
        method: Special,
        argument: Value,
    ) -> Result<MaybeValue, Raised> {
        let answer = self.call_special_with_type(owner, value, method, &[argument])?;
        Ok(answer.filter(|answer| answer != Value::NOT_IMPLEMENTED))
    }

    pub fn hash_in_registers(&mut self, value: Value) -> Result<i64, Raised> {
        self.can_collect_but_keeps(&[value]);
        let id = self.type_of(value);
        if is_built_in(id) {
            return self.built_in_hash(id, value);
        }
        let entry = self.special_of(id, Special::Hash);
        if entry == Value::NONE {
            return Err(self.unhashable(value));
        }
        let hash = if entry == Value::UNSET {
            Value::NONE
        } else {
            self.call_special_entry(id, value, entry, &[])?
        };
        match self.as_int(hash) {
            // The result of `__hash__` does not need to be the hash of itself.
            Some(IntRef::Small(hash)) => Ok(avoid_minus_one(hash)),
            Some(IntRef::Big(_)) => Ok(int::hash(self, hash)),
            None => Err(Raised::type_error(
                "__hash__ method should return an integer",
            )),
        }
    }

    pub fn built_in_hash(&mut self, id: TypeId, value: Value) -> Result<i64, Raised> {
        match id {
            TypeId::BOOL | TypeId::INT => Ok(int::hash(self, value)),
            TypeId::FLOAT => float::hash(self, value),
            TypeId::STR => Ok(str::hash(self, value)),
            TypeId::BYTES => bytes::hash(self, value),
            TypeId::RANGE => range::hash(self, value),
            // These hash what they hold, which can hold the next one. A method can even have
            // another method as its function.
            TypeId::BOUND_METHOD
            | TypeId::BUILT_IN_METHOD
            | TypeId::METHOD_WRAPPER
            | TypeId::TUPLE
            | TypeId::SLICE
            | TypeId::UNION
            | TypeId::GENERIC_ALIAS
            | TypeId::FROZEN_SET => self.with_stack(|vm| match id {
                TypeId::UNION | TypeId::GENERIC_ALIAS => annotations::hash(vm, value),
                TypeId::TUPLE => tuple::hash(vm, value),
                TypeId::SLICE => slice::hash(vm, value),
                TypeId::FROZEN_SET => set::hash(vm, value),
                _ => function::hash_method(vm, value),
            }),
            // `CPython` asks the dictionary behind it.
            TypeId::MAPPING_PROXY => Err(Raised::type_error("unhashable type: 'dict'")),
            _ if !self.type_object(id).flags.is_hashable() => Err(self.unhashable(value)),
            _ => Ok(identity_hash(value)),
        }
    }

    #[cold]
    #[inline(never)]
    fn unhashable(&self, value: Value) -> Raised {
        let name = self.type_name(value);
        Raised::type_error(format!("unhashable type: '{name}'"))
    }
}

/// `CPython` uses -1 for errors.
pub const fn avoid_minus_one(hash: i64) -> i64 {
    if hash == -1 { -2 } else { hash }
}

/// The hash of an object that is only equal to itself.
#[allow(
    clippy::as_conversions,
    clippy::cast_possible_wrap,
    reason = "any number is a good hash"
)]
pub fn identity_hash(value: Value) -> i64 {
    if let Some(object) = value.as_heap_pointer() {
        // The lowest bits are always 0.
        return (object.addr() >> 4) as i64;
    }
    match value {
        Value::NONE => 0xFCA8_6420,
        Value::ELLIPSIS => 0xFCA8_6421,
        _ => 0xFCA8_6422,
    }
}

/// Text.
impl Vm {
    pub fn repr_in_registers(&mut self, value: Value) -> Result<Value, Raised> {
        self.can_collect(&[value]);
        let id = self.type_of(value);
        if is_built_in(id) {
            return self.built_in_repr(id, value);
        }
        self.call_for_text(value, Special::Repr, "__repr__")
    }

    /// **A collection can happen inside.** The value must be a root.
    pub fn built_in_repr(&mut self, id: TypeId, value: Value) -> Result<Value, Raised> {
        self.can_collect(&[value]);
        match id {
            TypeId::UNSET => Err(Raised::unset()),
            TypeId::NONE | TypeId::ELLIPSIS | TypeId::NOT_IMPLEMENTED => none::repr(self, value),
            TypeId::BOOL => bool::repr(self, value),
            TypeId::INT => int::repr(self, value),
            TypeId::FLOAT => float::repr(self, value),
            TypeId::STR => str::repr(self, value),
            TypeId::BYTES => bytes::repr(self, value),
            TypeId::CODE => code::repr(self, value),
            TypeId::FUNCTION
            | TypeId::HOST_FUNCTION
            | TypeId::BUILT_IN_FUNCTION
            | TypeId::METHOD_DESCRIPTOR
            | TypeId::BUILT_IN_METHOD
            | TypeId::METHOD_WRAPPER
            | TypeId::MEMBER_DESCRIPTOR
            | TypeId::GETSET_DESCRIPTOR => function::repr(self, value),
            TypeId::TYPE => class::repr_type(self, value),
            // These contain other values, which can contain them again.
            TypeId::RANGE => range::repr(self, value),
            TypeId::UNION
            | TypeId::GENERIC_ALIAS
            | TypeId::BOUND_METHOD
            | TypeId::LIST
            | TypeId::TUPLE
            | TypeId::SLICE
            | TypeId::DICT
            | TypeId::SET
            | TypeId::FROZEN_SET
            | TypeId::DICT_KEYS
            | TypeId::DICT_VALUES
            | TypeId::DICT_ITEMS
            | TypeId::MAPPING_PROXY
            | TypeId::SUPER => self.with_stack_in(REPR_RECURSION, |vm| match id {
                TypeId::BOUND_METHOD => function::repr_method(vm, value),
                TypeId::UNION | TypeId::GENERIC_ALIAS => annotations::repr(vm, value),
                TypeId::LIST => list::repr(vm, value),
                TypeId::TUPLE => tuple::repr(vm, value),
                TypeId::SLICE => slice::repr(vm, value),
                TypeId::DICT => dict::repr(vm, value),
                TypeId::SET | TypeId::FROZEN_SET => set::repr(vm, value),
                TypeId::DICT_KEYS | TypeId::DICT_VALUES | TypeId::DICT_ITEMS => {
                    dict::repr_view(vm, value)
                }
                TypeId::MAPPING_PROXY => proxy::repr_proxy(vm, value),
                _ => super_type::repr(vm, value),
            }),
            id if ErrorKind::from_type(id).is_some() => self.with_stack_in(REPR_RECURSION, |vm| {
                crate::types::exception::repr(vm, value)
            }),
            _ => class::default_repr(self, value),
        }
    }

    pub fn str_in_registers(&mut self, value: Value) -> Result<Value, Raised> {
        self.can_collect(&[value]);
        let id = self.type_of(value);
        if id == TypeId::STR {
            return Ok(value);
        }
        if ErrorKind::from_type(id).is_some() {
            return self.with_stack(|vm| crate::types::exception::display(vm, value));
        }
        if id == TypeId::MAPPING_PROXY {
            return self.with_stack_in(REPR_RECURSION, |vm| proxy::str_proxy(vm, value));
        }
        if is_built_in(id) {
            return self.built_in_repr(id, value);
        }
        let default = self.special_of(TypeId::OBJECT, Special::Str);
        let method = if self.special(value, Special::Str) == default {
            // Only the message shows the difference.
            Special::Repr
        } else {
            Special::Str
        };
        self.call_for_text(value, method, "__str__")
    }

    fn call_for_text(
        &mut self,
        value: Value,
        method: Special,
        name: &str,
    ) -> Result<Value, Raised> {
        let text = self.call_special_in_registers(value, method, &[])?;
        let text = text.unwrap_or(Value::NONE);
        if self.heap.str(text).is_none() {
            return Err(self.bad_text_return(name, text));
        }
        Ok(text)
    }

    #[cold]
    #[inline(never)]
    fn bad_text_return(&self, name: &str, text: Value) -> Raised {
        let given = self.type_name(text);
        Raised::type_error(format!("{name} returned non-string (type {given})"))
    }

    fn ascii_in_steps(&mut self, value: Value) -> Result<Value, Raised> {
        let repr = self.repr(value)?;
        let Some(text) = self.heap.str(repr).filter(|text| !text.is_ascii()) else {
            return Ok(repr);
        };
        self.charge_items(text.char_len())?;
        let Some(text) = self.heap.str(repr) else {
            return Ok(repr);
        };
        let mut result = TextBuilder::new();
        let mut escape = String::new();
        for character in text.as_str().chars() {
            self.check_stop()?;
            if character.is_ascii() {
                result.push_char(self, character)?;
            } else {
                escape.clear();
                str::write_number(&mut escape, character);
                result.push(self, &escape)?;
            }
        }
        result.finish(self)
    }

    fn format_in_steps(&mut self, value: Value, spec: Value) -> Result<Value, Raised> {
        if self.heap.str(spec).is_none() {
            return Err(self.bad_format_arg(spec));
        }
        let id = self.type_of(value);
        if is_built_in(id) {
            return self.built_in_format(id, value, spec);
        }
        let text = self.call_special(value, Special::Format, &[spec])?;
        let text = text.unwrap_or(Value::NONE);
        if self.heap.str(text).is_none() {
            return Err(self.bad_format_return(text));
        }
        Ok(text)
    }

    #[cold]
    #[inline(never)]
    fn bad_format_arg(&self, spec: Value) -> Raised {
        let name = self.name_of_argument(spec);
        Raised::type_error(format!("format() argument 2 must be str, not {name}"))
    }

    #[cold]
    #[inline(never)]
    fn bad_format_return(&self, text: Value) -> Raised {
        let name = self.type_name(text);
        Raised::type_error(format!("__format__ must return a str, not {name}"))
    }

    pub fn built_in_format(
        &mut self,
        id: TypeId,
        value: Value,
        spec: Value,
    ) -> Result<Value, Raised> {
        match id {
            TypeId::BOOL => bool::format(self, value, spec),
            TypeId::INT => int::format(self, value, spec),
            TypeId::FLOAT => float::format(self, value, spec),
            TypeId::STR => str::format(self, value, spec),
            _ => class::default_format(self, value, spec),
        }
    }
}

/// Items.
impl Vm {
    pub fn get_item_in_registers(&mut self, object: Value, key: Value) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[object, key]);
        let id = self.type_of(object);
        if is_built_in(id)
            && let Some(item) = self.built_in_get_item(id, object, key)?.into_option()
        {
            return Ok(item);
        }
        if let Some(item) = self
            .call_special_with_type(id, object, Special::GetItem, &[key])?
            .into_option()
        {
            return Ok(item);
        }
        let Some(class) = self.heap.get::<Type>(object).map(|class| class.id) else {
            return Err(self.not_subscriptable(object));
        };
        // `type` itself accepts parameters without exposing a class method to metaclasses.
        if class == TypeId::TYPE {
            return annotations::alias(self, object, key);
        }
        // The two calls need `method` and `key` at different times, so this must not collect.
        self.without_collection(|vm| {
            let name = Special::ClassGetItem.symbol();
            let Some(method) = vm
                .find_attr_in_registers(object, name)?
                .into_option()
                .filter(|&method| method != Value::NONE)
            else {
                return Err(vm.type_not_subscriptable(class));
            };
            vm.call(method, &[key])
        })
    }

    #[cold]
    #[inline(never)]
    fn not_subscriptable(&self, object: Value) -> Raised {
        let name = self.type_name(object);
        Raised::type_error(format!("'{name}' object is not subscriptable"))
    }

    #[cold]
    #[inline(never)]
    fn type_not_subscriptable(&self, class: TypeId) -> Raised {
        let name = self.class_name(class);
        Raised::type_error(format!("type '{name}' is not subscriptable"))
    }

    /// **A collection can happen inside**, in `__missing__` of a dictionary. The values need no
    /// roots, but are lost afterwards.
    pub fn built_in_get_item(
        &mut self,
        id: TypeId,
        object: Value,
        key: Value,
    ) -> Result<MaybeValue, Raised> {
        self.can_collect_but_keeps(&[object, key]);
        let item = match id {
            TypeId::STR => str::get_item(self, object, key),
            TypeId::BYTES => bytes::get_item(self, object, key),
            TypeId::LIST => list::get_item(self, object, key),
            TypeId::TUPLE => tuple::get_item(self, object, key),
            TypeId::RANGE => range::get_item(self, object, key),
            TypeId::DICT => dict::get_item(self, object, key),
            TypeId::UNION | TypeId::GENERIC_ALIAS => annotations::resubscribe(self, object),
            TypeId::MAPPING_PROXY => proxy::proxy_get_item(self, object, key),
            _ => return Ok(MaybeValue::NONE),
        };
        item.map(MaybeValue::some)
    }

    pub fn set_item_in_registers(
        &mut self,
        object: Value,
        key: Value,
        value: Value,
    ) -> Result<(), Raised> {
        self.can_collect(&[object, key, value]);
        let id = self.type_of(object);
        if self.built_in_set_item(id, object, key, value)?.as_bool() {
            return Ok(());
        }
        let done = self.call_special_with_type(id, object, Special::SetItem, &[key, value])?;
        if done.is_none() {
            return Err(self.no_item_change(object, key, Special::DelItem));
        }
        Ok(())
    }

    /// Returns [`Truth::FALSE`] if the type does not support this.
    ///
    /// **A collection can happen inside.** All values must be roots.
    pub fn built_in_set_item(
        &mut self,
        id: TypeId,
        object: Value,
        key: Value,
        value: Value,
    ) -> Result<Truth, Raised> {
        self.can_collect(&[object, key, value]);
        match id {
            TypeId::LIST => list::set_item(self, object, key, value).map(|()| Truth::TRUE),
            TypeId::DICT => dict::set_item(self, object, key, value).map(|()| Truth::TRUE),
            _ => Ok(Truth::FALSE),
        }
    }

    pub fn delete_item_in_registers(&mut self, object: Value, key: Value) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[object, key]);
        let id = self.type_of(object);
        if self.built_in_delete_item(id, object, key)?.as_bool() {
            return Ok(());
        }
        let done = self.call_special_with_type(id, object, Special::DelItem, &[key])?;
        if done.is_none() {
            return Err(self.no_item_change(object, key, Special::SetItem));
        }
        Ok(())
    }

    /// Returns [`Truth::FALSE`] if the type does not support this.
    pub fn built_in_delete_item(
        &mut self,
        id: TypeId,
        object: Value,
        key: Value,
    ) -> Result<Truth, Raised> {
        match id {
            TypeId::LIST => list::delete_item(self, object, key).map(|()| Truth::TRUE),
            TypeId::DICT => dict::delete_item(self, object, key).map(|()| Truth::TRUE),
            _ => Ok(Truth::FALSE),
        }
    }

    /// `CPython` has one slot for both changes, so it notices later that only the `other`
    /// one exists.
    #[cold]
    #[inline(never)]
    fn no_item_change(&self, object: Value, key: Value, other: Special) -> Raised {
        if let Some(raised) = proxy::no_proxy_change(self, object) {
            return raised;
        }
        if self.has_special(object, other) {
            return Raised::attribute_error(match other {
                Special::SetItem => "__delitem__",
                _ => "__setitem__",
            });
        }
        let name = self.type_name(object);
        if other == Special::DelItem {
            return Raised::type_error(format!("'{name}' object does not support item assignment"));
        }
        // `CPython` has a second message for sequences, and all classes of a program count
        // as such.
        let id = self.type_of(object);
        let is_sequence = !is_built_in(id)
            || matches!(
                id,
                TypeId::STR
                    | TypeId::BYTES
                    | TypeId::TUPLE
                    | TypeId::RANGE
                    | TypeId::SET
                    | TypeId::FROZEN_SET
                    | TypeId::DICT_KEYS
                    | TypeId::DICT_VALUES
                    | TypeId::DICT_ITEMS
                    | TypeId::MAPPING_PROXY
            );
        let is_index = self.as_int(key).is_some() || self.has_special(key, Special::Index);
        let verb = if is_sequence && is_index {
            "doesn't"
        } else {
            "does not"
        };
        Raised::type_error(format!("'{name}' object {verb} support item deletion"))
    }
}

/// Whether `left *= right` does not ask `right` for a sequence. In `CPython`, that is so if
/// `left` has functions for sequences, even if repeating is not one of them. A class of a
/// program always has them.
fn ends_at_left(left: TypeId, op: Operator, symbol: &str) -> bool {
    matches!(op, Operator::Mul)
        && symbol == op.in_place_symbol()
        && (!is_built_in(left)
            || matches!(
                left,
                TypeId::RANGE
                    | TypeId::DICT
                    | TypeId::SET
                    | TypeId::FROZEN_SET
                    | TypeId::DICT_KEYS
                    | TypeId::DICT_VALUES
                    | TypeId::DICT_ITEMS
                    | TypeId::MAPPING_PROXY
            ))
}

/// The types that do `+` and `*` as sequences.
pub const fn is_sequence(layout: TypeId) -> bool {
    matches!(
        layout,
        TypeId::STR | TypeId::BYTES | TypeId::LIST | TypeId::TUPLE
    )
}

/// Operators.
impl Vm {
    pub fn binary_in_registers(
        &mut self,
        op: Operator,
        left: Value,
        right: Value,
    ) -> Result<Value, Raised> {
        self.can_collect(&[left, right]);
        let left_type = self.type_of(left);
        let right_type = self.type_of(right);
        self.binary_or_error(op, left, right, left_type, right_type, op.symbol())
    }

    pub fn in_place_in_registers(
        &mut self,
        op: Operator,
        left: Value,
        right: Value,
    ) -> Result<Value, Raised> {
        self.can_collect(&[left, right]);
        let left_type = self.type_of(left);
        let right_type = self.type_of(right);
        let symbol = op.in_place_symbol();
        let are_built_in = is_built_in(left_type) && is_built_in(right_type);
        if are_built_in || !self.changes_after_numbers(left_type, op) {
            let answer = if is_built_in(left_type) {
                self.built_in_in_place(left_type, op, left, right)?
            } else {
                let (_, _, in_place) = op.methods();
                self.attempt_with_type(left, left_type, in_place, right)?
            };
            if let Some(answer) = answer.into_option() {
                return Ok(answer);
            }
            return self.binary_or_error(op, left, right, left_type, right_type, symbol);
        }
        if let Some(answer) = self
            .binary_as_numbers(op, left, right, left_type, right_type)?
            .into_option()
        {
            return Ok(answer);
        }
        let layout = self.type_object(left_type).layout;
        if let Some(answer) = self
            .built_in_in_place(layout, op, left, right)?
            .into_option()
        {
            return Ok(answer);
        }
        // A list can still change itself if its class has replaced only `*`.
        if op == Operator::Mul && layout == TypeId::LIST {
            return Err(self.no_repeat_count(right));
        }
        self.binary_as_sequence(op, left, right, left_type, right_type, symbol)
    }

    /// Whether `left op= right` tries `left op right` with the methods of numbers before a
    /// sequence changes itself, see [`Vm::is_sequence_operator`]. In `CPython`, `+=` of a
    /// subclass is an exception.
    fn changes_after_numbers(&self, left: TypeId, op: Operator) -> bool {
        let (_, _, in_place) = op.methods();
        let class = self.type_object(left);
        match op {
            Operator::Add => left == TypeId::LIST,
            Operator::Mul => {
                is_sequence(class.layout)
                    && (is_built_in(left)
                        || class.special(in_place) == self.special_of(class.layout, in_place))
            }
            _ => false,
        }
    }

    /// Whether this type does `+` or `*` as a sequence and not as a number.
    ///
    /// `CPython` asks both operands for a number first. So in `[1] + x`, the method
    /// `x.__radd__` comes before the list. A class that replaces one of the methods of its
    /// sequence counts as a number.
    fn is_sequence_operator(&self, id: TypeId, op: Operator) -> bool {
        if !matches!(op, Operator::Add | Operator::Mul) {
            return false;
        }
        let class = self.type_object(id);
        if !is_sequence(class.layout) || is_built_in(id) {
            return is_sequence(class.layout);
        }
        let (method, reflected, _) = op.methods();
        class.special(method) == self.special_of(class.layout, method)
            && class.special(reflected) == self.special_of(class.layout, reflected)
    }

    fn binary_or_error(
        &mut self,
        op: Operator,
        left: Value,
        right: Value,
        left_type: TypeId,
        right_type: TypeId,
        symbol: &str,
    ) -> Result<Value, Raised> {
        if !is_built_in(left_type) || !is_built_in(right_type) {
            if let Some(answer) = self
                .binary_as_numbers(op, left, right, left_type, right_type)?
                .into_option()
            {
                return Ok(answer);
            }
            return self.binary_as_sequence(op, left, right, left_type, right_type, symbol);
        }
        let mut answer = self.built_in_binary(left_type, op, left, right)?;
        let is_asked = left_type != right_type && !ends_at_left(left_type, op, symbol);
        if answer.is_none() && is_asked {
            answer = self.built_in_binary(right_type, op, left, right)?;
        }
        answer.ok_or_else(|| {
            self.unsupported_operands(op, left, right, left_type, right_type, symbol)
        })
    }

    /// The second step for `+` and `*`, after [`Vm::binary_as_numbers`]. Only one operand
    /// gets the chance to be the sequence.
    fn binary_as_sequence(
        &mut self,
        op: Operator,
        left: Value,
        right: Value,
        left_type: TypeId,
        right_type: TypeId,
        symbol: &str,
    ) -> Result<Value, Raised> {
        let answer = match self.sequence_operand(op, left, right, left_type, right_type, symbol) {
            Some((sequence, owner)) if op == Operator::Mul => {
                let number = if sequence == left { right } else { left };
                self.repeat(sequence, self.type_object(owner).layout, number)?
            }
            Some((_, owner)) => {
                let layout = self.type_object(owner).layout;
                self.built_in_binary(layout, op, left, right)?
            }
            None => MaybeValue::NONE,
        };
        answer.ok_or_else(|| {
            self.unsupported_operands(op, left, right, left_type, right_type, symbol)
        })
    }

    /// `sequence * number`, or [`MaybeValue::NONE`] if `number` is not a kind of integer.
    /// The number can be a sequence too, so this does not leave it to the type to find out
    /// which is which.
    fn repeat(
        &mut self,
        sequence: Value,
        layout: TypeId,
        number: Value,
    ) -> Result<MaybeValue, Raised> {
        let Some(count) = self.repeat_count(number)? else {
            return Ok(MaybeValue::NONE);
        };
        let repeated = match layout {
            TypeId::STR => str::repeat(self, sequence, count)?,
            TypeId::BYTES => bytes::repeat(self, sequence, count)?,
            TypeId::LIST => list::repeat_value(self, sequence, count)?,
            TypeId::TUPLE => tuple::repeat(self, sequence, count)?,
            _ => return Ok(MaybeValue::NONE),
        };
        Ok(MaybeValue::some(repeated))
    }

    /// The operand that does `op` as a sequence, with its already-computed type.
    fn sequence_operand(
        &self,
        op: Operator,
        left: Value,
        right: Value,
        left_type: TypeId,
        right_type: TypeId,
        symbol: &str,
    ) -> Option<(Value, TypeId)> {
        if self.is_sequence_operator(left_type, op) {
            return Some((left, left_type));
        }
        let is_asked = op == Operator::Mul && !ends_at_left(left_type, op, symbol);
        (is_asked && self.is_sequence_operator(right_type, op)).then_some((right, right_type))
    }

    /// Evaluates an operator if one of the operands has this type, and the type knows
    /// what to do. The operands are always in the order of the program. [`MaybeValue::NONE`]
    /// stands for `NotImplemented`.
    ///
    /// **A collection can happen inside.** Both operands must be roots.
    pub fn built_in_binary(
        &mut self,
        id: TypeId,
        op: Operator,
        left: Value,
        right: Value,
    ) -> Result<MaybeValue, Raised> {
        self.can_collect(&[left, right]);
        match id {
            TypeId::TYPE | TypeId::UNION | TypeId::GENERIC_ALIAS if op == Operator::Or => {
                annotations::union(self, left, right)
            }
            TypeId::BOOL => bool::binary(self, op, left, right),
            TypeId::INT => int::binary_operator(self, op, left, right),
            TypeId::FLOAT => float::binary(self, op, left, right),
            TypeId::STR => str::binary(self, op, left, right),
            TypeId::BYTES => bytes::binary(self, op, left, right),
            TypeId::LIST => list::binary(self, op, left, right),
            TypeId::TUPLE => tuple::binary(self, op, left, right),
            TypeId::DICT => dict::binary(self, op, left, right),
            TypeId::SET | TypeId::FROZEN_SET => set::binary(self, op, left, right),
            TypeId::DICT_KEYS | TypeId::DICT_ITEMS => dict::binary_views(self, op, left, right),
            _ => Ok(MaybeValue::NONE),
        }
    }

    /// Changes `left` itself if its type can do that.
    ///
    /// **A collection can happen inside.** Both operands must be roots.
    pub fn built_in_in_place(
        &mut self,
        id: TypeId,
        op: Operator,
        left: Value,
        right: Value,
    ) -> Result<MaybeValue, Raised> {
        self.can_collect(&[left, right]);
        match id {
            TypeId::LIST => list::in_place(self, op, left, right),
            TypeId::DICT => dict::in_place(self, op, left, right),
            TypeId::SET => set::in_place(self, op, left, right),
            _ => Ok(MaybeValue::NONE),
        }
    }

    /// Asks both operands in the order of Python, except for those that are only sequences.
    #[inline(never)]
    fn binary_as_numbers(
        &mut self,
        op: Operator,
        left: Value,
        right: Value,
        left_type: TypeId,
        right_type: TypeId,
    ) -> Result<MaybeValue, Raised> {
        let (method, reflected, _) = op.methods();
        let left_is_number = !self.is_sequence_operator(left_type, op);
        let right_is_number = left_type != right_type && !self.is_sequence_operator(right_type, op);
        // `divmod` in `builtins.rs` has the same rule.
        let right_goes_first = right_is_number
            && self.is_subclass(right_type, left_type)
            && self.special_value_of(right_type, reflected)?
                != self.special_value_of(left_type, reflected)?;
        if right_goes_first {
            let answer = self.attempt_as_number(right, right_type, reflected, left)?;
            if answer.is_some() {
                return Ok(answer);
            }
        }
        if left_is_number {
            let answer = self.attempt_as_number(left, left_type, method, right)?;
            if answer.is_some() {
                return Ok(answer);
            }
        }
        if right_goes_first || !right_is_number {
            return Ok(MaybeValue::NONE);
        }
        self.attempt_as_number(right, right_type, reflected, left)
    }

    /// Like [`Vm::attempt_with_type`], but a method that a class has from its sequence
    /// raises an error instead of returning `NotImplemented`.
    fn attempt_as_number(
        &mut self,
        value: Value,
        owner: TypeId,
        method: Special,
        argument: Value,
    ) -> Result<MaybeValue, Raised> {
        let entry = self.special_value_of(owner, method)?;
        if entry == Value::UNSET {
            return Ok(MaybeValue::NONE);
        }
        let layout = self.type_object(owner).layout;
        let is_inherited = is_sequence(layout) && entry == self.special_value_of(layout, method)?;
        if is_inherited && matches!(method, Special::Mul | Special::RMul) {
            let answer = self.repeat(value, layout, argument)?;
            return if answer.is_some() {
                Ok(answer)
            } else {
                let name = self.type_name(argument);
                Err(Raised::type_error(format!(
                    "'{name}' object cannot be interpreted as an integer"
                )))
            };
        }
        let result = self.call_special_entry(owner, value, entry, &[argument])?;
        if result == Value::NOT_IMPLEMENTED {
            if is_inherited && method == Special::Add {
                return Err(self.no_concatenation(value, argument));
            }
            return Ok(MaybeValue::NONE);
        }
        Ok(MaybeValue::some(result))
    }

    #[cold]
    #[inline(never)]
    fn unsupported_operands(
        &self,
        op: Operator,
        left: Value,
        right: Value,
        left_type: TypeId,
        right_type: TypeId,
        symbol: &str,
    ) -> Raised {
        match self.sequence_operand(op, left, right, left_type, right_type, symbol) {
            Some(_) if op == Operator::Add => self.no_concatenation(left, right),
            Some((sequence, _)) if sequence == left => self.no_repeat_count(right),
            Some(_) => self.no_repeat_count(left),
            None => {
                let left = self.class_name(left_type);
                let right = self.class_name(right_type);
                Raised::type_error(format!(
                    "unsupported operand type(s) for {symbol}: '{left}' and '{right}'"
                ))
            }
        }
    }

    #[cold]
    pub fn no_concatenation(&self, left: Value, right: Value) -> Raised {
        let name = self.type_name(right);
        let layout = self.layout_of(left);
        if layout == TypeId::BYTES {
            let left = self.type_name(left);
            return Raised::type_error(format!("can't concat {name} to {left}"));
        }
        let sequence = &self.type_object(layout).name;
        Raised::type_error(format!(
            "can only concatenate {sequence} (not \"{name}\") to {sequence}"
        ))
    }

    #[cold]
    fn no_repeat_count(&self, value: Value) -> Raised {
        let name = self.type_name(value);
        Raised::type_error(format!(
            "can't multiply sequence by non-int of type '{name}'"
        ))
    }

    pub fn unary_in_registers(&mut self, op: UnaryOperator, value: Value) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[value]);
        let id = self.type_of(value);
        let answer = if is_built_in(id) {
            self.built_in_unary(id, op, value)?
        } else {
            self.call_special_with_type(id, value, op.method(), &[])?
        };
        answer.ok_or_else(|| self.bad_unary(op, value))
    }

    #[cold]
    #[inline(never)]
    fn bad_unary(&self, op: UnaryOperator, value: Value) -> Raised {
        let symbol = op.symbol();
        let name = self.type_name(value);
        Raised::type_error(format!("bad operand type for unary {symbol}: '{name}'"))
    }

    pub fn built_in_unary(
        &mut self,
        id: TypeId,
        op: UnaryOperator,
        value: Value,
    ) -> Result<MaybeValue, Raised> {
        match id {
            TypeId::BOOL | TypeId::INT => int::unary(self, op, value),
            TypeId::FLOAT => float::unary(self, op, value),
            _ => Ok(MaybeValue::NONE),
        }
    }
}

/// Numbers.
#[allow(
    clippy::wrong_self_convention,
    reason = "`to_int` and `to_float` can run Python code"
)]
impl Vm {
    /// Reads an integer. This includes `bool` and subclasses of `int`.
    #[inline]
    pub fn as_int(&self, value: Value) -> Option<IntRef<'_>> {
        IntRef::read(&self.heap, value)
    }

    /// Reads a float, also one of a subclass. Integers are none.
    #[inline]
    pub fn as_float(&self, value: Value) -> Option<f64> {
        let float = value.as_float();
        float.or_else(|| self.heap.get::<Float>(value).map(|float| float.value))
    }

    /// `int(value)` for everything except text. A constructor must handle strings and
    /// `bytes` before. The result is an exact `int`.
    pub fn to_int(&mut self, value: Value) -> Result<Value, Raised> {
        let id = self.type_of(value);
        if is_built_in(id) {
            if let Some(number) = self.try_exact_int(value)? {
                return Ok(number);
            }
            if let Some(number) = self.as_float(value) {
                return self.float_to_int(number);
            }
        }
        if let Some(result) = self.call_special(value, Special::Int, &[])?.into_option() {
            return self
                .try_exact_int(result)?
                .ok_or_else(|| self.bad_int_return(result));
        }
        if self.has_special(value, Special::Index) {
            return self.index(value);
        }
        // A subclass of `float` or `int` without a method of its own.
        if let Some(number) = self.try_exact_int(value)? {
            return Ok(number);
        }
        if let Some(number) = self.as_float(value) {
            return self.float_to_int(number);
        }
        Err(self.bad_int_arg(value))
    }

    #[cold]
    #[inline(never)]
    fn bad_int_return(&self, result: Value) -> Raised {
        let name = self.type_name(result);
        Raised::type_error(format!("__int__ returned non-int (type {name})"))
    }

    #[cold]
    #[inline(never)]
    fn bad_int_arg(&self, value: Value) -> Raised {
        let name = self.type_name(value);
        Raised::type_error(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{name}'"
        ))
    }

    /// `float(value)` for everything except text. A constructor must handle strings and
    /// `bytes` before.
    pub fn to_float(&mut self, value: Value) -> Result<f64, Raised> {
        let id = self.type_of(value);
        if is_built_in(id) {
            if let Some(number) = self.as_float(value) {
                return Ok(number);
            }
            if self.as_int(value).is_some() {
                return self.int_to_float(value);
            }
        }
        if let Some(result) = self.call_special(value, Special::Float, &[])?.into_option() {
            return self
                .as_float(result)
                .ok_or_else(|| self.bad_float_return(value, result));
        }
        if self.has_special(value, Special::Index) {
            let number = self.index(value)?;
            return self.int_to_float(number);
        }
        // A subclass of `float` or `int` without a method of its own.
        if let Some(number) = self.as_float(value) {
            return Ok(number);
        }
        if self.as_int(value).is_some() {
            return self.int_to_float(value);
        }
        Err(self.bad_float_arg(value))
    }

    #[cold]
    #[inline(never)]
    fn bad_float_return(&self, value: Value, result: Value) -> Raised {
        let (class, name) = (self.type_name(value), self.type_name(result));
        Raised::type_error(format!(
            "{class}.__float__ returned non-float (type {name})"
        ))
    }

    #[cold]
    #[inline(never)]
    fn bad_float_arg(&self, value: Value) -> Raised {
        let name = self.type_name(value);
        Raised::type_error(format!(
            "float() argument must be a string or a real number, not '{name}'"
        ))
    }

    /// Cuts off the part after the point.
    pub fn float_to_int(&self, number: f64) -> Result<Value, Raised> {
        if number.is_nan() {
            return Err(Raised::value_error("cannot convert float NaN to integer"));
        }
        if number.is_infinite() {
            let message = "cannot convert float infinity to integer";
            return Err(Raised::new(ErrorKind::OverflowError, message));
        }
        self.try_big_int(float_to_big_int(number))
    }

    /// Returns the nearest `float` of any integer.
    pub fn int_to_float(&self, value: Value) -> Result<f64, Raised> {
        match self.as_int(value) {
            Some(IntRef::Small(number)) => Ok(small_int_to_float(number)),
            Some(IntRef::Big(number)) => big_int_to_float(number),
            None => Err(Raised::type_error("this is no integer")),
        }
    }

    fn index_in_registers(&mut self, value: Value) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[value]);
        if let Some(number) = self.try_exact_int(value)? {
            return Ok(number);
        }
        let Some(result) = self
            .call_special_in_registers(value, Special::Index, &[])?
            .into_option()
        else {
            return Err(self.not_an_index(value));
        };
        self.try_exact_int(result)?
            .ok_or_else(|| self.bad_index_return(result))
    }

    #[cold]
    #[inline(never)]
    fn not_an_index(&self, value: Value) -> Raised {
        let name = self.type_name(value);
        Raised::type_error(format!(
            "'{name}' object cannot be interpreted as an integer"
        ))
    }

    #[cold]
    #[inline(never)]
    fn bad_index_return(&self, result: Value) -> Raised {
        let name = self.type_name(result);
        Raised::type_error(format!("__index__ returned non-int (type {name})"))
    }

    /// Returns the value of any integer as an exact `int`.
    pub fn try_exact_int(&self, value: Value) -> Result<Option<Value>, Raised> {
        let Some(number) = self.as_int(value) else {
            return Ok(None);
        };
        Ok(match number {
            _ if self.type_of(value) == TypeId::INT => Some(value),
            IntRef::Small(number) => Some(self.try_int(number)?),
            IntRef::Big(number) => Some(self.heap.try_alloc(number.clone())?),
        })
    }

    /// Reads a position for a slice or a method such as `find`. A number that is too large
    /// becomes the largest or the smallest one.
    pub fn index_clamped(&mut self, value: Value) -> Result<i64, Raised> {
        if let Some(number) = value.as_small_int() {
            return Ok(number);
        }
        let is_integer = self.as_int(value).is_some();
        if !is_integer && !self.has_special(value, Special::Index) {
            return Err(Raised::type_error(
                "slice indices must be integers or None or have an __index__ method",
            ));
        }
        let number = self.index(value)?;
        Ok(match self.as_int(number) {
            Some(IntRef::Small(number)) => number,
            Some(number) if number.is_negative() => i64::MIN,
            _ => i64::MAX,
        })
    }

    /// Reads a number that must fit into an `isize`, or raises `error`. That is
    /// `IndexError` for `a[i]` and `OverflowError` for `'a' * n`.
    pub fn index_or(&mut self, value: Value, error: ErrorKind) -> Result<isize, Raised> {
        let mut number = value.as_small_int();
        if number.is_none() {
            let index = self.index(value)?;
            if let Some(IntRef::Small(index)) = self.as_int(index) {
                number = Some(index);
            }
        }
        number
            .and_then(|number| isize::try_from(number).ok())
            .ok_or_else(|| self.too_large(value, error))
    }

    /// Reads `n` for `'a' * n`. Returns `None` if the value is not a kind of integer, so
    /// that the type can answer `NotImplemented`.
    pub fn repeat_count(&mut self, value: Value) -> Result<Option<isize>, Raised> {
        if self.as_int(value).is_none() && !self.has_special(value, Special::Index) {
            return Ok(None);
        }
        self.index_or(value, ErrorKind::OverflowError).map(Some)
    }

    #[cold]
    #[inline(never)]
    fn too_large(&self, value: Value, error: ErrorKind) -> Raised {
        let name = self.type_name(value);
        Raised::new(
            error,
            format!("cannot fit '{name}' into an index-sized integer"),
        )
    }
}

/// Rounds to the nearest number, and to an even one in the middle.
#[allow(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "this rounds as Python does"
)]
pub const fn small_int_to_float(number: i64) -> f64 {
    number as f64
}

/// Cuts off the part after the point. The number must be finite.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the number is small enough for `i64`, or it has at most 1024 bits"
)]
fn float_to_big_int(number: f64) -> BigInt {
    const LIMIT: f64 = 9_007_199_254_740_992.0;
    if number.abs() < LIMIT {
        return BigInt::from(number as i64);
    }
    // From 2^53 on, there is nothing after the point.
    let bits = number.to_bits();
    let mantissa = (bits & ((1 << 52) - 1)) | (1 << 52);
    let shift = ((bits >> 52) & 0x7FF).saturating_sub(1075);
    let magnitude = BigInt::from(mantissa) << shift;
    if number < 0.0 { -magnitude } else { magnitude }
}

/// What an error in a step of an iterator means for the loop around it.
///
/// Code of the program that runs inside the step can raise `StopIteration`. This ends the
/// loop, but the iterator stays as it is, so a `map` can go on after it.
#[cold]
#[inline(never)]
fn end_of_step(vm: &Vm, raised: Raised) -> Result<MaybeValue, Raised> {
    if vm.is_error(&raised, ErrorKind::StopIteration) {
        Ok(MaybeValue::NONE)
    } else {
        Err(raised)
    }
}
