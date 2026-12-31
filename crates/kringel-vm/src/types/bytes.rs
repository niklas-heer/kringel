//! `bytes`.

use crate::error::Raised;
use crate::heap::{Bytes, IteratorState, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::protocol::avoid_minus_one;
use crate::types::slice::Sequence;
use crate::types::str::{TextBuilder, choose_quote, repr_with};
use crate::types::{Comparison, Operator, TypeSpec, iterators, methods, slice};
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
        &methods::MOD,
        &methods::RMOD,
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "source", "encoding", "errors"])
            .optional(3)
            .positional_only(1),
        |vm, args| {
            let class = args.class(vm, TypeId::BYTES)?;
            if (1..4).any(|index| args.get(vm, index).is_some()) {
                return Err(Raised::not_supported("converting a value to 'bytes'"));
            }
            let data = Box::default();
            Ok(vm.alloc_as(Bytes { data }, class))
        },
    )),
    can_be_base: true,
    missing: "__buffer__ __bytes__ __getnewargs__ capitalize center count decode endswith \
              expandtabs find fromhex hex index isalnum isalpha isascii isdigit islower isspace \
              istitle isupper join ljust lower lstrip maketrans partition removeprefix \
              removesuffix replace rfind rindex rjust rpartition rsplit rstrip split splitlines \
              startswith strip swapcase title translate upper zfill",
    ..TypeSpec::built_in(TypeId::BYTES)
};

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<Bytes>(value)?.data.len())
}

pub fn iter(vm: &Vm, bytes: Value) -> Result<Value, Raised> {
    let state = IteratorState::Bytes { bytes, index: 0 };
    Ok(vm.heap.alloc_iterator(state))
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    let bytes = |value| vm.heap.get::<Bytes>(value);
    let (Some(left), Some(right)) = (bytes(left), bytes(right)) else {
        return Ok(MaybeBool::NONE);
    };
    Ok(MaybeBool::some(op.accepts(left.data.cmp(&right.data))))
}

/// Returns [`MaybeValue::NONE`] where `CPython` does not support the operands either.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let is_own = |vm: &Vm, value| vm.heap.get::<Bytes>(value).is_some();
    let is_known = match op {
        Operator::Add => is_own(vm, left) && is_own(vm, right),
        Operator::Mul if is_own(vm, left) => vm.repeat_count(right)?.is_some(),
        Operator::Mul if is_own(vm, right) => vm.repeat_count(left)?.is_some(),
        _ => false,
    };
    if !is_known {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("calculating with 'bytes'"))
}

/// The FNV-1a hash, which is the same in every run.
pub fn hash(vm: &mut Vm, value: Value) -> Result<i64, Raised> {
    let data = &vm.object::<Bytes>(value)?.data;
    let hash = data.iter().fold(0xCBF2_9CE4_8422_2325_u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
    });
    Ok(avoid_minus_one(hash.cast_signed()))
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    let data = &vm.object::<Bytes>(value)?.data;
    let quote = choose_quote(data);
    text.push(vm, "b")?;
    text.push_char(vm, quote)?;
    for &byte in data {
        let character = char::from(byte);
        match byte {
            b'\n' => text.push(vm, "\\n")?,
            b'\r' => text.push(vm, "\\r")?,
            b'\t' => text.push(vm, "\\t")?,
            b'\\' => text.push(vm, "\\\\")?,
            b' '..=b'~' => {
                if character == quote {
                    text.push(vm, "\\")?;
                }
                text.push_char(vm, character)?;
            }
            _ => text.push(vm, &format!("\\x{byte:02x}"))?,
        }
    }
    text.push_char(vm, quote)
}

/// Searches for a part, or for one byte that is given as an integer.
pub fn contains(vm: &mut Vm, bytes: Value, part: Value) -> Result<bool, Raised> {
    if slice::is_index(vm, part) {
        let byte = vm.index_clamped(part)?;
        let byte =
            u8::try_from(byte).map_err(|_| Raised::value_error("byte must be in range(0, 256)"))?;
        return Ok(vm.object::<Bytes>(bytes)?.data.contains(&byte));
    }
    let Some(part) = vm.heap.get::<Bytes>(part) else {
        let name = vm.type_name(part);
        return Err(Raised::type_error(format!(
            "a bytes-like object is required, not '{name}'"
        )));
    };
    let data = &vm.object::<Bytes>(bytes)?.data;
    if part.data.is_empty() {
        return Ok(true);
    }
    let mut windows = data.windows(part.data.len());
    Ok(windows.any(|window| *window == *part.data))
}

const READ: Sequence = Sequence {
    kind: "byte",
    out_of_range: "index out of range",
    len,
};

pub fn get_item(vm: &mut Vm, bytes: Value, key: Value) -> Result<Value, Raised> {
    let position = slice::item_position(vm, bytes, key, &READ)?;
    let byte = vm.object::<Bytes>(bytes)?.data.get(position);
    Ok(Value::from_i32(byte.copied().unwrap_or(0).into()))
}

/// The next byte of an iterator over `bytes` as an integer, or `None` at the end.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::Bytes { bytes, index } = iterators::state(vm, iterator)? else {
        return Ok(None);
    };
    let Some(&byte) = vm.object::<Bytes>(bytes)?.data.get(index) else {
        return iterators::end(vm, iterator);
    };
    let index = index.saturating_add(1);
    iterators::set_state(vm, iterator, IteratorState::Bytes { bytes, index })?;
    Ok(Some(Value::from_i32(byte.into())))
}
