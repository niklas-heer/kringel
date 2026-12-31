//! `range`.

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorState, Range, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::types::int::{self, IntRef};
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{
    Comparison, Operator, PropertySpec, TypeSpec, UnaryOperator, iterators, list, methods, slice,
};
use crate::value::{MaybeBool, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::BOOL,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::GET_ITEM,
        &methods::REPR,
        &methods::HASH,
        &methods::EQ,
        &methods::NE,
        &NativeSpec::new(
            "count",
            Parameters::positional(&["self", "value"]),
            count_item,
        ),
        &NativeSpec::new(
            "index",
            Parameters::positional(&["self", "value"]),
            index_of,
        ),
        &NativeSpec::new("__reversed__", Parameters::SELF, reversed),
    ],
    properties: &[
        PropertySpec::new(
            "start",
            |vm, args| part(vm, args, |range| range.start),
            Some(slice::read_only),
        ),
        PropertySpec::new(
            "stop",
            |vm, args| part(vm, args, |range| range.stop),
            Some(slice::read_only),
        ),
        PropertySpec::new(
            "step",
            |vm, args| part(vm, args, |range| range.step),
            Some(slice::read_only),
        ),
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "start", "stop", "step"]).optional(2),
        |vm, args| {
            args.class(vm, TypeId::RANGE)?;
            let first = vm.index(args.required(vm, 1))?;
            // A single argument is the end.
            let Some(stop) = args.get(vm, 2) else {
                return new(vm, ZERO, first, ONE);
            };
            let stop = vm.index(stop)?;
            let step = match args.get(vm, 3) {
                Some(step) => vm.index(step)?,
                None => ONE,
            };
            new(vm, first, stop, step)
        },
    )),
    ..TypeSpec::built_in(TypeId::RANGE)
};

const ZERO: Value = Value::from_i32(0);
const ONE: Value = Value::from_i32(1);

/// Creates a range from three exact integers.
#[allow(clippy::similar_names, reason = "these are the names in Python")]
fn new(vm: &mut Vm, start: Value, stop: Value, step: Value) -> Result<Value, Raised> {
    if !int::is_nonzero(vm, step) {
        return Err(Raised::value_error("range() arg 3 must not be zero"));
    }
    let length = count(vm, start, stop, step)?;
    Ok(vm.heap.alloc(Range {
        start,
        stop,
        step,
        length,
    }))
}

fn part(vm: &Vm, args: Args, read: fn(&Range) -> Value) -> Result<Value, Raised> {
    vm.object::<Range>(args.receiver(vm)).map(read)
}

/// The number of items.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "numbers of 64 bits cannot overflow 128 bits, and the step is not 0"
)]
#[allow(clippy::similar_names, reason = "these are the names in Python")]
fn count(vm: &mut Vm, start: Value, stop: Value, step: Value) -> Result<Value, Raised> {
    let is_descending = is_negative(vm, step);
    let (low, high) = if is_descending {
        (stop, start)
    } else {
        (start, stop)
    };
    if let (Some(low), Some(high), Some(step)) = (small(vm, low), small(vm, high), small(vm, step))
    {
        let distance = i128::from(high) - i128::from(low);
        let width = i128::from(step).abs();
        let count = if distance > 0 {
            (distance - 1) / width + 1
        } else {
            0
        };
        return Ok(vm.int(count));
    }
    // All of these are integers, so no other code runs.
    if !vm.less(low, high)? {
        return Ok(ZERO);
    }
    let width = if is_descending {
        vm.unary(UnaryOperator::Neg, step)?
    } else {
        step
    };
    let distance = vm.binary(Operator::Sub, high, low)?;
    let last = vm.binary(Operator::Sub, distance, ONE)?;
    let steps = vm.binary(Operator::FloorDiv, last, width)?;
    vm.binary(Operator::Add, steps, ONE)
}

fn small(vm: &Vm, number: Value) -> Option<i64> {
    match vm.as_int(number) {
        Some(IntRef::Small(number)) => Some(number),
        _ => None,
    }
}

fn is_negative(vm: &Vm, number: Value) -> bool {
    vm.as_int(number).is_some_and(IntRef::is_negative)
}

/// `len()` fails for a range with too many items, but its truth is still known.
pub fn is_nonempty(vm: &Vm, range: Value) -> Result<bool, Raised> {
    let length = vm.object::<Range>(range)?.length;
    Ok(int::is_nonzero(vm, length))
}

pub fn len(vm: &mut Vm, value: Value) -> Result<usize, Raised> {
    let length = vm.object::<Range>(value)?.length;
    let length = match vm.as_int(length) {
        Some(IntRef::Small(length)) => isize::try_from(length).ok(),
        _ => None,
    };
    let length = length.and_then(|length| usize::try_from(length).ok());
    length.ok_or_else(|| Raised::new(ErrorKind::OverflowError, list::TOO_LARGE))
}

