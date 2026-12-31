//! `str`.

use std::fmt::Write;

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorState, Str, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::types::slice::Sequence;
use crate::types::{Comparison, Operator, TypeSpec, iterators, methods, slice};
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
    let is_str = |vm: &Vm, value| vm.heap.str(value).is_some();
    let is_known = match op {
        Operator::Add => is_str(vm, left) && is_str(vm, right),
        Operator::Mul if is_str(vm, left) => vm.repeat_count(right)?.is_some(),
        Operator::Mul if is_str(vm, right) => vm.repeat_count(left)?.is_some(),
        Operator::Mod => is_str(vm, left),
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

/// Whether `repr` shows a character that is not ASCII.
///
/// Rust also escapes the marks that change the character before them, and `CPython` does not.
/// Rust knows newer characters than Python 3.12 does, so those are shown too.
fn is_printable(character: char) -> bool {
    if character.escape_debug().count() == 1 || character.is_alphabetic() {
        return true;
    }
    let next = MARKS.partition_point(|&(_, last)| last < character);
    MARKS
        .get(next)
        .is_some_and(|&(first, _)| first <= character)
}

/// The first and last characters of the groups of marks that `CPython` shows and Rust escapes.
/// The test `printable_characters_match_cpython` compares all characters with `CPython`.
#[rustfmt::skip]
const MARKS: &[(char, char)] = &[
    ('\u{300}', '\u{362}'), ('\u{483}', '\u{489}'), ('\u{591}', '\u{5af}'),
    ('\u{658}', '\u{658}'), ('\u{6df}', '\u{6ec}'), ('\u{740}', '\u{74a}'),
    ('\u{7eb}', '\u{7f3}'), ('\u{7fd}', '\u{82d}'), ('\u{859}', '\u{85b}'),
    ('\u{898}', '\u{8e1}'), ('\u{8ea}', '\u{954}'), ('\u{9bc}', '\u{9bc}'),
    ('\u{9cd}', '\u{9cd}'), ('\u{9fe}', '\u{9fe}'), ('\u{a3c}', '\u{a3c}'),
    ('\u{a4d}', '\u{a4d}'), ('\u{abc}', '\u{abc}'), ('\u{acd}', '\u{acd}'),
    ('\u{afd}', '\u{aff}'), ('\u{b3c}', '\u{b3c}'), ('\u{b4d}', '\u{b4d}'),
    ('\u{b55}', '\u{b55}'), ('\u{bcd}', '\u{bcd}'), ('\u{c3c}', '\u{c3c}'),
    ('\u{c4d}', '\u{c4d}'), ('\u{cbc}', '\u{cbc}'), ('\u{ccd}', '\u{ccd}'),
    ('\u{d3b}', '\u{d3c}'), ('\u{d4d}', '\u{d4d}'), ('\u{dca}', '\u{dca}'),
    ('\u{e47}', '\u{e4e}'), ('\u{eba}', '\u{eba}'), ('\u{ec8}', '\u{ece}'),
    ('\u{f18}', '\u{f39}'), ('\u{f84}', '\u{f87}'), ('\u{fc6}', '\u{fc6}'),
    ('\u{1037}', '\u{103a}'), ('\u{135d}', '\u{135f}'), ('\u{1714}', '\u{1715}'),
    ('\u{1734}', '\u{1734}'), ('\u{17b4}', '\u{17dd}'), ('\u{180b}', '\u{180d}'),
    ('\u{180f}', '\u{180f}'), ('\u{1939}', '\u{193b}'), ('\u{1a60}', '\u{1a7c}'),
    ('\u{1a7f}', '\u{1a7f}'), ('\u{1ab0}', '\u{1acb}'), ('\u{1b34}', '\u{1b44}'),
    ('\u{1b6b}', '\u{1bf3}'), ('\u{1c37}', '\u{1c37}'), ('\u{1cd0}', '\u{1cf9}'),
    ('\u{1dc0}', '\u{1dff}'), ('\u{20d0}', '\u{20f0}'), ('\u{2cef}', '\u{2cf1}'),
    ('\u{2d7f}', '\u{2d7f}'), ('\u{302a}', '\u{302f}'), ('\u{3099}', '\u{309a}'),
    ('\u{a66f}', '\u{a6f1}'), ('\u{a806}', '\u{a82c}'), ('\u{a8c4}', '\u{a8c4}'),
    ('\u{a8e0}', '\u{a953}'), ('\u{a9b3}', '\u{a9c0}'), ('\u{aabf}', '\u{aac1}'),
    ('\u{aaf6}', '\u{aaf6}'), ('\u{abed}', '\u{abed}'), ('\u{fe00}', '\u{fe0f}'),
    ('\u{fe20}', '\u{fe2f}'), ('\u{101fd}', '\u{101fd}'), ('\u{102e0}', '\u{102e0}'),
    ('\u{10a38}', '\u{10a3a}'), ('\u{10a3f}', '\u{10a3f}'), ('\u{10ae5}', '\u{10ae6}'),
    ('\u{10efd}', '\u{10eff}'), ('\u{10f46}', '\u{10f50}'), ('\u{10f82}', '\u{10f85}'),
    ('\u{11046}', '\u{11046}'), ('\u{11070}', '\u{11070}'), ('\u{1107f}', '\u{110ba}'),
    ('\u{11133}', '\u{11134}'), ('\u{11173}', '\u{11173}'), ('\u{111c0}', '\u{111cc}'),
    ('\u{11235}', '\u{11236}'), ('\u{112e9}', '\u{112ea}'), ('\u{1133b}', '\u{1133c}'),
    ('\u{1134d}', '\u{1134d}'), ('\u{11366}', '\u{1136c}'), ('\u{11370}', '\u{11374}'),
    ('\u{11442}', '\u{11446}'), ('\u{1145e}', '\u{1145e}'), ('\u{114c2}', '\u{114c3}'),
    ('\u{115bf}', '\u{115c0}'), ('\u{1163f}', '\u{1163f}'), ('\u{116b6}', '\u{116b7}'),
    ('\u{1172b}', '\u{1172b}'), ('\u{11839}', '\u{1183a}'), ('\u{1193d}', '\u{11943}'),
    ('\u{119e0}', '\u{119e0}'), ('\u{11a33}', '\u{11a47}'), ('\u{11a98}', '\u{11a99}'),
    ('\u{11c3f}', '\u{11c3f}'), ('\u{11d42}', '\u{11d45}'), ('\u{11d97}', '\u{11d97}'),
    ('\u{11f41}', '\u{11f42}'), ('\u{13440}', '\u{13455}'), ('\u{16af0}', '\u{16af4}'),
    ('\u{16b30}', '\u{16b36}'), ('\u{16fe4}', '\u{16fe4}'), ('\u{1bc9d}', '\u{1bc9d}'),
    ('\u{1cf00}', '\u{1cf2d}'), ('\u{1cf30}', '\u{1cf46}'), ('\u{1d165}', '\u{1d172}'),
    ('\u{1d17b}', '\u{1d244}'), ('\u{1da00}', '\u{1da84}'), ('\u{1da9b}', '\u{1da9f}'),
    ('\u{1daa1}', '\u{1daaf}'), ('\u{1e130}', '\u{1e136}'), ('\u{1e2ae}', '\u{1e2ae}'),
    ('\u{1e2ec}', '\u{1e2ef}'), ('\u{1e4ec}', '\u{1e4ef}'), ('\u{1e8d0}', '\u{1e8d6}'),
    ('\u{1e944}', '\u{1e94a}'), ('\u{e0100}', '\u{e01ef}'),
];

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
