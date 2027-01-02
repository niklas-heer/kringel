//! `bytes`.

use std::ops::Range;

use crate::error::{ErrorKind, Raised};
use crate::heap::{Bytes, IteratorState, Slice, Type, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::protocol::avoid_minus_one;
use crate::types::int::IntRef;
use crate::types::slice::Sequence;
use crate::types::str::characters::is_space_byte;
use crate::types::str::search::{MatchOffsets, find_byte};
use crate::types::str::{TextBuilder, choose_quote, encoding, repr_with};
use crate::types::{Comparison, Operator, Special, TypeSpec, iterators, list, methods, slice};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

/// How many bytes a quick loop handles between two checks for a request to stop.
const PART: usize = 4096;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        // Without this, `str` would call the `__repr__` of a subclass.
        &NativeSpec::new("__str__", Parameters::SELF, |vm, args| {
            repr(vm, args.receiver(vm))
        }),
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
        &NativeSpec::new(
            "decode",
            Parameters::positional(&["self", "encoding", "errors"])
                .optional(2)
                .positional_only(1),
            decode,
        ),
        &NativeSpec::new("endswith", AFFIX, |vm, args| {
            has_affix(vm, args, "endswith", <[u8]>::ends_with)
        }),
        &NativeSpec::new(
            "find",
            Parameters::positional(&["self", "sub", "start", "end"]).optional(2),
            find,
        ),
        &NativeSpec::new(
            "hex",
            Parameters::positional(&["self", "sep", "bytes_per_sep"])
                .optional(2)
                .positional_only(1),
            hex,
        ),
        &NativeSpec::new(
            "join",
            Parameters::positional(&["self", "iterable_of_bytes"]),
            join,
        ),
        &NativeSpec::new(
            "replace",
            Parameters::positional(&["self", "old", "new", "count"]).optional(1),
            replace,
        ),
        &NativeSpec::new(
            "split",
            Parameters::positional(&["self", "sep", "maxsplit"])
                .optional(2)
                .positional_only(1),
            split,
        ),
        &NativeSpec::new("startswith", AFFIX, |vm, args| {
            has_affix(vm, args, "startswith", <[u8]>::starts_with)
        }),
        &NativeSpec::new(
            "strip",
            Parameters::positional(&["self", "bytes"]).optional(1),
            strip,
        ),
    ],
    class_methods: &[NativeSpec::new(
        "fromhex",
        Parameters::positional(&["cls", "string"]),
        from_hex,
    )],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "source", "encoding", "errors"])
            .optional(3)
            .positional_only(1),
        create,
    )),
    can_be_base: true,
    missing: "__buffer__ __bytes__ __getnewargs__ capitalize center count expandtabs index \
              isalnum isalpha isascii isdigit islower isspace istitle isupper ljust lower lstrip \
              maketrans partition removeprefix removesuffix rfind rindex rjust rpartition rsplit \
              rstrip splitlines swapcase title translate upper zfill",
    ..TypeSpec::built_in(TypeId::BYTES)
};

const AFFIX: Parameters = Parameters::positional(&["self", "affix", "start", "end"]).optional(2);

/// Creates exact `bytes`. Get large vectors with [`with_capacity`].
pub fn try_new(vm: &Vm, data: Vec<u8>) -> Result<Value, Raised> {
    let data = data.into_boxed_slice();
    vm.heap.try_alloc(Bytes { data })
}

/// An empty vector with room for `size` bytes, or a `MemoryError`.
pub fn with_capacity(vm: &Vm, size: usize) -> Result<Vec<u8>, Raised> {
    vm.reserve(size)?;
    let mut data = Vec::new();
    data.try_reserve_exact(size)
        .map_err(|_| Raised::memory_error())?;
    Ok(data)
}

fn copy(vm: &Vm, part: &[u8]) -> Result<Value, Raised> {
    let mut data = with_capacity(vm, part.len())?;
    data.extend_from_slice(part);
    try_new(vm, data)
}

/// Returns `value` itself when it is an exact `bytes`, or a plain `bytes` copy for a subclass.
fn unchanged(vm: &Vm, value: Value) -> Result<Value, Raised> {
    if vm.type_of(value) == TypeId::BYTES {
        return Ok(value);
    }
    copy(vm, data_of(vm, value)?)
}

