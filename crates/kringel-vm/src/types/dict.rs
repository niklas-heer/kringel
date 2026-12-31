//! `dict` and its views.

use std::ops::ControlFlow;

use crate::error::{ErrorKind, Raised};
use crate::heap::{Dict, DictPart, DictView, HeapType, IteratorState, Set, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::table::{Search, Table};
use crate::types::iterators::{SIZE_CHANGED, to_u32, to_usize};
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{Comparison, Operator, Special, TypeSpec, iterators, methods, tuple};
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
        &methods::OR,
        &methods::ROR,
        &methods::IOR,
        &NativeSpec::new(
            "__init__",
            Parameters::positional(&["self", "iterable"])
                .optional(1)
                .extra_keywords(),
            init,
        ),
        &NativeSpec::new("keys", Parameters::SELF, |vm, args| {
            Ok(view(vm, args.receiver(vm), DictPart::Keys))
        }),
        &NativeSpec::new("values", Parameters::SELF, |vm, args| {
            Ok(view(vm, args.receiver(vm), DictPart::Values))
        }),
        &NativeSpec::new("items", Parameters::SELF, |vm, args| {
            Ok(view(vm, args.receiver(vm), DictPart::Items))
        }),
    ],
    // `__init__` reads the arguments.
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        |vm, args| {
            let class = args.class(vm, TypeId::DICT)?;
            let table = Table::new();
            Ok(vm.alloc_as(Dict { table }, class))
        },
    )),
    can_be_base: true,
    hashable: false,
    missing: "__class_getitem__ __reversed__ clear copy fromkeys get pop popitem setdefault \
              update",
    ..TypeSpec::built_in(TypeId::DICT)
};

pub static KEYS: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::REPR,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::AND,
        &methods::RAND,
        &methods::OR,
        &methods::ROR,
        &methods::SUB,
        &methods::RSUB,
        &methods::XOR,
        &methods::RXOR,
    ],
    hashable: false,
    missing: "__reversed__ isdisjoint mapping",
    ..TypeSpec::built_in(TypeId::DICT_KEYS)
};

pub static VALUES: TypeSpec = TypeSpec {
    methods: &[&methods::LEN, &methods::ITER, &methods::REPR],
    missing: "__reversed__ mapping",
    ..TypeSpec::built_in(TypeId::DICT_VALUES)
};

pub static ITEMS: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::REPR,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::AND,
        &methods::RAND,
        &methods::OR,
        &methods::ROR,
        &methods::SUB,
        &methods::RSUB,
        &methods::XOR,
        &methods::RXOR,
    ],
    hashable: false,
    missing: "__reversed__ isdisjoint mapping",
    ..TypeSpec::built_in(TypeId::DICT_ITEMS)
};

/// An object that is a hash table: a dictionary or a set.
pub trait Hashed: HeapType {
    /// What the table stores for each key.
    type Item: Copy;

    fn table(&self) -> &Table<Self::Item>;
    fn table_mut(&mut self) -> &mut Table<Self::Item>;
}

impl Hashed for Dict {
    type Item = Value;

    fn table(&self) -> &Table<Value> {
        &self.table
    }

    fn table_mut(&mut self) -> &mut Table<Value> {
        &mut self.table
    }
}

impl Hashed for Set {
    type Item = ();

    fn table(&self) -> &Table<()> {
        &self.table
    }

    fn table_mut(&mut self) -> &mut Table<()> {
        &mut self.table
    }
}

/// Returns the position of a key. `hash` is the hash of `key`.
///
/// The comparison of two keys can run Python code that changes the table. The search then
/// starts again, as in `CPython`.
pub fn find<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    hash: i64,
    key: Value,
) -> Result<Option<usize>, Raised> {
    let mut search = Search::new();
    loop {
        let table = vm.object::<T>(owner)?.table();
        let Some((index, candidate)) = table.candidate(hash, &mut search) else {
            return Ok(None);
        };
        if candidate == key {
            return Ok(Some(index));
        }
        if let (Some(candidate), Some(key)) = (vm.heap.str_exact(candidate), vm.heap.str_exact(key))
        {
            if candidate.as_str() == key.as_str() {
                return Ok(Some(index));
            }
            continue;
        }
        let version = table.version();
        let is_equal = vm.equal(candidate, key)?;
        if vm.object::<T>(owner)?.table().version() != version {
            vm.check_stop()?;
            search = Search::new();
        } else if is_equal {
            return Ok(Some(index));
        }
    }
}

