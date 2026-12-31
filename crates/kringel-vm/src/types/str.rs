//! `str`, and what all types need to write text.

mod case;
pub mod characters;
pub mod encoding;
mod padding;
mod percent;
mod search;
mod template;

use std::fmt::Write;

use case::Case;
use search::Search;

use crate::error::{ErrorKind, Raised};
use crate::format::{Align, FormatSpec, format_str, push_repeated};
use crate::heap::{Bytes, IteratorState, Slice, Str, StrWriter, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::protocol::REPR_RECURSION;
use crate::types::slice::Sequence;
use crate::types::{
    Comparison, Operator, Special, TypeSpec, bool, bytes, dict, float, int, is_built_in, iterators,
    list, methods, none, range, set, slice, tuple,
};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::GET_ITEM,
        &methods::REPR,
        &methods::FORMAT,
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
        &NativeSpec::new("__str__", Parameters::SELF, |vm, args| {
            let value = args.receiver(vm);
            if vm.type_of(value) == TypeId::STR {
                return Ok(value);
            }
            let text = vm.heap.str(value).map_or("", |text| text.as_str());
            vm.heap.alloc_str(text)
        }),
        &NativeSpec::new("find", SEARCH, |vm, args| {
            search::find(vm, args, "find", Search::First)
        }),
        &NativeSpec::new("rfind", SEARCH, |vm, args| {
            search::find(vm, args, "rfind", Search::Last)
        }),
        &NativeSpec::new("index", SEARCH, |vm, args| {
            search::index(vm, args, "index", Search::First)
        }),
        &NativeSpec::new("rindex", SEARCH, |vm, args| {
            search::index(vm, args, "rindex", Search::Last)
        }),
        &NativeSpec::new("count", SEARCH, search::count),
        &NativeSpec::new("startswith", SEARCH, |vm, args| {
            search::has_affix(vm, args, "startswith", false)
        }),
        &NativeSpec::new("endswith", SEARCH, |vm, args| {
            search::has_affix(vm, args, "endswith", true)
        }),
        &NativeSpec::new(
            "removeprefix",
            Parameters::positional(&["self", "prefix"]),
            |vm, args| search::remove_affix(vm, args, "removeprefix", false),
        ),
        &NativeSpec::new(
            "removesuffix",
            Parameters::positional(&["self", "suffix"]),
            |vm, args| search::remove_affix(vm, args, "removesuffix", true),
        ),
        &NativeSpec::new("strip", STRIP, |vm, args| {
            search::strip(vm, args, "strip", (true, true))
        }),
        &NativeSpec::new("lstrip", STRIP, |vm, args| {
            search::strip(vm, args, "lstrip", (true, false))
        }),
        &NativeSpec::new("rstrip", STRIP, |vm, args| {
            search::strip(vm, args, "rstrip", (false, true))
        }),
        &NativeSpec::new(
            "partition",
            Parameters::positional(&["self", "sep"]),
            |vm, args| search::partition(vm, args, false),
        ),
        &NativeSpec::new(
            "rpartition",
            Parameters::positional(&["self", "sep"]),
            |vm, args| search::partition(vm, args, true),
        ),
        &NativeSpec::new("split", SPLIT, |vm, args| search::split(vm, args, false)),
        &NativeSpec::new("rsplit", SPLIT, |vm, args| search::split(vm, args, true)),
        &NativeSpec::new(
            "splitlines",
            Parameters::positional(&["self", "keepends"])
                .optional(1)
                .positional_only(1),
            search::split_lines,
        ),
        &NativeSpec::new(
            "join",
            Parameters::positional(&["self", "iterable"]),
            search::join,
        ),
        &NativeSpec::new(
            "replace",
            Parameters::positional(&["self", "old", "new", "count"]).optional(1),
            search::replace,
        ),
        &NativeSpec::new("center", PAD, |vm, args| {
            padding::pad(vm, args, Align::Center)
        }),
        &NativeSpec::new("ljust", PAD, |vm, args| padding::pad(vm, args, Align::Left)),
        &NativeSpec::new("rjust", PAD, |vm, args| {
            padding::pad(vm, args, Align::Right)
        }),
        &NativeSpec::new(
            "zfill",
            Parameters::positional(&["self", "width"]),
            padding::fill_with_zeros,
        ),
        &NativeSpec::new(
            "expandtabs",
            Parameters::positional(&["self", "tabsize"])
                .optional(1)
                .positional_only(1),
            padding::expand_tabs,
        ),
        &NativeSpec::new("upper", Parameters::SELF, |vm, args| {
            case::change_case(vm, args, Case::Upper)
        }),
        &NativeSpec::new("lower", Parameters::SELF, |vm, args| {
            case::change_case(vm, args, Case::Lower)
        }),
        &NativeSpec::new("capitalize", Parameters::SELF, |vm, args| {
            case::change_case(vm, args, Case::Capitalize)
        }),
        &NativeSpec::new("title", Parameters::SELF, |vm, args| {
            case::change_case(vm, args, Case::Title)
        }),
        &NativeSpec::new("swapcase", Parameters::SELF, |vm, args| {
            case::change_case(vm, args, Case::Swap)
        }),
        &NativeSpec::new("isalpha", Parameters::SELF, |vm, args| {
            case::every(vm, args, characters::is_letter)
        }),
        &NativeSpec::new("isalnum", Parameters::SELF, |vm, args| {
            case::every(vm, args, characters::is_alphanumeric)
        }),
        &NativeSpec::new("isdecimal", Parameters::SELF, |vm, args| {
            case::every(vm, args, characters::is_decimal)
        }),
        &NativeSpec::new("isdigit", Parameters::SELF, |vm, args| {
            case::every(vm, args, characters::is_digit)
        }),
        &NativeSpec::new("isnumeric", Parameters::SELF, |vm, args| {
            case::every(vm, args, characters::is_numeric)
        }),
        &NativeSpec::new("isspace", Parameters::SELF, |vm, args| {
            case::every(vm, args, characters::is_space)
        }),
        &NativeSpec::new("islower", Parameters::SELF, |vm, args| {
            case::has_case(vm, args, Case::Lower)
        }),
        &NativeSpec::new("isupper", Parameters::SELF, |vm, args| {
            case::has_case(vm, args, Case::Upper)
        }),
        &NativeSpec::new("istitle", Parameters::SELF, |vm, args| {
            case::has_case(vm, args, Case::Title)
        }),
        &NativeSpec::new("isascii", Parameters::SELF, case::is_ascii),
        &NativeSpec::new("isprintable", Parameters::SELF, case::is_printable),
        &NativeSpec::new("isidentifier", Parameters::SELF, case::is_identifier),
        &NativeSpec::new(
            "encode",
            Parameters::positional(&["self", "encoding", "errors"])
                .optional(2)
                .positional_only(1),
            encode,
        ),
        &NativeSpec::new(
            "format",
            Parameters::SELF.rest().extra_keywords(),
            template::format,
        ),
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "object", "encoding", "errors"])
            .optional(3)
            .positional_only(1),
        |vm, args| {
            let class = args.class(vm, TypeId::STR)?;
            let encoding = text_argument(vm, args, 2, "str", "argument 'encoding'")?;
            let errors = text_argument(vm, args, 3, "str", "argument 'errors'")?;
            let Some(object) = args.get(vm, 1) else {
                return vm.alloc_str_as("", class);
            };
            let text = if encoding.is_some() || errors.is_some() {
                let Some(data) = vm.heap.get::<Bytes>(object) else {
                    return Err(cannot_decode(vm, object));
                };
                encoding::decode(vm, &data.data, encoding, errors)?
            } else if let Some(number) = object.as_small_int() {
                from_small_int(vm, number)?
            } else {
                vm.str(object)?
            };
            if class == TypeId::STR {
                return Ok(text);
            }
            vm.alloc_str_as(read(vm, text)?.as_str(), class)
        },
    )),
    can_be_base: true,
    missing: "__getnewargs__ casefold format_map maketrans translate",
    ..TypeSpec::built_in(TypeId::STR)
};