/// The data of `bytes` or of a subclass, or the error of most methods.
fn data_of(vm: &Vm, value: Value) -> Result<&[u8], Raised> {
    let bytes = vm.heap.get::<Bytes>(value);
    bytes.map(|bytes| &*bytes.data).ok_or_else(|| {
        let name = vm.type_name(value);
        Raised::type_error(format!("a bytes-like object is required, not '{name}'"))
    })
}

/// Reads an argument that must be a `str` if it is there. `parameter` is the name in the
/// error message, which functions with a single argument leave out.
pub fn text_argument<'vm>(
    vm: &'vm Vm,
    function: &str,
    parameter: Option<&str>,
    value: Option<Value>,
) -> Result<Option<&'vm str>, Raised> {
    let Some(value) = value else {
        return Ok(None);
    };
    if let Some(text) = vm.heap.str(value) {
        return Ok(Some(text.as_str()));
    }
    let name = vm.name_of_argument(value);
    let parameter = parameter.map_or_else(String::new, |parameter| format!(" '{parameter}'"));
    Err(Raised::type_error(format!(
        "{function}() argument{parameter} must be str, not {name}"
    )))
}

/// Reads the name of an encoding or of what to do with errors.
fn codec_argument<'vm>(
    vm: &'vm Vm,
    function: &str,
    parameter: &str,
    value: Option<Value>,
) -> Result<Option<&'vm str>, Raised> {
    let name = text_argument(vm, function, Some(parameter), value)?;
    if name.is_some_and(|name| name.contains('\0')) {
        return Err(Raised::value_error("embedded null character"));
    }
    Ok(name)
}

/// Reads an argument that must fit into an `isize`, such as `count` of `replace`.
pub fn size_argument(vm: &mut Vm, value: Option<Value>) -> Result<Option<isize>, Raised> {
    let Some(value) = value else {
        return Ok(None);
    };
    let number = vm.index(value)?;
    let number = match vm.as_int(number) {
        Some(IntRef::Small(number)) => isize::try_from(number).ok(),
        _ => None,
    };
    number.map(Some).ok_or_else(|| {
        let message = "Python int too large to convert to C ssize_t";
        Raised::new(ErrorKind::OverflowError, message)
    })
}

/// How often `split` or `replace` changes something. A negative number means no limit.
fn limit_argument(vm: &mut Vm, value: Option<Value>) -> Result<usize, Raised> {
    let limit = size_argument(vm, value)?.unwrap_or(-1);
    Ok(usize::try_from(limit).unwrap_or(usize::MAX))
}

/// `bytes(source, encoding, errors)`
fn create(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::BYTES)?;
    let source = args.get(vm, 1);
    if args.get(vm, 2).is_some()
        && let Some(text) = source.and_then(|source| vm.heap.str(source))
    {
        vm.charge_items(text.char_len())?;
    }
    let encoding = codec_argument(vm, "bytes", "encoding", args.get(vm, 2))?;
    let errors = codec_argument(vm, "bytes", "errors", args.get(vm, 3))?;
    let text = source.and_then(|source| vm.heap.str(source));
    let bytes = match (source, text) {
        (Some(input), Some(_)) if encoding.is_some() => {
            encoding::encode(vm, input, encoding, errors)?
        }
        _ if encoding.is_some() => {
            return Err(Raised::type_error("encoding without a string argument"));
        }
        (_, None) if errors.is_some() => {
            return Err(Raised::type_error("errors without a string argument"));
        }
        (None, _) => try_new(vm, Vec::new())?,
        (Some(source), None) => from_source(vm, source)?,
        (Some(source), Some(_)) => match own_bytes(vm, source)? {
            Some(bytes) => bytes,
            None => return Err(Raised::type_error("string argument without an encoding")),
        },
    };
    if class == TypeId::BYTES {
        return Ok(bytes);
    }
    let data = data_of(vm, bytes)?;
    let mut copy = with_capacity(vm, data.len())?;
    copy.extend_from_slice(data);
    let data = copy.into_boxed_slice();
    vm.try_alloc_as(Bytes { data }, class)
}

