//! `set` and `frozenset`.

use std::mem;

use crate::error::{ErrorKind, Raised};
use crate::heap::{Dict, IteratorObject, IteratorState, Set, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::table::Table;
use crate::types::dict::{
    self, Found, check_moves, each_entry, each_entry_once, each_item, find, insert_entry,
    next_entry, probe, remove_entry,
};
use crate::types::iterators::{SIZE_CHANGED, to_u32, to_usize};
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{Comparison, Operator, TypeSpec, iterators, list, methods};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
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
        &methods::IAND,
        &methods::IOR,
        &methods::ISUB,
        &methods::IXOR,
        &NativeSpec::new("__init__", Parameters::SELF.rest(), init),
        &COPY,
        &DIFFERENCE,
        &INTERSECTION,
        &IS_DISJOINT,
        &IS_SUBSET,
        &IS_SUPERSET,
        &SYMMETRIC_DIFFERENCE,
        &UNION,
        &NativeSpec::new("add", ITEM, |vm, args| {
            add(vm, args.receiver(vm), args.required(vm, 1))?;
            Ok(Value::NONE)
        }),
        &NativeSpec::new("clear", Parameters::SELF, |vm, args| {
            clear(vm, args.receiver(vm))?;
            Ok(Value::NONE)
        }),
        &NativeSpec::new("discard", ITEM, |vm, args| {
            discard(vm, args.receiver(vm), args.required(vm, 1))?;
            Ok(Value::NONE)
        }),
        &NativeSpec::new("pop", Parameters::SELF, pop),
        &NativeSpec::new("remove", ITEM, |vm, args| {
            let item = args.required(vm, 1);
            if !discard(vm, args.receiver(vm), item)? {
                return Err(Raised::key_error(vm, item));
            }
            Ok(Value::NONE)
        }),
        &NativeSpec::new("difference_update", OTHERS, |vm, args| {
            change_with_each(vm, args, remove_all)
        }),
        &NativeSpec::new("intersection_update", OTHERS, |vm, args| {
            let result = intersection_with_each(vm, args)?;
            take_items(vm, args.receiver(vm), result)?;
            Ok(Value::NONE)
        }),
        &NativeSpec::new("symmetric_difference_update", OTHER, |vm, args| {
            toggle_all(vm, args.receiver(vm), args.required(vm, 1))?;
            Ok(Value::NONE)
        }),
        &NativeSpec::new("update", OTHERS, |vm, args| {
            change_with_each(vm, args, update)
        }),
    ],
    // `__init__` reads the arguments.
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        |vm, args| {
            let class = args.class(vm, TypeId::SET)?;
            let table = Table::new();
            vm.try_alloc_as(Set { table }, class)
        },
    )),
    can_be_base: true,
    hashable: false,
    class_methods: &[super::annotations::CLASS_GET_ITEM],
    ..TypeSpec::built_in(TypeId::SET)
};

pub static FROZEN_SET: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::REPR,
        &methods::HASH,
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
        &COPY,
        &DIFFERENCE,
        &INTERSECTION,
        &IS_DISJOINT,
        &IS_SUBSET,
        &IS_SUPERSET,
        &SYMMETRIC_DIFFERENCE,
        &UNION,
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        new_frozen,
    )),
    can_be_base: true,
    class_methods: &[super::annotations::CLASS_GET_ITEM],
    ..TypeSpec::built_in(TypeId::FROZEN_SET)
};

const ITEM: Parameters = Parameters::positional(&["self", "item"]);
const OTHER: Parameters = Parameters::positional(&["self", "other"]);
/// For any number of other iterables.
const OTHERS: Parameters = Parameters::SELF.rest();

// `set` and `frozenset` share these methods. Unlike the operators, they accept any iterable.

static COPY: NativeSpec = NativeSpec::new("copy", Parameters::SELF, |vm, args| {
    let set = args.receiver(vm);
    if vm.type_of(set) == TypeId::FROZEN_SET {
        return Ok(set);
    }
    duplicate(vm, set)
});

static UNION: NativeSpec = NativeSpec::new("union", OTHERS, |vm, args| {
    let set = args.receiver(vm);
    let result = duplicate(vm, set)?;
    vm.with_roots(&[result], |vm| {
        for index in 0..args.rest_len() {
            vm.charge_step()?;
            if let Some(other) = args.rest(vm, index)
                && other != set
            {
                update(vm, result, other)?;
            }
        }
        Ok(result)
    })
});