/// `(part, start, end)`. These methods count their arguments themselves.
const SEARCH: Parameters = Parameters::SELF.rest();
const STRIP: Parameters = Parameters::positional(&["self", "chars"]).optional(1);
const SPLIT: Parameters = Parameters::positional(&["self", "sep", "maxsplit"])
    .optional(2)
    .positional_only(1);
const PAD: Parameters = Parameters::positional(&["self", "width", "fillchar"]).optional(1);

/// The string behind a value whose type the caller has checked.
#[inline]
pub fn read(vm: &Vm, value: Value) -> Result<&Str, Raised> {
    vm.heap.str(value).ok_or_else(not_text)
}

#[cold]
fn not_text() -> Raised {
    Raised::type_error("built-in code got an object that is no string")
}

/// A copy of a text, for code that runs other code while it reads the text.
fn copy_text(vm: &Vm, text: &str) -> Result<String, Raised> {
    vm.reserve(text.len())?;
    let mut copy = String::new();
    let result = copy.try_reserve_exact(text.len());
    result.map_err(|_| Raised::memory_error())?;
    copy.push_str(text);
    Ok(copy)
}

/// The result of a method that has nothing to change: the string itself, or a plain copy of
/// an instance of a subclass.
fn unchanged(vm: &Vm, value: Value) -> Result<Value, Raised> {
    if vm.type_of(value) == TypeId::STR {
        return Ok(value);
    }
    let text = read(vm, value)?;
    vm.heap.alloc_str_with_chars(text.as_str(), text.char_len())
}