/// The result of `value.__bytes__()`, or `None` without this method.
fn own_bytes(vm: &mut Vm, value: Value) -> Result<Option<Value>, Raised> {
    let Some(bytes) = vm.call_special(value, Special::Bytes, &[])?.into_option() else {
        return Ok(None);
    };
    if vm.heap.get::<Bytes>(bytes).is_none() {
        let name = vm.type_name(bytes);
        return Err(Raised::type_error(format!(
            "__bytes__ returned non-bytes (type {name})"
        )));
    }
    Ok(Some(bytes))
}

/// `bytes(source)` for everything except text. A number is a length here.
fn from_source(vm: &mut Vm, source: Value) -> Result<Value, Raised> {
    if vm.has_special(source, Special::Bytes) || !slice::is_index(vm, source) {
        return from_object(vm, source);
    }
    let size = match vm.index_or(source, ErrorKind::OverflowError) {
        Ok(size) => size,
        // `CPython` tries to iterate then.
        Err(raised) if vm.is_error(&raised, ErrorKind::TypeError) => {
            return from_object(vm, source);
        }
        Err(raised) => return Err(raised),
    };
    let size = usize::try_from(size).map_err(|_| Raised::value_error("negative count"))?;
    vm.reserve(size)?;
    vm.charge_items(size)?;
    let mut data = with_capacity(vm, size)?;
    data.resize(size, 0);
    try_new(vm, data)
}

/// The bytes of an object that is a kind of `bytes` or an iterable of numbers.
///
/// **A collection can happen inside.** The object must be a root.
pub fn from_object(vm: &mut Vm, object: Value) -> Result<Value, Raised> {
    vm.can_collect(&[object]);
    if vm.heap.get_exact::<Bytes>(object).is_some() {
        return Ok(object);
    }
    if let Some(bytes) = own_bytes(vm, object)? {
        return Ok(bytes);
    }
    if let Some(bytes) = vm.heap.get::<Bytes>(object) {
        return copy(vm, &bytes.data);
    }
    let iterator = if vm.heap.str(object).is_some() {
        None
    } else {
        // CPython also replaces a `TypeError` from `__iter__`.
        match vm.iter(object) {
            Ok(iterator) => Some(iterator),
            Err(error) if vm.is_error(&error, ErrorKind::TypeError) => None,
            Err(error) => return Err(error),
        }
    };
    let Some(iterator) = iterator else {
        let name = vm.type_name(object);
        return Err(Raised::type_error(format!(
            "cannot convert '{name}' object to bytes"
        )));
    };
    vm.with_roots(&[iterator], |vm| {
        list::ask_for_length(vm, object, 1)?;
        let mut data = Vec::new();
        loop {
            vm.check_stop()?;
            vm.maybe_collect();
            let Some(item) = vm.next_in_registers(iterator)?.into_option() else {
                return try_new(vm, data);
            };
            let number = vm.index(item)?;
            let byte = match vm.as_int(number) {
                Some(IntRef::Small(number)) => u8::try_from(number).ok(),
                _ => None,
            };
            let byte = byte.ok_or_else(|| Raised::value_error("bytes must be in range(0, 256)"))?;
            if data.len() == data.capacity() {
                vm.reserve(data.len().saturating_add(1))?;
                data.try_reserve(1).map_err(|_| Raised::memory_error())?;
            }
            data.push(byte);
        }
    })
}

/// `bytes.decode(encoding='utf-8', errors='strict')`
fn decode(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    vm.charge_items(len(vm, args.receiver(vm))?)?;
    let encoding = codec_argument(vm, "decode", "encoding", args.get(vm, 1))?;
    let errors = codec_argument(vm, "decode", "errors", args.get(vm, 2))?;
    encoding::decode(vm, args.receiver(vm), encoding, errors)
}