static INTERSECTION: NativeSpec = NativeSpec::new("intersection", OTHERS, intersection_with_each);

static DIFFERENCE: NativeSpec = NativeSpec::new("difference", OTHERS, |vm, args| {
    let set = args.receiver(vm);
    let Some(first) = args.rest(vm, 0) else {
        return duplicate(vm, set);
    };
    vm.charge_step()?;
    let result = difference(vm, set, first)?;
    vm.with_roots(&[result], |vm| {
        for index in 1..args.rest_len() {
            vm.charge_step()?;
            if let Some(other) = args.rest(vm, index) {
                remove_all(vm, result, other)?;
            }
        }
        Ok(result)
    })
});

static SYMMETRIC_DIFFERENCE: NativeSpec =
    NativeSpec::new("symmetric_difference", OTHER, |vm, args| {
        symmetric_difference(vm, args.receiver(vm), args.required(vm, 1))
    });

static IS_SUBSET: NativeSpec = NativeSpec::new("issubset", OTHER, |vm, args| {
    let (set, other) = (args.receiver(vm), args.required(vm, 1));
    if is_set(vm, other) {
        return is_subset(vm, set, other).map(Value::bool);
    }
    let common = intersection(vm, set, other)?;
    Ok(Value::bool(len(vm, common)? == len(vm, set)?))
});

static IS_SUPERSET: NativeSpec = NativeSpec::new("issuperset", OTHER, |vm, args| {
    let (set, other) = (args.receiver(vm), args.required(vm, 1));
    if is_set(vm, other) {
        return is_subset(vm, other, set).map(Value::bool);
    }
    let mut has_all = true;
    each_item(vm, other, &mut |vm, item| {
        let hash = vm.hash(item)?;
        has_all = find::<Set>(vm, set, hash, item)?.is_some();
        Ok(has_all)
    })?;
    Ok(Value::bool(has_all))
});

static IS_DISJOINT: NativeSpec = NativeSpec::new("isdisjoint", OTHER, |vm, args| {
    let (set, other) = (args.receiver(vm), args.required(vm, 1));
    if set == other {
        return Ok(Value::bool(len(vm, set)? == 0));
    }
    let mut is_disjoint = true;
    // Like `CPython`, this uses the `__iter__` of a subclass.
    if matches!(vm.type_of(other), TypeId::SET | TypeId::FROZEN_SET) {
        let (small, large) = by_size(vm, set, other)?;
        each_entry::<Set>(vm, small, &mut |vm, entry| {
            is_disjoint = find::<Set>(vm, large, entry.hash, entry.key)?.is_none();
            Ok(is_disjoint)
        })?;
    } else {
        each_item(vm, other, &mut |vm, item| {
            let hash = vm.hash(item)?;
            is_disjoint = find::<Set>(vm, set, hash, item)?.is_none();
            Ok(is_disjoint)
        })?;
    }
    Ok(Value::bool(is_disjoint))
});

/// Creates an empty `set`.
pub fn try_new(vm: &Vm) -> Result<Value, Raised> {
    let table = Table::new();
    vm.heap.try_alloc(Set { table })
}

#[cfg(test)]
pub use crate::tests::new_set as new;

/// `set.add(item)`. An equal item stays in the set, and the new one is dropped.
pub fn add(vm: &mut Vm, set: Value, item: Value) -> Result<(), Raised> {
    dict::insert_fast::<Set>(vm, set, item, ()).map(drop)
}

/// `set.update(iterable)`
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this. Both arguments must be roots.
pub fn update(vm: &mut Vm, set: Value, iterable: Value) -> Result<(), Raised> {
    vm.can_collect(&[set, iterable]);
    if is_set(vm, iterable) {
        if set == iterable {
            return Ok(());
        }
        if len(vm, set)? == 0 {
            // All items are different already, so none of them must be compared.
            let table = clone_table(vm, iterable)?;
            return vm.change_table::<Set, _>(set, |target, account| {
                target.replace_in(account, table)
            })?;
        }
        return each_entry::<Set>(vm, iterable, &mut |vm, entry| {
            insert_entry::<Set>(vm, set, entry.hash, entry.key, ())?;
            Ok(true)
        });
    }
    if vm.type_of(iterable) == TypeId::DICT {
        return each_entry::<Dict>(vm, iterable, &mut |vm, entry| {
            insert_entry::<Set>(vm, set, entry.hash, entry.key, ())?;
            Ok(true)
        });
    }
    each_item(vm, iterable, &mut |vm, item| {
        add(vm, set, item)?;
        Ok(true)
    })
}

