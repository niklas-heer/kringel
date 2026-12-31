//! `range`.

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorState, Range, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::types::int::{self, IntRef};
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{Comparison, Operator, TypeSpec, UnaryOperator, iterators, methods, slice};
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
    missing: "__reversed__ count index start step stop",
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
    length.ok_or_else(|| {
        Raised::new(
            ErrorKind::OverflowError,
            "Python int too large to convert to C ssize_t",
        )
    })
}

/// Ranges have no order.
pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    let is_range = |value| vm.heap.get::<Range>(value).is_some();
    if !is_range(left) || !is_range(right) || !matches!(op, Comparison::Eq | Comparison::Ne) {
        return Ok(MaybeBool::NONE);
    }
    Err(Raised::not_supported("comparing a 'range'"))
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

pub fn hash(_vm: &mut Vm, _range: Value) -> Result<i64, Raised> {
    Err(Raised::not_supported("the hash of a 'range'"))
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

/// Computes the answer for an integer. Any other object is compared with each item.
pub fn contains(vm: &mut Vm, range: Value, item: Value) -> Result<bool, Raised> {
    if !matches!(vm.type_of(item), TypeId::INT | TypeId::BOOL) {
        return vm.contains_by_iteration(range, item);
    }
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
        return Ok(false);
    }
    let distance = vm.binary(Operator::Sub, item, start)?;
    let rest = vm.binary(Operator::Mod, distance, step)?;
    Ok(!int::is_nonzero(vm, rest))
}

pub fn get_item(vm: &mut Vm, range: Value, key: Value) -> Result<Value, Raised> {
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