/// Adds a key, or replaces what the table stores for an equal one and returns that. The old
/// key stays.
pub fn insert_entry<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    hash: i64,
    key: Value,
    item: T::Item,
) -> Result<Option<T::Item>, Raised> {
    if key == Value::UNSET {
        // Only a damaged file leads to this. The table uses this value for gaps.
        return Err(Raised::unset());
    }
    if let Some(index) = find::<T>(vm, owner, hash, key)? {
        let table = vm.object_mut::<T>(owner)?.table_mut();
        let old = table.entry(index).map(|(_, _, old)| old);
        table.set(index, item);
        return Ok(old);
    }
    let added = vm.change(owner, |owner: &mut T| {
        owner.table_mut().insert_new(hash, key, item)
    })?;
    added.map_err(|_| Raised::memory_error())?;
    Ok(None)
}

/// Returns the entry at `index`, or the next one after a gap.
///
/// Read each entry with this, because the code between two entries can change the table.
pub fn next_entry<T: Hashed>(
    vm: &Vm,
    owner: Value,
    index: usize,
) -> Result<Option<Entry<T::Item>>, Raised> {
    let table = vm.object::<T>(owner)?.table();
    let found = table.next_index(index).and_then(|index| {
        let (hash, key, item) = table.entry(index)?;
        let next = index.saturating_add(1);
        Some(Entry {
            hash,
            key,
            item,
            next,
        })
    });
    Ok(found)
}

/// One entry of a table.
pub struct Entry<V> {
    pub hash: i64,
    pub key: Value,
    pub item: V,
    /// Where the search for the entry after this one starts.
    pub next: usize,
}

/// Creates an empty dictionary.
pub fn new(vm: &Vm) -> Value {
    let table = Table::new();
    vm.heap.alloc(Dict { table })
}

/// `dict.get(key)`, but `None` means that the key is missing. No subclass can change this.
pub fn get(vm: &mut Vm, dict: Value, key: Value) -> Result<Option<Value>, Raised> {
    let hash = vm.hash(key)?;
    let index = find::<Dict>(vm, dict, hash, key)?;
    let table = &vm.object::<Dict>(dict)?.table;
    let entry = index.and_then(|index| table.entry(index));
    Ok(entry.map(|(_, _, value)| value))
}

/// `dict[key] = value`, which returns the old value. No subclass can change this.
///
/// It counts the new memory of the dictionary. Values in Rust variables are still there
/// after this, as for every function here without a note.
pub fn insert(vm: &mut Vm, dict: Value, key: Value, value: Value) -> Result<Option<Value>, Raised> {
    let hash = vm.hash(key)?;
    insert_entry::<Dict>(vm, dict, hash, key, value)
}

/// `del dict[key]`, which returns the old value, or `None` if the key is missing. No
/// subclass can change this.
pub fn remove(vm: &mut Vm, dict: Value, key: Value) -> Result<Option<Value>, Raised> {
    let hash = vm.hash(key)?;
    let Some(index) = find::<Dict>(vm, dict, hash, key)? else {
        return Ok(None);
    };
    let removed = vm.object_mut::<Dict>(dict)?.table.remove(index);
    Ok(removed.map(|(_, value)| value))
}

/// Adds all entries of a mapping, which is an object with `keys()` and `__getitem__`. An
/// object without `keys` raises `AttributeError`.
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this. Both arguments must be roots.
pub fn merge(vm: &mut Vm, dict: Value, mapping: Value) -> Result<(), Raised> {
    merge_entries::<false>(vm, dict, mapping).map(drop)
}

/// Like [`merge`], but stops at a key that the dictionary has already, and returns it.
/// This is for the keywords of a call.
pub fn merge_unique(vm: &mut Vm, dict: Value, mapping: Value) -> Result<Option<Value>, Raised> {
    merge_entries::<true>(vm, dict, mapping)
}

fn merge_entries<const UNIQUE: bool>(
    vm: &mut Vm,
    dict: Value,
    mapping: Value,
) -> Result<Option<Value>, Raised> {
    if is_plain(vm, mapping) {
        return merge_dict::<UNIQUE>(vm, dict, mapping);
    }
    let keys = keys_of(vm, mapping)?;
    let both = vm.heap.alloc_tuple(&[dict, mapping])?;
    let result = vm.fold(keys, both, |vm, both, key| {
        if let Some(&[dict, mapping]) = vm.tuple(both) {
            if UNIQUE && contains(vm, dict, key)? {
                return Ok(ControlFlow::Break(key));
            }
            let value = vm.get_item(mapping, key)?;
            set_item(vm, dict, key, value)?;
        }
        Ok(ControlFlow::Continue(both))
    })?;
    Ok((result != both).then_some(result))
}