/// `set.difference_update(iterable)`. The rules about collections are those of [`update`].
pub fn remove_all(vm: &mut Vm, set: Value, iterable: Value) -> Result<(), Raised> {
    vm.can_collect(&[set, iterable]);
    if set == iterable {
        return clear(vm, set);
    }
    if !is_set(vm, iterable) {
        return each_item(vm, iterable, &mut |vm, item| {
            let hash = vm.hash(item)?;
            remove_entry::<Set>(vm, set, hash, item)?;
            Ok(true)
        });
    }
    // For a much larger set, it is faster to look for the few common items first.
    let other = if len(vm, iterable)? / 8 > len(vm, set)? {
        intersection(vm, set, iterable)?
    } else {
        iterable
    };
    each_entry::<Set>(vm, other, &mut |vm, entry| {
        remove_entry::<Set>(vm, set, entry.hash, entry.key)?;
        Ok(true)
    })
}

/// `set.symmetric_difference_update(iterable)`: removes the items that the set has, and adds
/// the others. The rules about collections are those of [`update`].
pub fn toggle_all(vm: &mut Vm, set: Value, iterable: Value) -> Result<(), Raised> {
    vm.can_collect(&[set, iterable]);
    if set == iterable {
        return clear(vm, set);
    }
    if vm.type_of(iterable) == TypeId::DICT {
        return each_entry_once::<Dict>(vm, iterable, &mut |vm, entry| {
            toggle(vm, set, entry.hash, entry.key)
        });
    }
    // An item that comes twice must count once.
    let other = if is_set(vm, iterable) {
        iterable
    } else {
        let other = try_new(vm)?;
        vm.with_roots(&[other], |vm| update(vm, other, iterable))?;
        other
    };
    each_entry_once::<Set>(vm, other, &mut |vm, entry| {
        toggle(vm, set, entry.hash, entry.key)
    })
}

/// Removes an item that is there, and adds one that is not.
fn toggle(vm: &mut Vm, set: Value, hash: i64, item: Value) -> Result<(), Raised> {
    if remove_entry::<Set>(vm, set, hash, item)?.is_none() {
        insert_entry::<Set>(vm, set, hash, item, ())?;
    }
    Ok(())
}

/// Whether this is a `set`, a `frozenset` or a subclass.
fn is_set(vm: &Vm, value: Value) -> bool {
    vm.heap.get::<Set>(value).is_some()
}

/// Creates a `set` or a `frozenset`, like `model`, but never a subclass.
fn new_like(vm: &Vm, model: Value, table: Table<()>) -> Result<Value, Raised> {
    vm.heap
        .try_alloc_with_type(Set { table }, vm.layout_of(model))
}

fn clone_table(vm: &mut Vm, set: Value) -> Result<Table<()>, Raised> {
    vm.charge_items(len(vm, set)?)?;
    vm.object::<Set>(set)?.table.copy_for_heap(vm.interrupt())
}

fn duplicate(vm: &mut Vm, set: Value) -> Result<Value, Raised> {
    let table = clone_table(vm, set)?;
    new_like(vm, set, table)
}

fn clear(vm: &mut Vm, set: Value) -> Result<(), Raised> {
    vm.change_table::<Set, _>(set, Table::clear_in)
}

/// Moves all items of a new set, which nothing else uses, to an old one. A lookup in the
/// old set can be running, so this needs [`Table::transfer_in`].
fn take_items(vm: &mut Vm, set: Value, new: Value) -> Result<(), Raised> {
    let table = mem::take(&mut vm.object_mut::<Set>(new)?.table);
    vm.change_table::<Set, _>(set, |target, account| target.transfer_in(account, table))
}

