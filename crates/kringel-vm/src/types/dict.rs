//! `dict` and its views.

use std::ops::ControlFlow;

use crate::error::{ErrorKind, Raised};
use crate::heap::{
    Dict, DictPart, DictView, Heap, HeapType, IteratorObject, IteratorState, List, Set, TypeId,
};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::protocol::avoid_minus_one;
use crate::table::{ProbeMatch, ProbeOutcome, Search, Table};
use crate::types::iterators::{SIZE_CHANGED, to_u32, to_usize};
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{
    Comparison, Operator, PropertySpec, Special, TypeSpec, iterators, list, methods, set, tuple,
};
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
            view(vm, args.receiver(vm), DictPart::Keys)
        }),
        &NativeSpec::new("values", Parameters::SELF, |vm, args| {
            view(vm, args.receiver(vm), DictPart::Values)
        }),
        &NativeSpec::new("items", Parameters::SELF, |vm, args| {
            view(vm, args.receiver(vm), DictPart::Items)
        }),
        &NativeSpec::new("__reversed__", Parameters::SELF, |vm, args| {
            reversed(vm, args.receiver(vm), DictPart::Keys)
        }),
        &NativeSpec::new("clear", Parameters::SELF, |vm, args| {
            let dict = args.receiver(vm);
            vm.change_table::<Dict, _>(dict, Table::clear_in)?;
            Ok(Value::NONE)
        }),
        &NativeSpec::new("copy", Parameters::SELF, |vm, args| {
            copy(vm, args.receiver(vm))
        }),
        &GET,
        &NativeSpec::new("pop", KEY_AND_DEFAULT, pop),
        &NativeSpec::new("popitem", Parameters::SELF, pop_item),
        &NativeSpec::new("setdefault", KEY_AND_DEFAULT, set_default),
        &NativeSpec::new(
            "update",
            Parameters::positional(&["self", "iterable"])
                .optional(1)
                .extra_keywords(),
            init,
        ),
    ],
    class_methods: &[
        super::annotations::CLASS_GET_ITEM,
        NativeSpec::new(
            "fromkeys",
            Parameters::positional(&["cls", "iterable", "value"]).optional(1),
            from_keys,
        ),
    ],
    // `__init__` reads the arguments.
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        |vm, args| {
            let class = args.class(vm, TypeId::DICT)?;
            let table = Table::new();
            vm.try_alloc_as(Dict { table }, class)
        },
    )),
    can_be_base: true,
    hashable: false,
    ..TypeSpec::built_in(TypeId::DICT)
};

/// The main loop knows this method and has a short way for it.
pub static GET: NativeSpec = NativeSpec::new("get", KEY_AND_DEFAULT, |vm, args| {
    let (dict, key) = (args.receiver(vm), args.required(vm, 1));
    let value = get(vm, dict, key)?;
    Ok(value.or_else(|| args.get(vm, 2)).unwrap_or(Value::NONE))
});

const KEY_AND_DEFAULT: Parameters = Parameters::positional(&["self", "key", "default"]).optional(1);

static VIEW_REVERSED: NativeSpec = NativeSpec::new("__reversed__", Parameters::SELF, |vm, args| {
    let &DictView { dict, part } = vm.object(args.receiver(vm))?;
    reversed(vm, dict, part)
});

static VIEW_IS_DISJOINT: NativeSpec = NativeSpec::new(
    "isdisjoint",
    Parameters::positional(&["self", "other"]),
    |vm, args| view_is_disjoint(vm, args.receiver(vm), args.required(vm, 1)).map(Value::bool),
);

/// `mapping` would be a `mappingproxy` of a dictionary. Ours shows only the attributes of an
/// object.
const VIEW_PROPERTIES: &[PropertySpec] = &[PropertySpec::new(
    "mapping",
    |_vm, _args| Err(Raised::not_supported("'mapping' of a view of a dictionary")),
    None,
)];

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
        &VIEW_REVERSED,
        &VIEW_IS_DISJOINT,
    ],
    properties: VIEW_PROPERTIES,
    hashable: false,
    ..TypeSpec::built_in(TypeId::DICT_KEYS)
};

pub static VALUES: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::REPR,
        &VIEW_REVERSED,
    ],
    properties: VIEW_PROPERTIES,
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
        &VIEW_REVERSED,
        &VIEW_IS_DISJOINT,
    ],
    properties: VIEW_PROPERTIES,
    hashable: false,
    ..TypeSpec::built_in(TypeId::DICT_ITEMS)
};

/// An object that is a hash table: a dictionary or a set.
pub trait Hashed: HeapType {
    /// What the table stores for each key.
    type Item: Copy;

    /// Whether adding a key ends as soon as an equal one is found, even if the comparison
    /// has changed the table. `CPython` does this for sets, and not for dictionaries.
    const ADD_TRUSTS_EQUAL: bool;

    /// The error of a loop over a table that has moved its entries.
    const MOVED: &'static str;

    fn table(&self) -> &Table<Self::Item>;
    fn table_mut(&mut self) -> &mut Table<Self::Item>;
}

impl Hashed for Dict {
    type Item = Value;

    const ADD_TRUSTS_EQUAL: bool = false;
    const MOVED: &'static str = "dictionary keys changed during iteration";

    fn table(&self) -> &Table<Value> {
        &self.table
    }

    fn table_mut(&mut self) -> &mut Table<Value> {
        &mut self.table
    }
}

impl Hashed for Set {
    type Item = ();

    const ADD_TRUSTS_EQUAL: bool = true;
    const MOVED: &'static str = "Set changed during iteration";

    fn table(&self) -> &Table<()> {
        &self.table
    }

    fn table_mut(&mut self) -> &mut Table<()> {
        &mut self.table
    }
}

/// What [`find_simple`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// The position of the key.
    Entry(usize),
    /// The key is not there. This is its hash.
    Missing(i64),
    /// Only [`find`] can tell.
    Unknown,
}

/// Longest tuple handled by [`find_simple`]. Longer tuples go through `tuple::hash` and
/// `vm.equal`, which check for stop requests.
const MAX_SIMPLE_TUPLE: usize = 32;

/// Whether `key` has one of the types that [`find_simple`] handles directly.
#[inline]
fn is_simple_kind(heap: &Heap, key: Value) -> bool {
    key.as_small_int().is_some()
        || (key.is_heap() && matches!(heap.type_of(key), TypeId::STR | TypeId::TUPLE))
}

/// A metered tuple must use the normal hash and comparison loops.
#[inline]
pub fn probe<V: Copy>(vm: &Vm, table: &Table<V>, key: Value) -> Found {
    if vm.step_limit.is_some() && vm.heap.tuple_exact(key).is_some() {
        return Found::Unknown;
    }
    find_simple(&vm.heap, table, key)
}

