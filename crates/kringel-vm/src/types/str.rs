//! `str`.

use std::fmt::Write;

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorState, Str, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::types::{Comparison, Operator, TypeSpec, methods, slice};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        methods::LEN,
        methods::ITER,
        methods::CONTAINS,
        methods::GET_ITEM,
        methods::REPR,
        methods::FORMAT,
        methods::HASH,
        methods::EQ,
        methods::NE,
        methods::LT,
        methods::LE,
        methods::GT,
        methods::GE,
        methods::ADD,
        methods::MUL,
        methods::RMUL,
        methods::MOD,
        methods::RMOD,
        NativeSpec::new("__str__", Parameters::SELF, |vm, args| {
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

    /// Adds `repr(value)`.
    pub fn push_repr(&mut self, vm: &mut Vm, value: Value) -> Result<(), Raised> {
        let text = vm.repr(value)?;
        let text = vm.heap.str(text).map_or("", |text| text.as_str());
        self.push(vm, text)
    }

    pub fn finish(self, vm: &Vm) -> Result<Value, Raised> {
        vm.heap.alloc_str(&self.0)
    }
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
) -> Result<Option<bool>, Raised> {
    let (Some(left), Some(right)) = (vm.heap.str(left), vm.heap.str(right)) else {
        return Ok(None);
    };
    // The order of the bytes in UTF-8 is that of the characters.
    let order = left.as_str().cmp(right.as_str());
    Ok(Some(op.accepts(order)))
}

/// Returns `None` where `CPython` does not support the operands either.
pub fn binary(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let is_str = |value| vm.heap.str(value).is_some();
    let is_int = |value| vm.as_int(value).is_some();
    let is_known = match op {
        Operator::Add => is_str(left) && is_str(right),
        Operator::Mul => is_str(left) && is_int(right) || is_int(left) && is_str(right),
        Operator::Mod => is_str(left),
        _ => false,
    };
    if !is_known {
        return Ok(None);
    }
    Err(Raised::not_supported("calculating with a 'str'"))
}

pub fn format(vm: &mut Vm, value: Value, spec: Value) -> Result<Value, Raised> {
    let is_empty = vm
        .heap
        .str(spec)
        .is_none_or(|spec| spec.as_str().is_empty());
    if is_empty {
        return vm.str(value);
    }
    Err(Raised::not_supported("formatting a 'str'"))
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let text = vm.heap.str(value).map_or("", |text| text.as_str());
    let quote = choose_quote(text.as_bytes());
    let mut result = TextBuilder::new();
    let mut buffer = [0; 4];
    result.push(vm, quote.encode_utf8(&mut buffer))?;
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
    result.push(vm, quote.encode_utf8(&mut buffer))?;
    result.finish(vm)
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
        _ if is_printable(character) => return false,
        _ => match number {
            0..0x100 => write!(target, "\\x{number:02x}"),
            0x100..0x1_0000 => write!(target, "\\u{number:04x}"),
            _ => write!(target, "\\U{number:08x}"),
        },
    };
    true
}

/// Whether `repr` shows a character that is not ASCII. The rule of `CPython` is that of
/// `escape_debug`, but Rust knows newer characters.
fn is_printable(character: char) -> bool {
    if character.escape_debug().count() == 1 {
        return true;
    }
    // Rust also escapes a character that changes the one before it, but only at the start
    // of a text.
    let mut buffer = [b'a'; 5];
    let Some((_, place)) = buffer.split_first_mut() else {
        return false;
    };
    let length = character.encode_utf8(place).len().saturating_add(1);
    let text = buffer.get(..length).map(str::from_utf8);
    text.and_then(Result::ok)
        .is_some_and(|text| text.escape_debug().count() == 2)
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

pub fn get_item(vm: &mut Vm, text: Value, key: Value) -> Result<Value, Raised> {
    let index = slice::item_index(vm, key, "string")?;
    let out_of_range = || Raised::new(ErrorKind::IndexError, "string index out of range");
    let text = vm.heap.str(text).ok_or_else(out_of_range)?;
    let index = slice::position(index, text.char_len()).ok_or_else(out_of_range)?;
    let all = text.as_str();
    let character = if text.is_ascii() {
        all.get(index..).and_then(|rest| rest.chars().next())
    } else {
        all.chars().nth(index)
    };
    from_char(vm, character.ok_or_else(out_of_range)?)
}
