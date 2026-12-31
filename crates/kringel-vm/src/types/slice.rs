//! `slice`, and the positions in all sequences.

use std::cmp::Ordering;
use std::ops::Range;

use crate::error::{ErrorKind, Raised};
use crate::heap::{Slice, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::types::int::{self, IntRef};
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{Comparison, Operator, PropertySpec, Special, TypeSpec, list, methods, tuple};
use crate::value::{MaybeBool, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &methods::REPR,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::HASH,
        &NativeSpec::new(
            "indices",
            Parameters::positional(&["self", "length"]),
            indices_method,
        ),
    ],
    properties: &[
        PropertySpec::new(
            "start",
            |vm, args| part(vm, args, |slice| slice.start),
            Some(read_only),
        ),
        PropertySpec::new(
            "stop",
            |vm, args| part(vm, args, |slice| slice.stop),
            Some(read_only),
        ),
        PropertySpec::new(
            "step",
            |vm, args| part(vm, args, |slice| slice.step),
            Some(read_only),
        ),
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "start", "stop", "step"]).optional(2),
        |vm, args| {
            args.class(vm, TypeId::SLICE)?;
            let first = args.required(vm, 1);
            let step = args.get(vm, 3).unwrap_or(Value::NONE);
            // A single argument is the end.
            let Some(stop) = args.get(vm, 2) else {
                return Ok(new(vm, Value::NONE, first, step));
            };
            Ok(new(vm, first, stop, step))
        },
    )),
    ..TypeSpec::built_in(TypeId::SLICE)
};

/// Creates a slice. Missing parts are `None`.
#[allow(clippy::similar_names, reason = "these are the names in Python")]
pub fn new(vm: &Vm, start: Value, stop: Value, step: Value) -> Value {
    vm.heap.alloc(Slice { start, stop, step })
}

/// Without a setter, the message would be another one than in `CPython`.
pub fn read_only(_: &mut Vm, _: Args) -> Result<Value, Raised> {
    Err(Raised::attribute_error("readonly attribute"))
}

fn part(vm: &Vm, args: Args, read: fn(&Slice) -> Value) -> Result<Value, Raised> {
    vm.object::<Slice>(args.receiver(vm)).map(read)
}

/// `slice.indices(length)`
fn indices_method(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let length = vm.index(args.required(vm, 1))?;
    if is_negative(vm, length) {
        return Err(Raised::value_error("length should not be negative"));
    }
    let parts = long_indices(vm, args.receiver(vm), length)?;
    vm.heap.alloc_tuple(&parts)
}

#[inline]
pub fn is_slice(vm: &Vm, key: Value) -> bool {
    vm.heap.get::<Slice>(key).is_some()
}

/// Whether a value can be an index: an integer or an object with `__index__`.
pub fn is_index(vm: &Vm, key: Value) -> bool {
    vm.as_int(key).is_some() || vm.has_special(key, Special::Index)
}

/// What [`item_position`] needs to know about a type.
pub struct Sequence {
    /// The word for the type in messages about wrong keys, such as `list` or `byte`.
    pub kind: &'static str,
    /// The message of the `IndexError`.
    pub out_of_range: &'static str,
    pub len: fn(&Vm, Value) -> Result<usize, Raised>,
}

/// The position of the item `sequence[key]`. A negative key counts from the end.
///
/// Handle slices before this. The position is right when this returns, but `__index__` can
/// run Python code that changes a list, so get the items after this.
pub fn item_position(
    vm: &mut Vm,
    sequence: Value,
    key: Value,
    about: &Sequence,
) -> Result<usize, Raised> {
    if !is_index(vm, key) {
        return Err(wrong_key(vm, key, about.kind));
    }
    let index = vm.index_or(key, ErrorKind::IndexError)?;
    let length = (about.len)(vm, sequence)?;
    let position = if index < 0 {
        length.checked_sub(index.unsigned_abs())
    } else {
        Some(index.unsigned_abs())
    };
    position
        .filter(|&position| position < length)
        .ok_or_else(|| Raised::new(ErrorKind::IndexError, about.out_of_range))
}

/// The error for a key that is no index.
#[cold]
pub fn wrong_key(vm: &Vm, key: Value, kind: &str) -> Raised {
    if is_slice(vm, key) {
        return Raised::not_supported("a slice of a sequence");
    }
    let name = vm.type_name(key);
    Raised::type_error(if kind == "string" {
        format!("string indices must be integers, not '{name}'")
    } else {
        format!("{kind} indices must be integers or slices, not {name}")
    })
}

/// The parts of a slice before anybody knows the length of the sequence.
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    start: i64,
    stop: i64,
    step: i64,
}

/// The items that a slice chooses from a sequence with a certain length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Indices {
    /// The position of the first item. Without items, it is where an assignment inserts
    /// the new ones, or -1 for an empty sequence and a negative step.
    pub start: isize,
    pub step: isize,
    pub count: usize,
}