/// A list with everything that `mapping.keys()` gives. A collection can happen inside, and
/// the mapping must be a root.
fn keys_of(vm: &mut Vm, mapping: Value) -> Result<Value, Raised> {
    let name = vm.intern("keys");
    let method = vm.get_attr(mapping, name)?;
    let keys = vm.call(method, &[])?;
    let iterator = vm.iter(keys).map_err(|raised| {
        if !raised.is(ErrorKind::TypeError) {
            return raised;
        }
        let (class, given) = (vm.type_name(mapping), vm.type_name(keys));
        Raised::type_error(format!(
            "{class}.keys() returned a non-iterable (type {given})"
        ))
    })?;
    vm.with_roots(&[iterator], |vm| vm.list_from(iterator))
}

/// Returns `false` if the key must be new and is not.
fn merge_entry<const UNIQUE: bool>(
    vm: &mut Vm,
    dict: Value,
    hash: i64,
    key: Value,
    value: Value,
) -> Result<bool, Raised> {
    if UNIQUE && find::<Dict>(vm, dict, hash, key)?.is_some() {
        return Ok(false);
    }
    insert_entry::<Dict>(vm, dict, hash, key, value)?;
    Ok(true)
}

/// Adds the entries for `{**mapping}`. Like [`merge`], but with the error of a display.
pub fn merge_display(vm: &mut Vm, dict: Value, mapping: Value) -> Result<(), Raised> {
    merge(vm, dict, mapping).map_err(|raised| {
        if !raised.is(ErrorKind::AttributeError) {
            return raised;
        }
        let name = vm.type_name(mapping);
        Raised::type_error(format!("'{name}' object is not a mapping"))
    })
}

/// Whether this is a dictionary whose entries can be read directly. A subclass with its
/// own `__iter__` is none, as in `CPython`.
fn is_plain(vm: &Vm, value: Value) -> bool {
    let id = vm.type_of(value);
    if id == TypeId::DICT {
        return true;
    }
    vm.heap.get::<Dict>(value).is_some()
        && vm.special_of(id, Special::Iter) == vm.special_of(TypeId::DICT, Special::Iter)
}

fn merge_dict<const UNIQUE: bool>(
    vm: &mut Vm,
    dict: Value,
    other: Value,
) -> Result<Option<Value>, Raised> {
    if dict == other && !UNIQUE {
        return Ok(None);
    }
    let mut size = len(vm, other)?;
    let mut index = 0;
    while let Some(entry) = next_entry::<Dict>(vm, other, index)? {
        index = entry.next;
        vm.check_stop()?;
        if !merge_entry::<UNIQUE>(vm, dict, entry.hash, entry.key, entry.item)? {
            return Ok(Some(entry.key));
        }
        // The comparison of two keys can change the other dictionary.
        let new_size = len(vm, other)?;
        if new_size > size {
            return Err(changed("dict mutated during update"));
        }
        size = new_size;
    }
    Ok(None)
}

/// Adds the entries of a mapping, or those of an iterable of pairs, for `dict(other)`.
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this. Both arguments must be roots.
pub fn update(vm: &mut Vm, dict: Value, other: Value) -> Result<(), Raised> {
    let keys = vm.intern("keys");
    if is_plain(vm, other) || vm.find_attr(other, keys)?.is_some() {
        return merge(vm, dict, other);
    }
    let iterator = vm.iter(other)?;
    vm.with_roots(&[iterator], |vm| {
        let mut number = 0_usize;
        while let Some(pair) = vm.next(iterator)? {
            vm.check_stop()?;
            add_pair(vm, dict, pair, number)?;
            vm.maybe_collect();
            number = number.saturating_add(1);
        }
        Ok(())
    })
}

