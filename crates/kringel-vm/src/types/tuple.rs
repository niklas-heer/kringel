//! `tuple`.

use crate::error::Raised;
use crate::heap::{IteratorState, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::types::slice::Sequence;
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{Comparison, Operator, TypeSpec, iterators, list, methods, slice};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::GET_ITEM,
        &methods::REPR,
        &methods::HASH,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::ADD,
        &methods::MUL,
        &methods::RMUL,
        &NativeSpec::new(
            "count",
            Parameters::positional(&["self", "value"]),
            |vm, args| list::count_item(vm, args, items),
        ),
        &NativeSpec::new("index", list::INDEX, |vm, args| {
            let position = list::index_of(vm, args, items)?;
            position.ok_or_else(|| Raised::value_error("tuple.index(x): x not in tuple"))
        }),
        &NativeSpec::new("__getnewargs__", Parameters::SELF, |vm, args| {
            let copy = exact(vm, args.receiver(vm))?;
            vm.heap.alloc_tuple(&[copy])
        }),
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "iterable"]).optional(1),
        |vm, args| {
            let class = args.class(vm, TypeId::TUPLE)?;
            match args.get(vm, 1) {
                Some(iterable) => from_iterable(vm, iterable, class),
                None => new(vm, &[], class),
            }
        },
    )),
    can_be_base: true,
    class_methods: &[super::annotations::CLASS_GET_ITEM],
    ..TypeSpec::built_in(TypeId::TUPLE)
};

/// Creates a tuple with the type `tuple` or with a subclass of it.
pub fn new(vm: &Vm, items: &[Value], class: TypeId) -> Result<Value, Raised> {
    if let Some(root_shape) = vm.type_object(class).root_shape {
        return vm.heap.alloc_tuple_subclass(items, class, root_shape);
    }
    vm.heap.alloc_tuple(items)
}

/// `tuple(iterable)`. The class is `tuple` or a subclass of it.
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this, except for the result. The iterable must be a root.
pub fn from_iterable(vm: &mut Vm, iterable: Value, class: TypeId) -> Result<Value, Raised> {
    vm.can_collect(&[iterable]);
    if class == TypeId::TUPLE && vm.heap.tuple_exact(iterable).is_some() {
        return Ok(iterable);
    }
    if let Some(items) = list::exact_items(vm, iterable) {
        vm.charge_items(items.len())?;
        return new(
            vm,
            list::exact_items(vm, iterable).unwrap_or_default(),
            class,
        );
    }
    let list = vm.list_from(iterable)?;
    new(vm, list::exact_items(vm, list).unwrap_or_default(), class)
}

/// The tuple itself, or a copy if it has a subclass as its type.
fn exact(vm: &Vm, tuple: Value) -> Result<Value, Raised> {
    if vm.heap.tuple_exact(tuple).is_some() {
        return Ok(tuple);
    }
    vm.heap.alloc_tuple(items(vm, tuple))
}

pub fn items(vm: &Vm, tuple: Value) -> &[Value] {
    vm.tuple(tuple).unwrap_or_default()
}

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.tuple(value).map_or(0, <[Value]>::len))
}

pub fn iter(vm: &Vm, tuple: Value) -> Result<Value, Raised> {
    let state = IteratorState::Tuple { tuple, index: 0 };
    vm.heap.try_alloc_iterator(state)
}

/// **A collection can happen inside.** Both operands must be roots.
pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    vm.can_collect(&[left, right]);
    if !(vm.tuple(left).is_some() && vm.tuple(right).is_some()) {
        return Ok(MaybeBool::NONE);
    }
    list::compare_items(vm, op, left, right, items).map(MaybeBool::some)
}

/// Returns [`MaybeValue::NONE`] where `CPython` does not support the operands either.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let is_own = |vm: &Vm, value| vm.tuple(value).is_some();
    let result = match op {
        Operator::Add if is_own(vm, left) && is_own(vm, right) => add(vm, left, right)?,
        Operator::Mul => {
            let (tuple, number) = if is_own(vm, left) {
                (left, right)
            } else {
                (right, left)
            };
            if !is_own(vm, tuple) {
                return Ok(MaybeValue::NONE);
            }
            let Some(count) = vm.repeat_count(number)? else {
                return Ok(MaybeValue::NONE);
            };
            repeat(vm, tuple, count)?
        }
        _ => return Ok(MaybeValue::NONE),
    };
    Ok(MaybeValue::some(result))
}