/// Searches for a small integer, exact string or simple tuple without running any Python code.
///
/// The search for an integer calls no other function, which makes it faster.
pub fn find_simple<V: Copy>(heap: &Heap, table: &Table<V>, key: Value) -> Found {
    if let Some(number) = key.as_small_int() {
        // A small integer is its own hash.
        let hash = avoid_minus_one(number);
        return match table.probe_by_hash(hash, |candidate| {
            if candidate == key {
                ProbeMatch::Equal
            } else if is_simple(heap, candidate) {
                ProbeMatch::Different
            } else {
                ProbeMatch::Unknown
            }
        }) {
            ProbeOutcome::Entry(index) => Found::Entry(index),
            ProbeOutcome::Missing => Found::Missing(hash),
            ProbeOutcome::Unknown => Found::Unknown,
        };
    }
    if !key.is_heap() {
        return Found::Unknown;
    }
    match heap.type_of(key) {
        TypeId::STR => find_text(heap, table, key),
        TypeId::TUPLE => find_tuple(heap, table, key),
        _ => Found::Unknown,
    }
}

#[inline(never)]
fn find_text<V: Copy>(heap: &Heap, table: &Table<V>, key: Value) -> Found {
    let Some(text) = heap.str_exact(key) else {
        return Found::Unknown;
    };
    let hash = text.hash();
    match table.probe_by_hash(hash, |candidate| {
        if candidate == key {
            ProbeMatch::Equal
        } else if let Some(other) = heap.str_exact(candidate) {
            if text.as_str() == other.as_str() {
                ProbeMatch::Equal
            } else {
                ProbeMatch::Different
            }
        } else if candidate.as_small_int().is_some() {
            ProbeMatch::Different
        } else {
            ProbeMatch::Unknown
        }
    }) {
        ProbeOutcome::Entry(index) => Found::Entry(index),
        ProbeOutcome::Missing => Found::Missing(hash),
        ProbeOutcome::Unknown => Found::Unknown,
    }
}

/// Computes the hash of a tuple whose elements are all small integers or exact strings,
/// matching `tuple::hash`.
fn simple_tuple_hash(heap: &Heap, items: &[Value]) -> Option<i64> {
    if items.len() > MAX_SIMPLE_TUPLE {
        return None;
    }
    let mut mixer = tuple::Mixer::new();
    for &item in items {
        let hash = if let Some(number) = item.as_small_int() {
            avoid_minus_one(number)
        } else {
            heap.str_exact(item)?.hash()
        };
        mixer.add(hash);
    }
    mixer.add_length(u64::try_from(items.len()).ok()?);
    Some(mixer.finish())
}

/// Compares two exact tuples without running Python code when every differing pair consists
/// of small integers or exact strings.
///
/// Elements are compared in index order before lengths so side effects on non-simple elements
/// before a length mismatch still fall back to full equality, matching `CPython`.
#[inline(never)]
fn tuples_equal_simple(heap: &Heap, left: &[Value], right: &[Value]) -> Option<bool> {
    if left.len().min(right.len()) > MAX_SIMPLE_TUPLE {
        return None;
    }
    for (&a, &b) in left.iter().zip(right.iter()) {
        if a == b {
            continue;
        }
        if a.as_small_int().is_some() {
            if b.as_small_int().is_some() || heap.str_exact(b).is_some() {
                return Some(false);
            }
            return None;
        }
        let a = heap.str_exact(a)?;
        if let Some(b) = heap.str_exact(b) {
            if a.as_str() != b.as_str() {
                return Some(false);
            }
        } else if b.as_small_int().is_some() {
            return Some(false);
        } else {
            return None;
        }
    }
    Some(left.len() == right.len())
}

#[inline(never)]
fn find_tuple<V: Copy>(heap: &Heap, table: &Table<V>, key: Value) -> Found {
    let Some(items) = heap.tuple_exact(key) else {
        return Found::Unknown;
    };
    let Some(hash) = simple_tuple_hash(heap, items) else {
        return Found::Unknown;
    };
    match table.probe_by_hash(hash, |candidate| {
        if candidate == key {
            ProbeMatch::Equal
        } else if let Some(other) = heap.tuple_exact(candidate) {
            if items == other {
                ProbeMatch::Equal
            } else {
                match tuples_equal_simple(heap, items, other) {
                    Some(true) => ProbeMatch::Equal,
                    Some(false) => ProbeMatch::Different,
                    None => ProbeMatch::Unknown,
                }
            }
        } else if is_simple(heap, candidate) {
            ProbeMatch::Different
        } else {
            ProbeMatch::Unknown
        }
    }) {
        ProbeOutcome::Entry(index) => Found::Entry(index),
        ProbeOutcome::Missing => Found::Missing(hash),
        ProbeOutcome::Unknown => Found::Unknown,
    }
}

/// Whether this is an exact string or a small integer. Others can equal one of these, such as
/// `1.0`, `True` or an object with an `__eq__` of its own.
fn is_simple(heap: &Heap, key: Value) -> bool {
    key.as_small_int().is_some() || heap.str_exact(key).is_some()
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
    search::<T>(vm, owner, hash, key, false)
}

/// Like [`find`], but it also computes the hash if it needs one.
#[inline(never)]
fn find_key(vm: &mut Vm, dict: Value, key: Value) -> Result<Option<usize>, Raised> {
    match probe(vm, &vm.object::<Dict>(dict)?.table, key) {
        Found::Entry(index) => Ok(Some(index)),
        Found::Missing(_) => Ok(None),
        Found::Unknown => {
            let hash = vm.hash(key)?;
            find::<Dict>(vm, dict, hash, key)
        }
    }
}

/// Like [`find`]. With `trusts_equal`, the position can be outdated: it only says that an
/// equal key was there.
fn search<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    hash: i64,
    key: Value,
    trusts_equal: bool,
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
        if candidate.as_small_int().is_some() && key.as_small_int().is_some() {
            // -1 and -2 have the same hash.
            continue;
        }
        if vm.step_limit.is_none()
            && let (Some(candidate), Some(key)) =
                (vm.heap.tuple_exact(candidate), vm.heap.tuple_exact(key))
            && let Some(is_equal) = tuples_equal_simple(&vm.heap, candidate, key)
        {
            if is_equal {
                return Ok(Some(index));
            }
            continue;
        }
        // Equality may insert more candidates or restart this search.
        vm.charge_step()?;
        let outer = vm.object_mut::<T>(owner)?.table_mut().begin_comparison();
        let result = vm.equal(candidate, key);
        let table = vm.object_mut::<T>(owner)?.table_mut();
        let rebuilt = table.end_comparison(outer);
        let is_equal = result?;
        if is_equal && trusts_equal {
            return Ok(Some(index));
        }
        let is_there = table
            .entry(index)
            .is_some_and(|(_, key, _)| key == candidate);
        if rebuilt || !is_there {
            vm.check_stop()?;
            search = Search::new();
        } else if is_equal {
            return Ok(Some(index));
        }
    }
}