impl Indices {
    /// The positions of the items, in the order of the slice.
    pub fn positions(self) -> impl Iterator<Item = usize> {
        (0..self.count).scan(self.start, move |next, _| {
            let position = usize::try_from(*next).ok()?;
            // After the last item, nobody reads the result.
            *next = next.wrapping_add(self.step);
            Some(position)
        })
    }

    /// The items at these positions, in the order of the slice.
    pub fn copy(self, vm: &Vm, items: &[Value]) -> Result<Vec<Value>, Raised> {
        let mut copy = list::vec_for(vm, self.count)?;
        if self.step == 1 {
            let part = self.range().and_then(|range| items.get(range));
            copy.extend_from_slice(part.unwrap_or_default());
        } else {
            let part = self.positions().map_while(|index| items.get(index));
            copy.extend(part.copied());
        }
        Ok(copy)
    }

    /// The positions of a slice with the step 1.
    pub fn range(self) -> Option<Range<usize>> {
        let start = usize::try_from(self.start).ok()?;
        Some(start..start.checked_add(self.count)?)
    }
}

/// Reads a slice for a sequence whose length no Python code can change.
///
/// `__index__` of the parts can run Python code. For a list, call [`bounds`] first and give
/// [`Bounds::indices`] the length that the list has after it.
pub fn indices(vm: &mut Vm, slice: Value, length: usize) -> Result<Indices, Raised> {
    Ok(bounds(vm, slice)?.indices(length))
}

/// Reads the parts of a slice. The errors are those of `CPython`.
#[allow(clippy::similar_names, reason = "these are the names in Python")]
pub fn bounds(vm: &mut Vm, slice: Value) -> Result<Bounds, Raised> {
    let &Slice { start, stop, step } = vm.object(slice)?;
    let step = bound(vm, Some(step), 1)?;
    if step == 0 {
        return Err(zero_step());
    }
    let (first, last) = if step < 0 {
        (i64::MAX, i64::MIN)
    } else {
        (0, i64::MAX)
    };
    Ok(Bounds {
        start: bound(vm, Some(start), first)?,
        stop: bound(vm, Some(stop), last)?,
        // The opposite number must exist.
        step: step.max(-i64::MAX),
    })
}

impl Bounds {
    #[allow(clippy::similar_names, reason = "these are the names in Python")]
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "the numbers have 64 bits and cannot overflow 128 bits, and the step is not 0"
    )]
    pub fn indices(self, length: usize) -> Indices {
        let length = i128::try_from(length).unwrap_or(i128::MAX);
        let step = i128::from(self.step);
        // Backwards, a slice can end before the first item.
        let (lowest, highest) = if step < 0 {
            (-1, length - 1)
        } else {
            (0, length)
        };
        let inside = |bound: i64| {
            let bound = i128::from(bound);
            let bound = if bound < 0 { bound + length } else { bound };
            bound.clamp(lowest, highest)
        };
        let (start, stop) = (inside(self.start), inside(self.stop));
        let distance = if step < 0 { start - stop } else { stop - start };
        let count = if distance > 0 {
            (distance - 1) / step.abs() + 1
        } else {
            0
        };
        // All of these are inside of the sequence or next to it, except for the step.
        Indices {
            start: isize::try_from(start).unwrap_or(isize::MAX),
            step: isize::try_from(self.step).unwrap_or(if step < 0 {
                -isize::MAX
            } else {
                isize::MAX
            }),
            count: usize::try_from(count).unwrap_or(usize::MAX),
        }
    }
}

/// The start, the stop and the step of a slice for a sequence that can have any number of
/// items. All of these are exact integers, and so is `length`.
#[allow(clippy::similar_names, reason = "these are the names in Python")]
pub fn long_indices(vm: &mut Vm, slice: Value, length: Value) -> Result<[Value; 3], Raised> {
    const MINUS_ONE: Value = Value::from_i32(-1);

    let &Slice { start, stop, step } = vm.object(slice)?;
    let step = long_bound(vm, step)?.unwrap_or(Value::from_i32(1));
    if !int::is_nonzero(vm, step) {
        return Err(zero_step());
    }
    // From here on, only `long_bound` runs other code.
    let is_descending = is_negative(vm, step);
    let (lowest, highest) = if is_descending {
        (MINUS_ONE, vm.binary(Operator::Add, length, MINUS_ONE)?)
    } else {
        (Value::from_i32(0), length)
    };
    let inside = |vm: &mut Vm, bound: Value, missing: Value| {
        let Some(mut bound) = long_bound(vm, bound)? else {
            return Ok(missing);
        };
        if is_negative(vm, bound) {
            bound = vm.binary(Operator::Add, bound, length)?;
            return Ok(if vm.less(bound, lowest)? {
                lowest
            } else {
                bound
            });
        }
        Ok(if vm.less(highest, bound)? {
            highest
        } else {
            bound
        })
    };
    let (first, last) = if is_descending {
        (highest, lowest)
    } else {
        (lowest, highest)
    };
    let start = inside(vm, start, first)?;
    let stop = inside(vm, stop, last)?;
    Ok([start, stop, step])
}