/// `bytes.startswith` and `bytes.endswith`, which also take a tuple.
fn has_affix(
    vm: &mut Vm,
    args: Args,
    name: &str,
    test: fn(&[u8], &[u8]) -> bool,
) -> Result<Value, Raised> {
    let length = len(vm, args.receiver(vm))?;
    let range = slice::search_range(vm, args.get(vm, 2), args.get(vm, 3), length)?;
    let affix = args.required(vm, 1);
    // Outside of the data, not even an empty text is found.
    let data = data_of(vm, args.receiver(vm))?;
    let part = range.and_then(|range| data.get(range));
    let is_found = |affix: &[u8]| part.is_some_and(|part| test(part, affix));
    if let Some(affixes) = vm.tuple(affix) {
        for (index, &affix) in affixes.iter().enumerate() {
            vm.check_stop()?;
            if is_found(data_of(vm, affix)?) {
                vm.charge_items(index.saturating_add(1))?;
                return Ok(Value::TRUE);
            }
        }
        vm.charge_items(affixes.len())?;
        return Ok(Value::FALSE);
    }
    let Some(affix) = vm.heap.get::<Bytes>(affix) else {
        let given = vm.type_name(affix);
        return Err(Raised::type_error(format!(
            "{name} first arg must be bytes or a tuple of bytes, not {given}"
        )));
    };
    Ok(Value::bool(is_found(&affix.data)))
}

/// `bytes.find(sub, start, end)`
fn find(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let length = len(vm, args.receiver(vm))?;
    let range = slice::search_range(vm, args.get(vm, 2), args.get(vm, 3), length)?;
    let part = args.required(vm, 1);
    let byte = byte_argument(vm, part)?;
    if byte.is_none() && vm.heap.get::<Bytes>(part).is_none() {
        let name = vm.type_name(part);
        return Err(Raised::type_error(format!(
            "argument should be integer or bytes-like object, not '{name}'"
        )));
    }
    let position = match range {
        Some(range) => position_of(vm, args.receiver(vm), part, byte, range)?,
        None => None,
    };
    if position.is_some() {
        vm.charge_step()?;
    }
    position.map_or(Ok(Value::from_i32(-1)), |position| vm.try_int(position))
}

/// Reads one byte that is given as an integer. Returns `None` for other types.
fn byte_argument(vm: &mut Vm, value: Value) -> Result<Option<u8>, Raised> {
    if !slice::is_index(vm, value) {
        return Ok(None);
    }
    let byte = u8::try_from(vm.index_clamped(value)?);
    byte.map(Some)
        .map_err(|_| Raised::value_error("byte must be in range(0, 256)"))
}

/// Charge each rejected candidate here. The caller charges a match as
/// either a found position or a piece of a split.
fn position_of(
    vm: &mut Vm,
    value: Value,
    part: Value,
    byte: Option<u8>,
    range: Range<usize>,
) -> Result<Option<usize>, Raised> {
    let Range { mut start, end } = range;
    loop {
        vm.check_stop()?;
        let part = match &byte {
            Some(byte) => std::slice::from_ref(byte),
            None => data_of(vm, part)?,
        };
        let Some(first) = part.first() else {
            return Ok(Some(start));
        };
        let rest = data_of(vm, value)?.get(start..end).unwrap_or_default();
        let Some(skipped) = rest.iter().position(|byte| byte == first) else {
            return Ok(None);
        };
        let rest = rest.get(skipped..).unwrap_or_default();
        if rest.len() < part.len() {
            return Ok(None);
        }
        start = start.saturating_add(skipped);
        if rest.starts_with(part) {
            return Ok(Some(start));
        }
        vm.charge_step()?;
        start = start.saturating_add(1);
    }
}

/// `bytes.split(sep=None, maxsplit=-1)`
fn split(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let mut limit = limit_argument(vm, args.get(vm, 2))?;
    let separator = args
        .get(vm, 1)
        .filter(|&separator| separator != Value::NONE);
    if let Some(separator) = separator
        && data_of(vm, separator)?.is_empty()
    {
        return Err(Raised::value_error("empty separator"));
    }
    let result = list::try_new(vm, Vec::new())?;
    let mut start = 0_usize;
    loop {
        vm.check_stop()?;
        let data = data_of(vm, args.receiver(vm))?;
        // The end of the next piece, and the start of the rest.
        let (end, next) = if let Some(separator) = separator {
            let end = data.len();
            let size = data_of(vm, separator)?.len();
            let position = if limit == 0 {
                None
            } else {
                position_of(vm, args.receiver(vm), separator, None, start..end)?
            };
            position.map_or((end, None), |position| {
                (position, Some(position.saturating_add(size)))
            })
        } else {
            let rest = data.get(start..).unwrap_or_default();
            let Some(spaces) = rest.iter().position(|&byte| !is_space_byte(byte)) else {
                return Ok(result);
            };
            start = start.saturating_add(spaces);
            let rest = rest.get(spaces..).unwrap_or_default();
            let length = if limit == 0 {
                None
            } else {
                rest.iter().position(|&byte| is_space_byte(byte))
            };
            let end = length.map(|length| start.saturating_add(length));
            (end.unwrap_or(data.len()), end)
        };
        vm.charge_step()?;
        let data = data_of(vm, args.receiver(vm))?;
        let piece = copy(vm, data.get(start..end).unwrap_or_default())?;
        list::append(vm, result, piece)?;
        let Some(next) = next else {
            return Ok(result);
        };
        start = next;
        limit = limit.saturating_sub(1);
    }
}