/// Ranges with the same items are equal. They have no order.
pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    let (Some(left), Some(right)) = (vm.heap.get::<Range>(left), vm.heap.get::<Range>(right))
    else {
        return Ok(MaybeBool::NONE);
    };
    let is_asked_for_equal = match op {
        Comparison::Eq => true,
        Comparison::Ne => false,
        _ => return Ok(MaybeBool::NONE),
    };
    let (left, right) = (essence(left), essence(right));
    let mut are_equal = true;
    for (left, right) in left.into_iter().zip(right) {
        // These are exact integers or `None`, so no other code runs.
        are_equal = are_equal && vm.equal(left, right)?;
    }
    Ok(MaybeBool::some(are_equal == is_asked_for_equal))
}

/// The length, the start and the step. The last two are `None` if they do not matter for
/// the items. Equal ranges have equal parts here.
fn essence(range: &Range) -> [Value; 3] {
    let &Range {
        start,
        step,
        length,
        ..
    } = range;
    match length {
        ZERO => [length, Value::NONE, Value::NONE],
        ONE => [length, start, Value::NONE],
        _ => [length, start, step],
    }
}

pub fn iter(vm: &mut Vm, range: Value) -> Result<Value, Raised> {
    let range = vm.object::<Range>(range)?;
    let numbers = (
        small(vm, range.start),
        small(vm, range.step),
        small(vm, range.stop),
        small(vm, range.length),
    );
    let state = if let (Some(next), Some(step), Some(_), Some(length)) = numbers {
        IteratorState::Range {
            next,
            step,
            remaining: length.unsigned_abs(),
        }
    } else {
        IteratorState::LongRange {
            next: range.start,
            step: range.step,
            remaining: range.length,
        }
    };
    Ok(vm.heap.alloc_iterator(state))
}

/// `range.__reversed__`
fn reversed(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let &Range {
        start,
        stop,
        step,
        length,
    } = vm.object(args.receiver(vm))?;
    let numbers = (
        small(vm, start),
        small(vm, stop),
        small(vm, step).and_then(i64::checked_neg),
        small(vm, length),
    );
    if let (Some(start), Some(_), Some(step), Some(length)) = numbers {
        // Without items, this can be outside of 64 bits. Nobody reads it then.
        let distance = length.wrapping_sub(1).wrapping_mul(step);
        let state = IteratorState::Range {
            next: start.wrapping_sub(distance),
            step,
            remaining: length.unsigned_abs(),
        };
        return Ok(vm.heap.alloc_iterator(state));
    }
    // All of these are integers, so no other code runs.
    let last = vm.binary(Operator::Sub, length, ONE)?;
    let distance = vm.binary(Operator::Mul, last, step)?;
    let state = IteratorState::LongRange {
        next: vm.binary(Operator::Add, start, distance)?,
        step: vm.unary(UnaryOperator::Neg, step)?,
        remaining: length,
    };
    Ok(vm.heap.alloc_iterator(state))
}

pub fn hash(vm: &mut Vm, range: Value) -> Result<i64, Raised> {
    let essence = essence(vm.object(range)?);
    let tuple = vm.heap.alloc_tuple(&essence)?;
    vm.hash(tuple)
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, range: Value) -> Result<(), Raised> {
    let &Range {
        start, stop, step, ..
    } = vm.object(range)?;
    text.push(vm, "range(")?;
    text.push_repr(vm, start)?;
    text.push(vm, ", ")?;
    text.push_repr(vm, stop)?;
    if step != ONE {
        text.push(vm, ", ")?;
        text.push_repr(vm, step)?;
    }
    text.push(vm, ")")
}

/// Whether [`position`] can compute the answer. Any other object is compared with each
/// item, also an instance of a subclass of `int`.
fn is_exact(vm: &Vm, item: Value) -> bool {
    matches!(vm.type_of(item), TypeId::INT | TypeId::BOOL)
}

pub fn contains(vm: &mut Vm, range: Value, item: Value) -> Result<bool, Raised> {
    if !is_exact(vm, item) {
        return vm.contains_by_iteration(range, item);
    }
    Ok(position(vm, range, item)?.is_some())
}

/// The position of an integer in a range.
fn position(vm: &mut Vm, range: Value, item: Value) -> Result<Option<Value>, Raised> {
    let &Range {
        start, step, stop, ..
    } = vm.object(range)?;
    // All of these are integers, so no other code runs.
    let is_inside = if is_negative(vm, step) {
        vm.less(stop, item)? && !vm.less(start, item)?
    } else {
        !vm.less(item, start)? && vm.less(item, stop)?
    };
    if !is_inside {
        return Ok(None);
    }
    let distance = vm.binary(Operator::Sub, item, start)?;
    let rest = vm.binary(Operator::Mod, distance, step)?;
    if int::is_nonzero(vm, rest) {
        return Ok(None);
    }
    vm.binary(Operator::FloorDiv, distance, step).map(Some)
}