/// Reads one part of a slice. `None` stays `None`.
fn long_bound(vm: &mut Vm, value: Value) -> Result<Option<Value>, Raised> {
    if value == Value::NONE {
        return Ok(None);
    }
    if !is_index(vm, value) {
        return Err(Raised::type_error(
            "slice indices must be integers or None or have an __index__ method",
        ));
    }
    vm.index(value).map(Some)
}

fn is_negative(vm: &Vm, number: Value) -> bool {
    vm.as_int(number).is_some_and(IntRef::is_negative)
}

#[cold]
fn zero_step() -> Raised {
    Raised::value_error("slice step cannot be zero")
}

/// Reads one end of a range of positions, as in `a[start:stop]` and `text.find(part, start,
/// stop)`. `None` and a missing argument give `missing`. A number that is too large becomes
/// the largest or the smallest one.
pub fn bound(vm: &mut Vm, value: Option<Value>, missing: i64) -> Result<i64, Raised> {
    match value {
        None | Some(Value::NONE) => Ok(missing),
        Some(value) => vm.index_clamped(value),
    }
}

/// The part of a sequence in which `find`, `count`, `startswith` and similar methods
/// search. The result is `None` if it starts after its end. Not even an empty text is there
/// then, although it is in an empty part.
pub fn search_range(
    vm: &mut Vm,
    start: Option<Value>,
    end: Option<Value>,
    length: usize,
) -> Result<Option<Range<usize>>, Raised> {
    let start = bound(vm, start, 0)?;
    let end = bound(vm, end, i64::MAX)?;
    let start = from_front(start, length);
    let end = from_front(end, length).min(length);
    Ok((start <= end).then_some(start..end))
}

/// Turns a bound that can count from the end into one that counts from the front. It can be
/// after the end.
pub fn from_front(bound: i64, length: usize) -> usize {
    let distance = usize::try_from(bound.unsigned_abs()).unwrap_or(usize::MAX);
    if bound < 0 {
        length.saturating_sub(distance)
    } else {
        distance
    }
}

/// How often `sequence * count` copies the sequence. A negative count gives 0, and so does an
/// empty sequence.
///
/// This checks the size of the result, which has `length` items and `bytes` bytes for each
/// copy. A result with too many items is an `OverflowError` with the message `too_long`.
/// Lists and tuples have no such message and raise `MemoryError`.
pub fn repetitions(
    vm: &Vm,
    (length, bytes): (usize, usize),
    count: isize,
    too_long: Option<&'static str>,
) -> Result<usize, Raised> {
    let count = usize::try_from(count).unwrap_or(0);
    if length == 0 {
        return Ok(0);
    }
    let items = length.checked_mul(count);
    if items.is_none_or(|items| isize::try_from(items).is_err()) {
        return Err(too_long.map_or_else(Raised::memory_error, |message| {
            Raised::new(ErrorKind::OverflowError, message)
        }));
    }
    vm.reserve(bytes.saturating_mul(count))?;
    Ok(count)
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    if !(is_slice(vm, left) && is_slice(vm, right)) {
        return Ok(MaybeBool::NONE);
    }
    if left == right {
        return Ok(MaybeBool::some(op.accepts(Ordering::Equal)));
    }
    // `CPython` compares two tuples as well.
    let (left, right) = (parts(vm, left)?, parts(vm, right)?);
    let (left, right) = (vm.heap.alloc_tuple(&left)?, vm.heap.alloc_tuple(&right)?);
    tuple::compare(vm, op, left, right)
}

fn parts(vm: &Vm, slice: Value) -> Result<[Value; 3], Raised> {
    let slice = vm.object::<Slice>(slice)?;
    Ok([slice.start, slice.stop, slice.step])
}

pub fn hash(vm: &mut Vm, slice: Value) -> Result<i64, Raised> {
    let mut mixer = tuple::Mixer::new();
    for part in parts(vm, slice)? {
        mixer.add(vm.hash(part)?);
    }
    Ok(mixer.finish())
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, slice: Value) -> Result<(), Raised> {
    let &Slice { start, stop, step } = vm.object(slice)?;
    text.push(vm, "slice(")?;
    text.push_repr(vm, start)?;
    text.push(vm, ", ")?;
    text.push_repr(vm, stop)?;
    text.push(vm, ", ")?;
    text.push_repr(vm, step)?;
    text.push(vm, ")")
}