/// `separator.join(iterable)`
fn join(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let iterable = args.required(vm, 1);
    let items = if let Some(items) = list::exact_items(vm, iterable) {
        vm.charge_items(items.len())?;
        iterable
    } else {
        // The list must not ask `iterable` for its length.
        let iterator = vm.iter(iterable).map_err(|raised| {
            if vm.is_error(&raised, ErrorKind::TypeError) {
                return Raised::type_error("can only join an iterable");
            }
            raised
        })?;
        vm.with_roots(&[iterator], |vm| vm.list_from(iterator))?
    };
    let items = list::exact_items(vm, items).unwrap_or_default();
    let separator = data_of(vm, args.receiver(vm))?;
    let mut size = separator
        .len()
        .saturating_mul(items.len().saturating_sub(1));
    for (index, &item) in items.iter().enumerate() {
        vm.check_stop()?;
        let Some(item) = vm.heap.get::<Bytes>(item) else {
            let name = vm.type_name(item);
            return Err(Raised::type_error(format!(
                "sequence item {index}: expected a bytes-like object, {name} found"
            )));
        };
        size = size.saturating_add(item.data.len());
    }
    let mut data = with_capacity(vm, size)?;
    for (index, &item) in items.iter().enumerate() {
        vm.check_stop()?;
        if index > 0 {
            data.extend_from_slice(separator);
        }
        data.extend_from_slice(data_of(vm, item)?);
    }
    try_new(vm, data)
}

/// Finds up to `limit` non-overlapping occurrences of non-empty `old` in a single pass.
fn collect_byte_matches(
    vm: &Vm,
    data: &[u8],
    old: &[u8],
    limit: usize,
) -> Result<MatchOffsets, Raised> {
    let mut offsets = MatchOffsets::new();
    let Some(&first) = old.first() else {
        return Ok(offsets);
    };
    let mut pos = 0_usize;
    let mut until_check: u32 = 256;
    if old.len() == 1 {
        while offsets.len() < limit {
            let rest = data.get(pos..).unwrap_or_default();
            let Some(skipped) = find_byte(rest, first) else {
                break;
            };
            let at = pos.saturating_add(skipped);
            offsets.push(vm, at)?;
            pos = at.saturating_add(1);
            until_check = until_check.saturating_sub(1);
            if until_check == 0 {
                vm.check_stop()?;
                until_check = 256;
            }
        }
        return Ok(offsets);
    }
    while offsets.len() < limit {
        let rest = data.get(pos..).unwrap_or_default();
        if rest.len() < old.len() {
            break;
        }
        let Some(skipped) = find_byte(rest, first) else {
            break;
        };
        let at = pos.saturating_add(skipped);
        let tail = data.get(at..).unwrap_or_default();
        if tail.len() < old.len() {
            break;
        }
        if tail.starts_with(old) {
            offsets.push(vm, at)?;
            pos = at.saturating_add(old.len());
        } else {
            pos = at.saturating_add(1);
        }
        until_check = until_check.saturating_sub(1);
        if until_check == 0 {
            vm.check_stop()?;
            until_check = 256;
        }
    }
    Ok(offsets)
}