/// Returns the text if it is an instance of a subclass and not empty.
///
/// If the result of `%` or `format` is one whole string, `CPython` returns that string and does
/// not copy it. A program can see this only by its class.
fn own_class(vm: &Vm, text: Value) -> Option<Value> {
    let is_empty = vm
        .heap
        .str(text)
        .is_none_or(|text| text.as_str().is_empty());
    (vm.type_of(text) != TypeId::STR && !is_empty).then_some(text)
}

/// Creates a string from a part of the text of `whole`.
fn part_of(vm: &Vm, whole: Value, part: &str) -> Result<Value, Raised> {
    let text = read(vm, whole)?;
    if part.len() == text.as_str().len() {
        return unchanged(vm, whole);
    }
    if text.is_ascii() {
        return vm.heap.alloc_str_with_chars(part, part.len());
    }
    vm.heap.alloc_str(part)
}

/// Where the character at a position starts. The end of the text for later positions.
fn byte_offset(text: &Str, position: usize) -> usize {
    let (whole, length) = (text.as_str(), text.char_len());
    if text.is_ascii() {
        return position.min(whole.len());
    }
    let mut chars = whole.chars();
    // Counting starts at the end that is closer.
    if position > length / 2 {
        if let Some(skipped) = length.saturating_sub(position).checked_sub(1) {
            chars.nth_back(skipped);
        }
        return chars.as_str().len();
    }
    if let Some(skipped) = position.checked_sub(1) {
        chars.nth(skipped);
    }
    whole.len().saturating_sub(chars.as_str().len())
}

