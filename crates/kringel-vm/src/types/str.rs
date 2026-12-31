//! `str`, and what all types need to write text.

pub mod characters;
pub mod encoding;

use std::fmt::Write;

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorState, Str, TypeId};
use crate::native::{NativeSpec, Parameters};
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
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "object", "encoding", "errors"])
            .optional(3)
            .positional_only(1),
        |vm, args| {
            let class = args.class(vm, TypeId::STR)?;
            if args.get(vm, 2).is_some() || args.get(vm, 3).is_some() {
                return Err(Raised::not_supported("decoding 'bytes'"));
            }
            let Some(object) = args.get(vm, 1) else {
                return vm.alloc_str_as("", class);
            };
            let text = vm.str(object)?;
            if class == TypeId::STR {
                return Ok(text);
            }
            let text = vm.heap.str(text).map_or("", |text| text.as_str());
            vm.alloc_str_as(text, class)
        },
    )),
    can_be_base: true,
    missing: "__getnewargs__ capitalize casefold center count encode endswith expandtabs find \
              format format_map index isalnum isalpha isascii isdecimal isdigit isidentifier \
              islower isnumeric isprintable isspace istitle isupper join ljust lower lstrip \
              maketrans partition removeprefix removesuffix replace rfind rindex rjust \
              rpartition rsplit rstrip split splitlines startswith strip swapcase title \
              translate upper zfill",
    ..TypeSpec::built_in(TypeId::STR)
};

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
    let is_str = |vm: &Vm, value| vm.heap.str(value).is_some();
    let is_known = match op {
        Operator::Add => is_str(vm, left) && is_str(vm, right),
        Operator::Mul if is_str(vm, left) => vm.repeat_count(right)?.is_some(),
        Operator::Mul if is_str(vm, right) => vm.repeat_count(left)?.is_some(),
        Operator::Mod => is_str(vm, left),
        _ => false,
    };
    if !is_known {
        return Ok(MaybeValue::NONE);
    }
    Err(Raised::not_supported("calculating with a 'str'"))
}

pub fn format(vm: &mut Vm, value: Value, spec: Value) -> Result<Value, Raised> {
    let text = format_without_spec(vm, value, spec)?;
    text.ok_or_else(|| Raised::not_supported("formatting a 'str'"))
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
    let mut escape = String::new();
    for (index, character) in text.char_indices() {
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
    let number = u32::from(character);
    // Writing to a string cannot fail.
    let _ = match character {
        '\n' => target.write_str("\\n"),
        '\r' => target.write_str("\\r"),
        '\t' => target.write_str("\\t"),
        '\\' => target.write_str("\\\\"),
        _ if character == quote => write!(target, "\\{character}"),
        ' '..='~' => return false,
        _ if characters::is_printable(character) => return false,
        _ => match number {
            0..0x100 => write!(target, "\\x{number:02x}"),
            0x100..0x1_0000 => write!(target, "\\u{number:04x}"),
            _ => write!(target, "\\U{number:08x}"),
        },
    };
    true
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
    let position = slice::item_position(vm, text, key, &READ)?;
    let character = vm.heap.str(text).and_then(|text| {
        if text.is_ascii() {
            text.as_str().get(position..)?.chars().next()
        } else {
            text.as_str().chars().nth(position)
        }
    });
    // The number of characters is a hint, so the last one can be missing.
    let error = || Raised::new(ErrorKind::IndexError, READ.out_of_range);
    from_char(vm, character.ok_or_else(error)?)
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