/// Returns the smaller set first. For two of the same size, that is `right`, as in
/// `CPython`. This decides which one of two equal items a result has.
fn by_size(vm: &Vm, left: Value, right: Value) -> Result<(Value, Value), Raised> {
    let right_is_larger = len(vm, right)? > len(vm, left)?;
    Ok(if right_is_larger {
        (left, right)
    } else {
        (right, left)
    })
}

/// `set.intersection(other)`. The result has the built-in type of `set`.
///
/// **A collection can happen inside** if `other` is no set. Both arguments must be roots.
pub fn intersection(vm: &mut Vm, set: Value, other: Value) -> Result<Value, Raised> {
    vm.can_collect(&[set, other]);
    if set == other {
        return duplicate(vm, set);
    }
    let result = new_like(vm, set, Table::new())?;
    if is_set(vm, other) {
        let (small, large) = by_size(vm, set, other)?;
        each_entry::<Set>(vm, small, &mut |vm, entry| {
            if find::<Set>(vm, large, entry.hash, entry.key)?.is_some() {
                insert_entry::<Set>(vm, result, entry.hash, entry.key, ())?;
            }
            Ok(true)
        })?;
        return Ok(result);
    }
    vm.with_roots(&[result], |vm| {
        each_item(vm, other, &mut |vm, item| {
            let hash = vm.hash(item)?;
            if find::<Set>(vm, set, hash, item)?.is_none() {
                return Ok(true);
            }
            insert_entry::<Set>(vm, result, hash, item, ())?;
            // With all items found, the rest of the iterable does not matter.
            Ok(len(vm, result)? < len(vm, set)?)
        })
    })?;
    Ok(result)
}

/// `set.intersection(*others)`
fn intersection_with_each(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let set = args.receiver(vm);
    let Some(first) = args.rest(vm, 0) else {
        return duplicate(vm, set);
    };
    vm.charge_step()?;
    let mut result = intersection(vm, set, first)?;
    for index in 1..args.rest_len() {
        vm.charge_step()?;
        if let Some(other) = args.rest(vm, index) {
            result = vm.with_roots(&[result], |vm| intersection(vm, result, other))?;
        }
    }
    Ok(result)
}

/// `set.difference(other)`. The rules are those of [`intersection`].
fn difference(vm: &mut Vm, set: Value, other: Value) -> Result<Value, Raised> {
    vm.can_collect(&[set, other]);
    let is_dict = vm.type_of(other) == TypeId::DICT;
    let other_size = if is_dict {
        Some(dict::len(vm, other)?)
    } else if is_set(vm, other) {
        Some(len(vm, other)?)
    } else {
        None
    };
    // It is faster to remove a few items from a copy than to look at all of them.
    let size = len(vm, set)?;
    if other_size.is_none_or(|other_size| size / 4 > other_size) {
        let result = duplicate(vm, set)?;
        vm.with_roots(&[result], |vm| remove_all(vm, result, other))?;
        return Ok(result);
    }
    let result = new_like(vm, set, Table::new())?;
    each_entry::<Set>(vm, set, &mut |vm, entry| {
        let found = if is_dict {
            find::<Dict>(vm, other, entry.hash, entry.key)?
        } else {
            find::<Set>(vm, other, entry.hash, entry.key)?
        };
        if found.is_none() {
            insert_entry::<Set>(vm, result, entry.hash, entry.key, ())?;
        }
        Ok(true)
    })?;
    Ok(result)
}

/// `set.symmetric_difference(other)`. The rules are those of [`intersection`].
fn symmetric_difference(vm: &mut Vm, set: Value, other: Value) -> Result<Value, Raised> {
    vm.can_collect(&[set, other]);
    // `CPython` starts with the other items too.
    let result = new_like(vm, set, Table::new())?;
    vm.with_roots(&[result], |vm| {
        update(vm, result, other)?;
        toggle_all(vm, result, set)
    })?;
    Ok(result)
}

/// Runs a change of the set for each of the other arguments.
fn change_with_each(
    vm: &mut Vm,
    args: Args,
    change: fn(&mut Vm, Value, Value) -> Result<(), Raised>,
) -> Result<Value, Raised> {
    for index in 0..args.rest_len() {
        vm.charge_step()?;
        if let Some(other) = args.rest(vm, index) {
            change(vm, args.receiver(vm), other)?;
        }
    }
    Ok(Value::NONE)
}