/// `range.count`
fn count_item(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (range, item) = (args.receiver(vm), args.required(vm, 1));
    if is_exact(vm, item) {
        let position = position(vm, range, item)?;
        return Ok(vm.int(i64::from(position.is_some())));
    }
    let mut count = 0_i64;
    search(vm, range, item, |_| {
        count = count.saturating_add(1);
        true
    })?;
    Ok(vm.int(count))
}

/// `range.index`
fn index_of(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (range, item) = (args.receiver(vm), args.required(vm, 1));
    if is_exact(vm, item) {
        if let Some(position) = position(vm, range, item)? {
            return Ok(position);
        }
        return Err(list::not_found(vm, item, "range"));
    }
    let mut position = None;
    search(vm, range, item, |index| {
        position = Some(index);
        false
    })?;
    let position = position.map(|index| vm.int(index));
    position.ok_or_else(|| Raised::value_error("sequence.index(x): x not in sequence"))
}

/// Compares each number with an object, and calls `found` with the positions of the equal
/// ones until it returns `false`. A collection can happen inside.
fn search(
    vm: &mut Vm,
    range: Value,
    item: Value,
    mut found: impl FnMut(i64) -> bool,
) -> Result<(), Raised> {
    let iterator = iter(vm, range)?;
    vm.with_roots(&[iterator, item], |vm| {
        let mut index = 0_i64;
        loop {
            vm.check_stop()?;
            vm.maybe_collect();
            let Some(number) = vm.next(iterator)? else {
                return Ok(());
            };
            if vm.equal(number, item)? && !found(index) {
                return Ok(());
            }
            index = index.saturating_add(1);
        }
    })
}

pub fn get_item(vm: &mut Vm, range: Value, key: Value) -> Result<Value, Raised> {
    if slice::is_slice(vm, key) {
        return get_slice(vm, range, key);
    }
    if !slice::is_index(vm, key) {
        return Err(slice::wrong_key(vm, key, "range"));
    }
    let mut index = vm.index(key)?;
    let &Range {
        start,
        step,
        length,
        ..
    } = vm.object(range)?;
    if is_negative(vm, index) {
        index = vm.binary(Operator::Add, index, length)?;
    }
    if is_negative(vm, index) || !vm.less(index, length)? {
        return Err(Raised::new(
            ErrorKind::IndexError,
            "range object index out of range",
        ));
    }
    let distance = vm.binary(Operator::Mul, index, step)?;
    vm.binary(Operator::Add, start, distance)
}

/// `range[start:stop:step]` is a range again.
#[allow(clippy::similar_names, reason = "these are the names in Python")]
fn get_slice(vm: &mut Vm, range: Value, key: Value) -> Result<Value, Raised> {
    let length = vm.object::<Range>(range)?.length;
    let [start, stop, step] = slice::long_indices(vm, key, length)?;
    let &Range {
        start: first,
        step: width,
        ..
    } = vm.object(range)?;
    // All of these are integers, so no other code runs.
    let number = |vm: &mut Vm, index| {
        let distance = vm.binary(Operator::Mul, index, width)?;
        vm.binary(Operator::Add, first, distance)
    };
    let (start, stop) = (number(vm, start)?, number(vm, stop)?);
    let step = vm.binary(Operator::Mul, step, width)?;
    new(vm, start, stop, step)
}

/// The next number of an iterator over a range, or `None` at the end.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let state = match *iterators::state(vm, iterator)? {
        IteratorState::Range { remaining: 0, .. } => return iterators::end(vm, iterator),
        IteratorState::Range {
            next,
            step,
            remaining,
        } => {
            let item = vm.int(next);
            let state = IteratorState::Range {
                // After the last item, this can be outside of 64 bits. Nobody reads it.
                next: next.wrapping_add(step),
                step,
                remaining: remaining.saturating_sub(1),
            };
            iterators::set_state(vm, iterator, state)?;
            return Ok(Some(item));
        }
        IteratorState::LongRange {
            next,
            step,
            remaining,
        } => (next, step, remaining),
        _ => return Ok(None),
    };
    let (next, step, remaining) = state;
    if !int::is_nonzero(vm, remaining) {
        return iterators::end(vm, iterator);
    }
    // These are exact integers, so no other code runs.
    let state = IteratorState::LongRange {
        next: vm.binary(Operator::Add, next, step)?,
        step,
        remaining: vm.binary(Operator::Sub, remaining, ONE)?,
    };
    iterators::set_state(vm, iterator, state)?;
    Ok(Some(next))
}