/// Adds a key, or replaces what the table stores for an equal one and returns that. The old
/// key stays. For sets (`T::ADD_TRUSTS_EQUAL`), an existing item is kept and `Ok(None)` is
/// returned without mutating the table.
#[inline]
pub fn insert_fast<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    key: Value,
    item: T::Item,
) -> Result<Option<T::Item>, Raised> {
    if !is_simple_kind(&vm.heap, key) {
        return insert_slow::<T>(vm, owner, key, item);
    }
    insert_simple::<T>(vm, owner, key, item)
}

#[inline(never)]
fn insert_simple<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    key: Value,
    item: T::Item,
) -> Result<Option<T::Item>, Raised> {
    let table = vm.object::<T>(owner)?.table();
    match probe(vm, table, key) {
        Found::Entry(index) => {
            if T::ADD_TRUSTS_EQUAL {
                return Ok(None);
            }
            let table = vm.object_mut::<T>(owner)?.table_mut();
            Ok(table.replace_value(index, item))
        }
        Found::Missing(hash) => {
            insert_new::<T>(vm, owner, hash, key, item)?;
            Ok(None)
        }
        Found::Unknown => insert_slow::<T>(vm, owner, key, item),
    }
}

#[inline(never)]
pub fn insert_slow<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    key: Value,
    item: T::Item,
) -> Result<Option<T::Item>, Raised> {
    if key == Value::UNSET {
        return Err(Raised::unset());
    }
    let hash = vm.hash(key)?;
    insert_entry::<T>(vm, owner, hash, key, item)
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
    if let Some(index) = search::<T>(vm, owner, hash, key, T::ADD_TRUSTS_EQUAL)? {
        let table = vm.object_mut::<T>(owner)?.table_mut();
        return Ok(table.replace_value(index, item));
    }
    insert_new::<T>(vm, owner, hash, key, item)?;
    Ok(None)
}

/// Adds a key that [`find`] or [`find_simple`] has just not found.
#[inline]
pub fn insert_new<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    hash: i64,
    key: Value,
    item: T::Item,
) -> Result<(), Raised> {
    let table = vm.object_mut::<T>(owner)?.table_mut();
    if table.has_room() {
        // This is faster, because the memory stays the same.
        return table.insert_new(hash, key, item);
    }
    insert_new_grow::<T>(vm, owner, hash, key, item)
}

#[cold]
#[inline(never)]
fn insert_new_grow<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    hash: i64,
    key: Value,
    item: T::Item,
) -> Result<(), Raised> {
    vm.change_table::<T, _>(owner, |table, account| {
        table.insert_in(account, hash, key, item)
    })?
}

/// Removing the last entry can grow a running iterator's move history.
pub fn remove_index<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    index: usize,
) -> Result<Option<(Value, T::Item)>, Raised> {
    vm.change_table::<T, _>(owner, |table, account| table.remove_in(account, index))?
}

/// Removes an entry with a known hash and returns what the table stores for it.
pub fn remove_entry<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    hash: i64,
    key: Value,
) -> Result<Option<T::Item>, Raised> {
    let Some(index) = find::<T>(vm, owner, hash, key)? else {
        return Ok(None);
    };
    let removed = remove_index::<T>(vm, owner, index)?;
    Ok(removed.map(|(_, item)| item))
}

/// Returns the entry at `index`, or the next one after a gap.
///
/// If Python code can run between two entries, use a [`Walk`].
pub fn next_entry<T: Hashed>(
    vm: &Vm,
    owner: Value,
    index: usize,
) -> Result<Option<Entry<T::Item>>, Raised> {
    let table = vm.object::<T>(owner)?.table();
    let found = table.next_entry(index);
    Ok(found.map(|(index, hash, key, item)| Entry {
        hash,
        key,
        item,
        next: index.saturating_add(1),
    }))
}

/// One entry of a table.
pub struct Entry<V> {
    pub hash: i64,
    pub key: Value,
    pub item: V,
    /// Where the search for the entry after this one starts.
    pub next: usize,
}

/// Goes through a table by index while Python code can change it.
///
/// It sees every entry, also a new one, because that comes last. If the table has moved
/// entries that it has seen, it could miss others. Then it ends with an error.
pub struct Walk {
    owner: Value,
    index: usize,
    /// [`Table::watch`] at the last entry.
    moves: u32,
}

impl Walk {
    pub fn new<T: Hashed>(vm: &mut Vm, owner: Value) -> Result<Self, Raised> {
        let moves = vm.object_mut::<T>(owner)?.table_mut().watch();
        let index = 0;
        Ok(Self {
            owner,
            index,
            moves,
        })
    }

    #[inline]
    pub fn next<T: Hashed>(&mut self, vm: &mut Vm) -> Result<Option<Entry<T::Item>>, Raised> {
        let table = vm.object::<T>(self.owner)?.table();
        if table.moves() != self.moves {
            self.check_moves::<T>(vm)?;
            return self.next::<T>(vm);
        }
        let Some((index, hash, key, item)) = table.next_entry(self.index) else {
            return Ok(None);
        };
        let next = index.saturating_add(1);
        self.index = next;
        vm.check_stop()?;
        vm.charge_step()?;
        Ok(Some(Entry {
            hash,
            key,
            item,
            next,
        }))
    }

    #[cold]
    fn check_moves<T: Hashed>(&mut self, vm: &mut Vm) -> Result<(), Raised> {
        let table = vm.object_mut::<T>(self.owner)?.table_mut();
        if table.has_moved(self.index, self.moves) {
            return Err(changed(T::MOVED));
        }
        self.moves = table.watch();
        Ok(())
    }
}

/// What [`each_entry`] calls with each entry. It returns whether to go on.
type Visit<'a, V> = dyn FnMut(&mut Vm, &Entry<V>) -> Result<bool, Raised> + 'a;