/// Removes an item, and returns whether it was there.
fn discard(vm: &mut Vm, set: Value, item: Value) -> Result<bool, Raised> {
    let Some(index) = find_item(vm, set, item)? else {
        return Ok(false);
    };
    let removed = dict::remove_index::<Set>(vm, set, index)?;
    Ok(removed.is_some())
}

/// `set.pop`. It takes the last item, because taking the first one again and again needs
/// quadratic time.
fn pop(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let set = args.receiver(vm);
    let last = vm.change_table::<Set, _>(set, Table::pop_in)??;
    let last = last.map(|(item, ())| item);
    if let Some(value) = last {
        return Ok(value);
    }
    let key = vm.heap.alloc_str("pop from an empty set")?;
    Err(Raised::key_error(vm, key))
}

/// The argument of a constructor. The error has the name of the class, also for a subclass.
/// Other built-in types name themselves there.
fn only_argument(vm: &Vm, args: Args, class: TypeId) -> Result<Option<Value>, Raised> {
    let count = args.rest_len();
    if count > 1 {
        let name = &vm.type_object(class).name;
        return Err(Raised::type_error(format!(
            "{name} expected at most 1 argument, got {count}"
        )));
    }
    Ok(args.rest(vm, 0))
}

/// `set.__init__`, which drops the old items.
fn init(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let set = args.receiver(vm);
    let iterable = only_argument(vm, args, vm.type_of(set))?;
    clear(vm, set)?;
    if let Some(iterable) = iterable {
        update(vm, set, iterable)?;
    }
    Ok(Value::NONE)
}

/// `frozenset.__new__`
fn new_frozen(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::FROZEN_SET)?;
    // An `__init__` of a subclass reads the keywords itself.
    if args.extra_keywords(vm).is_some() && vm.types.get(class).flags.has_default_init() {
        let message = "frozenset() takes no keyword arguments";
        return Err(Raised::type_error(message));
    }
    let iterable = only_argument(vm, args, class)?;
    if let Some(iterable) = iterable
        && class == TypeId::FROZEN_SET
        && vm.type_of(iterable) == TypeId::FROZEN_SET
    {
        return Ok(iterable);
    }
    let table = Table::new();
    let set = vm.try_alloc_as(Set { table }, class)?;
    if let Some(iterable) = iterable {
        vm.with_roots(&[set], |vm| update(vm, set, iterable))?;
    }
    Ok(set)
}

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<Set>(value)?.table.len())
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    if !is_set(vm, left) || !is_set(vm, right) {
        return Ok(MaybeBool::NONE);
    }
    let (size, other_size) = (len(vm, left)?, len(vm, right)?);
    let answer = match op {
        Comparison::Eq => size == other_size && is_subset(vm, left, right)?,
        Comparison::Ne => !(size == other_size && is_subset(vm, left, right)?),
        Comparison::Lt => size < other_size && is_subset(vm, left, right)?,
        Comparison::Le => is_subset(vm, left, right)?,
        Comparison::Gt => size > other_size && is_subset(vm, right, left)?,
        Comparison::Ge => is_subset(vm, right, left)?,
    };
    Ok(MaybeBool::some(answer))
}

/// Whether every item of one set is in another set.
fn is_subset(vm: &mut Vm, set: Value, other: Value) -> Result<bool, Raised> {
    if len(vm, set)? > len(vm, other)? {
        return Ok(false);
    }
    let mut has_all = true;
    each_entry::<Set>(vm, set, &mut |vm, entry| {
        has_all = find::<Set>(vm, other, entry.hash, entry.key)?.is_some();
        Ok(has_all)
    })?;
    Ok(has_all)
}

/// Unlike the methods with the same meaning, the operators need two sets.
///
/// **A collection can happen inside.** Both operands must be roots.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    vm.can_collect(&[left, right]);
    if !is_set(vm, left) || !is_set(vm, right) {
        return Ok(MaybeValue::NONE);
    }
    let result = match op {
        Operator::And => intersection(vm, left, right)?,
        Operator::Sub => difference(vm, left, right)?,
        Operator::Xor => symmetric_difference(vm, left, right)?,
        Operator::Or => {
            let result = duplicate(vm, left)?;
            if left != right {
                vm.with_roots(&[result], |vm| update(vm, result, right))?;
            }
            result
        }
        _ => return Ok(MaybeValue::NONE),
    };
    Ok(MaybeValue::some(result))
}