/// Creates a string with a known size in one allocation.
//
// `alloc_str_with` is generic. With this, the binary has it only once for all methods.
#[inline(never)]
fn build(
    vm: &Vm,
    bytes: usize,
    chars: usize,
    write: &mut dyn FnMut(&mut StrWriter<'_>) -> Result<(), Raised>,
) -> Result<Value, Raised> {
    vm.reserve(bytes)?;
    vm.heap.alloc_str_with(bytes, chars, write)
}

/// Every caller of [`build`] computes the right size, so this error never happens.
#[inline]
fn write(target: &mut StrWriter<'_>, text: &str) -> Result<(), Raised> {
    if target.push_str(text) {
        return Ok(());
    }
    Err(Raised::memory_error())
}

/// Writes the same text many times.
fn write_repeated(
    vm: &Vm,
    target: &mut StrWriter<'_>,
    text: &str,
    count: usize,
) -> Result<(), Raised> {
    /// Copying a few long pieces is much faster than many short ones.
    const CHUNK: usize = 1024;
    let per_chunk = CHUNK.checked_div(text.len()).unwrap_or(0).min(count);
    let mut rest = count;
    if per_chunk > 1 {
        let chunk = text.repeat(per_chunk);
        while let Some(next) = rest.checked_sub(per_chunk) {
            vm.check_stop()?;
            write(target, &chunk)?;
            rest = next;
        }
    }
    for _ in 0..rest {
        vm.check_stop()?;
        write(target, text)?;
    }
    Ok(())
}

/// Reads a number such as a width. `CPython` has another error for large ones here than for
/// `'a' * n`.
fn index_argument(vm: &mut Vm, value: Value) -> Result<isize, Raised> {
    // The first call finds other mistakes.
    let number = vm.index(value)?;
    let number = vm.index_or(number, ErrorKind::OverflowError);
    number.map_err(|_| too_large("ssize_t"))
}

#[cold]
fn too_large(name: &str) -> Raised {
    let message = format!("Python int too large to convert to C {name}");
    Raised::new(ErrorKind::OverflowError, message)
}

/// The error for an argument that is no string.
#[cold]
fn bad_argument(vm: &Vm, function: &str, argument: &str, value: Value) -> Raised {
    let given = if value == Value::NONE {
        "None"
    } else {
        vm.type_name(value)
    };
    Raised::type_error(format!("{function}() {argument} must be str, not {given}"))
}

/// Reads an optional argument that must be a string.
fn text_argument<'vm>(
    vm: &'vm Vm,
    args: Args,
    index: usize,
    function: &str,
    argument: &str,
) -> Result<Option<&'vm str>, Raised> {
    let Some(value) = args.get(vm, index) else {
        return Ok(None);
    };
    let text = vm.heap.str(value);
    let text = text.ok_or_else(|| bad_argument(vm, function, argument, value))?;
    Ok(Some(text.as_str()))
}

fn encode(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let encoding = text_argument(vm, args, 1, "encode", "argument 'encoding'")?;
    let errors = text_argument(vm, args, 2, "encode", "argument 'errors'")?;
    let text = read(vm, args.receiver(vm))?.as_str();
    encoding::encode(vm, text, encoding, errors)
}

#[cold]
fn cannot_decode(vm: &Vm, object: Value) -> Raised {
    if vm.heap.str(object).is_some() {
        return Raised::type_error("decoding str is not supported");
    }
    let name = vm.type_name(object);
    Raised::type_error(format!(
        "decoding to str: need a bytes-like object, {name} found"
    ))
}

/// The digits of a number on the stack.
struct Digits {
    bytes: [u8; Self::SIZE],
    start: usize,
}

impl Digits {
    /// The smallest `i64` has 19 digits and a sign.
    const SIZE: usize = 20;

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "the divisor is not 0, and a digit plus `0` fits into a byte"
    )]
    fn new(number: i64) -> Self {
        let mut bytes = [b'0'; Self::SIZE];
        let mut start = Self::SIZE;
        let mut rest = number.unsigned_abs();
        for (index, byte) in bytes.iter_mut().enumerate().rev() {
            *byte = b'0' + u8::try_from(rest % 10).unwrap_or(0);
            start = index;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        if number < 0 {
            start = start.saturating_sub(1);
            if let Some(byte) = bytes.get_mut(start) {
                *byte = b'-';
            }
        }
        Self { bytes, start }
    }

    fn as_str(&self) -> &str {
        let digits = self.bytes.get(self.start..).unwrap_or_default();
        str::from_utf8(digits).unwrap_or_default()
    }
}