/// Calls `visit` with each entry, until it returns `false`. `visit` can change the table, as
/// for a [`Walk`]. If it removes an entry and adds it again, it gets the entry a second time.
///
/// No collection can happen between two entries, so `visit` can use values that only Rust
/// variables hold.
pub fn each_entry<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    visit: &mut Visit<'_, T::Item>,
) -> Result<(), Raised> {
    let mut walk = Walk::new::<T>(vm, owner)?;
    while let Some(entry) = walk.next::<T>(vm)? {
        if !visit(vm, &entry)? {
            break;
        }
    }
    Ok(())
}

/// What [`each_entry_once`] calls with each entry.
type VisitOnce<'a, V> = dyn FnMut(&mut Vm, &Entry<V>) -> Result<(), Raised> + 'a;

/// Like [`each_entry`], but never gets an entry twice. If it could, it raises the error of
/// the type. This is for operations where a second time would undo the first one.
pub fn each_entry_once<T: Hashed>(
    vm: &mut Vm,
    owner: Value,
    visit: &mut VisitOnce<'_, T::Item>,
) -> Result<(), Raised> {
    let mut walk = Walk::new::<T>(vm, owner)?;
    let moves = walk.moves;
    let end = vm.object::<T>(owner)?.table().end();
    while let Some(entry) = walk.next::<T>(vm)? {
        // After a move, new entries look like old ones.
        if walk.moves != moves || entry.next > end {
            return Err(changed(T::MOVED));
        }
        visit(vm, &entry)?;
    }
    Ok(())
}

/// Calls `visit` with each item of an iterable, until it returns `false`.
///
/// **A collection can happen while it gets an item.** The iterable and every value that
/// `visit` uses must be roots, except for the item.
pub fn each_item(
    vm: &mut Vm,
    iterable: Value,
    visit: &mut dyn FnMut(&mut Vm, Value) -> Result<bool, Raised>,
) -> Result<(), Raised> {
    vm.can_collect(&[iterable]);
    let iterator = vm.iter_in_registers(iterable)?;
    vm.with_roots(&[iterator], |vm| each_next(vm, iterator, visit))
}

/// Like [`each_item`], but for an iterator, without a call of its `__iter__`. It must be a root.
pub fn each_next(
    vm: &mut Vm,
    iterator: Value,
    visit: &mut dyn FnMut(&mut Vm, Value) -> Result<bool, Raised>,
) -> Result<(), Raised> {
    vm.can_collect(&[iterator]);
    while let Some(item) = vm.next_in_registers(iterator)?.into_option() {
        vm.check_stop()?;
        if !vm.without_collection(|vm| visit(vm, item))? {
            break;
        }
        vm.maybe_collect();
    }
    Ok(())
}

/// Creates an empty dictionary.
pub fn try_new(vm: &Vm) -> Result<Value, Raised> {
    let table = Table::new();
    vm.heap.try_alloc(Dict { table })
}

#[cfg(test)]
pub use crate::tests::new_dict as new;

/// `dict.get(key)`, but `None` means that the key is missing. No subclass can change this.
pub fn get(vm: &mut Vm, dict: Value, key: Value) -> Result<Option<Value>, Raised> {
    if is_simple_kind(&vm.heap, key) {
        let table = &vm.object::<Dict>(dict)?.table;
        match probe(vm, table, key) {
            Found::Entry(index) => return Ok(table.entry(index).map(|(_, _, value)| value)),
            Found::Missing(_) => return Ok(None),
            Found::Unknown => {}
        }
    }
    get_unknown(vm, dict, key)
}

/// Slow path of [`get`] when [`find_simple`] returned [`Found::Unknown`].
#[inline(never)]
pub fn get_unknown(vm: &mut Vm, dict: Value, key: Value) -> Result<Option<Value>, Raised> {
    let hash = vm.hash(key)?;
    let index = find::<Dict>(vm, dict, hash, key)?;
    let table = &vm.object::<Dict>(dict)?.table;
    Ok(index
        .and_then(|index| table.entry(index))
        .map(|(_, _, value)| value))
}

/// `dict[key] = value`, which returns the old value. No subclass can change this.
///
/// It counts the new memory of the dictionary. Values in Rust variables are still there
/// after this, as for every function here without a note.
pub fn insert(vm: &mut Vm, dict: Value, key: Value, value: Value) -> Result<Option<Value>, Raised> {
    insert_fast::<Dict>(vm, dict, key, value)
}

/// `del dict[key]`, which returns the old value, or `None` if the key is missing. No
/// subclass can change this.
pub fn remove(vm: &mut Vm, dict: Value, key: Value) -> Result<Option<Value>, Raised> {
    let Some(index) = find_key(vm, dict, key)? else {
        return Ok(None);
    };
    let removed = remove_index::<Dict>(vm, dict, index)?;
    Ok(removed.map(|(_, value)| value))
}

