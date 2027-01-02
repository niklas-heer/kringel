//! All built-in iterators. They are one Rust type, see [`IteratorState`].

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorObject, IteratorState, TypeId};
use crate::native::{Args, Keywords, NativeCode, NativeSpec, Parameters};
use crate::types::{
    Operator, Special, TypeSpec, bytes, dict, is_missing, list, methods, range, set, str, tuple,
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
const fn named_iterator(
    id: TypeId,
    missing: &'static str,
    parameters: Parameters,
    new: NativeCode,
) -> TypeSpec {
    TypeSpec {
        new: Some(NativeSpec::new("__new__", parameters, new)),
        can_be_base: true,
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

const CLASS: Parameters = Parameters::positional(&["cls"]);

pub static REVERSED: TypeSpec = named_iterator(
    TypeId::REVERSED,
    HINT_AND_STATE,
    CLASS.rest().extra_keywords(),
    new_reversed,
);
pub static ENUMERATE: TypeSpec = TypeSpec {
    class_methods: &[super::annotations::CLASS_GET_ITEM],
    ..named_iterator(
        TypeId::ENUMERATE,
        "",
        CLASS.rest().extra_keywords(),
        new_enumerate,
    )
};
pub static ZIP: TypeSpec = named_iterator(
    TypeId::ZIP,
    "__setstate__",
    CLASS.rest().keyword_only(&["strict"]),
    new_zip,
);
pub static MAP: TypeSpec = named_iterator(TypeId::MAP, "", CLASS.rest().extra_keywords(), new_map);
pub static FILTER: TypeSpec = named_iterator(
    TypeId::FILTER,
    "",
    CLASS.rest().extra_keywords(),
    new_filter,
);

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
    if cfg!(debug_assertions) && can_nest(vm.type_of(iterator)) {
        vm.can_collect(&[iterator]);
    }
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
        IteratorState::Callable { function, .. } => call_again(vm, iterator, function),
        IteratorState::Enumerate {
            iterator: inner, ..
        } => count_next(vm, iterator, inner),
        IteratorState::Zip { .. } => {
            next_of_all(vm, iterator, |vm, _, items| vm.heap.alloc_tuple(items))
        }
        IteratorState::Map { .. } => next_of_all(vm, iterator, call_for_items),
        IteratorState::Filter {
            function,
            iterator: inner,
        } => next_accepted(vm, function, inner),
    }
}

/// Where an iterator is.
pub fn state(vm: &Vm, iterator: Value) -> Result<&IteratorState, Raised> {
    Ok(&vm.object::<IteratorObject>(iterator)?.state)
}

/// Charge the source item before committing its new position. Adapters such as
/// filter and zip consume these same steps, even when they return no output.
pub fn advance(vm: &mut Vm, iterator: Value, state: IteratorState) -> Result<(), Raised> {
    vm.charge_step()?;
    vm.object_mut::<IteratorObject>(iterator)?.state = state;
    Ok(())
}

/// Ends an iterator for good, also if its collection grows again.
pub fn end(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    vm.object_mut::<IteratorObject>(iterator)?.state = IteratorState::Done {};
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

/// Raises an error for keywords, unless an `__init__` of a subclass reads them.
fn refuse_keywords(vm: &Vm, args: Args, class: TypeId, name: &str) -> Result<(), Raised> {
    if args.extra_keywords(vm).is_some() && vm.types.get(class).flags.has_default_init() {
        let message = format!("{name}() takes no keyword arguments");
        return Err(Raised::type_error(message));
    }
    Ok(())
}

/// `reversed(sequence)`, which returns what `__reversed__` gives. A type without that method
/// needs `__len__` and `__getitem__`.
fn new_reversed(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::REVERSED)?;
    refuse_keywords(vm, args, class, "reversed")?;
    let sequence = args.rest(vm, 0).filter(|_| args.rest_len() == 1);
    let sequence = sequence.ok_or_else(|| {
        let given = args.rest_len();
        Raised::type_error(format!("reversed expected 1 argument, got {given}"))
    })?;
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
    vm.try_alloc_as(IteratorObject { state }, class)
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
    let key = vm.try_int(index)?;
    match vm.get_item_in_registers(object, key) {
        Ok(item) => {
            vm.charge_step()?;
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
            if vm.is_error(&raised, ErrorKind::IndexError)
                || vm.is_error(&raised, ErrorKind::StopIteration)
            {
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
    let key = vm.try_int(index)?;
    match vm.get_item_in_registers(object, key) {
        Ok(item) => {
            vm.charge_step()?;
            // The code in between can have moved or ended the iterator.
            let state = &mut vm.object_mut::<IteratorObject>(iterator)?.state;
            if let IteratorState::Sequence { index, .. } = state {
                *index = index.saturating_add(1);
            }
            Ok(Some(item))
        }
        Err(raised)
            if vm.is_error(&raised, ErrorKind::IndexError)
                || vm.is_error(&raised, ErrorKind::StopIteration) =>
        {
            end(vm, iterator)
        }
        Err(raised) => Err(raised),
    }
}

/// `iter(function, sentinel)`, which calls the function until it returns the sentinel.
fn call_again(vm: &mut Vm, iterator: Value, function: Value) -> Result<Option<Value>, Raised> {
    let item = match vm.call_values(function, None, &[], Keywords::None) {
        Ok(item) => item,
        Err(raised) if vm.is_error(&raised, ErrorKind::StopIteration) => return end(vm, iterator),
        Err(raised) => return Err(raised),
    };
    // The function can have ended this iterator itself.
    let &IteratorState::Callable { sentinel, .. } = state(vm, iterator)? else {
        return Ok(None);
    };
    if vm.equal(sentinel, item)? {
        return end(vm, iterator);
    }
    vm.charge_step()?;
    Ok(Some(item))
}

/// `enumerate(iterable, start=0)`
fn new_enumerate(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::ENUMERATE)?;
    let keywords = args
        .extra_keywords(vm)
        .map_or(Keywords::None, Keywords::Dict);
    let (mut iterable, mut start) = (args.rest(vm, 0), args.rest(vm, 1));
    let given = args.rest_len();
    let count = given.saturating_add(keywords.len(vm));
    if given == 0 && (count == 0 || count > 2) {
        let message = "enumerate() missing required argument 'iterable'";
        return Err(Raised::type_error(message));
    }
    if count > 2 {
        return Err(Raised::type_error(format!(
            "enumerate() takes at most 2 arguments ({count} given)"
        )));
    }
    let mut index = 0;
    while let Some((name, value, next)) = keywords.next(vm, index) {
        index = next;
        let name = vm.heap.str(name).map_or("", |name| name.as_str());
        match name {
            "iterable" if given == 0 => iterable = Some(value),
            // `CPython` looks for `iterable` first.
            "start" if count == 2 => start = Some(value),
            _ => {
                return Err(Raised::type_error(format!(
                    "'{name}' is an invalid keyword argument for enumerate()"
                )));
            }
        }
    }
    let count = match start {
        Some(start) => vm.index(start)?,
        None => Value::from_i32(0),
    };
    let iterator = vm.with_roots(&[count], |vm| {
        vm.iter_in_registers(iterable.unwrap_or(Value::NONE))
    })?;
    let state = IteratorState::Enumerate { iterator, count };
    vm.try_alloc_as(IteratorObject { state }, class)
}

fn count_next(vm: &mut Vm, iterator: Value, inner: Value) -> Result<Option<Value>, Raised> {
    let Some(item) = vm.forward_next(inner)? else {
        return Ok(None);
    };
    // No collection happens from here on, so the item is safe.
    let &IteratorState::Enumerate { count, .. } = state(vm, iterator)? else {
        return Ok(None);
    };
    let next = match count.as_small_int() {
        Some(number) => vm.try_int(number.saturating_add(1))?,
        None => vm.binary(Operator::Add, count, Value::from_i32(1))?,
    };
    if let IteratorState::Enumerate { count, .. } =
        &mut vm.object_mut::<IteratorObject>(iterator)?.state
    {
        *count = next;
    }
    vm.heap.alloc_tuple(&[count, item]).map(Some)
}

/// `zip(*iterables, strict=False)`
fn new_zip(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::ZIP)?;
    let is_strict = match args.get(vm, 1) {
        Some(is_strict) => vm.truth(is_strict)?,
        None => false,
    };
    let iterators = iterators_from(vm, args, 0)?;
    let state = IteratorState::Zip {
        iterators,
        is_strict,
    };
    vm.try_alloc_as(IteratorObject { state }, class)
}

/// `map(function, *iterables)`
fn new_map(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::MAP)?;
    refuse_keywords(vm, args, class, "map")?;
    let function = args.rest(vm, 0).filter(|_| args.rest_len() > 1);
    let function =
        function.ok_or_else(|| Raised::type_error("map() must have at least two arguments."))?;
    let iterators = iterators_from(vm, args, 1)?;
    let state = IteratorState::Map {
        function,
        iterators,
    };
    vm.try_alloc_as(IteratorObject { state }, class)
}

/// An iterator for each additional argument from `first` on.
fn iterators_from(vm: &mut Vm, args: Args, first: usize) -> Result<Box<[Value]>, Raised> {
    let count = args.rest_len().saturating_sub(first);
    let mut iterators = list::vec_for(vm, count)?;
    vm.with_registers(count, &[], |vm, base| {
        for index in first..args.rest_len() {
            vm.check_stop()?;
            vm.charge_step()?;
            let iterable = args.rest(vm, index).unwrap_or(Value::NONE);
            let iterator = vm.iter_in_registers(iterable)?;
            vm.interpreter
                .set_register(base.saturating_add(iterators.len()), iterator);
            iterators.push(iterator);
        }
        Ok(iterators.into_boxed_slice())
    })
}

/// The iterators inside of a `zip` or a `map`.
fn inner_iterators(vm: &Vm, iterator: Value) -> Result<&[Value], Raised> {
    Ok(match state(vm, iterator)? {
        IteratorState::Zip { iterators, .. } | IteratorState::Map { iterators, .. } => iterators,
        _ => &[],
    })
}

/// What a `zip` or a `map` makes of one item of each iterator.
type Finish = fn(&mut Vm, Value, &[Value]) -> Result<Value, Raised>;

/// Gets one item of each iterator inside of a `zip` or a `map`.
fn next_of_all(vm: &mut Vm, iterator: Value, finish: Finish) -> Result<Option<Value>, Raised> {
    let count = inner_iterators(vm, iterator)?.len();
    // Most programs need no more, and this saves getting memory for each step.
    let mut few = [Value::NONE; 4];
    let mut many = Vec::new();
    if count > few.len() {
        many.resize(count, Value::NONE);
    }
    let items = few.get_mut(..count).unwrap_or(&mut many);
    if count == 0 {
        return Ok(None);
    }
    for index in 0..count {
        let before = items.get(..index).unwrap_or_default();
        let Some(next) = next_inside(vm, iterator, index, before)? else {
            check_lengths(vm, iterator, index)?;
            return Ok(None);
        };
        if let Some(item) = items.get_mut(index) {
            *item = next;
        }
    }
    finish(vm, iterator, items).map(Some)
}

/// The next item of one of the iterators inside of a `zip` or a `map`. Collections during
/// this step keep the items in `before`.
fn next_inside(
    vm: &mut Vm,
    iterator: Value,
    index: usize,
    before: &[Value],
) -> Result<Option<Value>, Raised> {
    vm.check_stop()?;
    let Some(&inner) = inner_iterators(vm, iterator)?.get(index) else {
        return Ok(None);
    };
    let id = vm.type_of(inner);
    if is_iterator(id) && !can_nest(id) {
        // This runs no other code, so nothing can collect.
        return next(vm, inner);
    }
    let strict = matches!(
        state(vm, iterator)?,
        IteratorState::Zip {
            is_strict: true,
            ..
        }
    );
    let step = |vm: &mut Vm| {
        if strict {
            vm.next_in_registers(inner)
                .map(crate::value::MaybeValue::into_option)
        } else {
            vm.forward_next(inner)
        }
    };
    if before.is_empty() {
        step(vm)
    } else {
        vm.with_roots(before, step)
    }
}

/// With `strict=True`, all iterators inside of a `zip` must end at the same time. The one at
/// `ended` is the first that has.
#[cold]
fn check_lengths(vm: &mut Vm, iterator: Value, ended: usize) -> Result<(), Raised> {
    let &IteratorState::Zip {
        is_strict: true, ..
    } = state(vm, iterator)?
    else {
        return Ok(());
    };
    let wrong = |index: usize, word: &str| {
        let before = match index {
            1 => " 1".to_owned(),
            _ => format!("s 1-{index}"),
        };
        Raised::value_error(format!(
            "zip() argument {} is {word} than argument{before}",
            index.saturating_add(1)
        ))
    };
    if ended > 0 {
        return Err(wrong(ended, "shorter"));
    }
    for index in 1..inner_iterators(vm, iterator)?.len() {
        if next_inside(vm, iterator, index, &[])?.is_some() {
            return Err(wrong(index, "longer"));
        }
    }
    Ok(())
}

fn call_for_items(vm: &mut Vm, iterator: Value, items: &[Value]) -> Result<Value, Raised> {
    let &IteratorState::Map { function, .. } = state(vm, iterator)? else {
        return Ok(Value::NONE);
    };
    // This puts the items into registers, so the function can run with collections.
    vm.call_values(function, None, items, Keywords::None)
}

/// `filter(function, iterable)`
fn new_filter(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::FILTER)?;
    refuse_keywords(vm, args, class, "filter")?;
    let given = args.rest_len();
    let (Some(function), Some(iterable), 2) = (args.rest(vm, 0), args.rest(vm, 1), given) else {
        let message = format!("filter expected 2 arguments, got {given}");
        return Err(Raised::type_error(message));
    };
    let iterator = vm.iter_in_registers(iterable)?;
    let function = if function == vm.try_type_value(TypeId::BOOL)? {
        Value::NONE
    } else {
        function
    };
    let state = IteratorState::Filter { function, iterator };
    vm.try_alloc_as(IteratorObject { state }, class)
}

/// The next item that the function of a `filter` accepts. Without one, the item itself must
/// be true.
fn next_accepted(vm: &mut Vm, function: Value, inner: Value) -> Result<Option<Value>, Raised> {
    loop {
        vm.check_stop()?;
        vm.maybe_collect();
        let Some(item) = vm.forward_next(inner)? else {
            return Ok(None);
        };
        let is_accepted = vm
            .with_roots(&[item], |vm| {
                let answer = if function == Value::NONE {
                    item
                } else {
                    vm.call_values(function, None, &[item], Keywords::None)?
                };
                vm.truth_in_registers(answer)
            })?
            .as_bool();
        if is_accepted {
            return Ok(Some(item));
        }
    }
}