/// `str(number)`, without another allocation for the digits.
pub fn from_small_int(vm: &Vm, number: i64) -> Result<Value, Raised> {
    let digits = Digits::new(number);
    let text = digits.as_str();
    vm.heap.alloc_str_with_chars(text, text.len())
}

/// Text that grows step by step, such as the `repr` of a collection.
///
/// The `repr` of a small object can be huge, because a list can contain another one many
/// times. So every step checks the size.
pub struct TextBuilder(String);

impl TextBuilder {
    pub const fn new() -> Self {
        Self(String::new())
    }

    pub fn push(&mut self, vm: &Vm, part: &str) -> Result<(), Raised> {
        vm.reserve(self.0.len().saturating_add(part.len()))?;
        let result = self.0.try_reserve(part.len());
        result.map_err(|_| Raised::memory_error())?;
        self.0.push_str(part);
        Ok(())
    }

    pub fn push_char(&mut self, vm: &Vm, character: char) -> Result<(), Raised> {
        self.push(vm, character.encode_utf8(&mut [0; 4]))
    }

    pub fn push_repeated(&mut self, vm: &Vm, character: char, count: usize) -> Result<(), Raised> {
        /// The number of characters between two checks for a request to stop.
        const PART: usize = 0x1_0000;
        let bytes = count.saturating_mul(character.len_utf8());
        vm.reserve(self.0.len().saturating_add(bytes))?;
        let result = self.0.try_reserve(bytes);
        result.map_err(|_| Raised::memory_error())?;
        let mut rest = count;
        while rest > 0 {
            vm.check_stop()?;
            push_repeated(&mut self.0, character, rest.min(PART));
            rest = rest.saturating_sub(PART);
        }
        Ok(())
    }

    pub fn push_int(&mut self, vm: &Vm, number: i64) -> Result<(), Raised> {
        self.push(vm, Digits::new(number).as_str())
    }

    /// Adds `format(value, spec)`. No collection happens inside.
    ///
    /// Returns the added text if it is an instance of a subclass, see [`own_class`].
    pub fn push_format(
        &mut self,
        vm: &mut Vm,
        value: Value,
        spec: &str,
    ) -> Result<Option<Value>, Raised> {
        let id = vm.type_of(value);
        if spec.is_empty() && is_built_in(id) {
            if let Some(number) = value.as_small_int() {
                self.push_int(vm, number)?;
                return Ok(None);
            }
            // For all other built-in types, `str` is `repr`.
            if id != TypeId::STR {
                self.push_repr(vm, value)?;
                return Ok(None);
            }
            self.push(vm, read(vm, value)?.as_str())?;
            return Ok(None);
        }
        let spec = vm.heap.alloc_str(spec)?;
        let text = vm.format(value, spec)?;
        self.push(vm, read(vm, text)?.as_str())?;
        Ok(own_class(vm, text))
    }