/// `tuple * count`, returning a plain `tuple`.
pub fn repeat(vm: &mut Vm, tuple: Value, count: isize) -> Result<Value, Raised> {
    if count == 1 || items(vm, tuple).is_empty() {
        exact(vm, tuple)
    } else {
        let repeated = list::repeated(vm, tuple, count, items)?;
        vm.heap.alloc_tuple(&repeated)
    }
}

/// `left + right`. As in `CPython`, an empty tuple gives the other one back.
fn add(vm: &mut Vm, left: Value, right: Value) -> Result<Value, Raised> {
    if items(vm, left).is_empty() {
        return exact(vm, right);
    }
    if items(vm, right).is_empty() {
        return exact(vm, left);
    }
    vm.charge_items(len(vm, left)?.saturating_add(len(vm, right)?))?;
    let all = list::joined(vm, items(vm, left), items(vm, right))?;
    vm.heap.alloc_tuple(&all)
}

/// Mixes the hashes of several values like `CPython`, which does it as `xxHash` does.
pub struct Mixer(u64);

impl Mixer {
    const PRIME_1: u64 = 0x9E37_79B1_85EB_CA87;
    const PRIME_2: u64 = 0xC2B2_AE3D_27D4_EB4F;
    const PRIME_5: u64 = 0x27D4_EB2F_1656_67C5;

    pub const fn new() -> Self {
        Self(Self::PRIME_5)
    }

    pub const fn add(&mut self, hash: i64) {
        self.0 = self
            .0
            .wrapping_add(hash.cast_unsigned().wrapping_mul(Self::PRIME_2))
            .rotate_left(31)
            .wrapping_mul(Self::PRIME_1);
    }

    /// Only a tuple mixes its length in.
    pub const fn add_length(&mut self, length: u64) {
        self.0 = self.0.wrapping_add(length ^ Self::PRIME_5 ^ 0x0035_D373);
    }

    pub const fn finish(self) -> i64 {
        // `CPython` uses -1 for errors.
        if self.0 == u64::MAX {
            1_546_275_796
        } else {
            self.0.cast_signed()
        }
    }
}

pub fn hash(vm: &mut Vm, tuple: Value) -> Result<i64, Raised> {
    let mut mixer = Mixer::new();
    let mut length = 0_u64;
    let mut index = 0_usize;
    while let Some(&item) = items(vm, tuple).get(index) {
        vm.check_stop()?;
        vm.charge_step()?;
        mixer.add(vm.hash(item)?);
        length = length.wrapping_add(1);
        index = index.saturating_add(1);
    }
    mixer.add_length(length);
    Ok(mixer.finish())
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, tuple: Value) -> Result<(), Raised> {
    if !vm.enter_repr(tuple)? {
        return text.push(vm, "(...)");
    }
    let end = if items(vm, tuple).len() == 1 {
        ",)"
    } else {
        ")"
    };
    let result = text
        .push(vm, "(")
        .and_then(|()| list::write_items(vm, text, tuple, items))
        .and_then(|()| text.push(vm, end));
    vm.leave_repr(tuple);
    result
}

/// **A collection can happen inside.** Both values must be roots.
pub fn contains(vm: &mut Vm, tuple: Value, item: Value) -> Result<bool, Raised> {
    vm.can_collect(&[tuple, item]);
    list::contains_item(vm, tuple, item, items)
}

const READ: Sequence = Sequence {
    kind: "tuple",
    out_of_range: "tuple index out of range",
    len,
};

pub fn get_item(vm: &mut Vm, tuple: Value, key: Value) -> Result<Value, Raised> {
    if slice::is_slice(vm, key) {
        let length = items(vm, tuple).len();
        let indices = slice::indices(vm, key, length)?;
        // `CPython` has only one empty tuple. Here at least `x[a:b:c] is x` holds for it.
        if indices.count == length && (indices.step == 1 || length == 0) {
            return exact(vm, tuple);
        }
        vm.charge_items(indices.count)?;
        return vm.heap.alloc_tuple(&indices.copy(vm, items(vm, tuple))?);
    }
    let position = slice::item_position(vm, tuple, key, &READ)?;
    let item = items(vm, tuple).get(position).copied();
    Ok(item.unwrap_or(Value::NONE))
}

/// The next item of an iterator over a tuple, or `None` at the end.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::Tuple { tuple, index } = iterators::state(vm, iterator)? else {
        return Ok(None);
    };
    let Some(&item) = items(vm, tuple).get(index) else {
        return iterators::end(vm, iterator);
    };
    let index = index.saturating_add(1);
    iterators::advance(vm, iterator, IteratorState::Tuple { tuple, index })?;
    Ok(Some(item))
}