/// `dict.copy()`. It reads a subclass with its own `__iter__` like any other mapping, unless
/// it is empty. The result is always a plain dictionary.
///
/// **A collection can happen inside.** The dictionary must be a root.
fn copy(vm: &mut Vm, dict: Value) -> Result<Value, Raised> {
    vm.can_collect(&[dict]);
    if len(vm, dict)? == 0 {
        return try_new(vm);
    }
    if is_plain(vm, dict) {
        vm.charge_items(len(vm, dict)?)?;
        let table = vm
            .object::<Dict>(dict)?
            .table
            .copy_for_heap(vm.interrupt())?;
        return vm.heap.try_alloc(Dict { table });
    }
    let copy = try_new(vm)?;
    vm.with_roots(&[copy], |vm| merge(vm, copy, dict))?;
    Ok(copy)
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
    vm.can_collect(&[dict, mapping]);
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

/// A list with everything that `mapping.keys()` gives. If this is a list already, it is no
/// copy, so its later changes matter. A collection can happen inside, and the mapping must be
/// a root.
fn keys_of(vm: &mut Vm, mapping: Value) -> Result<Value, Raised> {
    vm.can_collect(&[mapping]);
    let name = vm.intern("keys")?;
    let method = vm.get_attr_in_registers(mapping, name)?;
    let keys = vm.call_values(method, None, &[], Keywords::None)?;
    if vm.heap.get_exact::<List>(keys).is_some() {
        return Ok(keys);
    }
    let iterator = vm
        .with_roots(&[keys], |vm| vm.iter_in_registers(keys))
        .map_err(|raised| {
            if !vm.is_error(&raised, ErrorKind::TypeError) {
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
        if !vm.is_error(&raised, ErrorKind::AttributeError) {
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
    let table = &vm.object::<Dict>(other)?.table;
    if table.len() > 0 && len(vm, dict)? == 0 {
        // All keys are different already, so none of them must be compared.
        vm.charge_items(table.len())?;
        let copy = vm
            .object::<Dict>(other)?
            .table
            .copy_for_heap(vm.interrupt())?;
        vm.change_table::<Dict, _>(dict, |table, account| table.replace_in(account, copy))??;
        return Ok(None);
    }
    let mut walk = Walk::new::<Dict>(vm, other)?;
    let mut before = progress(&vm.object::<Dict>(other)?.table);
    while let Some(entry) = walk.next::<Dict>(vm)? {
        if !merge_entry::<UNIQUE>(vm, dict, entry.hash, entry.key, entry.item)? {
            return Ok(Some(entry.key));
        }
        // The comparison of two keys can change the other dictionary. Like `CPython`, this
        // accepts removed entries, but nothing else. Each removal counts as one version.
        let now = progress(&vm.object::<Dict>(other)?.table);
        let versions = usize::try_from(now.1.wrapping_sub(before.1)).ok();
        if versions != before.0.checked_sub(now.0) {
            return Err(changed("dict mutated during update"));
        }
        before = now;
    }
    Ok(None)
}

/// What changes together with the keys of a table.
const fn progress(table: &Table<Value>) -> (usize, u32) {
    (table.len(), table.version())
}

/// Adds the entries of a mapping, or those of an iterable of pairs, for `dict(other)`.
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this. Both arguments must be roots.
pub fn update(vm: &mut Vm, dict: Value, other: Value) -> Result<(), Raised> {
    vm.can_collect(&[dict, other]);
    let keys = vm.intern("keys")?;
    if is_plain(vm, other) || vm.find_attr(other, keys)?.is_some() {
        return merge(vm, dict, other);
    }
    let iterator = vm.iter_in_registers(other)?;
    vm.with_roots(&[iterator], |vm| {
        let mut number = 0_usize;
        while let Some(pair) = vm.next_in_registers(iterator)?.into_option() {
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
    let items = vm.with_roots(&[pair], |vm| {
        if list::exact_items(vm, pair).is_some() {
            return tuple::from_iterable(vm, pair, TypeId::TUPLE);
        }
        // Like in `CPython`, nothing asks the pair for its length.
        let iterator = vm.iter_in_registers(pair)?;
        vm.with_roots(&[iterator], |vm| {
            tuple::from_iterable(vm, iterator, TypeId::TUPLE)
        })
    });
    let items = items.map_err(|raised| {
        if !vm.is_error(&raised, ErrorKind::TypeError) {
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

/// `dict.__init__` and `dict.update`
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

/// `dict.fromkeys`
fn from_keys(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (class, iterable) = (args.receiver(vm), args.required(vm, 1));
    let value = args.get(vm, 2).unwrap_or(Value::NONE);
    let dict = vm.call(class, &[])?;
    let is_exact = vm.type_of(dict) == TypeId::DICT;
    if is_exact && len(vm, dict)? == 0 {
        // The table of the keys has their hashes.
        match vm.type_of(iterable) {
            TypeId::DICT => {
                each_entry::<Dict>(vm, iterable, &mut |vm, entry| {
                    insert_entry::<Dict>(vm, dict, entry.hash, entry.key, value)?;
                    Ok(true)
                })?;
                return Ok(dict);
            }
            TypeId::SET | TypeId::FROZEN_SET => {
                each_entry::<Set>(vm, iterable, &mut |vm, entry| {
                    insert_entry::<Dict>(vm, dict, entry.hash, entry.key, value)?;
                    Ok(true)
                })?;
                return Ok(dict);
            }
            _ => {}
        }
    }
    vm.with_roots(&[dict], |vm| {
        each_item(vm, iterable, &mut |vm, key| {
            if is_exact {
                set_item(vm, dict, key, value)?;
            } else {
                vm.set_item(dict, key, value)?;
            }
            Ok(true)
        })
    })?;
    Ok(dict)
}

/// `dict.pop`
fn pop(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (dict, key) = (args.receiver(vm), args.required(vm, 1));
    // Like `CPython`, an empty dictionary does not ask for the hash.
    if len(vm, dict)? > 0
        && let Some(value) = remove(vm, dict, key)?
    {
        return Ok(value);
    }
    args.get(vm, 2).ok_or_else(|| Raised::key_error(vm, key))
}

/// `dict.popitem`
fn pop_item(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let dict = args.receiver(vm);
    let Some(last) = vm.change_table::<Dict, _>(dict, Table::pop_in)?? else {
        let key = vm.heap.alloc_str("popitem(): dictionary is empty")?;
        return Err(Raised::key_error(vm, key));
    };
    vm.heap.alloc_tuple(&<[Value; 2]>::from(last))
}

/// `dict.setdefault`
fn set_default(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (dict, key) = (args.receiver(vm), args.required(vm, 1));
    if is_simple_kind(&vm.heap, key) {
        let table = &vm.object::<Dict>(dict)?.table;
        match probe(vm, table, key) {
            Found::Entry(index) => {
                if let Some((_, _, value)) = table.entry(index) {
                    return Ok(value);
                }
            }
            Found::Missing(hash) => {
                let value = args.get(vm, 2).unwrap_or(Value::NONE);
                insert_new::<Dict>(vm, dict, hash, key, value)?;
                return Ok(value);
            }
            Found::Unknown => {}
        }
    }
    let hash = vm.hash(key)?;
    let index = find::<Dict>(vm, dict, hash, key)?;
    let table = &vm.object::<Dict>(dict)?.table;
    if let Some((_, _, value)) = index.and_then(|index| table.entry(index)) {
        return Ok(value);
    }
    let value = args.get(vm, 2).unwrap_or(Value::NONE);
    insert_new::<Dict>(vm, dict, hash, key, value)?;
    Ok(value)
}

fn view(vm: &Vm, dict: Value, part: DictPart) -> Result<Value, Raised> {
    vm.heap
        .try_alloc_with_type(DictView { dict, part }, part.view_type())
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
    let mut walk = Walk::new::<Dict>(vm, left)?;
    while let Some(entry) = walk.next::<Dict>(vm)? {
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
///
/// **A collection can happen inside.** Both operands must be roots.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    vm.can_collect(&[left, right]);
    let is_dict = |value| vm.heap.get::<Dict>(value).is_some();
    if op != Operator::Or || !is_dict(left) || !is_dict(right) {
        return Ok(MaybeValue::NONE);
    }
    let result = copy(vm, left)?;
    vm.with_roots(&[result], |vm| update(vm, result, right))?;
    Ok(MaybeValue::some(result))
}

/// Changes the dictionary itself, for `|=`. Unlike `|`, this also accepts pairs.
///
/// **A collection can happen inside.** Both operands must be roots.
pub fn in_place(
    vm: &mut Vm,
    op: Operator,
    dict: Value,
    other: Value,
) -> Result<MaybeValue, Raised> {
    vm.can_collect(&[dict, other]);
    if op != Operator::Or {
        return Ok(MaybeValue::NONE);
    }
    update(vm, dict, other)?;
    Ok(MaybeValue::some(dict))
}

/// Whether this is a view that is like a set.
fn is_set_view(vm: &Vm, value: Value) -> bool {
    matches!(vm.type_of(value), TypeId::DICT_KEYS | TypeId::DICT_ITEMS)
}

/// The operators of sets, for the views that are like sets. The other operand can be any
/// iterable, and the result is always a `set`.
///
/// **A collection can happen inside.** Both operands must be roots.
pub fn binary_views(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<MaybeValue, Raised> {
    vm.can_collect(&[left, right]);
    let change = match op {
        Operator::And => return intersect_views(vm, left, right).map(MaybeValue::some),
        Operator::Or => set::update,
        Operator::Sub => set::remove_all,
        Operator::Xor => {
            let are_items = |value| vm.type_of(value) == TypeId::DICT_ITEMS;
            if are_items(left) && are_items(right) {
                return different_items(vm, left, right).map(MaybeValue::some);
            }
            set::toggle_all
        }
        _ => return Ok(MaybeValue::NONE),
    };
    // The keys of an exact dictionary have their hashes already, so take them from there.
    let left = match vm.heap.get(left) {
        Some(&DictView {
            dict,
            part: DictPart::Keys,
        }) if vm.type_of(dict) == TypeId::DICT => dict,
        _ => left,
    };
    let result = set::try_new(vm)?;
    vm.with_roots(&[result], |vm| {
        set::update(vm, result, left)?;
        change(vm, result, right)
    })?;
    Ok(MaybeValue::some(result))
}

/// `left & right`. One of them is a view. The steps are those of `CPython`, because they
/// decide which one of two equal items is in the result.
fn intersect_views(vm: &mut Vm, left: Value, right: Value) -> Result<Value, Raised> {
    let (mut view, mut other) = if is_set_view(vm, left) {
        (left, right)
    } else {
        (right, left)
    };
    let size = view_len(vm, view)?;
    if vm.type_of(other) == TypeId::SET && size <= set::len(vm, other)? {
        return set::intersection(vm, other, view);
    }
    if is_set_view(vm, other) && view_len(vm, other)? > size {
        (view, other) = (other, view);
    }
    let result = set::try_new(vm)?;
    vm.with_roots(&[result], |vm| {
        each_item(vm, other, &mut |vm, item| {
            if view_contains(vm, view, item)? {
                set::add(vm, result, item)?;
            }
            Ok(true)
        })
    })?;
    Ok(result)
}

/// `left ^ right` for two views of items. A pair that both have needs no hash, so its value
/// can be a list.
///
/// **A collection can happen inside.** Both operands must be roots.
fn different_items(vm: &mut Vm, left: Value, right: Value) -> Result<Value, Raised> {
    vm.can_collect(&[left, right]);
    let (left, right) = (
        vm.object::<DictView>(left)?.dict,
        vm.object::<DictView>(right)?.dict,
    );
    let rest = copy(vm, left)?;
    let result = set::try_new(vm)?;
    let add_pair = |vm: &mut Vm, entry: &Entry<Value>| {
        let pair = vm.heap.alloc_tuple(&[entry.key, entry.item])?;
        set::add(vm, result, pair)
    };
    each_entry_once::<Dict>(vm, right, &mut |vm, entry| {
        if let Some(index) = find::<Dict>(vm, rest, entry.hash, entry.key)?
            && let Some((_, _, value)) = vm.object::<Dict>(rest)?.table.entry(index)
            && vm.equal(value, entry.item)?
        {
            // No program knows `rest`, so the index is still right.
            remove_index::<Dict>(vm, rest, index)?;
            return Ok(());
        }
        add_pair(vm, entry)
    })?;
    each_entry_once::<Dict>(vm, rest, &mut |vm, entry| add_pair(vm, entry))?;
    Ok(result)
}

/// `view.isdisjoint(other)`
fn view_is_disjoint(vm: &mut Vm, view: Value, other: Value) -> Result<bool, Raised> {
    let size = view_len(vm, view)?;
    if view == other {
        return Ok(size == 0);
    }
    let is_set = vm.heap.get::<Set>(other).is_some();
    let is_larger = (is_set || is_set_view(vm, other)) && vm.len(other)? > size;
    let (small, large) = if is_larger {
        (view, other)
    } else {
        (other, view)
    };
    let mut is_disjoint = true;
    each_item(vm, small, &mut |vm, item| {
        is_disjoint = !vm.contains(large, item)?;
        Ok(is_disjoint)
    })?;
    Ok(is_disjoint)
}

/// Compares a view with a set or with another view, like two sets.
///
/// **A collection can happen inside.** Both operands must be roots.
pub fn compare_views(
    vm: &mut Vm,
    op: Comparison,
    view: Value,
    other: Value,
) -> Result<MaybeBool, Raised> {
    vm.can_collect(&[view, other]);
    if vm.heap.get::<Set>(other).is_none() && !is_set_view(vm, other) {
        return Ok(MaybeBool::NONE);
    }
    let (size, other_size) = (view_len(vm, view)?, vm.len(other)?);
    let answer = match op {
        Comparison::Eq => size == other_size && has_all(vm, other, view)?,
        Comparison::Ne => !(size == other_size && has_all(vm, other, view)?),
        Comparison::Lt => size < other_size && has_all(vm, other, view)?,
        Comparison::Le => size <= other_size && has_all(vm, other, view)?,
        Comparison::Gt => size > other_size && has_all(vm, view, other)?,
        Comparison::Ge => size >= other_size && has_all(vm, view, other)?,
    };
    Ok(MaybeBool::some(answer))
}

/// Whether every item is in the container.
fn has_all(vm: &mut Vm, container: Value, items: Value) -> Result<bool, Raised> {
    let mut has_all = true;
    each_item(vm, items, &mut |vm, item| {
        has_all = vm.contains(container, item)?;
        Ok(has_all)
    })?;
    Ok(has_all)
}

pub fn iter(vm: &mut Vm, dict: Value) -> Result<Value, Raised> {
    iterator(vm, dict, DictPart::Keys)
}

fn iterator(vm: &mut Vm, dict: Value, part: DictPart) -> Result<Value, Raised> {
    let table = &mut vm.object_mut::<Dict>(dict)?.table;
    let size = to_u32(table.len())?;
    let moves = table.watch();
    vm.heap.try_alloc_iterator(IteratorState::Dict {
        dict,
        index: 0,
        size,
        remaining: size,
        moves,
        part,
    })
}

/// `reversed()` of a dictionary or a view.
fn reversed(vm: &mut Vm, dict: Value, part: DictPart) -> Result<Value, Raised> {
    let table = &mut vm.object_mut::<Dict>(dict)?.table;
    let size = to_u32(table.len())?;
    let moves = table.watch();
    // Gaps after the last entry do not matter. Without them, more changes are allowed.
    let index = table.last_index().map_or(0, |last| last.saturating_add(1));
    let index = to_u32(index)?;
    vm.heap.try_alloc_iterator(IteratorState::DictReversed {
        dict,
        index,
        size,
        remaining: size,
        moves,
        part,
    })
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, dict: Value) -> Result<(), Raised> {
    if !vm.enter_repr(dict)? {
        return text.push(vm, "{...}");
    }
    let result = write_entries(vm, text, dict);
    vm.leave_repr(dict);
    result
}

fn write_entries(vm: &mut Vm, text: &mut TextBuilder, dict: Value) -> Result<(), Raised> {
    text.push(vm, "{")?;
    let mut walk = Walk::new::<Dict>(vm, dict)?;
    let mut is_first = true;
    while let Some(entry) = walk.next::<Dict>(vm)? {
        if !is_first {
            text.push(vm, ", ")?;
        }
        is_first = false;
        text.push_repr(vm, entry.key)?;
        text.push(vm, ": ")?;
        text.push_repr(vm, entry.item)?;
    }
    text.push(vm, "}")
}

pub fn contains(vm: &mut Vm, dict: Value, key: Value) -> Result<bool, Raised> {
    Ok(find_key(vm, dict, key)?.is_some())
}

/// **A collection can happen inside**, in `__missing__`. This function keeps both values
/// alive as long as it needs them.
pub fn get_item(vm: &mut Vm, dict: Value, key: Value) -> Result<Value, Raised> {
    vm.can_collect_but_keeps(&[dict, key]);
    if let Some(value) = get(vm, dict, key)? {
        return Ok(value);
    }
    let is_exact = vm.type_of(dict) == TypeId::DICT;
    if !is_exact
        && let Some(value) = vm
            .call_special_in_registers(dict, Special::Missing, &[key])?
            .into_option()
    {
        return Ok(value);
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

/// **A collection can happen inside.** The view must be a root.
pub fn repr_view(vm: &mut Vm, view: Value) -> Result<Value, Raised> {
    vm.can_collect(&[view]);
    repr_with(vm, view, write_view_repr)
}

pub fn write_view_repr(vm: &mut Vm, text: &mut TextBuilder, view: Value) -> Result<(), Raised> {
    if !vm.enter_repr(view)? {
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
/// A new size is always an error. A loop may replace an entry, but then the table can move
/// its entries when it drops the gaps. The index is wrong after that, so it is an error too.
/// The third error is that of `CPython` for more entries than at the start.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::Dict {
        dict,
        index,
        size,
        remaining,
        moves,
        part,
    } = iterators::state(vm, iterator)?
    else {
        return step_back(vm, iterator);
    };
    let table = &vm.object::<Dict>(dict)?.table;
    if table.len() != to_usize(size) {
        return Err(size_changed(vm, iterator));
    }
    if table.moves() != moves {
        check_moves::<Dict>(vm, iterator, dict, index, moves)?;
        return step(vm, iterator);
    }
    let Some((found, _, key, value)) = table.next_entry(to_usize(index)) else {
        return iterators::end(vm, iterator);
    };
    let Some(still_expected) = remaining.checked_sub(1) else {
        iterators::end(vm, iterator)?;
        return Err(changed(Dict::MOVED));
    };
    let next = to_u32(found)?.saturating_add(1);
    vm.charge_step()?;
    // Writing only what changes is faster than a new state.
    if let IteratorState::Dict {
        index, remaining, ..
    } = &mut vm.object_mut::<IteratorObject>(iterator)?.state
    {
        *index = next;
        *remaining = still_expected;
    }
    part_of(vm, part, key, value).map(Some)
}

/// Decides what an iterator does after its table has moved entries. If those before `index`
/// are still in their places, it can go on and remembers the new number of moves. Otherwise it
/// ends with an error.
#[cold]
pub fn check_moves<T: Hashed>(
    vm: &mut Vm,
    iterator: Value,
    owner: Value,
    index: u32,
    since: u32,
) -> Result<(), Raised> {
    let table = vm.object_mut::<T>(owner)?.table_mut();
    let now = table.watch();
    if table.has_moved(to_usize(index), since) {
        iterators::end(vm, iterator)?;
        return Err(changed(T::MOVED));
    }
    if let IteratorState::Dict { moves, .. }
    | IteratorState::DictReversed { moves, .. }
    | IteratorState::Set { moves, .. } = &mut vm.object_mut::<IteratorObject>(iterator)?.state
    {
        *moves = now;
    }
    Ok(())
}

/// The error of an iterator whose dictionary has another size now. All later steps fail too.
#[cold]
fn size_changed(vm: &mut Vm, iterator: Value) -> Raised {
    if let Some(IteratorObject {
        state: IteratorState::Dict { size, .. } | IteratorState::DictReversed { size, .. },
    }) = vm.heap.get_mut(iterator)
    {
        *size = SIZE_CHANGED;
    }
    changed("dictionary changed size during iteration")
}

/// Like [`step`], for `reversed`. This one does not count, because new keys come after its
/// start and it never gets to them.
fn step_back(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::DictReversed {
        dict,
        index,
        size,
        remaining,
        moves,
        part,
    } = iterators::state(vm, iterator)?
    else {
        return Ok(None);
    };
    let table = &vm.object::<Dict>(dict)?.table;
    if table.len() != to_usize(size) {
        return Err(size_changed(vm, iterator));
    }
    if table.moves() != moves {
        check_moves::<Dict>(vm, iterator, dict, index, moves)?;
        return step_back(vm, iterator);
    }
    let previous = table.previous_index(to_usize(index));
    let Some((index, (_, key, item))) =
        previous.and_then(|index| Some((index, table.entry(index)?)))
    else {
        return iterators::end(vm, iterator);
    };
    let state = IteratorState::DictReversed {
        dict,
        index: to_u32(index)?,
        size,
        remaining: remaining.saturating_sub(1),
        moves,
        part,
    };
    iterators::advance(vm, iterator, state)?;
    part_of(vm, part, key, item).map(Some)
}

/// What an iterator over this part returns for an entry.
fn part_of(vm: &Vm, part: DictPart, key: Value, value: Value) -> Result<Value, Raised> {
    match part {
        DictPart::Keys => Ok(key),
        DictPart::Values => Ok(value),
        DictPart::Items => vm.heap.alloc_tuple(&[key, value]),
    }
}

#[cold]
fn changed(message: &str) -> Raised {
    Raised::new(ErrorKind::RuntimeError, message)
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::vm::Options;

    fn test_vm() -> Vm {
        Vm::new(Options {
            output: Box::new(io::sink()),
            recursion_limit: 100,
            collect_always: false,
        })
    }

    #[test]
    fn simple_tuple_hash_matches_tuple_hash() {
        let mut vm = test_vm();
        let a = vm.heap.alloc_str("alpha").unwrap();
        let b = vm.heap.alloc_str("").unwrap();
        let c = vm.heap.alloc_str("héllo").unwrap();
        let min_small = Value::small_int(-(1_i64 << 47)).unwrap();
        let max_small = Value::small_int((1_i64 << 47) - 1).unwrap();
        let long_ok: Vec<Value> = (0..32_i32).map(Value::from_i32).collect();
        let samples: Vec<Vec<Value>> = vec![
            vec![],
            vec![Value::from_i32(0)],
            vec![Value::from_i32(-1)],
            vec![Value::from_i32(-2)],
            vec![Value::from_i32(1), Value::from_i32(2)],
            vec![Value::from_i32(-1), a, Value::from_i32(2), b, c],
            vec![min_small, max_small],
            long_ok,
        ];
        let table = Table::<Value>::new();
        for items in samples {
            let key = vm.heap.alloc_tuple(&items).unwrap();
            let expected = vm.hash(key).unwrap();
            assert_eq!(find_simple(&vm.heap, &table, key), Found::Missing(expected));
        }
    }

    #[test]
    fn find_simple_handles_simple_tuples_and_bails_out_on_non_simple() {
        let mut vm = test_vm();
        let s1 = vm.heap.alloc_str("same").unwrap();
        let s2 = vm.heap.alloc_str("same").unwrap();
        let other_s = vm.heap.alloc_str("diff").unwrap();
        let t_stored = vm.heap.alloc_tuple(&[Value::from_i32(1), s1]).unwrap();
        let t_equal = vm.heap.alloc_tuple(&[Value::from_i32(1), s2]).unwrap();
        let t_diff = vm.heap.alloc_tuple(&[Value::from_i32(1), other_s]).unwrap();
        let t_hash = vm.hash(t_stored).unwrap();

        for extra in [0_i32, 20_i32] {
            let dict = new(&vm);
            for i in 0..extra {
                set_item(&mut vm, dict, Value::from_i32(i), Value::from_i32(i)).unwrap();
            }
            set_item(&mut vm, dict, t_stored, Value::from_i32(99)).unwrap();
            let index = usize::try_from(extra).unwrap();
            let table = &vm.object::<Dict>(dict).unwrap().table;
            assert_eq!(find_simple(&vm.heap, table, t_stored), Found::Entry(index));
            assert_eq!(find_simple(&vm.heap, table, t_equal), Found::Entry(index));
            assert_eq!(
                find_simple(&vm.heap, table, t_diff),
                Found::Missing(vm.hash(t_diff).unwrap())
            );
        }

        // Non-simple keys must leave the fast path.
        let table = Table::<Value>::new();
        let too_long: Vec<Value> = (0..33_i32).map(Value::from_i32).collect();
        let nested = vm.heap.alloc_tuple(&[t_stored]).unwrap();
        for key in [
            vm.heap.alloc_tuple(&[Value::TRUE, s1]).unwrap(),
            vm.heap.alloc_tuple(&[Value::float(1.0), s1]).unwrap(),
            vm.heap.alloc_tuple(&[Value::NONE]).unwrap(),
            vm.heap.alloc_tuple(&too_long).unwrap(),
            nested,
        ] {
            assert_eq!(find_simple(&vm.heap, &table, key), Found::Unknown);
        }

        // Present non-simple tuple colliding on hash must bail out, including before a length
        // mismatch (CPython compares elements before checking tuple lengths).
        for present in [
            vm.heap.alloc_tuple(&[Value::TRUE, s1]).unwrap(),
            vm.heap.alloc_tuple(&[Value::float(1.0), s1]).unwrap(),
            vm.heap.alloc_tuple(&[Value::TRUE]).unwrap(),
        ] {
            let mut table = Table::<Value>::new();
            table
                .insert_new(t_hash, present, Value::from_i32(7))
                .unwrap();
            assert_eq!(find_simple(&vm.heap, &table, t_stored), Found::Unknown);
        }

        // Present simple candidate with the same hash (int, str, or shorter simple tuple) is
        // skipped without bailing out.
        let mut table = Table::<Value>::new();
        let shorter = vm.heap.alloc_tuple(&[Value::from_i32(1)]).unwrap();
        table
            .insert_new(t_hash, Value::from_i32(42), Value::from_i32(1))
            .unwrap();
        table
            .insert_new(t_hash, other_s, Value::from_i32(2))
            .unwrap();
        table
            .insert_new(t_hash, shorter, Value::from_i32(3))
            .unwrap();
        assert_eq!(
            find_simple(&vm.heap, &table, t_stored),
            Found::Missing(t_hash)
        );
        table
            .insert_new(t_hash, t_stored, Value::from_i32(4))
            .unwrap();
        assert_eq!(find_simple(&vm.heap, &table, t_equal), Found::Entry(3));
    }

    #[test]
    fn insert_and_set_add_handle_unset_and_return_old_value() {
        let mut vm = test_vm();
        let dict = new(&vm);
        assert!(insert(&mut vm, dict, Value::UNSET, Value::from_i32(1)).is_err());
        assert_eq!(
            insert(&mut vm, dict, Value::from_i32(1), Value::from_i32(10)).unwrap(),
            None
        );
        assert_eq!(
            insert(&mut vm, dict, Value::from_i32(1), Value::from_i32(20)).unwrap(),
            Some(Value::from_i32(10))
        );
        let k1 = vm
            .heap
            .alloc_tuple(&[Value::from_i32(3), Value::from_i32(4)])
            .unwrap();
        let k2 = vm
            .heap
            .alloc_tuple(&[Value::from_i32(3), Value::from_i32(4)])
            .unwrap();
        assert_eq!(
            insert(&mut vm, dict, k1, Value::from_i32(30)).unwrap(),
            None
        );
        assert_eq!(
            insert(&mut vm, dict, k2, Value::from_i32(40)).unwrap(),
            Some(Value::from_i32(30))
        );
    }
}