    /// Adds `repr(value)`. No collection happens inside.
    ///
    /// The built-in types write directly into this text. Otherwise, every nested collection
    /// would leave a string on the heap, and all of them stay until the outermost `repr`
    /// ends.
    pub fn push_repr(&mut self, vm: &mut Vm, value: Value) -> Result<(), Raised> {
        let mut id = vm.type_of(value);
        if !is_built_in(id) {
            // A class that inherits `__repr__` from its built-in base writes the same text.
            let base = vm.type_object(id).layout;
            if vm.special_of(id, Special::Repr) == vm.special_of(base, Special::Repr) {
                id = base;
            }
        }
        vm.without_collection(|vm| match id {
            TypeId::NONE | TypeId::ELLIPSIS | TypeId::NOT_IMPLEMENTED => {
                none::write_repr(vm, self, value)
            }
            TypeId::BOOL => bool::write_repr(vm, self, value),
            TypeId::INT => int::write_repr(vm, self, value),
            TypeId::FLOAT => float::write_repr(vm, self, value),
            TypeId::STR => write_repr(vm, self, value),
            TypeId::BYTES => bytes::write_repr(vm, self, value),
            TypeId::RANGE => range::write_repr(vm, self, value),
            // These contain other values, which can contain them again.
            TypeId::LIST => {
                vm.with_stack_in(REPR_RECURSION, |vm| list::write_repr(vm, self, value))
            }
            TypeId::TUPLE => {
                vm.with_stack_in(REPR_RECURSION, |vm| tuple::write_repr(vm, self, value))
            }
            TypeId::SLICE => {
                vm.with_stack_in(REPR_RECURSION, |vm| slice::write_repr(vm, self, value))
            }
            TypeId::DICT => {
                vm.with_stack_in(REPR_RECURSION, |vm| dict::write_repr(vm, self, value))
            }
            TypeId::SET | TypeId::FROZEN_SET => {
                vm.with_stack_in(REPR_RECURSION, |vm| set::write_repr(vm, self, value))
            }
            TypeId::DICT_KEYS | TypeId::DICT_VALUES | TypeId::DICT_ITEMS => {
                vm.with_stack_in(REPR_RECURSION, |vm| dict::write_view_repr(vm, self, value))
            }
            _ => {
                let text = vm.repr(value)?;
                let text = vm.heap.str(text).map_or("", |text| text.as_str());
                self.push(vm, text)
            }
        })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn finish(self, vm: &Vm) -> Result<Value, Raised> {
        vm.heap.alloc_str(&self.0)
    }
}

/// Adds the `repr` of a value to a text. The caller has checked the type of the value.
pub type WriteRepr = fn(&mut Vm, &mut TextBuilder, Value) -> Result<(), Raised>;

/// The `repr` of a value as a string object, for `protocol.rs`.
pub fn repr_with(vm: &mut Vm, value: Value, write: WriteRepr) -> Result<Value, Raised> {
    let mut text = TextBuilder::new();
    write(vm, &mut text, value)?;
    text.finish(vm)
}

/// `format(value, spec)` for an empty `spec`, which is `str(value)` for every type. Returns
/// `None` if `spec` is not empty.
pub fn format_without_spec(
    vm: &mut Vm,
    value: Value,
    spec: Value,
) -> Result<Option<Value>, Raised> {
    let spec = vm.heap.str(spec);
    if spec.is_some_and(|spec| !spec.as_str().is_empty()) {
        return Ok(None);
    }
    vm.str(value).map(Some)
}

/// Creates a string with one character.
pub fn from_char(vm: &Vm, character: char) -> Result<Value, Raised> {
    let mut buffer = [0; 4];
    let text = character.encode_utf8(&mut buffer);
    vm.heap.alloc_str_with_chars(text, 1)
}

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.heap.str(value).map_or(0, Str::char_len))
}

pub fn hash(vm: &Vm, value: Value) -> i64 {
    vm.heap.str(value).map_or(0, Str::hash)
}

pub fn iter(vm: &Vm, text: Value) -> Result<Value, Raised> {
    let state = IteratorState::Str { text, offset: 0 };
    Ok(vm.heap.alloc_iterator(state))
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    let (Some(left), Some(right)) = (vm.heap.str(left), vm.heap.str(right)) else {
        return Ok(MaybeBool::NONE);
    };
    // The order of the bytes in UTF-8 is that of the characters.
    let order = left.as_str().cmp(right.as_str());
    Ok(MaybeBool::some(op.accepts(order)))
}

