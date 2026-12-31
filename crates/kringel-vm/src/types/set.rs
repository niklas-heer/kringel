//! `set` and `frozenset`.

use std::ops::ControlFlow;

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorState, Set, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::table::Table;
use crate::types::dict::{find, insert_entry, next_entry};
use crate::types::iterators::{SIZE_CHANGED, to_u32, to_usize};
use crate::types::str::TextBuilder;
use crate::types::{Comparison, Operator, TypeSpec, iterators, methods};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        methods::LEN,
        methods::ITER,
        methods::CONTAINS,
        methods::REPR,
        methods::EQ,
        methods::NE,
        methods::LT,
        methods::LE,
        methods::GT,
        methods::GE,
        methods::AND,
        methods::RAND,
        methods::OR,
        methods::ROR,
        methods::SUB,
        methods::RSUB,
        methods::XOR,
        methods::RXOR,
        methods::IAND,
        methods::IOR,
        methods::ISUB,
        methods::IXOR,
        NativeSpec::new(
            "__init__",
            Parameters::positional(&["self", "iterable"]).optional(1),
            init,
        ),
    ],
    // `__init__` reads the arguments.
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        |vm, args| {
            let class = args.class(vm, TypeId::SET)?;
            let table = Table::new();
            Ok(vm.alloc_as(Set { table }, class))
        },
    )),
    can_be_base: true,
    hashable: false,
    ..TypeSpec::built_in(TypeId::SET)
};

pub static FROZEN_SET: TypeSpec = TypeSpec {
    methods: &[
        methods::LEN,
        methods::ITER,
        methods::CONTAINS,
        methods::REPR,
        methods::HASH,
        methods::EQ,
        methods::NE,
        methods::LT,
        methods::LE,
        methods::GT,
        methods::GE,
        methods::AND,
        methods::RAND,
        methods::OR,
        methods::ROR,
        methods::SUB,
        methods::RSUB,
        methods::XOR,
        methods::RXOR,
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "iterable"]).optional(1),
        new_frozen,
    )),
    can_be_base: true,
    ..TypeSpec::built_in(TypeId::FROZEN_SET)
};

/// Creates an empty `set`.
pub fn new(vm: &Vm) -> Value {
    let table = Table::new();
    vm.heap.alloc(Set { table })
}

/// `set.add(item)`. An equal item stays in the set, and the new one is dropped.
pub fn add(vm: &mut Vm, set: Value, item: Value) -> Result<(), Raised> {
    let hash = vm.hash(item)?;
    insert_entry::<Set>(vm, set, hash, item, ()).map(drop)
}

/// `set.update(iterable)`
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this. Both arguments must be roots.
pub fn update(vm: &mut Vm, set: Value, iterable: Value) -> Result<(), Raised> {
    fill(vm, set, iterable).map(drop)
}

/// Adds all items and returns the set, which does not have to be a root here.
fn fill(vm: &mut Vm, set: Value, iterable: Value) -> Result<Value, Raised> {
    vm.fold(iterable, set, |vm, set, item| {
        add(vm, set, item)?;
        Ok(ControlFlow::Continue(set))
    })
}

/// `set.__init__`, which drops the old items.
fn init(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let set = args.receiver(vm);
    vm.object_mut::<Set>(set)?.table.clear();
    if let Some(iterable) = args.get(vm, 1) {
        update(vm, set, iterable)?;
    }
    Ok(Value::NONE)
}

/// `frozenset.__new__`
fn new_frozen(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::FROZEN_SET)?;
    let iterable = args.get(vm, 1);
    if let Some(iterable) = iterable
        && class == TypeId::FROZEN_SET
        && vm.type_of(iterable) == TypeId::FROZEN_SET
    {
        return Ok(iterable);
    }
    let table = Table::new();
    let set = vm.alloc_as(Set { table }, class);
    iterable.map_or(Ok(set), |iterable| fill(vm, set, iterable))
}

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<Set>(value)?.table.len())
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    if !(vm.heap.get::<Set>(left).is_some() && vm.heap.get::<Set>(right).is_some()) {
        return Ok(None);
    }
    if !matches!(op, Comparison::Eq | Comparison::Ne) {
        return Err(Raised::not_supported("the order of two sets"));
    }
    is_equal(vm, left, right).map(|is_equal| Some(is_equal == (op == Comparison::Eq)))
}