/// Adds the key and the value of a pair, which can be any iterable.
fn add_pair(vm: &mut Vm, dict: Value, pair: Value, number: usize) -> Result<(), Raised> {
    let items = vm.without_collection(|vm| tuple::from_iterable(vm, pair, TypeId::TUPLE));
    let items = items.map_err(|raised| {
        if !raised.is(ErrorKind::TypeError) {
            return raised;
        }
        Raised::type_error(format!(
            "cannot convert dictionary update sequence element #{number} to a sequence"
        ))
    })?;
    match vm.tuple(items) {
        Some(&[key, value]) => set_item(vm, dict, key, value),
        other => {
            let length = other.map_or(0, <[Value]>::len);
            Err(Raised::value_error(format!(
                "dictionary update sequence element #{number} has length {length}; 2 is required"
            )))
        }
    }
}

/// `dict.__init__`
fn init(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let dict = args.receiver(vm);
    if let Some(other) = args.get(vm, 1) {
        update(vm, dict, other)?;
    }
    if let Some(keywords) = args.extra_keywords(vm) {
        merge(vm, dict, keywords)?;
    }
    Ok(Value::NONE)
}

fn view(vm: &Vm, dict: Value, part: DictPart) -> Value {
    vm.heap
        .alloc_with_type(DictView { dict, part }, part.view_type())
}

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
) -> Result<MaybeBool, Raised> {
    let is_dict = |value| vm.heap.get::<Dict>(value).is_some();
    if !is_dict(left) || !is_dict(right) || !matches!(op, Comparison::Eq | Comparison::Ne) {
        return Ok(MaybeBool::NONE);
    }
    is_equal(vm, left, right).map(|is_equal| MaybeBool::some(is_equal == (op == Comparison::Eq)))
}