/// `bytes.replace(old, new, count=-1)`
fn replace(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let receiver = args.receiver(vm);
    let old_val = args.required(vm, 1);
    let new_val = args.required(vm, 2);
    let (data, old, replacement, limit) = if let Some(limit_val) = args.positional(vm, 3) {
        data_of(vm, old_val)?;
        data_of(vm, new_val)?;
        let limit = limit_argument(vm, Some(limit_val))?;
        (
            data_of(vm, receiver)?,
            data_of(vm, old_val)?,
            data_of(vm, new_val)?,
            limit,
        )
    } else {
        let old = data_of(vm, old_val)?;
        let replacement = data_of(vm, new_val)?;
        (data_of(vm, receiver)?, old, replacement, usize::MAX)
    };
    vm.check_stop()?;
    if limit == 0 {
        return unchanged(vm, receiver);
    }
    if old.is_empty() {
        if replacement.is_empty() {
            return unchanged(vm, receiver);
        }
        // An empty slice matches before each byte and once at the end.
        let count = data.len().saturating_add(1).min(limit);
        vm.charge_items(count)?;
        let (data, replacement) = (data_of(vm, receiver)?, data_of(vm, new_val)?);
        let size = data
            .len()
            .saturating_add(replacement.len().saturating_mul(count));
        let mut result = with_capacity(vm, size)?;
        let mut until_check: u32 = 256;
        for index in 0..count {
            until_check = until_check.saturating_sub(1);
            if until_check == 0 {
                vm.check_stop()?;
                until_check = 256;
            }
            result.extend_from_slice(replacement);
            if let Some(&byte) = data.get(index) {
                result.push(byte);
            }
        }
        result.extend_from_slice(data.get(count..).unwrap_or_default());
        return try_new(vm, result);
    }
    if old.len() > data.len() {
        return unchanged(vm, receiver);
    }
    let offsets = collect_byte_matches(vm, data, old, limit)?;
    if offsets.is_empty() {
        return unchanged(vm, receiver);
    }
    let count = offsets.len();
    vm.charge_items(count)?;
    let (data, old, replacement) = (
        data_of(vm, receiver)?,
        data_of(vm, old_val)?,
        data_of(vm, new_val)?,
    );
    let size = data
        .len()
        .saturating_sub(old.len().saturating_mul(count))
        .saturating_add(replacement.len().saturating_mul(count));
    let mut result = with_capacity(vm, size)?;
    let mut cursor = 0_usize;
    let mut until_check: u32 = 256;
    for &offset in offsets.as_slice() {
        let offset = usize::try_from(offset).unwrap_or(0);
        until_check = until_check.saturating_sub(1);
        if until_check == 0 {
            vm.check_stop()?;
            until_check = 256;
        }
        result.extend_from_slice(data.get(cursor..offset).unwrap_or_default());
        result.extend_from_slice(replacement);
        cursor = offset.saturating_add(old.len());
    }
    result.extend_from_slice(data.get(cursor..).unwrap_or_default());
    try_new(vm, result)
}

/// `bytes.strip(bytes=None)`
fn strip(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    // With a table, the time does not grow with both lengths.
    let mut is_removed = [false; 256];
    match args.get(vm, 1).filter(|&removed| removed != Value::NONE) {
        Some(removed) => {
            vm.charge_items(data_of(vm, removed)?.len())?;
            for part in data_of(vm, removed)?.chunks(PART) {
                vm.check_stop()?;
                for &byte in part {
                    if let Some(place) = is_removed.get_mut(usize::from(byte)) {
                        *place = true;
                    }
                }
            }
        }
        None => {
            for (byte, place) in (0..=u8::MAX).zip(&mut is_removed) {
                *place = is_space_byte(byte);
            }
        }
    }
    let ends_here = |&byte: &u8| {
        // This cannot return the request to stop. So it ends the search, and the check below
        // returns the request.
        let stays = !is_removed
            .get(usize::from(byte))
            .copied()
            .unwrap_or_default();
        stays || vm.check_stop().is_err()
    };
    let data = data_of(vm, args.receiver(vm))?;
    let start = data.iter().position(ends_here).unwrap_or(data.len());
    let end = data
        .iter()
        .rposition(ends_here)
        .map_or(start, |last| last.saturating_add(1));
    vm.check_stop()?;
    vm.charge_items(data.len().saturating_sub(end.saturating_sub(start)))?;
    let data = data_of(vm, args.receiver(vm))?;
    copy(vm, data.get(start..end).unwrap_or_default())
}