fn is_equal(vm: &mut Vm, left: Value, right: Value) -> Result<bool, Raised> {
    if len(vm, left)? != len(vm, right)? {
        return Ok(false);
    }
    let mut index = 0;
    while let Some(entry) = next_entry::<Set>(vm, left, index)? {
        index = entry.next;
        vm.check_stop()?;
        if find::<Set>(vm, right, entry.hash, entry.key)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

const fn is_set_operator(op: Operator) -> bool {
    matches!(
        op,
        Operator::And | Operator::Or | Operator::Sub | Operator::Xor
    )
}

/// Unlike the methods with the same meaning, the operators need two sets.
pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let is_set = |value| vm.heap.get::<Set>(value).is_some();
    if !is_set_operator(op) || !is_set(left) || !is_set(right) {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with a 'set'"))
}

/// Changes the set itself, for `|=` and the others.
pub fn in_place(
    vm: &mut Vm,
    op: Operator,
    _set: Value,
    other: Value,
) -> Result<Option<Value>, Raised> {
    if !is_set_operator(op) || vm.heap.get::<Set>(other).is_none() {
        return Ok(None);
    }
    Err(Raised::not_supported("changing a 'set' with an operator"))
}

pub fn iter(vm: &mut Vm, set: Value) -> Result<Value, Raised> {
    let size = to_u32(len(vm, set)?)?;
    let index = 0;
    Ok(vm
        .heap
        .alloc_iterator(IteratorState::Set { set, index, size }))
}

pub fn hash(_vm: &mut Vm, _set: Value) -> Result<i64, Raised> {
    Err(Raised::not_supported("the hash of a 'frozenset'"))
}

pub fn repr(vm: &mut Vm, set: Value) -> Result<Value, Raised> {
    let is_active = !vm.enter_repr(set);
    if is_active || len(vm, set)? == 0 {
        if !is_active {
            vm.leave_repr(set);
        }
        let content = if is_active { "..." } else { "" };
        let name = vm.type_name(set);
        return vm.heap.alloc_str(&format!("{name}({content})"));
    }
    let text = repr_items(vm, set);
    vm.leave_repr(set);
    text?.finish(vm)
}

fn repr_items(vm: &mut Vm, set: Value) -> Result<TextBuilder, Raised> {
    let is_plain = vm.type_of(set) == TypeId::SET;
    let mut text = TextBuilder::new();
    if !is_plain {
        text.push(vm, vm.type_name(set))?;
        text.push(vm, "(")?;
    }
    text.push(vm, "{")?;
    let mut index = 0;
    while let Some(entry) = next_entry::<Set>(vm, set, index)? {
        if index > 0 {
            text.push(vm, ", ")?;
        }
        index = entry.next;
        vm.check_stop()?;
        text.push_repr(vm, entry.key)?;
    }
    text.push(vm, if is_plain { "}" } else { "})" })?;
    Ok(text)
}

pub fn contains(vm: &mut Vm, set: Value, item: Value) -> Result<bool, Raised> {
    if vm.type_of(item) == TypeId::SET {
        // `CPython` searches for the frozenset with the same items.
        return Err(Raised::not_supported("searching for a 'set' in a 'set'"));
    }
    let hash = vm.hash(item)?;
    Ok(find::<Set>(vm, set, hash, item)?.is_some())
}

/// The next item of an iterator over a set, or `None` at the end.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::Set { set, index, size } = iterators::state(vm, iterator)? else {
        return Ok(None);
    };
    if len(vm, set)? != to_usize(size) {
        let size = SIZE_CHANGED;
        iterators::set_state(vm, iterator, IteratorState::Set { set, index, size })?;
        return Err(Raised::new(
            ErrorKind::RuntimeError,
            "Set changed size during iteration",
        ));
    }
    let Some(entry) = next_entry::<Set>(vm, set, to_usize(index))? else {
        return iterators::end(vm, iterator);
    };
    let index = to_u32(entry.next)?;
    iterators::set_state(vm, iterator, IteratorState::Set { set, index, size })?;
    Ok(Some(entry.key))
}