fn is_equal(vm: &mut Vm, left: Value, right: Value) -> Result<bool, Raised> {
    if len(vm, left)? != len(vm, right)? {
        return Ok(false);
    }
    let mut index = 0;
    while let Some(entry) = next_entry::<Dict>(vm, left, index)? {
        index = entry.next;
        vm.check_stop()?;
        let Some(other) = find::<Dict>(vm, right, entry.hash, entry.key)? else {
            return Ok(false);
        };
        let other = vm.object::<Dict>(right)?.table.entry(other);
        let Some((_, _, other)) = other else {
            return Ok(false);
        };
        if !vm.equal(entry.item, other)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `|` for two dictionaries.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let is_dict = |value| vm.heap.get::<Dict>(value).is_some();
    if op != Operator::Or || !is_dict(left) || !is_dict(right) {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("combining dictionaries"))
}

/// Changes the dictionary itself, for `|=`.
pub fn in_place(
    _vm: &mut Vm,
    op: Operator,
    _dict: Value,
    _other: Value,
) -> Result<MaybeValue, Raised> {
    if op != Operator::Or {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("combining dictionaries"))
}

/// The operators of sets, for the views that are like sets.
pub fn binary_views(
    _vm: &mut Vm,
    op: Operator,
    _left: Value,
    _right: Value,
) -> Result<MaybeValue, Raised> {
    if !matches!(
        op,
        Operator::And | Operator::Or | Operator::Sub | Operator::Xor
    ) {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("calculating with a view of a 'dict'"))
}

pub fn compare_views(
    _vm: &mut Vm,
    _op: Comparison,
    _left: Value,
    _right: Value,
) -> Result<MaybeBool, Raised> {
    Err(Raised::not_supported("comparing a view of a 'dict'"))
}

pub fn iter(vm: &mut Vm, dict: Value) -> Result<Value, Raised> {
    iterator(vm, dict, DictPart::Keys)
}

fn iterator(vm: &Vm, dict: Value, part: DictPart) -> Result<Value, Raised> {
    let size = to_u32(len(vm, dict)?)?;
    Ok(vm.heap.alloc_iterator(IteratorState::Dict {
        dict,
        index: 0,
        size,
        remaining: size,
        part,
    }))
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, dict: Value) -> Result<(), Raised> {
    if !vm.enter_repr(dict) {
        return text.push(vm, "{...}");
    }
    let result = write_entries(vm, text, dict);
    vm.leave_repr(dict);
    result
}

fn write_entries(vm: &mut Vm, text: &mut TextBuilder, dict: Value) -> Result<(), Raised> {
    text.push(vm, "{")?;
    let mut index = 0;
    while let Some(entry) = next_entry::<Dict>(vm, dict, index)? {
        if index > 0 {
            text.push(vm, ", ")?;
        }
        index = entry.next;
        vm.check_stop()?;
        text.push_repr(vm, entry.key)?;
        text.push(vm, ": ")?;
        text.push_repr(vm, entry.item)?;
    }
    text.push(vm, "}")
}

pub fn contains(vm: &mut Vm, dict: Value, key: Value) -> Result<bool, Raised> {
    let hash = vm.hash(key)?;
    Ok(find::<Dict>(vm, dict, hash, key)?.is_some())
}

pub fn get_item(vm: &mut Vm, dict: Value, key: Value) -> Result<Value, Raised> {
    if let Some(value) = get(vm, dict, key)? {
        return Ok(value);
    }
    let is_exact = vm.type_of(dict) == TypeId::DICT;
    if !is_exact
        && let Some(name) = vm.find_symbol("__missing__")
        && vm.lookup_type(vm.type_of(dict), name)?.is_some()
    {
        return Err(Raised::not_supported("'__missing__'"));
    }
    Err(Raised::key_error(vm, key))
}

pub fn set_item(vm: &mut Vm, dict: Value, key: Value, item: Value) -> Result<(), Raised> {
    insert(vm, dict, key, item).map(drop)
}

pub fn delete_item(vm: &mut Vm, dict: Value, key: Value) -> Result<(), Raised> {
    if remove(vm, dict, key)?.is_none() {
        return Err(Raised::key_error(vm, key));
    }
    Ok(())
}

pub fn view_iter(vm: &mut Vm, view: Value) -> Result<Value, Raised> {
    let &DictView { dict, part } = vm.object(view)?;
    iterator(vm, dict, part)
}

/// `in` for the keys and the items. For the values, `protocol.rs` looks at each of them.
pub fn view_contains(vm: &mut Vm, view: Value, item: Value) -> Result<bool, Raised> {
    let &DictView { dict, part } = vm.object(view)?;
    if part == DictPart::Keys {
        return contains(vm, dict, item);
    }
    let Some(&[key, value]) = vm.tuple(item) else {
        return Ok(false);
    };
    let Some(found) = get(vm, dict, key)? else {
        return Ok(false);
    };
    vm.equal(found, value)
}

pub fn repr_view(vm: &mut Vm, view: Value) -> Result<Value, Raised> {
    repr_with(vm, view, write_view_repr)
}

pub fn write_view_repr(vm: &mut Vm, text: &mut TextBuilder, view: Value) -> Result<(), Raised> {
    if !vm.enter_repr(view) {
        return text.push(vm, "...");
    }
    let result = write_view_items(vm, text, view);
    vm.leave_repr(view);
    result
}

fn write_view_items(vm: &mut Vm, text: &mut TextBuilder, view: Value) -> Result<(), Raised> {
    // Like in `CPython`, the list keeps what the view has now.
    let items = vm.list_from(view)?;
    text.push(vm, vm.type_name(view))?;
    text.push(vm, "(")?;
    text.push_repr(vm, items)?;
    text.push(vm, ")")
}

/// The next item of an iterator over a dictionary or a view, or `None` at the end.
///
/// A new size is always an error. The iterator also counts the entries that it still
/// expects, so it notices some changes that keep the size. It never asks for the version of
/// the table, because `CPython` allows a loop to replace an entry.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::Dict {
        dict,
        index,
        size,
        remaining,
        part,
    } = iterators::state(vm, iterator)?
    else {
        return Err(Raised::not_supported("iterating over a 'dict' backwards"));
    };
    if len(vm, dict)? != to_usize(size) {
        let state = IteratorState::Dict {
            dict,
            index,
            size: SIZE_CHANGED,
            remaining,
            part,
        };
        iterators::set_state(vm, iterator, state)?;
        return Err(changed("dictionary changed size during iteration"));
    }
    let Some(entry) = next_entry::<Dict>(vm, dict, to_usize(index))? else {
        return iterators::end(vm, iterator);
    };
    let Some(remaining) = remaining.checked_sub(1) else {
        iterators::end(vm, iterator)?;
        return Err(changed("dictionary keys changed during iteration"));
    };
    let state = IteratorState::Dict {
        dict,
        index: to_u32(entry.next)?,
        size,
        remaining,
        part,
    };
    iterators::set_state(vm, iterator, state)?;
    Ok(Some(match part {
        DictPart::Keys => entry.key,
        DictPart::Values => entry.item,
        DictPart::Items => vm.heap.alloc_tuple(&[entry.key, entry.item])?,
    }))
}

#[cold]
fn changed(message: &str) -> Raised {
    Raised::new(ErrorKind::RuntimeError, message)
}