/// `bytes.hex(sep, bytes_per_sep=1)`
fn hex(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    vm.charge_items(len(vm, args.receiver(vm))?)?;
    let group = match args.get(vm, 2) {
        Some(group) => {
            let group = vm.index(group)?;
            let group = match vm.as_int(group) {
                Some(IntRef::Small(group)) => i32::try_from(group).ok(),
                _ => None,
            };
            group.ok_or_else(|| {
                let message = "Python int too large to convert to C int";
                Raised::new(ErrorKind::OverflowError, message)
            })?
        }
        None => 1,
    };
    let separator = match args.get(vm, 1) {
        Some(separator) => Some(hex_separator(vm, separator)?),
        None => None,
    };
    let size = usize::try_from(group.unsigned_abs()).unwrap_or(usize::MAX);
    let separator = separator.filter(|_| size > 0);
    let data = data_of(vm, args.receiver(vm))?;
    let mut text = TextBuilder::new();
    for (index, byte) in data.iter().enumerate() {
        if index.is_multiple_of(PART) {
            vm.check_stop()?;
        }
        // The groups are complete at the right, or at the left for a negative number.
        let counted = if group < 0 {
            index
        } else {
            data.len().saturating_sub(index)
        };
        if let Some(separator) = separator
            && index > 0
            && counted.is_multiple_of(size)
        {
            text.push_char(vm, separator)?;
        }
        for digit in [byte >> 4, byte & 15] {
            let digit = char::from_digit(digit.into(), 16).unwrap_or_default();
            text.push_char(vm, digit)?;
        }
    }
    text.finish(vm)
}

/// The character between two groups of `hex`.
fn hex_separator(vm: &mut Vm, value: Value) -> Result<char, Raised> {
    if vm.len(value)? != 1 {
        return Err(Raised::value_error("sep must be length 1."));
    }
    let separator = if let Some(text) = vm.heap.str(value) {
        text.as_str().chars().next()
    } else if let Some(bytes) = vm.heap.get::<Bytes>(value) {
        bytes.data.first().copied().map(char::from)
    } else {
        return Err(Raised::type_error("sep must be str or bytes."));
    };
    separator
        .filter(char::is_ascii)
        .ok_or_else(|| Raised::value_error("sep must be ASCII."))
}

/// `bytes.fromhex(string)`
fn from_hex(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let text = args.get(vm, 1);
    if let Some(input) = text.and_then(|value| vm.heap.str(value)) {
        vm.charge_items(input.char_len())?;
    }
    let text = text_argument(vm, "fromhex", None, text)?.unwrap_or_default();
    let wrong = |position: usize| {
        Err(Raised::value_error(format!(
            "non-hexadecimal number found in fromhex() arg at position {position}"
        )))
    };
    // `CPython` looks for other characters first.
    if let Some(position) = text.chars().position(|character| !character.is_ascii()) {
        return wrong(position);
    }
    let mut data = with_capacity(vm, text.len() / 2)?;
    let mut bytes = text.bytes().enumerate();
    let digit = |byte: u8| {
        char::from(byte)
            .to_digit(16)
            .and_then(|digit| u8::try_from(digit).ok())
    };
    while let Some((position, first)) = bytes.next() {
        vm.check_stop()?;
        if is_space_byte(first) {
            continue;
        }
        let Some(first) = digit(first) else {
            return wrong(position);
        };
        let Some(second) = bytes.next().and_then(|(_, second)| digit(second)) else {
            return wrong(position.saturating_add(1));
        };
        data.push(first << 4 | second);
    }
    let bytes = try_new(vm, data)?;
    let class = args.receiver(vm);
    match vm.heap.get::<Type>(class) {
        Some(class) if class.id == TypeId::BYTES => Ok(bytes),
        _ => vm.call(class, &[bytes]),
    }
}

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<Bytes>(value)?.data.len())
}

