//! `slice`, and the indexes of all sequences.

use crate::error::{ErrorKind, Raised};
use crate::heap::{Slice, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::types::str::TextBuilder;
use crate::types::{Comparison, Special, TypeSpec, methods};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        methods::REPR,
        methods::EQ,
        methods::NE,
        methods::LT,
        methods::LE,
        methods::GT,
        methods::GE,
        methods::HASH,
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

/// Whether a value can be an index: an integer or an object with `__index__`.
pub fn is_index(vm: &Vm, key: Value) -> bool {
    vm.as_int(key).is_some() || vm.special(key, Special::Index) != Value::UNSET
}

/// Reads the index of one item. It can be negative or too large, see [`position`].
///
/// `kind` is the word for the sequence in messages. The caller handles slices before this,
/// once it supports them. `__index__` can run Python code that changes a list, so look at
/// the length after this.
pub fn item_index(vm: &mut Vm, key: Value, kind: &str) -> Result<isize, Raised> {
    if !is_index(vm, key) {
        if vm.heap.get::<Slice>(key).is_some() {
            return Err(Raised::not_supported("a slice of a sequence"));
        }
        let name = vm.type_name(key);
        return Err(Raised::type_error(if kind == "string" {
            format!("string indices must be integers, not '{name}'")
        } else {
            format!("{kind} indices must be integers or slices, not {name}")
        }));
    }
    vm.index_or(key, ErrorKind::IndexError)
}

/// The position of an item, or `None` if the index is outside of the sequence. A negative
/// index counts from the end.
pub fn position(index: isize, length: usize) -> Option<usize> {
    let position = match usize::try_from(index) {
        Ok(index) => index,
        Err(_) => length.checked_sub(index.unsigned_abs())?,
    };
    (position < length).then_some(position)
}

pub fn compare(
    vm: &mut Vm,
    _op: Comparison,
    left: Value,
    right: Value,
) -> Result<Option<bool>, Raised> {
    if !(vm.heap.get::<Slice>(left).is_some() && vm.heap.get::<Slice>(right).is_some()) {
        return Ok(None);
    }
    Err(Raised::not_supported("comparing a 'slice'"))
}

pub fn hash(_vm: &mut Vm, _slice: Value) -> Result<i64, Raised> {
    Err(Raised::not_supported("the hash of a 'slice'"))
}

pub fn repr(vm: &mut Vm, slice: Value) -> Result<Value, Raised> {
    let &Slice { start, stop, step } = vm.object(slice)?;
    let mut text = TextBuilder::new();
    text.push(vm, "slice(")?;
    text.push_repr(vm, start)?;
    text.push(vm, ", ")?;
    text.push_repr(vm, stop)?;
    text.push(vm, ", ")?;
    text.push_repr(vm, step)?;
    text.push(vm, ")")?;
    text.finish(vm)
}