/// Returns [`MaybeValue::NONE`] where `CPython` does not support the operands either.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    match op {
        Operator::Add => {
            let (Some(first), Some(second)) = (vm.heap.str(left), vm.heap.str(right)) else {
                return Ok(MaybeValue::NONE);
            };
            let sum = if first.as_str().is_empty() {
                unchanged(vm, right)
            } else if second.as_str().is_empty() {
                unchanged(vm, left)
            } else {
                vm.heap.alloc_str_concat(first, second)
            };
            sum.map(MaybeValue::some)
        }
        Operator::Mul => {
            let (text, number) = if vm.heap.str(left).is_some() {
                (left, right)
            } else if vm.heap.str(right).is_some() {
                (right, left)
            } else {
                return Ok(MaybeValue::NONE);
            };
            let Some(count) = vm.repeat_count(number)? else {
                return Ok(MaybeValue::NONE);
            };
            repeat(vm, text, count).map(MaybeValue::some)
        }
        Operator::Mod if vm.heap.str(left).is_some() => {
            percent::format(vm, left, right).map(MaybeValue::some)
        }
        _ => Ok(MaybeValue::NONE),
    }
}

fn repeat(vm: &Vm, value: Value, count: isize) -> Result<Value, Raised> {
    if count == 1 {
        return unchanged(vm, value);
    }
    let whole = read(vm, value)?;
    let (text, chars) = (whole.as_str(), whole.char_len());
    let too_long = Some("repeated string is too long");
    let count = slice::repetitions(vm, (chars, text.len()), count, too_long)?;
    build(
        vm,
        text.len().saturating_mul(count),
        chars.saturating_mul(count),
        &mut |target| write_repeated(vm, target, text, count),
    )
}

pub fn format(vm: &mut Vm, value: Value, spec: Value) -> Result<Value, Raised> {
    if let Some(text) = format_without_spec(vm, value, spec)? {
        return Ok(text);
    }
    let spec = FormatSpec::parse(read(vm, spec)?.as_str())?;
    let whole = read(vm, value)?;
    let text = format_str(whole.as_str(), &spec, vm.type_name(value))?;
    let length = whole.char_len();
    let is_whole = spec.width.is_none_or(|width| width <= length)
        && spec.precision.is_none_or(|precision| precision >= length);
    if is_whole && let Some(value) = own_class(vm, value) {
        return Ok(value);
    }
    vm.heap.alloc_str(&text)
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, result: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    let text = vm.heap.str(value).map_or("", |text| text.as_str());
    let quote = choose_quote(text.as_bytes());
    result.push_char(vm, quote)?;
    // Most text has nothing to escape, so this copies long pieces at once.
    let mut start = 0_usize;
    let mut next_check = 0_usize;
    let mut escape = String::new();
    for (index, character) in text.char_indices() {
        if index >= next_check {
            vm.check_stop()?;
            next_check = index.saturating_add(4096);
        }
        if write_escape(&mut escape, character, quote) {
            result.push(vm, text.get(start..index).unwrap_or_default())?;
            result.push(vm, &escape)?;
            escape.clear();
            start = index.saturating_add(character.len_utf8());
        }
    }
    result.push(vm, text.get(start..).unwrap_or_default())?;
    result.push_char(vm, quote)
}

/// `repr` uses `"` only for a text with `'` and without `"`.
pub fn choose_quote(text: &[u8]) -> char {
    if text.contains(&b'\'') && !text.contains(&b'"') {
        '"'
    } else {
        '\''
    }
}

/// Writes a character as an escape, or returns `false` if it stands for itself.
fn write_escape(target: &mut String, character: char, quote: char) -> bool {
    // Writing to a string cannot fail.
    let _ = match character {
        '\n' => target.write_str("\\n"),
        '\r' => target.write_str("\\r"),
        '\t' => target.write_str("\\t"),
        '\\' => target.write_str("\\\\"),
        _ if character == quote => write!(target, "\\{character}"),
        ' '..='~' => return false,
        _ if characters::is_printable(character) => return false,
        _ => {
            write_number(target, character);
            return true;
        }
    };
    true
}