pub fn iter(vm: &Vm, bytes: Value) -> Result<Value, Raised> {
    let state = IteratorState::Bytes { bytes, index: 0 };
    vm.heap.try_alloc_iterator(state)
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
    let data = match op {
        Operator::Add if is_own(vm, left) && is_own(vm, right) => {
            let (left, right) = (data_of(vm, left)?, data_of(vm, right)?);
            let mut data = with_capacity(vm, left.len().saturating_add(right.len()))?;
            data.extend_from_slice(left);
            data.extend_from_slice(right);
            data
        }
        Operator::Mul if is_own(vm, left) || is_own(vm, right) => {
            let (bytes, count) = if is_own(vm, left) {
                (left, right)
            } else {
                (right, left)
            };
            let Some(count) = vm.repeat_count(count)? else {
                return Ok(MaybeValue::NONE);
            };
            repeat_bytes(vm, bytes, count)?
        }
        Operator::Mod if is_own(vm, left) => {
            return Err(Raised::not_supported("the operator '%' of 'bytes'"));
        }
        _ => return Ok(MaybeValue::NONE),
    };
    Ok(MaybeValue::some(try_new(vm, data)?))
}

/// `bytes * count`, returning a plain `bytes` object.
pub fn repeat(vm: &mut Vm, value: Value, count: isize) -> Result<Value, Raised> {
    repeat_bytes(vm, value, count).and_then(|data| try_new(vm, data))
}

fn repeat_bytes(vm: &mut Vm, value: Value, count: isize) -> Result<Vec<u8>, Raised> {
    let part = data_of(vm, value)?;
    let size = (part.len(), part.len());
    let count = slice::repetitions(vm, size, count, Some("repeated bytes are too long"))?;
    let size = part.len().saturating_mul(count);
    vm.charge_items(size)?;
    let part = data_of(vm, value)?;
    let mut data = with_capacity(vm, size)?;
    if count > 0 {
        data.extend_from_slice(part);
    }
    // Each step copies everything that is there.
    while !data.is_empty() && data.len() < size {
        vm.check_stop()?;
        let missing = size.saturating_sub(data.len());
        data.extend_from_within(..missing.min(data.len()));
    }
    Ok(data)
}

/// The FNV-1a hash, which is the same in every run. As in `CPython`, it is 0 without data.
pub fn hash(vm: &mut Vm, value: Value) -> Result<i64, Raised> {
    vm.charge_items(len(vm, value)?)?;
    let data = &vm.object::<Bytes>(value)?.data;
    if data.is_empty() {
        return Ok(0);
    }
    let hash = data.iter().fold(0xCBF2_9CE4_8422_2325_u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
    });
    Ok(avoid_minus_one(hash.cast_signed()))
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    vm.charge_items(len(vm, value)?)?;
    let data = &vm.object::<Bytes>(value)?.data;
    let quote = choose_quote(data);
    text.push(vm, "b")?;
    text.push_char(vm, quote)?;
    for (index, &byte) in data.iter().enumerate() {
        if index.is_multiple_of(PART) {
            vm.check_stop()?;
        }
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
    let byte = match byte_argument(vm, part) {
        Ok(Some(byte)) if vm.step_limit.is_none() => return Ok(data_of(vm, bytes)?.contains(&byte)),
        Ok(byte) => byte,
        Err(raised) if vm.is_error(&raised, ErrorKind::TypeError) => None,
        Err(raised) => return Err(raised),
    };
    let found = position_of(vm, bytes, part, byte, 0..len(vm, bytes)?)?.is_some();
    if found {
        vm.charge_step()?;
    }
    Ok(found)
}

const READ: Sequence = Sequence {
    kind: "byte",
    out_of_range: "index out of range",
    len,
};

pub fn get_item(vm: &mut Vm, bytes: Value, key: Value) -> Result<Value, Raised> {
    if vm.heap.get::<Slice>(key).is_some() {
        let length = len(vm, bytes)?;
        let indices = slice::indices(vm, key, length)?;
        vm.charge_items(indices.count)?;
        let data = data_of(vm, bytes)?;
        if indices.step == 1 {
            let range = indices.range().unwrap_or_default();
            return copy(vm, data.get(range).unwrap_or_default());
        }
        let mut part = with_capacity(vm, indices.count)?;
        for position in indices.positions() {
            vm.check_stop()?;
            part.extend(data.get(position));
        }
        return try_new(vm, part);
    }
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
    iterators::advance(vm, iterator, IteratorState::Bytes { bytes, index })?;
    Ok(Some(Value::from_i32(byte.into())))
}