/// Changes the set itself, for `|=` and the others.
///
/// **A collection can happen inside.** Both operands must be roots.
pub fn in_place(vm: &mut Vm, op: Operator, set: Value, other: Value) -> Result<MaybeValue, Raised> {
    vm.can_collect(&[set, other]);
    if !is_set(vm, other) {
        return Ok(MaybeValue::NONE);
    }
    match op {
        Operator::And => {
            let result = intersection(vm, set, other)?;
            take_items(vm, set, result)?;
        }
        Operator::Or => update(vm, set, other)?,
        Operator::Sub => remove_all(vm, set, other)?,
        Operator::Xor => toggle_all(vm, set, other)?,
        _ => return Ok(MaybeValue::NONE),
    }
    Ok(MaybeValue::some(set))
}

pub fn iter(vm: &mut Vm, set: Value) -> Result<Value, Raised> {
    let table = &mut vm.object_mut::<Set>(set)?.table;
    let size = to_u32(table.len())?;
    let moves = table.watch();
    vm.heap.try_alloc_iterator(IteratorState::Set {
        set,
        index: 0,
        size,
        remaining: size,
        moves,
    })
}

/// The hash of a `frozenset`. It is that of `CPython`, which does not depend on the order.
///
/// The table has the hashes of the items, so this calls no other code and needs no care for
/// deep nesting.
pub fn hash(vm: &mut Vm, set: Value) -> Result<i64, Raised> {
    vm.charge_items(len(vm, set)?)?;
    let table = &vm.object::<Set>(set)?.table;
    let mut mixed = 0;
    let mut index = 0;
    while let Some(next) = table.next_index(index) {
        if let Some((hash, _, ())) = table.entry(next) {
            mixed ^= shuffle_bits(hash.cast_unsigned());
        }
        index = next.saturating_add(1);
    }
    let count = u64::try_from(table.len()).unwrap_or(u64::MAX);
    mixed ^= count.wrapping_add(1).wrapping_mul(1_927_868_237);
    mixed ^= (mixed >> 11) ^ (mixed >> 25);
    mixed = mixed.wrapping_mul(69069).wrapping_add(907_133_923);
    // `CPython` uses -1 for errors.
    Ok(if mixed == u64::MAX {
        590_923_713
    } else {
        mixed.cast_signed()
    })
}

/// Spreads hashes that are close to each other, before they are combined with `^`.
const fn shuffle_bits(hash: u64) -> u64 {
    ((hash ^ 0x055B_4DB3) ^ (hash << 16)).wrapping_mul(3_644_798_167)
}

/// **A collection can happen inside.** The value must be a root.
pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    vm.can_collect(&[value]);
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, set: Value) -> Result<(), Raised> {
    let is_active = !vm.enter_repr(set)?;
    if is_active || len(vm, set)? == 0 {
        if !is_active {
            vm.leave_repr(set);
        }
        text.push(vm, vm.type_name(set))?;
        return text.push(vm, if is_active { "(...)" } else { "()" });
    }
    let result = write_set_items(vm, text, set);
    vm.leave_repr(set);
    result
}

fn write_set_items(vm: &mut Vm, text: &mut TextBuilder, set: Value) -> Result<(), Raised> {
    // Like in `CPython`, the list keeps what the set has now. It also uses the `__iter__`
    // of a subclass.
    let items = vm.list_from(set)?;
    let is_plain = vm.type_of(set) == TypeId::SET;
    if !is_plain {
        text.push(vm, vm.type_name(set))?;
        text.push(vm, "(")?;
    }
    text.push(vm, "{")?;
    list::write_items(vm, text, items, list::items)?;
    text.push(vm, if is_plain { "}" } else { "})" })
}

pub fn contains(vm: &mut Vm, set: Value, item: Value) -> Result<bool, Raised> {
    find_item(vm, set, item).map(|index| index.is_some())
}