/// Writes a character as `\x`, `\u` or `\U` with its number.
fn write_number(target: &mut String, character: char) {
    let number = u32::from(character);
    // Writing to a string cannot fail.
    let _ = match number {
        0..0x100 => write!(target, "\\x{number:02x}"),
        0x100..0x1_0000 => write!(target, "\\u{number:04x}"),
        _ => write!(target, "\\U{number:08x}"),
    };
}

pub fn contains(vm: &mut Vm, text: Value, part: Value) -> Result<bool, Raised> {
    let Some(part_text) = vm.heap.str(part) else {
        let name = vm.type_name(part);
        return Err(Raised::type_error(format!(
            "'in <string>' requires string as left operand, not {name}"
        )));
    };
    let text = vm.heap.str(text).map_or("", |text| text.as_str());
    Ok(text.contains(part_text.as_str()))
}

const READ: Sequence = Sequence {
    kind: "string",
    out_of_range: "string index out of range",
    len,
};

pub fn get_item(vm: &mut Vm, text: Value, key: Value) -> Result<Value, Raised> {
    if vm.heap.get::<Slice>(key).is_some() {
        return get_slice(vm, text, key);
    }
    let position = slice::item_position(vm, text, key, &READ)?;
    let whole = read(vm, text)?;
    let rest = whole.as_str().get(byte_offset(whole, position)..);
    let character = rest.and_then(|rest| rest.chars().next());
    // The number of characters is a hint, so the last one can be missing.
    let error = || Raised::new(ErrorKind::IndexError, READ.out_of_range);
    from_char(vm, character.ok_or_else(error)?)
}

fn get_slice(vm: &mut Vm, value: Value, key: Value) -> Result<Value, Raised> {
    let length = len(vm, value)?;
    let indices = slice::indices(vm, key, length)?;
    let whole = read(vm, value)?;
    let text = whole.as_str();
    let first = usize::try_from(indices.start).ok();
    let Some(first) = first.filter(|_| indices.count > 0) else {
        return vm.heap.alloc_str_ascii("");
    };
    if indices.step == 1 {
        let start = byte_offset(whole, first);
        let end = byte_offset(whole, first.saturating_add(indices.count));
        return part_of(vm, value, text.get(start..end).unwrap_or_default());
    }
    let mut result = TextBuilder::new();
    if whole.is_ascii() {
        // This reads only the characters that it needs.
        for position in indices.positions() {
            vm.check_stop()?;
            let byte = text.as_bytes().get(position).copied().unwrap_or_default();
            result.push_char(vm, char::from(byte))?;
        }
        return result.finish(vm);
    }
    let step = indices.step.unsigned_abs();
    if indices.step > 0 {
        let rest = text.get(byte_offset(whole, first)..).unwrap_or_default();
        for character in rest.chars().step_by(step).take(indices.count) {
            vm.check_stop()?;
            result.push_char(vm, character)?;
        }
    } else {
        let end = byte_offset(whole, first.saturating_add(1));
        let rest = text.get(..end).unwrap_or_default();
        for character in rest.chars().rev().step_by(step).take(indices.count) {
            vm.check_stop()?;
            result.push_char(vm, character)?;
        }
    }
    result.finish(vm)
}

/// The next character of an iterator over a string, or `None` at the end.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let &IteratorState::Str { text, offset } = iterators::state(vm, iterator)? else {
        return Ok(None);
    };
    let rest = vm
        .heap
        .str(text)
        .and_then(|text| text.as_str().get(offset..));
    let Some(character) = rest.and_then(|rest| rest.chars().next()) else {
        return iterators::end(vm, iterator);
    };
    let offset = offset.saturating_add(character.len_utf8());
    iterators::set_state(vm, iterator, IteratorState::Str { text, offset })?;
    from_char(vm, character).map(Some)
}