/// The position of an item, for `in`, `remove` and `discard`.
///
/// An item that is a `set` has no hash. It stands for the frozenset with the same items.
pub fn find_item(vm: &mut Vm, set: Value, item: Value) -> Result<Option<usize>, Raised> {
    match probe(vm, &vm.object::<Set>(set)?.table, item) {
        Found::Entry(index) => return Ok(Some(index)),
        Found::Missing(_) => return Ok(None),
        Found::Unknown => {}
    }
    let hash = match vm.hash(item) {
        Ok(hash) => hash,
        Err(raised) => {
            let is_set = vm.layout_of(item) == TypeId::SET;
            if !is_set || !vm.is_error(&raised, ErrorKind::TypeError) {
                return Err(raised);
            }
            let table = clone_table(vm, item)?;
            let item = vm
                .heap
                .try_alloc_with_type(Set { table }, TypeId::FROZEN_SET)?;
            let hash = vm.hash(item)?;
            return find::<Set>(vm, set, hash, item);
        }
    };
    find::<Set>(vm, set, hash, item)
}

/// The next item of an iterator over a set, or `None` at the end.
///
/// It ends after as many items as the set had at the start. So a loop that removes an item
/// and adds it again ends too, although the item is then a new last entry. If the table has
/// moved its entries before that, the index is wrong and the step fails. `CPython` has no such
/// error, because its order allows it to leave items in their places.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::Set {
        set,
        index,
        size,
        remaining,
        moves,
    } = iterators::state(vm, iterator)?
    else {
        return Ok(None);
    };
    let table = &vm.object::<Set>(set)?.table;
    if table.len() != to_usize(size) {
        return Err(size_changed(vm, iterator));
    }
    let Some(still_expected) = remaining.checked_sub(1) else {
        return iterators::end(vm, iterator);
    };
    if table.moves() != moves {
        check_moves::<Set>(vm, iterator, set, index, moves)?;
        return step(vm, iterator);
    }
    let Some(entry) = next_entry::<Set>(vm, set, to_usize(index))? else {
        return iterators::end(vm, iterator);
    };
    let next = to_u32(entry.next)?;
    vm.charge_step()?;
    // Writing only what changes is faster than a new state.
    if let IteratorState::Set {
        index, remaining, ..
    } = &mut vm.object_mut::<IteratorObject>(iterator)?.state
    {
        *index = next;
        *remaining = still_expected;
    }
    Ok(Some(entry.key))
}

/// The error of an iterator whose set has another size now. All later steps fail too.
#[cold]
fn size_changed(vm: &mut Vm, iterator: Value) -> Raised {
    if let Some(IteratorObject {
        state: IteratorState::Set { size, .. },
    }) = vm.heap.get_mut(iterator)
    {
        *size = SIZE_CHANGED;
    }
    Raised::new(ErrorKind::RuntimeError, "Set changed size during iteration")
}

#[test]
fn table_budget_transfers_a_live_set_without_charging_twice() {
    const LIMIT: usize = usize::MAX - 1;
    let mut vm = Vm::try_new(crate::Engine::builder().options, LIMIT).unwrap();
    let target = try_new(&vm).unwrap();
    let source = try_new(&vm).unwrap();
    let base = vm.interrupt().retained();
    add(&mut vm, target, Value::from_i32(42)).unwrap();
    for key in 0..9 {
        add(&mut vm, source, Value::from_i32(key)).unwrap();
    }
    let bytes = 21_usize.strict_mul(16).strict_add(32 * 4);
    assert_eq!(
        vm.interrupt().retained(),
        base.strict_add(bytes).strict_add(4 * 16)
    );
    let held = LIMIT.strict_sub(vm.interrupt().retained());
    vm.interrupt().charge_memory(held).unwrap();
    take_items(&mut vm, target, source).unwrap();
    vm.interrupt().release_memory(held);
    assert_eq!(vm.interrupt().retained(), base.strict_add(bytes));
    assert_eq!(len(&vm, source), Ok(0));
    assert_eq!(len(&vm, target), Ok(9));
    update(&mut vm, source, target).unwrap();
    assert_eq!(
        vm.interrupt().retained(),
        base.strict_add(bytes).strict_add(9 * 16 + 32 * 4)
    );
    clear(&mut vm, source).unwrap();
    clear(&mut vm, target).unwrap();
    assert_eq!(vm.interrupt().retained(), base);
}
